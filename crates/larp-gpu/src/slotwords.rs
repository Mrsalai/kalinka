//! The native side of binding, beside the original (`LARP_SLOT_WORDS=1`,
//! with `LARP_FLUSH_LOG`): a twin of the title's view heap with one 32-bit
//! number per descriptor slot, the number a shader finds the view by.
//!
//! The title's fill has just taken each entry's view object from the
//! context's slots. The number is worked out from the same object, once,
//! and stored at the entry's slot of the twin. A draw's table at slot
//! `first` is then the twin from `first` on, with nothing to read, decode
//! or allocate at the draw.
//!
//! The twin lies in card memory the CPU writes, under one raw view that
//! never changes, and in the PC's memory with what each number is.
//! `LARP_NATIVE_BIND=compute|all` binds from it where every entry a stage
//! reads has a number and nothing left to do ([`Why`] counts the others,
//! which go the old way); so does `LARP_NATIVE_ARGS` where it is not given.
//! `LARP_NATIVE_CHECK=1` makes the old lists too,
//! binds those and compares. [`compare`] holds each list `crate::draw`
//! makes of a transient table against the twin, by kind.

use std::fmt::Write;
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::AcqRel, Ordering::Acquire, Ordering::Relaxed, Ordering::Release, Ordering::SeqCst, fence};
use std::time::Instant;

use larp_shader::emit::{BYTES_IN_HEAP, CONSTANTS_IN_HEAP};

use crate::descriptor::DecodedRecord;
use crate::native::args::Known;
use crate::descriptor::host::HostHeap;
use crate::native::{args, bundles};
use crate::native::complete::{Not, Whole};

/// What a number is, in both lists; the last four only natively.
const KINDS: [&str; 10] =
    ["null", "bytes", "constants", "view", "own slot", "null constants", "view not made", "constants elsewhere", "not filled", "constants in a piece"];
pub(crate) const NULL: usize = 0;
pub(crate) const BYTES: usize = 1;
pub(crate) const CONSTANTS: usize = 2;
pub(crate) const VIEW: usize = 3;
const OWN: usize = 4;
pub(crate) const NULL_CONSTANTS: usize = 5;
const NOT_MADE: usize = 6;
pub(crate) const ELSEWHERE: usize = 7;
const NOT_FILLED: usize = 8;
/// Constants in memory with an address of ours: the slot of a raw view of them,
/// which holds their buffer for the run ([`constants_slot`]).
pub(crate) const PIECE: usize = 9;

static SAME: [AtomicU64; 10] = [const { AtomicU64::new(0) }; 10];
static OTHER: [[AtomicU64; 5]; 10] = [const { [const { AtomicU64::new(0) }; 5] }; 10];
static DEFERRED: AtomicU64 = AtomicU64::new(0);
static OWED: AtomicU64 = AtomicU64::new(0);
static LISTS: AtomicU64 = AtomicU64::new(0);
/// Uses of a table by a stage: the table's list itself, or a list of the stage's own.
static USES: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// Fills, their entries and their time.
static FILLS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
static SAID: AtomicU64 = AtomicU64::new(0);

/// The bound view heap's host side, its first slot's address and the twin:
/// known from the first table compared.
static HOST: AtomicUsize = AtomicUsize::new(0);
static START: AtomicU64 = AtomicU64::new(0);
static TWIN: OnceLock<Box<[AtomicU64]>> = OnceLock::new();

#[inline]
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_SLOT_WORDS").is_ok_and(|v| v.trim() == "1"))
}

/// Which binds go by the twin: `[compute, graphics]`.
fn switches() -> [bool; 2] {
    static ON: OnceLock<[bool; 2]> = OnceLock::new();
    *ON.get_or_init(|| switched(std::env::var("LARP_NATIVE_BIND").ok().as_deref(), args::mode() != args::Mode::Off))
}

/// By `LARP_NATIVE_BIND` where it is given, else with the native arguments.
fn switched(asked: Option<&str>, with: bool) -> [bool; 2] {
    match asked.map(str::trim) {
        Some("compute") => [true, false],
        Some("all") => [true, true],
        None | Some("") => [with; 2],
        _ => [false; 2],
    }
}

#[inline]
pub(crate) fn binds(compute: bool) -> bool {
    crate::ab::new(crate::ab::What::Bind, switches()[usize::from(!compute)])
}

/// Puts `word` at slot `index` of the twin, for an entry found at a bind.
pub(crate) fn put(index: u32, word: u32) {
    let (Some(at), Some(card)) = (TWIN.get().and_then(|t| t.get(index as usize)), CARD.get().and_then(Option::as_ref)) else { return };
    let slot = at.load(Acquire);
    if slot as u32 != word {
        // SAFETY: an entry of the mapped twin and of its second half.
        unsafe {
            (card.data as *mut u32).add(index as usize).write_volatile(word);
            (card.data as *mut u32).add(card.slots + index as usize).write_volatile(word);
        }
        at.store(slot & !0xFFFF_FFFF | u64::from(word), Release);
    }
}

/// The slot of a raw view of `len` bytes at `offset` of `buffer`, the card's
/// copy of a buffer object of the title's, which its constants are read
/// through by every list. The slot holds the buffer, so its address names
/// no other while the slot stands; none past [`CONSTANT_SLOTS`].
pub(crate) fn constants_slot(host: &HostHeap, buffer: &windows::Win32::Graphics::Direct3D12::ID3D12Resource, offset: u64, len: u64) -> Option<u32> {
    static MADE: std::sync::RwLock<Option<std::collections::HashMap<(usize, u64, u64), u32>>> = std::sync::RwLock::new(None);
    let key = (windows::core::Interface::as_raw(buffer) as usize, offset, len);
    if let Some(&slot) = MADE.read().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(&key)) {
        return Some(slot);
    }
    let mut made = MADE.write().unwrap_or_else(|e| e.into_inner());
    let made = made.get_or_insert_default();
    if let Some(&slot) = made.get(&key) {
        return Some(slot);
    }
    if made.len() >= CONSTANT_SLOTS {
        return None;
    }
    let slot = host.dynamic(1)?;
    host.raw_at(slot, buffer, offset, len);
    made.insert(key, slot);
    CONSTANTS_MADE.store(made.len() as u64, Relaxed);
    Some(slot)
}
const CONSTANT_SLOTS: usize = 4096;
static CONSTANTS_MADE: AtomicU64 = AtomicU64::new(0);

/// Whether the old lists are made beside and compared (`LARP_NATIVE_CHECK=1`,
/// or the check of the native arguments).
#[inline]
pub(crate) fn checks() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| args::mode() == args::Mode::Check || std::env::var("LARP_NATIVE_CHECK").is_ok_and(|v| v.trim() == "1"))
}

/// Whether the title's fills are to tell ([`filled`], [`global_filled`]).
#[inline]
pub fn fills() -> bool {
    on() || switches()[0] || crate::native::args::mode() != crate::native::args::Mode::Off || crate::ab::compared(crate::ab::What::Bind)
}

/// Why a stage's tables were not bound from the twin.
#[derive(Clone, Copy, Debug)]
#[repr(usize)]
pub(crate) enum Why {
    NoTwin,
    Persistent,
    Halves,
    Reach,
    OwnBytes,
    NotMade,
    Outside,
    FirstUse,
    NotReady,
    NoEntry,
    NoHold,
}
const WHYS: [&str; 11] = [
    "no twin", "table nothing described", "halves of a view", "read past the table", "bytes read as a view", "no number", "slot of no kept view",
    "first use in the list", "work left to do", "no entry", "no hold of the fed heap",
];
static TAKEN: AtomicU64 = AtomicU64::new(0);
static LEFT: [AtomicU64; 11] = [const { AtomicU64::new(0) }; 11];
/// Entries the old list had otherwise as the title wrote them again after it.
static REWRITTEN: AtomicU64 = AtomicU64::new(0);
/// Numbers found again after their view changed.
static AGAIN: AtomicU64 = AtomicU64::new(0);
static CHECKED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// A stage bound from the twin with the rest of its dispatch.
pub(crate) fn took_whole() {
    count_here(1, 0, 0);
}

/// The same for the report of the native arguments, by [`Why`].
static REFUSED: [AtomicU64; 11] = [const { AtomicU64::new(0) }; 11];

pub(crate) fn took(left: Option<Why>) {
    if args::mode() != args::Mode::Off {
        args::took(args::Kind::Lists, left.is_none());
        if let Some(why) = left {
            REFUSED[why as usize].fetch_add(1, Relaxed);
        }
    }
    match left {
        None => count_here(1, 0, 0),
        Some(why) => _ = LEFT[why as usize].fetch_add(1, Relaxed),
    }
}

/// Stages refused since it was last asked, by why.
pub(crate) fn refused() -> String {
    REFUSED.iter().zip(WHYS).fold(String::new(), |mut line, (n, why)| {
        match n.swap(0, Relaxed) {
            0 => {}
            n => _ = write!(line, " [{why}: {n}]"),
        }
        line
    })
}

/// The twin in the card's memory: its mapping, the slot of the view over it
/// and the slot of a raw view that reads zeros, both never let go.
struct Card {
    data: usize,
    /// Its slots; the numbers with their shifts ([`packed`]) lie behind them.
    slots: usize,
    view: u32,
    shifted: u32,
    zeros: u32,
}
static CARD: OnceLock<Option<Card>> = OnceLock::new();

/// Entries that keep a stage from the twin, by why and by the memory behind
/// the view (with [`checks`]): which of the title's memory has to be told of
/// where it is written, not asked about at a draw.
static HELD: Mutex<Option<std::collections::HashMap<String, u64>>> = Mutex::new(None);
pub(crate) fn held(why: Why, group: u32, texture: bool, handle: u64) {
    use crate::{bufobj, regions, shadow};
    if !checks() {
        return;
    }
    let range = match crate::descriptor::record_from_words(crate::descriptor::record_words(handle)) {
        Some(DecodedRecord::Staged(r)) => crate::descriptor::view_of_record(&r).as_ref().and_then(crate::descriptor::host::buffer_range),
        Some(DecodedRecord::Constant(address, size)) => Some((address, u64::from(size))),
        None => None,
    };
    let what = match range {
        _ if texture => "texture".into(),
        None => "no range".into(),
        Some((at, len)) => {
            let (a, l) = (at as usize, len as usize);
            let place = if regions::in_graphics_heap(a, a + l) {
                "graphics heap".into()
            } else if regions::owned(a, l) {
                "GPU's own".into()
            } else if regions::in_wc_heap(a, l) {
                "write-combined heap".into()
            } else if regions::in_coherent(a, l) {
                "coherent".into()
            } else {
                format!("elsewhere, {:#x}", a >> 28 << 28)
            };
            let object = match bufobj::holding(a) {
                Some(o) if o.in_class() => "object the CPU writes",
                Some(_) => "object that left the class",
                None => "no object",
            };
            let copy = match shadow::find(at, len) {
                Some(s) if s.uploaded() => "sent at its unlock",
                Some(s) if s.writes_stay() => "card's own",
                Some(s) if s.only_held() => "only held",
                Some(_) => "mirrored, asked about at each use",
                None => "no copy",
            };
            format!("{place}, {object}, {copy}")
        }
    };
    let key = format!("{}: {} {what}", WHYS[why as usize], ["read", "write", "constants"][group.min(2) as usize]);
    *HELD.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().entry(key).or_insert(0) += 1;
}

/// Entries a stage reads that have no number, by table, entry, kind and what
/// the record is (with [`checks`]).
static WITHOUT: Mutex<Option<std::collections::HashMap<(u32, u32, usize, u32, u32), (u64, [u64; 4])>>> = Mutex::new(None);
pub(crate) fn without(table: Option<u32>, k: u32, kind: usize, handle: u64) {
    if checks() {
        let r = crate::descriptor::record_words(handle);
        let key = (table.unwrap_or(u32::MAX), if table.is_some() { k } else { 0 }, kind, (r[1] >> 30) as u32 & 3, (r[2] >> 32) as u32);
        let key = (key.0, key.1, key.2, key.3, if key.4 >= 0xFFFF_0000 { key.4 } else { 0 });
        let mut all = WITHOUT.lock().unwrap_or_else(|e| e.into_inner());
        all.get_or_insert_default().entry(key).or_insert((0, r)).0 += 1;
    }
}
/// Makes the twin for `host`'s heap, whose slot `first` is at `table`.
/// The title's heap has `slots` slots, more than the host's mirror of it.
pub(crate) fn make(host: &HostHeap, table: u64, first: u32, slots: u32) {
    static MAKING: std::sync::Once = std::sync::Once::new();
    MAKING.call_once(|| {
        let card = crate::host::twin_buffer(u64::from(slots) * 8).and_then(|(buffer, data)| {
            let (view, shifted, zeros) = (host.dynamic(1)?, host.dynamic(1)?, host.dynamic(1)?);
            host.raw_at(shifted, &buffer, u64::from(slots) * 4, u64::from(slots) * 4);
            host.raw_at(view, &buffer, 0, u64::from(slots) * 4);
            host.null_raw_at(zeros);
            // (The view's slot holds the buffer; it lives as long as the run.)
            std::mem::forget(buffer);
            Some(Card { data: data as usize, slots: slots as usize, view, shifted, zeros })
        });
        tracing::info!(slots, card = card.is_some(), binds = ?switches(), checks = checks(), "slot numbers: the twin of the view heap is made");
        let _ = CARD.set(card);
        let _ = TWIN.set((0..slots).map(|_| AtomicU64::new(0)).collect());
        START.store(table - u64::from(first) * 32, Relaxed);
        HOST.store(std::ptr::from_ref(host) as usize, Release);
        let card = CARD.get().and_then(Option::as_ref);
        let _ = FIXED.set(Fixed {
            host: std::ptr::from_ref(host) as usize,
            start: table - u64::from(first) * 32,
            null: host.title_null(),
            data: card.map_or(0, |c| c.data),
            slots: card.map_or(0, |c| c.slots),
            twin: TWIN.get().map_or(&[], |t| t),
            places: if crate::native::args::mode() == crate::native::args::Mode::Off {
                &[]
            } else {
                Box::leak((0..slots).map(|_| [const { AtomicU64::new(0) }; 2]).collect())
            },
            wholes: if crate::native::complete::on() {
                Box::leak((0..slots).map(|_| [const { AtomicU64::new(0) }; 3]).collect())
            } else {
                &[]
            },
            rows: if bundles::mode() == bundles::Mode::Off {
                &[]
            } else {
                Box::leak((0..slots).map(|_| [const { AtomicU64::new(0) }; 3]).collect())
            },
        });
    });
}

/// The slot of the view over the twin, if it is `host`'s; `shifts`: for a
/// shader that reads the views' shifts in the numbers.
#[inline]
pub(crate) fn view(host: &HostHeap, shifts: bool) -> Option<u32> {
    if HOST.load(Acquire) != std::ptr::from_ref(host) as usize {
        return None;
    }
    CARD.get()?.as_ref().map(|c| if shifts { c.shifted } else { c.view })
}

/// What the twin says of a slot.
pub(crate) struct Entry {
    pub(crate) kind: usize,
    pub(crate) word: u32,
    pub(crate) texture: bool,
    /// Of per-frame memory, which the card's buffer alone holds.
    pub(crate) framed: bool,
    /// A bind that reads it has nothing to do for it (`stage::Quick::settled`).
    pub(crate) settled: bool,
    /// Its fill had no number for it: found at a bind.
    pub(crate) late: bool,
    /// The number kept there before this look.
    pub(crate) was: u32,
    /// 0: shader resource, 1: unordered access, 2: constants.
    pub(crate) group: u32,
}

const STAMP: u32 = 41;
const MOVED: u64 = u64::MAX >> STAMP;
fn pack(kind: usize, word: u32, flags: u64, group: usize, moved: u64) -> u64 {
    moved << STAMP | (group as u64) << 37 | flags | (kind as u64 + 1) << 32 | u64::from(word)
}
fn kind_of(slot: u64) -> usize {
    ((slot >> 32 & 15) as usize).checked_sub(1).unwrap_or(NOT_FILLED)
}

/// Whether the number kept in `slot` may no longer be its entry's. A view the
/// engine keeps moves with a count ([`STAMP`]). One of per-frame memory ends
/// with its thread's set, which nothing counts, and its place in the heap is
/// another view's afterwards: `stands` says of its number whether it is still
/// its own.
#[inline]
fn asks_again(slot: u64, moved: u64, stands: impl FnOnce(u32) -> bool) -> bool {
    match kind_of(slot) {
        NOT_MADE => true,
        VIEW => slot >> STAMP != moved & MOVED || slot & FRAMED != 0 && !stands(slot as u32),
        _ => false,
    }
}

/// Slot `index`, whose record is at `handle`, with `moved` the count of
/// staged views moved (`stage::moved`) read before. A number taken under an
/// older count is asked for again, and stored where it is another now: a
/// list that read the one before holds that view, which shows the same.
#[inline]
pub(crate) fn entry(host: &HostHeap, index: u32, handle: u64, moved: u64, live: &crate::descriptor::stage::Live) -> Option<Entry> {
    let at = TWIN.get()?.get(index as usize)?;
    let mut slot = at.load(Acquire);
    let late = kind_of(slot) == NOT_MADE;
    let was = slot as u32;
    if asks_again(slot, moved, |word| {
        // The slot of any thread's set that shows it and has not ended. (Asked only of its own
        // set, eight threads wrote the number over one another's at each bind.)
        match crate::descriptor::record_from_words(crate::descriptor::record_words(handle)) {
            Some(DecodedRecord::Staged(r)) => crate::descriptor::stage::framed_as(word, &r, live),
            _ => false,
        }
    }) {
        let record = crate::descriptor::record_words(handle);
        let (mut kind, mut word, mut flags) = number(host, record);
        // A view found by its record's words only, made now if none has been.
        if kind == NOT_MADE
            && let Some(DecodedRecord::Staged(r)) = crate::descriptor::record_from_words(record)
            && let crate::descriptor::stage::Got::Staged(taken) = crate::descriptor::stage::take(&r, live)
        {
            let framed = !taken.is_texture()
                && crate::descriptor::host::buffer_range(taken.view()).is_some_and(|(at, len)| crate::heapfeed::holds(at, len));
            (kind, word) = (VIEW, taken.index());
            let settled = crate::descriptor::stage::quick(&r).is_some_and(|q| q.settled && q.index == word);
            flags = flags_of(taken.is_texture(), framed, settled);
        }
        let now = pack(kind, word, flags, (slot >> 37 & 3) as usize, moved);
        // (A fill, or another bind, that stored a number meanwhile knew a record as new or newer.)
        match at.compare_exchange(slot, now, AcqRel, Acquire) {
            Err(theirs) => slot = theirs,
            Ok(_) => {
                if word != slot as u32 || kind != kind_of(slot) {
                    AGAIN.fetch_add(1, Relaxed);
                    let card = CARD.get()?.as_ref()?;
                    follow(now, |n| {
                        let word = n as u32;
                        // SAFETY: an entry of the mapped twin and of its second half.
                        unsafe {
                            (card.data as *mut u32).add(index as usize).write_volatile(word);
                            (card.data as *mut u32).add(card.slots + index as usize).write_volatile(packed(host, kind_of(n), word));
                        }
                        fence(SeqCst);
                        at.load(Acquire)
                    });
                }
                slot = now;
            }
        }
    }
    let (kind, word) = (kind_of(slot), slot as u32);
    Some(Entry { kind, word, texture: slot & TEXTURE != 0, framed: slot & FRAMED != 0, settled: slot & SETTLED != 0, late, was, group: (slot >> 37 & 3) as u32 })
}

/// Writes `number` for the card by `write`, which says what is kept there
/// then, until that is what it wrote: a fill stores its number before it writes
/// it, and an older one must not come to lie over it.
fn follow(mut number: u64, mut write: impl FnMut(u64) -> u64) {
    loop {
        let kept = write(number);
        if kept as u32 == number as u32 {
            return;
        }
        number = kept;
    }
}

/// The number kept at slot `index`, as a shader reads it.
pub(crate) fn word(host: &HostHeap, index: u32, shifts: bool) -> Option<u32> {
    let slot = TWIN.get()?.get(index as usize)?.load(Acquire);
    let word = slot as u32;
    Some(if shifts { packed(host, kind_of(slot), word) } else { word })
}

/// Entries of lists bound by number that had none and were found in their
/// records, by what the number kept there was.
static OTHERS: [AtomicU64; 10] = [const { AtomicU64::new(0) }; 10];
/// The stages that had such entries.
static OWN_LISTS: AtomicU64 = AtomicU64::new(0);

pub(crate) fn own_list(kinds: impl Iterator<Item = usize>) {
    OWN_LISTS.fetch_add(1, Relaxed);
    kinds.for_each(|kind| _ = OTHERS[kind].fetch_add(1, Relaxed));
}

/// Of those since it was last asked; nothing if there were none.
pub(crate) fn own_lists() -> Option<String> {
    let mut line = match OWN_LISTS.swap(0, Relaxed) {
        0 => return None,
        n => format!("{n} stages, their entries:"),
    };
    for (n, kind) in OTHERS.iter().zip(KINDS) {
        match n.swap(0, Relaxed) {
            0 => {}
            n => _ = write!(line, " [{kind}: {n}]"),
        }
    }
    Some(line)
}

/// The list the old way made for a table bound from slot `first` of the
/// twin, over the entries the stage names (`bits`).
pub(crate) fn check(host: &HostHeap, shifts: bool, first: Option<u32>, words: &[u32], bits: &[u64]) {
    let mut wrong = false;
    for (at, &word) in words.iter().enumerate() {
        if bits.get(at / 64).is_none_or(|b| b & 1 << (at % 64) == 0) {
            continue;
        }
        CHECKED[0].fetch_add(1, Relaxed);
        let slot = first.and_then(|f| TWIN.get()?.get(f as usize + at)).map_or(0, |s| s.load(Acquire));
        let same = match kind_of(slot) {
            // Any raw view that reads zeros will do: each list has its own.
            // (And a view of nothing: each has its own null view of the same shape.)
            NULL_CONSTANTS => word & (BYTES_IN_HEAP | CONSTANTS_IN_HEAP) == 0
                && (!crate::descriptor::stage::in_region(word) || host.slot_shape(word) == host.slot_shape(slot as u32)),
            // A slot of its own a list, over a copy of the same bytes.
            ELSEWHERE | PIECE => word & (BYTES_IN_HEAP | CONSTANTS_IN_HEAP) == 0 && !crate::descriptor::stage::in_region(word),
            kind if shifts => packed(host, kind, slot as u32) == word || {
                let pack = 3 << larp_shader::emit::SHIFT_PACK_SHIFT;
                kind == VIEW && packed(host, kind, slot as u32) & pack == word & pack && crate::descriptor::stage::same_framed(slot as u32, word & !pack)
            },
            VIEW => slot as u32 == word || crate::descriptor::stage::same_framed(slot as u32, word),
            _ => slot as u32 == word,
        };
        if same {
            continue;
        }
        // The console reads an entry when the card runs the draw: what the table holds by
        // then counts, where the old list has what it held when the draw was translated.
        if let Some(first) = first
            && matches!(kind_of(slot), VIEW | BYTES | CONSTANTS | NULL_CONSTANTS | NULL)
        {
            let record = crate::descriptor::record_words(START.load(Relaxed) + (u64::from(first) + at as u64) * 32);
            let (kind, now, _) = number(host, record);
            let found = || match crate::descriptor::record_from_words(record) {
                Some(DecodedRecord::Staged(r)) => crate::descriptor::stage::quick(&r).map(|q| q.index),
                _ => None,
            };
            if kind != NOT_MADE && now == slot as u32 || found() == Some(slot as u32) {
                REWRITTEN.fetch_add(1, Relaxed);
                continue;
            }
        }
        wrong = true;
        if CHECKED[1].fetch_add(1, Relaxed) < 24 {
            let record = first.map_or([0; 4], |f| crate::descriptor::record_words(START.load(Relaxed) + (u64::from(f) + at as u64) * 32));
            let staged = match crate::descriptor::record_from_words(record) {
                Some(DecodedRecord::Staged(r)) => Some(r),
                _ => None,
            };
            let view = staged.as_ref().and_then(crate::descriptor::view_of_record);
            let quick = staged.as_ref().and_then(crate::descriptor::stage::quick).map(|q| (q.index, q.carried));
            tracing::warn!(
                "native bind: entry {at} of slot {first:?}: native {} {:#x}, list {word:#x}; framed {} stamp {:#x} of {:#x}, quick {quick:x?}, shapes {} {}, record {record:x?}, view {view:x?}",
                KINDS[kind_of(slot)], slot as u32, slot & FRAMED != 0, slot >> STAMP, crate::descriptor::stage::moved() & MOVED,
                host.slot_shape(slot as u32), host.slot_shape(word & 0x0FFF_FFFF)
            );
        }
    }
    if wrong && args::mode() != args::Mode::Off {
        args::wrong(args::Kind::Lists);
    }
}

/// What a number says beside its kind: the view is of a texture; of
/// per-frame memory in the fed heap.
const TEXTURE: u64 = 1 << 36;
const FRAMED: u64 = 1 << 39;
/// A bind has nothing to do for the view (`stage::Quick::settled`): for a whole
/// table its word says it, for a view or a bundle's entry bound alone its number.
const SETTLED: u64 = 1 << 40;

fn flags_of(texture: bool, framed: bool, settled: bool) -> u64 {
    let flag = |is: bool, flag: u64| if is { flag } else { 0 };
    flag(texture, TEXTURE) | flag(framed, FRAMED) | flag(settled, SETTLED)
}

/// A number as a shader reads it that takes a view's shift in its upper bits
/// (`HostShader::packed_shifts`).
fn packed(host: &HostHeap, kind: usize, word: u32) -> u32 {
    let sh = if kind == VIEW { host.slot_shift(word) } else { 0 };
    if (1..16).contains(&sh) { word | u32::from(sh >> 2) << larp_shader::emit::SHIFT_PACK_SHIFT } else { word }
}

/// The number of the view in a record's 32 bytes, its kind and what else it
/// says ([`TEXTURE`], [`FRAMED`]).
fn number(host: &HostHeap, record: [u64; 4]) -> (usize, u32, u64) {
    number_of(host, &Known::of(record))
}

fn number_of(host: &HostHeap, known: &Known) -> (usize, u32, u64) {
    let (kind, word) = match *known {
        Known::Nothing => (NULL, host.title_null()),
        Known::Bytes(.., ref r) | Known::View(ref r) => {
            if let Known::Bytes(at, len, _) = *known
                && let Some(units) = host.heap_view(at, len)
                && crate::heapfeed::holds(at, u64::from(len))
            {
                return (BYTES, BYTES_IN_HEAP | units, 0);
            }
            match crate::descriptor::stage::quick(r) {
                // (A slot carried in the record is of a view of per-frame memory, which lies
                // in the fed heap: the card's buffer is the only copy of it.)
                Some(q) => {
                    return (VIEW, q.index, flags_of(q.texture, q.carried, q.settled));
                }
                None => match nothing(host, r) {
                    Some(slot) => (NULL_CONSTANTS, slot),
                    None => (NOT_MADE, host.title_null()),
                },
            }
        }
        Known::Constants(address, size) if address == 0 || size == 0 => {
            match CARD.get().and_then(Option::as_ref) {
                Some(card) => (NULL_CONSTANTS, card.zeros),
                None => (ELSEWHERE, host.title_null()),
            }
        }
        Known::Constants(address, size) => {
            match host.heap_view(address, size).filter(|_| crate::heapfeed::holds(address, u64::from(size))) {
                Some(units) => (CONSTANTS, CONSTANTS_IN_HEAP | units),
                None => match piece_constants(host, address, size) {
                    Some(slot) => (PIECE, slot),
                    None => (ELSEWHERE, host.title_null()),
                },
            }
        }
    };
    (kind, word, 0)
}

/// The slot of constants in a piece (`crate::pieces`), where a root view could be
/// made of them as they lie: their place stands for the run, and is known here.
fn piece_constants(host: &HostHeap, address: u64, size: u32) -> Option<u32> {
    if !crate::native::complete::on() || !crate::pieces::holds(address, u64::from(size)) {
        return None;
    }
    let (_, large) = crate::pieces::large_of(address)?;
    let room = large.room(address);
    let len = piece_len(large.gpu(address), large.left(address), room, size)?;
    constants_slot(host, &large.buffer, large.offset(address), len)
}

/// The bytes a raw view of `size` bytes of constants at `gpu` shows; none off 256
/// bytes, past the buffer's end, or with no room for their size rounded up to
/// that: they are copied, as before.
fn piece_len(gpu: u64, left: u64, room: u64, size: u32) -> Option<u64> {
    let len = u64::from(size);
    (gpu.is_multiple_of(256) && len <= left && room >= len.next_multiple_of(256)).then(|| len.next_multiple_of(16).min(room))
}

/// The title's fill of a draw's table by `layout` is done (`04D9EFD0`, and
/// `04EEC8E0` of async compute).
///
/// # Safety
/// The fill's own arguments, on its thread, right after it. `block`: the
/// context's table block, or none for the fill that has no slots there.
pub unsafe fn filled(block: Option<u64>, layout: u64, table: u64) {
    if fills() && layout != 0 {
        // SAFETY: as here; the counts this fill reads.
        unsafe { store(block.map(|b| b - crate::flushlog::BLOCK), layout, table, [&[11], &[13], &[15]]) };
    }
}

/// The title's fill of a global block's table (`04FD29E0(context, object)`)
/// is done, or an entry of it was put in place after (`04E31B30`, without
/// the context). The title keeps a table a block for each half of the
/// frames, so what the card may still read is never written.
///
/// # Safety
/// The function's own arguments, on its thread, right after it.
pub unsafe fn global_filled(context: Option<u64>, object: u64) {
    if !fills() || object == 0 {
        return;
    }
    // SAFETY: a table object of the title's: its layout and its table.
    unsafe {
        let (layout, table) = (((object + 8) as *const u64).read() & !3, ((object + 16) as *const u64).read());
        if layout != 0 && table != 0 {
            store(context, layout, table, [&[10, 11], &[12, 13], &[15]]);
            GLOBALS.fetch_add(1, Relaxed);
        }
    }
}
static GLOBALS: AtomicU64 = AtomicU64::new(0);

/// The numbers of the table at `table`, from the views in `context`'s slots
/// (or, without it, from the records in the table), into the twin. `runs`:
/// where the layout counts its entries, by group.
unsafe fn store(context: Option<u64>, layout: u64, table: u64, runs: [&[u64]; 3]) {
    let Some(f) = FIXED.get().filter(|f| table >= f.start) else { return };
    let since = timed().then(Instant::now);
    // SAFETY: the title's one view heap, whose host side lives as long as it.
    let host: &'static HostHeap = unsafe { &*(f.host as *const HostHeap) };
    // Before any number is read: one found after a view moved is asked for again.
    let moved = crate::descriptor::stage::moved();
    let first = ((table - f.start) / 32) as usize;
    // SAFETY: the layout the fill has just read: its slots.
    let all = usize::from(unsafe { ((layout + 8) as *const u16).read_unaligned() }).min(1024);
    if first + all > f.twin.len() {
        return;
    }
    let twin = &f.twin[first..first + all];
    // The whole table's word is gone while its entries change.
    let whole = f.wholes.get(first);
    let mut sets: smallvec::SmallVec<[u64; SETS]> = smallvec::SmallVec::new();
    // For the rows its programs want: the sets of its per-frame views, its records of bytes.
    let rows = !f.rows.is_empty() && bundles::wants().of(layout).next().is_some();
    let mut of_sets: smallvec::SmallVec<[(usize, u64); 16]> = smallvec::SmallVec::new();
    let mut raw: smallvec::SmallVec<[(usize, crate::descriptor::Record); 8]> = smallvec::SmallVec::new();
    if let Some(w) = whole {
        w[0].store(0, Release);
        fence(SeqCst);
    }
    let mut all_of_it = Whole { entries: all as u16, ..Whole::default() };
    let (mut named, mut open) = ([0u64; 16], [0u64; 16]);
    let late = if whole.is_some() { crate::native::wanted::late().of(layout) } else { None };
    let slots = if whole.is_some() { crate::native::wanted::wants().of(layout) } else { None };
    let places = f.places.get(first..first + all).unwrap_or(&[]);
    let keep = |k: usize, at: Option<crate::native::args::Place>| {
        if let Some(place) = places.get(k) {
            let [va, len] = crate::native::args::At::pack(at);
            place[1].store(len, Relaxed);
            place[0].store(va, Release);
        }
    };
    // (What an earlier table left at slots this one has no entry for.)
    (0..places.len()).for_each(|k| keep(k, None));
    // (Before any length: [`place`] sees a place that changes under it.)
    fence(Release);
    let mut words: smallvec::SmallVec<[u32; 64]> = smallvec::smallvec![f.null; all];
    let mut shifted = words.clone();
    let mut at = layout + crate::flushlog::ENTRIES;
    let mut entries = 0;
    for (group, counts) in runs.into_iter().enumerate() {
        // SAFETY: as above, its counts.
        let count: u32 = counts.iter().map(|c| u32::from(unsafe { ((layout + c) as *const u8).read() })).sum();
        for _ in 0..count {
            // SAFETY: as above, its entries.
            let entry = unsafe { (at as *const u32).read_unaligned() };
            at += 4;
            entries += 1;
            let k = (entry >> 16 & 0x3FF) as usize;
            if k >= all {
                continue;
            }
            // SAFETY: the context's slots as the fill read them; where one is empty, the null
            // record the fill wrote into the table.
            let (slot, record) = unsafe {
                match context.map(|c| crate::flushlog::record_of(c, group, entry)) {
                    Some((record, object)) if object != 0 && record != 0 => (record, (record as *const [u64; 4]).read_unaligned()),
                    _ => (0, crate::descriptor::record_words(table + k as u64 * 32)),
                }
            };
            let known = Known::of(record);
            let (mut kind, mut word, mut flags) = number_of(host, &known);
            // Read through a slot by a program of this layout: the view a list would need.
            // Or one a bind has had to find a view of per-frame memory for.
            let among = |s: Option<[u64; 4]>| s.is_some_and(|s| s.get(k / 64).is_some_and(|w| w >> (k % 64) & 1 != 0));
            if (kind == BYTES && among(slots) || kind == NOT_MADE && among(late))
                && let Known::Bytes(.., ref r) | Known::View(ref r) = known
                && let Some(slot) = crate::descriptor::stage::frame_slot(r)
            {
                (kind, word, flags) = (VIEW, slot, FRAMED);
            }
            (words[k], shifted[k]) = (word, packed(host, kind, word));
            if !places.is_empty() {
                keep(k, crate::native::frameviews::at_fill(slot, record, &known));
            }
            twin[k].store(pack(kind, word, flags, group, moved), Release);
            if kind == NOT_MADE
                && crate::native::ready::on()
                && let Known::Bytes(.., ref r) | Known::View(ref r) = known
            {
                crate::native::ready::unnumbered(r, group, among(late));
            }
            let mut entry = entry_of(kind, flags, group);
            // A view of per-frame memory is good while its set is, which the table names.
            if whole.is_some() && kind == VIEW && flags & FRAMED != 0 && group != 1 {
                let set = match known {
                    Known::Bytes(.., ref r) | Known::View(ref r) => crate::descriptor::stage::set_of(word, r),
                    _ => None,
                };
                match set.filter(|&set| named_set(&mut sets, set, all)) {
                    Some(set) if rows => of_sets.push((k, set)),
                    Some(_) => {}
                    None => entry = crate::native::complete::Entry::Alone,
                }
            }
            if rows
                && kind == BYTES
                && let Known::Bytes(.., r) = known
            {
                raw.push((k, r));
            }
            if !all_of_it.take(entry) {
                open[k / 64] |= 1 << (k % 64);
            }
            named[k / 64] |= 1 << (k % 64);
        }
    }
    if whole.is_some() {
        // (What an earlier table left between this one's entries: nothing is read there.)
        (0..all).filter(|k| named[k / 64] >> (k % 64) & 1 == 0).for_each(|k| twin[k].store(0, Release));
    }
    if f.data != 0 {
        // SAFETY: room for the table's slots in the mapped twin. The title fills a table's
        // slots again only once the card is done with them.
        unsafe {
            std::ptr::copy_nonoverlapping(words.as_ptr(), (f.data as *mut u32).add(first), all);
            std::ptr::copy_nonoverlapping(shifted.as_ptr(), (f.data as *mut u32).add(f.slots + first), all);
        }
    }
    if let Some(w) = whole {
        // (A table has a slot for each word of these at least.)
        (0..all.div_ceil(64)).for_each(|at| f.wholes[first + at][2].store(open[at], Relaxed));
        (0..sets.len()).for_each(|at| f.wholes[first + at][1].store(sets[at], Relaxed));
        all_of_it.sets = sets.len() as u8;
        if !f.rows.is_empty() {
            let mut wanted = bundles::wants().of(layout);
            for at in 0..bundles::ROWS.min(all) {
                let place = &f.rows[first + at];
                place[0].store(0, Release);
                let Some(row) = wanted.next().filter(|_| rows) else { continue };
                let entry = |k: u32, shape: u8| row_entry(host, twin, &of_sets, &raw, k, shape);
                if let Some([what, shifts, set]) = make_row(host, row, moved, entry) {
                    place[1].store(shifts, Relaxed);
                    place[2].store(set, Relaxed);
                    place[0].store(what, Release);
                }
            }
        }
        w[0].store(all_of_it.pack(moved), Release);
    }
    count_here(0, entries, since.map_or(0, |s| s.elapsed().as_nanos() as u64));
}

/// What a row shows for entry `k` of a table just filled, declared with `shape`: the
/// slot, the bytes its raw view begins early, and what names the view for the frame
/// (`stage::bundle`). None where a bind has to look.
fn row_entry(
    host: &HostHeap,
    twin: &[AtomicU64],
    of_sets: &[(usize, u64)],
    raw: &[(usize, crate::descriptor::Record)],
    k: u32,
    shape: u8,
) -> Option<(u32, u32, u64)> {
    use crate::descriptor::stage;
    let at = k as usize;
    let number = twin.get(at)?.load(Relaxed);
    let word = number as u32;
    let nothing = || null_of(host, shape).map(|slot| (slot, 0, alone(slot)));
    if number >> 37 & 3 != 0 {
        return None;
    }
    let (slot, key) = match kind_of(number) {
        NULL => return nothing(),
        VIEW if number & FRAMED != 0 => (word, of_sets.iter().find(|s| s.0 == at)?.1),
        VIEW if number & SETTLED != 0 => (word, alone(word)),
        // (Raw bytes of per-frame memory have a raw view of their own in the thread's set.)
        BYTES if shape & 0x3F == 11 => {
            let r = &raw.iter().find(|r| r.0 == at)?.1;
            let slot = stage::frame_slot(r)?;
            (slot, stage::set_of(slot, r)?)
        }
        _ => return None,
    };
    let (shown, shift) = host.slot_meta(slot);
    if row_fit(shape & 0x7F, shown)? {
        Some((slot, if shape & 0x3F == 11 { u32::from(shift) } else { 0 }, key))
    } else {
        nothing()
    }
}

/// What names a slot of no set to [`crate::descriptor::stage::bundle`]: none of a set
/// ([`crate::descriptor::stage::set_of`]) is as high.
fn alone(slot: u32) -> u64 {
    u64::MAX - u64::from(slot)
}

/// Whether a view of shape `shown` is read where `shape` is declared, or nothing is;
/// none where it is made again in that shape (`crate::draw` `fitting`).
fn row_fit(shape: u8, shown: u8) -> Option<bool> {
    match (shape, shown) {
        (a, b) if a == b => Some(true),
        (_, 0) | (7, 2) | (0x47, 0x42) | (11, 10) => None,
        _ => Some(false),
    }
}

/// The slot of a view of nothing where `shape` is declared, for the run.
fn null_of(host: &HostHeap, shape: u8) -> Option<u32> {
    use std::sync::atomic::AtomicU32;
    static MADE: [AtomicU32; 256] = [const { AtomicU32::new(0) }; 256];
    static MAKING: Mutex<()> = Mutex::new(());
    let at = &MADE[usize::from(shape)];
    let kept = || Some(at.load(Acquire)).filter(|&slot| slot != 0);
    kept().or_else(|| {
        let _one = MAKING.lock().unwrap_or_else(|e| e.into_inner());
        kept().or_else(|| {
            let slot = host.dynamic(1)?;
            host.null_srv_of_shape(slot, shape);
            at.store(slot, Release);
            Some(slot)
        })
    })
}

/// The row `row` by what `entry` gives for each: the words kept for it.
fn make_row(
    host: &'static HostHeap,
    row: &bundles::Row,
    moved: u64,
    entry: impl Fn(u32, u8) -> Option<(u32, u32, u64)>,
) -> Option<[u64; 3]> {
    let found = row_slots(row, entry, || null_of(host, 2)).and_then(|(slots, keys, shifts)| {
        let (first, set, made) = crate::descriptor::stage::bundle(host, &keys, &slots, moved)?;
        if made {
            bundles::made_of(first, &slots);
        }
        bundles::at_fill(Some(made), slots.len());
        Some([u64::from(row.id) << 32 | u64::from(first), u64::from(shifts), set])
    });
    if found.is_none() {
        bundles::at_fill(None, 0);
    }
    found
}

type RowSlots = (smallvec::SmallVec<[u32; 16]>, smallvec::SmallVec<[u64; 16]>, u32);

/// The slots a row copies, what they show, and the shifts its stage adds; `null` for a
/// register the program does not declare.
fn row_slots(
    row: &bundles::Row,
    entry: impl Fn(u32, u8) -> Option<(u32, u32, u64)>,
    null: impl FnOnce() -> Option<u32>,
) -> Option<RowSlots> {
    let n = usize::from(row.count);
    let (mut slots, mut keys, mut shifts): RowSlots = (smallvec::smallvec![u32::MAX; n], smallvec::smallvec![0; n], 0);
    for &(at, shift, k, shape) in &row.entries {
        let (slot, bias, key) = entry(k, shape)?;
        (slots[usize::from(at)], keys[usize::from(at)]) = (slot, key);
        if shift != 0xFF {
            shifts |= ((bias >> 2) & 3) << (2 * u32::from(shift));
        }
    }
    if slots.contains(&u32::MAX) {
        let null = null()?;
        for (slot, key) in slots.iter_mut().zip(&mut keys).filter(|(s, _)| **s == u32::MAX) {
            (*slot, *key) = (null, alone(null));
        }
    }
    Some((slots, keys, shifts))
}

/// The row of id `row` of the table whose first slot is `index`, as its fill made it:
/// the first slot and the shifts of its stage. For a live state that read `moved`.
#[inline]
pub(crate) fn row_at(index: u32, moved: u64, row: u32) -> Result<(u32, u32), bundles::Not> {
    let table = whole(index, moved).map_err(|_| bundles::Not::Table)?;
    let rows = FIXED.get().map_or(&[][..], |f| f.rows);
    for at in 0..bundles::ROWS.min(usize::from(table.entries)) {
        let Some(place) = rows.get(index as usize + at) else { break };
        let what = place[0].load(Acquire);
        if (what >> 32) as u32 != row {
            continue;
        }
        let (shifts, set) = (place[1].load(Acquire) as u32, place[2].load(Acquire));
        // (A fill meanwhile: what was read may be of the one after.)
        if whole(index, moved) != Ok(table) || place[0].load(Relaxed) != what {
            return Err(bundles::Not::Table);
        }
        if !crate::descriptor::stage::set_stands(set) {
            return Err(bundles::Not::Ended);
        }
        return Ok((what as u32, shifts));
    }
    Err(bundles::Not::Made)
}

/// The most sets a table names; a view in another is looked at.
const SETS: usize = 8;

/// Whether `set` is among those a table of `slots` slots names, now if not before.
fn named_set(sets: &mut smallvec::SmallVec<[u64; SETS]>, set: u64, slots: usize) -> bool {
    if sets.iter().any(|&s| crate::descriptor::stage::same_set(s, set)) {
        return true;
    }
    let room = sets.len() < SETS.min(slots);
    if room {
        sets.push(set);
    }
    room
}

/// What an entry of that number is to its whole table.
fn entry_of(kind: usize, flags: u64, group: usize) -> crate::native::complete::Entry {
    use crate::native::complete::Entry;
    match kind {
        NULL | NULL_CONSTANTS | PIECE => Entry::Nothing,
        CONSTANTS => Entry::Constants,
        BYTES => Entry::Bytes,
        VIEW => Entry::View { framed: flags & FRAMED != 0, settled: flags & SETTLED != 0, written: group == 1 },
        ELSEWHERE => Entry::Elsewhere,
        _ => Entry::NotMade,
    }
}

/// The table whose first slot is `index`, if no view has moved since its fill,
/// `moved` read by a state that is live: what its slots show stands for that
/// state's list. Where it has entries that are not final, [`open_now`] is asked.
#[inline]
pub(crate) fn whole(index: u32, moved: u64) -> Result<Whole, Not> {
    let wholes = FIXED.get().map_or(&[][..], |f| f.wholes);
    let [word, ..] = wholes.get(index as usize).ok_or(Not::Unknown)?;
    let now = word.load(Acquire);
    let table = Whole::of(now, moved)?;
    let stands = |at: usize| wholes.get(index as usize + at).is_some_and(|w| crate::descriptor::stage::set_stands(w[1].load(Acquire)));
    if !(0..usize::from(table.sets)).all(stands) {
        return Err(Not::SetEnded);
    }
    // (A fill meanwhile: the sets may be of the one after.)
    if word.load(Relaxed) == now { Ok(table) } else { Err(Not::Unknown) }
}

/// Of the entries `bits` names and `picks`, in the table whose first slot is
/// `index`: none is one its fill left open, or each such has been found since and
/// is final now, for the state `live`. Whether one of those is a view of per-frame
/// memory. The records of the table lie from `handle` on.
pub(crate) fn open_now(index: u32, handle: u64, moved: u64, live: &crate::descriptor::stage::Live, bits: &[u64], picks: impl Iterator<Item = u32>) -> Result<bool, Not> {
    let f = FIXED.get().ok_or(Not::Unknown)?;
    let open = |at: usize| f.wholes.get(index as usize + at).map_or(u64::MAX, |w| w[2].load(Acquire));
    let mut framed = false;
    let mut one = |k: u32| {
        let slot = f.twin.get((index + k) as usize).map_or(0, |t| t.load(Acquire));
        if final_now(slot, moved)? {
            framed = true;
            let record = crate::descriptor::record_words(handle + u64::from(k) * 32);
            let Some(DecodedRecord::Staged(r)) = crate::descriptor::record_from_words(record) else { return Err(Not::SetEnded) };
            if !crate::descriptor::stage::framed_as(slot as u32, &r, live) {
                return Err(Not::SetEnded);
            }
        }
        Ok(())
    };
    for (at, &word) in bits.iter().enumerate().filter(|(_, w)| **w != 0) {
        let mut left = word & open(at);
        while left != 0 {
            one(at as u32 * 64 + left.trailing_zeros())?;
            left &= left - 1;
        }
    }
    for k in picks {
        if open(k as usize / 64) >> (k % 64) & 1 != 0 {
            one(k)?;
        }
    }
    Ok(framed)
}

/// Whether the number kept in `slot`, open at its fill, is final under the count
/// `moved`; whether it is a view of per-frame memory.
fn final_now(slot: u64, moved: u64) -> Result<bool, Not> {
    match kind_of(slot) {
        _ if slot >> 37 & 3 == 1 => Err(Not::Written),
        VIEW if slot >> STAMP != moved & MOVED => Err(Not::Moved),
        VIEW if slot & FRAMED != 0 => Ok(true),
        VIEW if slot & SETTLED != 0 => Ok(false),
        VIEW => Err(Not::Unsettled),
        ELSEWHERE => Err(Not::Elsewhere),
        _ => Err(Not::NotMade),
    }
}

/// A table that stays, after a view moved: each of its entries is asked for again
/// under the count of now, once, and its word left as a fill does.
pub(crate) fn judge_again(host: &HostHeap, index: u32, handle: u64, moved: u64, live: &crate::descriptor::stage::Live) {
    let Some(f) = FIXED.get() else { return };
    let Some([word, ..]) = f.wholes.get(index as usize) else { return };
    let was = word.load(Acquire);
    let entries = (was >> 16) as u16;
    if was == 0 || Whole::under(was, moved) {
        return;
    }
    let mut table = Whole { entries, ..Whole::default() };
    for k in 0..u32::from(entries) {
        if f.twin.get((index + k) as usize).is_none_or(|t| t.load(Acquire) == 0) {
            continue;
        }
        let at = handle + u64::from(k) * 32;
        let Some(e) = entry(host, index + k, at, moved, live) else { return };
        // (The sets beside the word are a fill's alone: these are asked one by one.)
        let now = match entry_of(e.kind, flags_of(e.texture, e.framed, e.settled), e.group as usize) {
            crate::native::complete::Entry::View { framed: true, written: false, .. } => crate::native::complete::Entry::Alone,
            now => now,
        };
        if !table.take(now) {
            // (Never cleared here: a fill meanwhile knows better, and one left open too
            // many is looked at.)
            f.wholes[(index + k / 64) as usize][2].fetch_or(1 << (k % 64), Release);
        }
    }
    // (A fill since: its word stands.)
    if word.compare_exchange(was, table.pack(moved), Release, Relaxed).is_ok() {
        crate::native::complete::judged_again();
    }
}

/// Whether one of the entries `k` names in `bits`, or any of the first `most`
/// with `every`, is bytes known by their place alone.
pub(crate) fn bytes_among(first: u32, bits: &[u64], every: bool, most: u32) -> bool {
    let Some(f) = FIXED.get() else { return true };
    let bytes = |k: u32| f.twin.get((first + k) as usize).is_none_or(|t| kind_of(t.load(Acquire)) == BYTES);
    if every {
        return (0..most).any(bytes);
    }
    bits.iter().enumerate().any(|(at, &word)| {
        let mut word = word;
        std::iter::from_fn(|| {
            let bit = (word != 0).then(|| word.trailing_zeros())?;
            word &= word - 1;
            Some(at as u32 * 64 + bit)
        })
        .any(bytes)
    })
}

/// With the check: an entry of a complete table beside its record, which a look
/// at it found to have number `word`.
pub(crate) fn entry_checked(host: &HostHeap, index: u32, handle: u64, kept: &Entry) -> Option<String> {
    let record = crate::descriptor::record_words(handle);
    let (kind, word, flags) = number(host, record);
    let differs = match kept.kind {
        // (A view of nothing has a slot for the run, and may have got a view of its own since.)
        NULL_CONSTANTS if kind == VIEW => match crate::descriptor::record_from_words(record) {
            Some(DecodedRecord::Staged(r)) => nothing(host, &r) != Some(kept.word),
            _ => true,
        },
        NULL | NULL_CONSTANTS | CONSTANTS | BYTES | PIECE => kind != kept.kind || word != kept.word && kind != NULL_CONSTANTS,
        // Per-frame: the slot the table had shows it to this list. (Its set may have ended
        // since the word was looked at, and the look at the entry found another.)
        VIEW if kept.framed => match crate::descriptor::record_from_words(record) {
            Some(DecodedRecord::Staged(r)) => !crate::descriptor::stage::shows_still(kept.was, &r),
            _ => true,
        },
        VIEW => kind != VIEW || word != kept.word || flags & SETTLED == 0,
        _ => true,
    };
    differs.then(|| {
        format!("slot {index}: {} {:#x} (before {:#x}), its record {} {word:#x}, settled {}, {record:x?}", KINDS[kept.kind], kept.word, kept.was, KINDS[kind], flags & SETTLED != 0)
    })
}

/// The slot of the view heap that `handle` names, once the twin is made.
#[inline]
pub(crate) fn index_of(handle: u64) -> Option<u32> {
    let f = FIXED.get()?;
    let at = handle.checked_sub(f.start)? / 32;
    (at < f.twin.len() as u64).then_some(at as u32)
}

/// Where the entry at slot `index` lies on the card, as its fill knew.
#[inline]
pub(crate) fn place(index: u32) -> Option<crate::native::args::Place> {
    let [at, len] = FIXED.get()?.places.get(index as usize)?;
    let va = at.load(Acquire);
    let len = len.load(Acquire);
    // A fill of these slots meanwhile: its address may not go with that length.
    (at.load(Relaxed) == va).then(|| crate::native::args::At::unpack([va, len]))?
}

/// What every fill reads and nothing writes once made, on lines of its own:
/// beside the counters each read would fetch a line another thread wrote.
#[repr(align(128))]
struct Fixed {
    host: usize,
    start: u64,
    null: u32,
    data: usize,
    slots: usize,
    twin: &'static [AtomicU64],
    /// With `LARP_NATIVE_ARGS`: where each slot's entry lies on the card
    /// (`crate::native::args::At`).
    places: &'static [[AtomicU64; 2]],
    /// With `LARP_NATIVE_COMPLETE`, at a table's first slot: its word
    /// (`crate::native::complete`); and at its first slots, the sets its views of
    /// per-frame memory are in, and a word for 64 entries: which were not final then.
    wholes: &'static [[AtomicU64; 3]],
    /// With `LARP_NATIVE_BUNDLES`, at a table's first slots: its rows of copies (the row
    /// and its first slot, the shifts, the set it lies in).
    rows: &'static [[AtomicU64; 3]],
}
static FIXED: OnceLock<Fixed> = OnceLock::new();

/// Whether each fill is timed (with the comparisons, or `LARP_NATIVE_TIME=1`).
fn timed() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| on() || checks() || std::env::var("LARP_NATIVE_TIME").is_ok_and(|v| v.trim() == "1"))
}

/// Counts a fill (`which` 0: its entries and its time) or a stage bound (1),
/// a thread for itself; told to the others now and then.
fn count_here(which: usize, entries: u64, ns: u64) {
    thread_local!(static MINE: std::cell::Cell<[u64; 4]> = const { std::cell::Cell::new([0; 4]) });
    let mut m = MINE.get();
    if which == 0 {
        (m[0], m[1], m[2]) = (m[0] + 1, m[1] + entries, m[2] + ns);
    } else {
        m[3] += 1;
    }
    if m[0] + m[3] >= 512 {
        (0..3).for_each(|i| _ = FILLS[i].fetch_add(m[i], Relaxed));
        TAKEN.fetch_add(m[3], Relaxed);
        m = [0; 4];
    }
    MINE.set(m);
}

/// The slot of a view of nothing, one for each kind the title made, never let
/// go: such a view shows nothing that could change.
fn nothing(host: &HostHeap, r: &crate::descriptor::Record) -> Option<u32> {
    static MADE: Mutex<Vec<((u32, u32), Option<u32>)>> = Mutex::new(Vec::new());
    let key = (r.i, r.generation);
    let mut made = MADE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, slot)) = made.iter().find(|m| m.0 == key) {
        return *slot;
    }
    let view = crate::descriptor::view_of_record(r);
    let empty = view.as_ref().filter(|v| match v {
        crate::descriptor::View::Placed(_, _, desc) => desc[10] == 0 && desc[11] == 0,
        v => crate::descriptor::stage::of_nothing(v),
    });
    let slot = empty.and_then(|v| host.dynamic(1).inspect(|&slot| host.make_null_for(slot, v)));
    // (Only what is empty is kept here: few records, asked for often.)
    if slot.is_some() {
        tracing::info!("slot numbers: a view of nothing, record {:#x} {:#x}, has slot {slot:?} for the run", r.i, r.generation);
        made.push((key, slot));
    }
    slot
}

/// The list made of the transient table at `table`, slot `first` of the view
/// heap of `slots` slots: `entries` gives each entry's place in the table,
/// its number, whether it was put off and whether work is owed for it at
/// the next use.
pub(crate) fn compare(
    host: &HostHeap,
    (table, first, slots): (u64, u32, u32),
    layout: u64,
    entries: impl Iterator<Item = (u32, u32, bool, bool)>,
) {
    let Some(twin) = TWIN.get() else {
        make(host, table, first, slots);
        return;
    };
    if HOST.load(Relaxed) != std::ptr::from_ref(host) as usize {
        return;
    }
    LISTS.fetch_add(1, Relaxed);
    for (k, word, deferred, owed) in entries {
        if deferred {
            DEFERRED.fetch_add(1, Relaxed);
            continue;
        }
        OWED.fetch_add(u64::from(owed), Relaxed);
        let had = twin.get((first + k) as usize).map_or(0, |s| s.load(Acquire));
        let (kind, native) = (kind_of(had), had as u32);
        if kind < NULL_CONSTANTS && native == word {
            SAME[kind].fetch_add(1, Relaxed);
            continue;
        }
        let is = if word == host.title_null() {
            NULL
        } else if word & BYTES_IN_HEAP != 0 {
            BYTES
        } else if word & CONSTANTS_IN_HEAP != 0 {
            CONSTANTS
        } else if crate::descriptor::stage::in_region(word) {
            VIEW
        } else {
            OWN
        };
        OTHER[kind][is].fetch_add(1, Relaxed);
        if kind < NULL_CONSTANTS && SAID.fetch_add(1, Relaxed) < 24 {
            tracing::info!(
                "slot numbers: differ at table {table:#x} layout {layout:#x} entry {k}: native {} {native:#x}, list {} {word:#x}",
                KINDS[kind], KINDS[is]
            );
        }
    }
}

/// A stage read a table through the table's own list, or through a copy.
#[inline]
pub(crate) fn used(shared: bool) {
    if on() {
        USES[usize::from(!shared)].fetch_add(1, Relaxed);
    }
}

pub(crate) fn report(frames: u64) {
    let per = |a: &AtomicU64| a.swap(0, Relaxed) as f64 / frames as f64;
    if switches()[0] {
        let mut line = format!("bound natively {:.0}; the old way:", per(&TAKEN));
        for (n, why) in LEFT.iter().zip(WHYS) {
            let _ = write!(line, " [{why}] {:.0}", per(n));
        }
        let _ = write!(line, "; entries checked {:.0}, wrong {:.3}, rewritten since {:.1}; numbers found again {:.1}; global tables filled {:.1}; constant buffers with a slot {}", per(&CHECKED[0]), per(&CHECKED[1]), per(&REWRITTEN), per(&AGAIN), per(&GLOBALS), CONSTANTS_MADE.load(Relaxed));
        if let Some(all) = HELD.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let mut all: Vec<_> = all.into_iter().collect();
            all.sort_by_key(|a| std::cmp::Reverse(a.1));
            let top: String = all.iter().take(22).map(|(k, n)| format!(" [{:.0} {k}]", *n as f64 / frames as f64)).collect();
            tracing::info!("native bind, what holds stages per frame:{top}");
        }
        if let Some(all) = WITHOUT.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let mut all: Vec<_> = all.into_iter().collect();
            all.sort_by_key(|(_, (n, _))| std::cmp::Reverse(*n));
            let mut top = String::new();
            for ((table, k, kind, tag, carried), (n, r)) in all.iter().take(14) {
                let table = if *table == u32::MAX { "a draw's".into() } else { table.to_string() };
                let _ = write!(top, " [table {table} entry {k}: {} {:.0}, record kind {tag} carries {carried:#x}, {r:x?}]", KINDS[*kind], *n as f64 / frames as f64);
            }
            tracing::info!("native bind, entries without a number per frame:{top}");
        }
        if !on() {
            let _ = write!(line, "; fills {:.0}, entries {:.0} in {:.2} ms", per(&FILLS[0]), per(&FILLS[1]), per(&FILLS[2]) / 1e6);
        }
        tracing::info!("native bind, stages per frame over {frames} frames: {line}");
    }
    if !on() {
        return;
    }
    let mut line = format!(
        "fills {:.0}, entries {:.0} in {:.2} ms; lists compared {:.0}; same:",
        per(&FILLS[0]), per(&FILLS[1]), per(&FILLS[2]) / 1e6, per(&LISTS)
    );
    for (n, k) in SAME.iter().zip(KINDS).take(5) {
        let _ = write!(line, " {k} {:.1}", per(n));
    }
    line.push_str("; not the same (native, list):");
    for (row, k) in OTHER.iter().zip(KINDS) {
        for (n, is) in row.iter().zip(KINDS) {
            let n = per(n);
            if n > 0.0 {
                let _ = write!(line, " [{k}, {is}] {n:.2}");
            }
        }
    }
    let _ = write!(line, "; put off {:.1}; work owed {:.1}; uses of the table's list {:.0}, of a stage's own {:.0}", per(&DEFERRED), per(&OWED), per(&USES[0]), per(&USES[1]));
    tracing::info!("slot numbers, per frame over {frames} frames: {line}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constants_are_shown_where_they_lie_only_where_a_root_view_could_be() {
        assert_eq!(piece_len(0x1_0000, 4096, 4096, 200), Some(208), "whole rows of 16 bytes");
        assert_eq!(piece_len(0x1_0000, 200, 256, 200), Some(208));
        assert_eq!(piece_len(0x1_0010, 4096, 4096, 200), None, "off 256 bytes");
        assert_eq!(piece_len(0x1_0000, 128, 4096, 200), None, "they run past the buffer");
        assert_eq!(piece_len(0x1_0000, 4096, 208, 200), None, "no room");
    }

    /// A fill stores its number and writes it while an older one is being
    /// written: the last one written is the one kept.
    #[test]
    fn an_older_number_never_stays_over_a_fills() {
        let (mut kept, mut card) = (5u64, 0u64);
        let mut writes = 0;
        follow(5, |n| {
            writes += 1;
            if writes == 1 {
                // (The fill's own write for the card, which this one lands on.)
                kept = 9;
            }
            card = n;
            kept
        });
        assert_eq!((card, writes), (9, 2));
        follow(9, |n| {
            card = n;
            kept
        });
        assert_eq!(card, 9);
    }

    #[test]
    fn lists_go_with_the_arguments_unless_said_otherwise() {
        for with in [false, true] {
            assert_eq!(switched(None, with), [with; 2]);
            assert_eq!(switched(Some("compute"), with), [true, false]);
            assert_eq!(switched(Some(" all "), with), [true, true]);
            assert_eq!(switched(Some("0"), with), [false, false], "off for itself, to tell the two apart");
        }
    }

    #[test]
    fn what_a_number_says_stands_beside_its_stamp() {
        for moved in [0, 1, MOVED, MOVED + 5] {
            for flags in [0, TEXTURE, SETTLED, TEXTURE | SETTLED] {
                let slot = pack(VIEW, u32::MAX, flags, 1, moved);
                assert_eq!((slot as u32, kind_of(slot), slot >> 37 & 3), (u32::MAX, VIEW, 1));
                assert_eq!(slot & (TEXTURE | FRAMED | SETTLED), flags);
                assert!(!asks_again(slot, moved, |_| false));
                assert!(asks_again(slot, moved + 1, |_| true), "settled or not, it stands until a view moves");
            }
        }
    }

    #[test]
    fn a_table_names_each_set_once_and_no_more_than_it_has_room_for() {
        let set = |slot: u64, serial: u64| slot << 46 | serial;
        let mut sets = smallvec::SmallVec::new();
        assert!(named_set(&mut sets, set(5, 1), 2) && named_set(&mut sets, set(9, 1), 2), "one slot speaks for its set");
        assert!(named_set(&mut sets, set(1, 2), 2));
        assert!(!named_set(&mut sets, set(2, 3), 2), "a table of two slots");
        assert_eq!(sets[..], [set(5, 1), set(1, 2)]);
        assert!((3..=8).all(|n| named_set(&mut sets, n, 100)) && !named_set(&mut sets, 9, 100));
        assert!(named_set(&mut sets, set(7, 8), 100), "one already named");
    }

    #[test]
    fn a_row_has_every_register_and_the_shifts_of_its_raw_views() {
        let row = bundles::Row { id: 1, count: 4, entries: vec![(0, 0xFF, 7, 2), (3, 15, 8, 11), (1, 14, 9, 11)] };
        let entry = |k: u32, shape: u8| Some((100 + k, if shape == 11 { 4 * (k - 7) } else { 12 }, u64::from(k)));
        let (slots, keys, shifts) = row_slots(&row, entry, || Some(5)).unwrap();
        assert_eq!(slots[..], [107, 109, 5, 108]);
        assert_eq!(keys[..], [7, 9, alone(5), 8]);
        assert_eq!(shifts, 1 << 30 | 2 << 28, "as a bind puts them together");
        assert!(row_slots(&row, |k, _| (k != 8).then_some((k, 0, 0)), || Some(5)).is_none(), "one entry a bind has to look at");
        assert!(row_slots(&row, entry, || None).is_none());
    }

    #[test]
    fn a_view_of_another_shape_is_nothing_or_left_to_the_bind() {
        assert_eq!([(2, 2), (0x42, 0x42), (11, 11)].map(|(a, b)| row_fit(a, b)), [Some(true); 3]);
        assert_eq!([(7, 2), (0x47, 0x42), (11, 10), (2, 0)].map(|(a, b)| row_fit(a, b)), [None; 4]);
        assert_eq!([(2, 7), (10, 11), (2, 0x42)].map(|(a, b)| row_fit(a, b)), [Some(false); 3]);
    }

    #[test]
    fn an_open_entry_is_final_once_its_view_is_found() {
        assert_eq!(final_now(pack(NOT_MADE, 0, 0, 0, 5), 5), Err(Not::NotMade));
        assert_eq!(final_now(pack(VIEW, 7, SETTLED, 0, 5), 5), Ok(false));
        assert_eq!(final_now(pack(VIEW, 7, FRAMED, 0, 5), 5), Ok(true));
        assert_eq!(final_now(pack(VIEW, 7, 0, 0, 5), 5), Err(Not::Unsettled));
        assert_eq!(final_now(pack(VIEW, 7, SETTLED, 0, 5), 6), Err(Not::Moved), "its number may be another's");
        assert_eq!(final_now(pack(VIEW, 7, FRAMED | SETTLED, 1, 5), 5), Err(Not::Written));
        assert_eq!(final_now(pack(ELSEWHERE, 7, 0, 2, 5), 5), Err(Not::Elsewhere));
        assert_eq!(final_now(0, 0), Err(Not::NotMade), "nothing filled there");
    }

    #[test]
    fn a_per_frame_view_is_asked_for_again_once_its_set_has_ended() {
        let kept = pack(VIEW, 7, 0, 0, 5);
        let framed = pack(VIEW, 7, FRAMED, 0, 5);
        let never = |_: u32| -> bool { panic!("a kept view is told by the count alone") };
        assert!(!asks_again(kept, 5, never));
        assert!(asks_again(kept, 6, never), "views have moved since");
        assert!(!asks_again(framed, 5, |word| word == 7));
        assert!(asks_again(framed, 5, |_| false), "nothing was counted, but the slot is another view's");
        assert!(asks_again(pack(NOT_MADE, 0, 0, 0, 5), 5, never));
        assert!(!asks_again(pack(BYTES, 7, 0, 2, 4), 5, never), "bytes of the graphics heap have no slot to lose");
    }
}
