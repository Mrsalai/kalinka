//! The engine's views: what its objects say of them, and the host slot each
//! keeps from its making to its end.
//!
//! # The view object
//!
//! 0x20 bytes, inside the resource's own object or made apart:
//!
//! | At | What | Shown by |
//! |---|---|---|
//! | +0x08 | The resource's object | `0034C094`, `04EC54AC`, `00CC2994` |
//! | +0x10 | Its kind: the dimension in the high bits, the resource's below (0x14: a buffer) | `0034C0A3`, `04EC54B0`. Counted up as references in targets (`057C1139`) |
//! | +0x12 | The range of levels and slices it shows, packed, all ones for everything | `054DBDA0`, `014A6830`; in targets +0x12 and +0x13 are flags and format (`00CC28F9`, `00CC2903`), the range is at +0x18 (`00CC28E1`) |
//! | +0x18 | The descriptor's slot, of shader views | `0501F563`, `04EC5C62`, `01647529` |
//! | +0x20 | The descriptor's slot, of targets and depth | `00CC2981`, `014A6961` |
//!
//! `04EC5570` and `04EC5540` only set the object's methods. `04EC5390` places a
//! buffer from a file with its view (`04EC5BB0`, which makes a typed, structured
//! or raw view by the buffer's kind at +0x10).
//!
//! # The makers
//!
//! | Function | Makes | Arguments |
//! |---|---|---|
//! | `00164EE0` | Shader view (device +0x90) | resource, description (40 bytes), slot |
//! | `016475F0` | Unordered view (device +0x98, no counter) | resource, description, slot |
//! | `00CC2960` | Target (device +0xA0) | view object, range: +0 level, +4 first slice, +8 slices, +0xC format or 0 |
//! | `014A6940` | Depth (device +0xA8) | view object, range: as above, +0x10 depth is only read, +0x11 stencil is |
//! | `04ECC800` | Shader view at an address (device +0x230) | resource description, view description, slot. Textures without a resource object, and streamed ones through their handle |
//! | `00A71DE0` | Unordered view at an address (device +0x238), of a pass's constants, into the context's own table. Made anew for each use: it keeps no slot, and wants an address |
//!
//! After each, `04ECC830` writes the descriptor's cache lines back. A PC has
//! nothing to do there.
//!
//! # The fixed slot
//!
//! The engine takes a shader view's slot from one pool (`055AC240`) for its
//! whole life, and that pool lies in the heap shaders see. VODKA mirrors that
//! heap slot for slot. So the slot a view object was given is its host slot:
//! nothing has to be allocated, only known to be made and to show the right
//! texture ([`slot`]). It ends when the engine gives the slot back: the record's
//! first word is cleared then, and the pool gets the slot only when no list in
//! flight can name it (`crate::slotfree`).
//!
//! A table's entry is a copy of the record, without the slot it came from.
//! That is why a bind today goes by a second host view, kept by the record
//! (`crate::descriptor::stage`). Who has the engine's view object does not need
//! it.
//!
//! The engine writes some slots again in place, where a texture's levels change
//! (`04ECC510`). The slot then shows the new levels to lists that name it, as it
//! does on the console.
//!
//! # Switches
//!
//! `LARP_NATIVE_VIEWS=1`: the makers of shader and unordered views are ours
//! ([`make`]), [`slot`] answers, and targets get a descriptor of their own
//! ([`target`]). `check`: the same is kept, and every thirty seconds each live
//! view's slot is compared with what a bind finds by the record
//! (`crate::descriptor::stage::find`): the same texture or not. The two slots
//! are never the same number, as they are two host views.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering::{Acquire, Relaxed, Release}};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use crate::descriptor::{self, DecodedRecord, Record, RtvRecord, View, stage};
use crate::object::This;

/// Where a view object keeps its descriptor's slot.
pub const SLOT: usize = 0x18;
/// The same in a target's or a depth view's object.
pub const TARGET_SLOT: usize = 0x20;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Off,
    On,
    /// The slots are known and compared, but not given to a bind.
    Check,
}

/// `LARP_NATIVE_VIEWS`.
pub fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("LARP_NATIVE_VIEWS").as_deref().map(str::trim) {
        Ok("1") => Mode::On,
        Ok("check") => Mode::Check,
        _ => Mode::Off,
    })
}

/// Why a view object's slot cannot be bound as it is.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum Why {
    /// Given back, or never a view's.
    Ended,
    /// Of a buffer: bound by its address, the slot is made when a shader picks
    /// it from the heap.
    Buffer,
    /// Of no resource.
    Nothing,
    /// The texture has no host texture yet ([`found_or_made`] makes it), or the
    /// slot still shows what it did because a streamed texture's new levels are
    /// not on the card: named now, a list could read them before their copy.
    Waiting,
    /// Unordered access to a depth texture: goes to its colour twin.
    Twin,
    /// Memory another texture is written in: its texels are copied at a bind.
    Alias,
    /// The host cannot show it.
    Refused,
}

/// Of each slot, the record it was found to show rightly.
static JUDGED: OnceLock<Box<[AtomicU64]>> = OnceLock::new();

/// Whether the slot made of record `r` shows `shown`, the texture the view is of.
fn judge(r: &Record, shown: usize) -> Result<(), Why> {
    let view = descriptor::view_of_record(r).ok_or(Why::Ended)?;
    if let Some(why) = unbound(&view) {
        return Err(why);
    }
    let side = descriptor::host::texture_use(&view).ok_or(Why::Refused)?.side;
    if side.twin.is_some() {
        return Err(Why::Twin);
    }
    if side.alias.is_some() {
        return Err(Why::Alias);
    }
    match side.copy {
        Some(copy) if copy.texture.as_raw() as usize == shown => Ok(()),
        Some(_) => Err(Why::Refused),
        // A streamed or placed one: its slot counts as made only with the
        // texture the registry has for it.
        None if crate::texevents::takes(&view) => Ok(()),
        None => Err(Why::Refused),
    }
}

/// Kinds no slot is bound for.
fn unbound(view: &View) -> Option<Why> {
    if stage::of_nothing(view) {
        Some(Why::Nothing)
    } else if view.is_buffer() {
        Some(Why::Buffer)
    } else {
        None
    }
}

fn key(r: &Record) -> u64 {
    u64::from(r.generation) << 32 | u64::from(r.i)
}

fn record(handle: u64) -> Option<Record> {
    match descriptor::record_from_words(descriptor::record_words(handle))? {
        DecodedRecord::Staged(r) => Some(r),
        DecodedRecord::Constant(..) => None,
    }
}

fn found(handle: u64) -> Result<u32, Why> {
    let (host, index) = descriptor::mirror_of(handle).ok_or(Why::Ended)?;
    let r = record(handle).filter(descriptor::names_a_view).ok_or(Why::Ended)?;
    let (made, shown) = host.made_of(index);
    if made != key(&r) {
        return Err(Why::Waiting);
    }
    let judged = JUDGED.get_or_init(|| (0..host.count()).map(|_| AtomicU64::new(0)).collect()).get(index as usize);
    if judged.is_some_and(|j| j.load(Acquire) == made) {
        return Ok(index);
    }
    judge(&r, shown)?;
    if let Some(judged) = judged {
        judged.store(made, Release);
    }
    Ok(index)
}

/// [`found`], with the host texture of a resource object made if it is not yet,
/// as a draw that reads the slot through a table makes it: its first use. What
/// its memory holds goes up ahead of the next submission, so ahead of the list
/// that is recorded now.
fn found_or_made(handle: u64) -> Result<u32, Why> {
    let first = found(handle);
    if first != Err(Why::Waiting) {
        return first;
    }
    let r = record(handle).ok_or(Why::Ended)?;
    let waits = match descriptor::view_of_record(&r) {
        Some(View::Shader(resource, _) | View::Unordered(resource, ..)) => {
            resource != 0 && crate::resource::buffer_bytes(resource as This).is_none()
        }
        // (Streamed and placed: the slot is made when their bytes are there.)
        _ => false,
    };
    let (host, index) = descriptor::mirror_of(handle).ok_or(Why::Ended)?;
    if !waits {
        return first;
    }
    MADE_AT_BIND.fetch_add(1, Relaxed);
    host.mirror_by(index, handle, descriptor::host::By::Draw);
    found(handle)
}
static MADE_AT_BIND: AtomicU64 = AtomicU64::new(0);

/// The host slot of the view whose descriptor is at `handle` (+[`SLOT`] of the
/// engine's view object), in the view heap shaders see: the same from the
/// view's making to its end. `Err`: to be bound as before. For a thread that
/// records a list, not from inside a submission.
///
/// The list that names it must still hold the texture and say how it uses it,
/// as for any view.
#[allow(dead_code)] // Taken by the binding of lists and bundles.
pub(crate) fn slot(handle: u64) -> Result<u32, Why> {
    if mode() == Mode::On { found_or_made(handle) } else { Err(Why::Waiting) }
}

/// [`slot`] of the engine's view object at `view`.
///
/// # Safety
/// `view` is a live view object of the engine's.
#[allow(dead_code)] // As above.
pub(crate) unsafe fn slot_of(view: usize) -> Result<u32, Why> {
    // SAFETY: by the contract.
    slot(unsafe { ((view + SLOT) as *const u64).read_unaligned() })
}

/// The slots made since the start whose views live, and how many were made:
/// shader views, unordered ones, targets, depth.
static LIVE: Mutex<Option<HashSet<u64>>> = Mutex::new(None);
static MADE: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// In place of `00164EE0` and `016475F0`: the view `desc` (40 bytes, or null)
/// of `resource` at `slot`.
///
/// # Safety
/// The arguments the engine passes those functions.
pub unsafe fn make(resource: usize, desc: *const u8, slot: u64, unordered: bool) {
    let (device, resource) = (crate::device::device(), resource as This);
    if unordered {
        descriptor::create_uav(device, resource, std::ptr::null(), desc.cast(), slot);
    } else {
        descriptor::create_srv(device, resource, desc.cast(), slot);
    }
    MADE[usize::from(unordered)].fetch_add(1, Relaxed);
    LIVE.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().insert(slot);
}

/// The host descriptor of a target, in a heap of its own. It is read when a
/// list names it, not when the card runs, so its place can be taken again at
/// once.
struct Target {
    record: RtvRecord,
    texture: usize,
    index: u32,
}

struct Targets {
    _heap: ID3D12DescriptorHeap,
    start: usize,
    step: usize,
    next: u32,
    free: Vec<u32>,
    by: HashMap<u64, Target>,
    /// The handles of each resource's, to end them with it.
    of: HashMap<usize, Vec<u64>>,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Targets {}

impl Targets {
    /// More than the engine has at once.
    const MOST: u32 = 8192;

    fn new(depth: bool) -> Option<Self> {
        let device = &crate::host::host()?.device;
        let kind = if depth { D3D12_DESCRIPTOR_HEAP_TYPE_DSV } else { D3D12_DESCRIPTOR_HEAP_TYPE_RTV };
        let desc = D3D12_DESCRIPTOR_HEAP_DESC { Type: kind, NumDescriptors: Self::MOST, ..Default::default() };
        // SAFETY: plain calls on a live device.
        unsafe {
            let heap: ID3D12DescriptorHeap = device.CreateDescriptorHeap(&desc).ok()?;
            Some(Targets {
                start: heap.GetCPUDescriptorHandleForHeapStart().ptr,
                step: device.GetDescriptorHandleIncrementSize(kind) as usize,
                _heap: heap,
                next: 0,
                free: Vec::new(),
                by: HashMap::new(),
                of: HashMap::new(),
            })
        }
    }

    fn at(&self, index: u32) -> D3D12_CPU_DESCRIPTOR_HANDLE {
        D3D12_CPU_DESCRIPTOR_HANDLE { ptr: self.start + index as usize * self.step }
    }

    fn end(&mut self, handle: u64) {
        if let Some(old) = self.by.remove(&handle) {
            self.free.push(old.index);
        }
    }

    fn take(&mut self) -> Option<u32> {
        self.free.pop().or_else(|| {
            (self.next < Self::MOST).then(|| {
                self.next += 1;
                self.next - 1
            })
        })
    }
}

static TARGETS: [OnceLock<Option<Mutex<Targets>>>; 2] = [const { OnceLock::new() }; 2];

/// The host descriptor of the target, or with `depth` the depth view, whose
/// descriptor the engine has at `handle` (+[`TARGET_SLOT`] of its object).
/// `None`: to be made as before (a null view, or one the host texture cannot
/// have).
pub(crate) fn target(handle: u64, depth: bool) -> Option<D3D12_CPU_DESCRIPTOR_HANDLE> {
    let record = if depth { descriptor::dsv_record(handle) } else { descriptor::rtv_record(handle) }?;
    let texture = crate::resource::host_resource(record.resource)?;
    let raw = texture.as_raw() as usize;
    let targets = TARGETS[usize::from(depth)].get_or_init(|| Targets::new(depth).map(Mutex::new)).as_ref()?;
    let mut targets = targets.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(t) = targets.by.get(&handle)
        && t.record == record
        && t.texture == raw
    {
        return Some(targets.at(t.index));
    }
    let device = &crate::host::host()?.device;
    // A target's description is laid out as an unordered view's.
    let fits = |words: [u32; 10]| descriptor::host::in_texture(texture, &words, 2, true);
    let (target, depths) = (record.desc(), record.depth_desc());
    if !depth && target.as_ref().is_some_and(|d| !fits(descriptor::host::view_words(d))) {
        return None;
    }
    targets.end(handle);
    let index = targets.take()?;
    let at = targets.at(index);
    // SAFETY: a place of our heap under its lock, a live texture.
    unsafe {
        if depth {
            device.CreateDepthStencilView(texture, depths.as_ref().map(std::ptr::from_ref), at);
        } else {
            device.CreateRenderTargetView(texture, target.as_ref().map(std::ptr::from_ref), at);
        }
    }
    targets.by.insert(handle, Target { record, texture: raw, index });
    let of = targets.of.entry(record.resource as usize).or_default();
    if !of.contains(&handle) {
        of.push(handle);
    }
    Some(at)
}

/// The engine made the target or depth view at `handle`.
pub fn target_made(handle: u64, depth: bool) {
    MADE[2 + usize::from(depth)].fetch_add(1, Relaxed);
    let record = if depth { descriptor::dsv_record(handle) } else { descriptor::rtv_record(handle) };
    // One whose texture is not made yet is made when it is asked for.
    if record.is_some_and(|r| !r.resource.is_null() && !crate::resource::host_waits(r.resource)) {
        target(handle, depth);
    }
}

/// The engine released `resource`: its targets end.
pub(crate) fn forget(resource: usize) {
    if mode() == Mode::Off {
        return;
    }
    for targets in TARGETS.iter().filter_map(|t| t.get()?.as_ref()) {
        let mut targets = targets.lock().unwrap_or_else(|e| e.into_inner());
        for handle in targets.of.remove(&resource).unwrap_or_default() {
            if targets.by.get(&handle).is_some_and(|t| t.record.resource as usize == resource) {
                targets.end(handle);
            }
        }
    }
}

/// What the live views are now.
#[derive(Default, PartialEq, Debug)]
struct Seen {
    fixed: u64,
    without: BTreeMap<Why, u64>,
    /// With the slot a bind finds by the record today: the same texture,
    /// another, none made there now.
    compared: [u64; 3],
}

/// Looks at every view made here. Those that ended leave.
fn look(handles: &mut HashSet<u64>, compare: bool) -> Seen {
    static SAID: AtomicU64 = AtomicU64::new(0);
    let mut seen = Seen::default();
    let mut live = stage::Live::default();
    live.begin();
    // The texture in the view's own slot, and in the one by its record.
    let both = |handle: u64, r: &Record| -> Option<[usize; 2]> {
        let (host, index) = descriptor::mirror_of(handle)?;
        let today = stage::find(r, &live)?.shown();
        let (made, shown) = host.made_of(index);
        (made == key(r)).then_some([shown, today])
    };
    handles.retain(|&handle| {
        let Some(r) = record(handle) else { return false };
        match found(handle) {
            Ok(index) => {
                seen.fixed += 1;
                if compare {
                    // (Asked again before it is called another: a texture may
                    // be exchanged between the two looks.)
                    let same = |b: &[usize; 2]| b[0] == b[1];
                    let is = both(handle, &r).map(|b| if same(&b) { b } else { both(handle, &r).unwrap_or(b) });
                    seen.compared[is.as_ref().map_or(2, |b| usize::from(!same(b)))] += 1;
                    if let Some([shown, today]) = is.filter(|b| !same(b))
                        && SAID.fetch_add(1, Relaxed) < 16
                    {
                        tracing::warn!(
                            "native views: slot {index} of {handle:#x} shows {shown:#x}, a bind by its record {today:#x} \
                             (the first 16 are said)"
                        );
                    }
                }
            }
            Err(why) => {
                let kind = descriptor::view_of_record(&r).map_or(Some(Why::Ended), |v| unbound(&v));
                *seen.without.entry(kind.unwrap_or(why)).or_default() += 1;
            }
        }
        true
    });
    live.end();
    seen
}

/// Called with the frame line, says it every thirty seconds.
pub(crate) fn report() {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    if mode() == Mode::Off {
        return;
    }
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.is_some_and(|l| l.elapsed().as_secs() < 30) {
        return;
    }
    *last = Some(Instant::now());
    // (Not held over the look: the engine's threads make views meanwhile.)
    let mut handles = LIVE.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default();
    let before = handles.clone();
    let seen = look(&mut handles, mode() == Mode::Check);
    if let Some(all) = LIVE.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        for gone in before.difference(&handles).filter(|&&h| record(h).is_none()) {
            all.remove(gone);
        }
    }
    let [shader, unordered, targets, depth] = MADE.each_ref().map(|n| n.load(Relaxed));
    let without: String = seen.without.iter().map(|(why, n)| format!(" [{why:?}: {n}]")).collect();
    let kept = TARGETS.each_ref().map(|t| {
        t.get().and_then(Option::as_ref).map_or(0, |t| t.lock().unwrap_or_else(|e| e.into_inner()).by.len())
    });
    tracing::info!(
        "native views ({:?}): made since the start {shader} shader, {unordered} unordered, {targets} target, {depth} \
         depth; live now {} with a fixed slot, {} made at a bind, without:{without}; targets with a descriptor {}, depth {}",
        mode(),
        seen.fixed,
        MADE_AT_BIND.load(Relaxed),
        kept[0],
        kept[1],
    );
    if mode() == Mode::Check {
        let [same, other, none] = seen.compared;
        tracing::info!("native views, against a bind by the record: same {same}, differ {other}, none bound now {none}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A title heap, a texture written by the card, its two views and a target,
    /// from making to end.
    #[test]
    #[ignore = "requires an isolated D3D12 device"]
    fn a_view_keeps_its_slot_from_making_to_end() {
        const SLOTS: u32 = 64;
        const RGBA8: u32 = 28;
        let mut heap = std::ptr::null();
        let iid = &crate::resource::PAGEABLE_IIDS[0];
        let words = [0u32, SLOTS, 1, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(descriptor::create_heap(std::ptr::null(), words.as_ptr().cast(), iid, &mut heap), 0);
        let heap = descriptor::heap(heap);
        let host = heap.host().expect("a device");

        let mut backing = vec![0u8; 1 << 18];
        let mut desc = [0u32; 14];
        // 2D, 64 x 64, one slice and level; target and unordered access.
        (desc[0], desc[4], desc[6], desc[7], desc[8], desc[9], desc[12]) = (3, 64, 64, 0x1_0001, RGBA8, 1, 5);
        let mut texture = std::ptr::null();
        let at = backing.as_mut_ptr() as u64;
        let null = std::ptr::null();
        assert_eq!(crate::resource::create_at_address(null, at, desc.as_ptr().cast(), 0, null.cast(), iid, &mut texture), 0);

        let [srv, uav, buffer] = [3, 4, 5].map(|i| heap.handle(i).unwrap());
        let shown = [RGBA8, 4, 0x1688, 0, 0, 1, 0, 0, 0, 0u32];
        let written = [RGBA8, 4, 0, 0, 0, 0, 0, 0, 0, 0u32];
        // SAFETY: the descriptions live through the calls.
        unsafe {
            make(texture as usize, shown.as_ptr().cast(), srv, false);
            make(texture as usize, written.as_ptr().cast(), uav, true);
        }
        assert_eq!((found(srv), found(uav)), (Err(Why::Waiting), Err(Why::Waiting)), "no host texture yet");
        let copy = crate::resource::host_copy(texture).expect("a host texture");
        descriptor::make_waiting();
        assert_eq!((found(srv), found(uav)), (Ok(3), Ok(4)), "the engine's own slots");
        assert_eq!(host.made_of(3).1, copy.texture.as_raw() as usize);
        assert_eq!(found(buffer), Err(Why::Ended), "never written");

        // Beside the slots a bind finds by the record.
        let mut live = stage::Live::default();
        live.begin();
        for handle in [srv, uav] {
            assert!(matches!(stage::take(&record(handle).unwrap(), &live), stage::Got::Staged(_)));
        }
        live.end();
        let mut all = HashSet::from([srv, uav]);
        let seen = look(&mut all, true);
        assert_eq!((seen.fixed, seen.compared), (2, [2, 0, 0]));

        // Bound before anything else has used its texture.
        let mut second = std::ptr::null();
        let mut other = vec![0u8; 1 << 18];
        let at = other.as_mut_ptr() as u64;
        assert_eq!(crate::resource::create_at_address(null, at, desc.as_ptr().cast(), 0, null.cast(), iid, &mut second), 0);
        let early = heap.handle(6).unwrap();
        // SAFETY: as above.
        unsafe { make(second as usize, shown.as_ptr().cast(), early, false) };
        assert!(crate::resource::host_copy_made(second).is_none());
        assert_eq!((found(early), found_or_made(early)), (Err(Why::Waiting), Ok(6)));
        assert!(crate::resource::host_copy_made(second).is_some(), "the bind was its first use");
        assert_eq!(found_or_made(buffer), Err(Why::Ended));

        // A target's descriptor: kept, another for another view, ended with the texture.
        let mut place = [0u64; 14];
        let handle = place.as_mut_ptr() as u64;
        let view = [RGBA8, 4, 0, 0, 0, 0u32];
        descriptor::create_rtv(std::ptr::null(), texture, &view, handle);
        let first = target(handle, false).unwrap();
        assert_eq!(target(handle, false).unwrap().ptr, first.ptr);
        let missing = [RGBA8, 4, 5, 0, 0, 0u32];
        descriptor::create_rtv(std::ptr::null(), texture, &missing, handle);
        assert!(target(handle, false).is_none(), "a level the texture has not");
        descriptor::create_rtv(std::ptr::null(), texture, &view, handle);
        assert!(target(handle, false).is_some());

        drop(copy);
        // SAFETY: the last reference; slot 2 is its Release.
        unsafe {
            let release: extern "system" fn(This) -> u32 = std::mem::transmute(*(*texture).table().add(2));
            assert_eq!(release(texture), 0);
            assert_eq!(release(second), 0);
        }
        assert_eq!((found(srv), found(uav)), (Err(Why::Ended), Err(Why::Ended)), "its views name nothing");
        assert!(look(&mut all, true).without.contains_key(&Why::Ended));
        assert!(descriptor::host::device_removed().is_none());
    }
}
