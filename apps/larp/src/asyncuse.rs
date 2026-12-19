//! Which of the engine's render phases use async compute
//! (`LARP_ASYNC_LOG=1`, with the title's five recording threads, which is
//! where it is on).
//!
//! A phase is recorded by one thread as one task, with a context for graphics
//! and one for compute. Whether a feature runs on the compute one is asked of
//! `0522DDA0(features)`, by a bit each, but a phase may also go by an answer
//! kept from before. So two things are noted for each: what it asked, and
//! whether work was recorded in its compute context (the byte at +0x121A4,
//! cleared where the context is begun). Every thirty seconds the log has a
//! line for each phase that did either, and how many such tasks ran at once:
//! what a pool of compute contexts shared by the threads would need.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Acquire};
use std::time::Instant;

use crate::compute::get;

const ASKED: usize = 0x522_DDA0;
/// push rsi; sub rsp, 20h
const ENTRY: &[u8] = &[0x56, 0x48, 0x83, 0xEC, 0x20];
/// The places of contexts still free, a bit each: in a texture's record of its
/// layouts (12 for all contexts), and of the compute contexts alone (6).
const FREE: [usize; 2] = [0x75E_7EB8, 0x75E_7C15];
/// Whether something was recorded in a context since it was begun.
const USED: usize = 0x1_21A4;

static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_ASYNC_LOG").is_ok_and(|v| v.trim() == "1"))
}

thread_local! {
    /// In a task: the features asked for with the answer yes, and with no.
    static ASKS: Cell<Option<[u32; 2]>> = const { Cell::new(None) };
}

#[derive(Default)]
struct Phase {
    tasks: u64,
    /// With work in the compute context, and those of them that had not asked.
    used: u64,
    unasked: u64,
    asked: [u32; 2],
    ms: f64,
}

#[derive(Default)]
struct Seen {
    since: Option<Instant>,
    /// By number and function.
    phases: BTreeMap<(u32, usize), Phase>,
    /// Asked outside of any task, with yes and with no.
    outside: [u32; 2],
    /// Begin and end of the tasks that used compute.
    spans: Vec<[Instant; 2]>,
}
static SEEN: Mutex<Seen> = Mutex::new(Seen { since: None, phases: BTreeMap::new(), outside: [0; 2], spans: Vec::new() });

fn seen() -> std::sync::MutexGuard<'static, Seen> {
    SEEN.lock().unwrap_or_else(|e| e.into_inner())
}

extern "system" fn asked(features: u32) -> u8 {
    // SAFETY: the engine's function, called as it calls it.
    let answer = unsafe {
        let original: extern "system" fn(u32) -> u8 = std::mem::transmute(ORIGINAL.load(Acquire));
        original(features)
    };
    let of = usize::from(answer == 0);
    match ASKS.get() {
        Some(mut asks) => {
            asks[of] |= features;
            ASKS.set(Some(asks));
        }
        None => seen().outside[of] |= features,
    }
    answer
}

/// The most of `spans` that ran at one time.
fn at_once(spans: &[[Instant; 2]]) -> usize {
    let mut edges: Vec<_> = spans.iter().flat_map(|s| [(s[0], 1i32), (s[1], -1)]).collect();
    // (One that ends as another begins has let go of its context.)
    edges.sort();
    let mut now = 0;
    edges.iter().map(|e| { now += e.1; now }).max().unwrap_or(0) as usize
}

/// Runs a task of the recording threads: `phase` its object (+8 its function,
/// +0x1C its number), `compute` the context for compute, if it has one.
///
/// # Safety
/// The engine's task, right where it would be run.
pub unsafe fn task(base: usize, phase: usize, compute: usize, run: impl FnOnce() -> u64) -> u64 {
    if !on() || phase == 0 {
        return run();
    }
    // SAFETY: the caller's phase, which lives as long as the title runs.
    let key = unsafe { (get::<u32>(phase + 0x1C), get::<usize>(phase + 8).wrapping_sub(base)) };
    let start = Instant::now();
    ASKS.set(Some([0; 2]));
    let result = run();
    let end = Instant::now();
    let asks = ASKS.take().unwrap_or_default();
    // SAFETY: the context of this thread, which goes on to its next task after this.
    let used = compute != 0 && unsafe { get::<u8>(compute + USED) } != 0;
    let mut seen = seen();
    let p = seen.phases.entry(key).or_default();
    p.tasks += 1;
    p.used += u64::from(used);
    p.unasked += u64::from(used && asks[0] == 0);
    (p.asked[0], p.asked[1]) = (p.asked[0] | asks[0], p.asked[1] | asks[1]);
    p.ms += (end - start).as_secs_f64() * 1e3;
    if used || asks[0] != 0 {
        seen.spans.push([start, end]);
    }
    if seen.since.get_or_insert(start).elapsed().as_secs() >= 30 {
        // SAFETY: the engine's two masks, in the image.
        let free = unsafe { [u32::from(get::<u16>(base + FREE[0])), u32::from(get::<u8>(base + FREE[1]))] };
        report(&mut seen, free.map(u32::count_ones));
    }
    result
}

fn report(seen: &mut Seen, [places, compute]: [u32; 2]) {
    seen.since = Some(Instant::now());
    let spans = std::mem::take(&mut seen.spans);
    tracing::info!(
        "async compute: {} tasks asked for it or used it, at most {} at once; asked outside of tasks, yes {:#x}, no {:#x}; places \
         free for contexts {places} of 12, for compute contexts {compute} of 6",
        spans.len(), at_once(&spans), seen.outside[0], seen.outside[1]
    );
    let all = std::mem::take(&mut seen.phases);
    let idle: String = all.iter().filter(|(_, p)| p.used == 0 && p.asked == [0; 2]).map(|((id, _), _)| format!(" {id}")).collect();
    for ((id, function), p) in all.iter().filter(|(_, p)| p.used != 0 || p.asked != [0; 2]) {
        tracing::info!(
            "async compute: phase {id} (title+{function:#x}): {} tasks of {:.2} ms, {} used it ({} without asking), asked with yes {:#x}, with no {:#x}",
            p.tasks, p.ms / p.tasks as f64, p.used, p.unasked, p.asked[0], p.asked[1]
        );
    }
    tracing::info!("async compute: phases that neither asked nor used it:{idle}");
}

/// Call before the title runs.
pub fn install(hash: &str, base: usize) {
    if !on() {
        return;
    }
    if !hash.eq_ignore_ascii_case(crate::flush::BUILD) {
        tracing::warn!("async compute: no log, another build");
        return;
    }
    // SAFETY: an offset of this exact image, whose bytes are compared first;
    // no title code runs yet.
    match unsafe { larp_loader::detour(base + ASKED, ENTRY, &[], asked as *const () as usize, &ORIGINAL) } {
        Ok(()) => tracing::info!("async compute: the phases that use it are noted"),
        Err(e) => tracing::error!("async compute: no log: title+{ASKED:#x}: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn tasks_at_once_are_counted_by_their_times() {
        let t = Instant::now();
        let span = |a, b| [t + Duration::from_millis(a), t + Duration::from_millis(b)];
        assert_eq!(at_once(&[]), 0);
        assert_eq!(at_once(&[span(0, 2), span(2, 4), span(4, 5)]), 1, "one after the other");
        assert_eq!(at_once(&[span(0, 5), span(1, 3), span(2, 4), span(6, 7)]), 3);
    }
}
