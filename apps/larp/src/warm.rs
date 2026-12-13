use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::mpsc;
use std::time::Instant;

use anyhow::{Context, Result, ensure};
use larp_gpu::pipeline::warm::available_memory;

mod progress;
mod stream;
use progress::Outcome;

const RECYCLE_AFTER: usize = 2500;
const GIB: u64 = 1 << 30;
// Drop extra workers if RAM or commit becomes scarce during warming.
const RETIRE_BELOW: u64 = 2 * GIB;
const PER_PROCESS: u64 = 4 * GIB;

fn worker_limit(requested: Option<usize>, cores: usize, free: Option<u64>) -> usize {
    let by_memory = free.map_or(1, |n| (n / PER_PROCESS) as usize);
    requested.unwrap_or(cores).clamp(1, 16).min(cores).min(by_memory)
}

/// Limit the number of full copies of the shader lists by free memory.
/// Share the CPU budget among those processes instead of leaving cores
/// idle on machines with many CPUs but room for only a few workers.
/// Each child also checks memory pressure before admitting new work.
fn pipeline_layout(limit: usize, cores: usize, requested: Option<usize>, amd: bool) -> (usize, usize) {
    let cores = cores.max(1);
    // The AMD compiler can crash above eight simultaneous PSO jobs (#208).
    let max_jobs = if amd { cores.min(8) } else { cores };
    if let Some(requested) = requested {
        let threads = requested.clamp(1, 4).min(max_jobs);
        return (limit.min(max_jobs / threads), threads);
    }
    // Leave some room for the driver, the blob writers and desktop apps.
    let jobs = (cores - cores / 4).min(max_jobs);
    let processes = limit.min((jobs / 2).max(1));
    let threads = (jobs / processes.max(1)).clamp(1, 4);
    (processes, threads)
}

// Only attempted creations can accumulate new driver state. Cache hits
// must not trigger a restart and a full reload of the pipeline lists.
fn charge_job(outcome: Outcome) -> usize {
    usize::from(!matches!(outcome, Outcome::Skipped))
}

/// The same caches as `vodka run` and `prepare-shaders`: translations in
/// `<cache>/shaders`, pipelines' blobs and the title's lists in
/// `<cache>/pipelines`, and the replacement shaders.
fn configure_caches() -> Result<()> {
    let cfg = larp_core::Config::load()?;
    larp_hle::settings::load_shader_settings(&cfg);
    larp_hle::modules::d3d12x::use_shader_cache(cfg.cache_subdir("shaders")?);
    larp_hle::modules::d3d12x::shader_replace::open().map_err(anyhow::Error::msg)?;
    Ok(())
}

fn spawn_worker(exe: &std::path::Path, threads: usize, index_only: bool) -> Result<Child> {
    // Recheck at *every* start, including driver crash recovery and
    // recycling. A worker that cannot restart leaves the queue intact.
    ensure!(
        available_memory().is_none_or(|n| n >= PER_PROCESS),
        "less than 4 GiB of physical RAM or commit headroom available"
    );
    let mut command = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command.args(["warm-worker", "--threads", &threads.to_string()]);
    if index_only {
        command.arg("--index-only");
    }
    let mut child = command
        .env("LARP_NO_ADVISOR", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("spawning warm-worker from {}", exe.display()))?;
    // A driver that cannot initialize would otherwise be retried once for
    // every pipeline. Only give jobs to workers that have finished initialization.
    if let Some(stdout) = child.stdout.as_mut() {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let mut fields = line.split_ascii_whitespace();
            if fields.next() == Some("READY") {
                if fields.next() == larp_gpu::pipeline::warm::manifest_id().as_deref() {
                    return Ok(child);
                }
                close_worker(child);
                anyhow::bail!("warm worker and coordinator have different shader settings");
            }
        }
    }
    close_worker(child);
    anyhow::bail!("worker exited before loading D3D12 and the pipeline lists")
}

fn close_worker(mut child: Child) {
    drop(child.stdin.take());
    let _ = child.wait();
}

pub fn run(processes: Option<usize>, threads_per_process: Option<usize>, skip_shaders: bool, index_only: bool) -> Result<()> {
    configure_caches()?;
    let total_began = Instant::now();
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    // Even --skip-shaders needs the selected adapter before reading the
    // plan. Initialize and, if necessary, migrate its pack before spawning.
    larp_gpu::pipeline::warm::init_gpu_for_warm()?;

    if let Some(id) = larp_gpu::pipeline::warm::manifest_id() {
        println!("Startup index identity: {id}");
    } else {
        ensure!(!index_only, "the startup index is disabled or unavailable");
    }
    if !skip_shaders && !index_only {
        let free = available_memory();
        let jobs = worker_limit(processes, cores, free);
        ensure!(
            jobs > 0,
            "warm needs at least 4 GiB of free physical RAM and commit headroom"
        );
        let jobs = (jobs * 2).min(cores).min(16);
        println!("Phase 1: Translating shaders on {jobs} threads...");
        let t0 = Instant::now();
        let (total, translated, failed) = larp_gpu::pipeline::warm::translate_all_shaders(jobs)?;
        println!(
            "Shaders: {translated}/{total} translated, {failed} failed in {:.1}s",
            t0.elapsed().as_secs_f64()
        );
    }

    let mut plan = larp_gpu::pipeline::warm::build_warm_plan();
    plan.index.index_only = index_only;
    if index_only {
        println!("Indexing graphics blobs already on disk. Missing pipelines will be left for a normal warm.");
        plan.compute.clear();
    }
    let compute_len = plan.compute.len();
    let graphics_len = plan.graphics.len();
    let total = compute_len + graphics_len;
    if total == 0 {
        println!(
            "No pipelines listed in created-pipelines.bin yet: start the game once so it lists them."
        );
        return Ok(());
    }

    let mut graphics = plan.graphics;
    graphics.retain(|&idx| !plan.index.covered(idx));
    let indexed = graphics_len - graphics.len();
    println!("Startup index: {indexed}/{graphics_len} graphics jobs already covered");
    if index_only && indexed == total {
        println!("Index complete: checked={indexed}, all graphics jobs already covered");
        return Ok(());
    }
    let free = available_memory();
    let limit = worker_limit(processes, cores, free).min((total - indexed).div_ceil(8));
    let (active_procs, threads) =
        pipeline_layout(limit, cores, threads_per_process, larp_shader::emit::host_is_amd());
    if let Some(n) = free {
        println!(
            "Memory: {:.1} GiB available (RAM/commit minimum), 4 GiB per worker.",
            n as f64 / GIB as f64
        );
    } else {
        println!("Memory unavailable, limiting warm to one process.");
    }
    ensure!(
        active_procs > 0,
        "warm needs at least 4 GiB of free physical RAM and commit headroom"
    );
    println!(
        "Phase 2: Warming {total} pipelines ({compute_len} compute, {graphics_len} graphics) across {active_procs} processes x {threads} threads..."
    );

    let exe = std::env::current_exe().context("resolving current vodka.exe path")?;
    let queue = Mutex::new(stream::Queue::new(plan.compute, graphics));
    let index = &plan.index;
    let (updates, receiver) = mpsc::channel();
    let began = Instant::now();

    let exe = &exe;
    let queue = &queue;
    let counts = std::thread::scope(|scope| {
        for worker_id in 0..active_procs {
            let updates = updates.clone();
            scope.spawn(move || stream::run(exe, worker_id, threads, queue, updates, index));
        }
        drop(updates);
        progress::report(receiver, began, total, indexed)
    });

    larp_gpu::pipeline::warm::save_manifest();
    let completed = counts.done();
    ensure!(
        completed == total,
        "warm stopped at {completed}/{total}: no workers left; restart warm to resume"
    );
    if index_only {
        ensure!(counts.errors == 0, "indexing failed for {} graphics jobs", counts.errors);
        println!("Index complete: checked={completed}, elapsed={:.1}s", total_began.elapsed().as_secs_f64());
        return Ok(());
    }
    println!(
        "Warm complete: total={total}, skipped={}, compiled={}, errors={}, total_elapsed={:.1}s",
        counts.skipped,
        counts.compiled,
        counts.errors,
        total_began.elapsed().as_secs_f64()
    );
    ensure!(counts.errors == 0, "some pipelines failed to compile");
    Ok(())
}

pub fn run_worker(threads: usize, index_only: bool) -> Result<()> {
    configure_caches()?;
    larp_gpu::pipeline::warm::run_worker(threads, index_only)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warm_processes_respect_memory_even_with_an_explicit_limit() {
        assert_eq!(worker_limit(Some(8), 16, Some(18 * GIB)), 4);
        assert_eq!(worker_limit(None, 16, Some(PER_PROCESS - 1)), 0);
        assert_eq!(worker_limit(None, 16, Some(PER_PROCESS)), 1);
        assert_eq!(worker_limit(None, 16, None), 1);
        assert_eq!(worker_limit(None, 16, Some(0)), 0);
    }

    #[test]
    fn warm_processes_respect_cpu_and_user_limits() {
        assert_eq!(worker_limit(None, 6, Some(64 * GIB)), 6);
        assert_eq!(worker_limit(Some(2), 8, Some(64 * GIB)), 2);
        assert_eq!(worker_limit(None, 32, Some(128 * GIB)), 16);
    }

    #[test]
    fn amd_pipeline_jobs_share_one_limit_across_processes() {
        for cores in [1, 4, 6, 8, 12, 16, 24, 32] {
            for limit in 0..=16 {
                for requested in [None, Some(1), Some(2), Some(4), Some(20)] {
                    let (workers, threads) = pipeline_layout(limit, cores, requested, true);
                    assert!(workers <= limit);
                    assert!((1..=4).contains(&threads));
                    assert!(workers * threads <= cores.min(8));
                    assert_eq!(workers == 0, limit == 0);
                }
            }
        }
    }

    #[test]
    fn spread_cpu_budget_across_memory_limited_processes() {
        assert_eq!(pipeline_layout(3, 16, None, false), (3, 4));
        assert_eq!(pipeline_layout(3, 16, Some(2), false), (3, 2));
        assert_eq!(pipeline_layout(16, 16, None, false), (6, 2));
        assert_eq!(pipeline_layout(4, 4, None, false), (1, 3));
        assert_eq!(pipeline_layout(1, 1, None, false), (1, 1));
        assert_eq!(pipeline_layout(0, 16, None, false).0, 0);
    }

    #[test]
    fn cached_jobs_do_not_force_driver_restarts() {
        let cost: usize = (0..100_000).map(|_| charge_job(Outcome::Skipped)).sum();
        assert_eq!(cost, 0);
        assert_eq!(charge_job(Outcome::Compiled), 1);
        assert_eq!(charge_job(Outcome::Failed), 1);
    }
}
