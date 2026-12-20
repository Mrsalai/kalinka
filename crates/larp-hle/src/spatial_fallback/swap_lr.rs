//! Optional correction for reversed stereo or 7.1.4 output.
//! Leave the mix, endpoint selection and timing alone. The title writes
//! each planar block to a separate ring lane with its own cursor.

use larp_loader::callhook::{self, Regs};

/// # Safety
/// The image matches this build's hook table and no title thread has started.
pub(super) unsafe fn install(base: usize, spec: &larp_game::hooks::SpatialAudioInit) {
    if std::env::var("LARP_AUDIO_SWAP_LR").as_deref() != Ok("1") {
        return;
    }
    // SAFETY: as for the parent hook. redirect_call verifies the call and target.
    match unsafe {
        callhook::redirect_call(
            base + spec.mix_write_call,
            base + spec.ring_write,
            before_write,
        )
    } {
        Ok(()) => tracing::info!("audio: left/right correction enabled for stereo and 7.1.4"),
        Err(e) => tracing::warn!("audio: keeping original channel order: {e}"),
    }
}

// 1.0.2.1 writes the active speaker slots in ascending mask order.
// Stereo: FL FR. 7.1.4: FL FR SL SR C LFE BL BR TFL TFR TBL TBR.
// A different layout may have a different center index. Leave it intact.
fn destination(width: u32, lane: u32) -> u32 {
    match (width, lane) {
        (2, 0..=1) | (12, 0..=3 | 6..=11) => lane ^ 1,
        _ => lane,
    }
}

unsafe extern "C" fn before_write(regs: *mut Regs) {
    // SAFETY: the loader passes the live register frame for this call.
    let regs = unsafe { &mut *regs };
    if regs.rcx == 0 || regs.r8 as u32 != 256 * 4 {
        return;
    }
    // SAFETY: RCX is the title's output ring. The original write reads
    // this same u32 lane count before indexing the cursors with R9D.
    // Read it on each call so endpoint changes never reuse an old layout.
    let width = unsafe {
        (regs.rcx as *const u8)
            .add(0x34)
            .cast::<u32>()
            .read_unaligned()
    };
    let lane = regs.r9 as u32;
    let mapped = destination(width, lane);
    if mapped != lane {
        regs.r9 = u64::from(mapped);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirrors_each_pair_once_and_preserves_center_and_bass() {
        for (width, expected) in [
            (2, &[1, 0][..]),
            (12, &[1, 0, 3, 2, 4, 5, 7, 6, 9, 8, 11, 10][..]),
        ] {
            for (lane, &other) in expected.iter().enumerate() {
                assert_eq!(destination(width, lane as u32), other);
                assert_eq!(destination(width, other), lane as u32);
            }
        }
    }

    #[test]
    fn leaves_unknown_layouts_and_invalid_indices_alone() {
        for width in [0, 1, 3, 4, 6, 8, 10, 16, u32::MAX] {
            for lane in 0..=16 {
                assert_eq!(destination(width, lane), lane);
            }
        }
        for width in [2, 12] {
            for lane in [width, width + 1, u32::MAX] {
                assert_eq!(destination(width, lane), lane);
            }
        }
    }

    #[test]
    fn reads_current_ring_width_and_changes_only_the_lane() {
        let mut ring = [0u32; 14];
        let mut regs = Regs {
            rcx: ring.as_mut_ptr() as u64,
            rdx: 123,
            r8: 1024,
            r9: 0,
            r10: 0,
            r11: 0,
            rax: 0,
            flags: 0,
            ret: 0,
        };
        for (width, bytes, input, output) in [
            (2, 1024, 0, 1),
            (6, 1024, 0, 0),
            (12, 1024, 7, 6),
            (2, 512, 0, 0),
        ] {
            ring[0x34 / 4] = width;
            regs.r8 = bytes;
            regs.r9 = input;
            // SAFETY: the register frame and the lane count are live for this call.
            unsafe { before_write(&mut regs) };
            assert_eq!(regs.r9, output);
            assert_eq!(regs.rdx, 123);
            assert_eq!(regs.r8, bytes);
            assert_eq!(ring[0x34 / 4], width);
        }
    }
}
