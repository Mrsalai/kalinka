//! Where the engine's material constants lie (`LARP_NATIVE_BUFFERS=1`).
//!
//! The pool hands out units of 16 bytes (`000F9F00`), the step a constant
//! buffer view has on the console. On a PC it is 256, so nearly every draw
//! had its material's block copied to an aligned place first. The pool's
//! own bookkeeping allows any start: a bit a unit, set while it is free,
//! and a cursor whose change takes everything up to it; a block is freed by
//! its own size (`04FB0330`). So only the choice of the start is ours: the
//! next free run from the cursor on that starts on 256 bytes. With none
//! left the engine's function chooses, as before.
//!
//! Why no lock is needed: the engine's own functions take none. The cursor
//! changes hands by one compare-exchange, so units up to its new place belong
//! to one caller only, and only that caller clears their bits. A free sets
//! bits of units its block alone held. Both are locked instructions on single
//! words, here as in the engine, so either side's change is whole for the other.

//!
//! A block freed is free at once if its material was last used three of the
//! engine's frames ago, or within two frames (`04FB0200`); after that only
//! the cursor's way round the pool keeps it from its next owner, and places
//! on 256 bytes make that way shorter. `LARP_MATERIAL_POOL=count` counts
//! blocks taken while submissions from before their return still run;
//! `LARP_MATERIAL_POOL=engine` leaves the placing to the engine.

use larp_gpu::faults::{self, Mode, N, Switch};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::{AcqRel, Acquire, Relaxed}};

/// `allocate(out, size) -> address`, with `{address, 0}` in `out`; three
/// pushes (r15, r14, r12).
const ALLOCATE: (usize, &[u8]) = (0xF_9F00, &[0x41, 0x57, 0x41, 0x56, 0x41, 0x54]);
/// `free(address, size, align)`: `lea rax, [rdx + r8 - 1]; neg r8`.
const FREE: (usize, &[u8]) = (0x4FB_0330, &[0x4A, 0x8D, 0x44, 0x02, 0xFF, 0x49, 0xF7, 0xD8]);
/// The pool's address, the cursor (a unit), the bits (a pointer), the units.
const BASE: usize = 0x760_E158;
const CURSOR: usize = 0x760_E168;
const BITS: usize = 0x760_E170;
const UNITS: usize = 0x760_E17C;

const UNIT: u64 = 16;
/// Units from one possible start to the next.
const STEP: u32 = 16;

static IMAGE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static PLACED: AtomicU64 = AtomicU64::new(0);
static LEFT: AtomicU64 = AtomicU64::new(0);
static ORIGINAL_FREE: AtomicUsize = AtomicUsize::new(0);

/// By unit, the submission last begun when it was freed, and one (0: never
/// freed, or taken since).
static FREED: OnceLock<Box<[AtomicU32]>> = OnceLock::new();

/// The units of `size` bytes at `address` in the pool at `base`.
fn units_at(base: u64, address: u64, size: u64) -> std::ops::Range<usize> {
    let first = (address.wrapping_sub(base) / UNIT) as usize;
    first..first.saturating_add(size.div_ceil(UNIT) as usize)
}

fn note_freed(freed: &[AtomicU32], units: std::ops::Range<usize>, started: u64) {
    for unit in freed.get(units).into_iter().flatten() {
        unit.store((started as u32).wrapping_add(1).max(1), Relaxed);
    }
}

/// Whether `units` held a block before, and whether a submission begun by
/// its return is not among the `finished`. Forgets it.
fn taken_again(freed: &[AtomicU32], units: std::ops::Range<usize>, finished: u64) -> (bool, bool) {
    let (mut before, mut early) = (false, false);
    for unit in freed.get(units).into_iter().flatten() {
        let at = unit.swap(0, Relaxed);
        before |= at != 0;
        early |= at != 0 && (at.wrapping_sub(1).wrapping_sub(finished as u32) as i32) > 0;
    }
    (before, early)
}

/// The pool's address, and the notes of what was freed once it stands.
fn notes() -> Option<(u64, &'static [AtomicU32])> {
    let image = IMAGE.load(Relaxed);
    // SAFETY: the pool's globals in this image, as in [`allocate`].
    let (base, count) = unsafe { (((image + BASE) as *const u64).read(), ((image + UNITS) as *const u32).read()) };
    if base == 0 || count == 0 || count > 1 << 24 {
        return None;
    }
    Some((base, FREED.get_or_init(|| (0..count).map(|_| AtomicU32::new(0)).collect())))
}

extern "system" fn free(address: u64, size: u64, align: u64) {
    // Ahead of the engine's: from its first bit on the block can be taken.
    if let Some((base, freed)) = notes() {
        note_freed(freed, units_at(base, address, size.next_multiple_of(align.max(1))), faults::submissions().0);
    }
    // SAFETY: the function as it was.
    let original: extern "system" fn(u64, u64, u64) = unsafe { std::mem::transmute(ORIGINAL_FREE.load(Acquire)) };
    original(address, size, align);
}

fn check_taken(address: u64, size: u64) {
    if !faults::mode(Switch::MaterialPool).counts() {
        return;
    }
    if let Some((base, freed)) = notes() {
        let (before, early) = taken_again(freed, units_at(base, address, size), faults::submissions().1);
        faults::add(N::MaterialTaken, before.into());
        faults::add(N::MaterialTakenEarly, early.into());
    }
}

/// The first free run of `units` in `[from, to)` that starts `phase` past a
/// multiple of [`STEP`].
fn free_run(bits: &[AtomicU32], from: u32, to: u32, units: u32, phase: u32) -> Option<u32> {
    let mut start = from + (phase + STEP - from % STEP) % STEP;
    'starts: while start.checked_add(units)? <= to {
        let (mut at, end) = (start, start + units);
        while at < end {
            let n = (32 - at % 32).min(end - at);
            let mask = (u32::MAX >> (32 - n)) << (at % 32);
            let held = !bits.get(at as usize / 32)?.load(Relaxed) & mask;
            if held != 0 {
                // Nothing starts before the last unit held here ends.
                let past = at / 32 * 32 + (32 - held.leading_zeros());
                start = past + (phase + STEP - past % STEP) % STEP;
                continue 'starts;
            }
            at += n;
        }
        return Some(start);
    }
    None
}

/// Takes `units` from the pool whose cursor is `cursor`.
fn take(bits: &[AtomicU32], cursor: &AtomicU32, count: u32, units: u32, phase: u32) -> Option<u32> {
    loop {
        let from = cursor.load(Acquire);
        let start = free_run(bits, from.min(count), count, units, phase)
            .or_else(|| free_run(bits, 0, count.min(from.saturating_add(units + STEP)), units, phase))?;
        let end = start + units;
        // The cursor's change takes the run, as in the engine's function:
        // whoever else looked from the same place looks again.
        if cursor.compare_exchange(from, if end < count { end } else { 0 }, AcqRel, Relaxed).is_err() {
            continue;
        }
        let mut at = start;
        while at < end {
            let n = (32 - at % 32).min(end - at);
            bits[at as usize / 32].fetch_and(!((u32::MAX >> (32 - n)) << (at % 32)), AcqRel);
            at += n;
        }
        return Some(start);
    }
}

extern "system" fn allocate(out: *mut [u64; 2], size: u64) -> u64 {
    let image = IMAGE.load(Relaxed);
    let units = (size as u32).wrapping_add(15) >> 4;
    // SAFETY: the pool's globals in this image, laid out before the first
    // material is made; the cursor and the bits are only changed by locked
    // instructions.
    let (base, cursor, count, bits) = unsafe {
        let count = ((image + UNITS) as *const u32).read();
        let words = ((image + BITS) as *const usize).read();
        let bits: &[AtomicU32] = if words == 0 || count > 1 << 30 {
            &[]
        } else {
            std::slice::from_raw_parts(words as *const AtomicU32, count.div_ceil(32) as usize)
        };
        (((image + BASE) as *const u64).read(), &*((image + CURSOR) as *const AtomicU32), count, bits)
    };
    let phase = ((256 - base % 256) % 256 / UNIT) as u32;
    let engine = faults::mode(Switch::MaterialPool) == Mode::On;
    let start = if engine || units == 0 || base % UNIT != 0 { None } else { take(bits, cursor, count, units, phase) };
    let Some(start) = start else {
        LEFT.fetch_add(1, Relaxed);
        // SAFETY: the function as it was.
        let original: extern "system" fn(*mut [u64; 2], u64) -> u64 =
            unsafe { std::mem::transmute(ORIGINAL.load(Acquire)) };
        let end = original(out, size);
        // SAFETY: what the engine's function wrote there.
        check_taken(unsafe { (*out)[0] }, u64::from(units) * UNIT);
        return end;
    };
    let address = base + u64::from(start) * UNIT;
    // SAFETY: the caller's room for the result.
    unsafe { out.write([address, 0]) };
    check_taken(address, u64::from(units) * UNIT);
    let n = PLACED.fetch_add(1, Relaxed) + 1;
    if n.is_power_of_two() && n >= 1 << 12 {
        let free: u64 = bits.iter().map(|b| u64::from(b.load(Relaxed).count_ones())).sum();
        tracing::info!(
            placed = n,
            left_to_the_engine = LEFT.load(Relaxed),
            pool_mb = (u64::from(count) * UNIT) >> 20,
            free_mb = (free * UNIT) >> 20,
            "material constants: on 256 bytes"
        );
    }
    address
}

/// Puts ours in place of the engine's in the image at `base`. Call before
/// the title runs.
pub fn install(hash: &str, base: usize) {
    if !larp_hle::nativebuf::on() || !hash.eq_ignore_ascii_case(crate::flush::BUILD) {
        return;
    }
    IMAGE.store(base, Relaxed);
    // SAFETY: an offset of this exact image, whose bytes are compared first;
    // no title code runs yet.
    match unsafe { larp_loader::detour(base + ALLOCATE.0, ALLOCATE.1, &[], allocate as *const () as usize, &ORIGINAL) } {
        Ok(()) => tracing::info!("material constants: placed on 256 bytes (title+{:#x})", ALLOCATE.0),
        Err(e) => tracing::error!("material constants: title+{:#x} not hooked: {e}", ALLOCATE.0),
    }
    if faults::mode(Switch::MaterialPool).counts() {
        // SAFETY: as above; the two instructions are whole and hold no branch.
        match unsafe { larp_loader::detour(base + FREE.0, FREE.1, &[], free as *const () as usize, &ORIGINAL_FREE) } {
            Ok(()) => tracing::info!("material constants: blocks freed are noted (title+{:#x})", FREE.0),
            Err(e) => tracing::error!("material constants: title+{:#x} not hooked: {e}", FREE.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_taken_before_its_submissions_end_is_early() {
        let freed: Vec<_> = (0..64).map(|_| AtomicU32::new(0)).collect();
        assert_eq!(units_at(0x1000, 0x1100, 0x28), 16..19);
        note_freed(&freed, 16..19, 7);
        assert_eq!(taken_again(&freed, 0..16, 0), (false, false));
        assert_eq!(taken_again(&freed, 18..32, 6), (true, true));
        assert_eq!(taken_again(&freed, 18..32, 6), (false, false), "asked once");
        assert_eq!(taken_again(&freed, 16..32, 7), (true, false));
        // Past the end of the pool nothing is noted.
        note_freed(&freed, 60..70, 7);
        assert_eq!(taken_again(&freed, 60..64, 0), (false, false));
    }

    fn pool(words: &[u32]) -> Vec<AtomicU32> {
        words.iter().map(|&w| AtomicU32::new(w)).collect()
    }

    #[test]
    fn a_run_starts_on_a_step_and_skips_what_is_held() {
        let all = pool(&[u32::MAX; 4]);
        assert_eq!(free_run(&all, 0, 128, 5, 0), Some(0));
        assert_eq!(free_run(&all, 1, 128, 5, 0), Some(16));
        assert_eq!(free_run(&all, 1, 128, 5, 4), Some(4));
        assert_eq!(free_run(&all, 113, 128, 5, 0), None);
        // Unit 17 held, then unit 40.
        let some = pool(&[!(1 << 17), !(1 << 8), u32::MAX, u32::MAX]);
        assert_eq!(free_run(&some, 1, 128, 5, 0), Some(32));
        assert_eq!(free_run(&some, 1, 128, 20, 0), Some(48));
        assert_eq!(free_run(&some, 1, 64, 20, 0), None);
    }

    #[test]
    fn taking_holds_the_run_moves_the_cursor_and_wraps() {
        let bits = pool(&[u32::MAX; 4]);
        let cursor = AtomicU32::new(100);
        assert_eq!(take(&bits, &cursor, 128, 16, 0), Some(112));
        assert_eq!(cursor.load(Relaxed), 0);
        assert_eq!(take(&bits, &cursor, 128, 40, 0), Some(0));
        assert_eq!(cursor.load(Relaxed), 40);
        assert_eq!([0, 1, 3].map(|i| bits[i].load(Relaxed)), [0, 0xFFFF_FF00, 0x0000_FFFF]);
        // Full from the cursor on: found before it, once freed there.
        bits[2].store(0, Relaxed);
        bits[1].store(0, Relaxed);
        bits[3].store(0, Relaxed);
        assert_eq!(take(&bits, &cursor, 128, 3, 0), None);
        bits[0].store(0x00FF_0000, Relaxed);
        assert_eq!(take(&bits, &cursor, 128, 3, 0), Some(16));
        assert_eq!(bits[0].load(Relaxed), 0x00F8_0000);
        assert_eq!(cursor.load(Relaxed), 19);
    }

    #[test]
    fn threads_never_share_a_unit() {
        let bits = pool(&[u32::MAX; 4096]);
        let cursor = AtomicU32::new(0);
        let taken: Vec<(u32, u32)> = std::thread::scope(|s| {
            let t: Vec<_> = (0..8u32)
                .map(|k| {
                    let (bits, cursor) = (&bits, &cursor);
                    s.spawn(move || {
                        (0..400u32).filter_map(|i| {
                            let units = 1 + (i * 7 + k * 13) % 30;
                            take(bits, cursor, 4096 * 32, units, 0).map(|at| (at, units))
                        }).collect::<Vec<_>>()
                    })
                })
                .collect();
            t.into_iter().flat_map(|t| t.join().unwrap()).collect()
        });
        assert_eq!(taken.len(), 3200);
        let mut sorted = taken;
        sorted.sort_unstable();
        assert!(sorted.windows(2).all(|w| w[0].0 + w[0].1 <= w[1].0));
        assert!(sorted.iter().all(|t| t.0 % STEP == 0));
    }
}
