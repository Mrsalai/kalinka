//! The engine's submitting thread `02481E90(work)`, replaced
//! (`LARP_NATIVE_SUBMIT=1`): the closed lists in the engine's order, its
//! signals one to one, and the present.
//!
//! `work`, in bytes: +8 a semaphore of free places, +0x10 the 96 places of 72
//! bytes, +0x1B10 their lock, +0x1B2C the place taken last, +0x1B30 how many
//! are waiting, +0x1B38 the semaphore of those, +0x1BE8 the one of frames
//! presented.
//!
//! A place: +0 the queue (none: the thread ends), +8 which of the marker lists
//! is the queue's, +0x10 a ring of records, +0x18 its size, +0x1C the first
//! record and +0x20 their number, +0x28 the semaphore of free records, +0x30
//! a fence to signal behind them, +0x38 where its value is stored too, +0x40
//! that value.
//!
//! A record, 80 bytes, by its kind at +0:
//! - 0: the list at +8; +0x10 an argument and +0x18 what is told with it once
//!   the list is sent. Lists in a row are sent as one, 256 at most. +0x28:
//!   the marker list goes alone between those before and it.
//! - 1: only tells +0x18, if +8 is set.
//! - 3: a frame begins, of the token at +8, or of the next the system gives,
//!   which the ring of 16 frames keeps under the number at +0x10.
//! - any other: a present, of up to two planes of 24 bytes from +8 (resource,
//!   colour space, width, height), their number at +0x38, the pacing at
//!   +0x3C, whether at once at +0x3E, whether to count it as presented at
//!   +0x44, the frame's number at +0x48.
//!
//! `=check`: each place is planned, then the engine's function is given it as
//! the only one of a `work` of ours, and the calls of the queue are compared.

use std::sync::atomic::{AtomicU8, AtomicU64, AtomicUsize, Ordering::Acquire, Ordering::Relaxed, Ordering::SeqCst};

use larp_hle::listcalls::{self, Call};

use crate::compute::{Counts, engine, get, method, put};

const SUBMIT: usize = 0x248_1E90;
const ENTRY: &[u8] = &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54];

const PLACES: i32 = 96;
const PLACE: usize = 72;
const RECORD: usize = 80;
const FREE: usize = 8;
const LOCK: usize = 0x1B10;
const TAKEN: usize = 0x1B2C;
const WAITING: usize = 0x1B30;
const FILLED: usize = 0x1B38;
const PRESENTED: usize = 0x1BE8;
const WORK: usize = 0x1C80;

/// The frame's token, the device, the marker lists, and the ring of frames
/// (the token at +8 of 0x90 bytes).
const TOKEN: usize = 0x75E_0E88;
const DEVICE: usize = 0x875_9D00;
const MARKERS: usize = 0x75E_7300;
const FRAMES: usize = 0x75D_E4B0;
const CHAIN: usize = 0xA94_390C;

/// A word the call itself makes.
const NEW: u64 = u64::MAX;

macro_rules! call {
    ($at:expr, $($t:ty),* => $r:ty) => {{
        let f: extern "system" fn($($t),*) -> $r = std::mem::transmute(engine($at));
        f
    }};
}

/// One more, or `n`, in the semaphore at `at`: its number is the upper half.
unsafe fn release(at: usize, n: u32) {
    const WAKE: usize = 0x62D0;
    // SAFETY: a semaphore of the engine's, and its own function where
    // somebody waits.
    unsafe {
        let word = &*(at as *const AtomicU64);
        let mut now = word.load(Acquire);
        loop {
            if (now as i64) < 0 {
                if call!(WAKE, usize, u32, *mut u64 => u8)(at, n, &mut now) != 0 {
                    return;
                }
            } else if let Err(other) = word.compare_exchange(now, now.wrapping_add(u64::from(n) << 32), SeqCst, SeqCst) {
                now = other;
            } else {
                return;
            }
        }
    }
}

/// Waits for one of the semaphore at `at` and takes it.
unsafe fn acquire(at: usize) {
    const WAIT: usize = 0x6180;
    const ONE: u64 = 1 << 32;
    // SAFETY: as above.
    unsafe {
        let word = &*(at as *const AtomicU64);
        let take = |now: u64| word.compare_exchange(now, now - ONE, SeqCst, SeqCst).is_ok();
        // As often as the semaphore says, before the thread sleeps.
        for _ in 0..word.load(Acquire) >> 7 & 0xFF_FFFF {
            let now = word.load(Acquire);
            if now as i64 >= ONE as i64 {
                if take(now) {
                    return;
                }
            } else {
                std::hint::spin_loop();
            }
        }
        let mut now = word.load(Acquire);
        loop {
            if now as i64 >= ONE as i64 {
                if take(now) {
                    return;
                }
                now = word.load(Acquire);
            } else if call!(WAIT, usize, u32, *mut u64 => u8)(at, 1, &mut now) != 0 {
                return;
            }
        }
    }
}

/// What a queue is given and told, carried out or only noted.
struct Sender {
    queue: usize,
    /// Which marker list is the queue's.
    marker: usize,
    work: usize,
    /// The frame's token as the calls noted would leave it.
    token: u64,
    noted: Option<Vec<Call>>,
}

unsafe fn checked(result: i32) {
    const CHECK: usize = 0x4E9_B660;
    // SAFETY: the engine's own report of a failure.
    unsafe { call!(CHECK, i32 => u64)(result) };
}

/// Tells the object at +0x18 of `record` that its work is sent.
unsafe fn tell(object: usize, argument: usize) {
    // SAFETY: an object of the engine's, its first method.
    unsafe { method!(object, 0, usize)(object, argument) };
}

/// The frame of a number in the ring.
unsafe fn frame(number: u64) -> usize {
    engine(FRAMES) + 0x90 * (number & 15) as usize
}

impl Sender {
    unsafe fn device(&self) -> usize {
        // SAFETY: the engine's device.
        unsafe { get(engine(DEVICE)) }
    }

    /// `lists`, of the frame at hand.
    unsafe fn send(&mut self, lists: &[u64], flags: u32) {
        // SAFETY: the engine's closed lists and the queue's method.
        unsafe {
            if let Some(n) = &mut self.noted {
                n.push(listcalls::execute(self.queue, lists.len() as u32, lists.as_ptr(), self.token, flags));
                return;
            }
            let token = get::<u64>(engine(TOKEN));
            method!(self.queue, 0x118, u32, *const u64, u64, u32)(self.queue, lists.len() as u32, lists.as_ptr(), token, flags);
        }
    }

    /// The queue's marker list, alone (`02482660`).
    unsafe fn mark(&mut self) {
        // SAFETY: the list the engine made for it.
        unsafe { self.send(&[get(engine(MARKERS) + 8 * self.marker)], 0) };
    }

    unsafe fn begin(&mut self, record: usize) {
        const WAITED: usize = 0x248_26A0;
        // SAFETY: a record of this kind, the engine's globals and the
        // device's method.
        unsafe {
            let (token, number) = (get::<u64>(record + 8), get::<u64>(record + 0x10));
            if self.noted.is_some() {
                self.token = if token != 0 { token } else { NEW };
            } else if token != 0 {
                put(engine(TOKEN), token);
            } else {
                put(engine(TOKEN), 0u64);
                let device = self.device();
                method!(device, 0x280, u32, u32, usize, u32, usize)(device, 0, 0, 0, 2, engine(TOKEN));
                let token = get::<u64>(engine(TOKEN));
                call!(WAITED, u64, u64 => u64)(token, number);
                if number != u64::MAX {
                    put(frame(number) + 8, get::<u64>(engine(TOKEN)));
                }
            }
            self.mark();
        }
    }

    unsafe fn present(&mut self, record: usize) {
        /// `changed(pacing)`, `pace(pacing)`; `before(number)`, `after`.
        const CHANGED: usize = 0x248_2780;
        const PACE: usize = 0x247_AB10;
        const BEFORE: usize = 0x248_27C0;
        const AFTER: usize = 0x248_28B0;
        const TIME: usize = 0xA1_C290;
        /// The whole screen, as the placement of a plane.
        const WHOLE: usize = 0x615_9CD0;
        // SAFETY: a record of a present, the engine's functions and the
        // methods of its device and queue.
        unsafe {
            let count = get::<u32>(record + 0x38);
            let number = get::<u64>(record + 0x48);
            let token = if self.noted.is_some() { self.token } else { get(engine(TOKEN)) };
            let placement = get::<[u32; 4]>(engine(WHOLE));
            let shown: [[u32; 4]; 2] = std::array::from_fn(|i| {
                if i < count as usize { [0, 0, get(record + 0x14 + 24 * i), get(record + 0x18 + 24 * i)] } else { [0; 4] }
            });
            let planes: [listcalls::PresentPlane; 2] = std::array::from_fn(|i| {
                if i >= count as usize {
                    return listcalls::PresentPlane::default();
                }
                listcalls::PresentPlane {
                    token,
                    count: 1,
                    resources: (record + 8 + 24 * i) as *const u64,
                    source: &shown[i],
                    placement: &placement,
                    colour_space: get(record + 0x10 + 24 * i),
                    rest: [0; 7],
                }
            });
            let mut how = [0u32; 8];
            how[6] = u32::from(get::<u8>(record + 0x3E) == 0);
            if let Some(n) = &mut self.noted {
                n.push(listcalls::present(self.queue, count, planes.as_ptr(), how.as_ptr()));
                self.token = 0;
                return;
            }
            if call!(CHANGED, usize => u8)(record + 0x3C) != 0 {
                call!(PACE, usize => u64)(record + 0x3C);
            }
            call!(BEFORE, u64 => u64)(number);
            call!(TIME, u64, u8, u64 => u64)(number, 5, 0);
            let back = number.wrapping_sub(u64::from(get::<u32>(engine(CHAIN))));
            if back != u64::MAX {
                let mut earlier = get::<u64>(frame(back) + 8);
                if earlier != 0 {
                    let device = self.device();
                    let wait = method!(device, 0x280, u32, u32, usize, u32, *mut u64);
                    checked(wait(device, 2, u32::MAX, 0, 0, &mut earlier) as i32);
                }
            }
            let show = method!(self.queue, 0x100, u32, *const listcalls::PresentPlane, *const u32);
            checked(show(self.queue, count, planes.as_ptr(), how.as_ptr()) as i32);
            call!(TIME, u64, u8, u64 => u64)(number, 6, 0);
            call!(AFTER, u64 => u64)(number);
            put(engine(TOKEN), 0u64);
            if get::<u8>(record + 0x44) == 1 {
                release(self.work + PRESENTED, 1);
            }
        }
    }

    unsafe fn signal(&mut self, fence: u64, value: u64) {
        // SAFETY: the engine's fence and the queue's method.
        unsafe {
            match &mut self.noted {
                Some(n) => n.push(Call::Other("signal", vec![self.queue as u64, fence, value])),
                None => checked(method!(self.queue, 0x80, u64, u64)(self.queue, fence, value) as i32),
            }
        }
    }
}

/// What to do at a record, with how many lists held back.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Step {
    /// The list of this record joins those held back.
    hold: bool,
    /// Then the marker list is sent.
    mark: bool,
    /// Then those held back are.
    send: bool,
    /// Then the record's own work is done: 1, 3 or a present.
    own: bool,
    /// The record is looked at once more, with none held back.
    again: bool,
}

fn step(kind: u8, marked: u8, held: usize, last: bool) -> Step {
    let none = Step { hold: false, mark: false, send: false, own: kind != 0, again: false };
    if kind > 1 {
        return Step { send: held != 0, ..none };
    }
    if marked & 1 != 0 && held != 0 {
        return Step { send: true, again: true, ..none };
    }
    let send = if kind == 0 { last || held + 1 >= 256 } else { last && held != 0 };
    Step { hold: kind == 0, mark: marked != 0, send, ..none }
}

/// The records of a place in order: from `first`, `count` of a ring of `size`.
fn ring(size: u32, first: u32, count: u32) -> impl Iterator<Item = (u32, bool)> {
    let end = first.wrapping_add(count);
    let end = if end > size { end - size } else { end };
    let mut at = (first != end).then_some(first);
    std::iter::from_fn(move || {
        let now = at?;
        at = (now + 1 != end).then_some(if now + 1 < size { now + 1 } else { 0 });
        Some((now, at.is_none()))
    })
}

/// All of `place`.
unsafe fn place(sender: &mut Sender, place: &[u64; 9]) {
    let [_, _, records, sizes, count, free, fence, told, value] = *place;
    let (size, first, count) = (sizes as u32, (sizes >> 32) as u32, count as u32);
    let live = sender.noted.is_none();
    let mut lists = Vec::new();
    let mut sent = Vec::new();
    // SAFETY: the place's records, alive until its semaphore is released.
    unsafe {
        for (i, last) in ring(size, first, count) {
            let record = records as usize + RECORD * i as usize;
            let kind = get::<u8>(record);
            loop {
                let step = step(kind, get(record + 0x28), lists.len(), last);
                if step.hold {
                    lists.push(get::<u64>(record + 8));
                    sent.push((get::<usize>(record + 0x18), get::<usize>(record + 0x10)));
                }
                if step.mark {
                    sender.mark();
                }
                if step.send {
                    sender.send(&lists, 3);
                    lists.clear();
                    for (object, argument) in sent.drain(..) {
                        if live {
                            tell(object, argument);
                        }
                    }
                }
                if step.own {
                    match kind {
                        1 if live && get::<u64>(record + 8) != 0 => tell(get(record + 0x18), get(record + 0x10)),
                        1 => {}
                        3 => sender.begin(record),
                        _ => sender.present(record),
                    }
                }
                if !step.again {
                    break;
                }
            }
        }
        if live && free != 0 {
            release(free as usize, count);
        }
        if fence != 0 {
            sender.signal(fence, value);
        }
        if live && told != 0 {
            put(told as usize, value);
        }
    }
}

/// The next place, waited for; its slot is free again.
unsafe fn take(work: usize) -> [u64; 9] {
    const ENTER: usize = 0x4E9_B640;
    const LEAVE: usize = 0x4E9_B630;
    // SAFETY: the thread's argument and the engine's lock.
    unsafe {
        acquire(work + FILLED);
        call!(ENTER, usize => u64)(work + LOCK);
        let at = get::<i32>(work + TAKEN) + 1;
        let at = if at == PLACES { 0 } else { at };
        put(work + TAKEN, at);
        let place = get::<[u64; 9]>(work + 0x10 + PLACE * at as usize);
        put(work + WAITING, get::<i32>(work + WAITING) - 1);
        call!(LEAVE, usize => u64)(work + LOCK);
        release(work + FREE, 1);
        place
    }
}

static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static WAY: AtomicU8 = AtomicU8::new(0);
static COUNTS: Counts = [const { AtomicU64::new(0) }; 3];

extern "system" fn submit(work: usize) {
    // SAFETY: called as the engine starts its thread.
    unsafe {
        let original: extern "system" fn(usize) = std::mem::transmute(ORIGINAL.load(Acquire));
        run(work, WAY.load(Relaxed) == 2, original);
    }
}

unsafe fn run(work: usize, check: bool, original: extern "system" fn(usize)) {
    // SAFETY: the engine's work, its queue and its function.
    unsafe {
        loop {
            let taken = take(work);
            if taken[0] == 0 {
                return;
            }
            let sender = |noted| Sender { queue: taken[0] as usize, marker: usize::from(taken[1] as u8), work, token: get(engine(TOKEN)), noted };
            if !check {
                place(&mut sender(None), &taken);
                continue;
            }
            let mut plan = sender(Some(Vec::new()));
            place(&mut plan, &taken);
            listcalls::begin();
            alone(work, &taken, original);
            let mut made = listcalls::end();
            made.retain(|c| matches!(c, Call::Other("execute" | "signal" | "present", _)));
            compared(&plan.noted.unwrap_or_default(), &made);
        }
    }
}

/// The engine's function with `place` as all its work, and then none, at
/// which it returns.
unsafe fn alone(work: usize, place: &[u64; 9], original: extern "system" fn(usize)) {
    let mut own = vec![0u64; WORK / 8];
    own[2..11].copy_from_slice(place);
    let at = own.as_mut_ptr() as usize;
    // SAFETY: a work of ours with everything the function reads.
    unsafe {
        put(at + TAKEN, -1i32);
        put(at + WAITING, 2i32);
        put(at + FILLED, 2u64 << 32);
        original(at);
        let presented = get::<u64>(at + PRESENTED) >> 32;
        if presented != 0 {
            release(work + PRESENTED, presented as u32);
        }
    }
}

fn compared(planned: &[Call], made: &[Call]) {
    static LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    let n = COUNTS[0].fetch_add(1, Relaxed) + 1;
    COUNTS[1].fetch_add(made.len() as u64, Relaxed);
    if !crate::copies::as_planned(planned, made) && COUNTS[2].fetch_add(1, Relaxed) < 12 {
        tracing::warn!("native submission: differs: planned {planned:x?}, made {made:x?}");
    }
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.get_or_insert_with(std::time::Instant::now).elapsed().as_secs() >= 30 {
        *last = Some(std::time::Instant::now());
        tracing::info!(
            "native submission (Check): pieces of work {n}, calls of the queue {}, differ {}",
            COUNTS[1].load(Relaxed), COUNTS[2].load(Relaxed)
        );
    }
}

/// Replaces it in the image at `base` if the run asked for it. Call before
/// the title runs.
pub fn install(hash: &str, base: usize) {
    let way = match std::env::var("LARP_NATIVE_SUBMIT").as_deref().map(str::trim) {
        Ok("1") => 1,
        Ok("check") => 2,
        _ => return,
    };
    if !hash.eq_ignore_ascii_case(crate::flush::BUILD) {
        tracing::warn!("native submission: off, another build");
        return;
    }
    crate::compute::based(base);
    WAY.store(way, Relaxed);
    // SAFETY: an offset of this exact image, whose bytes are compared first;
    // no title code runs yet.
    match unsafe { larp_loader::detour(base + SUBMIT, ENTRY, &[], submit as *const () as usize, &ORIGINAL) } {
        Ok(()) => tracing::info!("native submission: title+{SUBMIT:#x} is {}", if way == 1 { "replaced" } else { "compared" }),
        Err(e) => tracing::error!("native submission: title+{SUBMIT:#x} not replaced: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::enginetest::{BASE, Dice, World, image, same, say};

    extern "system" fn execute(queue: usize, n: u32, lists: *const u64, token: u64, flags: u32) {
        // SAFETY: the queue's arguments, as below.
        let Call::Other(_, call) = (unsafe { listcalls::execute(queue, n, lists, token, flags) }) else { return };
        say(0x118, call);
    }
    extern "system" fn present(queue: usize, n: u32, planes: *const listcalls::PresentPlane, how: *const u32) -> u64 {
        // SAFETY: as above.
        let Call::Other(_, call) = (unsafe { listcalls::present(queue, n, planes, how) }) else { return 0 };
        say(0x100, call);
        0
    }
    extern "system" fn signal(queue: usize, fence: u64, value: u64) -> u64 {
        say(0x80, vec![queue as u64, fence, value]);
        0
    }
    extern "system" fn told(object: usize, argument: u64) {
        say(1, vec![object as u64, argument]);
    }
    /// A wait for a frame: the next one's token, where none is given.
    extern "system" fn wait(_: usize, kind: u32, until: u32, name: usize, flags: u32, token: *mut u64) -> u64 {
        // SAFETY: the engine's place for the token.
        unsafe {
            say(0x280, vec![u64::from(kind), u64::from(until), name as u64, u64::from(flags), *token]);
            if kind == 0 {
                *token = 0xABC;
            }
        }
        0
    }
    extern "system" fn paced(_: usize, a: u64, b: u32, c: u32, d: u32) -> u64 {
        say(0x270, vec![a, u64::from(b), u64::from(c), u64::from(d)]);
        0
    }
    /// Neither another interface nor numbers.
    extern "system" fn statistics(_: usize) -> u64 {
        0x8000_4005
    }

    fn object(w: &mut World, methods: &[(usize, usize)]) -> usize {
        let (o, table) = (w.make(0x40), w.make(0x400));
        // SAFETY: memory made here.
        unsafe {
            put(o, table);
            methods.iter().for_each(|&(at, f)| put(table + at, f));
        }
        o
    }

    const GLOBALS: [(usize, usize); 6] = [(TOKEN, 1), (FRAMES, 16 * 0x12), (0x75D_F270, 8), (0x75E_0E90, 1), (0x689_19E0, 4), (0xA94_3950, 1)];
    unsafe fn globals() -> Vec<u64> {
        // SAFETY: words of the image.
        GLOBALS.iter().flat_map(|&(at, n)| (0..n).map(move |i| unsafe { get::<u64>(engine(at) + 8 * i) })).collect()
    }
    unsafe fn set_globals(to: &[u64]) {
        let places = GLOBALS.iter().flat_map(|&(at, n)| (0..n).map(move |i| engine(at) + 8 * i));
        // SAFETY: as above.
        places.zip(to).for_each(|(at, &v)| unsafe { put(at, v) });
    }

    #[test]
    #[ignore = "needs the title's program (LARP_TEST_IMAGE)"]
    fn submission_is_the_engines() {
        let Some(()) = image() else { return };
        let (mut w, mut dice) = (World::new(), Dice(5));
        let mut seen = [0usize; 5];
        let theirs: extern "system" fn(usize) = unsafe { std::mem::transmute(BASE + SUBMIT) };
        for case in 0..20_000 {
            w.clear();
            // SAFETY: the engine's function and ours with objects made as it needs them.
            unsafe {
                let queue = object(&mut w, &[(0x80, signal as *const () as usize), (0x100, present as *const () as usize), (0x118, execute as *const () as usize)]);
                let device = object(&mut w, &[
                    (0, statistics as *const () as usize),
                    (0x270, paced as *const () as usize), (0x278, paced as *const () as usize),
                    (0x280, wait as *const () as usize), (0x288, statistics as *const () as usize),
                ]);
                let teller = object(&mut w, &[(0, told as *const () as usize)]);
                put(engine(DEVICE), device);
                for i in 0..4 {
                    put(engine(MARKERS) + 8 * i, 0x3000_0000u64 + i as u64);
                }
                put(engine(0xA94_38D4), [60u32, 1]);
                put(engine(CHAIN), 2u32);
                put(engine(TOKEN), u64::from(dice.roll(2)) * 0x77);
                for i in 0..16 {
                    put(engine(FRAMES) + 0x90 * i, [i as u64, u64::from(dice.roll(3)) * 0x50]);
                }
                let work = w.make(WORK);
                let size = 1 + dice.roll(12);
                let many = dice.roll(200) == 0;
                let size = if many { 300 } else { size };
                let records = w.make(RECORD * size as usize);
                let free = w.make(64);
                let stored = w.make(64);
                for i in 0..size as usize {
                    let r = records + RECORD * i;
                    let kind = if many { 0 } else { [0u8, 0, 0, 0, 1, 2, 3, 4][dice.roll(8) as usize] };
                    put(r, kind);
                    put(r + 0x44, dice.roll(2) as u8);
                    match kind {
                        0 | 1 => {
                            put(r + 8, 0x1000_0000u64 * u64::from(kind == 0 || dice.roll(2) == 0) + i as u64 * u64::from(kind == 0));
                            put(r + 0x10, 0x500 + i as u64);
                            put(r + 0x18, teller);
                            put(r + 0x28, u8::from(!many && dice.roll(6) == 0));
                        }
                        3 => {
                            put(r + 8, u64::from(dice.roll(2)) * 0x99);
                            put(r + 0x10, if dice.roll(4) == 0 { u64::MAX } else { u64::from(dice.roll(64)) });
                        }
                        _ => {
                            let planes = dice.roll(3);
                            for p in 0..2 {
                                put(r + 8 + 24 * p, 0x2000_0000u64 + p as u64);
                                put(r + 0x10 + 24 * p, [12 * dice.roll(2), 3840, 2160 >> p]);
                            }
                            put(r + 0x38, planes);
                            put(r + 0x3C, [1 + dice.roll(2) as u16, 0]);
                            put(r + 0x3E, dice.roll(4) as u8);
                            put(r + 0x3F, dice.roll(2) as u8);
                            put(r + 0x40, dice.roll(40_000));
                            put(r + 0x44, dice.roll(2) as u8);
                            put(r + 0x48, u64::from(dice.roll(64)));
                        }
                    }
                }
                let (first, count) = (dice.roll(size), if many { size } else { dice.roll(size + 1) });
                let first = if many { 0 } else { first };
                let fence = if dice.roll(3) != 0 { 0x9999_0000u64 } else { 0 };
                let taken: [u64; 9] = [
                    queue as u64, u64::from(dice.roll(3)), records as u64, u64::from(size) | u64::from(first) << 32, u64::from(count),
                    if dice.roll(4) != 0 { free as u64 } else { 0 }, fence, if dice.roll(2) == 0 { stored as u64 } else { 0 }, 0x1234 + case,
                ];
                let at = dice.roll(96) as i32 - 1;
                let next = ((at + 1) % 96) as usize;
                put(work + 0x10 + PLACE * next, taken);
                put(work + TAKEN, at);
                put(work + WAITING, 2i32);
                put(work + FILLED, 2u64 << 32 | 0x300);
                let start = globals();
                let mut plan = Sender { queue, marker: usize::from(taken[1] as u8), work, token: get(engine(TOKEN)), noted: Some(Vec::new()) };
                place(&mut plan, &taken);
                assert!(start == globals(), "planning changes nothing");
                let end = std::cell::RefCell::new(Vec::new());
                let before = w.save();
                let calls = same(&mut w, &(case, taken), || {
                    theirs(work);
                    *end.borrow_mut() = globals();
                    set_globals(&start);
                }, || run(work, false, theirs));
                assert_eq!(*end.borrow(), globals(), "{case}: the image's own words");
                let of_queue: Vec<_> = calls.iter().filter(|c| matches!(c.0, 0x80 | 0x100 | 0x118)).map(|c| Call::Other("", c.1.clone())).collect();
                let noted: Vec<_> = plan.noted.unwrap().into_iter().map(|c| if let Call::Other(_, w) = c { Call::Other("", w) } else { c }).collect();
                assert!(crate::copies::as_planned(&noted, &of_queue), "{case}: the check expects {noted:x?}, made {of_queue:x?}");
                // The way the check runs the engine's: a work of ours around the place.
                w.restore(&before);
                set_globals(&start);
                crate::enginetest::said();
                alone(work, &taken, theirs);
                assert!(crate::enginetest::said() == calls, "{case}: alone");
                for (i, at) in [0x118, 0x100, 0x80, 1, 0x280].into_iter().enumerate() {
                    seen[i] += calls.iter().filter(|c| c.0 == at).count();
                }
            }
        }
        assert!(seen.iter().all(|&n| n > 1000), "{seen:?}");
        println!("submission: lists sent, presents, signals, told, waits {seen:?}, all the same");
    }

    #[test]
    fn a_ring_is_walked_around_its_end() {
        let walk = |size, first, count| ring(size, first, count).collect::<Vec<_>>();
        assert_eq!(walk(8, 2, 2), [(2, false), (3, true)]);
        assert_eq!(walk(8, 6, 3), [(6, false), (7, false), (0, true)]);
        assert_eq!(walk(8, 6, 2), [(6, false), (7, true)], "up to the end itself");
        assert_eq!(walk(8, 3, 0), []);
        assert_eq!(walk(8, 3, 8), [], "a full ring from its middle is none, as by the engine");
    }

    #[test]
    fn lists_are_held_back_until_something_else_comes() {
        let held = step(0, 0, 3, false);
        assert!(held.hold && !held.send && !held.own);
        assert!(step(0, 0, 0, true).send && step(0, 0, 255, false).send);
        let marked = step(0, 1, 3, false);
        assert!(marked.send && marked.again && !marked.hold, "those before a marked one go first");
        assert!(step(0, 1, 0, false).mark && !step(0, 1, 0, false).send);
        for kind in [2, 3, 4] {
            assert!(step(kind, 0, 1, false).send && step(kind, 0, 1, false).own && !step(kind, 0, 0, true).send);
        }
    }
}
