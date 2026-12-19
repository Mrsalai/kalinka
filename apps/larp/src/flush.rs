//! The title's two binding flushes, hooked for the flush log
//! (`larp_gpu::flushlog`, `LARP_FLUSH_LOG`). Every dispatch on a graphics
//! context goes through the first, every draw through the second.
//!
//! And the two functions that write the tables of the global blocks, for the
//! native slot numbers (`larp_gpu::slotwords`): `04FD29E0(context, table
//! object)` fills one from the context's slots, called by the three functions
//! that rewrite a block (`004D5880`, `00102830`, `00123950`); `04E31B30(table
//! object, id, view)` puts one entry in place after it.

use std::sync::atomic::{AtomicUsize, Ordering};

use larp_hle::flushlog::{COMPUTE, GRAPHICS};

/// BLAKE3 of the one build these offsets are for (Series X 1.0.2.1).
pub(crate) const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
/// `flush(context)` before a dispatch, direct or indirect.
const COMPUTE_FLUSH: usize = 0x248_C2A0;
/// `tables(context, dirty bits)`: tables, root views and constants of draws.
const GRAPHICS_TABLES: usize = 0x3_2130;
/// Both begin with eight pushes; the first four (r15, r14, r13, r12).
const ENTRY: [u8; 8] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54];
/// Where the context keeps the program bound for each.
const PROGRAM_AT: [usize; 2] = [0x10, 0x1_2328];

/// `fill(context, table object)`; five pushes (r15, r14, r12, rsi, rdi).
const GLOBAL_FILL: (usize, &[u8]) = (0x4FD_29E0, &[0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57]);
/// `put(table object, id, view)`; two pushes, the layout's load and its mask.
const GLOBAL_PUT: (usize, &[u8]) = (0x4E3_1B30, &[0x56, 0x53, 0x48, 0x8B, 0x41, 0x08, 0x48, 0x83, 0xE0, 0xFC]);

/// `allocate(context, size, alignment) -> address` of the heap's pages that
/// live for a frame, below every wrapper: on graphics and compute contexts,
/// and the one with no alignment but its own 16 bytes. Their first pushes.
const FRAME_ALLOCATORS: [(usize, &[u8]); 3] = [
    (0x4D9_F450, &[0x41, 0x57, 0x41, 0x56, 0x56, 0x57]),
    (0x4E3_2460, &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54]),
    (0x517_A480, &[0x41, 0x57, 0x41, 0x56, 0x41, 0x54]),
];
static ALLOCATORS: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];
static BASE: AtomicUsize = AtomicUsize::new(0);

/// The part of the graphics heap at `at`: one of the frame heaps (their
/// buffers at `077AE1D0`, sizes at `077AE260`), the pool for good
/// (`077AE390`), or the pages of [`FRAME_ALLOCATORS`].
fn heap_part(at: u64) -> Option<&'static str> {
    const FRAME: [[&str; 2]; 6] = [
        ["frame heap 0, on 256", "frame heap 0, off 256"],
        ["frame heap 1, on 256", "frame heap 1, off 256"],
        ["frame heap 2, on 256", "frame heap 2, off 256"],
        ["frame heap 3, on 256", "frame heap 3, off 256"],
        ["frame heap 4, on 256", "frame heap 4, off 256"],
        ["frame heap 5, on 256", "frame heap 5, off 256"],
    ];
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: globals of this image, plain numbers once the title made them.
    let word = |at: usize| unsafe { ((base + at) as *const u64).read_volatile() };
    // SAFETY: as above.
    let half = |at: usize| u64::from(unsafe { ((base + at) as *const u32).read_volatile() });
    let off = usize::from(at % 256 != 0);
    for (i, names) in FRAME.iter().enumerate() {
        let size = half(0x77A_E260 + 4 * i);
        let buffers = (0..3).map(|k| word(0x77A_E1D0 + 0x18 * i + 8 * k));
        if buffers.into_iter().any(|b| b != 0 && at >= b && at < b + size) {
            return Some(names[off]);
        }
    }
    let within = |from: usize, len: usize| at >= word(from) && at < word(from).wrapping_add(word(len));
    if within(0x77A_E390, 0x77A_E398) {
        return Some(["gpupool, on 256", "gpupool, off 256"][off]);
    }
    within(0x75D_F1B8, 0x75D_F1D0).then_some(["frame pages, on 256", "frame pages, off 256"][off])
}

extern "system" fn frame_allocate<const KIND: usize>(context: u64, size: u64, alignment: u64, d: u64) -> u64 {
    // SAFETY: the function as it was, three integers; the last is passed on.
    let original: extern "system" fn(u64, u64, u64, u64) -> u64 =
        unsafe { std::mem::transmute(ALLOCATORS[KIND].load(Ordering::Acquire)) };
    let at = original(context, size, alignment, d);
    larp_hle::ledger::made(larp_hle::ledger::TRANSIENT, at, size & 0xFFFF_FFFF, || {
        format!("{} alignment {:#x}", ["graphics,", "compute,", "fixed,"][KIND], if KIND == 2 { 16 } else { alignment as u32 })
    });
    at
}

/// Enters the per-frame heap's allocations in the memory ledger, if it is on.
pub fn install_ledger(hash: &str, base: usize) {
    if !larp_hle::ledger::on() || !hash.eq_ignore_ascii_case(BUILD) {
        return;
    }
    BASE.store(base, Ordering::Relaxed);
    larp_hle::ledger::parts(heap_part);
    let hooks = [
        frame_allocate::<0> as *const () as usize,
        frame_allocate::<1> as *const () as usize,
        frame_allocate::<2> as *const () as usize,
    ];
    for (((at, entry), hook), original) in FRAME_ALLOCATORS.into_iter().zip(hooks).zip(&ALLOCATORS) {
        // SAFETY: offsets of this exact image, whose bytes are compared
        // first; no title code runs yet.
        match unsafe { larp_loader::detour(base + at, entry, &[], hook, original) } {
            Ok(()) => tracing::info!("memory ledger: hooked title+{at:#x}"),
            Err(e) => tracing::error!("memory ledger: title+{at:#x} not hooked: {e}"),
        }
    }
}

static ORIGINAL: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static GLOBALS: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];

extern "system" fn global_table<const PUT: usize>(a: u64, b: u64, c: u64, d: u64) -> u64 {
    // SAFETY: the function as it was, two or three integers; the rest are passed on.
    let original: extern "system" fn(u64, u64, u64, u64) -> u64 =
        unsafe { std::mem::transmute(GLOBALS[PUT].load(Ordering::Acquire)) };
    let result = original(a, b, c, d);
    let (context, object) = if PUT == 0 { (Some(a), b) } else { (None, a) };
    // SAFETY: the function's own arguments, right after it, on its thread.
    unsafe { larp_hle::slotwords::global_filled(context, object) };
    result
}

extern "system" fn flush<const KIND: usize>(context: u64, b: u64, c: u64, d: u64) -> u64 {
    // SAFETY: the function as it was; it takes at most two integers, the
    // others are passed on as they came.
    let original: extern "system" fn(u64, u64, u64, u64) -> u64 =
        unsafe { std::mem::transmute(ORIGINAL[KIND].load(Ordering::Acquire)) };
    // SAFETY: the context the title flushes, on its thread.
    let program = unsafe { ((context as usize + PROGRAM_AT[KIND]) as *const u64).read() };
    larp_hle::flushlog::flush(KIND, program, || original(context, b, c, d))
}

/// Hooks both in the image at `base` if the run asked for the log. Call
/// before the title runs.
pub fn install(hash: &str, base: usize) {
    if !larp_hle::flushlog::on() && !larp_hle::slotwords::fills() {
        return;
    }
    if !hash.eq_ignore_ascii_case(BUILD) {
        tracing::warn!("flush log: no hooks for this build");
        return;
    }
    if larp_hle::slotwords::fills() {
        // (`crate::seam` has the fill itself, and tells its numbers.)
        for (i, ((at, entry), hook)) in [
            (GLOBAL_FILL, global_table::<0> as *const () as usize),
            (GLOBAL_PUT, global_table::<1> as *const () as usize),
        ]
        .into_iter()
        .enumerate()
        .skip(usize::from(crate::seam::way() != crate::seam::Way::Off))
        {
            // SAFETY: as below.
            match unsafe { larp_loader::detour(base + at, entry, &[], hook, &GLOBALS[i]) } {
                Ok(()) => tracing::info!("slot numbers: hooked title+{at:#x}"),
                Err(e) => tracing::error!("slot numbers: title+{at:#x} not hooked: {e}"),
            }
        }
    }
    if !larp_hle::flushlog::on() {
        return;
    }
    for (kind, at, hook) in [
        (COMPUTE, COMPUTE_FLUSH, flush::<COMPUTE> as *const () as usize),
        (GRAPHICS, GRAPHICS_TABLES, flush::<GRAPHICS> as *const () as usize),
    ] {
        // SAFETY: offsets of this exact image, whose bytes are compared
        // first; no title code runs yet.
        match unsafe { larp_loader::detour(base + at, &ENTRY, &[], hook, &ORIGINAL[kind]) } {
            Ok(()) => tracing::info!("flush log: hooked title+{at:#x}"),
            Err(e) => tracing::error!("flush log: title+{at:#x} not hooked: {e}"),
        }
    }
}
