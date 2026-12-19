//! The engine's making of views, taken over where it happens
//! (`larp_gpu::native::view`, whose notes say what the objects hold).
//!
//! `LARP_NATIVE_VIEWS=1|check`: the makers of shader and unordered views
//! (`00164EE0`, `016475F0`) are replaced; those of targets and depth views
//! (`00CC2960`, `014A6940`) run and are told.

use std::sync::atomic::{AtomicUsize, Ordering::Acquire};

use larp_hle::native::view;

use crate::compute::get;

const SHADER_VIEW: usize = 0x16_4EE0;
const UNORDERED_VIEW: usize = 0x164_75F0;
const TARGET_VIEW: usize = 0xCC_2960;
const DEPTH_VIEW: usize = 0x14A_6940;

static ORIGINAL: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];

extern "system" fn shader_view(resource: usize, desc: *const u8, slot: u64) {
    // SAFETY: called as the engine calls its function.
    unsafe { view::make(resource, desc, slot, false) }
}

extern "system" fn unordered_view(resource: usize, desc: *const u8, slot: u64) {
    // SAFETY: as above.
    unsafe { view::make(resource, desc, slot, true) }
}

/// Runs the engine's maker `which`, then tells of the view it left in `object`.
unsafe fn target_view(which: usize, object: usize, range: usize) -> u64 {
    // SAFETY: by the caller, the engine's arguments; its function as it was.
    unsafe {
        let original: extern "system" fn(usize, usize) -> u64 = std::mem::transmute(ORIGINAL[which].load(Acquire));
        let result = original(object, range);
        view::target_made(get(object + view::TARGET_SLOT), which == 3);
        result
    }
}

extern "system" fn colour_view(object: usize, range: usize) -> u64 {
    // SAFETY: called as the engine calls its function.
    unsafe { target_view(2, object, range) }
}

extern "system" fn depth_view(object: usize, range: usize) -> u64 {
    // SAFETY: as above.
    unsafe { target_view(3, object, range) }
}

/// Places the hooks the run asked for. Call before the title runs.
pub fn install(hash: &str, base: usize) {
    if view::mode() == view::Mode::Off {
        return;
    }
    if !hash.eq_ignore_ascii_case(crate::flush::BUILD) {
        tracing::warn!("native views: off, another build");
        return;
    }
    // (The entries: registers pushed, then the stack made.)
    let hooks: [(usize, &'static [u8], usize); 4] = [
        (SHADER_VIEW, &[0x56, 0x48, 0x83, 0xEC, 0x20], shader_view as *const () as usize),
        (UNORDERED_VIEW, &[0x56, 0x48, 0x83, 0xEC, 0x30], unordered_view as *const () as usize),
        (TARGET_VIEW, &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x40], colour_view as *const () as usize),
        (DEPTH_VIEW, &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x40], depth_view as *const () as usize),
    ];
    for (i, (at, entry, hook)) in hooks.into_iter().enumerate() {
        // SAFETY: offsets of this exact image, whose bytes are compared first;
        // no title code runs yet.
        match unsafe { larp_loader::detour(base + at, entry, &[], hook, &ORIGINAL[i]) } {
            Ok(()) => tracing::info!("native views: title+{at:#x} is hooked"),
            Err(e) => tracing::error!("native views: title+{at:#x} not hooked: {e}"),
        }
    }
}
