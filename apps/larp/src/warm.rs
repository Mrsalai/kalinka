use std::collections::{HashSet, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;

use anyhow::{Context, Result, ensure};
use larp_gpu::pipeline::warm::available_memory;

const RECYCLE_AFTER: usize = 2500;
const GIB: u64 = 1 << 30;
// Drop extra workers if RAM or commit becomes scarce during warming.
const RETIRE_BELOW: u64 = 2 * GIB;
const PER_PROCESS: u64 = 4 * GIB;

fn worker_limit(requested: Option<usize>, cores: usize, free: Option<u64>) -> usize {
    let by_memory = free.map_or(1, |n| (n / PER_PROCESS) as usize);
    requested.unwrap_or(cores).clamp(1, 16).min(cores).min(by_memory)
}

fn pipeline_processes(limit: usize, threads: usize, amd: bool) -> usize {
    // The AMD compiler can crash above eight simultaneous PSO jobs (#208).
    // Each child has its own pool, so cap their combined concurrency here.
    if amd { limit.min(8 / threads) } else { limit }
}

/// The same caches as `vodka run` and `prepare-shaders`: translations in
/// `<cache>/shaders`, pipelines' blobs and the title's lists in
/// `<cache>/pipelines`, and the replacement shaders.
fn configure_caches() -> Result<()> {
    let cfg = larp_core::Config::load()?;
    larp_hle::modules::d3d12x::use_shader_cache(cfg.cache_subdir("shaders")?);
    larp_hle::modules::d3d12x::shader_replace::open().map_err(anyhow::Error::msg)?;
    Ok(())
}

fn spawn_worker(exe: &std::path::Path, threads: usize) -> Result<Child> {
    // Recheck at *every* start, including driver crash recovery and
    // recycling. A worker that cannot restart leaves its batch in the queue.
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
    let mut child = command
        .args(["warm-worker", "--threads", &threads.to_string()])
        .env("LARP_NO_ADVISOR", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("spawning warm-worker from {}", exe.display()))?;
    // A driver that cannot initialize would otherwise be retried once for
    // every pipeline. Never consume a batch before the worker is ready.
    if let Some(stdout) = child.stdout.as_mut() {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if line.trim() == "READY" {
                return Ok(child);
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

pub fn run(processes: Option<usize>, threads_per_process: Option<usize>, skip_shaders: bool) -> Result<()> {
    configure_caches()?;
    let total_began = Instant::now();
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    // Even --skip-shaders needs the selected adapter before reading the
    // plan. Initialize and, if necessary, migrate its pack before spawning.
    larp_gpu::pipeline::warm::init_gpu_for_warm()?;

    if !skip_shaders {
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

    let plan = larp_gpu::pipeline::warm::build_warm_plan();
    let compute_len = plan.compute.len();
    let graphics_len = plan.graphics.len();
    let total = compute_len + graphics_len;
    if total == 0 {
        println!("No pipelines listed in created-pipelines.bin yet: start the game once so it lists them.");
        return Ok(());
    }

    let mut chunks = VecDeque::new();
    for chunk in plan.compute.chunks(8) {
        chunks.push_back(chunk.to_vec());
    }
    for chunk in plan.graphics.chunks(64) {
        chunks.push_back(chunk.to_vec());
    }
    drop(plan);

    let free = available_memory();
    let threads = threads_per_process.unwrap_or(2).clamp(1, 4).min(cores);
    let limit = worker_limit(processes, cores, free).min(chunks.len());
    let active_procs = pipeline_processes(limit, threads, larp_shader::emit::host_is_amd());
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
    let queue = Mutex::new(chunks);
    let done = AtomicUsize::new(0);
    let skipped = AtomicUsize::new(0);
    let compiled = AtomicUsize::new(0);
    let errors = AtomicUsize::new(0);
    let last_report_ms = AtomicU64::new(0);
    let report_lock = Mutex::new(());
    let began = Instant::now();

    let maybe_report = |force: bool| {
        let now_ms = began.elapsed().as_millis() as u64;
        let d = done.load(Ordering::Relaxed);
        let prev = last_report_ms.load(Ordering::Relaxed);
        let should = force || now_ms.saturating_sub(prev) >= 2000 || d.is_multiple_of(500);
        if should && let Ok(_guard) = report_lock.try_lock() {
            let prev2 = last_report_ms.load(Ordering::Relaxed);
            if force || now_ms.saturating_sub(prev2) >= 2000 || d.is_multiple_of(500) {
                last_report_ms.store(now_ms, Ordering::Relaxed);
                let elapsed = began.elapsed().as_secs_f64();
                let rate = if elapsed > 0.1 { d as f64 / elapsed } else { 0.0 };
                let s = skipped.load(Ordering::Relaxed);
                let c = compiled.load(Ordering::Relaxed);
                let e = errors.load(Ordering::Relaxed);
                println!("[{d}/{total} | skipped={s} | compiled={c} | err={e} | {rate:.1}/s | {elapsed:.1}s]");
            }
        }
    };

    let exe = &exe;
    let queue = &queue;
    let done = &done;
    let skipped = &skipped;
    let compiled = &compiled;
    let errors = &errors;
    let maybe_report = &maybe_report;

    std::thread::scope(|scope| {
        for worker_id in 0..active_procs {
            scope.spawn(move || {
                let mut child = match spawn_worker(exe, threads) {
                    Ok(c) => c,
                    Err(e) => {
                        eprintln!("worker {worker_id}: failed to start: {e:#}");
                        return;
                    }
                };
                let mut child_count = 0usize;

                loop {
                    if worker_id != 0 && available_memory().is_some_and(|n| n < RETIRE_BELOW) {
                        eprintln!("worker {worker_id}: retiring under memory pressure");
                        break;
                    }
                    let batch = {
                        let mut q = queue.lock().unwrap_or_else(|e| e.into_inner());
                        q.pop_front()
                    };
                    let Some(batch) = batch else { break };

                    if child_count >= RECYCLE_AFTER {
                        close_worker(child);
                        child = match spawn_worker(exe, threads) {
                            Ok(c) => c,
                            Err(e) => {
                                eprintln!("worker {worker_id}: failed to respawn: {e:#}");
                                queue.lock().unwrap_or_else(|e| e.into_inner()).push_back(batch);
                                return;
                            }
                        };
                        child_count = 0;
                    }

                    let line = batch.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
                    let wrote = child
                        .stdin
                        .as_mut()
                        .is_some_and(|stdin| writeln!(stdin, "{line}").is_ok() && stdin.flush().is_ok());

                    let mut answered = HashSet::with_capacity(batch.len());
                    let mut saw_done = false;
                    if wrote && let Some(stdout) = child.stdout.as_mut() {
                        let mut reader = BufReader::new(stdout);
                        let mut resp = String::new();
                        loop {
                            resp.clear();
                            match reader.read_line(&mut resp) {
                                Ok(0) | Err(_) => break,
                                Ok(_) => {
                                    let t = resp.trim();
                                    if t == "DONE" {
                                        saw_done = true;
                                        break;
                                    }
                                    if let Some(rest) = t.strip_prefix("R ") {
                                        let mut parts = rest.split_whitespace();
                                        if let (Some(idx_s), Some(code_s)) = (parts.next(), parts.next())
                                            && let Ok(idx) = idx_s.parse::<usize>()
                                            && batch.contains(&idx)
                                            && answered.insert(idx)
                                        {
                                            child_count += 1;
                                            match code_s {
                                                "S" => {
                                                    skipped.fetch_add(1, Ordering::Relaxed);
                                                }
                                                "C" => {
                                                    compiled.fetch_add(1, Ordering::Relaxed);
                                                }
                                                _ => {
                                                    errors.fetch_add(1, Ordering::Relaxed);
                                                }
                                            }
                                            done.fetch_add(1, Ordering::Relaxed);
                                            maybe_report(false);
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if !saw_done || answered.len() != batch.len() {
                        close_worker(child);
                        let remaining: Vec<usize> = batch.into_iter().filter(|idx| !answered.contains(idx)).collect();
                        if let Some((&bad, rest)) = remaining.split_first() {
                            let _ = bad;
                            errors.fetch_add(1, Ordering::Relaxed);
                            done.fetch_add(1, Ordering::Relaxed);
                            if !rest.is_empty() {
                                queue.lock().unwrap_or_else(|e| e.into_inner()).push_back(rest.to_vec());
                            }
                        }
                        child = match spawn_worker(exe, threads) {
                            Ok(c) => c,
                            Err(e) => {
                                eprintln!("worker {worker_id}: failed to recover: {e:#}");
                                return;
                            }
                        };
                        child_count = 0;
                    }
                }

                close_worker(child);
            });
        }
    });

    maybe_report(true);
    let completed = done.load(Ordering::Relaxed);
    ensure!(
        completed == total,
        "warm stopped at {completed}/{total}: no workers left; restart warm to resume"
    );
    println!(
        "Warm complete: total={total}, skipped={}, compiled={}, errors={}, total_elapsed={:.1}s",
        skipped.load(Ordering::Relaxed),
        compiled.load(Ordering::Relaxed),
        errors.load(Ordering::Relaxed),
        total_began.elapsed().as_secs_f64()
    );
    ensure!(errors.load(Ordering::Relaxed) == 0, "some pipelines failed to compile");
    Ok(())
}

pub fn run_worker(threads: usize) -> Result<()> {
    configure_caches()?;
    larp_gpu::pipeline::warm::run_worker(threads)?;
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
        assert_eq!(pipeline_processes(16, 4, true), 2);
        assert_eq!(pipeline_processes(16, 3, true), 2);
        assert_eq!(pipeline_processes(16, 2, true), 4);
        assert_eq!(pipeline_processes(1, 2, true), 1);
        assert_eq!(pipeline_processes(0, 2, true), 0);
        assert_eq!(pipeline_processes(16, 4, false), 16);
    }
}
