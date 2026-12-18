//! What still depends on the console's shared memory (`LARP_LEDGER=<folder>`).
//!
//! Every resource the title creates is entered with its place in title
//! memory and the title functions that asked for it. Every copy the layer
//! makes of title memory for the card (`crate::host::read_title` and the
//! fills put off to a submission) is then looked up by its address: which
//! resource it is of, or which kind of memory holds none, and which code of
//! ours made the copy. A part of the plan is finished when its rows here
//! are gone.
//!
//! `resources.tsv` holds the classes of resources (kind, use, asking
//! functions) of the whole run; `copies.tsv` a block of rows for each
//! report of the flush log, with its frames. Runs with it say nothing about
//! speed.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::io::Write as _;
use std::panic::Location;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, RwLock};

/// The nearest functions of the title kept of who asked.
const DEPTH: usize = 7;

static ON: AtomicBool = AtomicBool::new(false);
static IMAGE: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static FOLDER: OnceLock<PathBuf> = OnceLock::new();

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    kind: &'static str,
    what: String,
    stack: [u32; DEPTH],
}

#[derive(Default)]
struct Seen {
    made: u64,
    bytes: u64,
    largest: u64,
}

#[derive(Default)]
struct Ledger {
    ids: HashMap<Key, u32>,
    classes: Vec<(Key, Seen)>,
    /// By where they start: their end and class. One made over others
    /// replaces them (the title reuses memory without a word).
    held: BTreeMap<u64, (u64, u32)>,
}

static LEDGER: RwLock<Option<Ledger>> = RwLock::new(None);

/// The kind of the per-frame heap's allocations.
pub const TRANSIENT: &str = "per frame";

/// A copy's class of resource (or none), kind of memory, and our code.
type From = (Option<u32>, &'static str, &'static str, u32);
const SHARDS: usize = 16;
static COPIES: [Mutex<Option<HashMap<From, (u64, u64)>>>; SHARDS] = [const { Mutex::new(None) }; SHARDS];

#[inline]
pub fn on() -> bool {
    ON.load(Relaxed)
}

/// The title's image is at `base`, `size` bytes.
pub fn start(base: usize, size: usize) {
    let Some(folder) = std::env::var_os("LARP_LEDGER").filter(|v| !v.is_empty()).map(PathBuf::from) else { return };
    if let Err(error) = std::fs::create_dir_all(&folder) {
        tracing::error!(%error, "memory ledger: off, its folder cannot be made");
        return;
    }
    IMAGE[0].store(base, Relaxed);
    IMAGE[1].store(size, Relaxed);
    tracing::info!(folder = %folder.display(), "memory ledger: on, this run's timings mean nothing");
    let _ = FOLDER.set(folder);
    ON.store(true, Relaxed);
}

fn stack() -> [u32; DEPTH] {
    use windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace;
    let mut frames = [std::ptr::null_mut(); 40];
    // SAFETY: room for that many frames of this thread's own stack.
    let n = unsafe { RtlCaptureStackBackTrace(1, 40, frames.as_mut_ptr(), std::ptr::null_mut()) };
    let (base, size) = (IMAGE[0].load(Relaxed), IMAGE[1].load(Relaxed));
    let mut out = [0; DEPTH];
    let inside = frames[..usize::from(n)].iter().map(|&f| (f as usize).wrapping_sub(base)).filter(|&at| at < size);
    for (slot, at) in out.iter_mut().zip(inside) {
        *slot = at as u32;
    }
    out
}

/// The title made a resource of `size` bytes at `address` (0: none of its
/// memory).
pub fn made(kind: &'static str, address: u64, size: u64, what: impl FnOnce() -> String) {
    if !on() {
        return;
    }
    let key = Key { kind, what: what(), stack: stack() };
    let mut ledger = LEDGER.write().unwrap_or_else(|e| e.into_inner());
    let l = ledger.get_or_insert_default();
    let id = *l.ids.entry(key).or_insert_with_key(|key| {
        l.classes.push((key.clone(), Seen::default()));
        l.classes.len() as u32 - 1
    });
    let seen = &mut l.classes[id as usize].1;
    seen.made += 1;
    seen.bytes += size;
    seen.largest = seen.largest.max(size);
    if address == 0 || size == 0 {
        return;
    }
    let end = address + size;
    let before = l.held.range(..address).next_back().filter(|(_, e)| e.0 > address).map(|(&at, _)| at);
    let over: Vec<u64> = before.into_iter().chain(l.held.range(address..end).map(|(&at, _)| at)).collect();
    for at in over {
        l.held.remove(&at);
    }
    l.held.insert(address, (end, id));
}

/// What a place in the graphics heap belongs to, and whether a constant
/// buffer view can start there.
type Part = fn(u64) -> Option<&'static str>;
static PARTS: OnceLock<Part> = OnceLock::new();

/// Names the graphics heap's parts.
pub fn parts(part: Part) {
    let _ = PARTS.set(part);
}

fn memory(at: usize, len: usize) -> &'static str {
    if let Some(name) = PARTS.get().and_then(|p| p(at as u64)) {
        return name;
    }
    if crate::pieces::holds(at as u64, 1) {
        "piece"
    } else if crate::regions::in_wc_heap(at, 0) {
        "write-combined heap"
    } else if crate::pager::in_arena(at, 1) {
        "streaming arena"
    } else if crate::regions::in_coherent(at, 0) {
        "coherent"
    } else if crate::regions::in_graphics_heap(at, at + len.max(1)) {
        "graphics heap"
    } else {
        "other"
    }
}

/// `len` bytes of title memory at `src` are copied for the card, by `by`.
pub(crate) fn copied(src: usize, len: usize, by: &'static Location<'static>) {
    if !on() || len == 0 {
        return;
    }
    let class = {
        let ledger = LEDGER.read().unwrap_or_else(|e| e.into_inner());
        ledger.as_ref().and_then(|l| {
            let (&start, &(end, class)) = l.held.range(..=src as u64).next_back()?;
            let transient = l.classes[class as usize].0.kind == TRANSIENT;
            (end > src as u64).then_some((class, transient.then_some(src as u64 - start)))
        })
    };
    // (Of an allocation of the per-frame heap: where in it.)
    let place = match class.and_then(|c| c.1) {
        None => memory(src, len),
        Some(0) => "per frame, its start",
        Some(at) if at % 256 == 0 => "per frame, inside on 256",
        Some(_) => "per frame, inside",
    };
    let class = class.map(|c| c.0);
    let from = (class, place, by.file(), by.line());
    let shard = (class.unwrap_or(u32::MAX) ^ by.line()) as usize % SHARDS;
    let mut copies = COPIES[shard].lock().unwrap_or_else(|e| e.into_inner());
    let c = copies.get_or_insert_default().entry(from).or_default();
    (c.0, c.1) = (c.0 + 1, c.1 + len as u64);
}

/// Writes what was seen since the last call.
pub(crate) fn report(frames: u64) {
    static REPORTS: AtomicUsize = AtomicUsize::new(0);
    let Some(folder) = FOLDER.get() else { return };
    let report = REPORTS.fetch_add(1, Relaxed);
    let mut rows = String::new();
    if report == 0 {
        rows.push_str("report\tframes\tclass\tmemory\tby\tcopies\tbytes\n");
    }
    for shard in &COPIES {
        let taken = std::mem::take(&mut *shard.lock().unwrap_or_else(|e| e.into_inner()));
        for ((class, memory, file, line), (n, bytes)) in taken.into_iter().flatten() {
            let class = class.map_or("-".into(), |c| c.to_string());
            let file = file.rsplit(['/', '\\']).next().unwrap_or(file);
            let _ = writeln!(rows, "{report}\t{frames}\t{class}\t{memory}\t{file}:{line}\t{n}\t{bytes}");
        }
    }
    let mut classes = String::from("class\tkind\twhat\tmade\tlive\tlive_bytes\tbytes\tlargest\tasked_by\n");
    {
        let ledger = LEDGER.read().unwrap_or_else(|e| e.into_inner());
        let Some(l) = ledger.as_ref() else { return };
        let mut live = vec![(0u64, 0u64); l.classes.len()];
        for (&at, &(end, class)) in &l.held {
            let c = &mut live[class as usize];
            (c.0, c.1) = (c.0 + 1, c.1 + end - at);
        }
        for (i, (key, seen)) in l.classes.iter().enumerate() {
            let stack: Vec<String> = key.stack.iter().filter(|&&s| s != 0).map(|s| format!("{s:08X}")).collect();
            let (n, held) = live[i];
            let _ = writeln!(
                classes,
                "{i}\t{}\t{}\t{}\t{n}\t{held}\t{}\t{}\t{}",
                key.kind,
                key.what,
                seen.made,
                seen.bytes,
                seen.largest,
                stack.join(" ")
            );
        }
    }
    let written = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(folder.join("copies.tsv"))
        .and_then(|mut f| f.write_all(rows.as_bytes()))
        .and_then(|()| std::fs::write(folder.join("resources.tsv"), classes));
    if let Err(error) = written {
        tracing::warn!(%error, "memory ledger: not written");
    }
}

#[test]
fn a_resource_made_over_others_replaces_them() {
    ON.store(true, Relaxed);
    made("buffer", 0x1000, 0x100, || "a".into());
    made("buffer", 0x1100, 0x100, || "b".into());
    made("buffer", 0x10C0, 0x80, || "c".into());
    ON.store(false, Relaxed);
    let ledger = LEDGER.read().unwrap();
    let l = ledger.as_ref().unwrap();
    let held: Vec<_> = l.held.iter().map(|(&at, &(end, c))| (at, end, l.classes[c as usize].0.what.as_str())).collect();
    assert_eq!(held, [(0x10C0, 0x1140, "c")]);
}
