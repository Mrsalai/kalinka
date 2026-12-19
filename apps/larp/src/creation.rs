//! The engine's making of a texture's D3D12 resource (`0193DE10(texture,
//! given)`), whole: for the textures that `crate::textures` does not make
//! itself, and for all where that is off (`LARP_NATIVE_SEAM=1`). It calls the
//! layer's making of a resource with no console interface in between.
//!
//! The texture: +8 its size in KB, +0Ch two fields, +0Eh what it is bound as,
//! +10h its memory (two bits of kind, two of heap, 4: its own, 10h: shared),
//! +12h its number, +18h the address, +20h the resource, +30h a chain of
//! attributes, +38h the shape (14 bytes, the format the eighth), +44h flags.
//! What is given with it, if anything: the bytes it begins with, +10h memory
//! and +18h its size, +20h whether +10h is a finished resource.

use crate::compute::{engine, get, method, put};

/// The device by its interfaces for a resource at an address and a committed one.
const PLACES: usize = 0x75D_F048;
const COMMITS: usize = 0x75D_F040;
const RESOURCE_IID: usize = 0x63F_A690;

const TARGET: u16 = 0x20;
const DEPTH: u16 = 0x40;
const WRITTEN_BY_CPU: u16 = 8;
const STAGING: u16 = 0x100;
const STAGING_BIT: u16 = 0x200;
/// In the texture's memory: it is its own to free.
const OWNS: u8 = 4;

macro_rules! call {
    ($at:expr, $($t:ty),* => $r:ty) => {{
        let f: extern "system" fn($($t),*) -> $r = std::mem::transmute(engine($at));
        f
    }};
}

/// A description as the engine's functions fill it in, with room to spare.
type Description = [u32; 20];

fn checked(hr: i32) -> bool {
    /// The engine's own report of a failure.
    const CHECK: usize = 0x4E9_B660;
    // SAFETY: the engine's function of one argument.
    unsafe { call!(CHECK, i32 => u64)(hr) };
    hr >= 0
}

/// A resource at `address`, put at +20h of `object`.
unsafe fn place(object: usize, address: u64, desc: &Description, layout: u32, clear: *const [u32; 5]) -> bool {
    // SAFETY: the engine's device, and a texture of the engine's.
    unsafe {
        let device: usize = get(engine(PLACES));
        let make = method!(device, 0x428, u64, *const Description, u32, *const [u32; 5], usize, usize);
        checked(make(device, address, desc, layout, clear, engine(RESOURCE_IID), object + 0x20) as i32)
    }
}

/// A resource with memory of its own.
unsafe fn commit(object: usize, heap: [u32; 5], flags: u32, desc: &Description, layout: u32, clear: *const [u32; 5]) -> bool {
    // SAFETY: as in `place`.
    unsafe {
        let device: usize = get(engine(COMMITS));
        let make = method!(device, 0x3F8, *const [u32; 5], u32, *const Description, u32, *const [u32; 5], usize, u32, usize, usize, usize);
        checked(make(device, &heap, flags, desc, layout, clear, 0, 0, 0, engine(RESOURCE_IID), object + 0x20) as i32)
    }
}

/// Memory of the kind and heap that `object` asks for.
unsafe fn memory(object: usize, size: u64, alignment: u64) -> u64 {
    const ALLOCATE: usize = 0x247_4690;
    // SAFETY: the engine's function.
    unsafe {
        let of: u8 = get(object + 0x10);
        call!(ALLOCATE, u32, u32, u64, u64 => u64)(u32::from(of >> 3 & 3), u32::from(of & 3), size, alignment)
    }
}

unsafe fn owns(object: usize) {
    // SAFETY: a texture of the engine's.
    unsafe { put(object + 0x10, get::<u8>(object + 0x10) | OWNS) };
}

/// A buffer the CPU reads or writes in place of the texture.
unsafe fn staging(object: usize) -> bool {
    const BYTES: usize = 0x583_7EC0;
    // SAFETY: a texture of the engine's and its function, which takes a shape.
    unsafe {
        let heap = u32::from(get::<u16>(object + 0x10) & 0x18 == 0x10) | 2;
        // (It may write there.)
        let mut shape: [u8; 14] = get(object + 0x38);
        let bytes = call!(BYTES, *mut [u8; 14] => u32)(&mut shape);
        let mut desc = Description::default();
        desc[..14].copy_from_slice(&crate::seam::buffer(u64::from(bytes), 0));
        commit(object, [heap, 0, 0, 1, 1], 0, &desc, u32::MAX, std::ptr::null())
    }
}

/// A texture of the kind whose size is only now known, in memory it has.
unsafe fn sized_late(object: usize, given: usize, bind: u16) {
    const DESCRIBE: usize = 0xC4_B010;
    const MEASURE: usize = 0xAB_FAD0;
    const LAYOUT: u32 = 6;
    // SAFETY: as in `create`.
    unsafe {
        let mut desc = Description::default();
        call!(DESCRIBE, *mut Description, usize, u32, u8 => u64)(&mut desc, object + 0x38, bind.into(), 1);
        let mut needs = [0u64; 2];
        call!(MEASURE, *mut [u64; 2], *mut Description => u64)(&mut needs, &mut desc);
        let mut address: u64 = get(object + 0x18);
        if address == 0 {
            put(object + 0xC, (get::<u32>(object + 0xC) & 0xF000 | 0x400) as u16);
            if given != 0 {
                address = get(given + 0x10);
                put(object + 0x18, address);
                let size = match get::<u64>(given + 0x18) {
                    0 => needs[0],
                    size => size,
                };
                put(object + 8, (size >> 10) as u32);
            }
        }
        // (The engine goes on whether it was made or not.)
        place(object, address, &desc, LAYOUT, std::ptr::null());
    }
}

/// Memory alone, for a texture without a number that the CPU fills: whether
/// this is one.
unsafe fn bytes_alone(object: usize, given: usize, bind: u16) -> bool {
    const TEXTURES: usize = 0xA94_3AB8;
    const DESCRIBE: usize = 0x4EC_C940;
    const MEASURE: usize = 0x51F_BDD0;
    const FILL: usize = 0x16F_7100;
    // SAFETY: as in `create`.
    unsafe {
        let numbered = get::<u16>(object + 0x12).wrapping_sub(1) < get(engine(TEXTURES));
        if numbered || bind & WRITTEN_BY_CPU == 0 || given == 0 || get::<u16>(object + 0x10) & 0x18 != 0 {
            return false;
        }
        let (bytes, mut at): (u64, u64) = (get(given), get(given + 0x10));
        if at == 0 && bytes == 0 {
            return false;
        }
        if at == 0 {
            let mut desc = Description::default();
            call!(DESCRIBE, *mut Description, usize, u32, u8 => u64)(&mut desc, object + 0x38, bind.into(), 1);
            let mut needs = [0u64; 2];
            call!(MEASURE, *mut [u64; 2], *mut Description => u64)(&mut needs, &mut desc);
            at = memory(object, needs[0], needs[1]);
            call!(FILL, u64, u64, usize, *mut Description => u64)(at, bytes, object + 0x38, &mut desc);
            owns(object);
        }
        put(object + 0x18, at);
        put(object + 0x20, 0u64);
        true
    }
}

/// What a target is cleared to, as its layouts' record has it behind them.
unsafe fn cleared(object: usize, bind: u16) -> Option<[u32; 5]> {
    const RECORDS: usize = 0xA94_3AC0;
    if bind & (TARGET | DEPTH) == 0 {
        return None;
    }
    // SAFETY: as in `create`.
    unsafe {
        let record: usize = get((get::<usize>(engine(RECORDS)) + 8 * usize::from(get::<u16>(object + 0x12))).wrapping_sub(8));
        let [a, b, c, d]: [u32; 4] = get(record + 0x84 + 0x60 * usize::from(get::<u16>(record + 0x80)));
        let format = u32::from(get::<u8>(object + 0x3F));
        Some(if bind & TARGET != 0 { [format, a, b, c, d] } else { [format, a, b & 0xFF, 0, 0] })
    }
}

/// Whether an attribute says that the queues share the texture.
unsafe fn shared(object: usize) -> bool {
    // SAFETY: the engine's chain: the kind in three bits of a node's first
    // word, above them the next.
    unsafe {
        if get::<u8>(object + 0x10) & OWNS != 0 {
            return false;
        }
        let mut node: usize = get(object + 0x30);
        while node != 0 {
            let word: usize = get(node);
            if word & 7 == 2 {
                return get::<u8>(node + 0x11) != 0xFF;
            }
            node = word & !7;
        }
        false
    }
}

/// A texture as most are.
unsafe fn usual(object: usize, given: usize, bind: u16) -> bool {
    const DESCRIBE: usize = 0xC4_B030;
    const LAYOUT: usize = 0x1F7_5BA0;
    const MEASURE: usize = 0xAB_FAD0;
    const RESERVE: usize = 0x5F3_FCC0;
    const FILL: usize = 0x16F_70F0;
    const FREE: usize = 0x10_86B0;
    // SAFETY: as in `create`.
    unsafe {
        let shared = u32::from(shared(object));
        let mut desc = Description::default();
        call!(DESCRIBE, *mut Description, usize, u32, u32, u8 => u64)(&mut desc, object + 0x38, shared, bind.into(), 0);
        let clear = cleared(object, bind);
        let clear = clear.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
        let layout = if given == 0 && bind == WRITTEN_BY_CPU { 0 } else { call!(LAYOUT, u32, u32 => u32)(bind.into(), shared) };
        if get::<u8>(object + 0x44) & 8 != 0 {
            return commit(object, [1, 0, 0, 1, 1], 8, &desc, layout, clear);
        }
        let mut needs = [0u64; 2];
        let mut at = if given == 0 { 0 } else { get::<u64>(given + 0x10) };
        call!(MEASURE, *mut [u64; 2], *mut Description => u64)(&mut needs, &mut desc);
        if at == 0 && bind & DEPTH != 0 && get::<u8>(object + 0x45) & 4 != 0 {
            at = call!(RESERVE, usize, u64, u32, u32, u32 => u64)(0, needs[0], 0x2000_3000, 0x283, 0x2004);
        }
        if at == 0 {
            at = memory(object, needs[0], needs[1]);
            if at == 0 {
                return false;
            }
            let bytes = if given == 0 { 0 } else { get::<u64>(given) };
            if bytes != 0 {
                call!(FILL, u64, u64, usize, *mut Description => u64)(at, bytes, object + 0x38, &mut desc);
            }
            owns(object);
        }
        if place(object, crate::frameviews::on_card(at), &desc, layout, clear) {
            return true;
        }
        let of: u16 = get(object + 0x10);
        if of & u16::from(OWNS) != 0 {
            call!(FREE, u32, u64 => u64)(u32::from(of & 3), at);
        }
        false
    }
}

/// In place of the engine's: whether the texture has what it asked for.
pub(crate) extern "system" fn create(object: usize, given: usize) -> u64 {
    const FINISHED: usize = 0x48_D940;
    // SAFETY: called as the engine calls its function, with its texture and
    // what is given with it; the engine's functions and globals.
    unsafe {
        let bind: u16 = get(object + 0xE);
        let mut address = 0u64;
        if given != 0 && get::<u64>(given + 0x18) != 0 && get::<u8>(object + 0x10) & 0x10 != 0 {
            address = get(given + 0x10);
        }
        put(object + 0x18, address);
        if given != 0 && get::<u32>(given + 0x20) != 0 {
            put(object + 0x20, get::<u64>(given + 0x10));
            call!(FINISHED, usize, u16 => u64)(object, 0x116);
            return 1;
        }
        let heap = get::<u16>(object + 0x10) >> 3 & 3;
        let made = if (bind == STAGING || bind & STAGING_BIT != 0) && matches!(heap, 1 | 2) {
            staging(object)
        } else if get::<u8>(object + 0x44) & 0x10 != 0 {
            sized_late(object, given, bind);
            true
        } else {
            bytes_alone(object, given, bind) || usual(object, given, bind)
        };
        u64::from(made)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::enginetest::{Dice, World, image, same, say};
    use crate::seam::tests::instead;
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    /// What the functions called give back.
    static GIVES: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
    fn gives(i: usize) -> u64 {
        GIVES[i].load(Relaxed)
    }
    const WORDS: usize = 18;

    unsafe fn words(at: *const u32, n: usize) -> Vec<u64> {
        // SAFETY: as many as the caller says, or none.
        if at.is_null() { vec![u64::MAX] } else { (0..n).map(|i| u64::from(unsafe { at.add(i).read_unaligned() })).collect() }
    }
    /// Fills a description with what depends on all that was asked.
    unsafe fn describe(which: usize, desc: *mut u32, shape: usize, more: [u64; 3]) {
        // SAFETY: room for a description, and a shape.
        unsafe {
            let shape: [u8; 14] = get(shape);
            let mut all = vec![which as u64];
            all.extend(shape.map(u64::from));
            all.extend(more);
            let seed = all.iter().fold(7u64, |h, &w| h.wrapping_mul(0x100_0193) ^ w);
            (0..WORDS).for_each(|i| desc.add(i).write(seed.rotate_left(i as u32) as u32));
            say(which, all);
        }
    }
    extern "system" fn described(desc: *mut u32, shape: usize, bind: u32, tiled: u8) -> u64 {
        unsafe { describe(1, desc, shape, [bind.into(), tiled.into(), 0]) };
        0
    }
    extern "system" fn described_late(desc: *mut u32, shape: usize, bind: u32, tiled: u8) -> u64 {
        unsafe { describe(2, desc, shape, [bind.into(), tiled.into(), 0]) };
        0
    }
    extern "system" fn described_shared(desc: *mut u32, shape: usize, shared: u32, bind: u32, last: u8) -> u64 {
        // (A byte, behind which the engine leaves what was there.)
        unsafe { describe(3, desc, shape, [u64::from(shared as u8), bind.into(), last.into()]) };
        0
    }
    /// The measure completes the description, as the engine's does.
    extern "system" fn measured<const WHICH: usize>(needs: *mut [u64; 2], desc: *mut u32) -> u64 {
        unsafe {
            say(WHICH, words(desc, WORDS));
            desc.add(2).write(0x1000);
            *needs = [gives(0), gives(1)];
        }
        0
    }
    extern "system" fn allocated(heap: u32, kind: u32, size: u64, alignment: u64) -> u64 {
        // (Bytes, as the engine's reads them.)
        say(6, vec![u64::from(heap as u8), u64::from(kind as u8), size, alignment]);
        gives(2)
    }
    extern "system" fn filled<const WHICH: usize>(at: u64, bytes: u64, shape: usize, desc: *const u32) -> u64 {
        say(WHICH, [vec![at, bytes, shape as u64], unsafe { words(desc, WORDS) }].concat());
        0
    }
    extern "system" fn layout(bind: u32, shared: u32) -> u32 {
        say(9, vec![bind.into(), u64::from(shared as u8)]);
        bind ^ 0x77
    }
    extern "system" fn reserved(at: usize, size: u64, kind: u32, protect: u32, partition: u32) -> u64 {
        say(10, vec![at as u64, size, kind.into(), protect.into(), partition.into()]);
        gives(3)
    }
    extern "system" fn freed(kind: u32, at: u64) -> u64 {
        say(11, vec![u64::from(kind as u8), at]);
        0
    }
    extern "system" fn finished(texture: usize, what: u32) -> u64 {
        say(12, vec![texture as u64, u64::from(what as u16)]);
        0
    }
    extern "system" fn bytes(shape: *const [u8; 14]) -> u32 {
        say(13, unsafe { get::<[u8; 14]>(shape as usize) }.map(u64::from).to_vec());
        0x1234
    }
    extern "system" fn checks(hr: i32) -> u64 {
        say(14, vec![hr as u64]);
        0
    }
    /// What is cleared to: a depth's has five bytes that count.
    unsafe fn clears(clear: *const u32) -> Vec<u64> {
        unsafe {
            let mut all = words(clear, 5);
            if all.len() == 5 && DEPTHS.load(Relaxed) != 0 {
                (all[2], all[3], all[4]) = (all[2] & 0xFF, 0, 0);
            }
            all
        }
    }
    static DEPTHS: AtomicU64 = AtomicU64::new(0);
    #[allow(clippy::too_many_arguments)]
    extern "system" fn placed(_: usize, at: u64, desc: *const u32, layout: u32, clear: *const u32, iid: usize, out: *mut u64) -> i32 {
        unsafe {
            say(15, [vec![at, layout.into(), iid as u64], words(desc, 14), clears(clear)].concat());
            *out = 0x6666;
        }
        gives(4) as i32
    }
    #[allow(clippy::too_many_arguments)]
    extern "system" fn committed(
        _: usize, heap: *const u32, flags: u32, desc: *const u32, layout: u32, clear: *const u32, session: u64, n: u32, casts: u64, iid: usize, out: *mut u64,
    ) -> i32 {
        unsafe {
            // (A buffer's description is written whole by neither but for padding.)
            let mut desc = words(desc, 14);
            if flags == 0 {
                (desc[1], desc[13]) = (0, 0);
            }
            say(16, [vec![flags.into(), layout.into(), session, n.into(), casts, iid as u64], words(heap, 5), desc, clears(clear)].concat());
            *out = 0x7777;
        }
        gives(4) as i32
    }

    #[test]
    #[ignore = "needs the title's program (LARP_TEST_IMAGE)"]
    fn textures_are_created_as_the_engines() {
        let Some(()) = image() else { return };
        let (mut w, mut dice) = (World::new(), Dice(20));
        // SAFETY: the engine's function and ours with objects made as they need them.
        unsafe {
            let old = [
                instead(0x4EC_C940, described as *const ()),
                instead(0xC4_B010, described_late as *const ()),
                instead(0xC4_B030, described_shared as *const ()),
                instead(0x51F_BDD0, measured::<4> as *const ()),
                instead(0xAB_FAD0, measured::<5> as *const ()),
                instead(0x247_4690, allocated as *const ()),
                instead(0x16F_7100, filled::<7> as *const ()),
                instead(0x16F_70F0, filled::<8> as *const ()),
                instead(0x1F7_5BA0, layout as *const ()),
                instead(0x5F3_FCC0, reserved as *const ()),
                instead(0x10_86B0, freed as *const ()),
                instead(0x48_D940, finished as *const ()),
                instead(0x583_7EC0, bytes as *const ()),
                instead(0x4E9_B660, checks as *const ()),
            ];
            let mut seen = [0u32; 17];
            let mut refused = 0;
            for case in 0..60_000 {
                w.clear();
                let (device, methods, texture, given) = (w.make(8), w.make(0x500), w.make(0x48), w.make(0x28));
                put(device, methods);
                put(methods + 0x428, placed as *const () as usize);
                put(methods + 0x3F8, committed as *const () as usize);
                put(engine(PLACES), device);
                put(engine(COMMITS), device);
                // Four textures have a number, and records of their layouts.
                let records = w.make(8 * 4);
                for i in 0..4 {
                    let record = w.make(0x84 + 0x60 * 3 + 16);
                    put(records + 8 * i, record);
                    put(record + 0x80, dice.roll(4) as u16);
                    (0..76).for_each(|k| put(record + 0x84 + 4 * k, dice.roll(u32::MAX)));
                }
                put(engine(0xA94_3AC0), records);
                put(engine(0xA94_3AB8), 4u16);
                put(engine(0x9E1_DAC0), if dice.roll(2) == 0 { [0x8000u64, 0x8000, 0x60_0000_0000] } else { [0; 3] });
                let bind = [8u16, 8, 0x28, 0x20, 0x40, 0x48, 0x80, 0x100, 0x200, 0x88][dice.roll(10) as usize];
                let late = dice.roll(6) == 0;
                // (Without a number only where no record is read for it.)
                let number = if bind & (TARGET | DEPTH) == 0 && dice.roll(2) == 0 { [0, 9][dice.roll(2) as usize] } else { 1 + dice.roll(4) as u16 };
                put(texture + 8, dice.roll(u32::MAX));
                put(texture + 0xC, dice.roll(u32::MAX) as u16);
                put(texture + 0xE, bind);
                put(texture + 0x10, dice.roll(0x20) as u16 | (dice.roll(8) as u16) << 7);
                put(texture + 0x12, number);
                put(texture + 0x18, 0x5555u64);
                (0..14).for_each(|i| put(texture + 0x38 + i, dice.roll(256) as u8));
                put(texture + 0x44, u8::from(dice.roll(5) == 0) << 3 | u8::from(late) << 4);
                put(texture + 0x45, dice.roll(8) as u8);
                // A chain of none to three attributes.
                let mut next = 0;
                for _ in 0..dice.roll(4) {
                    let node = w.make(0x18);
                    put(node, next | [1usize, 2, 3][dice.roll(3) as usize]);
                    put(node + 0x11, [0xFFu8, 0, 3][dice.roll(3) as usize]);
                    next = node;
                }
                put(texture + 0x30, next);
                let mut some = |one_in: u32, value: u64| if dice.roll(one_in) == 0 { value } else { 0 };
                put(given, some(2, 0x1111));
                put(given + 0x10, some(2, 0x9000));
                put(given + 0x18, some(2, 0x1_2345));
                put(given + 0x20, some(8, 1) as u32);
                // (The engine stops at one sized late that is given nothing.)
                let given = if !late && dice.roll(3) == 0 { 0 } else { given };
                GIVES[0].store(0x1_0000 + u64::from(dice.roll(1 << 20)), Relaxed);
                GIVES[1].store([0x1000, 0x1_0000][dice.roll(2) as usize], Relaxed);
                GIVES[2].store(if dice.roll(10) == 0 { 0 } else { 0xA000 }, Relaxed);
                GIVES[3].store(if dice.roll(2) == 0 { 0 } else { 0xB000 }, Relaxed);
                // (A failure of the late kind stops the engine.)
                GIVES[4].store(if !late && dice.roll(10) == 0 { 0x8007_000E } else { 0 }, Relaxed);
                DEPTHS.store(u64::from(bind & TARGET == 0), Relaxed);
                let f: extern "system" fn(usize, usize) -> u64 = std::mem::transmute(engine(0x193_DE10));
                let mut made = [0; 2];
                let [a, b] = &mut made;
                let calls = same(&mut w, &(case, bind, late, given != 0), || *a = f(texture, given) & 0xFF, || *b = create(texture, given));
                assert_eq!(made[0], made[1], "{case}");
                refused += u32::from(made[0] == 0);
                calls.iter().for_each(|c| seen[c.0] += 1);
            }
            old.into_iter().for_each(|(at, code)| put(engine(at), code));
            assert!(seen[1..].iter().all(|&n| n > 100), "every way is gone: {seen:?}");
            println!("textures created: 60,000, refused {refused}, by function called {:?}, all the same", &seen[1..]);
        }
    }
}
