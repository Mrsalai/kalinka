//! The engine's clears `050A5EB0(context, colours, depth, stencil)`, copies
//! `004F4210(holder, to, from)`, the begin of a query `04F55040(context,
//! queries, index)` and a list's descriptor heaps `04E4CA80(holder)`,
//! replaced (`LARP_NATIVE_GRAPHICS=1`).
//!
//! What a texture's layout was and what has to come before the call is the
//! engine's own record, asked through its one function for it ([`request`]);
//! its clears and target changes hold a copy of that function in line.
//!
//! `=check`: ours only says what it would call, then the engine's runs, and
//! the calls are compared.

use std::sync::atomic::{AtomicU8, AtomicU64, AtomicUsize, Ordering::Acquire, Ordering::Relaxed};

use larp_hle::listcalls::{self, Call};

use crate::compute::{Counts, SEND_BARRIERS, engine, get, method, put};
use crate::drawstate::Out;
use crate::listsync::list;

/// From a context to the holder of its list.
const HOLDER: usize = 0x1_2780;
/// The bound colour views, the depth view and the number of the first.
pub(crate) const COLOURS: usize = 0x1_2640;
pub(crate) const DEPTH: usize = 0x1_2680;
pub(crate) const COUNT: usize = 0x1_268C;

/// `request(context, whether apart, texture, part, layout)`: the texture's
/// part is to be in that layout.
const REQUEST: usize = 0x4DB_CE00;
/// The layouts' record of each texture, by its number from 1, and how many.
const RECORDS: usize = 0xA94_3AC0;
const RECORDED: usize = 0xA94_3AB8;
/// `leave(place, time, texture, part, layout)` and `say(context, texture,
/// part, layout)`: the layout a clear left behind.
const LEAVE: usize = 0x4DA_9B00;
const SAY: usize = 0x4DB_E2F0;

/// The texture's memory object of a view (+8) and the part it shows (+0x18).
unsafe fn shown(view: usize) -> (usize, [u8; 6]) {
    // SAFETY: a view object of the engine's.
    unsafe { (get(view + 8), get(view + 0x18)) }
}

/// What `view` shows is to be in `layout`, if the engine keeps a record of it.
pub(crate) unsafe fn request(context: usize, view: usize, layout: u16) {
    // SAFETY: this thread's context, a view of the engine's and its function.
    unsafe {
        let (texture, part) = shown(view);
        if texture == 0 || get::<u16>(texture + 0x12).wrapping_sub(1) >= get::<u16>(engine(RECORDED)) {
            return;
        }
        put(context + 0x1_21A4, 1u8);
        let request: extern "system" fn(usize, u8, usize, *const [u8; 6], u16) -> u64 = std::mem::transmute(engine(REQUEST));
        request(context, 0, texture, &part, layout);
    }
}

unsafe fn cleared(context: usize, view: usize, layout: u16) {
    // SAFETY: as in `request`.
    unsafe {
        let (texture, part) = shown(view);
        let leave: extern "system" fn(u32, u32, usize, *const [u8; 6], u16) -> u64 = std::mem::transmute(engine(LEAVE));
        leave(get(context + 0x1_2190), get(context + 0x1_2194), texture, &part, layout);
        let say: extern "system" fn(usize, usize, *const [u8; 6], u16) -> u64 = std::mem::transmute(engine(SAY));
        say(context, texture, &part, layout);
    }
}

/// The values a view's texture is cleared to: behind its layouts, of which
/// there are three lots.
unsafe fn clear_value(view: usize) -> usize {
    // SAFETY: a view whose texture has a record.
    unsafe {
        let number = get::<u16>(get::<usize>(view + 8) + 0x12);
        let record = get::<usize>(get::<usize>(engine(RECORDS)) + 8 * usize::from(number) - 8);
        record + 0x84 + 96 * usize::from(get::<u16>(record + 0x80))
    }
}

unsafe fn barriers(holder: usize) {
    // SAFETY: the engine's function with this thread's holder.
    unsafe {
        let send: extern "system" fn(usize) -> u64 = std::mem::transmute(engine(SEND_BARRIERS));
        send(holder);
    }
}

fn low_bits(mask: u32, n: u32) -> u32 {
    if n & 0xFF >= 32 { mask } else { mask & ((1 << (n & 0xFF)) - 1) }
}

/// Whether depth and whether stencil are cleared of a view of `format`.
fn depth_parts(depth: u8, stencil: u8, format: u8) -> [bool; 2] {
    let stencil = stencil & u8::from(matches!(format, 0x14 | 0x76));
    if depth | stencil == 1 { [depth != 0, stencil != 0] } else { [false; 2] }
}

unsafe fn clear(context: usize, mut mask: u32, depth: u8, stencil: u8, out: &mut Out) {
    let live = out.noted.is_none();
    // SAFETY: this thread's context and its views.
    unsafe {
        let count = get::<u32>(context + COUNT);
        let colour = |i: u32| get::<usize>(context + COLOURS + 8 * i as usize);
        for i in 0..count {
            if mask >> (i & 31) & 1 == 0 {
                continue;
            }
            if colour(i) == 0 {
                mask &= !(1 << (i & 31));
            } else if live {
                request(context, colour(i), 0x11D);
            }
        }
        mask = low_bits(mask, count);
        let view = get::<usize>(context + DEPTH);
        let parts = if depth | stencil == 1 && view != 0 {
            depth_parts(depth, stencil, get(get::<usize>(view + 8) + 0x3F))
        } else {
            [false; 2]
        };
        let deep = parts != [false; 2];
        if live && deep {
            request(context, view, 0x11E);
        }
        if mask == 0 && !deep {
            return;
        }
        if live {
            out.list = list(context + HOLDER);
            barriers(context + HOLDER);
        }
        let many = mask.count_ones() + u32::from(deep) >= 3;
        if many {
            out.hint(0x328, 2, 1);
        }
        let colours = || (0..count).filter(|i| mask >> (i & 31) & 1 != 0).map(colour);
        for view in colours() {
            let (handle, colour) = (get::<u64>(view + 0x20), get::<[f32; 4]>(clear_value(view)));
            match &mut out.noted {
                Some(n) => n.push(listcalls::clear_rtv(handle, colour, 0)),
                None => _ = method!(out.list, 0x1A0, u64, *const [f32; 4], u32, usize)(out.list, handle, &colour, 0, 0),
            }
        }
        if deep {
            let (handle, value) = (get::<u64>(view + 0x20), clear_value(view));
            let flags = u32::from(parts[0]) + 2 * u32::from(parts[1]);
            let (d, s) = (get::<f32>(value), get::<u8>(value + 4));
            match &mut out.noted {
                Some(n) => n.push(listcalls::clear_dsv(handle, flags, d, s, 0)),
                None => _ = method!(out.list, 0x198, u64, u32, f32, u8, u32, usize)(out.list, handle, flags, d, s, 0, 0),
            }
        }
        if many {
            out.hint(0x328, 2, 0);
        }
        if live {
            colours().for_each(|view| cleared(context, view, 0x10E));
            if deep {
                cleared(context, view, 0x10F);
            }
        }
    }
}

/// `allocate(context, bytes, alignment)` and `give_back(context, address)`
/// of the frame's memory, its block size and first byte; its resource.
const ALLOCATE: usize = 0x4D9_F3E0;
const GIVE_BACK: usize = 0x4DA_9F50;
const BLOCK: usize = 0x75D_F1CC;
const FIRST: usize = 0x75D_F1B8;
const RESOURCE: usize = 0x75D_F108;
/// The engine's copy of memory, which the layer may listen to.
const COPY: usize = 0x5F4_0560;
/// `parts(out, texture, subresource or -1)` and `locate(location, part,
/// level, slice, plane, texture)`.
const PARTS: usize = 0x4DA_9B70;
const LOCATE: usize = 0x555_E9E0;

/// An address not known before.
const NEW: u64 = u64::MAX;

/// One end of a copy, `to` or `from`: +0 its kind (1: the CPU's memory), +8
/// the object or the memory, +0x10 the first byte, +0x18 the bytes; of a
/// texture +0x20 the box, +0x38 the subresource (-1: all).
#[derive(Clone, Copy)]
struct End(usize);

impl End {
    unsafe fn object(self) -> usize {
        // SAFETY: an end passed by the engine, as below.
        unsafe { get(self.0 + 8) }
    }
    unsafe fn resource(self) -> usize {
        unsafe { get(self.object() + 0x20) }
    }
    unsafe fn is_texture(self) -> bool {
        unsafe { get::<u16>(self.object() + 0x10) & 0x1F80 == 0x980 }
    }
    /// Where the object begins in its resource.
    unsafe fn begins(self) -> u64 {
        unsafe { if get::<u16>(self.object() + 0x10) & 0x2040 != 0 { u64::from(get::<u32>(self.object() + 0x14)) } else { 0 } }
    }
    unsafe fn first(self) -> u64 {
        unsafe { get(self.0 + 0x10) }
    }
    /// Bytes of the buffer object from the first on.
    unsafe fn left(self) -> u64 {
        unsafe {
            let o = self.object();
            let bytes = (u32::from(get::<u16>(o + 0xC)) & 0xFFF).wrapping_mul(get(o + 8));
            u64::from(bytes).wrapping_sub(self.first())
        }
    }
    unsafe fn box_(self) -> [u32; 6] {
        unsafe { get(self.0 + 0x20) }
    }
    unsafe fn part(self) -> u32 {
        unsafe { get(self.0 + 0x38) }
    }
    /// A texture the engine keeps as rows in a buffer.
    unsafe fn in_rows(self) -> bool {
        unsafe {
            let o = self.object();
            let use_ = get::<u16>(o + 0xE);
            (use_ == 0x100 || use_ & 0x200 != 0) && (get::<u8>(o + 0x10) >> 3 & 3).wrapping_sub(1) < 2
        }
    }
}

/// `D3D12_TEXTURE_COPY_LOCATION`.
type Location = [u64; 6];

/// The box of a copy; none where it is empty, which is all of it.
fn given(b: &[u32; 6]) -> *const [u32; 6] {
    if b[..3] == b[3..] { std::ptr::null() } else { b }
}

/// Bytes of a row on the card and of all rows of a box of `[height, depth]`.
fn rows(row: u32, height: u32, depth: u32) -> (u64, u64) {
    let pitch = (u64::from(row) + 0xFF) & !0xFF;
    (pitch, u64::from(depth).wrapping_mul(pitch).wrapping_mul(u64::from(height)))
}

impl Out {
    unsafe fn buffer(&mut self, to: usize, at: u64, from: usize, first: u64, bytes: u64) {
        match &mut self.noted {
            Some(n) => n.push(Call::Other("copy_buffer_region", vec![to as u64, at, from as u64, first, bytes])),
            // SAFETY: the list's method with its arguments.
            None => _ = unsafe { method!(self.list, 0x78, usize, u64, usize, u64, u64)(self.list, to, at, from, first, bytes) },
        }
    }
    unsafe fn texture(&mut self, to: &Location, at: [u32; 3], from: &Location, part: *const [u32; 6]) {
        // SAFETY: as above.
        unsafe {
            match &mut self.noted {
                Some(n) => n.push(listcalls::copy_texture(to, at, from, part)),
                None => {
                    method!(self.list, 0x2A8, *const Location, u32, u32, u32, *const Location, *const [u32; 6], u32)(
                        self.list, to, at[0], at[1], at[2], from, part, 0,
                    );
                }
            }
        }
    }
}

/// Memory of the frame with the CPU's bytes, as the card's copy needs them.
/// Its place in the frame's resource, and what to give back.
unsafe fn staged(context: usize, bytes: u64, alignment: u32, out: &Out, fill: impl FnOnce(usize)) -> (u64, usize) {
    if out.noted.is_some() {
        return (NEW, 0);
    }
    // SAFETY: the engine's allocation for this thread's context.
    unsafe {
        let allocate: extern "system" fn(usize, u32, u32) -> usize = std::mem::transmute(engine(ALLOCATE));
        let at = allocate(context, bytes as u32, alignment);
        if at != 0 {
            fill(at);
        }
        ((at as u64).wrapping_sub(get(engine(FIRST))), at)
    }
}

unsafe fn give_back(context: usize, at: usize, out: &Out) {
    if out.noted.is_none() {
        // SAFETY: as above.
        unsafe {
            let give_back: extern "system" fn(usize, usize) -> u64 = std::mem::transmute(engine(GIVE_BACK));
            give_back(context, at);
        }
    }
}

/// The bytes a copy from the CPU's memory needs in the frame's; none for
/// another copy.
unsafe fn upload(to: End, from: End) -> Option<u64> {
    // SAFETY: ends passed by the engine.
    unsafe {
        (get::<u32>(from.0) == 1).then(|| {
            if to.is_texture() {
                let b = to.box_();
                rows(get(from.0 + 0x18), b[4].wrapping_sub(b[1]), b[5].wrapping_sub(b[2])).1
            } else {
                from.first()
            }
        })
    }
}

/// Copies, but for uploads larger than a block of the frame's memory.
unsafe fn copy(holder: usize, to: End, from: End, out: &mut Out) {
    let context = holder - HOLDER;
    // SAFETY: the holder of this thread's context, ends passed by the
    // engine, and its own functions.
    unsafe {
        let live = out.noted.is_none();
        if live {
            out.list = list(holder);
            barriers(holder);
        }
        let memcpy: extern "system" fn(usize, usize, usize) -> usize = std::mem::transmute(engine(COPY));
        let frame = get::<usize>(engine(RESOURCE));
        if let Some(bytes) = upload(to, from) {
            let memory = from.object();
            if !to.is_texture() {
                let (first, at) = staged(context, bytes, 0x10, out, |at| _ = memcpy(at, memory, bytes as usize));
                out.buffer(to.resource(), to.first().wrapping_add(to.begins()), frame, first, bytes);
                return give_back(context, at, out);
            }
            let b = to.box_();
            let [w, h, d] = [0, 1, 2].map(|i| b[i + 3].wrapping_sub(b[i]));
            let row = get::<u32>(from.0 + 0x18);
            let (pitch, _) = rows(row, h, d);
            let (first, at) = staged(context, bytes, 0x100, out, |at| {
                for i in 0..u64::from(h) * u64::from(d) {
                    memcpy(at + (i * pitch) as usize, memory + i as usize * row as usize, row as usize);
                }
            });
            if live && at == 0 {
                return give_back(context, 0, out);
            }
            let format = get::<u8>(to.object() + 0x3F);
            let source = [frame as u64, 1, first, u64::from(format) | u64::from(w) << 32, u64::from(h) | u64::from(d) << 32, pitch & 0xFFFF_FFFF];
            let target = [to.resource() as u64, 0, u64::from(to.part()), 0, 0, 0];
            out.texture(&target, [b[0], b[1], b[2]], &source, std::ptr::null());
            return give_back(context, at, out);
        }
        if !from.is_texture() {
            let bytes = match get::<u64>(from.0 + 0x18) {
                u64::MAX => from.left().min(to.left()),
                n => n,
            };
            let (at, first) = (to.first().wrapping_add(to.begins()), from.first().wrapping_add(from.begins()));
            return out.buffer(to.resource(), at, from.resource(), first, bytes);
        }
        let box_ = from.box_();
        let [x, y, ..] = to.box_();
        let alike = get::<u8>(from.object() + 0x3F) == get::<u8>(to.object() + 0x3F);
        let both = to.part() != u32::MAX && from.part() != u32::MAX;
        let in_rows = [to.in_rows(), from.in_rows()];
        if alike && in_rows == [false; 2] {
            if from.resource() != to.resource() && !both {
                return out.resource(to.resource(), from.resource());
            }
            let one = |e: End| [e.resource() as u64, 0, if e.part() == u32::MAX { 0 } else { u64::from(e.part()) }, 0, 0, 0];
            return out.texture(&one(to), [x, y, 0], &one(from), given(&box_));
        }
        // Part by part, each by its place in the buffer or its number.
        let parts: extern "system" fn(*mut [u16; 3], usize, u32) -> u64 = std::mem::transmute(engine(PARTS));
        let locate: extern "system" fn(*mut Location, *const [u16; 3], u32, u32, u32, usize) -> u64 = std::mem::transmute(engine(LOCATE));
        let of = |e: End| {
            let mut p = [0u16; 3];
            parts(&mut p, e.object(), e.part());
            p
        };
        let (p, q) = (of(from), of(to));
        for (plane, slice, level) in each_part(p[1]) {
            let place = |e: End, part: &[u16; 3]| {
                let mut l = [0u64; 6];
                locate(&mut l, part, level, slice, plane, e.object());
                l
            };
            let source = place(from, &p);
            out.texture(&place(to, &q), [x, y, 0], &source, given(&box_));
        }
    }
}

impl Out {
    unsafe fn resource(&mut self, to: usize, from: usize) {
        match &mut self.noted {
            Some(n) => n.push(Call::Other("copy_resource_x", vec![to as u64, from as u64, 0])),
            // SAFETY: the list's method with its arguments.
            None => _ = unsafe { method!(self.list, 0x2B0, usize, usize, u32)(self.list, to, from, 0) },
        }
    }
}

/// Plane, slice and level of each part of `counts`: levels, 0x10 for a
/// second plane, slices from bit 5.
fn each_part(counts: u16) -> impl Iterator<Item = (u32, u32, u32)> {
    let n = u32::from(counts);
    (0..1 + (n >> 4 & 1)).flat_map(move |p| (0..n >> 5).flat_map(move |s| (0..n & 15).map(move |l| (p, s, l))))
}

unsafe fn begin_query(context: usize, queries: usize, index: u32, out: &mut Out) {
    const PLACE: usize = 0x4F5_50C0;
    // SAFETY: as in `crate::listsync`'s end of a query.
    unsafe {
        if get::<u8>(queries + 0x3A) == 2 {
            return;
        }
        let (heap, kind) = (get::<usize>(queries + 0x58), get::<u32>(queries + 0x68));
        if let Some(n) = &mut out.noted {
            return n.push(Call::Other("begin_query", vec![heap as u64, u64::from(kind), NEW]));
        }
        let place: extern "system" fn(usize, u32, usize) -> u32 = std::mem::transmute(engine(PLACE));
        let at = place(get(queries + 0x40), index, context + 0x1_2210);
        let list = list(context + HOLDER);
        method!(list, 0xE0, usize, u32, u32)(list, heap, kind, at);
    }
}

unsafe fn bind_heaps(holder: usize, out: &mut Out) {
    /// The heaps of views and of samplers.
    const HEAPS: [usize; 2] = [0x75E_7390, 0x75E_73D8];
    const FORGET: usize = 0x4E4_CB00;
    // SAFETY: as above.
    unsafe {
        out.list = get(holder + 0x48);
        // (3: a list that only copies.)
        if out.list != 0 && get::<u8>(holder - 0x4EB) != 3 {
            out.items(0x100, "heaps", None, &HEAPS.map(|h| get::<usize>(engine(h))));
        }
        if out.noted.is_none() {
            put(holder + 0x1_FA00, [0u64; 4]);
            put(holder + 0x1_F9C8, [0u64; 2]);
            let forget: extern "system" fn(usize) -> u64 = std::mem::transmute(engine(FORGET));
            forget(holder - HOLDER);
        }
    }
}

static WAY: AtomicU8 = AtomicU8::new(0);
static ORIGINAL: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];
const NAMES: [&str; 4] = ["clears", "copies", "query begin", "heap binding"];
static COUNTS: [Counts; 4] = [const { [const { AtomicU64::new(0) }; 3] }; 4];
/// Uploads larger than a block, which the engine's function makes.
static LARGE: AtomicU64 = AtomicU64::new(0);

/// Whether `made` is what was `planned`, where a [`NEW`] word may be any.
pub(crate) fn as_planned(planned: &[Call], made: &[Call]) -> bool {
    let word = |(p, m): (&u64, &u64)| *p == NEW || p == m;
    planned.len() == made.len()
        && planned.iter().zip(made).all(|(p, m)| match (p, m) {
            (Call::Other(a, p), Call::Other(b, m)) => a == b && p.len() == m.len() && p.iter().zip(m).all(word),
            _ => p == m,
        })
}

/// Ours with `ours`, or the engine's with `original` and compared.
unsafe fn either(which: usize, ours: impl FnOnce(&mut Out), original: impl FnOnce(usize)) {
    let mut out = Out { list: 0, noted: None };
    if WAY.load(Relaxed) == 1 {
        return ours(&mut out);
    }
    out.noted = Some(Vec::new());
    ours(&mut out);
    listcalls::begin();
    original(ORIGINAL[which].load(Acquire));
    let mut made = listcalls::end();
    made.retain(|c| matches!(c, Call::Other(..)));
    compared(NAMES[which], &COUNTS[which], &out.noted.unwrap_or_default(), &made);
}

/// Counts a comparison, says the first that differ, and the sums every
/// thirty seconds.
pub(crate) fn compared(name: &str, counts: &Counts, planned: &[Call], made: &[Call]) {
    counts[0].fetch_add(1, Relaxed);
    counts[1].fetch_add(made.len() as u64, Relaxed);
    if !as_planned(planned, made) && counts[2].fetch_add(1, Relaxed) < 12 {
        tracing::warn!("native {name}: differs: planned {planned:x?}, made {made:x?}");
    }
    report();
}

fn report() {
    static LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    let Ok(mut last) = LAST.try_lock() else { return };
    if last.get_or_insert_with(std::time::Instant::now).elapsed().as_secs() < 30 {
        return;
    }
    *last = Some(std::time::Instant::now());
    let line: String = NAMES
        .iter()
        .zip(&COUNTS)
        .map(|(name, c)| {
            let [n, calls, differ] = c.each_ref().map(|n| n.load(Relaxed));
            format!(" [{name}: {n}, calls {calls}, differ {differ}]")
        })
        .collect();
    tracing::info!("native list work (Check):{line}, large uploads left to the engine {}", LARGE.load(Relaxed));
}

extern "system" fn on_clear(context: usize, mask: u32, depth: u8, stencil: u8) {
    // SAFETY: called as the engine calls its function, as all below.
    unsafe {
        either(0, |out| clear(context, mask, depth, stencil, out), |f| {
            let f: extern "system" fn(usize, u32, u8, u8) = std::mem::transmute(f);
            f(context, mask, depth, stencil);
        });
    }
}

extern "system" fn on_copy(holder: usize, to: usize, from: usize) {
    // SAFETY: as above.
    unsafe {
        let original = |f: usize| {
            let f: extern "system" fn(usize, usize, usize) = std::mem::transmute(f);
            f(holder, to, from);
        };
        let (a, b) = (End(to), End(from));
        if upload(a, b).is_some_and(|bytes| bytes >= u64::from(get::<u32>(engine(BLOCK)))) {
            LARGE.fetch_add(1, Relaxed);
            return original(ORIGINAL[1].load(Acquire));
        }
        either(1, |out| copy(holder, a, b, out), original);
    }
}

extern "system" fn on_begin_query(context: usize, queries: usize, index: u32) {
    // SAFETY: as above.
    unsafe {
        either(2, |out| begin_query(context, queries, index, out), |f| {
            let f: extern "system" fn(usize, usize, u32) = std::mem::transmute(f);
            f(context, queries, index);
        });
    }
}

extern "system" fn on_bind_heaps(holder: usize) {
    // SAFETY: as above.
    unsafe {
        either(3, |out| bind_heaps(holder, out), |f| {
            let f: extern "system" fn(usize) = std::mem::transmute(f);
            f(holder);
        });
    }
}

/// Replaces them in the image at `base`, the build `crate::graphics` knows:
/// for real (1) or compared. Call before the title runs.
pub fn install(base: usize, way: u8) {
    WAY.store(way, Relaxed);
    /// push r15, r14, r13, r12
    const FOUR: &[u8] = &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54];
    let hooks: [(usize, &'static [u8], usize); 4] = [
        (0x50A_5EB0, FOUR, on_clear as *const () as usize),
        (0x4F_4210, FOUR, on_copy as *const () as usize),
        // push rsi, rdi, rbx; sub rsp, 20h
        (0x4F5_5040, &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20], on_begin_query as *const () as usize),
        // push rsi; sub rsp, 30h
        (0x4E4_CA80, &[0x56, 0x48, 0x83, 0xEC, 0x30], on_bind_heaps as *const () as usize),
    ];
    crate::draws::replace(base, hooks.into_iter().zip(&ORIGINAL));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::enginetest::{BASE, Dice, World, image, same, textures, view};

    #[test]
    #[ignore = "needs the title's program (LARP_TEST_IMAGE)"]
    fn clears_are_the_engines() {
        let Some(()) = image() else { return };
        let (mut w, mut dice) = (World::new(), Dice(1));
        let mut seen = [0usize; 3];
        for case in 0..20_000 {
            w.clear();
            // SAFETY: the engine's function and ours with objects made as it needs them.
            unsafe {
                w.begin(&mut dice);
                let all = textures(&mut w, &mut dice, 6);
                let c = w.context();
                let n = dice.roll(5);
                put(c + COUNT, n);
                for i in 0..n as usize {
                    let v = if dice.roll(8) == 0 { 0 } else { view(&mut w, &mut dice, &all) };
                    put(c + COLOURS + 8 * i, v);
                }
                if dice.roll(4) != 0 {
                    let v = view(&mut w, &mut dice, &all);
                    put(c + DEPTH, v);
                }
                let (mask, depth, stencil) = (dice.roll(32), dice.roll(2) as u8, dice.roll(2) as u8);
                let theirs: extern "system" fn(usize, u32, u8, u8) = std::mem::transmute(BASE + 0x50A_5EB0);
                let mut planned = Out { list: 0, noted: Some(Vec::new()) };
                clear(c, mask, depth, stencil, &mut planned);
                let calls = same(&mut w, &(case, mask, depth, stencil), || theirs(c, mask, depth, stencil), || {
                    clear(c, mask, depth, stencil, &mut Out { list: 0, noted: None });
                });
                let clears: Vec<_> = calls.iter().filter(|c| matches!(c.0, 0x198 | 0x1A0)).map(|c| c.1.clone()).collect();
                let noted: Vec<_> = planned.noted.unwrap().into_iter().map(|c| if let Call::Other(_, w) = c { w } else { vec![] }).collect();
                assert_eq!(clears, noted, "what the check expects");
                for (i, at) in [0x198, 0x1A0, 0x490].into_iter().enumerate() {
                    seen[i] += calls.iter().filter(|c| c.0 == at).count();
                }
            }
        }
        assert!(seen.iter().all(|&n| n > 1000), "{seen:?}");
        println!("clears: depth, colour, barrier calls {seen:?}, all the same");
    }

    /// A buffer object of `bytes`, in a resource of its own or a shared one.
    unsafe fn buffer(w: &mut World, dice: &mut Dice, number: usize) -> usize {
        let b = w.make(0x48);
        // SAFETY: memory made here, as below.
        unsafe {
            put(b + 8, 0x400u32);
            put(b + 0xC, 0xF010u16);
            let shared = dice.roll(2) == 0;
            put(b + 0x10, if shared { 0x40u16 } else { 0 });
            put(b + 0x14, 0x2_0000u32);
            put(b + 0x20, 0x6000_0000usize + number);
        }
        b
    }

    unsafe fn end(w: &mut World, dice: &mut Dice, object: usize) -> usize {
        let e = w.make(0x40);
        // SAFETY: as above.
        unsafe {
            put(e + 8, object);
            put(e + 0x10, 16 * u64::from(dice.roll(32)));
            put(e + 0x18, if dice.roll(2) == 0 { u64::MAX } else { 0x100 });
            let from = [0, 1, 2].map(|_| dice.roll(8));
            let size = if dice.roll(3) == 0 { [0; 3] } else { [0, 1, 2].map(|_| dice.roll(3)) };
            put(e + 0x20, [from[0], from[1], from[2], from[0] + size[0], from[1] + size[1], from[2] + size[2]]);
            put(e + 0x38, if dice.roll(2) == 0 { u32::MAX } else { dice.roll(2) });
        }
        e
    }

    #[test]
    #[ignore = "needs the title's program (LARP_TEST_IMAGE)"]
    fn copies_are_the_engines() {
        let Some(()) = image() else { return };
        let (mut w, mut dice) = (World::new(), Dice(3));
        let mut seen = [0usize; 4];
        for case in 0..30_000 {
            w.clear();
            // SAFETY: the engine's function and ours with objects made as it needs them.
            unsafe {
                w.begin(&mut dice);
                let holder = w.context() + HOLDER;
                // Two blocks of the frame's memory, the first in use.
                let (pool, records) = (w.make(0x2_0000), w.make(0x58 * 2));
                put(engine(FIRST), pool);
                put(engine(BLOCK), 0x1_0000u32);
                put(engine(0x75D_F1C0), records);
                put(engine(RESOURCE), 0x4242_0000usize);
                put(records + 0x20, 1u32);
                put(holder + 0x88, pool);
                put(holder + 0x90, pool + 0xFF00);
                put(holder + 0x98, 0xFF00u32);
                let all = textures(&mut w, &mut dice, 4);
                for &t in &all {
                    // (Rows in a buffer are asked of the console's library.)
                    put(t + 0x10, 0x980u16);
                }
                let pick = |dice: &mut Dice| all[dice.roll(4) as usize];
                let kind = dice.roll(4);
                let to = if kind < 2 { buffer(&mut w, &mut dice, 1) } else { pick(&mut dice) };
                let from = match kind {
                    0 | 2 => {
                        let m = w.make(0x1000);
                        (0..0x200).for_each(|i| put(m + 8 * i, dice.0.wrapping_mul(i as u64 | 1)));
                        m
                    }
                    1 => buffer(&mut w, &mut dice, 2),
                    _ => pick(&mut dice),
                };
                let (to, from) = (end(&mut w, &mut dice, to), end(&mut w, &mut dice, from));
                if kind == 0 || kind == 2 {
                    put(from, 1u32);
                    put(from + 0x18, u64::from(1 + dice.roll(0x1C0)));
                    put(from + 0x10, 16 * u64::from(1 + dice.roll(64)));
                }
                let theirs: extern "system" fn(usize, usize, usize) = std::mem::transmute(BASE + 0x4F_4210);
                let mut planned = Out { list: 0, noted: Some(Vec::new()) };
                copy(holder, End(to), End(from), &mut planned);
                let calls = same(&mut w, &(case, kind), || theirs(holder, to, from), || {
                    copy(holder, End(to), End(from), &mut Out { list: 0, noted: None });
                });
                let calls: Vec<_> = calls.into_iter().filter(|c| c.0 != 0x490).collect();
                let made: Vec<_> = calls.iter().map(|c| {
                    // (The method's last word, no flags, is not kept by the check.)
                    Call::Other("", c.1[..c.1.len() - usize::from(c.0 == 0x2A8)].to_vec())
                }).collect();
                let noted: Vec<_> = planned.noted.unwrap().into_iter().map(|c| if let Call::Other(_, w) = c { Call::Other("", w) } else { c }).collect();
                assert!(as_planned(&noted, &made), "{case} {kind}: the check expects {noted:x?}, made {made:x?}");
                for (i, at) in [0x78, 0x2A8, 0x2B0].into_iter().enumerate() {
                    seen[i] += calls.iter().filter(|c| c.0 == at).count();
                }
                seen[3] += usize::from(calls.len() > 1);
            }
        }
        assert!(seen.iter().all(|&n| n > 100), "{seen:?}");
        println!("copies: buffers, textures, whole textures {:?}, of many parts {}, all the same", &seen[..3], seen[3]);
    }

    #[test]
    #[ignore = "needs the title's program (LARP_TEST_IMAGE)"]
    fn query_begin_and_heaps_are_the_engines() {
        let Some(()) = image() else { return };
        let (mut w, mut dice) = (World::new(), Dice(4));
        let mut seen = [0usize; 2];
        for case in 0..2000 {
            w.clear();
            // SAFETY: as above.
            unsafe {
                w.begin(&mut dice);
                let c = w.context();
                let queries = w.make(0x80);
                put(queries + 0x3A, dice.roll(3) as u8);
                put(queries + 0x58, 0x7777_0000usize);
                put(queries + 0x68, dice.roll(3));
                let pool = w.make(0x40);
                put(queries + 0x40, pool);
                put(pool, dice.roll(4));
                for at in [8, 0x10, 0x18] {
                    let numbers = w.make(0x100);
                    put(pool + at, numbers);
                }
                put(pool + 0x30, dice.roll(8));
                let index = dice.roll(32);
                let theirs: extern "system" fn(usize, usize, u32) = std::mem::transmute(BASE + 0x4F5_5040);
                let calls = same(&mut w, &case, || theirs(c, queries, index), || {
                    begin_query(c, queries, index, &mut Out { list: 0, noted: None });
                });
                seen[0] += calls.len();

                put(engine(0x75E_7390), 0x1111usize);
                put(engine(0x75E_73D8), 0x2222usize);
                put(c + HOLDER - 0x4EB, dice.roll(4) as u8);
                (c + 0x1_2300..c + 0x1_2780).step_by(8).filter(|at| !(0x1_2740..0x1_2770).contains(&(at - c))).for_each(|at| {
                    dice.roll(2);
                    put(at, dice.0);
                });
                put(c + HOLDER + 0x1_FA00, [dice.0; 4]);
                put(c + HOLDER + 0x1_F9C8, [dice.0; 2]);
                if dice.roll(4) == 0 {
                    put(c + HOLDER + 0x48, 0usize);
                }
                let theirs: extern "system" fn(usize) = std::mem::transmute(BASE + 0x4E4_CA80);
                let calls = same(&mut w, &case, || theirs(c + HOLDER), || {
                    bind_heaps(c + HOLDER, &mut Out { list: 0, noted: None });
                });
                seen[1] += calls.len();
            }
        }
        assert!(seen.iter().all(|&n| n > 500), "{seen:?}");
        println!("query begin, heap binding: calls {seen:?}, all the same");
    }

    #[test]
    fn only_what_a_depth_format_has_is_cleared() {
        assert_eq!(depth_parts(1, 1, 0x14), [true, true]);
        assert_eq!(depth_parts(1, 1, 0x28), [true, false], "no stencil in it");
        assert_eq!(depth_parts(0, 1, 0x28), [false, false]);
        assert_eq!((low_bits(0xFF, 3), low_bits(0xFF, 0), low_bits(u32::MAX, 32)), (7, 0, u32::MAX));
    }

    #[test]
    fn parts_go_by_plane_slice_and_level() {
        assert_eq!(each_part(2 << 5 | 2).collect::<Vec<_>>(), [(0, 0, 0), (0, 0, 1), (0, 1, 0), (0, 1, 1)]);
        assert_eq!(each_part(1 << 5 | 0x10 | 1).collect::<Vec<_>>(), [(0, 0, 0), (1, 0, 0)]);
        assert_eq!(each_part(0x1F).count() + each_part(1 << 5).count(), 0);
    }

    #[test]
    fn rows_lie_on_256_bytes_and_an_empty_box_is_all() {
        assert_eq!(rows(0x101, 3, 2), (0x200, 0xC00));
        assert_eq!(rows(0x100, 1, 1), (0x100, 0x100));
        assert!(given(&[1, 2, 3, 1, 2, 3]).is_null() && !given(&[0, 0, 0, 1, 0, 0]).is_null());
    }

    #[test]
    fn a_place_made_by_the_call_may_be_any() {
        let call = |w: &[u64]| [Call::Other("copy", w.to_vec())];
        assert!(as_planned(&call(&[1, NEW]), &call(&[1, 7])));
        assert!(!as_planned(&call(&[1, NEW]), &call(&[2, 7])) && !as_planned(&call(&[1]), &[]));
    }
}
