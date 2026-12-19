//! The engine's textures: what its own objects say of them, and which can be
//! made for D3D12 from the start.
//!
//! # The texture object
//!
//! Filled by `00164DB0` (which calls `00320090` for the part it shares with
//! buffers), read by the creation `0193DE10`. Offsets, and the instruction that
//! shows each:
//!
//! | At | What | Shown by |
//! |---|---|---|
//! | +0x08 | Number of elements; with the low 12 bits of +0x0C the bytes | `00320090`; `003250EB imul ebx, [rsi+8]` |
//! | +0x0E | What it is bound as: 8 read by shaders, 0x20 target, 0x40 depth, 0x80 written by shaders, 0x200 read back | `0193DE21`; bits 5 to 7 are D3D12's flags (`00C4B0DE bextr`) |
//! | +0x10 | Bits 0-1 the CPU's kind of memory, bit 2 it owns its memory, bits 3-4 the CPU locks it (1) or reads it back (2), bits 7-12 the kind of object (0x980: a texture) | `00320090`; `0193DE87`, `0193E230`, `0193E274`; `0131A275` |
//! | +0x12 | Its number, from 1, in the engine's table of stated layouts (`14A943AC0`), 0 none | `0048D828`; `0193DEAC` |
//! | +0x18 | Memory it was given and has no resource object for, else 0 | `0193DE48`, `0193E01A` |
//! | +0x20 | The resource object | `0193E286` (the out pointer of the device's call) |
//! | +0x28 | Its view of every level, if shaders read it | `00325152`, `0034C063` |
//! | +0x30 | A chain of attributes, the kind in the low 3 bits. Kind 2: memory shared by the passes of a frame, +0x11 whose (0xFF: its own) | `0193E02F` to `0193E050`, `0193E1EC` |
//! | +0x38 | The description, 14 bytes ([`Shape`]) | `0193DEA2`, `00C4B092` on |
//! | +0x46 | References | `04FB0389` |
//! | +0x4B | A second format its views may have | `0501F81A` |
//! | +0x4C | How its channels are swizzled for views | `00164E4A` |
//!
//! The value a target is cleared to lies behind its layouts in the engine's
//! table (`0193E0BE`; four floats, or a depth and a stencil).
//!
//! # What a creation is given
//!
//! `0193DE10(texture, given)`; `given` may be null. +0 the bytes to begin with
//! (`0193DEE2`, `0193E259`), +0x10 memory to lie in and +0x18 its size
//! (`0193DE30`, `0193DE39`), +0x20 not 0: +0x10 is a finished resource
//! (`0193DE4C`).
//!
//! # Who reads the resource and the address afterwards
//!
//! - The resource (+0x20): every view maker (`crate::native::view`), copies
//!   (`004F4276`, `004F42FF`), the lock (`05121690`) and the release
//!   (`04FB0479`). Clears (`050A62A5`) take the target view's descriptor and the
//!   value behind the layouts. (The engine's record of barriers, `04DBD6C0`,
//!   was not followed down to its load.)
//! - The address, always through `04ECC8F0`, which asks the resource for it:
//!   - `0501F530`, `04ECC510`: views of a texture without a resource, and views
//!     in the second format (+0x4B);
//!   - `004F4210`, `05454CA0`, `04FB0460`: to give the memory back, which ends
//!     in `001086B0` for every path;
//!   - `057C10C0`: a smaller target made in the memory of a larger one;
//!   - `056F7FC0`: a resource for a texture that has none;
//!   - `00979650`: the target of a readback, which the CPU reads.
//!
//! So for a texture only the card uses, the address is a name: it is compared
//! and given back, and nothing is read there.
//!
//! # Rules by class
//!
//! In the order they are asked ([`way`]):
//!
//! | Class | Rule |
//! |---|---|
//! | Swap chain images (+0x20 of `given`; bit 3 of the description's byte 12) | A finished resource is handed over, or a committed one made with the list of formats. Stay: the present path owns them |
//! | Textures loaded from disk, and those in memory of another (`given` +0x10) | Contents or sharing come with the memory. Loaded ones have a handle (`crate::mips`). The shared memory of a frame's passes is given so (`02473E20`) and lies in one heap (`crate::poolheap`) |
//! | Targets with bytes to begin with (`given` +0) | None seen. Stay |
//! | Attribute kind 2 | Shares memory with other passes' textures. Stay with `crate::poolheap`, which keeps the engine's sharing |
//! | Locked or read back by the CPU (bits 3-4 of +0x10) | The CPU has a pointer to the texels. Stay |
//! | Tiled by the engine itself, or in rows (bytes 12 and 8) | As the last |
//! | Only read by shaders, with bytes to begin with | **Native**, with the bytes kept (below) |
//! | Only read by shaders and filled by the card (bit 0x100 of +0x0E) | **Native**: nothing but a copy of a list fills them |
//! | Only read by shaders, with neither | Nothing at the creation says who fills them. Stay |
//! | The rest: targets, depth and textures shaders write, volumes among them | **Native** |
//!
//! **Depth.** With bit 2 of the description's byte 13 the engine reserves
//! addresses of its own for it (`0193E1F9` to `0193E22E`) instead of asking its
//! allocator, and does not set the bit that says it owns its memory; its release
//! (`04FB04DD` to `04FB0500`) then gives the reservation back by address. A
//! native one owns its name like any other, and the release leaves the address
//! alone. Its clear value is a depth and a stencil (`0193E0E1`, `0193E0F1`). The
//! D3D12 texture is the one it has had at its first use: of the typeless format
//! where shaders read it, and with a colour twin where they write it
//! (`crate::resource::Twin`), which a split barrier of the engine's fills.
//!
//! # The memory a frame's passes share
//!
//! **Who gets what.** `02473850` goes over the groups (their number at
//! `075EAEC0`, the members of each in a list at `075EAE98`, 0x48 bytes a
//! group). A member names its texture or buffer (+0), and the first and the last
//! pass that use it (+0x10, +0x14: `024740BA`, `02474109`). `02473E20` then
//! - measures all and rounds each to the largest alignment (`01A0DA90`), and
//!   reserves addresses for their sum (`02473EE9`), so no two share an address;
//! - goes through the passes in order. A member whose first pass it is takes as
//!   many 64 KiB pages as it is large, the next free ones round a table
//!   (`02473FFF` to `02474058`); they are mapped one by one (`02474074`) and the
//!   resource is made there (`024740D0`). After its last pass they are free again
//!   (`02474134`);
//! - lists for each member all others that had one of its pages (`02474187` to
//!   `024742AF`) and keeps that with the texture: the attribute of kind 2, its
//!   number at +0x14, the textures from +0x18 (`0146F230`).
//!
//! **What the order of use is.** When a list takes such a texture into use
//! (`04DBF3C0`, from `04DBF5EF`), each one on its list that the recording still
//! has in use gets a barrier to state 0x1C first (`04DBF6E7`; layout UNDEFINED,
//! `04DBFFD6`). Then comes its own, from UNDEFINED, with the discard flag unless
//! it goes to 0x1D or 0x1E (`04DBF4CC` to `04DBF504`): a target or depth that a
//! clear follows. So for textures the engine's records say everything D3D12 asks:
//! who shares, who ends, who begins, and that the contents begin anew.
//!
//! **What there is.** `crate::poolheap` packs the host textures into one heap by
//! the same pages, where the card is short of memory, and passes these barriers
//! on. With room each has memory of its own, which is always right.
//!
//! **What a native pool needs, and why it is not built.** It would take the pages
//! from `02473E20` in place of asking which are mapped, make the textures there
//! at once, and map no console memory. What it would save is that memory alone.
//! Missing for it:
//! 1. The buffers of the pool. They are members like the textures, but who reads
//!    their memory with the CPU or by address, and whether the barriers above
//!    reach them, is not followed. Without pages behind it such a read fails.
//! 2. Whether the engine's pair of barriers is enough for D3D12 in one call. The
//!    specification (read 2026-12-19) forbids the discard flag where the barrier
//!    of a resource before it changes its layout or flushes writes, and asks for a
//!    separate discard, clear or copy then. It also says that barriers on
//!    different subresources have no order by themselves. The engine's first barrier
//!    does leave a layout. Offline, with the debug layer, this can be decided.
//! 3. What else runs at the pool's end and new beginning (`02473690`, `02473560`)
//!    while lists of the old one are in flight.
//!
//! # What native means here
//!
//! The texture has no memory of the console's: none is taken (`02474690` is not
//! called) and none is read. Its D3D12 texture is made in the same call, in the
//! layout the engine names, not at its first use. It keeps an address as a name
//! ([`take`]), in a range with nothing behind it, so what compares addresses
//! (views in a second format, a smaller target in the same place) finds it as
//! before, and an access shows at once.
//!
//! **Bytes to begin with.** They are plain rows, one subresource behind the
//! other, and `016F7100` tiles them into the memory, by the description of
//! `04ECC7F0` (which may choose the tiling) where the engine keeps no layouts,
//! else by the one above. In the first case the engine makes no resource object
//! (`0193DEB9` to `0193E01A`), and every view is made by address. Natively there
//! is a resource and its D3D12 texture from the creation, and the views are of
//! that. The tiled bytes stay readable behind its name ([`back`]), in memory of ours, since the engine's
//! own readers of texels (`crate::mips`' notes list them) take the address.
//!
//! # Who writes a texture's memory with the CPU
//!
//! - `016F7100`, the bytes at the creation.
//! - Through the lock (`05121690`), whose mode is at +0x3C of its block (1 reads,
//!   2 writes). It maps whatever it is given, so the kind of memory is the only
//!   word a texture has on it. Bits 3-4 of +0x10 are set at the creations of
//!   `033A6160` (two planes, R8 and R8G8, locked to be written at `033A6304` and
//!   `033A642A` and copied row by row), `0274C8F0` (the video's planes, written
//!   through pointers `0442F760` keeps after its unlock), and `00186170`,
//!   `004F4210`, `00CBD4A0`, `01850650`, `01BC2DE0`, `01DC93F0`, `03A16B40` and
//!   `05D5DEA0` (copies and readbacks).
//! - Not proven: that no caller locks a texture without those bits, and which
//!   writer is the one that rewrites textures every frame. Every map of a
//!   texture is counted with its shape and the places that asked ([`locked`]).
//!   A native texture with bytes keeps its memory, so a lock works as before.
//!
//! Textures from files (`00325090`) have nobody who writes them after their
//! placing: their memory is read once, for a handle (`crate::mips`), or their
//! bytes come from a pack. They are counted apart.
//!
//! `LARP_NATIVE_TEXTURES=1` makes them so. `check` makes everything as before and
//! compares [`describe`] with the description of the resource the engine made.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, OnceLock, RwLock};

use windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace;
use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_DECOMMIT, PAGE_READWRITE, VirtualAlloc, VirtualFree};

/// What a texture is bound as (+0x0E).
const TARGET: u16 = 0x20;
const DEPTH: u16 = 0x40;
const WRITTEN: u16 = 0x80;
const READ: u16 = 8;
/// The card's copies fill it.
const COPIED: u16 = 0x100;

/// The engine's description of a texture, at +0x38 of its object.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Shape(pub [u8; 14]);

impl Shape {
    fn word(&self, at: usize) -> u16 {
        u16::from_le_bytes([self.0[at], self.0[at + 1]])
    }
    pub fn width(&self) -> u16 {
        self.word(0)
    }
    pub fn height(&self) -> u16 {
        self.word(2)
    }
    /// Slices, or the depth of a volume.
    pub fn layers(&self) -> u16 {
        self.word(4)
    }
    /// 0 one dimension, 1 two, 2 a cube, 3 a volume.
    pub fn kind(&self) -> u8 {
        self.0[6]
    }
    pub fn format(&self) -> u8 {
        self.0[7]
    }
    /// 0: in rows; 0xFF: the engine chooses.
    pub fn tiling(&self) -> u8 {
        self.0[8]
    }
    pub fn samples(&self) -> u8 {
        self.0[9]
    }
    pub fn levels(&self) -> u8 {
        self.0[10]
    }
}

/// Dwords of the description ([`describe`]).
pub const WORDS: usize = 14;

/// The resource description the engine gives the device for `shape`, bound as
/// `bind`: what `00C4B030(out, shape, 0, bind, 0)` writes, its first 56 bytes,
/// as the engine's measuring of it (`00ABFAE0`) leaves them: that gives a volume
/// with no layout yet one of its own (`00ABFD4B` to `00ABFD57`).
pub fn describe(shape: &Shape, bind: u16) -> [u32; WORDS] {
    /// `61EDB14`: the power of two of samples, by the engine's number less 1.
    const SAMPLES: [u32; 17] = [1, 2, 3, 4, 0, 0, 1, 1, 2, 0, 1, 2, 3, 1, 2, 3, 4];
    const ROWS: u32 = 0x100;
    const VOLUME: u32 = 4;
    let format = u32::from(shape.format());
    let of_depth = matches!(format, 0x14 | 0x28 | 0x37 | 0x76);
    let planes = matches!(format, 0x14 | 0x76);
    let bit = |byte: usize, bit: u8| shape.0[byte] & bit != 0;

    let (mut width, mut height) = (u32::from(shape.width()), u32::from(shape.height()));
    let (dimension, samples) = match shape.kind() {
        0 => {
            height = 1;
            (2, 1)
        }
        3 => (VOLUME, 1),
        _ => (3, 1 << SAMPLES.get(usize::from(shape.samples().wrapping_sub(1))).copied().unwrap_or(0)),
    };

    let mut flags = u32::from(bind) >> 5 & 7;
    if bit(13, 1) {
        flags |= 0x40_0000;
    }
    if bit(13, 2) {
        flags |= 0x80_0000;
    }
    if of_depth {
        if !bit(11, 1) && !(planes && bit(12, 1)) {
            flags |= 0x8030_0000;
        } else if !bit(11, 1) {
            flags |= 0x10_0000;
        } else if planes && !bit(12, 1) {
            flags |= 0x400_0000;
        }
    } else if !bit(13, 1) && !bit(11, 1) && shape.samples().wrapping_sub(1) >= 13 {
        flags |= 0x30_0000;
    }

    // Blocks of 4 by 4.
    if matches!(format, 0x46..=0x54 | 0x5E..=0x63 | 0x79..=0x7C) {
        (width, height) = (width.next_multiple_of(4), height.next_multiple_of(4));
    }
    // A depth format shaders read has the typeless one of its family.
    let format = match format {
        0x37 | 0x14 if bind & READ != 0 => format - if format == 0x37 { 2 } else { 1 },
        0x28 if bind & READ != 0 => 0x27,
        _ => format,
    };
    let mut layout = 0;
    if shape.tiling() == 0 {
        layout = ROWS;
        if bind & TARGET != 0 {
            flags = flags & 0xFF2F_FFFF | 0x10_0000;
        }
    } else if bind & 0xE0 == WRITTEN && shape.tiling() == 0xFF && shape.kind() == 1 {
        layout = 0x102;
    }
    if dimension == VOLUME && layout == 0 {
        layout = 0x105;
    }

    let mut out = [0; WORDS];
    out[0] = dimension;
    out[4] = width;
    out[6] = height;
    out[7] = u32::from(shape.layers()) | u32::from(shape.levels()) << 16;
    out[8] = format;
    out[9] = samples;
    out[11] = layout;
    out[12] = flags;
    out
}

/// What the engine's creation is asked for.
#[derive(Clone, Copy, Debug)]
pub struct Asked {
    pub bind: u16,
    pub mem_flags: u16,
    pub shape: Shape,
    /// The chain of attributes has one of kind 2.
    pub shares: bool,
    /// Of what the creation is given: bytes, memory, a finished resource.
    pub bytes: bool,
    pub memory: bool,
    /// That memory is a handle of a texture from a file.
    pub loaded: bool,
    pub finished: bool,
}

/// Why a texture is made as before.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Why {
    Presented,
    Loaded,
    Given,
    Filled,
    Shared,
    Locked,
    EngineTiled,
    InRows,
    Unfilled,
    /// The host made no texture of it, or no address was left.
    Refused,
}

impl Why {
    pub fn name(self) -> &'static str {
        match self {
            Why::Presented => "a swap chain's",
            Why::Loaded => "from a file, at its handle",
            Why::Given => "in memory it is given",
            Why::Filled => "a target with bytes",
            Why::Shared => "shares memory between passes",
            Why::Locked => "the CPU locks or reads it",
            Why::EngineTiled => "tiled by the engine",
            Why::InRows => "in rows",
            Why::Unfilled => "read by shaders, filled by nobody named",
            Why::Refused => "refused",
        }
    }
}

/// Whether a texture can be made natively (the module's table of rules).
pub fn way(a: &Asked) -> Result<(), Why> {
    let byte = |at: usize, bit: u8| a.shape.0[at] & bit != 0;
    let written = a.bind & (TARGET | DEPTH | WRITTEN) != 0;
    let rules = [
        (a.finished || byte(12, 8), Why::Presented),
        (a.loaded, Why::Loaded),
        (a.memory, Why::Given),
        (a.bytes && written, Why::Filled),
        (a.shares, Why::Shared),
        (a.mem_flags & 0x18 != 0, Why::Locked),
        (byte(12, 0x10), Why::EngineTiled),
        (a.shape.tiling() == 0, Why::InRows),
        (!written && !a.bytes && a.bind & COPIED == 0, Why::Unfilled),
    ];
    rules.iter().find(|r| r.0).map_or(Ok(()), |r| Err(r.1))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Off,
    On,
    /// Made as before, and [`describe`] compared with what the device was given.
    Check,
}

/// `LARP_NATIVE_TEXTURES`.
pub fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("LARP_NATIVE_TEXTURES").as_deref().map(str::trim) {
        Ok("1") => Mode::On,
        Ok("check") => Mode::Check,
        _ => Mode::Off,
    })
}

/// Addresses that only name: handed out in steps of the console's 64 KiB.
struct Room {
    next: u64,
    end: u64,
    /// Given back, by start: the length.
    free: BTreeMap<u64, u64>,
    taken: BTreeMap<u64, u64>,
}

impl Room {
    const STEP: u64 = 1 << 16;

    fn take(&mut self, bytes: u64) -> Option<u64> {
        let len = bytes.max(1).checked_next_multiple_of(Self::STEP)?;
        let found = self.free.iter().find(|f| *f.1 >= len).map(|(&at, &room)| (at, room));
        let at = match found {
            Some((at, room)) => {
                self.free.remove(&at);
                if room > len {
                    self.free.insert(at + len, room - len);
                }
                at
            }
            None => {
                let at = self.next;
                self.next = at.checked_add(len).filter(|&end| end <= self.end)?;
                at
            }
        };
        self.taken.insert(at, len);
        Some(at)
    }

    /// Whether `at` was taken. Its neighbours join it.
    fn give(&mut self, at: u64) -> bool {
        let Some(mut len) = self.taken.remove(&at) else { return false };
        let mut start = at;
        if let Some(after) = self.free.remove(&(at + len)) {
            len += after;
        }
        if let Some((&before, &room)) = self.free.range(..at).next_back()
            && before + room == at
        {
            (start, len) = (before, room + len);
        }
        self.free.insert(start, len);
        true
    }
}

static ROOM: Mutex<Option<Room>> = Mutex::new(None);
static RANGE: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

fn room() -> MutexGuard<'static, Option<Room>> {
    ROOM.lock().unwrap_or_else(|e| e.into_inner())
}

/// The front end reserved `[base, base + len)` for the names, with no memory.
pub fn open(base: usize, len: usize) {
    let (base, len) = (base as u64, len as u64);
    *room() = Some(Room { next: base, end: base + len, free: BTreeMap::new(), taken: BTreeMap::new() });
    RANGE[0].store(base, Relaxed);
    RANGE[1].store(len, Relaxed);
}

/// Whether `at` is in the range of names: no memory lies there.
#[inline]
pub fn holds(at: u64) -> bool {
    at.wrapping_sub(RANGE[0].load(Relaxed)) < RANGE[1].load(Relaxed)
}

/// Buffers the engine made at a name.
static BUFFERS: AtomicU64 = AtomicU64::new(0);

/// The engine made a buffer at `at`. At a name it would be read where nothing
/// lies: a use of a texture's memory this module does not know.
pub(crate) fn buffer_at(at: u64, bytes: u64) {
    if holds(at) && BUFFERS.fetch_add(1, Relaxed) < 16 {
        tracing::error!("native textures: a buffer of {bytes} bytes is made at {at:#x}, a texture's address with no memory");
    }
}

/// The names with memory behind them, and how much.
static BACKED: RwLock<BTreeMap<u64, usize>> = RwLock::new(BTreeMap::new());

/// Puts `bytes` of memory, all zeros, behind the name `at`.
fn back(at: u64, bytes: usize) -> bool {
    // SAFETY: inside the reserved range, at a name nothing else has.
    let memory = unsafe { VirtualAlloc(at as *const _, bytes, MEM_COMMIT, PAGE_READWRITE) };
    if memory.is_null() {
        return false;
    }
    BACKED.write().unwrap_or_else(|e| e.into_inner()).insert(at, bytes);
    true
}

/// Whether `at` is a name with nothing to read behind it.
pub(crate) fn bare(at: u64) -> bool {
    holds(at) && !BACKED.read().unwrap_or_else(|e| e.into_inner()).contains_key(&at)
}

/// Where the engine's image lies ([`watch`]).
static IMAGE: AtomicU64 = AtomicU64::new(0);

/// The textures the CPU maps from now on are noted, with the engine's functions
/// that ask, in the image at `base`.
pub fn watch(base: usize) {
    IMAGE.store(base as u64, Relaxed);
}

/// Maps of textures, by the texture's shape and the places in the engine that
/// asked.
static LOCKED: Mutex<BTreeMap<(String, [u32; 4]), u64>> = Mutex::new(BTreeMap::new());

/// The places in the engine this call comes from, the innermost first; none
/// where its image is not known.
pub(crate) fn asked_by<const N: usize>() -> Option<[u32; N]> {
    /// Where its code ends.
    const CODE: u64 = 0x700_0000;
    let base = IMAGE.load(Relaxed);
    if base == 0 {
        return None;
    }
    let mut frames = [std::ptr::null_mut(); 24];
    // SAFETY: room for the frames asked for.
    let n = unsafe { RtlCaptureStackBackTrace(1, 24, frames.as_mut_ptr(), std::ptr::null_mut()) };
    let mut by = [0; N];
    let inside = frames[..usize::from(n)].iter().map(|&f| (f as u64).wrapping_sub(base)).filter(|&f| f < CODE);
    for (to, from) in by.iter_mut().zip(inside) {
        *to = from as u32;
    }
    Some(by)
}

/// The engine maps `texture`.
pub(crate) fn locked(texture: crate::object::This, at: u64) {
    let Some(by) = asked_by::<4>() else { return };
    let what = format!("{}{}", if holds(at) { "native " } else { "" }, crate::resource::shape(texture));
    let mut locked = LOCKED.lock().unwrap_or_else(|e| e.into_inner());
    if locked.len() < 256 || locked.contains_key(&(what.clone(), by)) {
        *locked.entry((what, by)).or_default() += 1;
    }
}

/// The engine gives back the memory at `at`. Whether it was a name, and nothing
/// is left to do.
pub fn freed(at: u64) -> bool {
    if !holds(at) {
        return false;
    }
    if let Some(bytes) = BACKED.write().unwrap_or_else(|e| e.into_inner()).remove(&at) {
        // SAFETY: memory this module put there, whose owner gives it back.
        unsafe { VirtualFree(at as *mut _, bytes, MEM_DECOMMIT) };
    }
    if !room().as_mut().is_some_and(|r| r.give(at)) {
        tracing::warn!("native textures: {at:#x} is given back, but was not taken");
    }
    true
}

/// Makes the texture `asked` describes, in `layout` (D3D12's, as the engine
/// names it), cleared to `clear` (a format, then the value) where it is a
/// target: the resource object for the engine, or `None`.
///
/// `desc`: its resource description, [`describe`]'s or the engine's own.
/// `fill(address, desc)` tiles the bytes it begins with, if it has any, into
/// memory of the texture's size.
///
/// # Safety
/// `iid` is an interface id the engine asks resources for.
pub unsafe fn make(
    asked: &Asked,
    desc: [u32; WORDS],
    layout: u32,
    clear: Option<[u32; 5]>,
    iid: *const u8,
    fill: impl FnOnce(usize, &[u32; WORDS]),
) -> Option<usize> {
    let bytes = crate::resource::placed_bytes(&desc)?;
    let at = room().as_mut()?.take(bytes)?;
    if asked.bytes {
        if !back(at, bytes as usize) {
            freed(at);
            return None;
        }
        fill(at as usize, &desc);
    }
    let made = crate::resource::create_native(at, &desc, layout, clear.as_ref(), iid.cast());
    if made.is_none() {
        freed(at);
    } else if asked.bytes && !crate::texevents::filled_at_creation(at) {
        tracing::warn!(?asked, "native textures: the bytes a texture begins with did not go up");
    }
    made.map(|r| r as usize)
}

/// Textures made and their bytes on the console, by what became of them, what
/// they are bound as and whether they are volumes.
type Counted = BTreeMap<(Option<Why>, u16, bool), [u64; 2]>;
static MADE: Mutex<Counted> = Mutex::new(BTreeMap::new());
/// Descriptions that are the engine's, and that are not.
static COMPARED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

pub fn counted(asked: &Asked, way: Result<(), Why>) {
    let bytes = crate::resource::placed_bytes(&describe(&asked.shape, asked.bind)).unwrap_or(0);
    let mut made = MADE.lock().unwrap_or_else(|e| e.into_inner());
    let e = made.entry((way.err(), asked.bind, asked.shape.kind() == 3)).or_default();
    (e[0], e[1]) = (e[0] + 1, e[1] + bytes);
}

/// `theirs`: the description of the resource the engine made of `asked`.
pub fn compare(asked: &Asked, theirs: &[u32; WORDS]) {
    let mut ours = describe(&asked.shape, asked.bind);
    // (Padding.)
    (ours[1], ours[13]) = (theirs[1], theirs[13]);
    let differs = ours != *theirs;
    if COMPARED[usize::from(differs)].fetch_add(1, Relaxed) < 16 && differs {
        tracing::warn!(?asked, ?ours, ?theirs, "native textures: a description is not the engine's (the first 16 are said)");
    }
}

/// Called with the frame line, says it every thirty seconds.
pub(crate) fn report() {
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    if mode() == Mode::Off {
        return;
    }
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.is_some_and(|l| l.elapsed().as_secs() < 30) {
        return;
    }
    *last = Some(std::time::Instant::now());
    let made = MADE.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let line = |native: bool| -> String {
        let of = made.iter().filter(|m| m.0.0.is_none() == native);
        of.map(|((why, bind, volume), [n, bytes])| {
            let why = why.map_or("", Why::name);
            let volume = if *volume { " volumes" } else { "" };
            format!(" [{why} {bind:#x}{volume}: {n}, {:.1} MB]", *bytes as f64 / 1e6)
        })
        .collect()
    };
    let mut locked: Vec<_> = LOCKED.lock().unwrap_or_else(|e| e.into_inner()).clone().into_iter().collect();
    locked.sort_by_key(|l| std::cmp::Reverse(l.1));
    if !locked.is_empty() {
        let line: String = locked.iter().take(16).map(|((what, by), n)| format!(" [{what}, by {by:x?}: {n}]")).collect();
        tracing::info!("native textures: what the CPU maps since the start, the most often first:{line}");
    }
    let live = room().as_ref().map_or((0, 0), |r| (r.taken.len(), r.taken.values().sum::<u64>()));
    tracing::info!(
        "native textures ({:?}), made since the start, with the console memory each would take:{}; as before:{}; live \
         native {}, {:.1} MB; buffers made at their addresses {}; descriptions compared: same {}, differ {}",
        mode(),
        line(true),
        line(false),
        live.0,
        live.1 as f64 / 1e6,
        BUFFERS.load(Relaxed),
        COMPARED[0].load(Relaxed),
        COMPARED[1].load(Relaxed),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(size: [u16; 3], kind: u8, format: u8, tiling: u8, samples: u8, levels: u8, flags: [u8; 3]) -> Shape {
        let mut s = [0; 14];
        for (i, v) in size.iter().enumerate() {
            s[2 * i..2 * i + 2].copy_from_slice(&v.to_le_bytes());
        }
        s[6..14].copy_from_slice(&[kind, format, tiling, samples, levels, flags[0], flags[1], flags[2]]);
        Shape(s)
    }

    /// Dimension, size, depth and levels, format, samples, layout, flags.
    fn fields(w: [u32; WORDS]) -> [u32; 8] {
        assert_eq!([w[1], w[2], w[3], w[5], w[10], w[13]], [0; 6]);
        [w[0], w[4], w[6], w[7], w[8], w[9], w[11], w[12]]
    }

    /// Worked out by hand along the instructions of `00C4B030`.
    #[test]
    fn a_description_is_the_engines() {
        let target = shape([1920, 1080, 1], 1, 10, 0xFF, 1, 1, [0; 3]);
        assert_eq!(fields(describe(&target, 0x28)), [3, 1920, 1080, 0x1_0001, 10, 2, 0, 1]);
        assert_eq!(fields(describe(&target, 0x88)), [3, 1920, 1080, 0x1_0001, 10, 2, 0x102, 4]);
        let single = shape([1920, 1080, 1], 1, 10, 0xFF, 0, 1, [0; 3]);
        assert_eq!(fields(describe(&single, 0xA8)), [3, 1920, 1080, 0x1_0001, 10, 1, 0, 0x30_0005]);
        let asked = shape([1920, 1080, 1], 1, 10, 0xFF, 0, 1, [1, 0, 0]);
        assert_eq!(fields(describe(&asked, 0xA8))[7], 5, "compression as it comes");
        let rows = shape([64, 64, 1], 1, 28, 0, 0, 1, [0; 3]);
        assert_eq!(fields(describe(&rows, 0x28)), [3, 64, 64, 0x1_0001, 28, 1, 0x100, 0x30_0001]);
        let volume = shape([160, 90, 64], 3, 10, 0xFF, 3, 1, [1, 0, 0]);
        assert_eq!(fields(describe(&volume, 0x88)), [4, 160, 90, 0x1_0040, 10, 1, 0x105, 4]);
        // As one run of the title had it.
        let seen = Shape([33, 0, 33, 0, 33, 0, 3, 10, 255, 0, 1, 0, 0, 0]);
        assert_eq!(fields(describe(&seen, 0x88))[..7], [4, 33, 33, 0x1_0021, 10, 1, 0x105]);
        let rows = shape([8, 8, 8], 3, 10, 0, 0, 1, [1, 0, 0]);
        assert_eq!(fields(describe(&rows, 8))[6], 0x100, "one in rows stays so");
        let line = shape([256, 7, 2], 0, 10, 0xFF, 0, 1, [1, 0, 0]);
        assert_eq!(fields(describe(&line, 8)), [2, 256, 1, 0x1_0002, 10, 1, 0, 0]);
        let blocks = shape([130, 61, 1], 1, 98, 0xFF, 1, 8, [0; 3]);
        assert_eq!(fields(describe(&blocks, 8))[1..3], [132, 64]);
    }

    #[test]
    fn a_depth_texture_has_the_engines_flags_and_family() {
        let depth = |f, b, c| shape([8, 8, 1], 1, f, 0xFF, 0, 1, [b, c, 0]);
        let of = |s: Shape, bind| (describe(&s, bind)[8], describe(&s, bind)[12]);
        assert_eq!(of(depth(0x28, 0, 0), 0x40), (0x28, 0x8030_0002));
        assert_eq!(of(depth(0x28, 0, 0), 0x48), (0x27, 0x8030_0002));
        assert_eq!(of(depth(0x28, 1, 0), 0x48), (0x27, 2));
        assert_eq!(of(depth(0x14, 1, 0), 0x48), (0x13, 0x400_0002));
        assert_eq!(of(depth(0x14, 1, 1), 0x48), (0x13, 2));
        assert_eq!(of(depth(0x14, 0, 1), 0x48), (0x13, 0x10_0002));
        assert_eq!(of(depth(0x37, 0, 1), 0x48), (0x35, 0x8030_0002));
    }

    #[test]
    fn only_what_the_card_alone_uses_is_native() {
        let plain = Asked {
            bind: 0x28,
            mem_flags: 0x981,
            shape: shape([64, 64, 1], 1, 10, 0xFF, 1, 1, [0; 3]),
            shares: false,
            bytes: false,
            memory: false,
            loaded: false,
            finished: false,
        };
        assert_eq!(way(&plain), Ok(()));
        assert_eq!(way(&Asked { bind: 0x88, ..plain }), Ok(()));
        assert_eq!(way(&Asked { bind: 8, ..plain }), Err(Why::Unfilled));
        assert_eq!(way(&Asked { bind: 8, bytes: true, ..plain }), Ok(()));
        assert_eq!(way(&Asked { bind: 0x108, ..plain }), Ok(()), "the card's copies fill it");
        assert_eq!(way(&Asked { bind: 8, bytes: true, mem_flags: 0x98B, ..plain }), Err(Why::Locked));
        assert_eq!(way(&Asked { bind: 8, memory: true, loaded: true, ..plain }), Err(Why::Loaded));
        assert_eq!(way(&Asked { bind: 0x48, ..plain }), Ok(()));
        assert_eq!(way(&Asked { bind: 0xC8, ..plain }), Ok(()));
        assert_eq!(way(&Asked { bind: 0x48, bytes: true, ..plain }), Err(Why::Filled));
        for bits in [8, 0x10] {
            assert_eq!(way(&Asked { mem_flags: 0x981 | bits, ..plain }), Err(Why::Locked));
        }
        assert_eq!(way(&Asked { shares: true, ..plain }), Err(Why::Shared));
        assert_eq!(way(&Asked { bytes: true, ..plain }), Err(Why::Filled));
        assert_eq!(way(&Asked { memory: true, ..plain }), Err(Why::Given));
        assert_eq!(way(&Asked { finished: true, memory: true, ..plain }), Err(Why::Presented));
        let with = |at: usize, value: u8| {
            let mut s = plain.shape;
            s.0[at] = value;
            way(&Asked { shape: s, ..plain })
        };
        assert_eq!(with(12, 8), Err(Why::Presented));
        assert_eq!(with(12, 0x10), Err(Why::EngineTiled));
        assert_eq!(with(8, 0), Err(Why::InRows));
        assert_eq!(with(6, 3), Ok(()), "a volume is as good");
    }

    #[test]
    fn a_name_is_given_again_whole() {
        let mut room = Room { next: 0x10_0000, end: 0x20_0000, free: BTreeMap::new(), taken: BTreeMap::new() };
        let [a, b, c] = [1, 0x1_0001, 0x1_0000].map(|n| room.take(n).unwrap());
        assert_eq!([a, b, c], [0x10_0000, 0x11_0000, 0x13_0000]);
        assert!(room.give(a) && room.give(c));
        assert!(!room.give(c) && !room.give(b + 0x1_0000), "only what was taken");
        assert_eq!(room.free.len(), 2);
        assert!(room.give(b));
        assert_eq!(room.free, BTreeMap::from([(0x10_0000, 0x4_0000)]), "the three are one again");
        assert_eq!(room.take(0x2_0000), Some(a));
        assert_eq!(room.take(0x3_0000), Some(0x14_0000), "too large for what is left there");
        assert_eq!(room.take(1 << 20), None);
        assert_eq!(room.take(1), Some(0x12_0000), "a refusal takes nothing");
    }

    /// Made, cleared as a target and read back; nothing lies at its address.
    #[test]
    #[ignore = "requires an isolated D3D12 device with enhanced barriers"]
    fn a_target_without_console_memory_is_drawn_to() {
        use windows::Win32::Graphics::Direct3D12::*;
        use windows::Win32::Graphics::Dxgi::Common::*;
        use windows::core::Interface;

        const RGBA8: u8 = 28;
        const RENDER_TARGET: u32 = 2;
        // SAFETY: a reservation of the test's own.
        let base = unsafe {
            use windows_sys::Win32::System::Memory::MEM_RESERVE;
            VirtualAlloc(std::ptr::null(), 1 << 30, MEM_RESERVE, PAGE_READWRITE)
        } as u64;
        assert_ne!(base, 0);
        open(base as usize, 1 << 30);
        let asked = Asked {
            bind: TARGET | WRITTEN | READ,
            mem_flags: 0x980,
            shape: shape([64, 32, 1], 1, RGBA8, 0xFF, 0, 1, [0; 3]),
            shares: false,
            bytes: false,
            memory: false,
            loaded: false,
            finished: false,
        };
        assert_eq!(way(&asked), Ok(()));
        let clear = [u32::from(RGBA8), 1f32.to_bits(), 0, 0, 1f32.to_bits()];
        let iid = std::ptr::from_ref(&crate::resource::PAGEABLE_IIDS[0]).cast();
        // SAFETY: a resource's interface id.
        let this = unsafe { make(&asked, describe(&asked.shape, asked.bind), RENDER_TARGET, Some(clear), iid, |_, _| unreachable!()) }.expect("a texture") as crate::object::This;
        assert!(crate::resource::texture_memory(this).is_none(), "nothing reads it");
        assert!(crate::resource::texture_desc(this).is_some());
        assert_eq!(crate::resource::object_at(base), Some(crate::resource::ObjectAt::HostWritten), "found by its name");
        let copy = crate::resource::host_copy_made(this).expect("made in the same call");
        assert_eq!(copy.layout_of(0), Some(RENDER_TARGET));

        let mut place = [0u64; 14];
        let handle = place.as_mut_ptr() as u64;
        crate::descriptor::create_rtv(std::ptr::null(), this, std::ptr::null(), handle);
        let target = crate::native::view::target(handle, false).expect("a descriptor");
        let device = &crate::host::host().unwrap().device;
        // SAFETY: every object lives until the fence has passed.
        unsafe {
            let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()).unwrap();
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let list: ID3D12GraphicsCommandList7 =
                device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: 256 * 32,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                ..Default::default()
            };
            let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() };
            let mut back: Option<ID3D12Resource> = None;
            device
                .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut back)
                .unwrap();
            let back = back.unwrap();
            list.ClearRenderTargetView(target, &[1.0, 0.0, 0.0, 1.0], None);
            let barrier = D3D12_TEXTURE_BARRIER {
                SyncBefore: D3D12_BARRIER_SYNC_RENDER_TARGET,
                SyncAfter: D3D12_BARRIER_SYNC_COPY,
                AccessBefore: D3D12_BARRIER_ACCESS_RENDER_TARGET,
                AccessAfter: D3D12_BARRIER_ACCESS_COPY_SOURCE,
                LayoutBefore: D3D12_BARRIER_LAYOUT_RENDER_TARGET,
                LayoutAfter: D3D12_BARRIER_LAYOUT_COPY_SOURCE,
                pResource: std::mem::transmute_copy(&copy.texture),
                Subresources: D3D12_BARRIER_SUBRESOURCE_RANGE { IndexOrFirstMipLevel: u32::MAX, ..Default::default() },
                Flags: D3D12_TEXTURE_BARRIER_FLAG_NONE,
            };
            list.Barrier(&[D3D12_BARRIER_GROUP {
                Type: D3D12_BARRIER_TYPE_TEXTURE,
                NumBarriers: 1,
                Anonymous: D3D12_BARRIER_GROUP_0 { pTextureBarriers: &barrier },
            }]);
            let to = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&back),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                        Offset: 0,
                        Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                            Width: 64,
                            Height: 32,
                            Depth: 1,
                            RowPitch: 256,
                        },
                    },
                },
            };
            let from = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&copy.texture),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
            };
            list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
            list.Close().unwrap();
            queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            queue.Signal(&fence, 1).unwrap();
            fence.SetEventOnCompletion(1, Default::default()).unwrap();
            device.GetDeviceRemovedReason().unwrap();
            let mut map = std::ptr::null_mut();
            back.Map(0, None, Some(&mut map)).unwrap();
            let row = |y: usize| std::slice::from_raw_parts(map.cast::<u32>().add(64 * y), 64);
            assert!((0..32).all(|y| row(y).iter().all(|&t| t == 0xFF00_00FF)), "red everywhere");

            drop(copy);
            // Slot 2 is its Release.
            let release: extern "system" fn(crate::object::This) -> u32 = std::mem::transmute(*(*this).table().add(2));
            assert_eq!(release(this), 0);
        }
        assert_eq!(crate::resource::object_at(base), None);
        assert!(freed(base) && !freed(base - 1));
        assert!(room().as_ref().unwrap().taken.is_empty());

        // Depth that shaders read and write: typeless, with its colour twin.
        const D32: u8 = 0x28;
        let depth = Asked { bind: DEPTH | WRITTEN | READ, shape: shape([64, 32, 1], 1, D32, 0xFF, 0, 1, [0; 3]), ..asked };
        assert_eq!(way(&depth), Ok(()));
        let clear = [u32::from(D32), 1f32.to_bits(), 0, 0, 0];
        let desc = describe(&depth.shape, depth.bind);
        // SAFETY: as above.
        let this = unsafe { make(&depth, desc, RENDER_TARGET + 2, Some(clear), iid, |_, _| unreachable!()) };
        let this = this.expect("a depth texture") as crate::object::This;
        let (copy, twin) = crate::resource::host_side(this).unwrap();
        // SAFETY: a live texture.
        assert_eq!(unsafe { copy.texture.GetDesc() }.Format, DXGI_FORMAT_R32_TYPELESS);
        assert!(twin.is_some(), "shaders write a colour texture");
        // (The engine names the depth format, two dimensions, then flags and level.)
        let view = [u32::from(D32), 3, 0, 0, 0, 0u32];
        crate::descriptor::create_dsv(std::ptr::null(), this, &view, handle);
        assert!(crate::native::view::target(handle, true).is_some(), "a depth view of it");
        drop((copy, twin));
        // SAFETY: the last reference; the device must not object to any of it.
        unsafe {
            let release: extern "system" fn(crate::object::This) -> u32 = std::mem::transmute(*(*this).table().add(2));
            assert_eq!(release(this), 0);
            device.GetDeviceRemovedReason().unwrap();
        }
        assert!(freed(base));

        // One only read, with bytes: they stay readable, and go up at once.
        let asked = Asked { bind: READ, bytes: true, ..asked };
        assert_eq!(way(&asked), Ok(()));
        let desc = describe(&asked.shape, asked.bind);
        let size = crate::resource::placed_bytes(&desc).unwrap() as usize;
        // SAFETY: as above; the memory is there for the fill.
        let this = unsafe {
            make(&asked, desc, 0, None, iid, |at, _| std::slice::from_raw_parts_mut(at as *mut u8, size).fill(0x5A))
        }
        .expect("a texture") as crate::object::This;
        let (memory, _) = crate::resource::texture_memory(this).expect("its bytes are read as before");
        assert_eq!(memory as u64, base, "the name given back is taken again");
        // SAFETY: as long as the texture lives.
        assert!(unsafe { std::slice::from_raw_parts(memory, size) }.iter().all(|&b| b == 0x5A));
        assert!(crate::resource::host_copy_made(this).expect("made in the same call").fed(), "its upload is queued");
        assert!(crate::texevents::object_told(this), "and a view in another format finds the bytes");
        // SAFETY: the last reference.
        unsafe {
            let release: extern "system" fn(crate::object::This) -> u32 = std::mem::transmute(*(*this).table().add(2));
            assert_eq!(release(this), 0);
        }
        assert!(freed(base) && bare(base), "its memory went with it");
    }
}
