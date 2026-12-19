//! A task of a recording thread, as the engine does it (`043C4370(task,
//! context for graphics, context for compute or none)`): the thread is told
//! whose phase it records and into what, the contexts are begun and named, the
//! phase's own code runs, and what it recorded is closed and handed to the task.
//!
//! It stands in the engine's place with `LARP_SUBRENDER_ASYNC`, which has to be
//! there when the phase's code begins and ends (`crate::asyncpool::phase`);
//! `crate::subrender` puts all it does around a task before and behind it.
//!
//! The task: its phase, +10h what was recorded, +28h the frame's value that the
//! contexts begin with. The phase: +1Ch its number.

use crate::compute::{engine, get, put};

/// In the thread's storage: the phase, the two contexts.
const PHASE: usize = 0x10E8;
pub(crate) const COMPUTE: usize = 0x1108;
pub(crate) const GRAPHICS: usize = 0x12A8;

/// What the engine does with a context before and behind a phase.
pub(crate) const MARK_GRAPHICS: usize = 0x4FA_85E0;
pub(crate) const MARK_COMPUTE: usize = 0x4FA_9340;
const ALL_BOUND: usize = 0x4FA_8650;
pub(crate) const LISTEN: [usize; 2] = [0x55C_11D0, 0x55C_11F0];
const BEGIN_GRAPHICS: usize = 0x4E8_A350;
pub(crate) const BEGIN_COMPUTE: usize = 0x4E8_9C50;
pub(crate) const NAME: usize = 0x55C_C020;
const READY: usize = 0x55C_C0C0;
pub(crate) const CLOSE_COMPUTE: usize = 0x4FB_3AB0;
const CLOSE_GRAPHICS: usize = 0x4DA_9E70;
const PHASE_DONE: usize = 0x4EA_5B20;
const TASK_DONE: usize = 0x4DE_B5A0;
pub(crate) const UNLISTEN: usize = 0x4E3_7260;

/// Who listens to contexts, at their begin and at their end: to those for
/// graphics and for compute.
pub(crate) const LISTENERS: [[usize; 2]; 2] = [[0x9C3_B788, 0x9C3_B790], [0x9C3_B798, 0x9C3_B7A0]];
/// The object that names the phases, at its +500h.
pub(crate) const PHASES: usize = 0x9C3_B740;
/// What a phase without a name is called.
const NAMELESS: u8 = 0xFF;

macro_rules! call {
    ($at:expr, $($t:ty),* => $r:ty) => {{
        let f: extern "system" fn($($t),*) -> $r = std::mem::transmute(engine($at));
        f
    }};
}

/// The calling thread's storage as the title's: the array, and its own block.
/// The engine's first-use guards ask in the array.
fn storage() -> (usize, usize) {
    let array: usize;
    // SAFETY: reads the pointer to the calling thread's storage array.
    unsafe { std::arch::asm!("mov {}, gs:[0x58]", out(reg) array, options(nostack, readonly, preserves_flags)) };
    (array, crate::hooks::title_tls_block())
}

/// The title's own making of the thread's storage, if it was not yet.
unsafe fn made(array: usize) {
    const INDEX: usize = 0x6E0_8B2C;
    const MAKE: usize = 0x55D_B994;
    // SAFETY: the storage the title's index names on this thread.
    unsafe {
        let block: usize = get(array + 8 * get::<u32>(engine(INDEX)) as usize);
        if get::<u8>(block + 8) == 0 {
            call!(MAKE, => u64)();
        }
    }
}

/// The phase's name for the marks of a context for graphics or compute.
pub(crate) unsafe fn name(number: u32, compute: bool) -> u8 {
    // SAFETY: the engine's object and function.
    unsafe { call!(NAME, usize, u32, u8 => u32)(get(get::<usize>(engine(PHASES)) + 0x500), number, u8::from(compute)) as u8 }
}

/// Puts `name` on top of `context`'s marks; whether there was one.
pub(crate) unsafe fn mark(context: usize, name: u8) -> bool {
    if name == NAMELESS {
        return false;
    }
    // SAFETY: a context of the engine's: +12294h how many, the names behind.
    unsafe {
        let n = get::<u8>(context + 0x1_2294).wrapping_add(1);
        put(context + 0x1_2294, n);
        put(context + usize::from(n) + 0x1_2290, name);
    }
    true
}

pub(crate) unsafe fn unmark(context: usize) {
    // SAFETY: as in `mark`.
    unsafe { put(context + 0x1_2294, get::<u8>(context + 0x1_2294).wrapping_sub(1)) };
}

/// # Safety
/// As the engine's function is called.
pub(crate) unsafe fn run(task: usize, graphics: usize, compute: usize) {
    let (array, block) = storage();
    // SAFETY: the caller's.
    unsafe { run_in(array, block, task, graphics, compute, crate::asyncpool::phase) };
}

/// `array`, `block`: [`storage`]. `phase`: what runs the phase's own code.
unsafe fn run_in(array: usize, block: usize, task: usize, graphics: usize, compute: usize, phase: extern "system" fn(usize)) {
    // SAFETY: the caller's thread, task and contexts; the engine's functions.
    unsafe {
        let its: usize = get(task);
        put(block + PHASE, its);
        made(array);
        put(block + GRAPHICS, graphics);
        put(block + COMPUTE, compute);
        if graphics != 0 {
            call!(MARK_GRAPHICS, => u64)();
            call!(ALL_BOUND, u32 => u64)(u32::MAX);
        }
        if compute != 0 {
            call!(MARK_COMPUTE, => u64)();
            call!(ALL_BOUND, u32 => u64)(u32::MAX);
        }
        let contexts = [graphics, compute];
        for k in 0..2 {
            if get::<usize>(engine(LISTENERS[0][k])) != 0 {
                call!(LISTEN[k], usize => u64)(contexts[k]);
            }
        }
        put(graphics + 0x1_2194, get::<u32>(graphics + 0x1_2194).wrapping_add(1));
        call!(BEGIN_GRAPHICS, usize, usize => u64)(graphics, task + 0x28);
        if compute != 0 {
            call!(BEGIN_COMPUTE, usize, usize => u64)(compute, task + 0x28);
        }
        let number: u32 = get(its + 0x1C);
        let named = name(number, false);
        // (Asked of the storage, where a call above may have changed it.)
        let other: usize = get(block + COMPUTE);
        let other_named = if other != 0 { name(number, true) } else { NAMELESS };
        let (named, other_named) = (mark(graphics, named), mark(other, other_named));
        call!(READY, => u64)();
        phase(its);
        if named {
            unmark(graphics);
        }
        if other_named {
            unmark(get(block + COMPUTE));
        }
        if compute != 0 {
            call!(CLOSE_COMPUTE, usize => u64)(compute);
        }
        put(task + 0x10, call!(CLOSE_GRAPHICS, usize, u32 => u64)(graphics, 0));
        call!(PHASE_DONE, usize, usize => u64)(get(engine(PHASES)), its);
        call!(TASK_DONE, usize => u64)(task);
        for k in 0..2 {
            if get::<usize>(engine(LISTENERS[1][k])) != 0 {
                call!(UNLISTEN, usize => u64)(contexts[k]);
            }
        }
        put(block + GRAPHICS, 0usize);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::enginetest::{Dice, World, image, same, say};
    use crate::seam::tests::{REAL, instead, storage};
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    static BLOCK: AtomicUsize = AtomicUsize::new(0);

    /// A call of the engine's, with what the thread's storage says then.
    fn heard(which: usize, words: &[u64]) {
        let before = storage(REAL.load(Relaxed));
        // SAFETY: the block made for this thread here.
        let now = unsafe { [PHASE, GRAPHICS, COMPUTE].map(|at| get::<u64>(BLOCK.load(Relaxed) + at)) };
        std::hint::black_box(|| say(which, words.iter().copied().chain(now).collect()))();
        storage(before);
    }
    extern "system" fn none<const WHICH: usize>() -> u64 {
        heard(WHICH, &[]);
        0
    }
    static GUARD: AtomicUsize = AtomicUsize::new(0);
    /// The title's making of the storage, which says that it is made.
    extern "system" fn now_made() -> u64 {
        heard(1, &[]);
        // SAFETY: the guard made here.
        unsafe { put(GUARD.load(Relaxed) + 8, 1u8) };
        0
    }
    extern "system" fn one<const WHICH: usize>(a: u64) -> u64 {
        heard(WHICH, &[a]);
        0
    }
    extern "system" fn bound(what: u32) -> u64 {
        heard(20, &[what.into()]);
        0
    }
    extern "system" fn two<const WHICH: usize>(a: u64, b: u64) -> u64 {
        heard(WHICH, &[a, b]);
        a ^ 0x5555
    }
    extern "system" fn closed(a: u64, b: u32) -> u64 {
        heard(21, &[a, b.into()]);
        a ^ 0x5555
    }
    static NAMES: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
    extern "system" fn named(object: u64, number: u32, compute: u8) -> u32 {
        heard(22, &[object, number.into(), compute.into()]);
        NAMES[usize::from(compute & 1)].load(Relaxed) as u32
    }
    /// The phase's own code, by the engine's call and by ours: it sees the
    /// marks, and may leave the thread another context for compute.
    extern "system" fn its_code(context: u64, what: u32) {
        let (graphics, compute) = {
            let block = BLOCK.load(Relaxed);
            // SAFETY: as in `heard`.
            unsafe { (get::<usize>(block + GRAPHICS), get::<usize>(block + COMPUTE)) }
        };
        let marks = [graphics, compute].map(|c| if c == 0 { 0 } else { unsafe { get::<u64>(c + 0x1_2290) } });
        heard(23, &[context, what.into(), marks[0], marks[1]]);
    }
    extern "system" fn by_the_engines_call(phase: usize) {
        // SAFETY: a phase made here, as `043C3890` runs it.
        unsafe {
            let code: extern "system" fn(u64, u32) = std::mem::transmute(get::<usize>(phase + 8));
            code(get(phase + 0x10), get(phase + 0x18));
        }
    }

    #[test]
    #[ignore = "needs the title's program (LARP_TEST_IMAGE)"]
    fn tasks_are_done_as_the_engines() {
        let Some(()) = image() else { return };
        let (mut w, mut dice) = (World::new(), Dice(19));
        // SAFETY: the engine's function and ours with objects made as they need them.
        unsafe {
            let old = [
                instead(0x55D_B994, now_made as *const ()),
                instead(MARK_GRAPHICS, none::<2> as *const ()),
                instead(MARK_COMPUTE, none::<3> as *const ()),
                instead(ALL_BOUND, bound as *const ()),
                instead(LISTEN[0], one::<4> as *const ()),
                instead(LISTEN[1], one::<5> as *const ()),
                instead(BEGIN_GRAPHICS, two::<6> as *const ()),
                instead(BEGIN_COMPUTE, two::<7> as *const ()),
                instead(NAME, named as *const ()),
                instead(READY, none::<8> as *const ()),
                instead(CLOSE_COMPUTE, one::<9> as *const ()),
                instead(CLOSE_GRAPHICS, closed as *const ()),
                instead(PHASE_DONE, two::<10> as *const ()),
                instead(TASK_DONE, one::<11> as *const ()),
                instead(UNLISTEN, one::<12> as *const ()),
            ];
            let mut seen = [0; 3];
            for case in 0..10_000 {
                w.clear();
                w.begin(&mut dice);
                let graphics = w.context();
                let (compute, array, block) = (w.make(0x1_2300), w.make(0x400), w.make(0x1400));
                let (guard, phase, task, phases) = (w.make(0x10), w.make(0x20), w.make(0x40), w.make(0x508));
                let compute = if dice.roll(3) == 0 { 0 } else { compute };
                const INDEX: u32 = 0x20;
                put(engine(0x6E0_8B2C), INDEX);
                put(array, block);
                put(array + 8 * INDEX as usize, guard);
                put(guard + 8, u8::from(dice.roll(4) != 0));
                BLOCK.store(block, Relaxed);
                GUARD.store(guard, Relaxed);
                for c in [graphics, compute].into_iter().filter(|&c| c != 0) {
                    put(c + 0x1_2194, dice.roll(u32::MAX));
                    put(c + 0x1_2294, dice.roll(3) as u8);
                }
                put(phase + 8, its_code as *const () as usize);
                put(phase + 0x10, u64::from(dice.roll(99)));
                put(phase + 0x18, dice.roll(99));
                put(phase + 0x1C, dice.roll(99));
                put(task, phase);
                put(phases + 0x500, 0x7777u64);
                put(engine(PHASES), phases);
                for at in LISTENERS.into_iter().flatten() {
                    put(engine(at), u64::from(dice.roll(2)));
                }
                NAMES.iter().for_each(|n| n.store(if dice.roll(3) == 0 { 0xFF } else { dice.roll(200) as usize }, Relaxed));
                let f: extern "system" fn(usize, usize, usize) = std::mem::transmute(engine(0x43C_4370));
                let calls = same(&mut w, &case, || {
                    REAL.store(storage(array), Relaxed);
                    f(task, graphics, compute);
                    storage(REAL.load(Relaxed));
                }, || run_in(array, block, task, graphics, compute, by_the_engines_call));
                assert_eq!(calls.iter().filter(|c| c.0 == 23).count(), 1);
                seen[usize::from(compute != 0)] += 1;
                seen[2] += calls.len();
            }
            old.into_iter().for_each(|(at, code)| put(engine(at), code));
            println!("tasks: without compute, with it, calls {seen:?}, all the same");
        }
    }
}
