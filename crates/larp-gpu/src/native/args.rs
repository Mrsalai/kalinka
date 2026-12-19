//! Root arguments from what the engine's fill of a table knew
//! (`LARP_NATIVE_ARGS=1`): the card's address of a buffer or of constants, and
//! the slot of a view, kept by the table's place ([`crate::slotwords`]). A bind
//! takes them from there and reads no console descriptor.
//!
//! The memory the engine makes per-frame data and constants in is one buffer on
//! the card (`crate::heapfeed`), so an address is an addition, done once at the
//! fill ([`At::of`]).
//!
//! `LARP_NATIVE_ARGS=check` binds as before and compares every argument. The
//! report says, by kind, how many are the same, differ, or have no native
//! source yet.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use crate::descriptor::DecodedRecord;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    Off,
    On,
    Check,
}

pub(crate) fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let mode = match std::env::var("LARP_NATIVE_ARGS").as_deref().map(str::trim) {
            Ok("1") => Mode::On,
            Ok("check") => Mode::Check,
            _ => Mode::Off,
        };
        if mode != Mode::Off {
            tracing::info!(?mode, "native arguments: addresses and slots from the engine's fills");
        }
        mode
    })
}

/// Where a table's entry lies on the card.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct At {
    pub(crate) va: u64,
    /// Bytes of the view that are there.
    pub(crate) len: u32,
    /// It is constants, and can be bound as they are: on 256 bytes, with room
    /// for their size rounded up to that.
    pub(crate) constants: bool,
    /// It is a buffer's view, not constants.
    pub(crate) buffer: bool,
    /// The large buffer of streamed memory it lies in (`crate::pieces`), which
    /// the list has to hold; none: the graphics heap's.
    pub(crate) piece: Option<u16>,
}

/// What a table's entry is to a bind.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Place {
    /// Nothing is bound there: zeros are read.
    Nothing,
    At(At),
}

/// A record of a table, taken apart once for all who ask of it at a fill.
#[derive(Clone, Copy)]
pub(crate) enum Known {
    /// No view of ours.
    Nothing,
    Constants(u64, u32),
    /// A view of these bytes of the graphics heap, which its record carries.
    Bytes(u64, u32, crate::descriptor::Record),
    View(crate::descriptor::Record),
}

impl Known {
    #[inline]
    pub(crate) fn of(record: [u64; 4]) -> Self {
        match crate::descriptor::record_from_words(record) {
            None => Known::Nothing,
            Some(DecodedRecord::Constant(address, size)) => Known::Constants(address, size),
            Some(DecodedRecord::Staged(r)) => match crate::descriptor::stage::carried_bytes(&r) {
                Some((at, len)) => Known::Bytes(at, len, r),
                None => Known::View(r),
            },
        }
    }
}

impl At {
    const VALID: u64 = 1 << 63;
    const CONSTANTS: u64 = 1 << 62;
    const BUFFER: u64 = 1 << 61;
    const NOTHING: u64 = 1 << 60;
    const FLAGS: u64 = Self::VALID | Self::CONSTANTS | Self::BUFFER | Self::NOTHING;

    /// Of the entry with console record `record`, if it lies in the engine's
    /// graphics heap or in memory with an address of ours (`crate::pieces`:
    /// streamed buffers, and with `LARP_NATIVE` the engine's own).
    pub(crate) fn of(record: [u64; 4]) -> Option<Place> {
        Self::of_known(&Known::of(record))
    }

    pub(crate) fn of_known(known: &Known) -> Option<Place> {
        let (address, len, buffer) = match *known {
            Known::Nothing => return Some(Place::Nothing),
            Known::Constants(address, size) => (address, size, false),
            Known::Bytes(address, len, _) => (address, len, true),
            Known::View(ref r) => {
                let (address, len) = Self::placed(r)?;
                (address, len, true)
            }
        };
        if address == 0 || len == 0 {
            return Some(Place::Nothing);
        }
        if !address.is_multiple_of(4) {
            return None;
        }
        let bound = |va: u64, room: u64| !buffer && va.is_multiple_of(256) && room >= u64::from(len).next_multiple_of(256);
        if let Some(copy) = crate::heapfeed::copy_holding(address, u64::from(len)) {
            let va = copy.gpu(address);
            return Some(Place::At(At { va, len, constants: bound(va, copy.room(address)), buffer, piece: None }));
        }
        if !crate::pieces::holds(address, u64::from(len)) {
            return None;
        }
        let (slot, copy) = crate::pieces::large_of(address)?;
        let va = copy.gpu(address);
        let constants = bound(va, copy.room(address));
        // (Constants that cannot be bound are copied, all of them.)
        let whole = u64::from(len) <= copy.left(address);
        let len = u64::from(len).min(copy.left(address)) as u32;
        (buffer || constants || whole).then_some(Place::At(At { va, len, constants, buffer, piece: Some(slot) }))
    }

    /// The bytes of a raw or structured view the engine placed at an address
    /// of ours.
    fn placed(r: &crate::descriptor::Record) -> Option<(u64, u32)> {
        let view = crate::descriptor::view_of_record(r)?;
        let (address, len) = crate::descriptor::host::buffer_range(&view)?;
        let len = u32::try_from(len).ok()?;
        (len != 0 && crate::pieces::holds(address, u64::from(len))).then_some((address, len))
    }

    pub(crate) fn pack(place: Option<Place>) -> [u64; 2] {
        let a = match place {
            None => return [0; 2],
            Some(Place::Nothing) => return [Self::VALID | Self::NOTHING, 0],
            Some(Place::At(a)) => a,
        };
        let bit = |is: bool, bit: u64| if is { bit } else { 0 };
        [
            Self::VALID | bit(a.constants, Self::CONSTANTS) | bit(a.buffer, Self::BUFFER) | a.va,
            u64::from(a.len) | a.piece.map_or(0, |p| u64::from(p) + 1) << 32,
        ]
    }

    pub(crate) fn unpack([va, len]: [u64; 2]) -> Option<Place> {
        if va & Self::VALID == 0 {
            return None;
        }
        if va & Self::NOTHING != 0 {
            return Some(Place::Nothing);
        }
        Some(Place::At(At {
            va: va & !Self::FLAGS,
            len: len as u32,
            constants: va & Self::CONSTANTS != 0,
            buffer: va & Self::BUFFER != 0,
            piece: ((len >> 32) as u32).checked_sub(1).map(|p| p as u16),
        }))
    }

    /// The title's address of it.
    pub(crate) fn address(self) -> Option<u64> {
        let of = |copy: &crate::shadow::Shadow, start: u64| Some(start + self.va.checked_sub(copy.gpu(start))?);
        match self.piece {
            None => {
                let start = crate::heapfeed::start()?;
                of(crate::heapfeed::copy_holding(start, 16)?, start)
            }
            Some(piece) => {
                let large = crate::pieces::large(piece)?;
                of(&large, large.span().0)
            }
        }
    }

    /// As a root constant buffer view.
    pub(crate) fn as_constants(self) -> Option<u64> {
        self.constants.then_some(self.va)
    }

    /// As a root shader resource view of at least `need` bytes: from the 16
    /// bytes below, and how many the shader adds.
    pub(crate) fn as_bytes(self, need: u32) -> Option<(u64, u32)> {
        if self.len < need || !(self.buffer || self.constants) {
            return None;
        }
        let bias = (self.va & 15) as u32;
        Some((self.va - u64::from(bias), bias))
    }
}

impl Place {
    pub(crate) fn as_constants(self) -> Option<u64> {
        match self {
            Place::Nothing => crate::shadow::zeros(),
            Place::At(at) => at.as_constants(),
        }
    }

    pub(crate) fn as_bytes(self, need: u32) -> Option<(u64, u32)> {
        match self {
            Place::Nothing => crate::shadow::zeros().map(|z| (z, 0)),
            Place::At(at) => at.as_bytes(need),
        }
    }

    /// A buffer's bytes in the graphics heap, by the title's address: for one
    /// too short to be bound where it is.
    pub(crate) fn short_bytes(self) -> Option<(u64, u32)> {
        match self {
            Place::At(at) if at.buffer && at.piece.is_none() => Some((at.address()?, at.len)),
            _ => None,
        }
    }

    /// Constants that cannot be bound where they are, by the title's address.
    pub(crate) fn copied_constants(self) -> Option<(u64, u32)> {
        match self {
            Place::At(at) if !at.buffer && !at.constants => Some((at.address()?, at.len)),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
#[repr(usize)]
pub(crate) enum Kind {
    Constants,
    Bytes,
    View,
    Unordered,
    Bundles,
    /// The tables of a stage, by their lists of numbers (`crate::slotwords`).
    Lists,
}
pub(crate) const KINDS: usize = 6;
const NAMES: [&str; KINDS] = ["constants", "buffers by address", "views", "unordered views", "bundles", "table lists"];
// By kind: the same, others, without a native source. Then the entries of
// bundles and those found the old way, then [`LACKS`] of single views and of
// entries of bundles.
super::tally::tally!(COUNTS, count, 3 * KINDS + 2 + 2 * LACKS.len());
const ENTRIES: usize = 3 * KINDS;
const LACKING: usize = ENTRIES + 2;
static SAID: AtomicU64 = AtomicU64::new(0);

/// An argument bound natively, or not for want of a source.
pub(crate) fn took(kind: Kind, native: bool) {
    count(3 * kind as usize + if native { 0 } else { 2 }, 1);
}

/// Why an entry's view has no native source.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(usize)]
pub(crate) enum Lack {
    Number,
    Made,
    Nothing,
    Constants,
    Bytes,
    Framed,
    Array,
    Typed,
    Ready,
}
const LACKS: [&str; 9] = [
    "no number",
    "view not made",
    "a view of nothing",
    "constants read as a view",
    "bytes of the graphics heap by another than a raw view",
    "per-frame bytes read raw",
    "a texture where an array is declared",
    "a typed buffer read raw",
    "not made ready",
];

pub(crate) fn lacks(in_bundle: bool, why: Lack) {
    count(LACKING + LACKS.len() * usize::from(in_bundle) + why as usize, 1);
}

/// A bundle of `all` entries was bound, `old` of them from their records.
pub(crate) fn entries(all: u64, old: u64) {
    count(ENTRIES, all);
    if old != 0 {
        count(ENTRIES + 1, old);
    }
}

/// What the views without a source lack, as one line; none: nothing.
fn lacking() -> Option<String> {
    let mut line = String::new();
    for (all, of) in COUNTS[LACKING..].chunks(LACKS.len()).zip(["single views", "entries of bundles"]) {
        let counts: Vec<u64> = all.iter().map(super::tally::take).collect();
        if counts.iter().any(|&n| n != 0) {
            let whys: String = counts.iter().zip(LACKS).filter(|(n, _)| **n != 0).map(|(n, why)| format!(" [{why}: {n}]")).collect();
            line += &format!(" {of}:{whys};");
        }
    }
    let [all, old] = [0, 1].map(|i| super::tally::take(&COUNTS[ENTRIES + i]));
    if old != 0 {
        line += &format!(" of {all} entries bound in bundles {old} were read from their records");
    }
    (!line.is_empty()).then_some(line)
}

/// Arguments of the kind numbered `kind`: bound natively, and for want of a
/// source not.
pub(crate) fn took_many(kind: usize, [native, not]: [u64; 2]) {
    for (of, n) in [(0, native), (2, not)] {
        if n != 0 {
            count(3 * kind + of, n);
        }
    }
}

/// One counted as the same is not.
pub(crate) fn wrong(kind: Kind) {
    count(3 * kind as usize, u64::MAX);
    count(3 * kind as usize + 1, 1);
}

/// Where entries without a native source lie, by kind and memory (with the
/// check): which memory to see to next.
static ELSEWHERE: std::sync::Mutex<std::collections::BTreeMap<(usize, &'static str), u64>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

pub(crate) fn elsewhere(kind: Kind, record: [u64; 4]) {
    use crate::descriptor::{View, stage};
    let range = match crate::descriptor::record_from_words(record) {
        None => None,
        Some(DecodedRecord::Constant(at, len)) => Some((at, u64::from(len))),
        Some(DecodedRecord::Staged(r)) => stage::carried_bytes(&r).map(|(at, len)| (at, u64::from(len))).or_else(|| {
            match crate::descriptor::view_of_record(&r)? {
                View::Constant(at, len) => Some((at, u64::from(len))),
                view => crate::descriptor::host::buffer_range(&view),
            }
        }),
    };
    let of = match range {
        None => "nothing",
        Some((at, len)) if at == 0 || len == 0 => "nothing",
        Some((at, len)) => {
            let (a, l) = (at as usize, len as usize);
            if crate::heapfeed::holds(at, len) {
                "the graphics heap, but too short or off 256 bytes"
            } else if crate::pieces::holds(at, len) {
                if At::of(record).is_some() {
                    "a piece, of which its fill kept nothing"
                } else if !at.is_multiple_of(4) {
                    "a piece, off 4 bytes"
                } else if crate::pieces::large_of(at).is_none() {
                    "a piece with no large buffer"
                } else {
                    "a piece, past the end of its large buffer"
                }
            } else if crate::regions::owned(a, l) {
                "memory the card owns"
            } else if crate::regions::in_wc_heap(a, l) {
                "the write-combined heap"
            } else if crate::regions::in_coherent(a, l) {
                "coherent memory"
            } else {
                "elsewhere"
            }
        }
    };
    *ELSEWHERE.lock().unwrap_or_else(|e| e.into_inner()).entry((kind as usize, of)).or_default() += 1;
}

/// The argument the old way gave beside the native one, if there is one.
pub(crate) fn compared<T: PartialEq + std::fmt::LowerHex>(kind: Kind, native: Option<T>, old: T, what: impl FnOnce() -> String) {
    let Some(native) = native else { return took(kind, false) };
    if native == old {
        return took(kind, true);
    }
    count(3 * kind as usize + 1, 1);
    if SAID.fetch_add(1, Relaxed) < 40 {
        tracing::warn!("native arguments: {} differ: native {native:#x}, old {old:#x}; {}", NAMES[kind as usize], what());
    }
}

/// Called with the frame line, says it every thirty seconds.
pub(crate) fn report() {
    static LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    if mode() == Mode::Off {
        return;
    }
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.is_some_and(|l| l.elapsed().as_secs() < 30) {
        return;
    }
    *last = Some(std::time::Instant::now());
    let line: String = COUNTS
        .chunks(3)
        .zip(NAMES)
        .map(|(c, name)| {
            let [same, other, none] = [0, 1, 2].map(|i| super::tally::take(&c[i]));
            let all = (same + other + none).max(1);
            format!(" [{name}: native {same} ({:.1}%), differ {other}, no source {none}]", same as f64 * 100.0 / all as f64)
        })
        .collect();
    tracing::info!("native arguments ({:?}):{line}", mode());
    crate::draw::whole::report();
    if let Some(line) = lacking() {
        tracing::info!("native arguments, views without a source, by what they lack:{line}");
    }
    if let Some(own) = crate::slotwords::own_lists() {
        tracing::info!("native arguments, table lists with entries read from their records: {own}");
    }
    let refused = crate::slotwords::refused();
    if !refused.is_empty() {
        tracing::info!("native arguments, stages whose table lists are made as before:{refused}");
    }
    let left = std::mem::take(&mut *ELSEWHERE.lock().unwrap_or_else(|e| e.into_inner()));
    if !left.is_empty() {
        let line: String = left.iter().map(|((kind, of), n)| format!(" [{} in {of}: {n}]", NAMES[*kind])).collect();
        tracing::info!("native arguments, without a source:{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_views_lack_is_said_once() {
        lacks(true, Lack::Array);
        lacks(true, Lack::Array);
        lacks(false, Lack::Made);
        entries(39, 2);
        crate::native::tally::told(|| count(0, 0));
        let line = lacking().unwrap();
        assert!(line.contains("single views: [view not made: 1];"), "{line}");
        assert!(line.contains("entries of bundles: [a texture where an array is declared: 2];"), "{line}");
        assert!(line.contains("of 39 entries bound in bundles 2 were"), "{line}");
        assert_eq!(lacking(), None);
    }

    #[test]
    fn an_address_is_kept_whole_and_bound_where_it_may_be() {
        let constants = At { va: 0x2_eb20_0100, len: 200, constants: true, buffer: false, piece: None };
        let off = At { va: 0x2_eb20_0110, len: 200, constants: false, buffer: false, piece: None };
        let buffer = At { va: 0x2_eb20_0114, len: 64, constants: false, buffer: true, piece: None };
        let streamed = At { piece: Some(0), ..constants };
        for at in [constants, off, buffer, streamed, At { piece: Some(u16::MAX), ..constants }] {
            assert_eq!(At::unpack(At::pack(Some(Place::At(at)))), Some(Place::At(at)));
        }
        for place in [None, Some(Place::Nothing)] {
            assert_eq!(At::unpack(At::pack(place)), place);
        }
        assert_eq!(constants.as_constants(), Some(0x2_eb20_0100));
        assert_eq!(constants.as_bytes(200), Some((0x2_eb20_0100, 0)));
        assert_eq!((off.as_constants(), off.as_bytes(16)), (None, None), "constants off 256 bytes are copied, as before");
        assert_eq!(buffer.as_constants(), None, "a buffer's view is not taken for constants");
        assert_eq!(buffer.as_bytes(64), Some((0x2_eb20_0110, 4)));
        assert_eq!(buffer.as_bytes(65), None, "more is read than is there");
        // What is copied is never what can be bound, nor one kind for the other.
        for place in [constants, buffer, streamed].map(Place::At).into_iter().chain([Place::Nothing]) {
            assert_eq!(place.copied_constants(), None, "{place:?}");
        }
        for place in [constants, off, At { piece: Some(1), ..buffer }].map(Place::At).into_iter().chain([Place::Nothing]) {
            assert_eq!(place.short_bytes(), None, "{place:?}");
        }
    }
}
