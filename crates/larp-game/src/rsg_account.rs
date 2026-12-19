//! The local Rockstar Account Linking Reward checks of the original
//! supported executable (product 740672017, `0x2c25c211`).
//!
//! Two checked writes make the title report the reward as owned:
//!
//! - **The check** (`0x292aa70`) compares the product's key at `+0x10` with
//!   the reward's and returns a level from the state at `+0x78`. At
//!   `0x292aa76` its `sete al` becomes `mov al,1; nop`, so the reward always
//!   returns the active level.
//! - **The query** (`0x9ddd80`) refreshes that state. At `0x9ddd88` its call
//!   becomes `mov eax,1`, so the state is stored as active.
//!
//! Every pattern is checked before either write, so another build or a mod
//! conflict is refused rather than broken.

/// The reward's product key, 740672017.
pub const PRODUCT_KEY: u32 = 0x2c25_c211;

/// A checked write inside a longer pattern.
#[derive(Debug, Clone, Copy)]
pub struct RewardPatch {
    /// What the patch changes, for messages.
    pub name: &'static str,
    /// The whole pattern's offset in the image.
    pub rva: usize,
    /// The pattern the image must hold at `rva`.
    pub pattern: &'static [u8],
    /// Where the changed bytes sit in `pattern`.
    pub at: usize,
    /// What they become (as long as the bytes they replace).
    pub write: &'static [u8],
}

impl RewardPatch {
    /// The bytes [`Self::write`] replaces.
    pub fn expect(&self) -> &'static [u8] {
        &self.pattern[self.at..self.at + self.write.len()]
    }
}

const ORIGINAL_BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// The supported build's writes.
///
/// The check is `cmp [rcx+78h],1; mov cl,2; sete al; xor r8d,r8d; sub cl,al;
/// cmp [rdx+10h],2c25c211h; movzx eax,cl; cmovne eax,r8d; ret`. The query is
/// `push rsi; sub rsp,20h; mov rsi,rcx; call 292a9c0h; ...`.
pub const PATCHES: &[RewardPatch] = &[
    RewardPatch {
        name: "reward check",
        rva: 0x292_aa70,
        pattern: &[
            0x83, 0x79, 0x78, 0x01, 0xB1, 0x02, 0x0F, 0x94, 0xC0, 0x45, 0x31, 0xC0, 0x28, 0xC1,
            0x81, 0x7A, 0x10, 0x11, 0xC2, 0x25, 0x2C, 0x0F, 0xB6, 0xC1, 0x41, 0x0F, 0x45, 0xC0,
            0xC3,
        ],
        at: 6,
        write: &[0xB0, 0x01, 0x90],
    },
    RewardPatch {
        name: "state query",
        rva: 0x09D_DD80,
        pattern: &[
            0x56, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x89, 0xCE, 0xE8, 0x33, 0xCC, 0xF4, 0x01, 0x0F,
            0xB6, 0xC0, 0xBA, 0x02, 0x00, 0x00, 0x00, 0x29, 0xC2, 0x3B, 0x56, 0x78, 0x75, 0x06,
            0x48, 0x83, 0xC4, 0x20, 0x5E, 0xC3, 0x89, 0x56, 0x78, 0x44, 0x8D, 0x44, 0x00, 0x01,
            0xBA, 0x11, 0xC2, 0x25, 0x2C,
        ],
        at: 8,
        write: &[0xB8, 0x01, 0x00, 0x00, 0x00],
    },
];

/// The writes for this exact build, or None for another executable.
pub fn patches(blake3_hex: &str) -> Option<&'static [RewardPatch]> {
    ORIGINAL_BUILD
        .eq_ignore_ascii_case(blake3_hex)
        .then_some(PATCHES)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_original_verified_build_has_reward_patches() {
        assert!(patches(ORIGINAL_BUILD).is_some());
        assert!(patches(&ORIGINAL_BUILD.to_ascii_uppercase()).is_some());
        assert!(patches(&"0".repeat(64)).is_none());
    }

    #[test]
    fn every_write_fits_its_pattern_and_changes_it() {
        for patch in PATCHES {
            assert!(
                patch.at + patch.write.len() <= patch.pattern.len(),
                "{}",
                patch.name
            );
            assert_eq!(patch.expect().len(), patch.write.len(), "{}", patch.name);
            assert_ne!(patch.expect(), patch.write, "{}", patch.name);
        }
    }

    #[test]
    fn the_check_compares_the_reward_key() {
        let check = PATCHES.iter().find(|p| p.name == "reward check").unwrap();
        let key = u32::from_le_bytes(check.pattern[17..21].try_into().unwrap());
        assert_eq!(key, PRODUCT_KEY);
        assert_eq!(PRODUCT_KEY, 740_672_017);
    }
}
