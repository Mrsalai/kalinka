//! The engine's draw state `00032520(context, dirty bits)`, replaced
//! (`LARP_NATIVE_GRAPHICS=1`): topology, shading rate, pipeline, index and
//! vertex buffers, stencil, sample mask, blend factor, render targets
//! (`crate::targets`), depth bounds, scissor and viewport, then the bindings
//! (`crate::graphics`).
//!
//! `=check`: ours runs first and only says what it would call, the context
//! is put back, the engine's runs, and both the calls and the fields both
//! leave in the context are compared.

use std::sync::atomic::{AtomicU8, AtomicU64, AtomicUsize, Ordering::Acquire, Ordering::Relaxed};

use larp_hle::listcalls::Call;

use crate::compute::{SEND_BARRIERS, engine, get, list_of, method, put};
use crate::targets;

const STATE: usize = 0x3_2520;
const BINDINGS: usize = 0x3_2130;
const ENTRY: [u8; 8] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54];
/// `find(key, whether to wait)`: the pipeline of a state.
const FIND: usize = 0xB5_A5D0;
/// The depth targets' formats, by the number at +0x1236E of the context.
const FORMATS: usize = 0x75A_58C0;
/// Shifts and masks of a shading rate's two combiners, and whole depth bounds.
const RATE_SHIFTS: usize = 0x615_A8B0;
const RATE_MASKS: usize = 0x615_9F10;
const WHOLE: usize = 0x615_9BC0;

const BOTH: u64 = 0x70_0000_F0FF;

static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static WAY: AtomicU8 = AtomicU8::new(0);

/// The list's methods, called, or only noted.
pub(crate) struct Out {
    pub(crate) list: usize,
    pub(crate) noted: Option<Vec<Call>>,
}

impl Out {
    /// Method `at` with one value of up to 64 bits.
    unsafe fn value(&mut self, at: usize, name: &'static str, value: u64) {
        match &mut self.noted {
            Some(n) => n.push(Call::Other(name, vec![value])),
            // SAFETY: the list's method with its argument.
            None => _ = unsafe { method!(self.list, at, u64)(self.list, value) },
        }
    }
    /// Method `at` with nothing the layer acts on: not noted.
    pub(crate) unsafe fn hint(&mut self, at: usize, a: u64, b: usize) {
        if self.noted.is_none() {
            // SAFETY: as above; a method of fewer arguments leaves the last.
            unsafe { method!(self.list, at, u64, usize)(self.list, a, b) };
        }
    }
    /// Method `at(count, items)`, or with `first` before them.
    pub(crate) unsafe fn items<T: Copy>(&mut self, at: usize, name: &'static str, first: Option<u32>, items: &[T]) {
        // SAFETY: plain data; the list's method copies it.
        unsafe {
            match (&mut self.noted, first) {
                (Some(n), _) => n.push(Call::Other(name, larp_hle::listcalls::words(items.as_ptr(), items.len()))),
                (None, None) => _ = method!(self.list, at, u32, *const T)(self.list, items.len() as u32, items.as_ptr()),
                (None, Some(f)) => _ = method!(self.list, at, u32, u32, *const T)(self.list, f, items.len() as u32, items.as_ptr()),
            }
        }
    }
    /// Method `at(item or null)`.
    unsafe fn item<T: Copy>(&mut self, at: usize, name: &'static str, item: Option<&T>) {
        let p = item.map_or(std::ptr::null(), std::ptr::from_ref);
        // SAFETY: as above.
        unsafe {
            match &mut self.noted {
                Some(n) => n.push(Call::Other(name, larp_hle::listcalls::words(p, usize::from(item.is_some())))),
                None => _ = method!(self.list, at, *const T)(self.list, p),
            }
        }
    }
    unsafe fn depth_bounds(&mut self, [from, to]: [f32; 2]) {
        match &mut self.noted {
            Some(n) => n.push(Call::Other("depth_bounds", vec![u64::from(from.to_bits()), u64::from(to.to_bits())])),
            // SAFETY: as above.
            None => _ = unsafe { method!(self.list, 0x230, f32, f32)(self.list, from, to) },
        }
    }
}

/// As the processor makes a number of a float: the least one where none fits.
fn whole(f: f32) -> i32 {
    if f >= -2_147_483_648.0 && f < 2_147_483_648.0 { f as i32 } else { i32::MIN }
}

/// The scissor `[x, y, width, height]` inside the viewport `[x, y, width,
/// height]`, as left, top, right, bottom.
fn scissor(s: [i32; 4], v: [f32; 4]) -> [i32; 4] {
    let edge = [s[0], s[1], s[0].wrapping_add(s[2]), s[1].wrapping_add(s[3])];
    std::array::from_fn(|i| {
        let (from, to) = (whole(v[i % 2]), whole(v[i % 2] + v[i % 2 + 2]));
        if from > edge[i] { from } else { edge[i].min(to) }
    })
}

fn shape(topology: u8) -> u8 {
    match topology {
        1 => 1,
        2 | 3 => 2,
        0x11 => 0x11,
        t if t < 0x20 => 4,
        _ => 0x20,
    }
}

/// The pipeline, if it changed: the bits that follow from it.
unsafe fn pipeline(context: usize, bits: u64, out: &mut Out) -> u64 {
    // SAFETY: the context of this thread, its program, and the engine's
    // function with its arguments.
    unsafe {
        let program = get::<usize>(context + 0x1_2328);
        let given = get::<usize>(context + 0x1_2330);
        let signature;
        let found = if given != 0 {
            if given == get::<usize>(context + 0x1_23B0) {
                return bits;
            }
            signature = get::<usize>(program + 0x80);
            put(context + 0x1_23B0, given);
            // Not ready yet, and the context waits for pipelines.
            let mut p = given;
            if get::<u8>(context + 0x1_26E2) == 1 {
                loop {
                    p = (*((context + 0x1_2330) as *const AtomicUsize)).load(Relaxed);
                    if (*((p + 0x1D) as *const AtomicU8)).load(Acquire) & 0x80 != 0 {
                        break;
                    }
                    std::hint::spin_loop();
                    if (*((context + 0x1_26E2) as *const AtomicU8)).load(Relaxed) == 0 {
                        p = get(context + 0x1_2330);
                        break;
                    }
                }
            }
            p
        } else {
            if bits & 0x80FD_0000 == 0 {
                return bits;
            }
            let mut key = [0u64; 4];
            let k = key.as_mut_ptr() as usize;
            put(k, program);
            put(k + 8, get::<u64>(context + 0x1_2320));
            put(k + 0x10, get::<u16>(context + 0x1_2378));
            put(k + 0x12, get::<u16>(context + 0x1_236E));
            put(k + 0x14, get::<u8>(context + 0x1_236C));
            put(k + 0x15, get::<u8>(context + 0x1_237A) & 0x7F);
            put(k + 0x16, shape(get(context + 0x1_237D)));
            put(k + 0x17, get::<[u8; 9]>(context + 0x1_2410));
            let find: extern "system" fn(usize, u8) -> usize = std::mem::transmute(engine(FIND));
            let p = find(k, get(context + 0x1_26E2));
            put(context + 0x1_23B0, p);
            signature = get::<usize>(get::<usize>(p + 8) + 0x80);
            p
        };
        let host = get::<usize>(found + 0x38);
        put(context + 0x3_2148, host);
        if host != 0 {
            // What the list keeps of its pipeline.
            if out.noted.is_none() {
                put(out.list + 0x544, get::<[u8; 32]>(host + 0x10));
            }
            out.value(0xC8, "set_pipeline", host as u64);
        }
        out.hint(0x110, signature as u64, 0);
        let mut bits = bits | BOTH | 0xF01;
        if get::<u64>(context + 0x1_2360) != u64::MAX {
            put(context + 0x1_23E0, u64::MAX);
            bits |= 0x20_0000;
        }
        let shader = get::<usize>(program + 0x10);
        let order = if shader == 0 { 0 } else { get::<u8>(shader + 0x55) >> 6 & 1 };
        if get::<u8>(context + 0x4_7A88) != order {
            out.hint(0x258, u64::from(order), 0);
            put(context + 0x4_7A88, order);
        }
        bits
    }
}

#[derive(Clone, Copy)]
#[repr(C)]
struct View {
    address: u64,
    bytes: u32,
    /// The format of indices, or the stride of vertices.
    kind: u32,
}

/// Address, elements and bytes an element of a buffer object.
unsafe fn buffer(b: usize) -> (u64, u32, u32) {
    // SAFETY: a buffer object of the engine's.
    unsafe { (get(b + 0x38), get(b + 8), u32::from(get::<u16>(b + 0xC)) & 0xFFF) }
}

/// All but the bindings, and the bits for those.
unsafe fn state(context: usize, bits: u64, out: &mut Out) -> u64 {
    // SAFETY: the context of this thread and its fields.
    unsafe {
        let topology = get::<u8>(context + 0x1_237D);
        if topology != get::<u8>(context + 0x1_23FD) {
            put(context + 0x1_23FD, topology);
            // (Triangle fans and quads are drawn as triangles, by indices.)
            out.value(0xA0, "topology", if matches!(topology, 6 | 0x13) { 4 } else { u64::from(topology) });
        }
        let rate = get::<u32>(context + 0x1_2380);
        if (rate ^ get::<u32>(context + 0x1_2400)) & 0xFF_FFFF != 0 {
            let (by, mask) = (get::<[u32; 2]>(engine(RATE_SHIFTS)), get::<[u32; 2]>(engine(RATE_MASKS)));
            let combiners: [u32; 2] = std::array::from_fn(|i| rate.checked_shr(by[i]).unwrap_or(0) & mask[i]);
            out.hint(0x3F0, u64::from(rate & 0xFF), combiners.as_ptr() as usize);
            put(context + 0x1_2400, rate);
        }
        let bits = pipeline(context, bits, out);
        if bits & 1 << 24 != 0 {
            let b = get::<usize>(context + 0x1_2638);
            let view = (b != 0).then(|| {
                let (address, count, each) = buffer(b);
                View { address, bytes: count.wrapping_mul(each), kind: if each == 4 { 0x2A } else { 0x39 } }
            });
            out.item(0x178, "index_buffer", view.as_ref());
        }
        if bits & 1 << 29 != 0 {
            let mut views = [View { address: 0, bytes: 0, kind: 0 }; 32];
            let mut n = 0;
            for i in 0..get::<u32>(context + 0x1_2530) as usize {
                let b = get::<usize>(context + 0x1_2420 + 8 * i);
                if b == 0 {
                    continue;
                }
                let [stride, from] = get::<[u32; 2]>(context + 0x1_2538 + 8 * i);
                let (address, count, each) = buffer(b);
                views[n] = View {
                    address: address.wrapping_add(u64::from(from)),
                    bytes: count.wrapping_mul(each).wrapping_sub(from),
                    kind: stride,
                };
                n += 1;
            }
            if n != 0 {
                out.items(0x180, "vertex_buffers", Some(0), &views[..n]);
            }
        }
        if bits & 1 << 25 != 0 {
            let reference = get::<u32>(context + 0x1_2368);
            put(context + 0x1_23E8, reference);
            out.value(0xC0, "stencil_ref", u64::from(reference));
        }
        let samples = get::<u64>(context + 0x1_2360);
        if bits & 1 << 21 != 0 && samples != get::<u64>(context + 0x1_23E0) {
            put(context + 0x1_23E0, samples);
            out.value(0x470, "quad_mask", samples);
        }
        if bits & 1 << 26 != 0 {
            let factor = get::<[f32; 4]>(context + 0x1_2310);
            out.item(0xB8, "blend_factor", Some(&factor));
            put(context + 0x1_2390, factor);
        }
        if bits & targets::CHANGED != 0 {
            targets::set(context, bits, out);
        }
        if bits & (1 << 30 | targets::CHANGED) != 0 {
            let format = get::<usize>(engine(FORMATS) + 8 * usize::from(get::<u16>(context + 0x1_236E)) + 0x10);
            let bounds: [f32; 2] = get(if get::<u32>(format + 0x44) != 0 { context + 0x1_2370 } else { engine(WHOLE) });
            if bits & targets::OTHERS != 0 || bounds != get::<[f32; 2]>(context + 0x1_23F0) {
                put(context + 0x1_23F0, bounds);
                out.depth_bounds(bounds);
            }
        }
        if bits & 0x1800_0000 != 0 {
            let s = get::<[i32; 4]>(context + 0x1_2350);
            out.items(0xB0, "scissors", None, &[scissor(s, get(context + 0x1_2338))]);
            put(context + 0x1_23D0, s);
        }
        if bits & 1 << 27 != 0 {
            let viewport = get::<[u32; 6]>(context + 0x1_2338);
            out.items(0xA8, "viewports", None, &[viewport]);
            put(context + 0x1_23B8, viewport);
        }
        bits
    }
}

extern "system" fn flush(context: usize, bits: u64) {
    // SAFETY: called as the engine calls its function.
    unsafe {
        let original: extern "system" fn(usize, u64) = std::mem::transmute(ORIGINAL.load(Acquire));
        if WAY.load(Relaxed) != 1 {
            compared(context, bits, original);
            return;
        }
        replaced(context, bits);
    }
}

unsafe fn replaced(context: usize, bits: u64) {
    // SAFETY: as in `flush`.
    unsafe {
        let mut out = Out { list: list_of(context), noted: None };
        let bits = state(context, bits, &mut out);
        let barriers: extern "system" fn(usize) -> u64 = std::mem::transmute(engine(SEND_BARRIERS));
        barriers(context + 0x1_2780);
        if bits & BOTH != 0 {
            let bindings: extern "system" fn(usize, u64) = std::mem::transmute(engine(BINDINGS));
            bindings(context, bits);
        }
    }
}

/// The fields of the context this function writes.
type Fields = ([u64; 34], u64, u8);
unsafe fn fields(context: usize) -> Fields {
    // SAFETY: fields of the context.
    unsafe { (get(context + 0x1_2310), get(context + 0x3_2148), get(context + 0x4_7A88)) }
}

unsafe fn compared(context: usize, bits: u64, original: extern "system" fn(usize, u64)) {
    static COUNTS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
    // SAFETY: as in `flush`; what is written is put back.
    unsafe {
        let before = fields(context);
        let mut out = Out { list: 0, noted: Some(Vec::new()) };
        state(context, bits, &mut out);
        let ours = fields(context);
        put(context + 0x1_2310, before.0);
        put(context + 0x3_2148, before.1);
        put(context + 0x4_7A88, before.2);
        larp_hle::listcalls::begin();
        original(context, bits);
        let mut made = larp_hle::listcalls::end();
        made.retain(|c| matches!(c, Call::Other(..)));
        let theirs = fields(context);
        let n = COUNTS[0].fetch_add(1, Relaxed) + 1;
        COUNTS[1].fetch_add(made.len() as u64, Relaxed);
        let planned = out.noted.unwrap_or_default();
        if (planned != made || ours != theirs) && COUNTS[2].fetch_add(1, Relaxed) < 12 {
            let at: Vec<_> = (0..34).filter(|&i| ours.0[i] != theirs.0[i]).map(|i| 0x1_2310 + 8 * i).collect();
            tracing::warn!("native draw state: differs, bits {bits:#x}: planned {planned:x?}, made {made:x?}, fields {at:x?}");
        }
        if n.is_power_of_two() || n.is_multiple_of(250_000) {
            tracing::info!(flushes = n, calls = COUNTS[1].load(Relaxed), differ = COUNTS[2].load(Relaxed), "native draw state: compared");
        }
    }
}

/// Replaces it in the image at `base`, the build `crate::graphics` knows:
/// for real or compared. Call before the title runs.
pub fn install(base: usize, way: u8) {
    WAY.store(way, Relaxed);
    // SAFETY: an offset of this exact image, whose bytes are compared first;
    // no title code runs yet.
    match unsafe { larp_loader::detour(base + STATE, &ENTRY, &[], flush as *const () as usize, &ORIGINAL) } {
        Ok(()) => tracing::info!("native graphics: title+{STATE:#x} is {}", if way == 1 { "replaced" } else { "compared" }),
        Err(e) => tracing::error!("native graphics: title+{STATE:#x} not replaced: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::enginetest::{BASE, Dice, World, image, same, textures, view};

    /// With the pipeline as it is: its lookup needs the title's own.
    #[test]
    #[ignore = "needs the title's program (LARP_TEST_IMAGE)"]
    fn targets_and_draw_state_are_the_engines() {
        let Some(()) = image() else { return };
        let (mut w, mut dice) = (World::new(), Dice(2));
        let mut seen = [0usize; 4];
        for case in 0..30_000 {
            w.clear();
            // SAFETY: the engine's function and ours with objects made as it needs them.
            unsafe {
                w.begin(&mut dice);
                let all = textures(&mut w, &mut dice, 6);
                let c = w.context();
                let n = dice.roll(5);
                put(c + crate::copies::COUNT, n);
                for i in 0..n as usize {
                    let v = view(&mut w, &mut dice, &all);
                    put(c + crate::copies::COLOURS + 8 * i, v);
                }
                if dice.roll(4) != 0 {
                    let v = view(&mut w, &mut dice, &all);
                    put(c + crate::copies::DEPTH, v);
                }
                put(c + 0x1_2688, dice.roll(2) as u8);
                // A pipeline given and bound already.
                put(c + 0x1_2330, 0x1000usize);
                put(c + 0x1_23B0, 0x1000usize);
                let program = w.make(0x100);
                put(c + 0x1_2328, program);
                let format = w.make(0x80);
                put(format + 0x44, dice.roll(2));
                put(c + 0x1_236E, 3u16);
                put(engine(FORMATS) + 8 * 3 + 0x10, format);
                put(c + 0x1_2370, [[0f32, 1.], [0.25, 0.5]][dice.roll(2) as usize]);
                put(c + 0x1_23F0, [[0f32, 1.], [0.25, 0.5], [f32::NAN, 1.]][dice.roll(3) as usize]);
                put(c + 0x1_237D, [4u8, 6, 0x13, 1][dice.roll(4) as usize]);
                put(c + 0x1_2310, [0.5f32; 4]);
                put(c + 0x1_2368, dice.roll(256));
                put(c + 0x1_2360, u64::from(dice.roll(2)));
                put(c + 0x1_2338, [dice.roll(50) as f32, 1.5, 640., 360., 0., 1.]);
                put(c + 0x1_2350, [dice.roll(100), 7, dice.roll(900), dice.roll(500)]);
                let mut bits = 0u64;
                for bit in [20, 21, 22, 25, 26, 27, 28, 30] {
                    bits |= u64::from(dice.roll(2)) << bit;
                }
                let mut planned = Out { list: 0, noted: Some(Vec::new()) };
                let before = w.save();
                state(c, bits, &mut planned);
                w.restore(&before);
                let theirs: extern "system" fn(usize, u64) = std::mem::transmute(BASE + STATE);
                let calls = same(&mut w, &(case, format_args!("{bits:#x}")), || theirs(c, bits), || replaced(c, bits));
                let made: Vec<_> = calls.iter().filter(|c| c.0 != 0x490).map(|c| c.1.clone()).collect();
                let noted: Vec<_> = planned.noted.unwrap().into_iter().map(|c| if let Call::Other(_, w) = c { w } else { vec![] }).collect();
                assert_eq!(made, noted, "what the check expects");
                for (i, at) in [0x190, 0x230, 0xB0, 0x490].into_iter().enumerate() {
                    seen[i] += calls.iter().filter(|c| c.0 == at).count();
                }
            }
        }
        assert!(seen.iter().all(|&n| n > 1000), "{seen:?}");
        println!("draw state: targets, depth bounds, scissors, barrier calls {seen:?}, all the same");
    }

    #[test]
    fn a_scissor_stays_inside_the_viewport() {
        assert_eq!(scissor([0, 0, 1920, 1080], [0.0, 0.0, 1280.0, 720.0]), [0, 0, 1280, 720]);
        assert_eq!(scissor([10, 20, 30, 40], [0.0, 0.0, 1280.0, 720.0]), [10, 20, 40, 60]);
        assert_eq!(scissor([0, 0, 50, 50], [100.5, 60.0, 200.0, 200.0]), [100, 60, 100, 60], "outside: empty");
    }

    #[test]
    fn floats_become_numbers_as_on_the_processor() {
        assert_eq!([whole(-1.9), whole(2.9), whole(3e9), whole(f32::NAN)], [-1, 2, i32::MIN, i32::MIN]);
    }
}
