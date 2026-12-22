//! An opt-in local Rockstar Account Linking Reward override, installed
//! before the title starts. Only the mapped image changes; original EXE bytes
//! and build identity stay intact.

use anyhow::{Context, Result};
use larp_game::rsg_account::RewardPatch;

/// Applies the `rsg_account` setting to the title's reward check and state
/// query. Disabled does not inspect or modify the image. Enabled requires the
/// exact original build; a site another mod already patched (the standalone
/// RSG Account DLL writes the same bytes) is left as it is, and anything else
/// is refused before any write.
///
/// # Safety
/// For a recognized, enabled build, `base` is its mapped image and no title
/// thread runs.
pub unsafe fn install(blake3_hex: &str, base: usize, enabled: bool) -> Result<()> {
    if !enabled {
        return Ok(());
    }
    let patches = larp_game::rsg_account::patches(blake3_hex)
        .context("RSG Account reward needs the supported original EXE")?;
    // SAFETY: forwarded from the caller; offsets belong to this exact build.
    unsafe { install_patches(base, patches) }?;
    tracing::info!("RSG Account: local reward patches installed in memory; EXE file unchanged");
    Ok(())
}

unsafe fn install_patches(base: usize, patches: &[RewardPatch]) -> Result<()> {
    // Validate every pattern first, and leave a site another mod already
    // patched: the standalone DLL writes the same bytes at load.
    let mut todo: Vec<&RewardPatch> = Vec::new();
    for patch in patches {
        let address = base
            .checked_add(patch.rva)
            .context("RSG Account patch address overflow")?;
        // SAFETY: mapped entry of the verified build, by the caller's contract.
        let found =
            unsafe { std::slice::from_raw_parts(address as *const u8, patch.pattern.len()) };
        if found == patch.pattern {
            todo.push(patch);
        } else if is_patched(patch, found) {
            tracing::info!("RSG Account: {} is already patched; leaving it", patch.name);
        } else {
            let first = found.iter().zip(patch.pattern).position(|(a, b)| a != b);
            let from = patch.rva.saturating_sub(16);
            // SAFETY: the same mapped image; the pattern read above is in range,
            // and 16 bytes on either side are inside it too.
            let around = unsafe {
                std::slice::from_raw_parts((base + from) as *const u8, patch.pattern.len() + 32)
            };
            tracing::warn!(
                "RSG Account {} differs at {first:?}: found {found:02x?} expected {expected:02x?}; {from:#x}: {around:02x?}",
                patch.name,
                expected = patch.pattern
            );
            anyhow::bail!(
                "RSG Account {} pattern differs; no reward patches installed",
                patch.name
            );
        }
    }
    let mut written: Vec<(usize, &[u8], &[u8])> = Vec::new();
    for patch in todo {
        let at = base + patch.rva + patch.at;
        // SAFETY: the pattern is checked above and no title thread runs.
        if let Err(error) = unsafe { larp_loader::patch(at, patch.expect(), patch.write) } {
            for (done, old, new) in written.iter().rev() {
                // SAFETY: this write was just made; restoring is the same kind
                // of checked write.
                let _ = unsafe { larp_loader::patch(*done, new, old) };
            }
            return Err(error).with_context(|| format!("RSG Account {} not patched", patch.name));
        }
        written.push((at, patch.expect(), patch.write));
    }
    Ok(())
}

/// True when `found` is [`RewardPatch::pattern`] with the patch's write
/// already in place.
fn is_patched(patch: &RewardPatch, found: &[u8]) -> bool {
    let end = patch.at + patch.write.len();
    found.len() == patch.pattern.len()
        && found[..patch.at] == patch.pattern[..patch.at]
        && found[patch.at..end] == *patch.write
        && found[end..] == patch.pattern[end..]
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHECK_PATTERN: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8];
    const CHECK_WRITE: [u8; 2] = [0xAA, 0xBB];
    const QUERY_PATTERN: [u8; 9] = [9, 10, 11, 12, 13, 14, 15, 16, 17];
    const QUERY_WRITE: [u8; 3] = [0xCC, 0xDD, 0xEE];

    fn patches() -> [RewardPatch; 2] {
        [
            RewardPatch {
                name: "reward check",
                rva: 0x10,
                pattern: &CHECK_PATTERN,
                at: 2,
                write: &CHECK_WRITE,
            },
            RewardPatch {
                name: "state query",
                rva: 0x30,
                pattern: &QUERY_PATTERN,
                at: 4,
                write: &QUERY_WRITE,
            },
        ]
    }

    fn image() -> Vec<u8> {
        let mut image = vec![0u8; 0x100];
        image[0x10..0x10 + CHECK_PATTERN.len()].copy_from_slice(&CHECK_PATTERN);
        image[0x30..0x30 + QUERY_PATTERN.len()].copy_from_slice(&QUERY_PATTERN);
        image
    }

    #[test]
    fn both_sites_are_written() {
        let mut image = image();
        // SAFETY: a local image no other thread uses.
        unsafe { install_patches(image.as_mut_ptr() as usize, &patches()) }.unwrap();
        assert_eq!(image[0x12..0x14], CHECK_WRITE);
        assert_eq!(image[0x34..0x37], QUERY_WRITE);
        assert_eq!(image[0x10..0x12], CHECK_PATTERN[..2]);
        assert_eq!(image[0x37..0x39], QUERY_PATTERN[7..]);
    }

    #[test]
    fn a_mismatch_at_the_second_site_writes_nothing() {
        let mut image = image();
        image[0x30] ^= 0xFF;
        // SAFETY: readable local image; deliberately wrong bytes must be refused.
        assert!(unsafe { install_patches(image.as_mut_ptr() as usize, &patches()) }.is_err());
        assert_eq!(
            image[0x12..0x14],
            CHECK_PATTERN[2..4],
            "the first site is left alone"
        );
    }

    #[test]
    fn an_already_patched_image_is_left_alone() {
        let mut image = image();
        image[0x12..0x14].copy_from_slice(&CHECK_WRITE);
        image[0x34..0x37].copy_from_slice(&QUERY_WRITE);
        let before = image.clone();
        // SAFETY: a local image no other thread uses.
        unsafe { install_patches(image.as_mut_ptr() as usize, &patches()) }.unwrap();
        assert_eq!(image, before);
    }

    #[test]
    fn one_site_already_patched_still_applies_the_other() {
        let mut image = image();
        image[0x12..0x14].copy_from_slice(&CHECK_WRITE);
        // SAFETY: a local image no other thread uses.
        unsafe { install_patches(image.as_mut_ptr() as usize, &patches()) }.unwrap();
        assert_eq!(image[0x12..0x14], CHECK_WRITE);
        assert_eq!(image[0x34..0x37], QUERY_WRITE);
    }

    #[test]
    fn disabled_does_not_access_the_image_or_require_a_known_build() {
        // SAFETY: disabled returns before any image access, even for an unknown build.
        assert!(unsafe { install("unknown", 0, false) }.is_ok());
    }

    #[test]
    fn unknown_enabled_build_is_refused_before_accessing_the_image() {
        // SAFETY: unknown identity is rejected before any image access.
        let error = unsafe { install(&"0".repeat(64), 0, true) }.unwrap_err();
        assert!(error.to_string().contains("supported original EXE"));
    }
}
