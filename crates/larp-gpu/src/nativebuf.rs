//! Buffers the engine writes directly into the card's memory
//! (`LARP_NATIVE_BUFFERS=1`), at the engine's own lock and unlock.
//!
//! On the console the CPU and the GPU share one memory: the engine locks a
//! buffer of its write-combined heap, writes, unlocks, and the GPU reads the
//! same bytes. Here the lock (`05121690`) hands out the buffer's place in
//! card memory the CPU maps, so the engine's writes are the only copy made.
//! The unlock (`04E8ABE0`) drains them. Nothing is copied from the PC's
//! memory, queued, or asked about at a draw. Bytes outside a lock's writes
//! stay, as they do on the console.
//!
//! Only objects the engine locks for writing are moved ([`lock`]), at their
//! first lock: those it fills once at their creation stay in plain card
//! memory. The places are cut from heaps of [`HEAP`] bytes.
//!
//! The title's range of such an object is not written any more. What in the
//! layer still reads it is sent to the card's copy ([`readable`], slow and
//! counted). An object that leaves the class (`crate::bufobj::Leave`) has
//! its bytes put back first.
//!
//! Writing in place relies on what the engine relies on: it never writes
//! bytes a frame in flight reads, as the console would show the change at
//! once. Locks where a submission in flight may still read the last writes
//! are counted.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;

use crate::bufobj::Object;
use crate::shadow::Shadow;

/// Bytes of a heap the places are cut from.
const HEAP: u64 = 64 << 20;
/// A placed buffer's alignment.
const ALIGN: u64 = 64 << 10;

#[inline]
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_NATIVE_BUFFERS").is_ok_and(|v| v.trim() == "1"))
}

/// Objects written natively now.
static LIVE: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy)]
#[repr(usize)]
enum N {
    /// Locks given a pointer into card memory, and the objects' bytes.
    Locks,
    Bytes,
    /// Objects moved.
    Moved,
    /// Locks that stayed as they were: another lock open, no card memory or an upload of
    /// the old way still on its way.
    StayedOpen,
    StayedCopy,
    /// Locks while a submission in flight may read the last writes.
    InFlight,
    /// Reads of an object's bytes by the layer, and their bytes.
    Reads,
    ReadBytes,
    /// Reads that run past an object.
    Straddle,
    /// Objects whose bytes were put back, as they left the class.
    PutBack,
    /// Unlocks, and those of a pointer given before the object was moved.
    Unlocks,
    OldUnlocks,
    /// Locks of buffers the card writes too, and the bytes locked.
    TakenLocks,
    TakenBytes,
}
const WORDS: [&str; 14] = [
    "locks", "bytes", "objects moved", "stayed: lock open", "stayed: no place or an upload under way", "locks with a reader in flight",
    "reads by the layer", "read bytes", "reads past an object", "put back", "unlocks", "old unlocks", "locks the card shares", "shared bytes",
];
static COUNTS: [AtomicU64; 14] = [const { AtomicU64::new(0) }; 14];
fn add(n: N, by: u64) {
    COUNTS[n as usize].fetch_add(by, Relaxed);
}

/// A heap of card memory the CPU maps, and its free ranges by start.
struct Slab {
    heap: ID3D12Heap,
    free: Mutex<BTreeMap<u64, u64>>,
}
static SLABS: Mutex<Vec<Arc<Slab>>> = Mutex::new(Vec::new());

/// A place cut from a [`Slab`], free again once dropped. It lives as long as
/// the copy that lies in it, which every list that reads it holds until the
/// card is done with the list.
pub(crate) struct Range {
    slab: Arc<Slab>,
    from: u64,
    len: u64,
}

impl Slab {
    fn cut(self: &Arc<Self>, len: u64) -> Option<Range> {
        let mut free = self.free.lock().unwrap_or_else(|e| e.into_inner());
        // The smallest that fits, so large ones stay whole.
        let (&from, &have) = free.iter().filter(|(_, l)| **l >= len).min_by_key(|(_, l)| **l)?;
        free.remove(&from);
        if have > len {
            free.insert(from + len, have - len);
        }
        Some(Range { slab: self.clone(), from, len })
    }
}

impl Drop for Range {
    fn drop(&mut self) {
        let mut free = self.slab.free.lock().unwrap_or_else(|e| e.into_inner());
        let (mut from, mut len) = (self.from, self.len);
        if let Some(next) = free.remove(&(from + len)) {
            len += next;
        }
        if let Some((&before, &l)) = free.range(..from).next_back()
            && before + l == from
        {
            free.remove(&before);
            (from, len) = (before, l + len);
        }
        free.insert(from, len);
    }
}

/// A buffer of `size` bytes in card memory the CPU maps, its mapping and its
/// place; none without such memory or above a heap's size.
pub(crate) fn mapped(size: u64) -> Option<(ID3D12Resource, *mut u8, Range)> {
    let host = crate::host::host()?;
    let size = size.next_multiple_of(ALIGN);
    if size > HEAP || !host.card_mapped_supported() {
        return None;
    }
    let range = {
        let mut slabs = SLABS.lock().unwrap_or_else(|e| e.into_inner());
        match slabs.iter().find_map(|s| s.cut(size)) {
            Some(range) => range,
            None => {
                let desc = D3D12_HEAP_DESC {
                    SizeInBytes: HEAP,
                    Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_GPU_UPLOAD, ..Default::default() },
                    Alignment: ALIGN,
                    Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
                };
                let mut heap: Option<ID3D12Heap> = None;
                // SAFETY: plain creation of a heap.
                unsafe { host.device.CreateHeap(&desc, &mut heap) }.ok()?;
                let slab = Arc::new(Slab { heap: heap?, free: Mutex::new(BTreeMap::from([(0, HEAP)])) });
                slabs.push(slab.clone());
                slab.cut(size)?
            }
        }
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: size,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    };
    let (mut buffer, mut data): (Option<ID3D12Resource>, _) = (None, std::ptr::null_mut());
    // SAFETY: a range of the heap nothing else lies in, and a plain mapping.
    unsafe {
        host.device
            .CreatePlacedResource(&range.slab.heap, range.from, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut buffer)
            .ok()?;
        buffer.as_ref()?.Map(0, None, Some(&mut data)).ok()?;
    }
    Some((buffer?, data.cast(), range))
}

/// The engine's lock for writing gave `lock`: where in card memory it writes
/// instead, if the buffer is an object of the class and can be moved.
pub fn lock(lock: &crate::wcheap::Lock) -> Option<usize> {
    if !on() || lock.mode <= 1 || lock.ptr == 0 {
        return None;
    }
    let Some(object) = crate::bufobj::at(lock.resource?.memory).filter(|o| o.in_class()) else {
        return lock_taken(lock);
    };
    let at = lock.ptr.checked_sub(object.start).filter(|&at| at < object.len)?;
    let mut native = object.native();
    if native == 0 {
        // (This lock is counted open already.)
        if object.locks_open() > 1 {
            add(N::StayedOpen, 1);
            return None;
        }
        object.want_native();
        let Some((map, copy)) = crate::shadow::native_copy(&object) else {
            add(N::StayedCopy, 1);
            return None;
        };
        object.set_native(map, copy);
        LIVE.fetch_add(1, Relaxed);
        add(N::Moved, 1);
        native = map;
    }
    if object.with_copy(crate::shadow::native_in_flight).unwrap_or(false) {
        add(N::InFlight, 1);
    }
    add(N::Locks, 1);
    add(N::Bytes, object.len as u64);
    Some(native + at)
}

/// [`lock`] of a buffer the card writes too, made for the CPU to write often
/// (`crate::wcheap::written_often`): its only bytes are the card's, so both
/// write the same ones, as on the console.
fn lock_taken(lock: &crate::wcheap::Lock) -> Option<usize> {
    let resource = lock.resource?;
    if !crate::wcheap::written_often(resource.memory) {
        return None;
    }
    let at = lock.ptr.checked_sub(resource.memory).filter(|&at| at < resource.len)?;
    let Some((map, copy)) = crate::shadow::native_taken(resource.memory, resource.len, true) else {
        add(N::StayedCopy, 1);
        return None;
    };
    if crate::shadow::native_in_flight(&copy) {
        add(N::InFlight, 1);
    }
    add(N::TakenLocks, 1);
    add(N::TakenBytes, lock.size as u64);
    Some(map + at)
}

/// The engine unlocks a buffer of [`lock_taken`], whose lock gave `ptr`:
/// where that is in title memory, if it was written in card memory.
pub(crate) fn taken_unlocked(resource: &crate::wcheap::Resource, ptr: usize) -> Option<usize> {
    if !on() || !crate::wcheap::written_often(resource.memory) {
        return None;
    }
    let (map, copy) = crate::shadow::native_taken(resource.memory, resource.len, false)?;
    let at = ptr.checked_sub(map).filter(|&at| at < resource.len)?;
    // SAFETY: a fence.
    unsafe { std::arch::x86_64::_mm_sfence() };
    crate::shadow::native_written(&copy);
    Some(resource.memory + at)
}

/// The engine unlocks `object`, whose lock gave `ptr`: whether it was
/// written in card memory. The writes are drained, so a submission made from
/// here on sees them.
pub(crate) fn unlocked(object: &Object, ptr: usize) -> bool {
    let native = object.native();
    if native == 0 {
        return false;
    }
    if ptr < native || ptr >= native + object.len {
        add(N::OldUnlocks, 1);
        return false;
    }
    // SAFETY: a fence.
    unsafe { std::arch::x86_64::_mm_sfence() };
    object.with_copy(crate::shadow::native_written);
    add(N::Unlocks, 1);
    true
}

/// `object` is not written natively any more; `put_back`: it lives on in the
/// PC's memory, so its bytes go there first (read from the card: slow).
pub(crate) fn ended(object: &Object, native: usize, put_back: bool) {
    LIVE.fetch_sub(1, Relaxed);
    if put_back {
        // SAFETY: the copy's mapping, alive as the caller holds it, and the object's own memory.
        unsafe { std::ptr::copy_nonoverlapping(native as *const u8, object.start as *mut u8, object.len) };
        add(N::PutBack, 1);
    }
}

/// Copies `len` bytes of the title's memory at `src` to `dst` from card
/// memory if an object written there holds them.
#[inline]
pub(crate) fn read(src: usize, dst: *mut u8, len: usize) -> bool {
    if LIVE.load(Relaxed) == 0 {
        return false;
    }
    read_slow(src, dst, len)
}

#[cold]
fn read_slow(src: usize, dst: *mut u8, len: usize) -> bool {
    if !crate::regions::in_wc_heap(src, 0) && !crate::regions::in_coherent(src, 0) {
        return false;
    }
    let Some(object) = crate::bufobj::holding(src) else { return false };
    let Some((native, _held)) = object.native_held() else { return false };
    let at = src - object.start;
    if at + len > object.len {
        add(N::Straddle, 1);
        return false;
    }
    // SAFETY: inside the mapped copy, which is held; the caller's destination.
    unsafe { std::ptr::copy_nonoverlapping((native + at) as *const u8, dst, len) };
    add(N::Reads, 1);
    add(N::ReadBytes, len as u64);
    if len >= 4096 {
        // (Slow already: who it is matters more.)
        let mut frames = [std::ptr::null_mut(); 14];
        // SAFETY: this thread's own stack, and the program's own module.
        let (n, base) = unsafe {
            use windows_sys::Win32::System::{Diagnostics::Debug::RtlCaptureStackBackTrace, LibraryLoader::GetModuleHandleW};
            (RtlCaptureStackBackTrace(1, 14, frames.as_mut_ptr(), std::ptr::null_mut()), GetModuleHandleW(std::ptr::null()) as usize)
        };
        let path: Vec<u32> = frames[..usize::from(n)].iter().map(|f| (*f as usize).wrapping_sub(base)).filter(|&r| r < 1 << 30).map(|r| r as u32).collect();
        let mut big = BIG.lock().unwrap_or_else(|e| e.into_inner());
        let e = big.entry(path).or_default();
        (e.0, e.1) = (e.0 + 1, e.1 + len as u64);
    }
    true
}

/// Large reads of an object's bytes from card memory, by their call path.
static BIG: Mutex<BTreeMap<Vec<u32>, (u64, u64)>> = Mutex::new(BTreeMap::new());

/// Whether `[address, address + len)` lies in an object written natively.
#[inline]
pub(crate) fn holds(address: u64, len: u64) -> bool {
    LIVE.load(Relaxed) != 0 && {
        let (at, len) = (address as usize, len as usize);
        (crate::regions::in_wc_heap(at, 0) || crate::regions::in_coherent(at, 0))
            && crate::bufobj::holding(at).is_some_and(|o| o.native() != 0 && at + len <= o.start + o.len)
    }
}

/// Copies from the title's memory put off to a submission that will read an
/// object's bytes from the card, by who put them off: each should be a read
/// of the card's copy by the card instead.
static FILLS: Mutex<BTreeMap<(&'static str, u32), (u64, u64)>> = Mutex::new(BTreeMap::new());
#[inline]
pub(crate) fn filled_from(src: u64, len: usize, by: &'static std::panic::Location<'static>) {
    if holds(src, 1) {
        let mut fills = FILLS.lock().unwrap_or_else(|e| e.into_inner());
        let e = fills.entry((by.file(), by.line())).or_default();
        (e.0, e.1) = (e.0 + 1, e.1 + len as u64);
    }
}

pub(crate) fn report(frames: u64) {
    if !on() {
        return;
    }
    let mut big: Vec<_> = std::mem::take(&mut *BIG.lock().unwrap_or_else(|e| e.into_inner())).into_iter().collect();
    big.sort_by_key(|b| std::cmp::Reverse(b.1.1));
    for (path, (n, b)) in big.iter().take(5) {
        tracing::info!("native buffers, large reads: {:.2} a frame, {:.1} KB, path {path:x?}", *n as f64 / frames as f64, *b as f64 / 1e3 / frames as f64);
    }
    let fills = std::mem::take(&mut *FILLS.lock().unwrap_or_else(|e| e.into_inner()));
    if !fills.is_empty() {
        let mut fills: Vec<_> = fills.into_iter().collect();
        fills.sort_by_key(|f| std::cmp::Reverse(f.1.1));
        let top: String = fills
            .iter()
            .take(10)
            .map(|((file, line), (n, b))| format!(" [{}:{line} {:.1}, {:.1} KB]", file.rsplit(['/', '\\']).next().unwrap_or(file), *n as f64 / frames as f64, *b as f64 / 1e3 / frames as f64))
            .collect();
        tracing::info!("native buffers, copies still read back per frame:{top}");
    }
    let mut line = String::new();
    for (w, c) in WORDS.iter().zip(&COUNTS) {
        let n = c.swap(0, Relaxed) as f64 / frames as f64;
        let _ = if w.contains("bytes") { write!(line, " {w} {:.2} MB;", n / 1e6) } else { write!(line, " {w} {n:.2};") };
    }
    let slabs = SLABS.lock().unwrap_or_else(|e| e.into_inner());
    let free: u64 = slabs.iter().map(|s| s.free.lock().unwrap_or_else(|e| e.into_inner()).values().sum::<u64>()).sum();
    let total = slabs.len() as u64 * HEAP;
    tracing::info!("native buffers, per frame over {frames} frames:{line} now {} objects in {} heaps, {} of {} MB used", LIVE.load(Relaxed), slabs.len(), (total - free) >> 20, total >> 20);
}

/// The copy of an object held while it is written natively.
pub(crate) type Held = Mutex<Option<Arc<Shadow>>>;
