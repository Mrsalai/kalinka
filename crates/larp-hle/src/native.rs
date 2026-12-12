//! What native input (`apps/larp` `native_input`, `LARP_NATIVE_INPUT=1`) needs
//! from the host side: the mouse, and whether the title shows a menu. The
//! keyboard's stand-in pad is off while it is on, so a key or click never
//! presses both itself and a pad button.
//!
//! Interface from NativeKeyboardandMouse build 22p (GPL-3.0-or-later,
//! github.com/Night6767/NativeKeyboardandMouse), rewritten for this tree's
//! `modules::gameinput::mnk` and `mouselook`.

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering::Relaxed};
use std::sync::{LazyLock, Mutex};

use crate::modules::gameinput::mnk;

/// GameInput pad buttons now read natively from their keys, plus the bits below.
pub static NATIVE_BUTTONS: AtomicU32 = AtomicU32::new(0);
/// Left trigger, right trigger (the mouse buttons native), left stick (WASD native).
pub const NATIVE_LT: u32 = 0x1_0000;
pub const NATIVE_RT: u32 = 0x2_0000;
pub const NATIVE_LEFT_STICK: u32 = 0x4_0000;

fn switch(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|v| v == "1")
}

/// The settings menu (or the shader prewarm) has the input: native input,
/// which reads the keys itself, gives the title none.
static BLOCKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn set_blocked(blocked: bool) {
    BLOCKED.store(blocked, Relaxed);
}

pub fn blocked() -> bool {
    BLOCKED.load(Relaxed)
}

/// Whether native input is on: asked for and placed. The one decision every
/// host-side check follows (the stand-in keyboard pad, the F10 tab, the prompts).
pub(crate) const fn decide(requested: bool, installed: bool) -> bool {
    requested && installed
}

/// The flag is set and the keyboard and mouse are the player's (mouse and
/// keyboard on, not `Enabled = 0` in `bindings.ini`).
const fn asked(flag: bool, mnk: bool) -> bool {
    flag && mnk
}

/// Native input's bindings: `native-bindings.ini` beside the title's `settings.ini`.
pub fn bindings_file() -> std::path::PathBuf {
    crate::runtime::title().settings_file().with_file_name("native-bindings.ini")
}

/// The bindings file's text; bytes that are not UTF-8 (a comment saved as ANSI) are
/// replaced, so they do not cost the whole file. `None`: it cannot be read.
pub fn bindings_text() -> Option<String> {
    std::fs::read(bindings_file()).ok().map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// `LARP_NATIVE_INPUT=1` is set, whether or not it can be followed ([`requested`]).
pub fn flag_set() -> bool {
    switch("LARP_NATIVE_INPUT")
}

/// Native input is asked for: `LARP_NATIVE_INPUT=1`, with mouse and keyboard on
/// (`Enabled = 1` in `bindings.ini`, the default). Says nothing of whether it got placed:
/// `apps/larp` `native_input::install` does that and tells [`set_installed`].
pub fn requested() -> bool {
    // Without the flag the controls' settings are not looked at any earlier than usual.
    static ON: LazyLock<bool> = LazyLock::new(|| {
        let flag = flag_set();
        asked(flag, flag && mnk::enabled())
    });
    *ON
}

static INSTALLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Native input's hook is placed (`true`), or it could not be (nothing is
/// native then, the regular keyboard and mouse path runs).
pub fn set_installed(installed: bool) {
    INSTALLED.store(installed, Relaxed);
}

/// Native input is on: asked for and placed.
pub fn enabled() -> bool {
    decide(requested(), INSTALLED.load(Relaxed))
}

/// Mouse counts for the wheel and minigames, and wheel delta.
static DX: AtomicI32 = AtomicI32::new(0);
static DY: AtomicI32 = AtomicI32::new(0);
static SCROLL: AtomicI32 = AtomicI32::new(0);

/// Raw relative motion, from `WM_INPUT` while the mouse is captured.
pub(crate) fn add_motion(dx: i32, dy: i32) {
    if enabled() {
        if dx != 0 || dy != 0 {
            ON_PAD.store(false, Relaxed);
        }
        DX.fetch_add(dx, Relaxed);
        DY.fetch_add(dy, Relaxed);
    }
}

/// Wheel movement (120 per notch, up positive), in play and in menus.
pub(crate) fn add_wheel(delta: i32) {
    if enabled() {
        SCROLL.fetch_add(delta, Relaxed);
    }
}

/// Drops motion not yet used (the mouse was let go).
pub(crate) fn clear_motion() {
    DX.store(0, Relaxed);
    DY.store(0, Relaxed);
}

/// A controller's sticks as the title reads them: left x, y, right x, y
/// (+ right, + down). Native input takes the title's stick mappings over, so
/// they go in with the keys and the mouse.
static PAD_STICKS: [std::sync::atomic::AtomicU32; 4] =
    [const { std::sync::atomic::AtomicU32::new(0) }; 4];
const PAD_DEADZONE: f32 = 0.2;

/// A stick (+ y up) without its dead zone, its length rescaled, + y down.
fn pad_stick(x: f32, y: f32) -> (f32, f32) {
    let len = x.hypot(y);
    if !len.is_finite() || len <= PAD_DEADZONE {
        return (0.0, 0.0);
    }
    let scale = ((len - PAD_DEADZONE) / (1.0 - PAD_DEADZONE)).min(1.0) / len;
    (x * scale, 0.0 - y * scale)
}

/// From each poll of the host: every pad's left and right stick.
pub(crate) fn set_pad_sticks(pads: impl Iterator<Item = [f32; 4]>) {
    let mut out = [0.0f32; 4];
    for [lx, ly, rx, ry] in pads {
        for (at, (x, y)) in [(0, pad_stick(lx, ly)), (2, pad_stick(rx, ry))] {
            if x.hypot(y) > out[at].hypot(out[at + 1]) {
                (out[at], out[at + 1]) = (x, y);
            }
        }
    }
    if out != [0.0; 4] {
        ON_PAD.store(true, Relaxed);
    }
    for (slot, v) in PAD_STICKS.iter().zip(out) {
        slot.store(v.to_bits(), Relaxed);
    }
}

/// A controller's stick moved more recently than the mouse.
static ON_PAD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn on_pad() -> bool {
    ON_PAD.load(Relaxed)
}

pub fn pad_sticks() -> [f32; 4] {
    std::array::from_fn(|n| f32::from_bits(PAD_STICKS[n].load(Relaxed)))
}

/// A bike's lean keys, + back (stick down). The title wheelies only from a pad's stick, so
/// they move the pretend pad's; [`pad_sticks`] stays the real controllers' only.
static LEAN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub fn set_lean(back: f32) {
    LEAN.store(back.to_bits(), Relaxed);
}

pub(crate) fn lean() -> f32 {
    f32::from_bits(LEAN.load(Relaxed))
}

/// The home gym's set (`apps/larp` `native_gym`): both of the pretend pad's triggers at this depth. The
/// set reads the triggers' DEPTH; native input's own sources for them are mouse-button sources, which
/// the title reads as all or nothing, so the depth goes in as a pad's analog triggers. `u32::MAX`: off.
static GYM_TRIGGERS: AtomicU32 = AtomicU32::new(u32::MAX);

pub fn set_gym_triggers(depth: Option<f32>) {
    GYM_TRIGGERS.store(depth.map_or(u32::MAX, |d| d.clamp(0.0, 1.0).to_bits()), Relaxed);
}

pub(crate) fn gym_triggers() -> Option<f32> {
    let bits = GYM_TRIGGERS.load(Relaxed);
    (bits != u32::MAX).then(|| f32::from_bits(bits))
}

/// The keys of a shop's and the wardrobe's tabs, left and right, held. Those menus have the tab actions on
/// but change tab only at a pad's own shoulder buttons, so the keys press the pretend pad's.
static SHOP_TABS: AtomicU32 = AtomicU32::new(0);

pub fn set_shop_tabs(left: bool, right: bool) {
    SHOP_TABS.store(u32::from(left) | u32::from(right) << 1, Relaxed);
}

pub(crate) fn shop_tabs() -> (bool, bool) {
    let held = SHOP_TABS.load(Relaxed);
    (held & 1 != 0, held & 2 != 0)
}

/// The close aim's key (down the sights / optic), held while aiming: the pretend pad's right stick click.
static CLOSE_AIM: AtomicBool = AtomicBool::new(false);

pub fn set_close_aim(held: bool) {
    CLOSE_AIM.store(held, Relaxed);
}

pub(crate) fn close_aim() -> bool {
    CLOSE_AIM.load(Relaxed)
}

/// The horn's key, held in a vehicle: the pretend pad's left stick click (from a key source the horn
/// only taps).
static HORN: AtomicBool = AtomicBool::new(false);

pub fn set_horn(held: bool) {
    HORN.store(held, Relaxed);
}

pub(crate) fn horn() -> bool {
    HORN.load(Relaxed)
}

/// The home gym's tap (`apps/larp` `native_gym`): the left mouse held in a set, the pretend pad's A. The set's
/// `INPUT_SCRIPT_RDOWN` (the cardio machines' spammed press, the weights' push harder) is every script's A, so it
/// gets no binding of its own: a line for it put the left mouse on every script's prompt, where it did nothing.
static GYM_TAP: AtomicBool = AtomicBool::new(false);

pub fn set_gym_tap(held: bool) {
    GYM_TAP.store(held, Relaxed);
}

pub(crate) fn gym_tap() -> bool {
    GYM_TAP.load(Relaxed)
}

/// A controller's buttons (GameInput bits) and its left and right triggers.
static PAD_BUTTONS: [std::sync::atomic::AtomicU32; 3] =
    [const { std::sync::atomic::AtomicU32::new(0) }; 3];

/// From each poll of the host: every pad's buttons and triggers.
pub(crate) fn set_pad_buttons(pads: impl Iterator<Item = (u32, f32, f32)>) {
    let (b, l, r) = pads.fold((0, 0.0f32, 0.0f32), |a, p| (a.0 | p.0, a.1.max(p.1), a.2.max(p.2)));
    for (slot, v) in PAD_BUTTONS.iter().zip([b, l.to_bits(), r.to_bits()]) {
        slot.store(v, Relaxed);
    }
}

pub fn pad_buttons() -> (u32, f32, f32) {
    let [b, l, r] = std::array::from_fn(|n| PAD_BUTTONS[n].load(Relaxed));
    (b, f32::from_bits(l), f32::from_bits(r))
}

/// Mouse counts a unit of wheel deflection takes.
const WHEEL_RANGE: f32 = 120.0;
static WHEEL: Mutex<(f32, f32)> = Mutex::new((0.0, 0.0));

/// A minigame has the mouse where the title leaves the camera free: no camera turn.
static DELTA_POINTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether only a delta-mode minigame action is reading the mouse.
pub(crate) fn delta_pointing() -> bool {
    DELTA_POINTING.load(Relaxed)
}

/// Native input: such a minigame action is active (the camera stands still).
pub fn set_pointing(delta: bool) {
    DELTA_POINTING.store(delta, Relaxed);
}

/// The weapon wheel's pointing from the mouse while `held` (unit length, y up);
/// `None` when not held or the mouse is not the game's.
pub fn wheel(held: bool) -> Option<(f32, f32)> {
    let mut at = WHEEL.lock().unwrap_or_else(|e| e.into_inner());
    if !held || !crate::mouselook::captured() {
        *at = (0.0, 0.0);
        return None;
    }
    at.0 += DX.swap(0, Relaxed) as f32 / WHEEL_RANGE;
    at.1 -= DY.swap(0, Relaxed) as f32 / WHEEL_RANGE;
    let len = at.0.hypot(at.1);
    if len > 1.0 {
        *at = (at.0 / len, at.1 / len);
    }
    let len = len.min(1.0);
    Some(if len < 0.25 {
        (0.0, 0.0)
    } else {
        (at.0 / len, at.1 / len)
    })
}

/// The menus' and map's mouse (`modules::gameinput::menumouse`, the layer's own pointer) has the
/// mouse: it clicks and scrolls there as pad presses, so native input leaves its buttons and wheel.
static MENU_POINTER: AtomicBool = AtomicBool::new(false);

pub(crate) fn set_menu_pointer(on: bool) {
    MENU_POINTER.store(on, Relaxed);
}

/// Whether the layer's menu pointer has the mouse now.
pub fn menu_pointer() -> bool {
    MENU_POINTER.load(Relaxed)
}

/// Whether the title shows its weapon / equipment / radio wheel now.
pub fn wheel_shown() -> bool {
    crate::mouselook::radial_wheel_active()
}

/// Whether the game holds the mouse and no menu of the title's is up (play).
pub fn mouse_captured() -> bool {
    crate::mouselook::captured() && !crate::mouselook::game_menu()
}

/// The stick push the title sees while the mouse turns the camera, if any.
pub fn look_push() -> Option<[f32; 2]> {
    crate::mouselook::look_push()
}

/// Whether the stick sent to the title this frame is [`look_push`]'s.
pub fn set_push_sent(sent: bool) {
    crate::mouselook::PUSH_SENT.store(sent, Relaxed);
}

/// Whether one of the title's own menus is up.
pub fn game_menu() -> bool {
    crate::mouselook::game_menu()
}

/// Whole wheel notches since the last call (up positive), the rest kept.
pub fn menu_scroll_notches() -> i32 {
    let mut delta = SCROLL.load(Relaxed);
    loop {
        let notches = delta / 120;
        if notches == 0 {
            return 0;
        }
        match SCROLL.compare_exchange(delta, delta - notches * 120, Relaxed, Relaxed) {
            Ok(_) => return notches,
            Err(now) => delta = now,
        }
    }
}

/// Mouse counts since the last call, for the minigames (a title menu may be up with one: the photo studio).
pub fn mouse_delta() -> (i32, i32) {
    let motion = (DX.swap(0, Relaxed), DY.swap(0, Relaxed));
    if crate::mouselook::captured() {
        motion
    } else {
        (0, 0)
    }
}

#[cfg(test)]
mod tests {
    use super::{asked, decide};

    #[test]
    fn on_only_when_asked_for_and_placed() {
        assert!(decide(true, true));
        // Install failed: the regular path, the stand-in pad stays.
        assert!(!decide(true, false));
        // Not asked for (no flag, or LARP_CONTROLS=pad): never on.
        assert!(!decide(false, true));
        assert!(!decide(false, false));
    }

    #[test]
    fn pad_mode_or_no_flag_is_not_asked_for() {
        assert!(asked(true, true));
        // LARP_CONTROLS=pad (or mouse and keyboard off): mnk is false.
        assert!(!asked(true, false));
        assert!(!asked(false, true));
        // Asked for, placed: on; pad mode: never placed on, so never on.
        assert!(decide(asked(true, true), true));
        assert!(!decide(asked(true, false), true));
    }
}
