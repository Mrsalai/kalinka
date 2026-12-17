//! Optional full-grid reflections. Based on DILH #407 and sov87's
//! reflection lifecycle work. Install only for the supported title build,
//! before any renderer thread starts. Auto installs nothing.
use std::sync::OnceLock;
use std::sync::atomic::{AtomicI32, AtomicU8, AtomicUsize, Ordering};

use super::gi_ultra;

const TIER: usize = 0x06b4_def4;
const UPSCALE: usize = 0x06b4_df58;
// Three buffer slots and three view slots in each of two sets.
const TILES: [(usize, usize); 2] = [(0x0876_e640, 0x0876_e680), (0x0876_e660, 0x0876_e6a0)];

static BASE: OnceLock<usize> = OnceLock::new();
static ENABLED: OnceLock<bool> = OnceLock::new();
static RESET: AtomicUsize = AtomicUsize::new(0);
static UPDATE: AtomicUsize = AtomicUsize::new(0);
static DESTROY: AtomicUsize = AtomicUsize::new(0);

fn resolve(tier: i32, current: u8) -> Option<u8> {
    if current > 1 {
        return None;
    }
    match tier {
        0 => Some(1),     // Low stays half size.
        1..=3 => Some(0), // Medium, High, and the original Ultra grid.
        _ => None,
    }
}

fn active() -> Option<usize> {
    BASE.get().copied().filter(|_| ENABLED.get() == Some(&true))
}

/// The renderer can restore its own resolve choice on a reset or a
/// time-of-day update. Resolve directly only for a full-size target.
extern "C" fn sync_grid() {
    let Some(base) = active() else { return };
    // SAFETY: the verified title owns these aligned values for its lifetime.
    // Called on the renderer thread at reset exit and frame update entry.
    let (tier, upscale) = unsafe {
        (
            AtomicI32::from_ptr((base + TIER) as *mut i32),
            AtomicU8::from_ptr((base + UPSCALE) as *mut u8),
        )
    };
    let now = upscale.load(Ordering::Relaxed);
    if let Some(want) = resolve(tier.load(Ordering::Relaxed), now) {
        if now != want {
            upscale.store(want, Ordering::Relaxed);
        }
        larp_gpu::set_full_reflection_grid(want == 0);
    }
}

fn clear_aliases(first: &mut [usize; 3], second: &[usize; 3]) {
    for (a, b) in first.iter_mut().zip(second) {
        if *a != 0 && *a == *b {
            *a = 0;
        }
    }
}

extern "C" fn release_tiles() {
    let Some(base) = active() else { return };
    larp_gpu::set_full_reflection_grid(false);
    // Full-size reflections can share tile buffers and views. The title
    // releases both sets, so let only the second release an identical slot.
    // SAFETY: at renderer teardown these four distinct arrays are exclusively
    // owned by this thread. Do not dereference any of the stored handles.
    for (a, b) in TILES {
        unsafe {
            clear_aliases(
                &mut *((base + a) as *mut [usize; 3]),
                &*((base + b) as *const [usize; 3]),
            );
        }
    }
}

extern "system" fn reset(arg: usize) {
    if let Some(&base) = BASE.get() {
        ENABLED.get_or_init(|| {
            // SAFETY: the first reset precedes sizing the targets. Only the
            // renderer owns the table here. The RVA and length were checked
            // at startup. The other globals are distinct from the table.
            let ok = unsafe {
                let tier = *((base + TIER) as *const i32);
                let mode = *((base + UPSCALE) as *const u8);
                let table = (base + gi_ultra::TABLE as usize) as *mut u8;
                mode == 1
                    && resolve(tier, mode).is_some()
                    && gi_ultra::enable_full(std::slice::from_raw_parts_mut(table, gi_ultra::SIZE))
            };
            if ok {
                tracing::info!("reflections: full grid enabled for Medium and High GI");
            } else {
                tracing::warn!("reflections: unrecognized initial state, keeping Auto");
            }
            ok
        });
    }
    // SAFETY: the loader stores the original reset entry before redirection.
    let original: extern "system" fn(usize) =
        unsafe { std::mem::transmute(RESET.load(Ordering::Acquire)) };
    original(arg);
    sync_grid();
}

// Preserve the title's argument registers and stack. Each callback runs
// before the original function, which returns directly to the caller.
macro_rules! pre_hook {
    ($name:ident, $pre:path, $original:ident) => {
        #[unsafe(naked)]
        extern "C" fn $name() {
            core::arch::naked_asm!(
                "pushfq",
                "push rax",
                "push rcx",
                "push rdx",
                "push r8",
                "push r9",
                "push r10",
                "push r11",
                "sub rsp, 0x88",
                "movups [rsp + 0x20], xmm0",
                "movups [rsp + 0x30], xmm1",
                "movups [rsp + 0x40], xmm2",
                "movups [rsp + 0x50], xmm3",
                "movups [rsp + 0x60], xmm4",
                "movups [rsp + 0x70], xmm5",
                "call {pre}",
                "movups xmm0, [rsp + 0x20]",
                "movups xmm1, [rsp + 0x30]",
                "movups xmm2, [rsp + 0x40]",
                "movups xmm3, [rsp + 0x50]",
                "movups xmm4, [rsp + 0x60]",
                "movups xmm5, [rsp + 0x70]",
                "add rsp, 0x88",
                "pop r11",
                "pop r10",
                "pop r9",
                "pop r8",
                "pop rdx",
                "pop rcx",
                "pop rax",
                "popfq",
                "jmp qword ptr [rip + {original}]",
                pre = sym $pre,
                original = sym $original,
            )
        }
    };
}

pre_hook!(update_hook, sync_grid, UPDATE);
pre_hook!(destroy_hook, release_tiles, DESTROY);

/// # Safety
/// This is the loader's image for the original hash supplied here. Install
/// before starting the title, with the renderer still single-threaded.
pub(super) unsafe fn install(image: &larp_loader::LoadedImage, hash: &str, repaired: bool) {
    let size = image.info().size_of_image as usize;
    if hash != gi_ultra::BUILD || !repaired || size < TILES[1].1 + 3 * size_of::<usize>() {
        tracing::warn!("reflections: unsupported image or table, keeping Auto");
        return;
    }
    let base = image.base();
    // These three entries in the known image start with complete, position-
    // independent instructions. The loader checks each before installing it.
    // Leave callbacks inert unless every one has been installed successfully.
    let sites: [(_, &[u8], _, _); 3] = [
        (
            0x0358_d170,
            &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54],
            destroy_hook as *const (),
            &DESTROY,
        ),
        (
            0x0022_aee0,
            &[0x56, 0x53, 0x48, 0x83, 0xec, 0x28],
            update_hook as *const (),
            &UPDATE,
        ),
        (
            0x01ee_a9e0,
            &[0x55, 0x41, 0x57, 0x41, 0x56, 0x41, 0x55],
            reset as *const (),
            &RESET,
        ),
    ];
    for (at, entry, callback, original) in sites {
        // SAFETY: checked image, complete entry instructions, pre-launch.
        let result =
            unsafe { larp_loader::detour(base + at, entry, &[], callback as usize, original) };
        if let Err(error) = result {
            tracing::warn!(%error, "reflections: could not install all renderer callbacks, keeping Auto");
            return;
        }
    }
    let _ = BASE.set(base);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_tracks_tier_changes_and_leaves_unknown_states_alone() {
        for mode in [0, 1] {
            assert_eq!(resolve(0, mode), Some(1));
            for tier in 1..=3 {
                assert_eq!(resolve(tier, mode), Some(0));
            }
            assert_eq!(resolve(-1, mode), None);
            assert_eq!(resolve(4, mode), None);
        }
        assert_eq!(resolve(1, 2), None);
    }

    #[test]
    fn release_keeps_distinct_slots_and_handles_repeated_teardown() {
        let mut first = [42, 77, 0];
        let second = [42, 42, 77];
        for _ in 0..2 {
            clear_aliases(&mut first, &second);
            assert_eq!(first, [0, 77, 0]);
        }
        assert_eq!(second, [42, 42, 77]);
    }
}
