//! What each command list of the title costs to translate
//! (`LARP_LIST_COST=<folder>`): by the engine code that opens it, the render
//! phases recorded into it and the kind of call.
//!
//! A submission waits until the last of its lists is translated. This says
//! which list that is, how long it took and what in it took the time, so the
//! lists worth recording natively can be named instead of guessed.
//!
//! A list is named by the title's return addresses at its reset. Its phase
//! changes travel in its stream ([`Front`'s marker]), so a call is counted to
//! the phase that made it. Each call's time is two reads of the processor's
//! clock. Every ten seconds `lists.tsv` and `calls.tsv` are written anew with
//! those ten seconds alone.
//!
//! `repeats.tsv` says what of the work is the same again: the raw views binds
//! make, by place and by when an equal one was made last ([`raw_view`]), and
//! the draws and dispatches by what was set since the one before them.
//!
//! [`Front`'s marker]: marker

use std::cell::Cell;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// The title's frames a list is named by, and the frames looked at for them.
const DEPTH: usize = 6;
const WALK: usize = 32;
const SAVE: Duration = Duration::from_secs(10);
/// No phase: the list's calls were not made inside one.
pub(crate) const NONE: u32 = u32::MAX;
/// The kinds of call counted apart; a stream's calls have fewer.
const KINDS: usize = 64;

static ON: AtomicBool = AtomicBool::new(false);
static IMAGE: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static FOLDER: OnceLock<PathBuf> = OnceLock::new();

thread_local! {
    static PHASE: Cell<u32> = const { Cell::new(NONE) };
}

#[inline]
pub fn on() -> bool {
    ON.load(Relaxed)
}

/// Starts the count if the run asked for one. Call before the title runs,
/// with where its image lies.
pub fn start(base: usize, size: usize) {
    let Some(folder) = std::env::var_os("LARP_LIST_COST").filter(|v| !v.is_empty()).map(PathBuf::from) else {
        return;
    };
    if let Err(e) = std::fs::create_dir_all(&folder) {
        tracing::error!("list cost: off, {} cannot be made: {e}", folder.display());
        return;
    }
    IMAGE[0].store(base, Relaxed);
    IMAGE[1].store(size, Relaxed);
    tracing::info!(folder = %folder.display(), "list cost: on");
    let _ = FOLDER.set(folder);
    ON.store(true, Relaxed);
}

/// Whether the title's render phases are to be told ([`phase`]).
pub fn phases() -> bool {
    on() || crate::timeline::asked()
}

/// The phase recorded on this thread now.
pub(crate) fn now() -> u32 {
    PHASE.with(Cell::get)
}

/// The calling thread records render phase `id` from now on; what it
/// recorded before.
pub fn phase(id: Option<u32>) -> Option<u32> {
    let before = PHASE.with(|p| p.replace(id.unwrap_or(NONE)));
    (before != NONE).then_some(before)
}

/// The phase to write into a stream whose last one was `last`, if another
/// one is recorded now.
#[inline]
pub(crate) fn marker(last: u32) -> Option<u32> {
    if !on() {
        return None;
    }
    let now = PHASE.with(Cell::get);
    (now != last).then_some(now)
}

type Name = [u32; DEPTH];

/// One recording's costs.
pub(crate) struct Cost {
    name: Name,
    opened: Instant,
    phase: AtomicU32,
    /// What was set since the last draw or dispatch ([`Meter::call`]).
    set: AtomicU32,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    /// When its translation began and ended.
    began: Option<Instant>,
    ended: Option<Instant>,
    /// Calls and cycles by phase and kind.
    spent: HashMap<(u32, u8), (u64, u64)>,
}

impl Cost {
    /// The costs of the next part of the same list, opened now.
    pub(crate) fn again(&self) -> Arc<Cost> {
        Arc::new(Cost {
            name: self.name,
            opened: Instant::now(),
            phase: AtomicU32::new(NONE),
            set: AtomicU32::new(0),
            inner: Mutex::default(),
        })
    }
}

fn held<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A list is opened on this thread of the title's.
pub(crate) fn opened() -> Option<Arc<Cost>> {
    if !on() {
        return None;
    }
    let mut frames = [std::ptr::null_mut(); WALK];
    // SAFETY: room for the frames asked for.
    let n = unsafe {
        windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace(
            1,
            WALK as u32,
            frames.as_mut_ptr(),
            std::ptr::null_mut(),
        )
    };
    let (base, size) = (IMAGE[0].load(Relaxed), IMAGE[1].load(Relaxed));
    let mut name = [0; DEPTH];
    let inside = frames[..usize::from(n)].iter().map(|&f| (f as usize).wrapping_sub(base)).filter(|&at| at < size);
    for (slot, at) in name.iter_mut().zip(inside) {
        *slot = at as u32;
    }
    Some(Arc::new(Cost { name, opened: Instant::now(), phase: AtomicU32::new(NONE), set: AtomicU32::new(0), inner: Mutex::default() }))
}

#[inline]
fn clock() -> u64 {
    // SAFETY: every processor the title runs on has it.
    unsafe { core::arch::x86_64::_rdtsc() }
}

/// Cycles of [`clock`] a second, measured over the run.
fn rate() -> f64 {
    static FIRST: OnceLock<(Instant, u64)> = OnceLock::new();
    let first = FIRST.get_or_init(|| (Instant::now(), clock()));
    let s = first.0.elapsed().as_secs_f64();
    if s < 0.01 { 3e9 } else { (clock() - first.1) as f64 / s }
}

/// Times the calls of one chunk: each ends where the next begins.
pub(crate) struct Meter<'a> {
    cost: &'a Cost,
    phase: u32,
    kind: u8,
    from: u64,
    set: u32,
    runs: HashMap<(u8, u32), u64>,
    spent: [(u64, u64); KINDS],
}

/// A call's class for [`Meter::call`]: it draws or dispatches.
pub(crate) const RUN: u32 = 1 << 31;
/// What a call sets, a bit each.
const SETS: [&str; 7] = ["pipeline", "table", "constants", "root view", "buffers", "targets", "barrier"];

impl<'a> Meter<'a> {
    pub(crate) fn begin(cost: &'a Cost) -> Self {
        held(&cost.inner).began.get_or_insert_with(Instant::now);
        Meter { cost, phase: cost.phase.load(Relaxed), kind: KINDS as u8, from: clock(), set: cost.set.load(Relaxed), runs: HashMap::new(), spent: [(0, 0); KINDS] }
    }

    fn end_call(&mut self) {
        let now = clock();
        if let Some(s) = self.spent.get_mut(usize::from(self.kind)) {
            (s.0, s.1) = (s.0 + 1, s.1 + now.wrapping_sub(self.from));
        }
        self.from = now;
    }

    /// The call of kind `op` begins; `class`: [`RUN`], or what it sets.
    #[inline]
    pub(crate) fn call(&mut self, op: u64, class: u32) {
        self.end_call();
        self.kind = op.min(KINDS as u64 - 1) as u8;
        if class == RUN {
            *self.runs.entry((self.kind, std::mem::take(&mut self.set))).or_default() += 1;
        } else {
            self.set |= class;
        }
    }

    /// The calls from here on are of phase `id`.
    pub(crate) fn phase(&mut self, id: u32) {
        self.kind = KINDS as u8;
        self.put();
        self.phase = id;
        self.cost.phase.store(id, Relaxed);
    }

    fn put(&mut self) {
        let mut inner = held(&self.cost.inner);
        for (kind, s) in self.spent.iter_mut().enumerate().filter(|(_, s)| s.0 != 0) {
            let e = inner.spent.entry((self.phase, kind as u8)).or_default();
            (e.0, e.1) = (e.0 + s.0, e.1 + s.1);
            *s = (0, 0);
        }
    }

    /// The chunk ends, and the list with it if `closed`.
    pub(crate) fn end(mut self, closed: bool) {
        self.end_call();
        self.put();
        self.cost.set.store(self.set, Relaxed);
        if !self.runs.is_empty() {
            let mut all = held(&RUNS);
            let all = all.get_or_insert_default();
            self.runs.drain().for_each(|(k, n)| *all.entry(k).or_default() += n);
        }
        if closed {
            held(&self.cost.inner).ended = Some(Instant::now());
        }
    }
}

/// Draws and dispatches by kind and what was set since the one before.
static RUNS: Mutex<Option<HashMap<(u8, u32), u64>>> = Mutex::new(None);

/// When an equal raw view was made last, as counted in [`VIEWS`].
const AGES: [&str; 5] = ["never", "this frame", "last 4 frames", "last 60 frames", "longer ago"];
/// The raw views made, by place in the source and age.
type Views = HashMap<(&'static str, u32), [u64; 5]>;
static VIEWS: Mutex<Option<Views>> = Mutex::new(None);
type Made = HashMap<(usize, u64, u64), u64>;
static MADE: [Mutex<Option<Made>>; 64] = [const { Mutex::new(None) }; 64];

/// A bind makes a raw view of `len` bytes at `offset` of `buffer`.
#[track_caller]
pub(crate) fn raw_view(buffer: usize, offset: u64, len: u64) {
    if !on() {
        return;
    }
    let at = std::panic::Location::caller();
    let frame = crate::frame::current();
    let shard = (offset ^ len.rotate_left(20) ^ buffer as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 58;
    let before = held(&MADE[shard as usize]).get_or_insert_default().insert((buffer, offset, len), frame);
    let age = match before.map(|b| frame.saturating_sub(b)) {
        None => 0,
        Some(0) => 1,
        Some(..=4) => 2,
        Some(..=60) => 3,
        Some(_) => 4,
    };
    held(&VIEWS).get_or_insert_default().entry((at.file(), at.line())).or_default()[age] += 1;
}

fn repeats(frames: f64, names: fn(u64) -> &'static str) -> String {
    let mut out = format!("raw views a frame, by when an equal one was made last\nplace\t{}\n", AGES.join("\t"));
    let mut views: Vec<_> = held(&VIEWS).take().unwrap_or_default().into_iter().collect();
    views.sort_by_key(|v| std::cmp::Reverse(v.1.iter().sum::<u64>()));
    for ((file, line), n) in views {
        let n = n.map(|n| format!("{:.1}", n as f64 / frames)).join("\t");
        let _ = writeln!(out, "{}:{line}\t{n}", file.rsplit(['/', '\\']).next().unwrap_or(file));
    }
    let known: usize = MADE.iter().map(|m| held(m).as_ref().map_or(0, HashMap::len)).sum();
    let _ = writeln!(out, "different ones so far\t{known}\n\ndraws and dispatches a frame, by what was set since the one before");
    let mut runs: Vec<_> = held(&RUNS).take().unwrap_or_default().into_iter().collect();
    runs.sort_by_key(|r| std::cmp::Reverse(r.1));
    for ((kind, set), n) in runs.iter().take(60) {
        let what: Vec<_> = SETS.iter().enumerate().filter(|(i, _)| set >> i & 1 != 0).map(|(_, s)| *s).collect();
        let what = if what.is_empty() { "nothing".into() } else { what.join(", ") };
        let _ = writeln!(out, "{}\t{:.1}\t{what}", names(u64::from(*kind)), *n as f64 / frames);
    }
    out
}

/// The lists of one name, over the time of one file.
#[derive(Default)]
struct Lists {
    lists: u64,
    /// Those that ended last in a submission that waited, and the waits.
    last: u64,
    waited_us: u64,
    /// Sums over the lists: from opening to submission, from opening to the
    /// translation's begin, the translation, and what of it came after the
    /// submission, in microseconds.
    to_submit: u64,
    to_begin: u64,
    /// From the first call's translation to the last's, idle time included.
    span: u64,
    late: u64,
    spent: HashMap<(u32, u8), (u64, u64)>,
}

static LISTS: Mutex<Option<HashMap<Name, Lists>>> = Mutex::new(None);
static SAVED: Mutex<Option<(Instant, u64)>> = Mutex::new(None);
static SUBMISSIONS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// A submission made at `at` has all its lists (`costs`) translated now.
pub(crate) fn submitted(at: Instant, costs: &[Arc<Cost>], names: fn(u64) -> &'static str) {
    if costs.is_empty() {
        return;
    }
    let us = |d: Duration| d.as_micros() as u64;
    let waited = us(at.elapsed());
    SUBMISSIONS[0].fetch_add(1, Relaxed);
    SUBMISSIONS[1].fetch_add(waited, Relaxed);
    let last = costs
        .iter()
        .enumerate()
        .filter_map(|(i, c)| held(&c.inner).ended.filter(|&e| e > at).map(|e| (e, i)))
        .max()
        .map(|(_, i)| i);
    {
        let mut all = held(&LISTS);
        let all = all.get_or_insert_default();
        for (i, c) in costs.iter().enumerate() {
            let mut inner = held(&c.inner);
            let e = all.entry(c.name).or_default();
            e.lists += 1;
            e.to_submit += us(at.saturating_duration_since(c.opened));
            if let (Some(began), Some(ended)) = (inner.began, inner.ended) {
                e.to_begin += us(began.saturating_duration_since(c.opened));
                e.span += us(ended.saturating_duration_since(began));
                e.late += us(ended.saturating_duration_since(at));
            }
            if last == Some(i) {
                e.last += 1;
                e.waited_us += waited;
            }
            for (k, s) in inner.spent.drain() {
                let t = e.spent.entry(k).or_default();
                (t.0, t.1) = (t.0 + s.0, t.1 + s.1);
            }
        }
    }
    save(names);
}

fn save(names: fn(u64) -> &'static str) {
    rate();
    let frame = crate::frame::current();
    let frames = {
        let mut saved = held(&SAVED);
        let Some((at, from)) = *saved else {
            *saved = Some((Instant::now(), frame));
            return;
        };
        if at.elapsed() < SAVE {
            return;
        }
        *saved = Some((Instant::now(), frame));
        frame.saturating_sub(from).max(1)
    };
    let Some(all) = held(&LISTS).take() else { return };
    let submissions = SUBMISSIONS.each_ref().map(|s| s.swap(0, Relaxed));
    let _ = std::thread::Builder::new().name("list cost".into()).spawn(move || write(all, frames, submissions, names));
}

fn write(all: HashMap<Name, Lists>, frames: u64, submissions: [u64; 2], names: fn(u64) -> &'static str) {
    let Some(folder) = FOLDER.get() else { return };
    let f = frames as f64;
    let ms = |cycles: u64| cycles as f64 / rate() * 1e3;
    let mut rows: Vec<_> = all.into_iter().map(|(n, l)| (l.spent.values().map(|s| s.1).sum::<u64>(), n, l)).collect();
    rows.sort_by_key(|r| std::cmp::Reverse((r.2.waited_us, r.0)));
    let head = "lists\tlast\twaited_ms\ttranslate_ms\topened_to_submit_ms\topened_to_begin_ms\tspan_ms\tlate_ms\tphases\tstack\n";
    let mut lists = format!(
        "# {frames} frames, {:.2} submissions a frame, {:.2} ms a frame waited; lists, last, waited and translate a frame, the others a list\n{head}",
        submissions[0] as f64 / f,
        submissions[1] as f64 / f / 1e3
    );
    let mut calls = String::from("phase\tcall\tcalls_a_frame\tms_a_frame\tus_a_call\tstack\n");
    for (cycles, name, l) in &rows {
        let each = |us: u64| us as f64 / l.lists as f64 / 1e3;
        let mut phases: HashMap<u32, u64> = HashMap::new();
        for ((p, _), s) in &l.spent {
            *phases.entry(*p).or_default() += s.1;
        }
        let mut phases: Vec<_> = phases.into_iter().collect();
        phases.sort_by_key(|p| std::cmp::Reverse(p.1));
        let said = |p: u32| if p == NONE { "-".to_string() } else { p.to_string() };
        let phases: Vec<String> = phases.iter().take(8).map(|(p, c)| format!("{}:{:.2}", said(*p), ms(*c) / f)).collect();
        let stack: Vec<String> = name.iter().take_while(|&&a| a != 0).map(|a| format!("{a:08X}")).collect();
        let stack = stack.join("<");
        let _ = writeln!(
            lists,
            "{:.2}\t{:.3}\t{:.3}\t{:.3}\t{:.2}\t{:.2}\t{:.2}\t{:.2}\t{}\t{stack}",
            l.lists as f64 / f,
            l.last as f64 / f,
            l.waited_us as f64 / f / 1e3,
            ms(*cycles) / f,
            each(l.to_submit),
            each(l.to_begin),
            each(l.span),
            each(l.late),
            phases.join(" ")
        );
        let mut spent: Vec<_> = l.spent.iter().collect();
        spent.sort_by_key(|s| std::cmp::Reverse(s.1.1));
        for ((p, kind), (n, cycles)) in spent {
            let t = ms(*cycles);
            let _ = writeln!(
                calls,
                "{}\t{}\t{:.2}\t{:.4}\t{:.2}\t{stack}",
                said(*p),
                names(u64::from(*kind)),
                *n as f64 / f,
                t / f,
                t * 1e3 / *n as f64
            );
        }
    }
    for (file, text) in [("lists", lists), ("calls", calls), ("repeats", repeats(f, names))] {
        let (new, to) = (folder.join(format!("{file}.new")), folder.join(format!("{file}.tsv")));
        if let Err(e) = std::fs::write(&new, text).and_then(|()| std::fs::rename(&new, &to)) {
            tracing::warn!("list cost: {} not written: {e}", to.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cost() -> Cost {
        Cost { name: [1; DEPTH], opened: Instant::now(), phase: AtomicU32::new(NONE), set: AtomicU32::new(0), inner: Mutex::default() }
    }

    #[test]
    fn calls_count_to_the_phase_that_made_them_across_chunks() {
        let c = cost();
        let mut m = Meter::begin(&c);
        m.call(3, RUN);
        m.call(4, 2);
        m.phase(7);
        m.call(3, RUN);
        m.call(5, 4);
        m.end(false);
        let mut m = Meter::begin(&c);
        assert_eq!(m.set, 4, "set in the chunk before");
        m.call(3, RUN);
        m.end(true);
        let inner = held(&c.inner);
        let n = |k: (u32, u8)| inner.spent.get(&k).map_or(0, |s| s.0);
        assert_eq!((n((NONE, 3)), n((7, 3))), (1, 2));
        assert!(inner.began.is_some() && inner.ended.is_some());
    }
}
