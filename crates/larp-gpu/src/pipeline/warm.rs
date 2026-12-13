//! Offline multi-process pipeline compilation and shader pre-translation
//! (`vodka warm`): the pipelines of the title's creations in earlier runs
//! (`created-pipelines.bin`) are made for their blobs alone, as the menu's
//! hold makes them (`super::make`), so a run after finds them on disk.

use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, Write};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::Shader;
use super::host::{GraphicsState, HostPipeline};

/// The bit of a plan's index that asks for the quad mask variant of the
/// listed creation in its other bits (`super::make::Pending::quad_of`).
const QUAD: usize = 1 << 40;

struct WorkItem(usize, Option<(Vec<Arc<Shader>>, Option<Arc<GraphicsState>>)>);

// SAFETY: `GraphicsState` input elements point only into its own `names` and
// are only read after construction, as `super::make::Pending`'s are.
unsafe impl Send for WorkItem {}

pub struct WarmPlan {
    pub compute: Vec<usize>,
    pub graphics: Vec<usize>,
    pub index: WarmIndex,
}

/// Only the coordinator owns this table and writes the manifest. A worker
/// reports the actual D3D12 name alongside its original plan index.
pub struct WarmIndex {
    keys: Vec<String>,
    pub index_only: bool,
}

impl WarmIndex {
    fn key(&self, idx: usize) -> Option<Cow<'_, str>> {
        let key = self.keys.get(idx & !QUAD)?;
        Some(if idx & QUAD == 0 { Cow::Borrowed(key) } else { Cow::Owned(super::make::quad_key(key)) })
    }

    pub fn record(&self, idx: usize, name: &str) {
        let Some(key) = self.key(idx) else { return };
        if name == "-" {
            super::manifest::forget(&key);
            return;
        }
        if super::manifest::mode() == super::manifest::Mode::Verify
            && let Some(expected) = super::manifest::expected(&key)
        {
            super::manifest::verified(&key, &expected, Some(name));
        }
        super::manifest::note(&key, Some(name.to_owned()), false);
    }

    /// Skip only graphics whose actual driver blob still exists. The pack
    /// alone cannot tell us which game creation a host key belongs to.
    pub fn covered(&self, idx: usize) -> bool {
        super::manifest::mode() == super::manifest::Mode::On
            && self.key(idx).and_then(|key| super::manifest::expected(&key))
                .is_some_and(|name| super::blobs::on_disk(&name))
    }
}

pub fn manifest_id() -> Option<String> {
    super::manifest::fingerprint().map(|id| blake3::Hash::from_bytes(id).to_hex().to_string())
}

pub fn save_manifest() {
    match super::manifest::flush() {
        Some(Ok(entries)) => tracing::info!(entries, "warm: saved pipeline names for startup"),
        Some(Err(error)) => tracing::warn!(%error, "warm: could not persist startup index"),
        None => {}
    }
}

/// Windows reports both physical memory and system commit headroom.
/// Either one can be the limiting resource when starting a D3D12 process.
pub fn available_memory() -> Option<u64> {
    super::make::avail_memory_headroom().map(|(commit, physical)| commit.min(physical))
}

/// Makes the host device and probes the view limits as `prepare-shaders`
/// does, so translations and pipelines' names are those of `vodka run`.
pub fn init_gpu_for_warm() -> std::io::Result<()> {
    crate::shader_cache::prepare_host_for_cache();
    crate::host::offline_host()
        .map(|_| super::manifest::load())
        .ok_or_else(|| std::io::Error::other("cannot initialize the offline D3D12 device"))
}

/// Translates every stored shader container (`created-shaders.bin`) on
/// `threads` threads. Returns `(total, translated, failed)`.
pub fn translate_all_shaders(threads: usize) -> std::io::Result<(usize, usize, usize)> {
    let stored = super::created::containers();
    let containers: Vec<&[u8]> = stored.values().map(super::created::StoredShader::bytes).collect();
    let total = containers.len();
    if total == 0 {
        return Ok((0, 0, 0));
    }
    let workers = super::compile_slots(threads.clamp(1, 24).min(total));
    let next = AtomicUsize::new(0);
    let translated = AtomicUsize::new(0);
    let failed = AtomicUsize::new(0);
    std::thread::scope(|scope| -> std::io::Result<()> {
        for _ in 0..workers {
            super::worker_builder().spawn_scoped(scope, || {
                crate::host::disable_thread_power_throttling();
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(&container) = containers.get(index) else {
                        break;
                    };
                    match crate::shader_cache::warm_container(container) {
                        Ok(_) => {
                            translated.fetch_add(1, Ordering::Relaxed);
                        }
                        Err(e) => {
                            if failed.fetch_add(1, Ordering::Relaxed) < 5 {
                                tracing::warn!(error = %e, "warm: shader container failed to translate");
                            }
                        }
                    }
                }
            })?;
        }
        Ok(())
    })?;
    Ok((
        total,
        translated.load(Ordering::Relaxed),
        failed.load(Ordering::Relaxed),
    ))
}

const HISTORY: &str = "pipeline-usage-v1.txt";

/// Only the last session that reached the world is relevant to a resume.
/// Keep this optional hint independent of the portable pipeline lists.
pub(super) fn save_usage(dir: &Path, first_world: u64, entries: &[(String, u64, u64)]) -> std::io::Result<()> {
    static SAVING: Mutex<()> = Mutex::new(());
    if entries.is_empty() {
        return Ok(());
    }
    let _guard = SAVING.lock().unwrap_or_else(|e| e.into_inner());
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("{HISTORY}.{}.tmp", std::process::id()));
    let result = (|| {
        let mut out = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
        writeln!(out, "{first_world}")?;
        for (key, count, first) in entries {
            writeln!(out, "{key} {count} {first}")?;
        }
        out.flush()?;
        drop(out);
        std::fs::rename(&tmp, dir.join(HISTORY))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    result
}

// Lower tuples rank first. Frame numbers are guest ticks, independent of
// frame generation. Allow for a couple of queued frames at the first present.
type Priority = (bool, Reverse<u64>, u64);

fn priorities(history: &str, drawn: HashSet<String>) -> HashMap<String, Priority> {
    let mut hints: HashMap<_, _> = drawn
        .into_iter()
        .map(|key| (key, (true, Reverse(1), u64::MAX)))
        .collect();
    let mut lines = history.lines();
    let Some(world) = lines.next().and_then(|s| s.parse::<u64>().ok()) else {
        return hints;
    };
    let early = world.saturating_sub(2)..=world.saturating_add(900);
    for line in lines {
        let mut fields = line.split_whitespace();
        let Some(key) = fields.next() else { continue };
        let Some(count) = fields.next().and_then(|s| s.parse::<u64>().ok()) else {
            continue;
        };
        let Some(first) = fields.next().and_then(|s| s.parse::<u64>().ok()) else {
            continue;
        };
        if key.len() == 32 && key.bytes().all(|b| b.is_ascii_hexdigit()) && count != 0 && fields.next().is_none() {
            hints.insert(key.to_owned(), (!early.contains(&first), Reverse(count), first));
        }
    }
    hints
}

/// Compute work stays in its own queue. Within each queue, prefer what
/// the last session drew shortly after loading, then frequent, early uses.
/// With no history, preserve creation order including adjacent quad variants.
fn plan_for(list: &[super::created::Listed]) -> WarmPlan {
    let history = super::blobs::dir()
        .and_then(|dir| std::fs::read_to_string(dir.join(HISTORY)).ok())
        .unwrap_or_default();
    let hints = priorities(&history, super::created::drawn());
    let priority = |key: &str| hints.get(key).copied().unwrap_or((true, Reverse(0), u64::MAX));
    let with_variant = super::created::quads();
    let keys: Vec<_> = list.iter().map(super::created::Listed::key).collect();
    let target_sets: HashSet<String> = list
        .iter()
        .zip(&keys)
        .filter(|(_, key)| with_variant.contains(*key))
        .filter_map(|(listed, _)| Some(listed.graphics()?.target_set()))
        .collect();
    let mut compute = Vec::new();
    let mut graphics = Vec::new();
    for (idx, (listed, key)) in list.iter().zip(&keys).enumerate() {
        if matches!(listed.shaders.as_slice(), [("compute", _)]) {
            compute.push((priority(key), idx));
        } else {
            let variant = listed.graphics().is_some_and(|g| target_sets.contains(&g.target_set()));
            graphics.push((priority(key), idx));
            if variant {
                graphics.push((priority(&super::make::quad_key(key)), idx | QUAD));
            }
        }
    }
    compute.sort_by_key(|&(rank, _)| rank);
    graphics.sort_by_key(|&(rank, _)| rank);
    WarmPlan {
        compute: compute.into_iter().map(|(_, i)| i).collect(),
        graphics: graphics.into_iter().map(|(_, i)| i).collect(),
        index: WarmIndex { keys, index_only: false },
    }
}

pub fn build_warm_plan() -> WarmPlan {
    plan_for(&super::created::list())
}

/// Resolve the list on one thread: `Listed` shares decoded streams via Rc.
/// Only the resolved work crosses into the pool. Adjacent entries frequently
/// use the same shaders, but a whole run's translations would not fit in RAM.
pub fn run_worker(threads: usize, index_only: bool) -> std::io::Result<()> {
    init_gpu_for_warm()?;
    let list = super::created::list();
    let containers = super::created::containers();
    let mut recent = HashMap::new();
    let mut states = VecDeque::with_capacity(32);
    let resolve = |idx: usize| {
        let item = list.get(idx & !QUAD).and_then(|listed| {
            let shaders = listed
                .shaders
                .iter()
                .map(|&(stage, ref hash)| {
                    let key = (stage, hash);
                    if let Some(shader) = recent.get(&key) {
                        return Some(Arc::clone(shader));
                    }
                    let bytes = containers.get(hash)?.bytes();
                    let shader = super::shader_container(stage, hash.clone(), Cow::Borrowed(bytes));
                    if recent.len() >= 64 {
                        recent.clear();
                    }
                    recent.insert(key, Arc::clone(&shader));
                    Some(shader)
                })
                .collect::<Option<Vec<_>>>()?;
            // Listed stores only a weak reference to a decoded stream.
            // Keep a short history so adjacent jobs share it across lines.
            let graphics = listed.graphics();
            if let Some(state) = &graphics {
                if states.len() == 32 {
                    states.pop_front();
                }
                states.push_back(Arc::clone(state));
            }
            Some((shaders, graphics))
        });
        WorkItem(idx, item)
    };
    let threads = threads.clamp(1, 8);
    let result = serve(
        std::io::stdin().lock(),
        std::io::stdout(),
        threads,
        || super::compile_slots(threads),
        resolve,
        |job| compile(job, index_only),
    );
    super::blobs::flush_writer(Duration::from_secs(120));
    result
}

fn compile(WorkItem(idx, item): WorkItem, index_only: bool) -> char {
    let Some((shaders, graphics)) = item else { return 'E' };
    if shaders.iter().any(|s| super::left_out_on_amd(&s.hash)) {
        return 'S';
    }
    if shaders.is_empty() || super::skipped_shader(&shaders).is_some() {
        return 'E';
    }
    let host = || HostPipeline::new(&shaders, graphics.as_deref(), idx & QUAD != 0);
    let (made, passed) = if index_only {
        super::blobs::probe_graphics_name(host)
    } else {
        super::blobs::unless_on_disk_any(host)
    };
    if passed {
        'S'
    } else if made.is_some() {
        'C'
    } else {
        'E'
    }
}

/// Each line supplies more indices to the same pool. The coordinator can
/// replenish a single slot as soon as it reads its result. No line barrier.
/// Dropping the input sender on EOF releases all waiting threads.
fn serve(
    input: impl BufRead,
    output: impl Write + Send,
    threads: usize,
    slots: impl Fn() -> usize,
    mut resolve: impl FnMut(usize) -> WorkItem,
    build: impl Fn(WorkItem) -> char + Sync,
) -> std::io::Result<()> {
    use std::sync::mpsc;
    let output = Mutex::new(output);
    let identity = manifest_id();
    let mapping = identity.is_some();
    let (submit, work) = mpsc::sync_channel::<WorkItem>(threads);
    let work = Arc::new(Mutex::new(work));
    let (report, finished) = mpsc::channel::<std::io::Result<()>>();
    let receive = || finished.recv().map_err(std::io::Error::other)?;
    std::thread::scope(|scope| {
        for slot in 0..threads {
            let work = Arc::clone(&work);
            let report = report.clone();
            let output = &output;
            let build = &build;
            super::worker_builder().spawn_scoped(scope, move || {
                crate::host::disable_thread_power_throttling();
                super::blobs::waits_for_room();
                loop {
                    // Hold the receiver only while taking a job. Both the
                    // compilation and writing its reply run outside the lock.
                    let job = work.lock().unwrap_or_else(|e| e.into_inner()).recv();
                    let Ok(job) = job else { break };
                    let idx = job.0;
                    if mapping {
                        let _ = super::blobs::take_last_name();
                        let _ = super::samplers::take_run_own();
                    }
                    let started = Instant::now();
                    // A lost reply would leave the parent waiting forever.
                    let code = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| build(job))).unwrap_or('E');
                    let micros = started.elapsed().as_micros();
                    // Never wait on a cache lookup with the IPC lock held.
                    // A dash invalidates a run-specific or missing name. The
                    // coordinator cannot inspect a sibling's pending writes.
                    let name = if mapping && code != 'E' {
                        super::blobs::take_last_name().map(|name| {
                            if super::samplers::take_run_own() || !super::blobs::on_disk(&name) {
                                "-".to_owned()
                            } else {
                                name
                            }
                        })
                    } else {
                        None
                    };
                    let written = {
                        let mut out = output.lock().unwrap_or_else(|e| e.into_inner());
                        match name {
                            Some(name) => writeln!(out, "R {idx} {code} {micros} {slot} {name}"),
                            None => writeln!(out, "R {idx} {code} {micros} {slot}"),
                        }.and_then(|()| out.flush())
                    };
                    if report.send(written).is_err() {
                        break;
                    }
                }
            })?;
        }
        drop(work);
        drop(report);
        {
            let mut out = output.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(id) = identity {
            writeln!(out, "READY {id}")?;
        } else {
            writeln!(out, "READY")?;
        }
            out.flush()?;
        }
        let mut pending = 0;
        for line in input.lines() {
            for field in line?.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                let idx = field.parse::<usize>().map_err(std::io::Error::other)?;
                let job = resolve(idx);
                // Finish jobs already admitted if memory falls. Poll again
                // before admitting each new job, even on a long input line.
                while pending >= slots() {
                    receive()?;
                    pending -= 1;
                }
                submit
                    .send(job)
                    .map_err(|_| std::io::Error::other("warm pool closed"))?;
                pending += 1;
            }
        }
        drop(submit);
        for _ in 0..pending {
            receive()?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_world_beats_late_or_menu_work_then_frequency_and_first_use_break_ties() {
        let [a, b, c, d, e] = ["a", "b", "c", "d", "e"].map(|s| s.repeat(32));
        let text = format!("200\n{a} 4 210\n{b} 2 199\n{c} 800 1400\n{d} 4 350\n{e} 500 10\n");
        let hints = priorities(&text, HashSet::new());
        assert!(hints[&a] < hints[&d]);
        assert!(hints[&d] < hints[&b]);
        assert!(hints[&b] < hints[&c]);
        assert!(hints[&c] < hints[&e]);
    }

    #[test]
    fn legacy_draws_survive_missing_or_truncated_history() {
        let key = "b".repeat(32);
        let drawn = HashSet::from([key.clone()]);
        let hints = priorities(&format!("15\n{key} 22\ninvalid 100 20\n"), drawn.clone());
        assert_eq!(hints, priorities("", drawn));
        assert_eq!(hints[&key], (true, Reverse(1), u64::MAX));
    }

    #[test]
    fn names_are_bound_to_the_correct_creation_and_quad_variant() {
        let key = "a".repeat(32);
        let index = WarmIndex { keys: vec![key.clone()], index_only: false };
        assert_eq!(index.key(0).unwrap(), key);
        assert_eq!(index.key(QUAD).unwrap(), super::super::make::quad_key(&key));
        assert!(index.key(QUAD | 1).is_none());
    }

    fn dummy(index: usize) -> WorkItem {
        WorkItem(index, None)
    }

    #[test]
    fn a_free_slot_can_begin_the_next_line_before_a_slow_job_returns() {
        let mut output = Vec::new();
        let (release, resume) = std::sync::mpsc::channel();
        let resume = Mutex::new(resume);
        serve(
            &b"0,1\n2\n"[..],
            &mut output,
            2,
            || 2,
            dummy,
            |job| {
                match job.0 {
                    0 => {
                        if resume.lock().unwrap().recv_timeout(Duration::from_secs(3)).is_err() {
                            return 'E';
                        }
                    }
                    2 => release.send(()).unwrap(),
                    _ => {}
                }
                'C'
            },
        )
        .unwrap();
        let text = String::from_utf8(output).unwrap();
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some("READY"));
        let mut indices = Vec::new();
        for line in lines {
            let fields: Vec<_> = line.split_whitespace().collect();
            assert_eq!(fields.len(), 5);
            assert_eq!(fields[0], "R");
            assert_eq!(fields[2], "C");
            assert!(fields[3].parse::<u64>().is_ok());
            assert!(fields[4].parse::<usize>().unwrap() < 2);
            indices.push(fields[1]);
        }
        indices.sort_unstable();
        assert_eq!(indices, ["0", "1", "2"]);
    }

    #[test]
    fn memory_limits_can_drop_mid_line_and_eof_drains_all_work() {
        let mut output = Vec::new();
        let calls = std::cell::Cell::new(0);
        let done = AtomicUsize::new(0);
        let limit = || {
            calls.set(calls.get() + 1);
            if calls.get() <= 2 { 2 } else { 1 }
        };
        serve(&b"0,1,2,3,4"[..], &mut output, 2, limit, dummy, |job| {
            let previous = done.fetch_add(1, Ordering::SeqCst);
            if job.0 >= 2 && previous != job.0 { 'E' } else { 'S' }
        })
        .unwrap();
        let text = String::from_utf8(output).unwrap();
        assert!(calls.get() >= 5);
        assert_eq!(text.matches(" S ").count(), 5);
    }

    #[test]
    fn a_panicking_compile_still_replies_and_the_pool_can_drain() {
        let mut output = Vec::new();
        serve(
            &b"17\n18\n"[..],
            &mut output,
            1,
            || 1,
            dummy,
            |job| {
                assert_ne!(job.0, 17);
                'C'
            },
        )
        .unwrap();
        let text = String::from_utf8(output).unwrap();
        assert!(text.contains("R 17 E "));
        assert!(text.contains("R 18 C "));
    }

    #[test]
    fn worker_propagates_a_broken_output_and_invalid_input() {
        let mut ready_only = [0u8; 6];
        let result = serve(&b"1\n"[..], &mut ready_only[..], 2, || 2, dummy, |_| 'C');
        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::WriteZero);
        let result = serve(&b"1,bad\n"[..], std::io::sink(), 2, || 2, dummy, |_| 'C');
        assert!(result.is_err());
    }
}
