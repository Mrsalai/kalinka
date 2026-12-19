//! The engine's makers of views of per-frame memory, replaced
//! (`LARP_NATIVE_FRAME_VIEWS=1`): a buffer's `04D9DCE0(holder, slot, address,
//! bytes, stride, format)`, constants' `04DA8E70(holder, slot, base, offset,
//! bytes)`, and the two a table's fill calls for memory given but not sent
//! yet, `04D9F200` and `04D9F510(holder, number, from, bytes)`.
//!
//! Each has a view object of its own for every slot of the context. Ours
//! keep the objects as the engine does and say what they show as an address
//! and a size (`larp_hle::native::frameviews`), with none of the console's
//! descriptions. `04ECC800` and `04E31BB0` are `crate::seam`'s; the makers of
//! async compute stay the engine's: their descriptions arrive at the device's
//! methods, which take them the same way.
//!
//! `=check` runs the engine's and compares what the device was told.

use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::Acquire, Ordering::Relaxed};

use larp_hle::native::frameviews::{self, Bytes, Made, Mode};

use crate::compute::{Counts, engine, get, put};

/// From a context to the holder these functions take.
const HOLDER: usize = 0x1_2780;
/// The view objects of shader views, and the slots' pointers to them.
const VIEWS: usize = 0x1_FA20;
const VIEW_SLOTS: usize = 0x1_2740;
/// Of constants, both before the holder.
const CONSTANTS: usize = 0xB340;
const CONSTANT_SLOTS: usize = 0xD240;
/// What changed, before the holder too.
const CHANGED: usize = 0x1_2760;

const ALLOCATE: usize = 0x4D9_F3E0;
const COPY: usize = 0x5F4_0560;
/// Where the two senders set the alignment of the memory they ask for, which
/// the layer makes larger (`crate::hooks::constant_uploads`), and what it is.
const ALIGNED: [usize; 2] = [0x4D9_F223, 0x4D9_F530];
static ALIGNMENT: [AtomicU32; 2] = [const { AtomicU32::new(0x10) }; 2];
/// `hold(context, number, address, 0)`: the memory a slot keeps.
const HOLD: [usize; 2] = [0x4430, 0x6B10];
/// The frame's memory: its first byte for the CPU and for the card.
const FIRST: usize = 0x75D_F1B8;
const FIRST_ON_CARD: usize = 0x75D_F138;
/// The one range with an address of its own for the card: first byte, bytes,
/// first byte there.
const CONVERTED: usize = 0x9E1_DAC0;
/// Bits of an element by format, from 1 on.
const BITS: usize = 0x61E_D5B8;
const RAW: u8 = 0x27;

pub(crate) fn on_card(address: u64) -> u64 {
    // SAFETY: globals of this image.
    let [first, bytes, card] = unsafe { get::<[u64; 3]>(engine(CONVERTED)) };
    if address >= first && address < first.wrapping_add(bytes) { address - first + card } else { address }
}

/// What a shader reads of `bytes` as elements of `format`, or of `stride`.
fn bytes_of(bytes: u64, stride: u64, format: u8, bits: impl FnOnce() -> u32) -> Bytes {
    let each = if stride != 0 { stride } else { u64::from(bits() >> 3) };
    Bytes {
        width: u32::try_from(bytes).unwrap_or(u32::MAX),
        elements: if each == 0 { 1 } else { (bytes / each) as u32 },
        stride: stride as u32,
        format: u32::from(format),
        raw: format == RAW && stride == 0,
    }
}

pub(crate) fn bits(format: u8) -> u32 {
    // SAFETY: the engine's table, which it reads for a format above 0.
    if format as i8 <= 0 { 0 } else { unsafe { get(engine(BITS) + 4 * (usize::from(format) - 1)) } }
}

unsafe fn changed(holder: usize, bit: u64) {
    // SAFETY: the holder of this thread's context.
    unsafe { put(holder - CHANGED, get::<u64>(holder - CHANGED) | bit) };
}

/// `bytes` from `from` in the frame's memory, kept by slot `number` of kind
/// `which`.
unsafe fn send(which: usize, holder: usize, number: usize, from: usize, bytes: usize) -> usize {
    // SAFETY: the engine's functions with this thread's context.
    unsafe {
        let allocate: extern "system" fn(usize, u32, u32) -> usize = std::mem::transmute(engine(ALLOCATE));
        let copy: extern "system" fn(usize, usize, usize) -> usize = std::mem::transmute(engine(COPY));
        let hold: extern "system" fn(usize, usize, usize, u32) -> u64 = std::mem::transmute(engine(HOLD[which]));
        let at = allocate(holder - HOLDER, bytes as u32, ALIGNMENT[which].load(Relaxed));
        copy(at, from, bytes);
        hold(holder - HOLDER, number, at, 0);
        at
    }
}

/// Slot `slot` (its number above two bits that say who reads it) shows the
/// buffer at `address`.
unsafe fn buffer(holder: usize, slot: u32, address: u64, bytes: u64, stride: u64, format: u8) -> Made {
    let number = (slot & 0xFFFF) as usize >> 2;
    let view = holder + VIEWS + 32 * number;
    // SAFETY: the context's own objects and slots.
    unsafe {
        put(holder + 8 * number - VIEW_SLOTS, view);
        changed(holder, 1 << (slot & 3));
        Made::Shader { slot: get(view + 0x18), address: on_card(address), bytes: bytes_of(bytes, stride, format, || bits(format)) }
    }
}

/// A view object of constants says `bytes` at `offset` of the memory at
/// `base`.
unsafe fn constants_at(holder: usize, number: usize, base: u64, offset: u32, bytes: u64) -> (usize, Made) {
    let view = holder + 64 * number - CONSTANTS;
    // SAFETY: the context's own object.
    unsafe {
        put(view + 8, (bytes >> 4) as u32);
        put(view + 0xC, (get::<u32>(view + 0xC) & 0xFFFF_F000 | 0x10) as u16);
        put(view + 0x14, offset);
        put(view + 0x20, 0u64);
        let size = (bytes as u32).wrapping_add(0xF) & !0xF;
        (view, Made::Constants { slot: get(view + 0x38), address: base.wrapping_add(u64::from(offset)), size })
    }
}

unsafe fn constants(holder: usize, slot: u32, base: u64, offset: u32, bytes: u64) -> Made {
    let number = (slot & 0xFFFF) as usize >> 2;
    // SAFETY: as above.
    unsafe {
        let (view, made) = constants_at(holder, number, base, offset, bytes);
        changed(holder, 0x1000 << (slot & 3));
        put(holder + 8 * number - CONSTANT_SLOTS, view);
        made
    }
}

unsafe fn sent_buffer(holder: usize, number: usize, from: usize, bytes: usize) -> (usize, Made) {
    // SAFETY: as above.
    unsafe {
        let at = send(0, holder, number, from, bytes);
        let view = holder + VIEWS + 32 * number;
        let bytes = bytes_of(bytes as u64, 0, RAW, || bits(RAW));
        (view, Made::Shader { slot: get(view + 0x18), address: on_card(at as u64), bytes })
    }
}

unsafe fn sent_constants(holder: usize, number: usize, from: usize, bytes: usize) -> (usize, Made) {
    // SAFETY: as above.
    unsafe {
        let offset = (send(1, holder, number, from, bytes) as u64).wrapping_sub(get(engine(FIRST)));
        let (view, made) = constants_at(holder, number, get(engine(FIRST_ON_CARD)), offset as u32, bytes as u64);
        let Made::Constants { slot, size, .. } = made else { return (view, made) };
        // (The whole difference here, of which the object keeps 32 bits.)
        (view, Made::Constants { slot, size, address: get::<u64>(engine(FIRST_ON_CARD)).wrapping_add(offset) })
    }
}

static ORIGINAL: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];
const NAMES: [&str; 4] = ["buffers", "constants", "buffers sent", "constants sent"];
static COUNTS: [Counts; 4] = [const { [const { AtomicU64::new(0) }; 3] }; 4];

/// Whether the engine's functions write the console's words themselves,
/// which a device can ask for by a byte; ours never does.
fn written_by_the_engine() -> bool {
    const DEVICE: usize = 0x875_9D00;
    // SAFETY: the engine's device, made before any list.
    unsafe { get::<u8>(get::<usize>(engine(DEVICE)) + 0x18) == 0 }
}

/// With the check on: what the engine's maker told the device against what
/// ours would have. An address of `None` is not known before.
fn compare(which: usize, ours: Made, known: bool) {
    let told = frameviews::seen();
    let like = |m: Made| match m {
        Made::Shader { slot, address, bytes } => Made::Shader { slot, address: if known { address } else { 0 }, bytes },
        Made::Constants { slot, address, size } => Made::Constants { slot, address: if known { address } else { 0 }, size },
    };
    let n = COUNTS[which][0].fetch_add(1, Relaxed) + 1;
    if told.map(like) != Some(like(ours)) && COUNTS[which][2].fetch_add(1, Relaxed) < 12 {
        tracing::warn!("native frame views: {} made otherwise: ours {ours:x?}, told {told:x?}", NAMES[which]);
    }
    if n.is_power_of_two() || n.is_multiple_of(500_000) {
        tracing::info!("native frame views: {} compared {n}, differ {}", NAMES[which], COUNTS[which][2].load(Relaxed));
    }
}

macro_rules! original {
    ($which:expr, $($t:ty),* => $r:ty) => {{
        let f: extern "system" fn($($t),*) -> $r = std::mem::transmute(ORIGINAL[$which].load(Acquire));
        f
    }};
}

extern "system" fn on_buffer(holder: usize, slot: u32, address: u64, bytes: u64, stride: u64, format: u8) {
    // SAFETY: called as the engine calls its function, as all below.
    unsafe {
        if frameviews::mode() == Mode::On {
            return frameviews::make(buffer(holder, slot, address, bytes, stride, format));
        }
        original!(0, usize, u32, u64, u64, u64, u8 => ())(holder, slot, address, bytes, stride, format);
        // (Ours leaves the context as the engine's has just left it.)
        compare(0, buffer(holder, slot, address, bytes, stride, format), true);
    }
}

extern "system" fn on_constants(holder: usize, slot: u32, base: u64, offset: u32, bytes: u64) {
    // SAFETY: as above.
    unsafe {
        if written_by_the_engine() {
            return original!(1, usize, u32, u64, u32, u64 => ())(holder, slot, base, offset, bytes);
        }
        if frameviews::mode() == Mode::On {
            return frameviews::make(constants(holder, slot, base, offset, bytes));
        }
        original!(1, usize, u32, u64, u32, u64 => ())(holder, slot, base, offset, bytes);
        compare(1, constants(holder, slot, base, offset, bytes), true);
    }
}

extern "system" fn on_sent_buffer(holder: usize, number: usize, from: usize, bytes: usize) -> usize {
    // SAFETY: as above.
    unsafe {
        if frameviews::mode() == Mode::On {
            let (view, made) = sent_buffer(holder, number, from, bytes);
            frameviews::make(made);
            return view;
        }
        let view = original!(2, usize, usize, usize, usize => usize)(holder, number, from, bytes);
        // (Not sent twice: all but the address.)
        let bytes = bytes_of(bytes as u64, 0, RAW, || bits(RAW));
        compare(2, Made::Shader { slot: get(holder + VIEWS + 32 * number + 0x18), address: 0, bytes }, false);
        view
    }
}

extern "system" fn on_sent_constants(holder: usize, number: usize, from: usize, bytes: usize) -> usize {
    // SAFETY: as above.
    unsafe {
        if written_by_the_engine() {
            return original!(3, usize, usize, usize, usize => usize)(holder, number, from, bytes);
        }
        if frameviews::mode() == Mode::On {
            let (view, made) = sent_constants(holder, number, from, bytes);
            frameviews::make(made);
            return view;
        }
        let view = original!(3, usize, usize, usize, usize => usize)(holder, number, from, bytes);
        compare(3, constants_at(holder, number, get(engine(FIRST_ON_CARD)), get(view + 0x14), bytes as u64).1, true);
        view
    }
}

/// Replaces them in the image at `base` if the run asked for it. Call before
/// the title runs.
pub fn install(hash: &str, base: usize) {
    if frameviews::mode() == Mode::Off {
        return;
    }
    if !hash.eq_ignore_ascii_case(crate::flush::BUILD) {
        tracing::warn!("native frame views: the engine's makers stay, another build");
        return;
    }
    crate::compute::based(base);
    for (at, alignment) in ALIGNED.into_iter().zip(&ALIGNMENT) {
        alignment.store(crate::hooks::constant_alignment(at), Relaxed);
    }
    let hooks: [(usize, &'static [u8], usize); 4] = [
        // push r15, r14, r13, r12
        (0x4D9_DCE0, &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54], on_buffer as *const () as usize),
        // push r14, rsi, rdi, rbx; sub rsp, 38h
        (0x4DA_8E70, &[0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x38], on_constants as *const () as usize),
        // push r15, r14, r12, rsi, rdi
        (0x4D9_F200, &[0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57], on_sent_buffer as *const () as usize),
        (0x4D9_F510, &[0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57], on_sent_constants as *const () as usize),
    ];
    crate::draws::replace(base, hooks.into_iter().zip(&ORIGINAL));
    tracing::info!("native frame views: {:?}", frameviews::mode());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::enginetest::{BASE, Dice, World, image, same, say};

    /// What the device is told, in the words of a [`Made`].
    fn told(made: Made) {
        say(0, match made {
            Made::Shader { slot, address, bytes: b } => {
                vec![slot, address, u64::from(b.width), u64::from(b.elements), u64::from(b.stride), u64::from(b.format), u64::from(b.raw)]
            }
            Made::Constants { slot, address, size } => vec![slot, address, u64::from(size)],
        });
    }
    extern "system" fn placed(_: usize, resource: *const [u32; 14], view: *const [u32; 16], slot: u64) {
        // SAFETY: the engine's two descriptions.
        let (resource, view) = unsafe { (&*resource, &*view) };
        let (address, bytes) = Bytes::of(resource, view).expect("a buffer from its start on");
        told(Made::Shader { slot, address, bytes });
    }
    extern "system" fn constant(_: usize, view: *const [u64; 2], slot: u64) {
        // SAFETY: address and size.
        let [address, size] = unsafe { *view };
        told(Made::Constants { slot, address, size: size as u32 });
    }

    #[test]
    #[ignore = "needs the title's program (LARP_TEST_IMAGE)"]
    fn frame_views_are_the_engines() {
        let Some(()) = image() else { return };
        let (mut w, mut dice) = (World::new(), Dice(6));
        for case in 0..40_000 {
            w.clear();
            // SAFETY: the engine's functions and ours with objects made as they need them.
            unsafe {
                w.begin(&mut dice);
                let holder = w.context() + HOLDER;
                let (device, methods) = (w.make(0x40), w.make(0x400));
                put(device, methods);
                put(device + 0x18, 1u8);
                put(methods + 0x230, placed as *const () as usize);
                put(methods + 0x88, constant as *const () as usize);
                put(engine(0x875_9D00), device);
                let (pool, records) = (w.make(0x2_0000), w.make(0x58 * 2));
                put(engine(FIRST), pool);
                put(engine(FIRST_ON_CARD), [pool, 0x70_0000_0000][dice.roll(2) as usize]);
                put(engine(0x75D_F1CC), 0x1_0000u32);
                put(engine(0x75D_F1C0), records);
                put(records + 0x20, 1u32);
                put(holder + 0x90, pool + 0xFF00);
                put(holder + 0x98, 0xFF00u32);
                put(engine(CONVERTED), if dice.roll(2) == 0 { [pool as u64, 0x8000, 0x60_0000_0000] } else { [0; 3] });
                for i in 0..2 {
                    // (In the engine's code: behind two bytes of instruction.)
                    let alignment = [0x10u32, 0x100][dice.roll(2) as usize];
                    put(engine(ALIGNED[i] + 2), alignment);
                    ALIGNMENT[i].store(alignment, Relaxed);
                }
                // (Numbers whose objects lie in the memory made here.)
                let number = dice.roll(0x80);
                let slot = number << 2 | dice.roll(4) | dice.roll(2) << 16;
                put(holder + VIEWS + 32 * number as usize + 0x18, 0x5000_0000u64 + u64::from(number));
                let object = holder + 64 * number as usize - CONSTANTS;
                put(object + 0xC, dice.roll(u32::MAX));
                put(object + 0x38, 0x5100_0000u64 + u64::from(number));
                put(holder - CHANGED, u64::from(dice.roll(1 << 20)));
                let from = w.make(0x800);
                (0..0x100).for_each(|i| put(from + 8 * i, dice.0.wrapping_mul(i as u64 | 1)));
                let bytes = 1 + u64::from(dice.roll(0x700));
                let address = pool as u64 + 16 * u64::from(dice.roll(0x1000));
                let calls = match case % 4 {
                    0 => {
                        let stride = if dice.roll(2) == 0 { 0 } else { u64::from(1 + dice.roll(64)) };
                        let format = [RAW, 0, 1, 0x1C, 0x2A, 0x3D][dice.roll(6) as usize];
                        let f: extern "system" fn(usize, u32, u64, u64, u64, u8) = std::mem::transmute(BASE + 0x4D9_DCE0);
                        same(&mut w, &(case, slot, stride, format), || f(holder, slot, address, bytes, stride, format), || {
                            told(buffer(holder, slot, address, bytes, stride, format));
                        })
                    }
                    1 => {
                        let f: extern "system" fn(usize, u32, u64, u32, u64) = std::mem::transmute(BASE + 0x4DA_8E70);
                        let offset = dice.roll(u32::MAX);
                        same(&mut w, &(case, slot, offset), || f(holder, slot, pool as u64, offset, bytes), || {
                            told(constants(holder, slot, pool as u64, offset, bytes));
                        })
                    }
                    which => {
                        let f: extern "system" fn(usize, usize, usize, usize) -> usize =
                            std::mem::transmute(BASE + if which == 2 { 0x4D9_F200 } else { 0x4D9_F510 });
                        let bytes = if dice.roll(4) == 0 { 0x80 } else { bytes as usize };
                        let n = number as usize;
                        same(&mut w, &(case, n, bytes), || say(1, vec![f(holder, n, from, bytes) as u64]), || {
                            let (view, made) = if which == 2 { sent_buffer(holder, n, from, bytes) } else { sent_constants(holder, n, from, bytes) };
                            told(made);
                            say(1, vec![view as u64]);
                        })
                    }
                };
                assert_eq!(calls.len(), if case % 4 < 2 { 1 } else { 2 });
            }
        }
        println!("frame views: 10,000 of each maker, all the same");
    }

    #[test]
    fn a_buffer_has_as_many_elements_as_fit() {
        assert_eq!(bytes_of(0x100, 0, RAW, || 32), Bytes { width: 0x100, elements: 64, stride: 0, format: 0x27, raw: true });
        assert_eq!(bytes_of(100, 12, RAW, || unreachable!()).elements, 8);
        assert!(!bytes_of(100, 12, RAW, || 0).raw);
        assert_eq!(bytes_of(100, 0, 0x3D, || 4).elements, 1, "less than a byte each");
    }
}
