//! Async compute with more recording threads than the title has
//! (`LARP_SUBRENDER_ASYNC=1`, with `LARP_SUBRENDER_WORKERS` 6 to 8).
//!
//! The title gives each recording thread a context for graphics and one for
//! compute, and has twelve places for contexts in each texture's record of its
//! layouts: enough for its five threads. Eight have a context for graphics
//! each, which with the render thread's are nine, and share the three that are
//! left for compute. A context is begun and closed with every task
//! (`043C4370`, `crate::task`), so it is nobody's between two tasks.
//!
//! Who gets one:
//! - A phase that is known to use it ([`USES`], from `LARP_ASYNC_LOG`) has it
//!   from the start of its task, through the engine's own code, and waits for
//!   one if none is free.
//! - Any other phase has the address of memory nobody may touch
//!   ([`Guard`]) in its place. Should it use that, it is lent a context right
//!   there, its registers are set to it, and it goes on: counted, and said.
//!
//! What the title's phases are told about async compute (`0522DDA0`) is the
//! same for all threads, so who makes something and who waits for it agree.
//! `LARP_SUBRENDER_ASYNC=0x<features>` leaves only those features on.
//!
//! The splits of the lighting phase and of phase 11 are off with it: their
//! parts wait for each other, which they must not while they hold contexts
//! the others need.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::compute::{engine, get, put};
use crate::task::{self, COMPUTE, GRAPHICS};

/// The phases that recorded compute work in one run: street, water, night
/// and rain, 45 seconds each. (83 to 89: one function, the culling of instances.)
const USES: [u32; 11] = [1, 11, 17, 58, 78, 82, 83, 84, 85, 88, 89];

/// Places for contexts, and the one the render thread has.
const PLACES: usize = 12;
const RENDER: usize = 1;

/// A compute context's bytes, and more than any of its fields lies at.
const BYTES: usize = 0x4_8000;

/// `make(description)`: a compute context.
const MAKE: usize = 0x591_89E0;
/// `run(phase)`: the phase's own code.
const PHASE: usize = 0x43C_3890;

/// Makes the recording threads, each with a compute context of its own if
/// async compute is on ([`ON`]). Four pushes.
const THREADS: usize = 0x43C_38A0;
const THREADS_ENTRY: [u8; 8] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54];
static THREADS_MADE: AtomicUsize = AtomicUsize::new(0);
const ON: usize = 0xA94_3959;

/// Sets the features that are on ([`FEATURES`]) at the start: the whole
/// function's `mov eax, 0DE4Fh` and the first of its two stores.
const FEATURES_SET: usize = 0x1CA_31F0;
const FEATURES_ENTRY: [u8; 11] = [0xB8, 0x4F, 0xDE, 0, 0, 0x89, 0x05, 0xE5, 0x5D, 0xA1, 0x05];
const FEATURES: [usize; 2] = [0x76B_8FE0, 0x76B_8FE4];
const TITLES_FEATURES: u32 = 0xDE4F;

/// In place of the maker of the recording threads, which gets no compute
/// contexts for them: those there is room for are shared. (What the title says
/// of async compute is off as long as this runs, as the threads begin: before
/// any frame.)
extern "system" fn threads_made(a: usize, b: usize, c: usize, d: usize) -> u64 {
    // SAFETY: the function as it was, and the title's byte, which it reads.
    unsafe {
        let original: extern "system" fn(usize, usize, usize, usize) -> u64 = std::mem::transmute(THREADS_MADE.load(Relaxed));
        let on = get::<u8>(engine(ON));
        put(engine(ON), 0u8);
        let result = original(a, b, c, d);
        put(engine(ON), on);
        result
    }
}

/// In place of the title's setting of its features: those asked for.
extern "system" fn features_set() {
    let on = TITLES_FEATURES & setting().flatten().unwrap_or(u32::MAX);
    // SAFETY: the title's two words.
    FEATURES.into_iter().for_each(|at| unsafe { put(engine(at), on) });
}

/// What is asked for: none, or the features to leave on (all: the title's).
fn asked(text: Option<&str>) -> Option<Option<u32>> {
    let text = text?.trim();
    if text == "1" {
        return Some(None);
    }
    u32::from_str_radix(text.strip_prefix("0x")?, 16).ok().map(Some)
}

fn setting() -> Option<Option<u32>> {
    static ASKED: OnceLock<Option<Option<u32>>> = OnceLock::new();
    *ASKED.get_or_init(|| asked(std::env::var("LARP_SUBRENDER_ASYNC").ok().as_deref()))
}

/// Whether it was asked for.
pub fn wanted() -> bool {
    setting().is_some()
}

/// Contexts lent and given back, made when they are first needed.
struct Pool {
    state: Mutex<State>,
    back: Condvar,
}
#[derive(Default)]
struct State {
    free: Vec<usize>,
    /// That may still be made.
    left: usize,
}

impl Pool {
    const fn new() -> Self {
        Pool { state: Mutex::new(State { free: Vec::new(), left: 0 }), back: Condvar::new() }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// One that nobody has; waits until there is. How long that took.
    fn take(&self, make: impl Fn() -> usize) -> (usize, Duration) {
        let mut state = self.state();
        let mut since = None;
        loop {
            if let Some(context) = state.free.pop() {
                return (context, since.map_or(Duration::ZERO, |s: Instant| s.elapsed()));
            }
            if state.left != 0 {
                state.left -= 1;
                let context = make();
                if context != 0 {
                    return (context, Duration::ZERO);
                }
                tracing::error!("async compute: the title made no context; {} and {} more are shared", state.free.len(), state.left);
                continue;
            }
            since.get_or_insert_with(Instant::now);
            state = self.back.wait(state).unwrap_or_else(|e| e.into_inner());
        }
    }

    fn give(&self, context: usize) {
        self.state().free.push(context);
        self.back.notify_one();
    }
}

static POOL: Pool = Pool::new();

/// Memory nobody may touch, as long as a context.
static GUARD: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// In a phase's code without a context: the phase's number, and the context
    /// lent to it since (0: none) with whether its name was noted.
    static WITHOUT: Cell<Option<(u32, usize, bool)>> = const { Cell::new(None) };
}

static TAKEN: AtomicU64 = AtomicU64::new(0);
static WAITED: AtomicU64 = AtomicU64::new(0);
static WAITED_US: AtomicU64 = AtomicU64::new(0);
static LONGEST_US: AtomicU64 = AtomicU64::new(0);
/// Phases that used one without being listed, by number, and how often.
static OTHERS: Mutex<std::collections::BTreeMap<u32, u64>> = Mutex::new(std::collections::BTreeMap::new());

unsafe fn made() -> usize {
    // SAFETY: the engine's maker, with its description: +4 the bytes of a block
    // and +8 the thread's context for graphics.
    unsafe {
        let description = [0x10_0000u64 << 32, get::<u64>(crate::hooks::title_tls_block() + GRAPHICS)];
        let make: extern "system" fn(*const [u64; 2]) -> usize = std::mem::transmute(engine(MAKE));
        make(&description)
    }
}

fn take() -> usize {
    // SAFETY: on a recording thread, in a task.
    let (context, waited) = POOL.take(|| unsafe { made() });
    TAKEN.fetch_add(1, Relaxed);
    if !waited.is_zero() {
        let us = waited.as_micros() as u64;
        WAITED.fetch_add(1, Relaxed);
        WAITED_US.fetch_add(us, Relaxed);
        LONGEST_US.fetch_max(us, Relaxed);
    }
    context
}

/// Whether contexts are shared: tasks are done by [`crate::task`] then.
pub fn shares() -> bool {
    GUARD.load(Relaxed) != 0
}

/// Runs a task of the recording threads, whose phase is `phase` (+0x1C its
/// number), with the compute context it is to have: `given`, the title's, or
/// one of those shared.
///
/// # Safety
/// The engine's task, right where it would be run.
pub unsafe fn task(phase: usize, given: usize, run: impl FnOnce(usize) -> u64) -> u64 {
    // SAFETY: the caller's phase.
    let uses = || USES.contains(&unsafe { get::<u32>(phase + 0x1C) });
    if GUARD.load(Relaxed) == 0 || given != 0 || phase == 0 || !uses() {
        return run(given);
    }
    report();
    let context = take();
    let result = run(context);
    POOL.give(context);
    result
}

/// The phase's own code, in a task ([`crate::task`]).
pub(crate) extern "system" fn phase(phase: usize) {
    // SAFETY: called as the engine calls its function, on a recording thread.
    unsafe {
        let original: extern "system" fn(usize) = std::mem::transmute(engine(PHASE));
        let slot = crate::hooks::title_tls_block() + COMPUTE;
        let guard = GUARD.load(Relaxed);
        if guard == 0 || get::<usize>(slot) != 0 {
            return original(phase);
        }
        put(slot, guard);
        WITHOUT.set(Some((get(phase + 0x1C), 0, false)));
        original(phase);
        let lent = WITHOUT.take();
        put(slot, 0usize);
        if let Some((_, context, named)) = lent.filter(|l| l.1 != 0) {
            end(context, named);
            POOL.give(context);
        }
    }
}

/// As the engine begins a task's compute context. Whether its phase has a
/// name, which [`end`] takes away again.
unsafe fn begin(context: usize, number: u32) -> bool {
    // SAFETY: this thread's task, a context nobody else has, and the engine's
    // functions with their arguments.
    unsafe {
        let block = crate::hooks::title_tls_block();
        put(block + COMPUTE, context);
        let mark: extern "system" fn() = std::mem::transmute(engine(task::MARK_COMPUTE));
        mark();
        put(context + 0x20, get::<u64>(context + 0x20) | 1 << 40);
        if get::<usize>(engine(task::LISTENERS[0][1])) != 0 {
            let listen: extern "system" fn(usize) = std::mem::transmute(engine(task::LISTEN[1]));
            listen(context);
        }
        let begin: extern "system" fn(usize, usize) = std::mem::transmute(engine(task::BEGIN_COMPUTE));
        begin(context, get(get::<usize>(block + GRAPHICS) + 0x1_2198));
        task::mark(context, task::name(number, true))
    }
}

unsafe fn end(context: usize, named: bool) {
    // SAFETY: as in `begin`.
    unsafe {
        if named {
            task::unmark(context);
        }
        let close: extern "system" fn(usize) = std::mem::transmute(engine(task::CLOSE_COMPUTE));
        close(context);
        if get::<usize>(engine(task::LISTENERS[1][1])) != 0 {
            let unlisten: extern "system" fn(usize) = std::mem::transmute(engine(task::UNLISTEN));
            unlisten(context);
        }
    }
}

/// The context for this thread's phase, which has just used the guard's
/// memory: the one it was lent before, or one now.
fn lend() -> Option<usize> {
    let (number, context, _) = WITHOUT.get()?;
    if context != 0 {
        return Some(context);
    }
    let context = take();
    // SAFETY: in the phase's code, on its thread.
    let named = unsafe { begin(context, number) };
    WITHOUT.set(Some((number, context, named)));
    *OTHERS.lock().unwrap_or_else(|e| e.into_inner()).entry(number).or_default() += 1;
    Some(context)
}

/// The registers that point into the guard's memory, into `context` instead.
/// Whether there was one.
fn aim(registers: &mut [u64; 16], guard: usize, context: usize) -> bool {
    let mut any = false;
    for r in registers.iter_mut() {
        let at = (*r as usize).wrapping_sub(guard);
        if at < BYTES {
            *r = (context + at) as u64;
            any = true;
        }
    }
    any
}

/// First of all handlers: a use of the guard's memory goes on with a context.
extern "system" fn used(info: *const [usize; 2]) -> i32 {
    const GO_ON: i32 = -1;
    const NOT_OURS: i32 = 0;
    // SAFETY: the system's exception record (+0 the code, +0x28 the address)
    // and context (+0x78 the sixteen registers).
    unsafe {
        let [record, context] = *info;
        let guard = GUARD.load(Relaxed);
        if get::<u32>(record) != 0xC000_0005 || guard == 0 || get::<usize>(record + 0x28).wrapping_sub(guard) >= BYTES {
            return NOT_OURS;
        }
        let Some(lent) = lend() else { return NOT_OURS };
        let registers = &mut *((context + 0x78) as *mut [u64; 16]);
        if aim(registers, guard, lent) { GO_ON } else { NOT_OURS }
    }
}

/// Every thirty seconds, how the sharing went.
fn report() {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let Ok(mut last) = LAST.try_lock() else { return };
    if last.get_or_insert_with(Instant::now).elapsed().as_secs() < 30 {
        return;
    }
    *last = Some(Instant::now());
    let [taken, waited, us, longest] = [&TAKEN, &WAITED, &WAITED_US, &LONGEST_US].map(|n| n.swap(0, Relaxed));
    let others = std::mem::take(&mut *OTHERS.lock().unwrap_or_else(|e| e.into_inner()));
    tracing::info!(
        "async compute shared: {taken} tasks had a context, {waited} waited for it, {:.1} ms in all, the longest {:.2} ms; used by phases not listed: {others:?}",
        us as f64 / 1e3, longest as f64 / 1e3
    );
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn VirtualAlloc(at: *const u8, size: usize, kind: u32, protect: u32) -> *mut u8;
    fn AddVectoredExceptionHandler(first: u32, handler: extern "system" fn(*const [usize; 2]) -> i32) -> usize;
}

/// Memory nobody may touch, and what happens where it is.
fn guard() -> usize {
    /// Reserved, without access.
    const RESERVED: u32 = 0x2000;
    const NONE: u32 = 1;
    // SAFETY: new memory, and a handler that lives as long as the process.
    unsafe {
        let at = VirtualAlloc(std::ptr::null(), BYTES, RESERVED, NONE) as usize;
        if at != 0 {
            AddVectoredExceptionHandler(1, used);
        }
        at
    }
}

/// With `threads` recording threads, in place of turning async compute off.
/// On an error nothing is shared yet, and the title must not be run with it on.
///
/// # Safety
/// The image of the known build at `base`; no title code runs yet.
pub unsafe fn place(base: usize, threads: usize) -> Result<usize, String> {
    let features = setting().ok_or("it was not asked for")?;
    let contexts = PLACES.checked_sub(RENDER + threads).filter(|&n| n != 0).ok_or("there is no place for a compute context")?;
    crate::compute::based(base);
    let failed = |what: &str, e: larp_loader::DetourError| format!("{what}: {e}");
    // SAFETY: offsets of this exact image, whose bytes are compared first.
    unsafe {
        larp_loader::detour(base + THREADS, &THREADS_ENTRY, &[], threads_made as *const () as usize, &THREADS_MADE)
            .map_err(|e| failed("the threads' own contexts", e))?;
        if features.is_some() {
            larp_loader::replace(base + FEATURES_SET, &FEATURES_ENTRY, features_set as *const () as usize)
                .map_err(|e| failed("the features", e))?;
        }
    }
    let guard = guard();
    if guard == 0 {
        return Err("no address range for the guard".into());
    }
    POOL.state().left = contexts;
    GUARD.store(guard, Relaxed);
    Ok(contexts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_asked_for_whole_or_by_features() {
        assert_eq!(asked(None), None);
        assert_eq!(asked(Some("1")), Some(None));
        assert_eq!(asked(Some("0x42")), Some(Some(0x42)));
        assert_eq!((asked(Some("0")), asked(Some("42"))), (None, None));
    }

    #[test]
    fn a_context_is_never_two_tasks_at_once() {
        let pool = Pool::new();
        pool.state().left = 3;
        let made = AtomicUsize::new(0);
        let held: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];
        // (Three held at once, so that all are made however the threads below fall.)
        let all = [(); 3].map(|()| pool.take(|| made.fetch_add(1, Relaxed) + 1).0);
        assert_eq!(all, [1, 2, 3], "one that is held is not given again");
        all.into_iter().for_each(|c| pool.give(c));
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    for _ in 0..2000 {
                        let (c, _) = pool.take(|| made.fetch_add(1, Relaxed) + 1);
                        assert_eq!(held[c].fetch_add(1, Relaxed), 0, "another task has it");
                        std::hint::spin_loop();
                        held[c].fetch_sub(1, Relaxed);
                        pool.give(c);
                    }
                });
            }
        });
        assert_eq!((made.load(Relaxed), pool.state().free.len()), (3, 3), "three are made, and all are back");
    }

    #[test]
    fn registers_into_the_guard_go_into_the_context() {
        let mut r = [0u64; 16];
        (r[1], r[2], r[3], r[4]) = (0x10_0000, 0x10_0000 + 0x1_2300, 0x10_0000 + BYTES as u64, 0xF_FFFF);
        assert!(aim(&mut r, 0x10_0000, 0x7000_0000));
        assert_eq!(r[..5], [0, 0x7000_0000, 0x7001_2300, 0x10_0000 + BYTES as u64, 0xF_FFFF]);
        assert!(!aim(&mut [5; 16], 0x10_0000, 0x7000_0000));
    }

    /// Code of a phase that was given the guard reads and writes through it.
    #[test]
    fn a_phase_without_a_context_goes_on_with_one() {
        let guard = guard();
        GUARD.store(guard, Relaxed);
        let mut context = vec![0u64; BYTES / 8];
        context[0x1_2348 / 8] = 77;
        // (Lent before: the beginning of it is the engine's.)
        WITHOUT.set(Some((5, context.as_mut_ptr() as usize, false)));
        // SAFETY: the guard's memory, which the handler gives the context's for.
        unsafe {
            assert_eq!(((guard + 0x1_2348) as *const u64).read_volatile(), 77);
            ((guard + 0x20) as *mut u64).write_volatile(9);
        }
        assert_eq!(std::hint::black_box(&context)[4], 9);
        WITHOUT.set(None);
        GUARD.store(0, Relaxed);
    }
}
