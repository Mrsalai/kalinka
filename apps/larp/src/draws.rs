//! The engine's draws at its platform layer, replaced
//! (`LARP_NATIVE_GRAPHICS=1`): `00274750(context, indices, first, base)` and
//! `0248CE00` with instances too, `000BFA70(context, vertices, instances,
//! first)`, the mesh dispatch `0555E640(context,
//! groups)`, and the six with their arguments in card memory.
//!
//! Each prepares in the same way ([`prepare`]): the engine's own hook, then
//! the draw state (`00032520`) or only the bindings (`00032130`), by what
//! changed. Then it is one call of the list. Without a pipeline bound
//! (+0x32148 of the context) nothing is drawn.
//!
//! `LARP_NATIVE_GRAPHICS=packet`: what changed and what is drawn go to the list
//! as one thing ([`Packet`]).

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

use larp_hle::native::graphics::{Draw, Packet};

use crate::compute::{SEND_BARRIERS, arguments_at, arguments_of, collect, engine, execute, get, list_of, method, put};

const STATE: usize = 0x3_2520;
const BINDINGS: usize = 0x3_2130;
/// Whether each draw is given to the list whole.
static PACKETS: AtomicBool = AtomicBool::new(false);
/// Signatures of one indexed draw, one draw and one mesh dispatch.
const DRAWS: [usize; 3] = [0x75E_75D8, 0x75E_75E0, 0x75E_75F8];

/// Before a draw of `context`. Its open list, with what is to be given to it
/// with the draw if it takes packets; none without a pipeline. `late`: as the
/// engine's mesh dispatch, which asks for the list last of all. Where none was
/// open its draw state opens one, which marks all as changed again, behind the
/// bits this has taken. (With packets the list comes first in any case.)
unsafe fn prepare(context: usize, late: bool) -> Option<(usize, Option<Packet>)> {
    // SAFETY: the context of this thread; the engine's functions with their
    // arguments.
    unsafe {
        let packets = PACKETS.load(Relaxed);
        let mut list = if late && !packets { 0 } else { list_of(context) };
        let mut packet = (packets && Packet::taken_by(list)).then(Packet::draw);
        let bits = collect(context, 0);
        let now = get::<u64>(context + 0x1_2520);
        const BOTH: u64 = 0x70_0000_F0FF;
        if now != 0 {
            let more = get::<u64>(context + 0x20);
            put(context + 0x20, 0u64);
            put(context + 0x1_2528, get::<u64>(context + 0x1_2528) | more);
            put(context + 0x1_2520, 0u64);
            let all = now & !BOTH != 0;
            if let Some(packet) = &mut packet {
                crate::drawstate::flush_packet(context, list, all, now | more, packet);
            } else {
                let flush: extern "system" fn(usize, u64) = std::mem::transmute(engine(if all { STATE } else { BINDINGS }));
                flush(context, now | more);
            }
        }
        if bits & BOTH != 0 {
            put(context + 0x1_2528, get::<u64>(context + 0x1_2528) | BOTH);
        }
        put(context + 0x1_21A4, 1u8);
        let barriers: extern "system" fn(usize) -> u64 = std::mem::transmute(engine(SEND_BARRIERS));
        barriers(context + 0x1_2780);
        if get::<u64>(context + 0x3_2148) != 0 {
            if list == 0 {
                list = list_of(context);
            }
            return Some((list, packet));
        }
        // (The context counts it as stated.)
        if let Some(packet) = packet {
            packet.record_state(list);
        }
        None
    }
}

/// Runs `draw` on `list`: with `packet` if there is one, else by `call`.
fn run(list: usize, packet: Option<Packet>, draw: Draw, call: impl FnOnce()) {
    match packet {
        Some(packet) => packet.record_draw(list, draw),
        None => call(),
    }
}

extern "system" fn indexed(context: usize, indices: u32, first: u32, base: i32) {
    instanced(context, indices, 1, first, base);
}

extern "system" fn instanced(context: usize, indices: u32, instances: u32, first: u32, base: i32) {
    // SAFETY: called as the engine calls its function.
    unsafe {
        if let Some((list, packet)) = prepare(context, false) {
            run(list, packet, Draw::Indexed { indices, instances, first, base }, || {
                method!(list, 0x68, u32, u32, u32, i32, u32)(list, indices, instances, first, base, 0);
            });
        }
    }
}

/// Fans and quads, which D3D12 has not, are drawn as triangles with an index
/// buffer of the engine's made for them.
extern "system" fn vertices(context: usize, count: u32, instances: u32, first: u32) {
    const FAN: usize = 0x75E_77D0;
    const QUADS: usize = 0x75E_77C8;
    const INDICES: usize = 0x1_2638;
    // SAFETY: as above.
    unsafe {
        let (buffer, indices) = match get::<u8>(context + 0x1_237D) {
            6 => (FAN, count.wrapping_mul(3).wrapping_sub(6)),
            0x13 => (QUADS, count.wrapping_mul(6) / 4),
            _ => {
                if let Some((list, packet)) = prepare(context, false) {
                    run(list, packet, Draw::Vertices { count, instances, first }, || {
                        method!(list, 0x60, u32, u32, u32, u32)(list, count, instances, first, 0);
                    });
                }
                return;
            }
        };
        // (Bit 24 of what changed, at +0x12520.)
        let bind = |b: usize| {
            put(context + INDICES, b);
            put(context + 0x1_2523, get::<u8>(context + 0x1_2523) | 1);
        };
        let before = get::<usize>(context + INDICES);
        let buffer = get::<usize>(engine(buffer));
        if before != buffer {
            bind(buffer);
        }
        if let Some((list, packet)) = prepare(context, false) {
            run(list, packet, Draw::Indexed { indices, instances, first: 0, base: first as i32 }, || {
                method!(list, 0x68, u32, u32, u32, u32, u32)(list, indices, instances, 0, first, 0);
            });
        }
        if get::<usize>(context + INDICES) != before {
            bind(before);
        }
    }
}

extern "system" fn mesh(context: usize, groups: u32) {
    // SAFETY: as above.
    unsafe {
        if let Some((list, packet)) = prepare(context, true) {
            run(list, packet, Draw::Mesh(groups), || {
                method!(list, 0x408, u32, u32, u32)(list, groups, 1, 1);
            });
        }
    }
}

/// Arguments at `offset` of a buffer object.
extern "system" fn indirect<const KIND: usize>(context: usize, buffer: usize, offset: u32) {
    // SAFETY: as above, and the buffer object passed.
    unsafe {
        if let Some((list, packet)) = prepare(context, false) {
            let (resource, offset) = arguments_of(buffer, offset);
            let signature = get::<usize>(engine(DRAWS[KIND]));
            run(list, packet, Draw::Record { signature, resource, offset }, || {
                execute(list, DRAWS[KIND], resource, offset);
            });
        }
    }
}

/// Arguments at an address of the frame's memory.
extern "system" fn indirect_at<const KIND: usize>(context: usize, address: u64) {
    // SAFETY: as above.
    unsafe {
        if let Some((list, packet)) = prepare(context, false) {
            let (resource, offset) = arguments_at(address);
            let signature = get::<usize>(engine(DRAWS[KIND]));
            run(list, packet, Draw::Record { signature, resource, offset }, || {
                execute(list, DRAWS[KIND], resource, offset);
            });
        }
    }
}

/// First pushes of the functions: r15, r14, r13, r12; r15, r14, r12, rsi,
/// rdi; and r14, rsi, rdi, rbx with the frame's allocation.
const FOUR: &[u8] = &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54];
const FIVE: &[u8] = &[0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57];
const MESH: &[u8] = &[0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x28];

/// Replaces them in the image at `base`, the build `crate::graphics` knows.
/// Call before the title runs.
pub fn install(base: usize, packets: bool) {
    PACKETS.store(packets, Relaxed);
    if packets {
        tracing::info!("native graphics: each draw is given to the list as one packet");
    }
    static ORIGINAL: [AtomicUsize; 10] = [const { AtomicUsize::new(0) }; 10];
    let hooks: [(usize, &'static [u8], usize); 10] = [
        (0xB_FA70, FOUR, vertices as *const () as usize),
        (0x27_4750, FOUR, indexed as *const () as usize),
        (0x248_CE00, FOUR, instanced as *const () as usize),
        (0x555_E640, MESH, mesh as *const () as usize),
        (0x248_D000, FOUR, indirect::<0> as *const () as usize),
        (0x248_D350, FOUR, indirect::<1> as *const () as usize),
        (0x4E3_3E10, FOUR, indirect::<2> as *const () as usize),
        (0x248_D1B0, FIVE, indirect_at::<0> as *const () as usize),
        (0x248_D500, FIVE, indirect_at::<1> as *const () as usize),
        (0x555_E800, FIVE, indirect_at::<2> as *const () as usize),
    ];
    replace(base, hooks.into_iter().zip(&ORIGINAL));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::enginetest::{BASE, Dice, World, bindings, frame_memory, hook, image, same, some_bits, textures, view};

    #[test]
    #[ignore = "needs the title's program (LARP_TEST_IMAGE)"]
    fn draws_are_the_engines() {
        let Some(()) = image() else { return };
        let (mut w, mut dice) = (World::new(), Dice(9));
        let mut seen = [0usize; 6];
        for case in 0..50_000 {
            w.clear();
            // SAFETY: the engine's functions and ours with objects made as they need them.
            unsafe {
                w.begin(&mut dice);
                let all = textures(&mut w, &mut dice, 4);
                frame_memory(&mut w);
                let c = w.context();
                let n = dice.roll(3);
                put(c + crate::copies::COUNT, n);
                for i in 0..n as usize {
                    let v = view(&mut w, &mut dice, &all);
                    put(c + crate::copies::COLOURS + 8 * i, v);
                }
                let (given, host, program) = (w.make(0x40), w.make(0x40), w.make(0x100));
                put(given + 0x1D, 0x80u8);
                put(given + 0x38, if dice.roll(8) == 0 { 0 } else { host });
                put(c + 0x1_2330, given);
                put(c + 0x1_23B0, if dice.roll(2) == 0 { given } else { 0x1000 });
                put(c + 0x3_2148, if dice.roll(8) == 0 { 0 } else { host });
                put(c + 0x1_2328, program);
                bindings(&mut w, &mut dice, &crate::graphics::GRAPHICS, program);
                let format = w.make(0x80);
                put(engine(0x75A_58C0) + 0x10, format);
                put(c + 0x1_2338, [0f32, 0., 640., 360., 0., 1.]);
                put(c + 0x1_2350, [0u32, 0, 640, 360]);
                put(c + 0x1_2360, u64::MAX);
                // Index buffers: the title's, and those made for fans and quads.
                let buffers: [usize; 3] = std::array::from_fn(|i| {
                    let b = w.make(0x48);
                    put(b + 8, 0x100u32 << i);
                    put(b + 0xC, 2u16);
                    put(b + 0x38, 0x1000_0000u64 * (i as u64 + 1));
                    b
                });
                put(c + 0x1_2638, if dice.roll(4) == 0 { 0 } else { buffers[dice.roll(3) as usize] });
                put(engine(0x75E_77D0), buffers[1]);
                put(engine(0x75E_77C8), buffers[2]);
                put(c + 0x1_237D, [4u8, 6, 0x13, 1][dice.roll(4) as usize]);
                let bound = [0, 1, 4, 5, 12, 36, 37, 38];
                let state = [16, 20, 22, 24, 25, 26, 27, 30, 40];
                let mut bits = if dice.roll(4) == 0 { 0 } else { some_bits(&mut dice, &bound) };
                if dice.roll(2) == 0 {
                    bits |= some_bits(&mut dice, &state);
                }
                put(c + 0x1_2520, bits);
                put(c + 0x1_2528, some_bits(&mut dice, &[0, 17, 36]));
                put(c + 0x20, if dice.roll(2) == 0 { 0 } else { some_bits(&mut dice, &[0, 5, 25, 36, 38]) });
                hook(&mut w, &mut dice);
                if dice.roll(4) == 0 {
                    put(c + 0x1_27C8, 0usize);
                }
                let buffer = w.make(0x40);
                put(buffer + 0x10, [0x40u16, 0x2000, 1][dice.roll(3) as usize]);
                put(buffer + 0x14, 0x300u32);
                put(buffer + 0x20, 0x9900_0000usize);
                for (i, at) in DRAWS.into_iter().enumerate() {
                    put(engine(at), 0x5151 + i);
                }
                put(engine(0x75D_F140), 0x70_0000_0000u64);
                let (count, first) = (4 * (1 + dice.roll(100)), dice.roll(1000));
                macro_rules! both {
                    ($at:expr, $ours:path, $(($a:expr, $t:ty)),*) => {{
                        let f: extern "system" fn(usize $(, $t)*) = std::mem::transmute(BASE + $at);
                        same(&mut w, &(case, stringify!($at)), || f(c $(, $a)*), || $ours(c $(, $a)*))
                    }};
                }
                let at = 0x70_0000_4000u64;
                let calls = match case % 10 {
                    0 => both!(0x27_4750, indexed, (count, u32), (first, u32), (-3, i32)),
                    1 => both!(0x248_CE00, instanced, (count, u32), (5, u32), (first, u32), (-3, i32)),
                    2 | 3 => both!(0xB_FA70, vertices, (count, u32), (2, u32), (first, u32)),
                    4 => both!(0x555_E640, mesh, (count, u32)),
                    5 => both!(0x248_D000, indirect::<0>, (buffer, usize), (first, u32)),
                    6 => both!(0x248_D350, indirect::<1>, (buffer, usize), (first, u32)),
                    7 => both!(0x4E3_3E10, indirect::<2>, (buffer, usize), (first, u32)),
                    8 => both!(0x248_D1B0, indirect_at::<0>, (at, u64)),
                    _ if case % 20 == 9 => both!(0x248_D500, indirect_at::<1>, (at, u64)),
                    _ => both!(0x555_E800, indirect_at::<2>, (at, u64)),
                };
                for (i, at) in [0x60, 0x68, 0x408, 0x1E8, 0x190, 0x120].into_iter().enumerate() {
                    seen[i] += calls.iter().filter(|c| c.0 == at).count();
                }
            }
        }
        assert!(seen.iter().all(|&n| n > 1000), "{seen:?}");
        println!("draws: of vertices, indexed, mesh, by a record, targets, tables {seen:?}, all the same");
    }
}

/// Functions by offset and first bytes, with ours and where the old one's
/// start goes.
pub(crate) fn replace(
    base: usize,
    hooks: impl Iterator<Item = ((usize, &'static [u8], usize), &'static AtomicUsize)>,
) {
    for ((at, entry, hook), original) in hooks {
        // SAFETY: offsets of this exact image, whose bytes are compared
        // first; no title code runs yet.
        match unsafe { larp_loader::detour(base + at, entry, &[], hook, original) } {
            Ok(()) => tracing::info!("native graphics: title+{at:#x} is replaced"),
            Err(e) => tracing::error!("native graphics: title+{at:#x} not replaced: {e}"),
        }
    }
}
