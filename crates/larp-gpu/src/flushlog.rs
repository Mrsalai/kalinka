//! Binding flush log (`LARP_FLUSH_LOG=<folder>`): everything that goes
//! through the title's two binding flushes, what each stage of it costs, and
//! whether the same bindings can be had from the title's slots directly.
//!
//! The title keeps what a program reads in slots of its recording context,
//! each a pointer to one of its view objects. Before a draw or dispatch a
//! flush copies the 32-byte record behind each slot a program names into a
//! new table and binds the table's address; the layer then finds out what
//! the table holds. The records are the layer's own, so a slot's object
//! leads to the view with no table between them. [`filled`] goes that way
//! for every table the title fills and compares each entry.
//!
//! Nothing here changes what is bound. `flushes.tsv` has one row per
//! program and layout, `classes.tsv` the kinds of object seen in slots; the
//! log gets a summary every five seconds.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Who a flush is for: dispatches or draws on a graphics context.
pub const COMPUTE: usize = 0;
pub const GRAPHICS: usize = 1;
/// A fill outside both flushes.
const OTHER: usize = 2;
const KINDS: [&str; 3] = ["compute", "graphics", "other"];
const GROUPS: [&str; 3] = ["srv", "uav", "cbv"];

/// From the recording context to the binding block a fill is given.
pub(crate) const BLOCK: u64 = 0x1_2780;
/// Where each group's slots begin in the context, and where a slot's object
/// keeps the address of its record.
const SLOTS: [u64; 3] = [0x40, 0x39C0, 0x5540];
const RECORD_AT: [u64; 3] = [0x18, 0x18, 0x38];
/// The counts of a layout's three groups, and its first entry.
pub(crate) const COUNTS: [u64; 3] = [0x0B, 0x0D, 0x0F];
pub(crate) const ENTRIES: u64 = 0x18;
/// In the title's image: the addresses of the null records by group.
const NULLS: [usize; 3] = [0x75E_7540, 0x75E_7570, 0x75E_7598];

/// What is timed on the layer's side.
#[derive(Clone, Copy)]
#[repr(usize)]
pub enum Span {
    /// Building the lists of host views a program's tables name.
    ListsCompute,
    ListsGraphics,
    /// All of a bind, those lists among it.
    BindCompute,
    BindGraphics,
    /// In the title's `ExecuteCommandLists`: until its lists are translated.
    SubmitWait,
    /// In it: the rest, the submission prepared and sent.
    SubmitRest,
    /// A table's list made anew or brought up to date.
    StandCompute,
    StandGraphics,
}
const SPANS: usize = 8;

/// The stretches of a bind, in order ([`Lap`]).
pub const SETUP: usize = 0;
pub const LISTS: usize = 1;
pub const MEMORY: usize = 2;
pub const PROMOTED: usize = 3;
pub const USER: usize = 4;
pub const ROOTS: usize = 5;
pub const FINISH: usize = 6;
const STRETCHES: [&str; 7] = ["setup", "view lists", "raw memory", "promoted", "user data", "root views", "finish"];
static LAPS: [[AtomicU64; 7]; 2] = [const { [const { AtomicU64::new(0) }; 7] }; 2];

/// Splits one bind's time into its stretches.
pub struct Lap(Option<Instant>, usize);

#[inline]
pub fn lap(compute: bool) -> Lap {
    Lap(on().then(Instant::now), if compute { COMPUTE } else { GRAPHICS })
}

impl Lap {
    /// The time since the last call was spent in `stretch`.
    #[inline]
    pub fn to(&mut self, stretch: usize) {
        if let Some(at) = &mut self.0 {
            let now = Instant::now();
            LAPS[self.1][stretch].fetch_add((now - *at).as_nanos() as u64, Relaxed);
            *at = now;
        }
    }
}
static SPENT: [[AtomicU64; 2]; SPANS] = [const { [const { AtomicU64::new(0) }; 2] }; SPANS];

static ON: AtomicBool = AtomicBool::new(false);
/// Whether each entry is compared (`LARP_FLUSH_CHECK=0`: only counted).
static CHECK: AtomicBool = AtomicBool::new(true);
static BASE: AtomicUsize = AtomicUsize::new(0);
static SIZE: AtomicUsize = AtomicUsize::new(0);
static FOLDER: OnceLock<PathBuf> = OnceLock::new();

#[derive(Default, Clone, Copy)]
struct Sums {
    flushes: u64,
    flush_ns: u64,
    fills: u64,
    fill_ns: u64,
    entries: [u64; 3],
    nulls: u64,
    /// Fills whose table holds what the last one of that layout held.
    repeated: u64,
    /// Entries whose record, found through the slot, is not the table's.
    differ: u64,
}

impl Sums {
    fn add(&mut self, o: &Sums) {
        self.flushes += o.flushes;
        self.flush_ns += o.flush_ns;
        self.fills += o.fills;
        self.fill_ns += o.fill_ns;
        (0..3).for_each(|i| self.entries[i] += o.entries[i]);
        self.nulls += o.nulls;
        self.repeated += o.repeated;
        self.differ += o.differ;
    }
}

#[derive(Default)]
struct Local {
    sums: [Sums; 3],
    /// By kind, program object and layout.
    rows: HashMap<(usize, u64, u64), Sums>,
    /// By group, the first pointer of a slot's object as an offset in the
    /// title's image (its class).
    classes: HashMap<(usize, u32), u64>,
    last: HashMap<(usize, u64), u64>,
    /// The first entries that differed, in words.
    differed: Vec<String>,
}

static ALL: Mutex<Vec<Arc<Mutex<Local>>>> = Mutex::new(Vec::new());

thread_local! {
    static MINE: Arc<Mutex<Local>> = {
        let mine = Arc::new(Mutex::new(Local::default()));
        ALL.lock().unwrap_or_else(|e| e.into_inner()).push(mine.clone());
        mine
    };
    /// The flush this thread is in: its kind and program.
    static IN: Cell<(usize, u64)> = const { Cell::new((OTHER, 0)) };
    /// What this log itself spent in the flush, taken off its time.
    static OWN: Cell<u64> = const { Cell::new(0) };
    static SCRATCH: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

#[inline]
pub fn on() -> bool {
    ON.load(Relaxed)
}

pub fn start(base: usize, size: usize) {
    BASE.store(base, Relaxed);
    let Some(folder) = std::env::var_os("LARP_FLUSH_LOG").filter(|v| !v.is_empty()).map(PathBuf::from) else {
        return;
    };
    if let Err(e) = std::fs::create_dir_all(&folder) {
        tracing::error!("flush log: off, {} cannot be made: {e}", folder.display());
        return;
    }
    SIZE.store(size, Relaxed);
    let check = std::env::var("LARP_FLUSH_CHECK").map_or(true, |v| v.trim() != "0");
    CHECK.store(check, Relaxed);
    tracing::info!(folder = %folder.display(), check, "flush log: on");
    let _ = FOLDER.set(folder);
    ON.store(true, Relaxed);
}

/// Runs a flush of the title's (`stock`) for `program`, timed.
pub fn flush(kind: usize, program: u64, stock: impl FnOnce() -> u64) -> u64 {
    let before = IN.replace((kind, program));
    let own = OWN.replace(0);
    let since = Instant::now();
    let result = stock();
    let ns = (since.elapsed().as_nanos() as u64).saturating_sub(OWN.replace(own));
    IN.set(before);
    MINE.with(|m| {
        let sums = &mut m.lock().unwrap_or_else(|e| e.into_inner()).sums[kind];
        sums.flushes += 1;
        sums.flush_ns += ns;
    });
    result
}

/// # Safety
/// `at` is a live, aligned address of the title's.
unsafe fn word(at: u64) -> u64 {
    // SAFETY: by contract.
    unsafe { (at as *const u64).read_volatile() }
}

/// Where the record of one layout entry lies, from the title's slots alone:
/// its address, the slot's object (0 for an empty slot).
///
/// # Safety
/// `context` is the title's recording context of the calling thread and
/// `entry` a word of one of its layouts.
pub(crate) unsafe fn record_of(context: u64, group: usize, entry: u32) -> (u64, u64) {
    // SAFETY: by contract; the slot arrays hold 2048 pointers' worth of
    // indices and the null records lie in the title's image.
    unsafe {
        let object = word(context + SLOTS[group] + u64::from(entry & 0x7FF) * 8);
        if object != 0 {
            return (word(object + RECORD_AT[group]), object);
        }
        let null = match (group, entry & 0x8000 != 0) {
            (2, _) => 0,
            (_, true) => 4,
            (_, false) => u64::from(entry >> 12 & 3),
        };
        (word((BASE.load(Relaxed) + NULLS[group]) as u64 + null * 8), 0)
    }
}

/// The title has just filled `table` by `layout` for the context of
/// `block`, in `ns`.
///
/// # Safety
/// What the title's fill function was given, right after it returned, on its
/// thread.
pub unsafe fn filled(block: u64, layout: u64, table: u64, ns: u64) {
    let since = Instant::now();
    let (kind, program) = IN.get();
    let context = block - BLOCK;
    let mut sums = Sums { fills: 1, fill_ns: ns, ..Default::default() };
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    if !CHECK.load(Relaxed) {
        // SAFETY: the layout's counts.
        (0..3).for_each(|g| sums.entries[g] = u64::from(unsafe { ((layout + COUNTS[g]) as *const u8).read_volatile() }));
        MINE.with(|m| m.lock().unwrap_or_else(|e| e.into_inner()).sums[kind].add(&sums));
        OWN.set(OWN.get() + since.elapsed().as_nanos() as u64);
        return;
    }
    MINE.with(|m| {
        let mut mine = m.lock().unwrap_or_else(|e| e.into_inner());
        let mut at = layout + ENTRIES;
        for group in 0..3 {
            // SAFETY: a layout of the title's: its counts and its entries
            // one after another.
            let count = unsafe { ((layout + COUNTS[group]) as *const u8).read_volatile() };
            for _ in 0..count {
                // SAFETY: as above; the slots are the calling thread's, the
                // records live view slots, the table just written whole.
                let (entry, record, object, class) = unsafe {
                    let entry = (at as *const u32).read_volatile();
                    let (record, object) = record_of(context, group, entry);
                    let class = if object == 0 { 0 } else { word(object) };
                    (entry, record, object, class)
                };
                at += 4;
                let place = u64::from(entry >> 16 & 0x3FF);
                let (direct, copied) =
                    (crate::descriptor::record_words(record), crate::descriptor::record_words(table + place * 32));
                sums.entries[group] += 1;
                sums.nulls += u64::from(object == 0);
                hash = copied.iter().fold(hash ^ place, |h, &w| (h.rotate_left(5) ^ w).wrapping_mul(0x517c_c1b7_2722_0a95));
                if direct != copied {
                    sums.differ += 1;
                    if mine.differed.len() < 12 {
                        mine.differed.push(format!(
                            "{} {} entry={entry:#x} object={object:#x} record={record:#x} direct={direct:x?} table={copied:x?}",
                            KINDS[kind], GROUPS[group]
                        ));
                    }
                }
                let class = (class as usize).wrapping_sub(BASE.load(Relaxed));
                let class = if object == 0 { 0 } else if class < SIZE.load(Relaxed) { class as u32 } else { u32::MAX };
                *mine.classes.entry((group, class)).or_default() += 1;
            }
        }
        sums.repeated = u64::from(mine.last.insert((kind, layout), hash) == Some(hash));
        mine.sums[kind].add(&sums);
        mine.rows.entry((kind, program, layout)).or_default().add(&sums);
    });
    OWN.set(OWN.get() + since.elapsed().as_nanos() as u64);
}

/// Times a stretch of the layer's until dropped.
pub struct Timed(Option<(Span, Instant)>);

#[inline]
pub fn span(what: Span) -> Timed {
    Timed(on().then(|| (what, Instant::now())))
}

impl Drop for Timed {
    fn drop(&mut self) {
        if let Some((what, since)) = self.0 {
            SPENT[what as usize][0].fetch_add(1, Relaxed);
            SPENT[what as usize][1].fetch_add(since.elapsed().as_nanos() as u64, Relaxed);
        }
    }
}

/// Frame `n` begins.
pub(crate) fn frame(n: u64) {
    static LAST: Mutex<Option<(Instant, u64)>> = Mutex::new(None);
    if !on() {
        return;
    }
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let Some((at, first)) = *last else {
        *last = Some((Instant::now(), n));
        return;
    };
    if at.elapsed() < Duration::from_secs(5) {
        return;
    }
    let seconds = at.elapsed().as_secs_f64();
    *last = Some((Instant::now(), n));
    drop(last);
    let _ = std::thread::Builder::new().name("flush log".into()).spawn(move || report((n - first).max(1), seconds));
}

fn report(frames: u64, seconds: f64) {
    /// The sums of everything before this report.
    static BEFORE: Mutex<[Sums; 3]> = Mutex::new(
        [Sums { flushes: 0, flush_ns: 0, fills: 0, fill_ns: 0, entries: [0; 3], nulls: 0, repeated: 0, differ: 0 }; 3],
    );
    let mut before = BEFORE.lock().unwrap_or_else(|e| e.into_inner());
    let mut now = [Sums::default(); 3];
    let mut rows: HashMap<(usize, u64, u64), Sums> = HashMap::new();
    let mut classes: HashMap<(usize, u32), u64> = HashMap::new();
    let mut differed = Vec::new();
    for mine in ALL.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        let mine = mine.lock().unwrap_or_else(|e| e.into_inner());
        (0..3).for_each(|k| now[k].add(&mine.sums[k]));
        mine.rows.iter().for_each(|(k, s)| rows.entry(*k).or_default().add(s));
        mine.classes.iter().for_each(|(k, n)| *classes.entry(*k).or_default() += n);
        differed.extend(mine.differed.iter().cloned());
    }
    let f = frames as f64;
    let ms = |ns: u64| ns as f64 / 1e6 / f;
    let mut line = String::new();
    for k in 0..3 {
        let (n, b) = (&now[k], &before[k]);
        let d = |a: u64, b: u64| (a - b) as f64 / f;
        let entries: u64 = (0..3).map(|i| n.entries[i] - b.entries[i]).sum();
        let _ = write!(
            line,
            " {}: flushes {:.0} in {:.2} ms, fills {:.0} in {:.2} ms, entries {:.0}, empty {:.0}, repeated fills {:.0}, differing entries {};",
            KINDS[k],
            d(n.flushes, b.flushes),
            ms(n.flush_ns - b.flush_ns),
            d(n.fills, b.fills),
            ms(n.fill_ns - b.fill_ns),
            entries as f64 / f,
            d(n.nulls, b.nulls),
            d(n.repeated, b.repeated),
            n.differ - b.differ
        );
    }
    *before = now;
    let spent = SPENT.each_ref().map(|s| (s[0].swap(0, Relaxed) as f64 / f, ms(s[1].swap(0, Relaxed))));
    let word = ["view lists compute", "view lists graphics", "bind compute", "bind graphics", "submit: waits for translation", "submit: prepares and sends", "lists made compute", "lists made graphics"];
    for (w, (n, t)) in word.iter().zip(spent) {
        let _ = write!(line, " {w} {t:.2} ms ({n:.0});");
    }
    for (k, laps) in LAPS.iter().enumerate() {
        let _ = write!(line, " [bind {}:", KINDS[k]);
        for (w, t) in STRETCHES.iter().zip(laps) {
            let _ = write!(line, " {w} {:.2}", ms(t.swap(0, Relaxed)));
        }
        line.push(']');
    }
    let (made, freed, us, alive, spare) = crate::host::scratch_figures();
    let _ = write!(
        line,
        " [scratch: made {:.2} in {:.2} ms, freed {:.2}, alive {} MB, spare {} MB]",
        made as f64 / frames as f64, us as f64 / 1000.0 / frames as f64, freed as f64 / frames as f64, alive >> 20, spare >> 20
    );
    let _ = write!(line, " [lists cut {:.1}]", crate::list::take_cuts() as f64 / frames as f64);
    crate::slotwords::report(frames);
    crate::nativebuf::report(frames);
    crate::texload::report(frames);
    crate::ledger::report(frames);
    crate::callmap::report(frames);
    tracing::info!("flush log, per frame over {frames} frames ({:.1} fps), times summed over threads:{line}", f / seconds);
    let Some(folder) = FOLDER.get() else { return };
    let mut rows: Vec<_> = rows.into_iter().collect();
    rows.sort_by_key(|(_, s)| std::cmp::Reverse(s.fills));
    let mut out = String::from("kind\tprogram\tlayout\tfills\tfill_ns\tsrv\tuav\tcbv\tempty\trepeated\tdiffer\n");
    for ((k, p, l), s) in &rows {
        let _ = writeln!(
            out,
            "{}\t{p:x}\t{l:x}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            KINDS[*k], s.fills, s.fill_ns, s.entries[0], s.entries[1], s.entries[2], s.nulls, s.repeated, s.differ
        );
    }
    let mut kinds: Vec<_> = classes.into_iter().collect();
    kinds.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let mut list = String::from("group\tclass\tentries\n");
    for ((g, c), n) in &kinds {
        let _ = writeln!(list, "{}\t{c:08X}\t{n}", GROUPS[*g]);
    }
    for (name, text) in [("flushes.tsv", out), ("classes.tsv", list), ("differ.txt", differed.join("\n"))] {
        if let Err(e) = std::fs::write(folder.join(name), text) {
            tracing::warn!("flush log: {name} not written: {e}");
        }
    }
}
