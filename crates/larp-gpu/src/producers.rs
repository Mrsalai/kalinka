//! Producer trace (`LARP_PRODUCER_TRACE=<folder>`): which of the title's
//! functions ask for what.
//!
//! Every draw, dispatch, indirect execution and copy the title records, and
//! every storage read it queues, is noted on the title's own thread with the
//! title's call stack, the programs bound at the time and the render phase
//! being recorded. Equal ones are counted together. The stack's offsets are
//! in the title's image, nearest frame first, so an entry names the engine
//! function that produced the work and everything above it.
//!
//! The stack walk costs microseconds a call, so commands are noted in one
//! frame of [`EVERY`] (`LARP_PRODUCER_EVERY`); storage reads always. Nothing
//! measured in such a run says anything about speed. `producers.tsv` in the
//! folder is written anew every ten seconds.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace;

use crate::object::This;

/// The title's frames kept, and the frames looked at for them (ours lie
/// between a command and the function that asked for it).
const DEPTH: usize = 20;
const WALK: usize = 48;
/// Frames from one traced frame to the next, unless asked otherwise.
const EVERY: u64 = 30;
const SAVE: Duration = Duration::from_secs(10);
const NO_PHASE: u32 = u32::MAX;
const SHARDS: usize = 32;

static ON: AtomicBool = AtomicBool::new(false);
/// Whether commands are noted now: the frame is a traced one.
static NOW: AtomicBool = AtomicBool::new(true);
static BASE: AtomicUsize = AtomicUsize::new(0);
static SIZE: AtomicUsize = AtomicUsize::new(0);
static STEP: AtomicU64 = AtomicU64::new(EVERY);
static ORDER: AtomicU64 = AtomicU64::new(0);
static FOLDER: OnceLock<PathBuf> = OnceLock::new();
static SAVED: Mutex<Option<Instant>> = Mutex::new(None);

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    kind: &'static str,
    /// What it was done with: a set of programs, a kind of read ([`NAMES`]).
    tag: u64,
    phase: u32,
    stack: [u32; DEPTH],
}

#[derive(Clone)]
struct Seen {
    count: u64,
    amount: u64,
    first: u64,
    last: u64,
    /// Its place among the commands of the frame it was first noted in.
    order: u64,
    args: [u64; 3],
}

static SEEN: [Mutex<Option<HashMap<Key, Seen>>>; SHARDS] = [const { Mutex::new(None) }; SHARDS];
static NAMES: RwLock<Option<HashMap<u64, String>>> = RwLock::new(None);

thread_local! {
    static PHASE: Cell<u32> = const { Cell::new(NO_PHASE) };
    /// The programs bound on each list this thread records.
    static BOUND: RefCell<HashMap<usize, u64>> = RefCell::new(HashMap::new());
}

#[inline]
pub fn on() -> bool {
    ON.load(Relaxed)
}

/// Starts the trace if the run asked for one. Call before the title runs,
/// with where its image lies.
pub fn start(base: usize, size: usize) {
    let Some(folder) = std::env::var_os("LARP_PRODUCER_TRACE").filter(|v| !v.is_empty()).map(PathBuf::from) else {
        return;
    };
    if let Err(e) = std::fs::create_dir_all(&folder) {
        tracing::error!("producer trace: off, {} cannot be made: {e}", folder.display());
        return;
    }
    if let Some(n) = std::env::var("LARP_PRODUCER_EVERY").ok().and_then(|v| v.trim().parse::<u64>().ok()) {
        STEP.store(n.max(1), Relaxed);
    }
    BASE.store(base, Relaxed);
    SIZE.store(size, Relaxed);
    tracing::info!(folder = %folder.display(), every = STEP.load(Relaxed), "producer trace: on, this run's timings mean nothing");
    let _ = FOLDER.set(folder);
    ON.store(true, Relaxed);
}

/// The calling thread records render phase `id` from now on; what it
/// recorded before.
pub fn phase(id: Option<u32>) -> Option<u32> {
    let before = PHASE.with(|p| p.replace(id.unwrap_or(NO_PHASE)));
    (before != NO_PHASE).then_some(before)
}

/// The offsets in the title's image among `frames`, nearest first.
fn title_frames(base: usize, size: usize, frames: &[*mut std::ffi::c_void]) -> [u32; DEPTH] {
    let mut out = [0; DEPTH];
    let inside = frames.iter().map(|&f| (f as usize).wrapping_sub(base)).filter(|&at| at < size);
    for (slot, at) in out.iter_mut().zip(inside) {
        *slot = at as u32;
    }
    out
}

fn name(tag: u64, text: impl FnOnce() -> String) {
    if NAMES.read().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|n| n.contains_key(&tag)) {
        return;
    }
    let text = text();
    NAMES.write().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().entry(tag).or_insert(text);
}

fn note(kind: &'static str, tag: u64, amount: u64, args: [u64; 3]) {
    let mut frames = [std::ptr::null_mut(); WALK];
    // SAFETY: room for the frames asked for.
    let n = unsafe { RtlCaptureStackBackTrace(1, WALK as u32, frames.as_mut_ptr(), std::ptr::null_mut()) };
    let stack = title_frames(BASE.load(Relaxed), SIZE.load(Relaxed), &frames[..usize::from(n)]);
    let frame = crate::frame::current();
    let key = Key { kind, tag, phase: PHASE.with(Cell::get), stack };
    let shard = stack.iter().fold(tag, |h, &s| (h.rotate_left(5) ^ u64::from(s)).wrapping_mul(0x517c_c1b7_2722_0a95));
    let mut map = SEEN[(shard >> 59) as usize % SHARDS].lock().unwrap_or_else(|e| e.into_inner());
    let seen = map.get_or_insert_default().entry(key).or_insert_with(|| Seen {
        count: 0,
        amount: 0,
        first: frame,
        last: frame,
        order: ORDER.fetch_add(1, Relaxed),
        args,
    });
    seen.count += 1;
    seen.amount += amount;
    seen.last = frame;
}

/// A list method the title called on `list`, by its name here and its
/// arguments. Only those that bind programs or run something count.
pub(crate) fn call(method: &'static str, list: This, args: &[u64]) {
    let bound = || BOUND.with_borrow(|b| b.get(&(list as usize)).copied().unwrap_or(0));
    let arg = |i: usize| args.get(i).copied().unwrap_or(0);
    match method {
        "set_pipeline" => {
            let tag = crate::pipeline::programs(arg(0) as This, name);
            BOUND.with_borrow_mut(|b| b.insert(list as usize, tag));
        }
        "draw" | "draw_indexed" | "dispatch" | "dispatch_x" | "dispatch_mesh" | "dispatch_mesh_x" if NOW.load(Relaxed) => {
            note(method, bound(), 0, [arg(0), arg(1), arg(2)]);
        }
        "execute_indirect" if NOW.load(Relaxed) => note(method, bound(), 0, [arg(1), arg(3), 0]),
        "copy_buffer_region" if NOW.load(Relaxed) => note(method, 0, arg(4), [arg(4), 0, 0]),
        "copy_memory" if NOW.load(Relaxed) => note(method, 0, arg(2), [arg(2), 0, 0]),
        "copy_resource" | "copy_resource_x" | "copy_texture_region" | "resolve" | "clear_rtv" | "clear_dsv"
            if NOW.load(Relaxed) =>
        {
            note(method, 0, 0, [0; 3]);
        }
        _ => {}
    }
}

/// A storage read the title queued: what it is in words (`what`, the same
/// for equal `tag`s), the bytes it reads and writes.
pub fn storage(tag: u64, what: impl FnOnce() -> String, source: u64, destination: u64) {
    // Apart from the programs' tags.
    let tag = tag | 1 << 63;
    name(tag, what);
    note("storage_read", tag, destination, [source, destination, 0]);
}

/// Frame `n` begins.
pub(crate) fn frame(n: u64) {
    if !on() {
        return;
    }
    let traced = n.is_multiple_of(STEP.load(Relaxed));
    if traced {
        ORDER.store(0, Relaxed);
    }
    NOW.store(traced, Relaxed);
    let due = {
        let mut saved = SAVED.lock().unwrap_or_else(|e| e.into_inner());
        let due = saved.is_none_or(|at| at.elapsed() >= SAVE);
        if due {
            *saved = Some(Instant::now());
        }
        due
    };
    if due {
        let _ = std::thread::Builder::new().name("producer trace".into()).spawn(move || save(n));
    }
}

fn save(frame: u64) {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(folder) = FOLDER.get() else { return };
    let mut rows: Vec<(Key, Seen)> = Vec::new();
    for shard in &SEEN {
        let map = shard.lock().unwrap_or_else(|e| e.into_inner());
        rows.extend(map.iter().flatten().map(|(k, s)| (k.clone(), s.clone())));
    }
    rows.sort_by_key(|(_, s)| (s.first, s.order));
    let mut out = String::from("kind\tphase\tcount\tamount\tfirst_frame\tlast_frame\torder\targs\tprograms\tstack\n");
    {
        let names = NAMES.read().unwrap_or_else(|e| e.into_inner());
        for (k, s) in &rows {
            let phase = if k.phase == NO_PHASE { String::new() } else { k.phase.to_string() };
            let programs = names.as_ref().and_then(|n| n.get(&k.tag)).map_or("", String::as_str);
            let _ = write!(
                out,
                "{}\t{phase}\t{}\t{}\t{}\t{}\t{}\t{},{},{}\t{programs}\t",
                k.kind, s.count, s.amount, s.first, s.last, s.order, s.args[0], s.args[1], s.args[2]
            );
            for (i, at) in k.stack.iter().take_while(|&&at| at != 0).enumerate() {
                let _ = write!(out, "{}{at:08X}", if i == 0 { "" } else { "<" });
            }
            out.push('\n');
        }
    }
    let (new, file) = (folder.join("producers.new"), folder.join("producers.tsv"));
    match std::fs::write(&new, out).and_then(|()| std::fs::rename(&new, &file)) {
        Ok(()) => tracing::info!(frame, entries = rows.len(), "producer trace: saved"),
        Err(e) => tracing::warn!("producer trace: {} not written: {e}", file.display()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_titles_frames_in_order() {
        let at = |v: usize| v as *mut std::ffi::c_void;
        let frames = [at(0x10), at(0x1_4000), at(0x9_0000), at(0x1_5000), at(0x2_0000), at(0x1_FFFF)];
        let got = title_frames(0x1_0000, 0x1_0000, &frames);
        assert_eq!(got[..4], [0x4000, 0x5000, 0xFFFF, 0]);
    }

    #[test]
    fn phases_nest() {
        assert_eq!(phase(Some(19)), None);
        assert_eq!(phase(Some(1)), Some(19));
        assert_eq!(phase(None), Some(1));
        assert_eq!(phase(None), None);
    }
}
