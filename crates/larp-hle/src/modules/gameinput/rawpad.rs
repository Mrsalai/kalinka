//! Keys that always press a controller's button, whatever the layout and scene.
//!
//! In some scenes the title asks for one pad button (the fights in the house and the hospital at the end of
//! Chapter 1, telling the partner to drive or wait) and the keyboard layouts do not send it: the key is taken for
//! something else there, or the prompt names another (skuza-oss/vodka #1639, #1972, #1791, #1356, #920, #2041).
//! A player without a pad is stuck. These keys are joined to the pad after the layouts, the bindings and the tap
//! holding (`mnk`, `taps`), so a press is the button itself for as long as it is held: the number pad as a pad's
//! face, and the block over the arrow keys for keyboards without one. Off unless `LARP_RAW_PAD_KEYS=1`.

use super::{A, B, KeyState, LEFT_SHOULDER, PadState, RIGHT, RIGHT_SHOULDER, X, Y};

/// Virtual key, button.
const KEYS: [(u8, u32); 11] = [
    (0x64, X), // Num4
    (0x68, Y), // Num8
    (0x66, B), // Num6
    (0x62, A), // Num2
    (0x65, RIGHT), // Num5: the d-pad's right (talk, partner)
    (0x67, LEFT_SHOULDER), // Num7
    (0x69, RIGHT_SHOULDER), // Num9
    (0x2e, X), // Delete
    (0x24, Y), // Home
    (0x22, B), // Page Down
    (0x23, A), // End
];

fn held(keys: &[KeyState]) -> u32 {
    keys.iter().fold(0, |all, key| {
        all | KEYS.iter().find(|(vk, _)| *vk == key.virtual_key).map_or(0, |(_, button)| *button)
    })
}

/// `pad` with the buttons whose keys are held in `keys` pressed.
pub(super) fn press(mut pad: PadState, keys: &[KeyState]) -> PadState {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *ON.get_or_init(|| std::env::var_os("LARP_RAW_PAD_KEYS").is_some_and(|v| v == "1")) {
        pad = with(pad, keys);
    }
    pad
}

fn with(mut pad: PadState, keys: &[KeyState]) -> PadState {
    pad.buttons |= held(keys);
    pad
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(virtual_key: u8) -> KeyState {
        KeyState { scan_code: 0, code_point: 0, virtual_key, dead_key: false }
    }

    #[test]
    fn raw_keys_press_their_buttons_beside_what_the_pad_holds() {
        assert_eq!(held(&[]), 0);
        assert_eq!(held(&[key(b'W'), key(0x20)]), 0); // the layouts' keys are not these
        assert_eq!(held(&[key(0x64)]), X);
        assert_eq!(held(&[key(0x2e)]), X);
        // Talk to the partner, then their answer: the d-pad's right with A.
        assert_eq!(held(&[key(0x65), key(0x23)]), RIGHT | A);
        let pad = PadState { buttons: LEFT_SHOULDER, ..PadState::default() };
        assert_eq!(with(pad, &[key(0x68), key(b'W')]).buttons, LEFT_SHOULDER | Y);
        let keys: std::collections::HashSet<u8> = KEYS.iter().map(|(vk, _)| *vk).collect();
        assert_eq!(keys.len(), KEYS.len());
    }
}
