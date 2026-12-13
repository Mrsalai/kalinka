//! Offline multi-process pipeline compilation and shader pre-translation
//! (`vodka warm`): the pipelines of the title's creations in earlier runs
//! (`created-pipelines.bin`) are made for their blobs alone, as the menu's
//! hold makes them (`super::make`), so a run after finds them on disk.

use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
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
unsafe impl Sync for WorkItem {}

pub struct WarmPlan {
    pub compute: Vec<usize>,
    pub graphics: Vec<usize>,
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
        .map(|_| ())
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
    }
}

pub fn build_warm_plan() -> WarmPlan {
    plan_for(&super::created::list())
}

/// A worker process: reads comma-separated batches of plan indices from
/// stdin, makes those whose blob is not on disk on `threads` threads,
/// answers `R <idx> <S|C|E> <ms>` for each and `DONE` for each batch on
/// stdout, and lets the blobs' writer finish at the end of its input.
pub fn run_worker(threads: usize) -> std::io::Result<()> {
    init_gpu_for_warm()?;
    let list = super::created::list();
    let containers = super::created::containers();
    let worker_threads = threads.clamp(1, 8);
    let stdin = std::io::stdin();
    let out_lock = Mutex::new(());
    println!("READY");
    let _ = std::io::stdout().flush();

    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        // HostPipeline loads translations via the same content-addressed
        // cache populated by phase 1. Keep only this batch's live objects,
        // including translated DXIL, parsed metadata and replacement plans.
        let mut batch = HashMap::new();
        let mut resolved: Vec<WorkItem> = Vec::new();
        for tok in trimmed.split(',') {
            let Ok(idx) = tok.trim().parse::<usize>() else { continue };
            let item = list.get(idx & !QUAD).and_then(|listed| {
                let shaders: Vec<Arc<Shader>> = listed
                    .shaders
                    .iter()
                    .map(|&(stage, ref hash)| {
                        let bytes = containers.get(hash)?.bytes();
                        let shader = batch
                            .entry((stage, hash))
                            .or_insert_with(|| super::shader_container(stage, hash.clone(), Cow::Borrowed(bytes)));
                        Some(Arc::clone(shader))
                    })
                    .collect::<Option<_>>()?;
                Some((shaders, listed.graphics()))
            });
            resolved.push(WorkItem(idx, item));
        }
        let next = AtomicUsize::new(0);
        let active = super::compile_slots(worker_threads).min(resolved.len());
        std::thread::scope(|scope| -> std::io::Result<()> {
            for _ in 0..active {
                super::worker_builder().spawn_scoped(scope, || {
                    super::blobs::waits_for_room();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(WorkItem(idx, item)) = resolved.get(i) else {
                            break;
                        };
                        let quad = idx & QUAD != 0;
                        let (code, ms) = match item {
                            Some((shaders, _)) if shaders.iter().any(|s| super::left_out_on_amd(&s.hash)) => ('S', 0),
                            Some((shaders, graphics))
                                if !shaders.is_empty() && super::skipped_shader(shaders).is_none() =>
                            {
                                let began = Instant::now();
                                let (made, passed) = super::blobs::unless_on_disk_any(|| {
                                    HostPipeline::new(shaders, graphics.as_deref(), quad)
                                });
                                let ok = made.is_some();
                                drop(made);
                                let ms = began.elapsed().as_millis() as u64;
                                if passed {
                                    ('S', ms)
                                } else if ok {
                                    ('C', ms)
                                } else {
                                    ('E', ms)
                                }
                            }
                            _ => ('E', 0),
                        };
                        let _g = out_lock.lock().unwrap_or_else(|e| e.into_inner());
                        let mut w = std::io::stdout().lock();
                        let _ = writeln!(w, "R {idx} {code} {ms}");
                        let _ = w.flush();
                    }
                })?;
            }
            Ok(())
        })?;
        let _g = out_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut w = std::io::stdout().lock();
        let _ = writeln!(w, "DONE");
        let _ = w.flush();
    }
    super::blobs::flush_writer(Duration::from_secs(120));
    Ok(())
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
}
