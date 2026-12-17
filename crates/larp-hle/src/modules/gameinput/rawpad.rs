//! Keys that always press a controller's button, whatever the layout and scene.
//!
//! In some scenes the title asks for one pad button (the fights in the house and the hospital at the end of
//! Chapter 1, telling the partner to drive or wait) and the keyboard layouts do not send it: the key is taken for
//! something else there, or the prompt names another (skuza-oss/vodka #1639, #1972, #1791, #1356, #920, #2041).
//! A player without a pad is stuck. These keys are joined to the pad after the layouts, the bindings and the tap
//! holding (`mnk`, `taps`), so a press is the button itself for as long as it is held: the number pad as a pad's
//! face, and the block over the arrow keys for keyboards without one. Off unless `LARP_RAW_PAD_KEYS=1`, and while a
//! real pad is in use.
//!
//! The number pad needs Num Lock: without it Windows gives its keys as the arrows and the block over them, and the
//! keyboard is read by virtual key, so Num7 would be Home. A key that `bindings.ini` also names does both.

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

/// Whether the keys are asked for (`LARP_RAW_PAD_KEYS=1`).
pub(super) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = asked(std::env::var("LARP_RAW_PAD_KEYS").ok().as_deref());
        if on {
            tracing::info!("raw pad keys: the number pad presses controller buttons (Num Lock on)");
        }
        on
    })
}

fn asked(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "1")
}

/// `pad` with the buttons whose keys are held in `keys` pressed, if `on`.
pub(super) fn press(on: bool, mut pad: PadState, keys: &[KeyState]) -> PadState {
    if on {
        pad.buttons |= held(keys);
    }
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
        let keys = [key(0x68), key(b'W')];
        assert_eq!(press(true, pad, &keys).buttons, LEFT_SHOULDER | Y);
        assert_eq!(press(false, pad, &keys).buttons, LEFT_SHOULDER);
    }

    #[test]
    fn every_key_presses_its_button_and_only_when_asked() {
        let table = [
            (0x62, A), // Num2
            (0x64, X),
            (0x65, RIGHT),
            (0x66, B),
            (0x67, LEFT_SHOULDER),
            (0x68, Y),
            (0x69, RIGHT_SHOULDER), // Num9
            (0x22, B), // Page Down
            (0x23, A), // End
            (0x24, Y), // Home
            (0x2e, X), // Delete
        ];
        for vk in 0..=u8::MAX {
            let want = table.iter().find(|(k, _)| *k == vk).map_or(0, |(_, button)| *button);
            assert_eq!(held(&[key(vk)]), want, "{vk:#x}");
        }
        assert!(asked(Some("1")) && asked(Some(" 1 ")));
        assert!(!asked(None) && !asked(Some("0")) && !asked(Some("")) && !asked(Some("yes")));
    }
}
