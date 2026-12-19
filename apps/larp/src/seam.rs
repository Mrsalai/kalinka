//! Functions of the engine's platform layer that do little but tell the
//! device one thing, replaced by ours (`LARP_NATIVE_SEAM=1`), so that no call
//! of theirs reaches the console's interface. Which ones are left is what
//! `LARP_CALL_MAP` counts.
//!
//! [`SITES`] is the one place that names them. Each of ours is a plain
//! function with the engine's signature that works out what there is to tell
//! ([`Told`]) and does it. It needs nothing of the code it replaces, so it can
//! be linked in its place as well as hooked; the original is called only by
//! `LARP_NATIVE_SEAM=check`, which runs it and compares what it told the
//! device with what ours would have.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Acquire, Ordering::Relaxed};

use larp_hle::native::told::{self, Told};

use crate::compute::{engine, get, put};

/// A function of the engine's and ours for it.
struct Site {
    name: &'static str,
    at: usize,
    /// Its first instructions, for the hook alone.
    entry: &'static [u8],
    ours: *const (),
    /// The engine's, compared with ours.
    compared: *const (),
}

// SAFETY: names, offsets and the addresses of functions, never written.
unsafe impl Sync for Site {}

static SITES: [Site; 4] = [
    Site {
        name: "unordered views of frame memory",
        at: 0xA7_1DE0,
        // push r15, r14, rsi, rdi, rbp, rbx; sub rsp, 98h
        entry: &[0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xEC, 0x98, 0, 0, 0],
        ours: unordered as *const (),
        compared: unordered_compared as *const (),
    },
    Site {
        name: "constants put in a global table",
        at: 0x4E3_1BB0,
        // push r14, rsi, rdi, rbx; sub rsp, A8h
        entry: &[0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x81, 0xEC, 0xA8, 0, 0, 0],
        ours: global_constants as *const (),
        compared: global_constants_compared as *const (),
    },
    Site {
        name: "shader views at an address",
        at: 0x4EC_C800,
        // push rsi; sub rsp, 20h; mov rsi, r8
        entry: &[0x56, 0x48, 0x83, 0xEC, 0x20, 0x4C, 0x89, 0xC6],
        ours: shader as *const (),
        compared: shader_compared as *const (),
    },
    Site {
        name: "records published",
        at: 0x4EC_C830,
        // sub rsp, 28h; mov r9, rcx; test edx, edx
        entry: &[0x48, 0x83, 0xEC, 0x28, 0x49, 0x89, 0xC9, 0x85, 0xD2],
        ours: publish as *const (),
        compared: publish_compared as *const (),
    },
];
static ORIGINAL: [AtomicUsize; SITES.len()] = [const { AtomicUsize::new(0) }; SITES.len()];
/// Calls compared and calls that differ.
static COUNTS: [[AtomicU64; 2]; SITES.len()] = [const { [const { AtomicU64::new(0) }; 2] }; SITES.len()];

/// Ours for the engine's function `SITES[$i]`, and that one compared with it.
/// `$plan` says what to tell the device, and leaves the context as the
/// engine's function does (again, behind that one).
macro_rules! ours {
    ($i:expr, $ours:ident, $compared:ident, ($($a:ident: $t:ty),*), $plan:expr) => {
        pub(crate) extern "system" fn $ours($($a: $t),*) {
            // SAFETY: called as the engine calls its function.
            unsafe { $plan }.into_iter().flatten().for_each(Told::run);
        }
        extern "system" fn $compared($($a: $t),*) {
            // SAFETY: as above; the function as it was has the same arguments.
            unsafe {
                let original: extern "system" fn($($t),*) = std::mem::transmute(ORIGINAL[$i].load(Acquire));
                let theirs = told::listen(|| original($($a),*));
                compare($i, &theirs, $plan);
            }
        }
    };
}

/// At most two things told.
type Plan = [Option<Told>; 2];

fn compare(i: usize, theirs: &[Told], ours: Plan) {
    let ours: Vec<_> = ours.into_iter().flatten().collect();
    let n = COUNTS[i][0].fetch_add(1, Relaxed) + 1;
    if !Told::same(theirs, &ours) && COUNTS[i][1].fetch_add(1, Relaxed) < 12 {
        tracing::warn!("native seam: {} told otherwise: ours {ours:x?}, the engine's {theirs:x?}", SITES[i].name);
    }
    if n.is_power_of_two() || n.is_multiple_of(50_000) {
        tracing::info!("native seam: {} compared {n}, differ {}", SITES[i].name, COUNTS[i][1].load(Relaxed));
    }
}

/// The console's description of a buffer of `bytes`.
fn buffer(bytes: u64, flags: u32) -> [u32; 14] {
    [1, 0, 0, 0, bytes as u32, (bytes >> 32) as u32, 1, 0x1_0001, 0, 1, 0, 1, flags, 0]
}

/// From a context's holder to what it keeps of unordered views: an object of
/// its own for every slot, the slots' pointers, and what changed.
const VIEWS: usize = 0x2_E020;
const VIEW_SLOTS: usize = 0xEDC0;
const CHANGED: usize = 0x1_2760;

unsafe fn unordered_plan(holder: usize, slot: u32, address: u64, bytes: u64, stride: u64, format: u8) -> Plan {
    const RAW: u8 = 0x27;
    // SAFETY: the holder of this thread's context, with the objects and slots
    // it has for every number.
    unsafe {
        let each = if stride != 0 { stride as u32 } else { crate::frameviews::bits(format) >> 3 };
        let elements = if each == 0 { 1 } else { (bytes / u64::from(each)) as u32 };
        let number = (slot & 0xFFFF) as usize >> 2;
        let object = holder + VIEWS + 32 * number;
        put(holder + 8 * number - VIEW_SLOTS, object);
        put(holder - CHANGED, get::<u64>(holder - CHANGED) | 0x10 << (slot & 3));
        let mut view = [0u32; 16];
        (view[0], view[1]) = (u32::from(format), 1);
        (view[4], view[5], view[8]) = (elements, stride as u32, u32::from(format == RAW && stride == 0));
        (view[10], view[11]) = (address as u32, (address >> 32) as u32);
        // (A buffer that unordered views may show.)
        [Some(Told::Placed { unordered: true, resource: buffer(bytes, 0x2_0004), view, slot: get(object + 0x18) }), None]
    }
}
ours!(0, unordered, unordered_compared, (holder: usize, slot: u32, address: u64, bytes: u64, stride: u64, format: u8),
    unordered_plan(holder, slot, address, bytes, stride, format));

/// The bytes of a record in a heap, and from a view's record to the one of
/// the sampler heap the card reads.
const RECORD: usize = 0x75E_7000;
const TO_SAMPLERS: usize = 0x75E_7010;
/// A slot for each thread to make a view in.
const SCRATCH: usize = 0x75E_75A0;

/// `block`: the thread's, of the title's own storage.
unsafe fn global_constants_plan(block: usize, table: usize, entry: usize, address: u64) -> Plan {
    /// The bytes of the constants every shader has.
    const BYTES: u32 = 0x7FC;
    // SAFETY: a table object and an entry of its layout, as the engine has them.
    unsafe {
        let thread = usize::from(get::<u8>(block + 0x1294)) + (get::<u32>(block + 0x12D8) >> 2 & 1) as usize;
        let scratch: u64 = get(engine(SCRATCH) + 8 * thread);
        let address = crate::frameviews::on_card(address);
        let mut view = [0u32; 16];
        (view[1], view[2], view[6], view[7]) = (1, 0x1688, 1, BYTES);
        (view[10], view[11]) = (address as u32, (address >> 32) as u32);
        let place = u32::from(get::<u16>(entry + 2) & 0x3FF).wrapping_mul(get(engine(RECORD)));
        [
            Some(Told::Placed { unordered: false, resource: buffer(u64::from(BYTES), 0), view, slot: scratch }),
            Some(Told::Copied { to: get::<u64>(table + 0x10).wrapping_add(u64::from(place)), from: scratch, kind: 0 }),
        ]
    }
}
ours!(1, global_constants, global_constants_compared, (table: usize, entry: usize, address: u64),
    global_constants_plan(crate::hooks::title_tls_block(), table, entry, address));

// (Behind it the engine writes the record out of the CPU's cache, by the next
// function; the layer has no card that reads the console's records.)
ours!(2, shader, shader_compared, (resource: *const [u32; 14], view: *const [u32; 16], slot: u64),
    [Some(Told::Placed { unordered: false, resource: *resource, view: *view, slot }), None] as Plan);

unsafe fn publish_plan(slot: u64, sampler: u32) -> Plan {
    // SAFETY: a global of this image.
    let to = || slot.wrapping_add(unsafe { get(engine(TO_SAMPLERS)) });
    [(sampler != 0).then(|| Told::Copied { to: to(), from: slot, kind: 1 }), None]
}
ours!(3, publish, publish_compared, (slot: u64, sampler: u32), publish_plan(slot, sampler));

/// Replaces them in the image at `base` if the run asked for it. Call before
/// the title runs.
pub fn install(hash: &str, base: usize) {
    let check = match std::env::var("LARP_NATIVE_SEAM").as_deref().map(str::trim) {
        Ok("1") => false,
        Ok("check") => true,
        _ => return,
    };
    if !hash.eq_ignore_ascii_case(crate::flush::BUILD) {
        tracing::warn!("native seam: the engine's functions stay, another build");
        return;
    }
    crate::compute::based(base);
    let hooks = SITES.iter().map(|s| (s.at, s.entry, if check { s.compared } else { s.ours } as usize));
    crate::draws::replace(base, hooks.zip(&ORIGINAL));
    tracing::info!("native seam: {} functions, {}", SITES.len(), if check { "compared" } else { "ours" });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::enginetest::{BASE, Dice, World, image, same};

    extern "system" fn placed<const UNORDERED: bool>(_: usize, resource: *const [u32; 14], view: *const [u32; 16], slot: u64) {
        // SAFETY: the engine's two descriptions.
        let (resource, view) = unsafe { (*resource, *view) };
        say_told(Told::Placed { unordered: UNORDERED, resource, view, slot });
    }
    extern "system" fn copied(_: usize, n: u32, to: u64, from: u64, kind: u32) {
        assert_eq!(n, 1);
        say_told(Told::Copied { to, from, kind });
    }
    thread_local! {
        static TOLD: std::cell::RefCell<Vec<Told>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    fn say_told(told: Told) {
        // (The engine's code runs with a thread's storage made here.)
        let before = storage(REAL.load(Relaxed));
        std::hint::black_box(|| TOLD.with_borrow_mut(|t| t.push(told)))();
        storage(before);
    }
    static REAL: AtomicUsize = AtomicUsize::new(0);
    /// Gives the thread the storage array at `to`; the one it had.
    #[inline(never)]
    fn storage(to: usize) -> usize {
        let was: usize;
        // SAFETY: the pointer to the calling thread's storage array, which is
        // the thread's own or a copy with the first block ours.
        unsafe { std::arch::asm!("mov {0}, gs:[0x58]", "mov gs:[0x58], {1}", out(reg) was, in(reg) to, options(nostack)) };
        was
    }

    #[test]
    #[ignore = "needs the title's program (LARP_TEST_IMAGE)"]
    fn what_the_device_is_told_is_the_engines() {
        let Some(()) = image() else { return };
        let (mut w, mut dice) = (World::new(), Dice(9));
        let mut seen = [0u32; 5];
        for case in 0..40_000 {
            w.clear();
            // SAFETY: the engine's functions and ours with objects made as they need them.
            unsafe {
                w.begin(&mut dice);
                let holder = w.context() + 0x1_2780;
                let (device, methods) = (w.make(0x40), w.make(0x400));
                put(device, methods);
                put(device + 0x18, 1u8);
                put(methods + 0x230, placed::<false> as *const () as usize);
                put(methods + 0x238, placed::<true> as *const () as usize);
                put(methods + 0xC0, copied as *const () as usize);
                put(engine(0x875_9D00), device);
                put(engine(RECORD), 32u32);
                put(engine(TO_SAMPLERS), 0x100_0000u64);
                let address = 0x10_0000 + 16 * u64::from(dice.roll(0x1_0000));
                let which = case % 4;
                let (theirs, ours): (Box<dyn Fn()>, Box<dyn Fn() -> Plan>) = match which {
                    0 => {
                        // (Numbers whose objects lie in the memory made here.)
                        let number = dice.roll(0x80);
                        let slot = number << 2 | dice.roll(4) | dice.roll(2) << 16;
                        put(holder + VIEWS + 32 * number as usize + 0x18, 0x5000_0000u64 + u64::from(number));
                        put(holder - CHANGED, u64::from(dice.roll(1 << 20)));
                        let bytes = 1 + u64::from(dice.roll(0x1_0000));
                        let stride = if dice.roll(2) == 0 { 0 } else { u64::from(1 + dice.roll(64)) };
                        let format = [0x27, 0, 1, 0x1C, 0x2A, 0x3D, 0x90][dice.roll(7) as usize];
                        seen[usize::from(stride != 0)] += 1;
                        let f: extern "system" fn(usize, u32, u64, u64, u64, u8) = std::mem::transmute(BASE + SITES[0].at);
                        (Box::new(move || f(holder, slot, address, bytes, stride, format)), Box::new(move || unordered_plan(holder, slot, address, bytes, stride, format)))
                    }
                    1 => {
                        let (table, entry, block) = (w.make(0x20), w.make(8), w.make(0x1400));
                        // (Made for this thread already, as the guard asks.)
                        let array = w.make(0x400);
                        let guard = w.make(0x10);
                        put(guard + 8, 1u8);
                        put(array, block);
                        let index: u32 = 0x20;
                        put(engine(0x6E0_8B2C), index);
                        put(array + 8 * index as usize, guard);
                        put(block + 0x1294, dice.roll(6) as u8);
                        put(block + 0x12D8, dice.roll(16));
                        (0..8).for_each(|i| put(engine(SCRATCH) + 8 * i, 0x6000_0000u64 + 32 * i as u64));
                        put(table + 0x10, 0x6100_0000u64);
                        put(entry, dice.roll(u32::MAX));
                        put(engine(0x9E1_DAC0), if dice.roll(2) == 0 { [0x10_0000u64, 0x8_0000, 0x60_0000_0000] } else { [0; 3] });
                        seen[2] += 1;
                        let f: extern "system" fn(usize, usize, u64) = std::mem::transmute(BASE + SITES[1].at);
                        (
                            Box::new(move || {
                                REAL.store(storage(array), Relaxed);
                                f(table, entry, address);
                                storage(REAL.load(Relaxed));
                            }),
                            Box::new(move || global_constants_plan(block, table, entry, address)),
                        )
                    }
                    2 => {
                        let (resource, view) = (w.make(56), w.make(64));
                        (0..14).for_each(|i| put(resource + 4 * i, dice.roll(u32::MAX)));
                        (0..16).for_each(|i| put(view + 4 * i, dice.roll(u32::MAX)));
                        // A record in memory, as the engine writes it out of the cache.
                        let slot = w.make(64) as u64;
                        seen[3] += 1;
                        let f: extern "system" fn(usize, usize, u64) = std::mem::transmute(BASE + SITES[2].at);
                        (
                            Box::new(move || f(resource, view, slot)),
                            Box::new(move || [Some(Told::Placed { unordered: false, resource: get(resource), view: get(view), slot }), None]),
                        )
                    }
                    _ => {
                        let (slot, sampler) = (w.make(64) as u64, dice.roll(3));
                        seen[4] += 1;
                        let f: extern "system" fn(u64, u32) = std::mem::transmute(BASE + SITES[3].at);
                        (Box::new(move || f(slot, sampler)), Box::new(move || publish_plan(slot, sampler)))
                    }
                };
                if which != 1 {
                    REAL.store(real(), Relaxed);
                }
                let mut told = [Vec::new(), Vec::new()];
                let [a, b] = &mut told;
                same(&mut w, &(case, which), || { theirs(); *a = TOLD.take() }, || *b = ours().into_iter().flatten().collect());
                assert!(Told::same(&told[0], &told[1]), "{case} {which}: theirs {:x?}\nours {:x?}", told[0], told[1]);
                assert_eq!(told[0].len(), match which { 1 => 2, 3 => told[1].len(), _ => 1 });
            }
        }
        println!("seam: unordered views by format and by stride, global constants, shader views, records {seen:?}, all the same");
    }
    fn real() -> usize {
        let at: usize;
        // SAFETY: reads the pointer alone.
        unsafe { std::arch::asm!("mov {}, gs:[0x58]", out(reg) at, options(nostack, readonly, preserves_flags)) };
        at
    }

    #[test]
    fn every_site_is_named_once() {
        let mut at: Vec<_> = SITES.iter().map(|s| s.at).collect();
        at.sort_unstable();
        at.dedup();
        assert_eq!(at.len(), SITES.len());
        assert!(SITES.iter().all(|s| s.entry.len() >= 5 && s.ours != s.compared));
    }
}
