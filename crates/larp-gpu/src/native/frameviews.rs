//! Views of per-frame memory kept as an address and a size
//! (`LARP_NATIVE_FRAME_VIEWS=1`).
//!
//! The engine makes about 5,200 views a frame of memory it hands out anew
//! each frame. Each is described to the device in the console's words, taken
//! apart, numbered by its shape and written down as a record; the fill of a
//! table copies the record and a bind takes it apart again. The memory is one
//! buffer on the card (`crate::heapfeed`), so where such a view lies there is
//! an addition. Here it is done once, when the view is made, and kept beside
//! the view's slot ([`place_of`]); the record is put together from the
//! address, with nothing described in between.
//!
//! The record itself is still written, for who reads it: the engine's fills
//! (`04D9EFD0`, `04EEC8E0`, `04FD29E0`) and `04E31BB0`, which copy its 32
//! bytes into a table; `crate::slotwords`, which numbers a table's entries
//! from them; and `crate::draw`, wherever a bind goes the old way.
//!
//! `LARP_NATIVE_FRAME_VIEWS=check` makes every view as before and compares
//! the record and the place with ours.

use std::cell::{Cell, RefCell};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Acquire, Ordering::Relaxed, Ordering::Release};

use super::args::{At, Known, Place};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Off,
    On,
    Check,
}

pub fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("LARP_NATIVE_FRAME_VIEWS").as_deref().map(str::trim) {
        Ok("1") => Mode::On,
        Ok("check") => Mode::Check,
        _ => Mode::Off,
    })
}

/// What a shader reads of a buffer, beside where it begins.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Bytes {
    /// Of the whole buffer.
    pub width: u32,
    pub elements: u32,
    /// 0: raw or typed.
    pub stride: u32,
    pub format: u32,
    pub raw: bool,
}

/// A view as its maker says it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Made {
    Shader { slot: u64, address: u64, bytes: Bytes },
    Constants { slot: u64, address: u64, size: u32 },
}

impl Bytes {
    /// The console's two descriptions of it.
    fn described(self, address: u64) -> ([u32; 14], [u32; 16]) {
        let resource = [1, 0, 0, 0, self.width, 0, 1, 0x1_0001, 0, 1, 0, 1, 0, 0];
        let mut view = [0u32; 16];
        view[..3].copy_from_slice(&[self.format, 1, 0x1688]);
        view[6..9].copy_from_slice(&[self.elements, self.stride, u32::from(self.raw)]);
        (view[10], view[11]) = (address as u32, (address >> 32) as u32);
        (resource, view)
    }

    /// Of the console's descriptions, if it is a buffer's from its start on.
    pub fn of(resource: &[u32; 14], view: &[u32; 16]) -> Option<(u64, Self)> {
        let address = u64::from(view[10]) | u64::from(view[11]) << 32;
        let bytes = Self { width: resource[4], elements: view[6], stride: view[7], format: view[0], raw: view[8] != 0 };
        let (mut r, mut v) = (*resource, *view);
        // (What nothing reads: the padding, and the console's own words.)
        (r[1], r[13], v[3], v[9]) = (0, 0, 0, 0);
        v[12..].fill(0);
        (bytes.described(address) == (r, v)).then_some((address, bytes))
    }
}

thread_local! {
    /// The numbers of the shapes this thread made last, and the bytes each shows.
    static SHAPES: RefCell<std::collections::HashMap<Bytes, (u32, u32)>> = RefCell::new(std::collections::HashMap::new());
    static SEEN: Cell<Option<Made>> = const { Cell::new(None) };
    /// The old way is under way: its calls are not taken again.
    static INSIDE: Cell<bool> = const { Cell::new(false) };
}
const SHAPES_KEPT: usize = 4096;

/// The record of a view, and where it lies on the card; none where the view is
/// not of per-frame memory the card holds, or of a shape not seen yet.
fn shader_record(address: u64, bytes: Bytes) -> Option<([u32; 8], Place)> {
    let copy = crate::heapfeed::copy_holding(address, u64::from(bytes.width.max(1)))?;
    let known = SHAPES.with_borrow(|s| s.get(&bytes).copied());
    let (shape, len) = match known {
        Some(known) => known,
        None => {
            let (resource, view) = bytes.described(address);
            let found = crate::descriptor::frame_shape(&resource, &view)?;
            SHAPES.with_borrow_mut(|s| {
                if s.len() >= SHAPES_KEPT {
                    s.clear();
                }
                s.insert(bytes, found);
            });
            found
        }
    };
    if !address.is_multiple_of(4) || !crate::heapfeed::holds(address, u64::from(len)) {
        return None;
    }
    let at = At { va: copy.gpu(address), len, constants: false, buffer: true, piece: None };
    Some((crate::descriptor::frame_record(shape, address, len)?, Place::At(at)))
}

fn constants_record(address: u64, size: u32) -> Option<([u32; 8], Place)> {
    if address == 0 || size == 0 || !address.is_multiple_of(4) {
        return None;
    }
    let copy = crate::heapfeed::copy_holding(address, u64::from(size))?;
    let va = copy.gpu(address);
    let constants = va.is_multiple_of(256) && copy.room(address) >= u64::from(size).next_multiple_of(256);
    let at = At { va, len: size, constants, buffer: false, piece: None };
    Some((crate::descriptor::frame_constants(address, size)?, Place::At(at)))
}

fn ours(made: Made) -> Option<([u32; 8], Place)> {
    match made {
        Made::Shader { address, bytes, .. } => shader_record(address, bytes),
        Made::Constants { address, size, .. } => constants_record(address, size),
    }
}

impl Made {
    fn slot(self) -> u64 {
        match self {
            Made::Shader { slot, .. } | Made::Constants { slot, .. } => slot,
        }
    }

    /// The old way: described in the console's words.
    fn describe(self) {
        let before = INSIDE.replace(true);
        match self {
            Made::Shader { slot, address, bytes } => {
                let (resource, view) = bytes.described(address);
                crate::descriptor::create_placed_srv(std::ptr::null_mut(), &resource, &view, slot);
            }
            Made::Constants { slot, address, size } => {
                crate::descriptor::create_cbv(std::ptr::null_mut(), &[address as u32, (address >> 32) as u32, size, 0], slot);
            }
        }
        INSIDE.set(before);
    }
}

/// A view made by our version of one of the engine's makers, or by the
/// device's method for it.
pub fn make(made: Made) {
    let placed = matches!(made, Made::Shader { .. });
    let record = if made.slot() == 0 { None } else { ours(made) };
    let kind = usize::from(!placed);
    if mode() == Mode::Check {
        made.describe();
        SEEN.set(Some(made));
        let Some((record, place)) = record else { return count(kind, OLD) };
        // SAFETY: the same 32 bytes.
        let record: [u64; 4] = unsafe { std::mem::transmute(record) };
        let old = crate::descriptor::record_words(made.slot());
        let there = At::of(old);
        beside(made.slot(), record, Some(place));
        let kept = place_of(made.slot(), old);
        if record == old && there == Some(place) && kept == Some(place) {
            return count(kind, SAME);
        }
        count(kind, DIFFER);
        if SAID.fetch_add(1, Relaxed) < 24 {
            tracing::warn!("native frame views: {made:x?} differs: ours {record:x?} at {place:x?}, kept {kept:x?}, old {old:x?} at {there:x?}");
        }
        return;
    }
    let Some((record, place)) = record else {
        count(kind, OLD);
        return made.describe();
    };
    crate::descriptor::write_frame_record(made.slot(), record, placed);
    if super::args::mode() != super::args::Mode::Off {
        // SAFETY: the same 32 bytes.
        beside(made.slot(), unsafe { std::mem::transmute(record) }, Some(place));
    }
    count(kind, SAME);
}

/// The device's method for a placed shader view: whether it is made here.
pub(crate) fn takes_shader(slot: u64, resource: &[u32; 14], view: &[u32; 16]) -> bool {
    if mode() == Mode::Off || INSIDE.get() || resource[0] != 1 {
        return false;
    }
    let Some((address, bytes)) = Bytes::of(resource, view) else { return false };
    make(Made::Shader { slot, address, bytes });
    true
}

/// The device's method for constants: whether they are made here.
pub(crate) fn takes_constants(slot: u64, address: u64, size: u32) -> bool {
    if mode() == Mode::Off || INSIDE.get() {
        return false;
    }
    make(Made::Constants { slot, address, size });
    true
}

/// Whether this thread describes a view the old way itself: what the device's
/// methods are told then is the layer's, not the engine's.
pub(crate) fn describes() -> bool {
    INSIDE.get()
}

#[test]
fn what_is_described_again_is_not_the_engines_word() {
    use super::told::listen;
    let bytes = Bytes { width: 64, elements: 16, stride: 0, format: 0x27, raw: true };
    let (resource, view) = bytes.described(0x1000);
    // (Slot 0: nothing is written.)
    let engines = listen(|| crate::descriptor::create_placed_srv(std::ptr::null(), &resource, &view, 0));
    assert_eq!(engines.len(), 1);
    assert_eq!(listen(|| Made::Shader { slot: 0, address: 0x1000, bytes }.describe()), []);
}

/// The last view this thread made with the check on, taken.
pub fn seen() -> Option<Made> {
    SEEN.take()
}

/// What is kept beside a slot: the slot (0 while it is written), the first
/// half of its record, and the place ([`At::pack`]).
struct Beside {
    slot: AtomicU64,
    record: [AtomicU64; 2],
    place: [AtomicU64; 2],
}
const KEPT: usize = 1 << 16;
fn kept(slot: u64) -> &'static Beside {
    static ALL: OnceLock<Box<[Beside]>> = OnceLock::new();
    const NONE: Beside = Beside { slot: AtomicU64::new(0), record: [const { AtomicU64::new(0) }; 2], place: [const { AtomicU64::new(0) }; 2] };
    &ALL.get_or_init(|| (0..KEPT).map(|_| NONE).collect())[(slot >> 5) as usize % KEPT]
}

/// (A context's slots are written by the thread that records with it.)
fn beside(slot: u64, record: [u64; 4], place: Option<Place>) {
    let b = kept(slot);
    b.slot.store(0, Relaxed);
    std::sync::atomic::fence(Release);
    let place = At::pack(place);
    for i in 0..2 {
        b.record[i].store(record[i], Relaxed);
        b.place[i].store(place[i], Relaxed);
    }
    b.slot.store(slot, Release);
}

/// Where the view at `slot`, whose record is `record`, lies on the card, if
/// its maker left it here. The record's first half, which names the view
/// whole, says that nothing else has been made there since.
pub(crate) fn place_of(slot: u64, record: [u64; 4]) -> Option<Place> {
    let b = kept(slot);
    if b.slot.load(Acquire) != slot {
        return None;
    }
    let of = b.record.each_ref().map(|w| w.load(Relaxed));
    let place = b.place.each_ref().map(|w| w.load(Relaxed));
    std::sync::atomic::fence(Acquire);
    (b.slot.load(Relaxed) == slot && of == record[..2]).then(|| At::unpack(place)).flatten()
}

/// Where a table's entry lies, at its fill: as its maker left it beside
/// `slot` (0: none of the context's), else by its record, taken apart in
/// `known`.
pub(crate) fn at_fill(slot: u64, record: [u64; 4], known: &Known) -> Option<Place> {
    if mode() == Mode::Off || slot == 0 {
        return At::of_known(known);
    }
    let Some(kept) = place_of(slot, record) else {
        count(FILL, OLD);
        return At::of_known(known);
    };
    if mode() == Mode::Check {
        let there = At::of_known(known);
        if there != Some(kept) {
            count(FILL, DIFFER);
            if SAID.fetch_add(1, Relaxed) < 24 {
                tracing::warn!("native frame views: a fill differs at {slot:#x}: kept {kept:x?}, its record {record:x?} says {there:x?}");
            }
            return there;
        }
    }
    count(FILL, SAME);
    Some(kept)
}

const SAME: usize = 0;
const DIFFER: usize = 1;
const OLD: usize = 2;
/// The entries of tables filled, beside the two kinds of view made.
const FILL: usize = 2;
// Shader views, constants, then entries filled: made or taken here, others
// than the old way's, left to the old way.
const KINDS: [&str; 3] = ["shader views", "constants", "entries filled"];
super::tally::tally!(COUNTS, add, 9);
static SAID: AtomicU64 = AtomicU64::new(0);

fn count(kind: usize, what: usize) {
    add(3 * kind + what, 1);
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
        .zip(KINDS)
        .map(|(c, name)| {
            let [same, other, old] = [0, 1, 2].map(|i| super::tally::take(&c[i]));
            format!(" [{name}: native {same}, differ {other}, the old way {old}]")
        })
        .collect();
    tracing::info!("native frame views ({:?}):{line}", mode());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_consoles_words_and_back() {
        let bytes = Bytes { width: 0x400, elements: 0x100, stride: 0, format: 0x27, raw: true };
        let (mut resource, mut view) = bytes.described(0x12_3456_7890);
        (resource[1], resource[13], view[3], view[9]) = (7, 8, 9, 10);
        view[12..].copy_from_slice(&[1, 2, 3, 4]);
        assert_eq!(Bytes::of(&resource, &view), Some((0x12_3456_7890, bytes)), "padding says nothing");
        view[4] = 1;
        assert_eq!(Bytes::of(&resource, &view), None, "one that does not begin at the start");
    }

    #[test]
    fn a_place_is_its_views_alone() {
        let at = |va| Place::At(At { va, len: 64, constants: false, buffer: true, piece: None });
        let (slot, other) = (0x5000_0020, 0x5000_0020 + 32 * KEPT as u64);
        beside(slot, [1, 2, 3, 4], Some(at(0x100)));
        assert_eq!(place_of(slot, [1, 2, 9, 9]), Some(at(0x100)));
        assert_eq!(place_of(slot, [1, 3, 3, 4]), None, "another view was made there");
        assert_eq!(place_of(other, [1, 2, 3, 4]), None);
        beside(other, [1, 2, 3, 4], Some(at(0x200)));
        assert_eq!((place_of(slot, [1, 2, 3, 4]), place_of(other, [1, 2, 3, 4])), (None, Some(at(0x200))), "the last one stays");
    }
}
