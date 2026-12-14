//! Native keyboard and mouse (`LARP_NATIVE_INPUT=1`): the game's own input
//! system reads keys and mouse buttons as what they are, not as a pretend
//! controller:
//!
//! 1. The control system (`0xab77b90`) is subscribed to the keyboard/mouse
//!    device (input registry slot 0) with the game's own `0x41c9310(0)`.
//! 2. Every mapping whose source set holds a bound pad button gets its OWN
//!    copy of the set, and a per-entry state array of the same length, from
//!    the game's allocator. In the copy the button entry takes a stand-in
//!    source of the keyboard/mouse device ([`crate::native_live`], fed from
//!    the bindings file as it is now, so a rebind takes effect without a
//!    restart); stick entries take signed analog sources (movement, the
//!    weapon wheel's pointing, minigames, per-action axes). Where the
//!    game lists a mapping under the pad button, it is listed under the
//!    stand-in too.
//! 3. Mouse buttons are fed as the device's own sources 0x1000.. through its
//!    set-source `0xa75a50`.
//!
//! The stand-in pad (`larp_hle::modules::gameinput`) then leaves out what is
//! native (`larp_hle::native`). All of it runs on the game's per-frame input
//! update (`0x2232ff0`) thread, under the control system's lock.

// From NativeKeyboardandMouse build 22p (GPL-3.0-or-later,
// github.com/Night6767/NativeKeyboardandMouse). Local changes: stand-in sources read from the
// bindings file as it is now (`native_live`).
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;

use crate::native_gym;
use crate::native_live::{self, STANDINS, Standin};
use crate::native_pool;

/// The one build these addresses are for.
const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
static BASE: AtomicUsize = AtomicUsize::new(0);
/// The per-frame input update (`0x142232ff0`), on the game's update thread.
const INPUT_UPDATE: usize = 0x223_2ff0;
const INPUT_UPDATE_ENTRY: [u8; 6] = [0x56, 0x57, 0x48, 0x83, 0xec, 0x48];

/// Places native input when `LARP_NATIVE_INPUT=1` and the title is the build it knows.
pub fn install(hash: &str, base: usize) {
    // The host's one decision: asked for (`LARP_NATIVE_INPUT=1`, mouse and keyboard
    // on, not `LARP_CONTROLS=pad`). Anything below that fails leaves the host
    // untold ([`larp_hle::native::set_installed`]), so the regular path runs.
    if !larp_hle::native::requested() {
        if larp_hle::native::flag_set() {
            tracing::warn!("native input: mouse and keyboard are off (Enabled = 0 in bindings.ini); not placed");
        }
        return;
    }
    if !hash.eq_ignore_ascii_case(BUILD) {
        tracing::warn!("native input: written for build {BUILD}, this is {hash}; not placed");
        return;
    }
    BASE.store(base, Ordering::Release);
    // SAFETY: the mapped title's code bytes.
    if unsafe { std::slice::from_raw_parts((base + SUBSCRIBE) as *const u8, 4) } != SUBSCRIBE_ENTRY {
        tracing::warn!("native input: 0x41c9310 is not the expected function; not placed");
        return;
    }
    // The look hook is placed first (run.rs) and compares the entry's bytes itself; `fits` would
    // see its jump there now, so only ask whether it went in.
    if !larp_hle::mouselook::installed() {
        tracing::warn!("native input: the title's look function is not the expected one; not placed");
        return;
    }
    write_default_bindings();
    if native_bindings().is_empty() {
        tracing::warn!("native input: no bindings; not placed");
        return;
    }
    // SAFETY: this build; 6 whole instructions: push rsi, push rdi, sub rsp,0x48.
    match unsafe { larp_loader::callhook::hook_entry(base + INPUT_UPDATE, &INPUT_UPDATE_ENTRY, input_update) } {
        Ok(()) => {
            larp_hle::native::set_installed(true);
            tracing::info!("native input: on (keyboard subscribed and bound each frame on the input update)");
            crate::prompt_rebind::install(base);
        }
        Err(e) => tracing::warn!(error = %e, "native input: input update not hooked; off"),
    }
}

/// The shipped bindings, written as the bindings file when there is none.
const DEFAULT_BINDINGS: &str = include_str!("../../../docs/native-bindings.example.ini");

fn write_default_bindings() {
    let path = larp_hle::native::bindings_file();
    if path.exists() {
        return;
    }
    match std::fs::write(&path, DEFAULT_BINDINGS) {
        Ok(()) => tracing::info!(path = %path.display(), "native input: default bindings written"),
        Err(e) => tracing::warn!(path = %path.display(), error = %e, "native input: default bindings not written"),
    }
}

unsafe extern "C" fn input_update(_regs: *mut larp_loader::callhook::Regs) {
    subscribe_keyboard();
    if KBM_SUBSCRIBED.load(Ordering::Relaxed) {
        refresh_bindings();
        feed_mouse_buttons();
        feed_movement();
        camera_view_key();
        feed_wheel();
        feed_axes();
        feed_lean();
        feed_shop_tabs();
        feed_combos();
        feed_action_buttons();
        feed_menu_scroll();
        if BIND_FRAME.fetch_add(1, Ordering::Relaxed).is_multiple_of(10) {
            bind_keyboard();
        }
    }
}

const CONTROLS_COUNT: usize = 0xab7_7bd4;
const CONTROL_SIZE: usize = 0x160;
const SOURCES_CAP: usize = 0xab7_7e80;

/// Copies `len` bytes at `at` of this process, or `None`.
fn copy(at: u64, len: usize) -> Option<Vec<u8>> {
    use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    if at < 0x1_0000 || (at >> 47) != 0 || len == 0 || len > (64 << 20) {
        return None;
    }
    let mut buf = vec![0u8; len];
    let mut done = 0usize;
    // SAFETY: a copy of our own process's memory into our buffer; a missing
    // page makes the call fail.
    let ok = unsafe { ReadProcessMemory(GetCurrentProcess(), at as *const _, buf.as_mut_ptr().cast(), len, &mut done) };
    (ok != 0 && done == len).then_some(buf)
}

fn rd_u32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
fn rd_u64(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}


/// Every 10 input updates, on the game's input-update thread, under the control
/// system's lock ([`bind_keyboard`]): every mapping's SOURCE SET (mapping+0x10: {cap,
/// count, ptr to 12-byte entries {source, second, mode}}, shared between
/// mappings) that holds a bound pad source is replaced by a copy with stand-in sources,
/// in a new buffer from the game's own allocator. Active mappings (+0x41 = 1) are also
/// listed under each stand-in's source record at once, as the game's context activation
/// (`0x1d67c0`) does with `0x1d69d0`; inactive ones get listed by the game when their
/// context activates.
static BIND_FRAME: AtomicU64 = AtomicU64::new(0);
const SYSTEM_LOCK: usize = 0xab7_7b98;
const LOCK_FN: usize = 0x4b40;
const UNLOCK_FN: usize = 0x4d9_dab0;
const GAME_ALLOC: usize = 0x4d9_c140;
const MAP_FIND_INSERT: usize = 0x509_1ff0;
const LIST_APPEND: usize = 0x1d6_9d0;
/// No second source.
const NO_SOURCE: u32 = 0xf000;
/// The pad buttons and their sources: GameInput bit (what larp's stand-in pad
/// sets, for the emulation mask), source id, bindings.ini name. The pad object's
/// +0x30 word that `0x323930` turns into sources holds the title's pad bits, NOT
/// GameInput bits: L2 0x1, R2 0x2, L1 0x4 -> 0x3008, R1 0x8 -> 0x300b, Y 0x10 ->
/// 0x3004, B 0x20 -> 0x3005, A 0x40 -> 0x3006, X 0x80 -> 0x3007, Select 0x100 ->
/// 0x300e, L3 0x200 -> 0x300a, R3 0x400 -> 0x300d, Start 0x800 -> 0x300f, Up
/// 0x1000 -> 0x3000, Right 0x2000 -> 0x3001, Down 0x4000 -> 0x3002, Left 0x8000
/// -> 0x3003 (tried: Q bound as RB acted as Start, E as Y acted as B with
/// the GameInput reading). The L2/R2 bits (0x323c10) are the triggers' digital side.
const NATIVE_PAD: [(u32, u32, &str); 14] = [
    (0x4, 0x3006, "A"),
    (0x8, 0x3005, "B"),
    (0x10, 0x3007, "X"),
    (0x20, 0x3004, "Y"),
    (0x40, 0x3000, "DpadUp"),
    (0x80, 0x3002, "DpadDown"),
    (0x100, 0x3003, "DpadLeft"),
    (0x200, 0x3001, "DpadRight"),
    (0x400, 0x3008, "LB"),
    (0x800, 0x300b, "RB"),
    (0x1000, 0x300a, "LS"),
    (0x2000, 0x300d, "RS"),
    (0x1, 0x300f, "Menu"),
    (0x2, 0x300e, "View"),
];

/// Source ids for one key name of the bindings file: virtual-key codes for
/// keys (left / right Shift, Ctrl, Alt apart), the device's 0x1000.. sources
/// for mouse buttons, and our own codes for the wheel.
/// None for a name it does not know.
pub(crate) fn key_sources(name: &str) -> Vec<u32> {
    let n = name.trim().to_ascii_uppercase();
    if n.len() == 1 && n.as_bytes()[0].is_ascii_alphanumeric() {
        return vec![u32::from(n.as_bytes()[0])];
    }
    if let Some(hex) = n.strip_prefix("0X") {
        return u32::from_str_radix(hex, 16).ok().filter(|v| *v > 6 && *v < 255).into_iter().collect();
    }
    // Numpad0..Numpad9 (VK_NUMPAD0 0x60 ..; NumLock on).
    if let Some(d) = n.strip_prefix("NUMPAD").and_then(|d| d.parse::<u32>().ok()).filter(|d| *d <= 9) {
        return vec![0x60 + d];
    }
    match n.as_str() {
        "BACKSPACE" => vec![0x08],
        "TAB" => vec![0x09],
        "ENTER" => vec![0x0d],
        "SHIFT" => vec![0xa0, 0xa1],
        "CTRL" => vec![0xa2, 0xa3],
        "ALT" => vec![0xa4, 0xa5],
        "ESC" => vec![0x1b],
        "SPACE" => vec![0x20],
        "LEFT" => vec![0x25],
        "UP" => vec![0x26],
        "RIGHT" => vec![0x27],
        "DOWN" => vec![0x28],
        "MOUSE1" => vec![0x1000],
        "MOUSE2" => vec![0x1001],
        "MOUSE3" => vec![0x1002],
        "MOUSE4" => vec![0x1003],
        "MOUSE5" => vec![0x1004],
        // The scroll wheel as two virtual keys (codes Windows leaves unassigned), held for a
        // short pulse per notch in menus; bind them by action name (INPUT_SNIPER_ZOOM_IN_SECONDARY = WheelUp).
        "WHEELUP" => vec![WHEEL_UP_VK],
        "WHEELDOWN" => vec![WHEEL_DOWN_VK],
        _ => Vec::new(),
    }
}

/// From the bindings file: pad source -> (mask bit, entries as (first, second) sources).
/// A button or trigger gets (key, none) per key; a stick axis gets its analog source. Mouse
/// buttons are the KBM device's sources 0x1000.. (fed by [`feed_mouse_buttons`]).
type Native = (u32, u32, Vec<(u32, u32)>);
/// The triggers (analog sources) and the left stick's axes.
const LT_SOURCE: u32 = 0x3009;
/// Pool: the spin button (Y, F by default) held, the mouse sets the cue tip. Space (A) does too while
/// the aim is held ([`TIP_ALT_SOURCE`]): F sits next to D.
const TIP_SOURCE: u32 = 0x3004;
const TIP_ALT_SOURCE: u32 = 0x3006;
const RT_SOURCE: u32 = 0x300c;
const LEFT_X: u32 = 0x3010;
const LEFT_Y: u32 = 0x3011;
const RIGHT_X: u32 = 0x3012;
const RIGHT_Y: u32 = 0x3013;
/// The weapon wheel's pointing: the mouse while the wheel key is held, as two more
/// analog sources of the KBM device (bound as second sources of the right stick).
const WHEEL_X: u32 = 0x2004;
const WHEEL_Y: u32 = 0x2005;
static WHEEL_STATE: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];
/// The movement keys' stick, as two analog sources of the KBM device (its
/// mouse-axis ids, which this build's device update only ever feeds 0, and
/// only on a change of its own state, so these values stay ours).
const MOVE_X: u32 = 0x2000;
const MOVE_Y: u32 = 0x2001;
static MOVE_STATE: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];

/// Each frame: the movement keys as the stick, x = right - left, y = down - up
/// (this game's stick Y is + down: W as +1 walked backwards),
/// sent through the KBM device's set-source as analog values (flags 3), while
/// the game's window is in front.
fn feed_movement() {
    // (0: no key, never down.)
    let [up, down, left, right] = native_live::read(|live| live.moves);
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: the game's own function at its address in this build.
    let set: extern "win64" fn(usize, *mut f32, u32, *const u32, f32) = unsafe { std::mem::transmute(base + KBM_SET_SOURCE) };
    let front = our_window_in_front();
    // SAFETY: plain queries.
    let held = |vk: u32| front && unsafe { GetAsyncKeyState(vk as i32) } < 0;
    let axis = |plus: u32, minus: u32| f32::from(u8::from(held(plus))) - f32::from(u8::from(held(minus)));
    let mut values = [axis(right, left), axis(down, up)];
    // No movement key: a controller's left stick.
    if front && values == [0.0, 0.0] {
        let pad = larp_hle::native::pad_sticks();
        values = [pad[0], pad[1]];
    }
    // Placing the cue ball (or in the aim, where W / S are the stroke) the movement keys are pool's
    // (their own axis sources, `native_live`), not a walk: live, placing the ball across the table
    // walked the player across the room behind the table's camera. Round the table they walk.
    // (pool_placing every frame, first: it must see the key held through the aim, or Space held for the
    // tip as the aim ends reads as a new press and placement sticks on, the walk blocked.)
    let placing = pool_placing();
    if POOL_AIMING.load(Ordering::Relaxed) || placing {
        values = [0.0, 0.0];
    }
    // Mini golf's swing: the putter is the left stick itself.
    if front && let Some(y) = golf_stroke() {
        // Not an exact 0 beside a pushed axis ([`POOL_PAIR_EPSILON`]).
        values = [if y == 0.0 { 0.0 } else { POOL_PAIR_EPSILON }, y];
    }
    for (n, (&source, value)) in [MOVE_X, MOVE_Y].iter().zip(values).enumerate() {
        let mut state = f32::from_bits(MOVE_STATE[n].load(Ordering::Relaxed));
        if state == value {
            continue;
        }
        let flags: u32 = 3;
        set(base + KBM_DEVICE, &mut state, source, &flags, value);
        MOVE_STATE[n].store(value.to_bits(), Ordering::Relaxed);
    }
}

/// Per-action stick axes. A bindings line "Axis INPUT_<NAME> = <plus key>, <minus key>"
/// gives that action's left-stick entries their own signed source (plus = stick right / down,
/// like D / S) instead of the WASD movement source, e.g. aircraft pitch / roll on the numpad.
/// (action hash, source 0x2020 + n); one source per line, whose keys may change.
const AXIS_BASE: u32 = 0x2020;
const AXIS_MAX: usize = 32;
static AXIS_STATE: [AtomicU32; AXIS_MAX] = [const { AtomicU32::new(0) }; AXIS_MAX];
/// Per axis source, the stick axis it replaced (0 none, 1 right X, 2 right Y, 3 left X, 4 left Y):
/// with no key held it carries the mouse pointing's value (right, while pointing is on), else the
/// controller's stick.
static AXIS_STICK: [AtomicU8; AXIS_MAX] = [const { AtomicU8::new(0) }; AXIS_MAX];
/// The mouse pointing's stick values fed last (x, y as the game reads them; 0 when off).
static POINT_FED: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];

/// Pool's left-stick actions: placing the cue ball and the cue tip (X: LR, Y: UD) and the cue's
/// stroke (Y). Each gets an axis source of its own, whatever the bindings say ([`pool_axes`]): on the
/// shared movement source a single movement key did not move the ball, only two at once did.
const POOL_AXES: [(&str, bool); 3] = [
    ("INPUT_MINIGAME_POOL_REPOSITION_CUE_BALL_LR", false),
    ("INPUT_MINIGAME_POOL_REPOSITION_CUE_BALL_UD", true),
    ("INPUT_MINIGAME_POOL_SHOOT_UD", true),
];

/// ([`POOL_AXES`] hash, is Y), once.
fn pool_axes() -> &'static [(u32, bool)] {
    static A: OnceLock<Vec<(u32, bool)>> = OnceLock::new();
    A.get_or_init(|| POOL_AXES.iter().map(|&(name, y)| (action_hash(name), y)).collect())
}

/// What pool's frame feeds ([`set_pool_feed`]): the left stick the mouse sets (tip or stroke),
/// and whether the aim is up at all.
static POOL_LEFT: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];
static POOL_LEFT_ON: AtomicBool = AtomicBool::new(false);
static POOL_AIMING: AtomicBool = AtomicBool::new(false);

/// Mini golf: whether a round's actions are on (from the mapping scan, [`golf_on`]), whether the putter
/// is gripped (the aim button held meanwhile), and the left stick's Y while the mouse has the putter
/// (`u32::MAX`: it does not). The title only takes the stick as the moment to strike (live, a controller's too):
/// the putter does not follow it, its power cycles by itself ([`native_pool::Putt`]).
static GOLF_ACTIVE: AtomicBool = AtomicBool::new(false);
static GOLF_AIMING: AtomicBool = AtomicBool::new(false);
static GOLF_STROKE: AtomicU32 = AtomicU32::new(u32::MAX);

/// Golf has no actions named for it: the left stick's sports pair with the menu's RS (the hole's camera) and
/// the quit button. The right stick's sports action is another sport's.
fn golf_on(on: impl Fn(u32) -> bool) -> bool {
    static H: OnceLock<([u32; 4], u32)> = OnceLock::new();
    let (all, other) = H.get_or_init(|| {
        (["INPUT_SPORTS_LEFT_AXIS_X", "INPUT_SPORTS_LEFT_AXIS_Y", "INPUT_GAME_MENU_RS", "INPUT_MINIGAME_QUIT"].map(action_hash), action_hash("INPUT_SPORTS_RIGHT_AXIS_X"))
    });
    all.iter().all(|&h| on(h)) && !on(*other)
}

fn golf_stroke() -> Option<f32> {
    let bits = GOLF_STROKE.load(Ordering::Relaxed);
    (bits != u32::MAX).then(|| f32::from_bits(bits))
}

/// The cue or the putter is up: the fire button (left mouse) is its stroke and nothing else.
fn stroke_aiming() -> bool {
    POOL_AIMING.load(Ordering::Relaxed) || GOLF_AIMING.load(Ordering::Relaxed)
}

/// The home gym ([`native_gym`]): whether a set's own actions are on (`INPUT_SCRIPT_LT`, `_RT` and
/// `INPUT_MINIGAME_QUIT` together, from the mapping scan).
static GYM_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Whether a home gym set's actions are on ([`native_gym`]).
pub fn gym_active() -> bool {
    GYM_ACTIVE.load(Ordering::Relaxed)
}

/// A script's full menu set is on (a shop's or seller's menu): it has the gym's triggers and quit too, plus the
/// shoulder buttons, which a gym set never turns on (live: both seen on through a shop's menu, neither in a set).
static SCRIPT_MENU: AtomicBool = AtomicBool::new(false);

pub fn script_menu() -> bool {
    SCRIPT_MENU.load(Ordering::Relaxed)
}

fn script_menu_hashes() -> &'static [u32; 2] {
    static H: OnceLock<[u32; 2]> = OnceLock::new();
    H.get_or_init(|| ["INPUT_SCRIPT_LB", "INPUT_SCRIPT_RB"].map(action_hash))
}

fn gym_hashes() -> &'static [u32; 3] {
    static H: OnceLock<[u32; 3]> = OnceLock::new();
    H.get_or_init(|| ["INPUT_SCRIPT_LT", "INPUT_SCRIPT_RT", "INPUT_MINIGAME_QUIT"].map(action_hash))
}


/// The spin button is let go but pool's tip has not got there yet: the title is kept seeing it down ([`native_pool::Out::tip_hold`]).
static POOL_TIP_HOLD: AtomicBool = AtomicBool::new(false);

fn set_pool_feed(out: Option<native_pool::Out>) {
    POOL_AIMING.store(out.is_some(), Ordering::Relaxed);
    POOL_TIP_HOLD.store(out.is_some_and(|o| o.tip_hold), Ordering::Relaxed);
    let left = out.and_then(|o| o.left);
    for (slot, v) in POOL_LEFT.iter().zip(left.unwrap_or([0.0; 2])) {
        slot.store(v.to_bits(), Ordering::Relaxed);
    }
    POOL_LEFT_ON.store(left.is_some(), Ordering::Relaxed);
}

/// The mouse's value for the pool action `hash` (a left-stick axis of [`POOL_AXES`]), if it sets one.
fn pool_left(hash: u32) -> Option<f32> {
    if !POOL_LEFT_ON.load(Ordering::Relaxed) {
        return None;
    }
    let &(_, y) = pool_axes().iter().find(|a| a.0 == hash)?;
    Some(f32::from_bits(POOL_LEFT[usize::from(y)].load(Ordering::Relaxed)))
}

/// The prompt picture (the title's icon number, drawn as the movement keys' caps in key-cap mode:
/// 19 = left / right, 18 = up / down) for `source` if it is one of pool's stick axes: with the
/// pad's stick source gone from those actions the title's walk finds no picture for "Use ... to
/// reposition" / "to pull the cue back", and the line read "Use  to reposition".
///
/// The line "Use ... to reposition" / "... or hold ... to pull the cue back" also reads the movement
/// stick's two sources ([`MOVE_X`] / [`MOVE_Y`], the WASD keys) with no picture of their own: those
/// get one while pool's actions are on (live: the first placeholder of both lines was blank).
pub(crate) fn pool_prompt_icon(source: u32) -> Option<i32> {
    if matches!(source, MOVE_X | MOVE_Y) {
        return (pointing_active(false) == Some(PointMode::Pool)).then_some(if source == MOVE_Y { 18 } else { 19 });
    }
    let (hash, _) = *axis_bindings().iter().find(|a| a.1 == source)?;
    let &(_, y) = pool_axes().iter().find(|a| a.0 == hash)?;
    Some(if y { 18 } else { 19 })
}

/// `true` for the spin action (the cue tip's button) while its let go is held back ([`native_pool::Out::tip_hold`]).
fn pool_tip_held(action: u32) -> bool {
    static A: OnceLock<u32> = OnceLock::new();
    action != 0 && POOL_TIP_HOLD.load(Ordering::Relaxed) && action == *A.get_or_init(|| action_hash(native_live::POOL_SPACE_ACTIONS[1]))
}

/// Pool's two actions that share Space (the pad's A and Y buttons): placing the ball ([`pool_names`]
/// `.0`, outside the aim) and the cue tip (`.1`, inside it). `true` if this action's own `vk` key must
/// not count now: the one that is not wanted in the current state, so a Space press is only ever one.
fn pool_key_masked(action: u32, vk: u32, aiming: bool) -> bool {
    static A: OnceLock<[u32; 2]> = OnceLock::new();
    let [place, tip] = *A.get_or_init(|| native_live::POOL_SPACE_ACTIONS.map(action_hash));
    vk == 0x20 && action != 0 && ((action == place && aiming) || (action == tip && !aiming))
}

/// The aim on foot is on. The game turns it off while the phone is out, also for a call coming in.
static FOOT_AIM_ACTIVE: AtomicBool = AtomicBool::new(false);
/// The aim key's press now held is an aim ([`aim_press`]).
static AIM_PRESS: AtomicBool = AtomicBool::new(false);

/// Whether the held aim key is an aim: from the moment the aim is on during the press, until the key is let
/// go (raising the binoculars or a gun may turn the aim off and on again).
fn aim_press(was: bool, held: bool, aim_on: bool) -> bool {
    held && (was || aim_on)
}

/// Hanging up shares the aim's key (right mouse). The game has no aim while the phone is out, but both
/// actions can be on for a moment around a call: a press that aims never hangs up.
/// `aim_key`: whether the key is the aim's too.
fn hangup_masked(action: u32, aim_key: bool, aim_press: bool) -> bool {
    static HANG_UP: OnceLock<u32> = OnceLock::new();
    aim_press && aim_key && action == *HANG_UP.get_or_init(|| action_hash("INPUT_PHONE_NOTIFICATION_REJECT"))
}

/// While aiming the mouse wheel is the scope's zoom: it does not also swap the items in the hands.
fn swap_wheel_masked(action: u32, vk: u32, aiming: bool) -> bool {
    static SWAP: OnceLock<u32> = OnceLock::new();
    aiming && matches!(vk, WHEEL_UP_VK | WHEEL_DOWN_VK) && action == *SWAP.get_or_init(|| action_hash("INPUT_ITEM_HAND_SWAP"))
}

/// The accept buttons: in pool's aim the fire button (left mouse) is not one of them.
fn is_accept_action(action: u32) -> bool {
    static A: OnceLock<[u32; 3]> = OnceLock::new();
    action != 0 && A.get_or_init(|| ["INPUT_FRONTEND_ACCEPT", "INPUT_CURSOR_ACCEPT", "INPUT_GAME_MENU_ACCEPT"].map(action_hash)).contains(&action)
}

fn axis_bindings() -> &'static [(u32, u32)] {
    static A: OnceLock<Vec<(u32, u32)>> = OnceLock::new();
    A.get_or_init(|| {
        let text = larp_hle::native::bindings_text().unwrap_or_default();
        let mut hashes: Vec<u32> = Vec::new();
        for line in text.lines() {
            let line = line.split(['#', ';']).next().unwrap_or("").trim();
            let Some((name, _)) = line.split_once('=') else { continue };
            let mut words = name.split_whitespace();
            let (Some(kw), Some(action), None) = (words.next(), words.next(), words.next()) else { continue };
            if !kw.eq_ignore_ascii_case("AXIS") || !action.to_ascii_uppercase().starts_with("INPUT_") {
                continue;
            }
            let hash = action_hash(action);
            if hashes.len() < AXIS_MAX && !hashes.contains(&hash) {
                hashes.push(hash);
            }
        }
        for &(hash, _) in pool_axes() {
            if hashes.len() < AXIS_MAX && !hashes.contains(&hash) {
                hashes.push(hash);
            }
        }
        let out: Vec<(u32, u32)> = hashes.into_iter().zip(AXIS_BASE..).collect();
        let txt: Vec<String> = out.iter().map(|(h, s)| format!("{h:#010x} -> {s:#x}")).collect();
        tracing::info!(axes = %txt.join("; "), "native input: per-action stick axes");
        out
    })
}

fn axis_source_for(hash: u32) -> Option<u32> {
    axis_bindings().iter().find(|a| a.0 == hash).map(|a| a.1)
}

/// How far off 0 the idle axis of pool's placement pair is held while the other is pushed. Live: with
/// the idle one at exactly 0 a single key moved nothing (0.001, 0.005 and 0.02 all move the ball
/// in a straight line); the title seems to read an exact 0 beside a pushed axis as no stick.
const POOL_PAIR_EPSILON: f32 = 0.005;

/// Whether the axis `hash` (its source number `n`) is pushed by a key or the mouse now.
fn axis_pushed(hash: u32, front: bool, held: &dyn Fn(u32) -> bool) -> bool {
    let (plus, minus) = native_live::read(|live| live.axes.get(&hash).copied()).unwrap_or_default();
    held(plus) || held(minus) || (front && pool_left(hash).is_some_and(|v| v != 0.0))
}

/// The other axis of pool's placement pair.
fn placement_partner(hash: u32) -> Option<u32> {
    let [lr, ud] = [action_hash(POOL_AXES[0].0), action_hash(POOL_AXES[1].0)];
    if hash == lr { Some(ud) } else if hash == ud { Some(lr) } else { None }
}

/// Each frame: every per-action axis as plus - minus (analog, flags 3), while in front.
fn feed_axes() {
    let axes = axis_bindings();
    if axes.is_empty() {
        return;
    }
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: the game's own function at its address in this build.
    let set: extern "win64" fn(usize, *mut f32, u32, *const u32, f32) = unsafe { std::mem::transmute(base + KBM_SET_SOURCE) };
    let front = our_window_in_front();
    // The wheel's virtual keys too, e.g. scrolling a menu's text.
    let held = |vk: u32| front && vk_down(vk);
    for &(hash, source) in axes {
        let (plus, minus) = native_live::read(|live| live.axes.get(&hash).copied()).unwrap_or_default();
        let n = (source - AXIS_BASE) as usize;
        let mut value = f32::from(u8::from(held(plus))) - f32::from(u8::from(held(minus)));
        let stick = AXIS_STICK[n].load(Ordering::Relaxed);
        if value == 0.0 && let Some(mouse) = pool_left(hash) {
            value = mouse;
        }
        if value == 0.0 && (stick == 1 || stick == 2) {
            value = f32::from_bits(POINT_FED[usize::from(stick - 1)].load(Ordering::Relaxed));
        }
        if value == 0.0 && stick != 0 && front {
            // pad_sticks: left x, y, right x, y.
            value = larp_hle::native::pad_sticks()[[2, 3, 0, 1][usize::from(stick - 1)]];
        }
        // Pool's placement: a stick axis that is exactly 0 beside the other one pushed is read as no
        // stick at all, so a single key moved nothing (only two at once did, a diagonal). A pad's
        // axis is never exactly 0; this one is a hair off it.
        if value == 0.0
            && let Some(partner) = placement_partner(hash)
            && axis_pushed(partner, front, &held)
        {
            value = POOL_PAIR_EPSILON;
        }
        let mut state = f32::from_bits(AXIS_STATE[n].load(Ordering::Relaxed));
        if state == value {
            continue;
        }
        let flags: u32 = 3;
        set(base + KBM_DEVICE, &mut state, source, &flags, value);
        AXIS_STATE[n].store(value.to_bits(), Ordering::Relaxed);
    }
}

/// Each frame: the lean action's "Axis" keys, plus - minus, as the pretend pad's left stick. On a
/// lift ([`LIFT_ACTIVE`]) the movement keys move it too: W raises, S lowers, as its prompt says.
fn feed_lean() {
    let (plus, minus) = native_live::read(|live| live.axes.get(&action_hash(LEAN_ACTION)).copied()).unwrap_or_default();
    let [up, down, _, _] = native_live::read(|live| live.moves);
    let lift = LIFT_ACTIVE.load(Ordering::Relaxed);
    let front = our_window_in_front();
    let held = |vk: u32| front && vk_down(vk);
    let back = held(plus) || (lift && held(down));
    let forward = held(minus) || (lift && held(up));
    larp_hle::native::set_lean(f32::from(u8::from(back)) - f32::from(u8::from(forward)));
}

/// A scissor lift is up: the lean action on with no throttle (on a bike or in a car the throttle is
/// on too). Its raise / lower is the lean, read from a pad's left stick only (live: W / S did nothing,
/// Shift raised it, and Ctrl, a controller's B, got off the lift instead of lowering it).
static LIFT_ACTIVE: AtomicBool = AtomicBool::new(false);

fn throttle_hash() -> u32 {
    static H: OnceLock<u32> = OnceLock::new();
    *H.get_or_init(|| action_hash("INPUT_VEH_ACCELERATE"))
}

/// A shop's or the wardrobe's tabs are on (from the mapping scan): the second pair of tab actions, which no
/// other menu turns on.
static SHOP_TABS_ACTIVE: AtomicBool = AtomicBool::new(false);

/// The tab actions whose lines name the keys, left and right, then the one that tells those menus.
fn shop_tab_hashes() -> &'static [u32; 3] {
    static H: OnceLock<[u32; 3]> = OnceLock::new();
    H.get_or_init(|| ["INPUT_GAME_MENU_TAB_LEFT", "INPUT_GAME_MENU_TAB_RIGHT", "INPUT_GAME_MENU_TAB_LEFT_ALT"].map(action_hash))
}

/// Each frame: those tabs' keys, as the pretend pad's shoulder buttons. The same actions fed as keys change
/// nothing there (live; a controller's own buttons do).
fn feed_shop_tabs() {
    let up = SHOP_TABS_ACTIVE.load(Ordering::Relaxed) && our_window_in_front();
    let held = |action: u32| up && native_live::read(|live| live.actions.get(&action).is_some_and(|a| a.keys.iter().any(|&vk| vk_down(vk))));
    let [left, right, _] = *shop_tab_hashes();
    larp_hle::native::set_shop_tabs(held(left), held(right));
}

/// The close aim (down the sights / optic) is on: on foot, not in vehicles.
static CLOSE_AIM_ACTIVE: AtomicBool = AtomicBool::new(false);

fn close_aim_hash() -> u32 {
    static H: OnceLock<u32> = OnceLock::new();
    *H.get_or_init(|| action_hash("INPUT_ACCURATE_AIM"))
}

/// The horn is on: in a vehicle. Its key as a key source only taps it (a short honk however long it is
/// held, live), so it holds the pretend pad's left stick click instead, which honks as long as it is held.
static HORN_ACTIVE: AtomicBool = AtomicBool::new(false);

fn horn_hash() -> u32 {
    static H: OnceLock<u32> = OnceLock::new();
    *H.get_or_init(|| action_hash("INPUT_VEH_HORN"))
}

/// Whether the window in front belongs to this process (the game's).
fn our_window_in_front() -> bool {
    // Every key native input reads goes through this: none while the F10 menu is up.
    if larp_hle::native::blocked() {
        return false;
    }
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    // SAFETY: plain queries.
    unsafe {
        let window = GetForegroundWindow();
        let mut pid = 0u32;
        GetWindowThreadProcessId(window, &mut pid);
        !window.is_null() && pid == windows_sys::Win32::System::Threading::GetCurrentProcessId()
    }
}

fn native_bindings() -> &'static [Native] {
    static B: OnceLock<Vec<Native>> = OnceLock::new();
    B.get_or_init(|| {
        let text = larp_hle::native::bindings_text().unwrap_or_default();
        let mut out: Vec<Native> = Vec::new();
        let mut moves = [false; 4]; // up, down, left, right: has a line
        for line in text.lines() {
            let line = line.split(['#', ';']).next().unwrap_or("").trim();
            let Some((name, keys)) = line.split_once('=') else { continue };
            let name = name.trim();
            let srcs: Vec<u32> = keys.split(',').flat_map(key_sources).collect();
            if srcs.is_empty() && pad_source(name).is_none() {
                continue;
            }
            if let Some(d) = ["MoveUp", "MoveDown", "MoveLeft", "MoveRight"].iter().position(|n| n.eq_ignore_ascii_case(name)) {
                moves[d] = true;
                continue;
            }
            let target = if name.eq_ignore_ascii_case("LT") {
                Some((larp_hle::native::NATIVE_LT, LT_SOURCE))
            } else if name.eq_ignore_ascii_case("RT") {
                Some((larp_hle::native::NATIVE_RT, RT_SOURCE))
            } else {
                NATIVE_PAD.iter().find(|p| p.2.eq_ignore_ascii_case(name)).map(|p| (p.0, p.1))
            };
            if let Some((bit, source)) = target {
                out.push((source, bit, srcs.into_iter().map(|s| (s, NO_SOURCE)).collect()));
            }
        }
        // The Menu button is placed even with no line: Esc always works it.
        if !out.is_empty() && !out.iter().any(|b| b.0 == native_live::MENU_SOURCE) {
            out.push((native_live::MENU_SOURCE, 0x1, Vec::new()));
        }
        if moves.iter().all(|&m| m) {
            // The keys as two analog sources of the KBM device ([`feed_movement`]).
            out.push((LEFT_X, larp_hle::native::NATIVE_LEFT_STICK, vec![(MOVE_X, NO_SOURCE)]));
            out.push((LEFT_Y, larp_hle::native::NATIVE_LEFT_STICK, vec![(MOVE_Y, NO_SOURCE)]));
            // The right stick's entries take the wheel's pointing (only non-zero while the
            // wheel key is held, or a delta-mode minigame's counts).
            out.push((RIGHT_X, 0, vec![(WHEEL_X, NO_SOURCE)]));
            out.push((RIGHT_Y, 0, vec![(WHEEL_Y, NO_SOURCE)]));
        } else {
            tracing::warn!("native input: MoveUp, MoveDown, MoveLeft and MoveRight each need a line with a known key; the keyboard does not move the player");
        }
        let txt: Vec<String> = out.iter().map(|(s, _, k)| format!("{s:#x}<-{k:x?}")).collect();
        tracing::info!(path = %larp_hle::native::bindings_file().display(), bindings = %txt.join(" "), "native input: native bindings (pad source <- (source, second))");
        out
    })
}

/// The KBM device's mouse button sources: Mouse1 (left) .. Mouse5, as
/// `key_sources` names them. (0x1008/0x1009 wheel, 0x100a/0x100b and
/// 0x2000/0x2001 movement are the device's own, fed 0 by its update 0x5457890.)
const MOUSE_SOURCES: [(u32, i32); 5] = [(0x1000, 0x01), (0x1001, 0x02), (0x1002, 0x04), (0x1003, 0x05), (0x1004, 0x06)];
const KBM_SET_SOURCE: usize = 0xa7_5a50;
const KBM_DEVICE: usize = 0x9ab_1bc0;
static MOUSE_STATE: [AtomicU32; 5] = [const { AtomicU32::new(0) }; 5];

/// Each frame on the input-update thread: the mouse buttons into the KBM
/// device as its own sources, through the device's own set-source function
/// `0xa75a50(device, &state, source, &flags, value)` (sends an event to the
/// device's listeners, the control system, when the value changes) - the path
/// its update feeds the wheel and movement through. Only while the game holds
/// the mouse (gameplay); in menus the menu mouse keeps clicks.
fn feed_mouse_buttons() {
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: the game's own function at its address in this build.
    let set: extern "win64" fn(usize, *mut f32, u32, *const u32, f32) = unsafe { std::mem::transmute(base + KBM_SET_SOURCE) };
    // Not with the F10 menu up or another window in front: the buttons are let go.
    let captured = larp_hle::native::mouse_captured() && our_window_in_front();
    // The gym's tap: in a set the left mouse is the pretend pad's A (`INPUT_SCRIPT_RDOWN`, the cardio machines'
    // spammed press and the weights' push harder), so a set plays one-handed on the mouse. A pad button, not a
    // binding: the action is every script's A ([`larp_hle::native::set_gym_tap`]).
    // SAFETY: a plain query.
    larp_hle::native::set_gym_tap(captured && GYM_ACTIVE.load(Ordering::Relaxed) && unsafe { GetAsyncKeyState(0x01) } < 0);
    for (n, &(source, vk)) in MOUSE_SOURCES.iter().enumerate() {
        // SAFETY: a plain query.
        let mut down = captured && unsafe { GetAsyncKeyState(vk) } < 0;
        // Pool's aim: the left mouse is not the title's own button 0x1000 either (the power is RT's).
        down &= !(vk == 0x01 && stroke_aiming());
        // The gym's set: the left mouse does nothing and the right one is the set only (both triggers' depth).
        down &= !(vk <= 0x02 && GYM_ACTIVE.load(Ordering::Relaxed));
        let value: f32 = if down { 1.0 } else { 0.0 };
        let held = f32::from_bits(MOUSE_STATE[n].load(Ordering::Relaxed));
        if held == value {
            continue;
        }
        // Pressed 7 / released 0xb, as the keyboard's events (0x43a1890).
        let flags: u32 = if down { 7 } else { 0xb };
        let mut state = held;
        set(base + KBM_DEVICE, &mut state, source, &flags, value);
        MOUSE_STATE[n].store(value.to_bits(), Ordering::Relaxed);
    }
}


/// The value (key + 8) of `key`'s source record, found or made by the game's
/// own find-or-insert; checked to hold `key`.
fn record_value(find_insert: extern "win64" fn(usize, *mut u8, *const u32) -> usize, base: usize, key: u32) -> Option<u64> {
    let mut out = [0u8; 0x40];
    find_insert(base + SOURCES_CAP, out.as_mut_ptr(), &key);
    let gbase = u64::from_le_bytes(out[0..8].try_into().unwrap());
    let idx = u64::from(u32::from_le_bytes(out[0xc..0x10].try_into().unwrap()));
    if gbase == 0 {
        return None;
    }
    let val = gbase + (idx >> 4) * 0x790 + (idx & 0xf) * 0x78 + 0x18;
    let k = copy(val - 8, 4)?;
    (rd_u32(&k, 0) == key).then_some(val)
}

/// Whether the record list at `list` ({cap, count, ptr}) holds mapping `m`.
fn list_has(list: u64, m: u64) -> bool {
    let Some(h) = copy(list, 0x10) else { return true }; // unreadable: never append
    let (n, p) = (rd_u32(&h, 4) as usize, rd_u64(&h, 8));
    if n == 0 {
        return false;
    }
    if n > 4096 {
        return true;
    }
    copy(p, n * 8).is_none_or(|l| (0..n).any(|q| rd_u64(&l, q * 8) == m))
}

fn bind_keyboard() {
    let table = native_bindings();
    if table.is_empty() {
        return;
    }
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: the game's own functions at their checked addresses (this build).
    let (lock, unlock) = unsafe { (std::mem::transmute::<usize, extern "win64" fn(usize)>(base + LOCK_FN), std::mem::transmute::<usize, extern "win64" fn(usize)>(base + UNLOCK_FN)) };
    let alloc: extern "win64" fn(usize, usize) -> usize = unsafe { std::mem::transmute(base + GAME_ALLOC) };
    let find_insert: extern "win64" fn(usize, *mut u8, *const u32) -> usize = unsafe { std::mem::transmute(base + MAP_FIND_INSERT) };
    let append: extern "win64" fn(usize, usize, usize) = unsafe { std::mem::transmute(base + LIST_APPEND) };
    lock(base + SYSTEM_LOCK);
    // Every bound key gets its source record NOW, before any set names it: the
    // game's per-source walk (0xeeae10) looks up a mapping's other sources with
    // find-or-insert while it still holds a pointer into the map; inserting a
    // key's first record there can grow the map and leave that pointer dangling
    // (seen as a crash at 0xee8e15 with no listing of ours).
    let _ = action_bindings();
    let presses = PRESSES.lock().map_or(0, |c| c.len());
    let values = VALUES.lock().map_or(0, |c| c.len());
    for key in (0..presses).map(button_src).chain((0..values).map(value_src)) {
        let mut out = [0u8; 0x40];
        find_insert(base + SOURCES_CAP, out.as_mut_ptr(), &key);
    }
    for &(_, key) in axis_bindings() {
        let mut out = [0u8; 0x40];
        find_insert(base + SOURCES_CAP, out.as_mut_ptr(), &key);
    }
    for (_, _, pairs) in table {
        for &(first, second) in pairs {
            for key in [first, second] {
                if key != NO_SOURCE {
                    let mut out = [0u8; 0x40];
                    find_insert(base + SOURCES_CAP, out.as_mut_ptr(), &key);
                }
            }
        }
    }
    let (mut sets, mut added, mut listed, mut bits) = (0u64, 0u64, 0u64, 0u32);
    // The actions on this frame, by name hash (the gym's set is told by its own actions being on).
    let mut active: std::collections::HashSet<u32> = Default::default();
    if let Some(h) = copy((base + CONTROLS_COUNT) as u64, 12) {
        let (count, cptr) = (rd_u32(&h, 0) as usize, rd_u64(&h, 4));
        if count > 0 && count < 100_000 && let Some(c) = copy(cptr, count * CONTROL_SIZE) {
            // Every mapping: those on the controls' own lists, and those the pad sources'
            // records list (context mappings, e.g. the car's: VEH_BRAKE's
            // active mapping was not on its control's list).
            let cands = mapping_candidates(base as u64, &c, count);
            {
                for m in cands {
                    let Some(mb) = copy(m, 0x48) else { continue };
                    let ctl = usize::from(u16::from_le_bytes([mb[0x18], mb[0x19]]));
                    if ctl >= count {
                        continue;
                    }
                    let obj = &c[ctl * CONTROL_SIZE..(ctl + 1) * CONTROL_SIZE];
                    let set = rd_u64(&mb, 0x10);
                    let Some(sh) = copy(set, 0x10) else { continue };
                    let (cap, cnt, eptr) = (rd_u32(&sh, 0) as usize, rd_u32(&sh, 4) as usize, rd_u64(&sh, 8));
                    if cnt == 0 || cnt > 32 || cap < cnt {
                        continue;
                    }
                    let Some(e) = copy(eptr, cnt * 12) else { continue };
                    let entries: Vec<(u32, u32, u32)> = (0..cnt).map(|j| (rd_u32(&e, j * 12), rd_u32(&e, j * 12 + 4), rd_u32(&e, j * 12 + 8))).collect();
                    // Keys this set should also hold: per pad button entry without a second source.
                    let mut want: Vec<(u32, u32, u32)> = Vec::new(); // (first, second, mode)
                    // Sticks (both classes): the pad entry itself takes the movement / wheel
                    // source (or a key) as its SECOND source, count unchanged. 0x41c26d0 then
                    // gives the larger of the two WITH its sign, as entry 0's result
                    // (appended entries' values were dropped, and growing the result
                    // array broke the mappings). Buttons of stage mappings likewise.
                    let vt_now = rd_u64(&mb, 0).wrapping_sub(base as u64);
                    // Keys bound to this ACTION by name (INPUT_... = key in the bindings: the
                    // control's +0x128 is joaat of its name).
                    note_pointing_mapping(m, ctl as u16, rd_u32(obj, 0x128));
                    if mb[0x41] == 1 {
                        active.insert(rd_u32(obj, 0x128));
                    }
                    let hash = rd_u32(obj, 0x128);
                    let named = if hash != 0 && native_live::read(|live| live.actions.contains_key(&hash)) { hash } else { 0 };
                    // "none" in its line: no pad-line keys for this action.
                    let blocked = action_blocked(rd_u32(obj, 0x128));
                    // A blocked action with a button beside its stick (a shop's tabs) keeps the stick the pad's;
                    // its keys go with the button, below.
                    let keeps_stick = blocked && axis_source_for(hash).is_none() && entries.iter().any(|x| !is_stick(x.0) && x.1 == NO_SOURCE && table.iter().any(|t| t.0 == x.0));
                    let has_stick = !keeps_stick && entries.iter().any(|x| is_stick(x.0) && x.1 == NO_SOURCE && table.iter().any(|t| t.0 == x.0));
                    if (has_stick && vt_now == CLASS_PLAIN) || vt_now == CLASS_STEPS || vt_now == CLASS_THRESHOLD {
                        for x in &entries {
                            if let Some(t) = table.iter().find(|t| t.0 == x.0) {
                                bits |= t.1;
                            }
                        }
                        if patch_seconds(m, &entries, table, alloc, vt_now == CLASS_PLAIN, named, axis_source_for(hash), blocked, hash == action_hash(LEAN_ACTION)) {
                            sets += 1;
                            added += 1;
                        }
                        continue;
                    }
                    // (pad source, stand-in): the stand-ins this mapping holds.
                    let mut mine: Vec<(u32, u32)> = Vec::new();
                    let mut own_given = false;
                    let mut own_source = None;
                    for &(src, second, mode) in &entries {
                        if second != NO_SOURCE || is_stick(src) {
                            continue;
                        }
                        let Some((_, bit, _)) = table.iter().find(|t| t.0 == src) else { continue };
                        bits |= bit;
                        // One stand-in per button, appended with the pad entry's mode; the
                        // first carries the action's own keys too.
                        let standin = Standin { button: src, action: named, own: named != 0 && !own_given };
                        let Some(source) = press_source(standin) else { continue };
                        if standin.own {
                            own_given = true;
                            own_source = Some(source);
                        }
                        mine.push((src, source));
                        if !entries.iter().any(|x| x.0 == source || x.1 == source) && !want.iter().any(|w| w.0 == source) {
                            want.push((source, NO_SOURCE, mode));
                        }
                    }
                    // No bound button to go with: the action's own keys alone. A combined value
                    // APPENDED as an entry of its own (as a second source, W did
                    // not drive VEH_ACCELERATE, while LMB, an appended entry, did).
                    if named != 0 && !own_given && vt_now == CLASS_PLAIN && let Some(source) = press_source(Standin { button: 0, action: named, own: true }) {
                        own_source = Some(source);
                        let pad_mode = entries.iter().find(|x| x.0 >= 0x3000 && !is_stick(x.0)).map_or(0, |x| x.2);
                        if !entries.iter().any(|x| x.0 == source || x.1 == source) {
                            want.push((source, NO_SOURCE, pad_mode));
                        }
                    }
                    // Their records before any set names them or any list is read.
                    for key in mine.iter().map(|m| m.1).chain(own_source) {
                        let mut out = [0u8; 0x40];
                        find_insert(base + SOURCES_CAP, out.as_mut_ptr(), &key);
                    }
                    if !want.is_empty() {
                        // A mapping (0x60, built by 0x1405630)
                        // keeps one 8-byte STATE per source entry (+0x48 cap, +0x4c count,
                        // +0x50 ptr, inline at +0x58), sized to its set's count; 0xee8c00
                        // evaluates entry n with state n (0xee9340 writes state+4), so
                        // growing the SHARED set overran every user's state array into
                        // the next mapping's vtable. Now: this mapping alone gets its own
                        // set (old entries + keys) and a state array of the same length.
                        let vtable = rd_u64(&mb, 0).wrapping_sub(base as u64);
                        if vtable == CLASS_STEPS {
                            // Stage mappings (0x1405930, evaluated by 0xee9550): their stages
                            // name set entries by index, so entries are not added; each pad
                            // entry gets the key as its SECOND source instead (the game
                            // combines the two, larger wins), the count unchanged.
                            if patch_seconds(m, &entries, table, alloc, false, 0, None, false, hash == action_hash(LEAN_ACTION)) {
                                sets += 1;
                                added += 1;
                            }
                            continue;
                        }
                        if vtable != CLASS_PLAIN {
                            continue;
                        }
                        let total = cnt + want.len();
                        let Some(st) = copy(m + 0x48, 0x10) else { continue };
                        let (st_cnt, st_ptr) = (rd_u32(&st, 4) as usize, rd_u64(&st, 8));
                        // The per-entry RESULT array (+0x28 cap, +0x2c count, +0x30 ptr, inline
                        // at +0x38): 0x41c2690 writes entry n's source and value there, only if
                        // n < its count (0x1405720 sizes it to the set, 0x00f000ff each). It is
                        // left as it is (growing it broke the mappings).
                        let Some(rs) = copy(m + 0x28, 0x10) else { continue };
                        let rs_cnt = rd_u32(&rs, 4) as usize;
                        if st_cnt != cnt || st_cnt > 32 || rs_cnt != cnt {
                            continue;
                        }
                        let Some(old_states) = copy(st_ptr, st_cnt * 8) else { continue };
                        // New states as the constructor makes them: (u64) owner+0x10.
                        let owner = rd_u64(&mb, 0x8);
                        let Some(ow) = copy(owner + 0x10, 4) else { continue };
                        let fresh = u64::from(rd_u32(&ow, 0));
                        let states = alloc(8, total * 8);
                        let new_set = alloc(8, 0x10 + total * 12);
                        if states == 0 || new_set == 0 {
                            continue;
                        }
                        // SAFETY: `states` and `new_set` are the game's fresh allocations of
                        // the sizes asked; the mapping is the game's, written on its input
                        // thread under its lock: the state array first (pointer, capacity,
                        // count), then the set pointer, so entries never outnumber states.
                        unsafe {
                            std::ptr::copy_nonoverlapping(old_states.as_ptr(), states as *mut u8, st_cnt * 8);
                            for j in st_cnt..total {
                                ((states + j * 8) as *mut u64).write_unaligned(fresh);
                            }
                            let hdr = new_set as *mut u32;
                            hdr.write_unaligned(total as u32);
                            hdr.add(1).write_unaligned(total as u32);
                            ((new_set + 8) as *mut u64).write_unaligned((new_set + 0x10) as u64);
                            let ents = new_set + 0x10;
                            std::ptr::copy_nonoverlapping(e.as_ptr(), ents as *mut u8, cnt * 12);
                            for (j, &(first, sec, mode)) in want.iter().enumerate() {
                                let at = (ents + (cnt + j) * 12) as *mut u32;
                                at.write_unaligned(first);
                                at.add(1).write_unaligned(sec);
                                at.add(2).write_unaligned(mode);
                            }
                            std::sync::atomic::fence(Ordering::Release);
                            ((m + 0x50) as *mut u64).write_volatile(states as u64);
                            ((m + 0x48) as *mut u32).write_volatile(total as u32);
                            ((m + 0x4c) as *mut u32).write_volatile(total as u32);
                            std::sync::atomic::fence(Ordering::Release);
                            ((m + 0x10) as *mut u64).write_volatile(new_set as u64);
                        }
                        if let Some(source) = own_source {
                            note_prompt_set(new_set, source, hash);
                        }
                        sets += 1;
                        added += want.len() as u64;
                    }
                    // Mirror the game's own listing: wherever the game lists this mapping
                    // under one of its pad buttons (record list A or B), list it under that
                    // button's keys in the same list. Contexts activated before the patch
                    // (boot menus, a cutscene that just started) otherwise never hear the
                    // keys. Only mappings the game itself listed (listing 232 unlisted
                    // ones left dangling pointers).
                    if mb[0x41] == 1 {
                        for &(src, source) in &mine {
                            let Some(pval) = record_value(find_insert, base, src) else { continue };
                            for which in 0..2u64 {
                                if !list_has(pval + which * 0x10, m) {
                                    continue;
                                }
                                let Some(kval) = record_value(find_insert, base, source) else { continue };
                                if !list_has(kval + which * 0x10, m) {
                                    append(kval as usize, (kval + which * 0x10) as usize, m as usize);
                                    listed += 1;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    // Mappings for bound actions the game left without one (records first, then make).
    {
        if let Some(h) = copy((base + CONTROLS_COUNT) as u64, 12) {
            let (count, cptr) = (rd_u32(&h, 0) as usize, rd_u64(&h, 4));
            if let Some(c) = (count > 0 && count < 100_000).then(|| copy(cptr, count * CONTROL_SIZE)).flatten() {
                created_mappings_pass(base as u64, &c, count, alloc, find_insert, append);
            }
        }
    }
    unlock(base + SYSTEM_LOCK);
    let script_menu = script_menu_hashes().iter().any(|h| active.contains(h));
    SCRIPT_MENU.store(script_menu, Ordering::Relaxed);
    let gym = !script_menu && gym_hashes().iter().all(|h| active.contains(h));
    if GYM_ACTIVE.swap(gym, Ordering::Relaxed) != gym {
        tracing::info!(on = gym, "native input: gym set actions (in a set the left mouse is the tap, the pretend pad's A)");
    }
    GOLF_ACTIVE.store(golf_on(|h| active.contains(&h)), Ordering::Relaxed);
    SHOP_TABS_ACTIVE.store(active.contains(&shop_tab_hashes()[2]), Ordering::Relaxed);
    CLOSE_AIM_ACTIVE.store(active.contains(&close_aim_hash()), Ordering::Relaxed);
    HORN_ACTIVE.store(active.contains(&horn_hash()), Ordering::Relaxed);
    FOOT_AIM_ACTIVE.store(active.contains(&action_hash("INPUT_AIM")), Ordering::Relaxed);
    LIFT_ACTIVE.store(active.contains(&action_hash(LEAN_ACTION)) && !active.contains(&throttle_hash()), Ordering::Relaxed);
    if bits != 0 {
        larp_hle::native::NATIVE_BUTTONS.fetch_or(bits, Ordering::Relaxed);
    }
    if sets + listed > 0 {
        tracing::info!(sets, entries = added, active_mappings_listed = listed, native_buttons = format_args!("{bits:#x}"), "native input: keyboard bindings written");
    }
}

/// Each frame (on the game's input-update thread, from the entry of `0x2232ff0`) the
/// game's own `0x41c9310(registry index 0)` = subscribe the control system to
/// the keyboard/mouse device. Idempotent in the game (an index already in one
/// of its 8 subscription slots returns at once). Only called once the game has
/// subscribed its own pad (slot 0 byte holds a registry index 1..31), so the
/// control system and its lock are built.
const SUBSCRIBE: usize = 0x41c_9310;
const SUBSCRIBE_ENTRY: [u8; 4] = [0x56, 0x57, 0x53, 0x48];
/// The control system's 8 subscription slots: 0x30 each, device index byte at +0x28 (0xff free).
const SUB_SLOTS: usize = 0xab7_a0c0;
static KBM_SUBSCRIBED: AtomicBool = AtomicBool::new(false);

fn subscribe_keyboard() {
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: bytes of the mapped title's .data (always mapped).
    let slots: [u8; 8] = std::array::from_fn(|n| unsafe { ((base + SUB_SLOTS + n * 0x30 + 0x28) as *const u8).read_volatile() });
    let pad = slots.iter().any(|s| (1..0x20).contains(s));
    if pad && slots.contains(&0) {
        if !KBM_SUBSCRIBED.swap(true, Ordering::AcqRel) {
            tracing::info!(slots = ?slots, "native input: keyboard/mouse subscribed to the control system");
        }
        return;
    }
    if KBM_SUBSCRIBED.swap(false, Ordering::AcqRel) {
        tracing::info!(slots = ?slots, "native input: keyboard subscription gone (the game reset its slots); subscribing again");
    }
    // Wait until the game itself has subscribed a pad (an index 1..31 in some slot).
    if !pad {
        return;
    }
    // SAFETY: the entry was checked at install; the game's own function, on its
    // own input thread, with a registry index it range-checks itself.
    let f: extern "win64" fn(u8) = unsafe { std::mem::transmute(base + SUBSCRIBE) };
    f(0);
}

/// The keys native-bindings.ini gives each controller button, for the key
/// pictures in the title's prompts (`larp_game::prompts::use_bound_keys`);
/// `None` unless native input is on (asked for and placed: after [`install`]).
pub fn prompt_keys() -> Option<Vec<(larp_core::pad::PadControl, Vec<u8>)>> {
    if !larp_hle::native::enabled() {
        return None;
    }
    let text = larp_hle::native::bindings_text()?;
    Some(prompt_keys_in(&text))
}

/// The button keys as the file has them now, for the prompts drawn after a
/// rebind (`prompt_rebind`).
pub static PROMPT_KEYS: std::sync::Mutex<Vec<(larp_core::pad::PadControl, Vec<u8>)>> = std::sync::Mutex::new(Vec::new());

/// A button line's pad source.
fn pad_source(name: &str) -> Option<u32> {
    if name.eq_ignore_ascii_case("LT") {
        Some(LT_SOURCE)
    } else if name.eq_ignore_ascii_case("RT") {
        Some(RT_SOURCE)
    } else {
        NATIVE_PAD.iter().find(|p| p.2.eq_ignore_ascii_case(name)).map(|p| p.1)
    }
}

/// Reads the bindings file again once it changed.
fn refresh_bindings() {
    if !native_live::refresh(pad_source) {
        return;
    }
    if let Some(keys) = prompt_keys() {
        *PROMPT_KEYS.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = keys;
    }
}

fn prompt_keys_in(text: &str) -> Vec<(larp_core::pad::PadControl, Vec<u8>)> {
    use larp_core::pad::PadControl as P;
    let names: [(&str, P); 22] = [
        ("A", P::A), ("B", P::B), ("X", P::X), ("Y", P::Y), ("LB", P::LeftShoulder), ("RB", P::RightShoulder),
        ("LS", P::LeftStick), ("RS", P::RightStick), ("Menu", P::Menu), ("View", P::View), ("DpadUp", P::Up),
        ("DpadDown", P::Down), ("DpadLeft", P::Left), ("DpadRight", P::Right), ("LT", P::LeftTrigger),
        ("RT", P::RightTrigger), ("MoveUp", P::LeftStickUp), ("MoveDown", P::LeftStickDown),
        ("MoveLeft", P::LeftStickLeft), ("MoveRight", P::LeftStickRight), ("LookUp", P::RightStickUp),
        ("LookDown", P::RightStickDown),
    ];
    let mut out: Vec<(P, Vec<u8>)> = Vec::new();
    for line in text.lines() {
        let line = line.split(['#', ';']).next().unwrap_or("").trim();
        let Some((name, keys)) = line.split_once('=') else { continue };
        let Some(&(_, control)) = names.iter().find(|(n, _)| n.eq_ignore_ascii_case(name.trim())) else { continue };
        // As virtual keys for the pictures: the mouse's buttons 1/2/4/5/6, Shift/Ctrl/Alt as one key.
        let vks: Vec<u8> = keys
            .split(',')
            .filter_map(|k| key_sources(k).first().copied())
            .map(|s| match s {
                0x1000 => 0x01,
                0x1001 => 0x02,
                0x1002 => 0x04,
                0x1003 => 0x05,
                0x1004 => 0x06,
                0xa0 => 0x10,
                0xa2 => 0x11,
                0xa4 => 0x12,
                other => other as u8,
            })
            .collect();
        if !vks.is_empty() {
            out.push((control, vks));
        }
    }
    // Esc always pauses: it is the Pause prompt's key.
    let esc = native_live::VK_ESC as u8;
    match out.iter_mut().find(|k| k.0 == P::Menu) {
        Some(menu) => menu.1.insert(0, esc),
        None => out.push((P::Menu, vec![esc])),
    }
    out
}

/// Mapping classes (vtable RVAs): plain (0x60, ctor 0x1405630, evaluated by
/// 0xee8c00) and stages (0x78, ctor 0x1405930, 0xee9550: stages from the
/// owner name set entries by index, e.g. the menus' press-and-repeat).
const CLASS_PLAIN: u64 = 0x65b_4c80;
const CLASS_STEPS: u64 = 0x65b_4e00;
/// Threshold mappings (0x50, ctor 0x575aec0, evaluated by 0xeeb2d0): fire when an entry's VALUE
/// reaches +0x4c (INPUT_ATTACK on the trigger); no per-entry arrays, result array of 1. Keys go
/// in as combined value copies in the second-source slot, as for stage mappings.
const CLASS_THRESHOLD: u64 = 0x65b_4f20;

/// A bike's lean, on the left stick's up / down.
const LEAN_ACTION: &str = "INPUT_VEH_MOVE_UD";

/// The stick sources: left (movement) and right (camera; the weapon wheel).
fn is_stick(src: u32) -> bool {
    matches!(src, LEFT_X | LEFT_Y | RIGHT_X | RIGHT_Y)
}

/// Tells the prompts that the source set at `set` is a mapping of `action`,
/// which has a line of its own, fed as source `own`.
fn note_prompt_set(set: usize, own: u32, action: u32) {
    let name = action_bindings()
        .iter()
        .find(|a| a.0 == action)
        .map_or_else(|| format!("{action:#010x}"), |a| a.1.clone());
    crate::prompt_rebind::note(set as u64, own, action, &name);
}

/// A mapping gets its own copy of its set in which each bound pad entry with
/// no second source takes a SECOND source (`sticks_only`: stick entries only);
/// the count stays, so no array of the mapping changes. Stick entries take the
/// signed movement / wheel source, except a negative half (mode 1) of the left
/// stick, which takes its key (menu up did not take -1 there).
/// `true` if a copy was put in.
#[allow(clippy::too_many_arguments)]
fn patch_seconds(m: u64, entries: &[(u32, u32, u32)], table: &[Native], alloc: extern "win64" fn(usize, usize) -> usize, sticks_only: bool, action: u32, axis: Option<u32>, blocked: bool, lean: bool) -> bool {
    let mut changed = false;
    let mut own_source = None;
    let new_entries: Vec<(u32, u32, u32)> = entries
        .iter()
        .map(|&(src, second, mode)| {
            if second != NO_SOURCE || (sticks_only && !is_stick(src)) {
                return (src, second, mode);
            }
            // A bike's lean wheelies only from the pad's stick alone (not with a source of
            // ours, first or second): left as it is, its keys move that stick (feed_lean).
            if lean && src == LEFT_Y {
                return (src, second, mode);
            }
            // An action with its own axis keys ("Axis INPUT_.. = plus, minus"): its
            // left-stick entries take that signed source as their own (like moveX / moveY).
            if let (Some(axis), LEFT_X | LEFT_Y | RIGHT_X | RIGHT_Y) = (axis, src) {
                // Right-stick entries too; remember which right axis (mouse pointing
                // fallback in feed_axes when no key of the axis is held).
                if let Some(slot) = AXIS_STICK.get(axis.wrapping_sub(AXIS_BASE) as usize) {
                    match src {
                        RIGHT_X => slot.store(1, Ordering::Relaxed),
                        RIGHT_Y => slot.store(2, Ordering::Relaxed),
                        LEFT_X => slot.store(3, Ordering::Relaxed),
                        LEFT_Y => slot.store(4, Ordering::Relaxed),
                        _ => {}
                    }
                }
                changed = true;
                return (axis, NO_SOURCE, mode);
            }
            // A blocked action keeps its pad sticks (no WASD) unless it has its own axis.
            if blocked && is_stick(src) {
                return (src, second, mode);
            }
            // Buttons of stage mappings: one stand-in for the button's keys and the action's
            // own (one second-source slot per entry).
            if !sticks_only && !is_stick(src) {
                if action == 0 && !table.iter().any(|t| t.0 == src) {
                    return (src, second, mode);
                }
                // `button` even without keys of its own: [`feed_combos`] repeats the pad's.
                let Some(source) = value_source(Standin { button: src, action, own: action != 0 }) else { return (src, second, mode) };
                if action != 0 {
                    own_source = Some(source);
                }
                changed = true;
                return (src, source, mode);
            }
            let Some((_, _, pairs)) = table.iter().find(|t| t.0 == src) else { return (src, second, mode) };
            let Some(&(first, _)) = pairs.first() else { return (src, second, mode) };
            // Only stick entries are left here. A stick entry takes the signed source as its OWN
            // source (as a second source it only pushes positive, and the
            // half-axis entries, menu up among them, did not take a key or -1 either): the pad's
            // stick no longer drives these mappings (0xee9030 reads a single source's half by
            // its sign).
            changed = true;
            (first, NO_SOURCE, mode)
        })
        .collect();
    if !changed {
        return false;
    }
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: the game's own function at its address in this build.
    let find_insert: extern "win64" fn(usize, *mut u8, *const u32) -> usize = unsafe { std::mem::transmute(base + MAP_FIND_INSERT) };
    for key in new_entries.iter().map(|e| e.1).filter(|k| (VALUE_BASE..VALUE_BASE + STANDINS as u32).contains(k)) {
        let mut out = [0u8; 0x40];
        find_insert(base + SOURCES_CAP, out.as_mut_ptr(), &key);
    }
    let cnt = new_entries.len();
    let new_set = alloc(8, 0x10 + cnt * 12);
    if new_set == 0 {
        return false;
    }
    // SAFETY: the game's fresh allocation of that size; the mapping is the game's, written on
    // its input thread under its lock; same count, so its arrays stay as they are.
    unsafe {
        let hdr = new_set as *mut u32;
        hdr.write_unaligned(cnt as u32);
        hdr.add(1).write_unaligned(cnt as u32);
        ((new_set + 8) as *mut u64).write_unaligned((new_set + 0x10) as u64);
        for (j, &(a, b, c)) in new_entries.iter().enumerate() {
            let at = (new_set + 0x10 + j * 12) as *mut u32;
            at.write_unaligned(a);
            at.add(1).write_unaligned(b);
            at.add(2).write_unaligned(c);
        }
        std::sync::atomic::fence(Ordering::Release);
        ((m + 0x10) as *mut u64).write_volatile(new_set as u64);
    }
    if let Some(source) = own_source {
        note_prompt_set(new_set, source, action);
    }
    true
}

/// Minigame mouse support. The table is `native_mouse_axes.tsv` (action, axis, mode), from
/// larpcity/larp#2092 (nicolasferreiraxn, keymap_mouse_axes.tsv). Actions that read the right
/// stick while a minigame runs: `Position` (hotwire right ring 0xbd2044f6 X / 0x1aaae62a Y, Slim
/// Jim) holds the mouse as the stick's position (accumulated, unit circle, stays when
/// the mouse stops; the weapon wheel's pointing). `Delta` feeds the mouse's motion each frame
/// and keeps the camera still. The game's own context switches the mapping on and off.
/// "MousePointing = INPUT_<name or 0xhash>, ..." (bindings) adds position-mode actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PointMode {
    Position,
    Delta,
    Step,
    /// Position, only while the aim button (LT's first key) is held.
    Reel,
    /// The mouse wheel is the stick up / down, and the camera keeps still.
    Scroll,
    /// Position, pushed only while the attack button (RT's first key) is held: a twin-stick
    /// shooter fires wherever the stick leans, so the mouse picks the way and the button fires.
    Aim,
    /// Pool (billiards): the mouse's part is [`crate::native_pool`], while the aim button is held.
    Pool,
    /// A shop's mirror (the barber's): the mouse's speed is the stick, both ways ([`Turner`]), and the
    /// mouse buttons are the triggers (zoom) alone ([`shop_zoom_button`]).
    Turn,
}

/// The mouse speed (counts a second) that is the whole push in `Turn` mode.
const TURN_FULL: f32 = 1500.0;
/// The least push of a moving mouse, past the stick's dead zone.
const TURN_LEAST: f32 = 0.3;

/// `Turn` mode: the mouse's speed as the stick, evened out over a few frames; at rest soon after the mouse is.
#[derive(Default)]
struct Turner {
    speed: [f32; 2],
    last: Option<std::time::Instant>,
}

impl Turner {
    fn feed(&mut self, (dx, dy): (i32, i32), now: std::time::Instant) -> [f32; 2] {
        // The first frame only starts the clock: its counts are from before.
        let Some(last) = self.last.replace(now) else { return [0.0; 2] };
        let secs = now.duration_since(last).as_secs_f32().clamp(0.004, 0.1);
        for (speed, counts) in self.speed.iter_mut().zip([dx, dy]) {
            *speed = (*speed + counts as f32 / secs / TURN_FULL) / 2.0;
        }
        let len = self.speed[0].hypot(self.speed[1]);
        if len < 0.02 {
            return [0.0; 2];
        }
        let push = TURN_LEAST + (1.0 - TURN_LEAST) * len.min(1.0);
        self.speed.map(|s| s / len * push)
    }
}

/// Whether a shop's mirror has the mouse now.
pub(crate) fn shop_mirror() -> bool {
    pointing_active(false) == Some(PointMode::Turn)
}

/// The menus' back action.
const MENU_BACK: &str = "INPUT_GAME_MENU_CANCEL";

pub(crate) fn is_menu_back(action: u32) -> bool {
    static BACK: OnceLock<u32> = OnceLock::new();
    action == *BACK.get_or_init(|| action_hash(MENU_BACK))
}

/// In a shop's mirror the triggers zoom, held: a key on a trigger (the right mouse) is not also the way back there,
/// which keeps the controller button's own key (Ctrl).
fn shop_zoom_button(live: &native_live::Live, mirror: bool, action: u32, vk: u32) -> bool {
    mirror && is_menu_back(action) && [LT_SOURCE, RT_SOURCE].iter().any(|b| live.buttons.get(b).is_some_and(|keys| keys.contains(&vk)))
}

/// Mouse counts one move of a stepped menu takes.
const STEP_COUNTS: i32 = 90;
/// A move's push of the stick, then its rest: the title moves once per push.
const STEP_PUSH: std::time::Duration = std::time::Duration::from_millis(60);
const STEP_REST: std::time::Duration = std::time::Duration::from_millis(60);
/// A mouse still for this long starts its next move from nothing.
const STEP_PAUSE: std::time::Duration = std::time::Duration::from_millis(150);

/// `Step` mode: the mouse's motion as separate full pushes of the stick, one
/// axis at a time. Motion during a push and its rest is dropped, so no moves
/// queue up behind a quick sweep. Motion short of a move is forgotten once the
/// mouse pauses, so a leftover cannot turn a later nudge into a move.
#[derive(Default)]
struct Stepper {
    moved: (i32, i32),
    push: [f32; 2],
    since: Option<std::time::Instant>,
    last: Option<std::time::Instant>,
}

impl Stepper {
    fn feed(&mut self, (dx, dy): (i32, i32), now: std::time::Instant) -> [f32; 2] {
        if let Some(since) = self.since {
            let age = now.duration_since(since);
            if age < STEP_PUSH {
                return self.push;
            }
            if age < STEP_PUSH + STEP_REST {
                return [0.0; 2];
            }
            self.since = None;
        }
        if (dx, dy) != (0, 0) && self.last.replace(now).is_some_and(|last| now.duration_since(last) >= STEP_PAUSE) {
            self.moved = (0, 0);
        }
        self.moved = (self.moved.0.saturating_add(dx), self.moved.1.saturating_add(dy));
        let across = self.moved.0.abs() >= self.moved.1.abs();
        let along = if across { self.moved.0 } else { self.moved.1 };
        if along.abs() < STEP_COUNTS {
            return [0.0; 2];
        }
        let way = if along < 0 { -1.0 } else { 1.0 };
        self.push = if across { [way, 0.0] } else { [0.0, way] };
        (self.moved, self.since) = ((0, 0), Some(now));
        self.push
    }
}

/// The table's rows as (action hash, mode); the axis column is documentation (the game's own
/// right-stick entry says which axis), so a malformed row is the only thing it can lose.
fn parse_pointing_table(text: &str) -> Vec<(u32, PointMode)> {
    text.lines()
        .filter_map(|l| {
            let l = l.split('#').next().unwrap_or("").trim();
            let mut f = l.split('\t').map(str::trim);
            let (name, axis, mode) = (f.next()?, f.next()?, f.next()?);
            if name.is_empty() || !matches!(axis, "X" | "Y") {
                return None;
            }
            let mode = match mode {
                "position" => PointMode::Position,
                "delta" => PointMode::Delta,
                "step" => PointMode::Step,
                "reel" => PointMode::Reel,
                "scroll" => PointMode::Scroll,
                "aim" => PointMode::Aim,
                "pool" => PointMode::Pool,
                "turn" => PointMode::Turn,
                _ => return None,
            };
            Some((action_hash(name), mode))
        })
        .collect()
}

fn builtin_pointing() -> &'static [(u32, PointMode)] {
    static T: OnceLock<Vec<(u32, PointMode)>> = OnceLock::new();
    T.get_or_init(|| parse_pointing_table(include_str!("native_mouse_axes.tsv")))
}

/// The mode `hash` is read in: the table's row (it wins), else the user's `MousePointing`
/// override, which is position mode.
fn mode_of(table: &[(u32, PointMode)], user: &[u32], hash: u32) -> Option<PointMode> {
    table.iter().find(|x| x.0 == hash).map(|x| x.1).or_else(|| user.contains(&hash).then_some(PointMode::Position))
}

fn pointing_mode(hash: u32) -> Option<PointMode> {
    native_live::read(|live| mode_of(builtin_pointing(), &live.pointing, hash))
}

/// Mappings of the pointing actions seen so far: (mapping, control index, mode).
static POINTING_MAPS: std::sync::Mutex<Vec<(u64, u16, PointMode)>> = std::sync::Mutex::new(Vec::new());

fn note_pointing_mapping(m: u64, ctl: u16, hash: u32) {
    if hash == 0 {
        return;
    }
    let Some(mode) = pointing_mode(hash) else { return };
    let mut maps = POINTING_MAPS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if !maps.iter().any(|x| x.0 == m) {
        maps.push((m, ctl, mode));
    }
}

/// Placing the cue ball now. The title keeps all of pool's actions on at the table (live: walking round it,
/// placing and aiming alike), so the placement is followed by its key: a press of the place action's keys
/// (Space and the pad's A by default, as bound) outside the aim goes in and out of it; the aim or leaving the
/// table ends it.
fn pool_placing() -> bool {
    static PLACING: AtomicBool = AtomicBool::new(false);
    static KEY_WAS: AtomicBool = AtomicBool::new(false);
    static PLACE: OnceLock<u32> = OnceLock::new();
    let place = *PLACE.get_or_init(|| action_hash(native_live::POOL_SPACE_ACTIONS[0]));
    let front = our_window_in_front();
    let key = front && native_live::read(|live| live.actions.get(&place).is_some_and(|a| !a.blocked && a.keys.iter().any(|&vk| vk_down(vk))));
    let pressed = key && !KEY_WAS.swap(key, Ordering::Relaxed);
    if !key {
        KEY_WAS.store(false, Ordering::Relaxed);
    }
    if pointing_active(false) != Some(PointMode::Pool) || POOL_AIMING.load(Ordering::Relaxed) {
        if PLACING.swap(false, Ordering::Relaxed) {
            tracing::info!(placing = false, "native input: pool ball placement (left the table or aimed)");
        }
    } else if pressed {
        let now = !PLACING.load(Ordering::Relaxed);
        PLACING.store(now, Ordering::Relaxed);
        tracing::info!(placing = now, "native input: pool ball placement");
    }
    PLACING.load(Ordering::Relaxed)
}

/// Pool's table camera (from above) is the focus camera's action, the pad's RS click, which the bindings put on
/// the right mouse (focus on animals). At the table the right mouse is the aim: a quick second click as the aim
/// ended toggled that camera. So at the table, and a moment after (the walk back from the table), the focus
/// camera's actions take the RS button's keys (C by default, rebindable on the RS line) and never a mouse button.
/// Mini golf's hole camera is the same action, and its grip the same right mouse.
/// `Some(held)` for those actions there, else `None` (as ever).
fn pool_table_camera(live: &native_live::Live, action: u32, front: bool) -> Option<bool> {
    static TABLE_AT: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    const AFTER: std::time::Duration = std::time::Duration::from_secs(3);
    if !is_focus_camera(action) {
        return None;
    }
    let now = std::time::Instant::now();
    let mut at = TABLE_AT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if at_stroke_game() {
        *at = Some(now);
    }
    if !at.is_some_and(|t| now.saturating_duration_since(t) < AFTER) {
        return None;
    }
    Some(front && table_camera_keys(live).any(vk_down))
}

fn is_focus_camera(action: u32) -> bool {
    static A: OnceLock<[u32; 2]> = OnceLock::new();
    action != 0 && A.get_or_init(|| ["INPUT_FOCUS_CAM", "INPUT_FOCUS_CAM_HOLD"].map(action_hash)).contains(&action)
}

/// At the pool table, or in a round of mini golf.
fn at_stroke_game() -> bool {
    GOLF_ACTIVE.load(Ordering::Relaxed) || pointing_active(false) == Some(PointMode::Pool)
}

/// The RS button's keys, without the mouse's buttons.
fn table_camera_keys(live: &native_live::Live) -> impl Iterator<Item = u32> + '_ {
    live.buttons.get(&0x300d).into_iter().flatten().copied().filter(|vk| !matches!(vk, 0x01 | 0x02 | 0x04 | 0x05 | 0x06))
}

/// The key the prompt of `action` shows where [`pool_table_camera`] works it.
pub(crate) fn table_camera_key(live: &native_live::Live, action: u32) -> Option<u32> {
    (is_focus_camera(action) && at_stroke_game()).then(|| table_camera_keys(live).next()).flatten()
}

/// The gym set on screen while the aim button holds it (`None`: hidden): an upright pink meter right of
/// the player, its middle line the anchor (where the aim button was pressed), filled up from it while
/// the mouse is above (lifting) and down from it while below (lowering), to `place` (-1 to 1, the reach)
/// ([`native_gym`]). Only the bar is drawn: no text, no panel. Drawn again only when the fill moves by a
/// step.
fn gym_bar(place: Option<f32>) {
    const NONE: i32 = i32::MIN;
    const STEPS: f32 = 48.0;
    static SHOWN: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(NONE);
    let step = place.map_or(NONE, |p| (p.clamp(-1.0, 1.0) * STEPS).round() as i32);
    if SHOWN.swap(step, Ordering::Relaxed) == step {
        return;
    }
    if step == NONE {
        larp_gpu::overlay::hide_low();
        return;
    }
    let fill = step as f32 / STEPS;
    larp_gpu::overlay::show_painted_low(std::sync::Arc::new(move |width: u32, height: u32| {
        // Styled like the title's own meters (the stamina bar, the bike's pink ring): a filled bar in
        // a thin black frame, upright, split in half by a thin black line at the anchor. The output's
        // height sets every size and the place: right of the player, its middle a little under the
        // output's.
        const FILL: [u8; 3] = [232, 104, 152];
        const EMPTY: [u8; 3] = [72, 33, 50];
        const LINE: [u8; 3] = [0, 0, 0];
        let tall = ((height as f32 * 0.16) as u32).max(40) & !1;
        let thick = (height / 80).max(6);
        let line = (height / 720).max(1);
        let lower = (height as f32 * 0.074) as u32;
        let right = (height as f32 * 0.42) as u32;
        let (w, h) = (thick + 2 * line, tall + 2 * line);
        let left = (width / 2 + right).checked_sub(w / 2)?;
        let top = (height / 2 + lower).checked_sub(h / 2)?;
        let mid = line + tall / 2;
        let reach = (fill.abs() * (tall / 2) as f32).round() as u32;
        let (from, to) = if fill >= 0.0 { (mid - reach, mid) } else { (mid, mid + reach) };
        let mut pixels = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            for x in 0..w {
                let frame = y < line || y >= h - line || x < line || x >= w - line;
                let split = y >= mid - line / 2 && y < mid + line.div_ceil(2);
                pixels.push(if frame || split {
                    LINE
                } else if y >= from && y < to {
                    FILL
                } else {
                    EMPTY
                });
            }
        }
        Some(larp_gpu::overlay::Painted { left, top, width: w, height: h, pixels })
    }));
}

/// The strongest mode of the modes of the actions that are active: position wins.
fn strongest(active: impl Iterator<Item = PointMode>) -> Option<PointMode> {
    let rank = |m: &PointMode| match m {
        PointMode::Delta => 0,
        PointMode::Step => 1,
        PointMode::Position => 2,
        PointMode::Reel => 3,
        PointMode::Scroll => 4,
        PointMode::Aim => 2,
        PointMode::Pool => 2,
        // Over the wheel's: the mirror's up / down is a book's scroll action.
        PointMode::Turn => 5,
    };
    active.max_by_key(rank)
}

/// The mode of the pointing actions whose mapping is active now (+0x41 == 1, control index
/// unchanged), position before delta; a reel's only while `aim` is held.
fn pointing_active(aim: bool) -> Option<PointMode> {
    let maps = POINTING_MAPS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    strongest(
        maps.iter()
            .filter(|&&(m, ctl, _)| copy(m + 0x18, 0x30).is_some_and(|b| u16::from_le_bytes([b[0], b[1]]) == ctl && b[0x29] == 1))
            .map(|x| x.2)
            .filter(|&mode| aim || mode != PointMode::Reel),
    )
}

/// Whether leaving `was` for `now` owes the sources one explicit zero.
fn owes_zero(was: Option<PointMode>, now: Option<PointMode>) -> bool {
    was.is_some() && was != now
}

/// "CameraView = <key>" (bindings): a press in play steps the camera view
/// (`larp_hle::firstperson::next_view`), which no action of the title's does. The camera
/// menu is the controller's D-pad down held, on its own line (`DpadDown`).
fn camera_view_key() {
    let key = native_live::read(|live| live.camera);
    static WAS: AtomicBool = AtomicBool::new(false);
    if key == 0 {
        WAS.store(false, Ordering::Relaxed);
        return;
    }
    // SAFETY: a plain query.
    let down = our_window_in_front() && unsafe { GetAsyncKeyState(key as i32) } < 0;
    if down && !WAS.swap(down, Ordering::Relaxed) {
        if larp_hle::native::mouse_captured() {
            larp_hle::firstperson::next_view();
        }
    } else {
        WAS.store(down, Ordering::Relaxed);
    }
}

/// Each frame: while the weapon wheel's key (LB's first key) is held in front,
/// the mouse's accumulated pointing (`larp_hle::native::wheel`, unit length)
/// as WHEEL_X / WHEEL_Y (this game's stick Y is + down), else 0.
fn feed_wheel() {
    let button_held = |source: u32| {
        let key = native_live::read(|live| live.buttons.get(&source).and_then(|k| k.first().copied())).unwrap_or(0);
        // SAFETY: a plain query.
        key != 0 && key < 0x100 && our_window_in_front() && unsafe { GetAsyncKeyState(key as i32) } < 0
    };
    // The wheel's key points only once the wheel shows: held before that (the wheel's delay, or
    // a quick take such as the fishing rod's) the mouse turns the camera as ever.
    let wheel_key = button_held(0x3008) && larp_hle::native::wheel_shown();
    let mode = pointing_active(button_held(LT_SOURCE));
    // Pool: the mouse is the cue's only while the aim button is held (the rest of the table, the
    // camera and the placement, is as ever).
    let pool = mode == Some(PointMode::Pool) && button_held(LT_SOURCE);
    let mode = if mode == Some(PointMode::Pool) && !pool { None } else { mode };
    static POOL: std::sync::Mutex<native_pool::Pool> = std::sync::Mutex::new(native_pool::Pool::new());
    let pool_out = if pool {
        let (dx, dy) = larp_hle::native::mouse_delta();
        let frame = native_pool::Frame { dx, dy, fire: button_held(RT_SOURCE), tip: button_held(TIP_SOURCE) || button_held(TIP_ALT_SOURCE) };
        Some(POOL.lock().unwrap_or_else(std::sync::PoisonError::into_inner).step(frame, std::time::Instant::now()))
    } else {
        POOL.lock().unwrap_or_else(std::sync::PoisonError::into_inner).reset();
        None
    };
    set_pool_feed(pool_out);
    // Mini golf: gripped, the mouse aims as ever (the camera); the swing has it while the fire button is held,
    // and the moment after that the shot takes.
    let golf = GOLF_ACTIVE.load(Ordering::Relaxed) && button_held(LT_SOURCE);
    GOLF_AIMING.store(golf, Ordering::Relaxed);
    static GOLF: std::sync::Mutex<native_pool::Putt> = std::sync::Mutex::new(native_pool::Putt::new());
    let putt = {
        let mut g = GOLF.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if golf {
            // Read every frame, so a press does not start with the counts from before it.
            let (_, dy) = larp_hle::native::mouse_delta();
            g.step(dy, button_held(RT_SOURCE), std::time::Instant::now())
        } else {
            g.reset();
            None
        }
    };
    GOLF_STROKE.store(putt.map_or(u32::MAX, f32::to_bits), Ordering::Relaxed);
    let putt = putt.is_some();
    // The home gym: the aim button holds the set, the mouse's vertical is the triggers' depth.
    let gym = GYM_ACTIVE.load(Ordering::Relaxed) && button_held(LT_SOURCE);
    static GYM: std::sync::Mutex<native_gym::Gym> = std::sync::Mutex::new(native_gym::Gym::new());
    {
        let mut g = GYM.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if gym {
            let (_, dy) = larp_hle::native::mouse_delta();
            let depth = g.step(dy, &native_gym::Tuning::default());
            larp_hle::native::set_gym_triggers(Some(depth));
            gym_bar(Some(g.offset() / native_gym::Tuning::default().reach));
        } else {
            larp_hle::native::set_gym_triggers(None);
            gym_bar(None);
            g.reset();
        }
    }
    // Fishing's reel is read from the aim button's press on, but the line is only out after the
    // cast (the attack button let go, within that hold): until then the mouse aims the cast.
    static CAST: AtomicBool = AtomicBool::new(false);
    static THROWING: AtomicBool = AtomicBool::new(false);
    let fishing = mode == Some(PointMode::Reel);
    let mode = if fishing {
        let attack = button_held(RT_SOURCE);
        if THROWING.swap(attack, Ordering::Relaxed) && !attack {
            CAST.store(true, Ordering::Relaxed);
        }
        if CAST.load(Ordering::Relaxed) { mode } else { None }
    } else {
        CAST.store(false, Ordering::Relaxed);
        THROWING.store(false, Ordering::Relaxed);
        mode
    };
    // The weapon wheel and position-mode minigames hold the mouse as a position.
    let reel = mode == Some(PointMode::Reel);
    let aim = mode == Some(PointMode::Aim);
    let fire = aim && button_held(RT_SOURCE);
    let pointing = reel || aim || mode == Some(PointMode::Position);
    let held = wheel_key || pointing;
    let delta = !held && mode == Some(PointMode::Delta);
    // Stepped menus (the vehicle settings): the mouse moves the choice.
    let step = !held && mode == Some(PointMode::Step);
    let turn = !held && mode == Some(PointMode::Turn);
    // (The map takes the wheel itself.)
    let scroll = !held && mode == Some(PointMode::Scroll) && !larp_hle::mouselook::map_active();
    larp_hle::native::set_pointing(delta || step || turn || reel || scroll || pool || putt || gym);
    let (x, y) = larp_hle::native::wheel(held).unwrap_or((0.0, 0.0));
    // Nothing here has the mouse: its counts turned the camera, and what takes it next must not start with them.
    if !(held || delta || step || turn || pool || golf || gym) {
        let _ = larp_hle::native::mouse_delta();
    }
    // Delta mode: this frame's mouse counts x the look scale, on the right stick's sources.
    let mut values = if let Some(out) = pool_out {
        [out.aim_x, 0.0]
    } else if delta {
        let (dx, dy) = larp_hle::native::mouse_delta();
        [dx as f32 * DELTA_SCALE, dy as f32 * DELTA_SCALE]
    } else {
        [x, -y]
    };
    // In the title's menus the wheel is the right stick up / down, so it scrolls whatever a
    // controller's does there. (The map takes the wheel itself.)
    if (scroll || larp_hle::native::game_menu()) && !pool {
        let down = |vk| f32::from(u8::from(vk_down(vk)));
        values[1] = down(WHEEL_DOWN_VK) - down(WHEEL_UP_VK);
    }
    if aim && !fire {
        values = [0.0, 0.0];
    }
    // The mouse at rest: a controller's right stick (camera, or the wheel).
    static STEPS: std::sync::Mutex<Option<Stepper>> = std::sync::Mutex::new(None);
    {
        let mut steps = STEPS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if step {
            values = steps.get_or_insert_default().feed(larp_hle::native::mouse_delta(), std::time::Instant::now());
        } else {
            *steps = None;
        }
    }
    static TURNS: std::sync::Mutex<Option<Turner>> = std::sync::Mutex::new(None);
    {
        let mut turns = TURNS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if turn {
            values = turns.get_or_insert_default().feed(larp_hle::native::mouse_delta(), std::time::Instant::now());
        } else {
            *turns = None;
        }
    }
    // The mouse turning the camera is a stick pushed that way to the title.
    let mut pushed = false;
    if values == [0.0, 0.0] && !held && !delta && !step && !turn && !scroll && !fishing && !pool && !putt && !gym && larp_hle::native::mouse_captured() && !larp_hle::native::game_menu()
        && let Some(push) = larp_hle::native::look_push()
    {
        values = push;
        pushed = true;
    }
    larp_hle::native::set_push_sent(pushed);
    if values == [0.0, 0.0] && our_window_in_front() {
        let pad = larp_hle::native::pad_sticks();
        values = [pad[2], pad[3]];
    }
    // The pointing position for right-stick axis sources (feed_axes, no key held).
    let point = if pointing && (!aim || fire) { [x, -y] } else { [0.0, 0.0] };
    for (slot, v) in POINT_FED.iter().zip(point) {
        slot.store(v.to_bits(), Ordering::Relaxed);
    }
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: the game's own function at its address in this build.
    let set: extern "win64" fn(usize, *mut f32, u32, *const u32, f32) = unsafe { std::mem::transmute(base + KBM_SET_SOURCE) };
    // Leaving a minigame mode: one explicit zero, whatever the sources held last.
    static LAST_MODE: std::sync::Mutex<Option<PointMode>> = std::sync::Mutex::new(None);
    let now_mode = if held {
        pointing.then_some(PointMode::Position)
    } else if step {
        Some(PointMode::Step)
    } else if turn {
        Some(PointMode::Turn)
    } else if scroll {
        Some(PointMode::Scroll)
    } else {
        (delta || pool || putt || gym).then_some(PointMode::Delta)
    };
    let was_mode = std::mem::replace(&mut *LAST_MODE.lock().unwrap_or_else(std::sync::PoisonError::into_inner), now_mode);
    let zero = owes_zero(was_mode, now_mode);
    for (n, (&source, value)) in [WHEEL_X, WHEEL_Y].iter().zip(values).enumerate() {
        let mut state = f32::from_bits(WHEEL_STATE[n].load(Ordering::Relaxed));
        if zero && state != 0.0 {
            let flags: u32 = 3;
            set(base + KBM_DEVICE, &mut state, source, &flags, 0.0);
            state = 0.0;
        }
        if state == value {
            WHEEL_STATE[n].store(value.to_bits(), Ordering::Relaxed);
            continue;
        }
        let flags: u32 = 3;
        set(base + KBM_DEVICE, &mut state, source, &flags, value);
        WHEEL_STATE[n].store(value.to_bits(), Ordering::Relaxed);
    }
}

// ---------------------------------------------------------------------------
// Bindings by action name: `INPUT_VEH_ACCELERATE = W` in the bindings file.
// A control's +0x128 is joaat of its name (INPUT_VEH_MOVE_UD =
// control 6, INPUT_VEH_MOVE_LR = 62), so only that action gets the keys.
// ---------------------------------------------------------------------------

/// The one-at-a-time hash (joaat) of the lower-cased name.
fn joaat(name: &str) -> u32 {
    let mut h: u32 = 0;
    for b in name.bytes() {
        h = h.wrapping_add(u32::from(b.to_ascii_lowercase()));
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

/// An action's hash from its bindings name: "INPUT_0x1234ABCD" is the hash itself (actions
/// whose name is not known), else joaat of the name.
pub(crate) fn action_hash(name: &str) -> u32 {
    let up = name.trim().to_ascii_uppercase();
    up.strip_prefix("INPUT_0X").and_then(|h| u32::from_str_radix(h, 16).ok()).unwrap_or_else(|| joaat(name.trim()))
}

/// Actions with "none" among their keys: the pad-button lines' keys are NOT given to them
/// (only their own by-name keys, if any), e.g. "INPUT_VEH_ATTACK = none, LMB" takes Q (RB) off.
static BLOCKED: OnceLock<Vec<u32>> = OnceLock::new();
/// (action hash, anchor action hash) from "@ INPUT_..." in a bindings line.
static CREATE_ANCHORS: OnceLock<Vec<(u32, u32)>> = OnceLock::new();

// ---------------------------------------------------------------------------
// CREATED MAPPINGS: an action bound by name whose control has NO mapping at all (the PC-only
// leftovers of this console build, e.g. INPUT_NEXT_WEAPON / INPUT_PREV_WEAPON) gets one, made by
// the game's own constructor (0x1405630): one entry = the
// action's button copy (0x1020+n, mode 0), owner = the context of the anchor action's mapping
// ("@ INPUT_X" in the line; default INPUT_ATTACK = on-foot weapons). It is switched active with
// that anchor mapping (0x1d6990) and listed under its source while active.
// ---------------------------------------------------------------------------

const MAPPING_CTOR: usize = 0x140_5630;
const MAPPING_SET_ACTIVE: usize = 0x1d_6990;

/// (action hash, created mapping, source, anchor hash); mapping 0 = could not be made.
static CREATED_MAPS: std::sync::Mutex<Vec<(u32, u64, u32, u32)>> = std::sync::Mutex::new(Vec::new());

fn created_mappings_pass(
    base: u64,
    c: &[u8],
    count: usize,
    alloc: extern "win64" fn(usize, usize) -> usize,
    find_insert: extern "win64" fn(usize, *mut u8, *const u32) -> usize,
    append: extern "win64" fn(usize, usize, usize),
) {
    let ctl_of = |hash: u32| (0..count).find(|&i| rd_u32(&c[i * CONTROL_SIZE..(i + 1) * CONTROL_SIZE], 0x128) == hash);
    let anchor_of = |hash: u32| CREATE_ANCHORS.get().and_then(|a| a.iter().find(|x| x.0 == hash).map(|x| x.1)).unwrap_or_else(|| joaat("INPUT_ATTACK"));
    // The anchor's mapping: (owner context, active, stamp), an active one first.
    let anchor_mapping = |anchor: u32| -> Option<(u64, bool, u8)> {
        let mut found: Option<(u64, bool, u8)> = None;
        for m in mapping_candidates(base, c, count) {
            let Some(mb) = copy(m, 0x48) else { continue };
            let ctl = usize::from(u16::from_le_bytes([mb[0x18], mb[0x19]]));
            if ctl >= count || rd_u32(&c[ctl * CONTROL_SIZE..(ctl + 1) * CONTROL_SIZE], 0x128) != anchor {
                continue;
            }
            let active = mb[0x41] == 1;
            if found.is_none() || active {
                found = Some((rd_u64(&mb, 8), active, mb[0x1a]));
            }
            if active {
                break;
            }
        }
        found
    };
    let mut made = CREATED_MAPS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // Make the missing ones (once per action).
    for (hash, name) in action_bindings() {
        if made.iter().any(|x| x.0 == *hash) {
            continue;
        }
        // Only lines with an explicit "@ INPUT_ANCHOR" (without that rule, on-foot mappings were
        // also made for INPUT_CURSOR_ACCEPT / _CANCEL = Mouse1 / Mouse2, meant for menus).
        if !CREATE_ANCHORS.get().is_some_and(|a| a.iter().any(|x| x.0 == *hash)) {
            continue;
        }
        let Some(ctl) = ctl_of(*hash) else { continue };
        let obj = &c[ctl * CONTROL_SIZE..(ctl + 1) * CONTROL_SIZE];
        if rd_u32(obj, 4) != 0 {
            continue; // the game has mappings for it: the normal binding handles it
        }
        let anchor = anchor_of(*hash);
        let Some((ctx, _, stamp)) = anchor_mapping(anchor) else { continue };
        let Some(src) = press_source(Standin { button: 0, action: *hash, own: true }) else { continue };
        let mut out = [0u8; 0x40];
        find_insert(base as usize + SOURCES_CAP, out.as_mut_ptr(), &src);
        let set = alloc(8, 0x10 + 12);
        if set == 0 {
            continue;
        }
        // SAFETY: the game's fresh allocation; a one-entry set as the game lays them out.
        unsafe {
            let h = set as *mut u32;
            h.write_unaligned(1);
            h.add(1).write_unaligned(1);
            ((set + 8) as *mut u64).write_unaligned((set + 0x10) as u64);
            let e = (set + 0x10) as *mut u32;
            e.write_unaligned(src);
            e.add(1).write_unaligned(NO_SOURCE);
            e.add(2).write_unaligned(0);
        }
        // SAFETY: the game's own constructor at its address in this build.
        let ctor: extern "win64" fn(usize, usize, *const u8) -> usize = unsafe { std::mem::transmute(base as usize + MAPPING_CTOR) };
        let id = [ctl as u8, (ctl >> 8) as u8, stamp, 0];
        let m = ctor(ctx as usize, set, id.as_ptr()) as u64;
        tracing::info!(action = %name, ctl = format_args!("{ctl:#x}"), source = format_args!("{src:#x}"), mapping = format_args!("{m:#x}"), context = format_args!("{ctx:#x}"), anchor = format_args!("{anchor:#010x}"), "native input: mapping CREATED for an action the game left without one");
        made.push((*hash, m, src, anchor));
    }
    // Keep each active with its anchor, listed under its source while active.
    // SAFETY: the game's own function at its address in this build.
    let set_active: extern "win64" fn(usize, u8) = unsafe { std::mem::transmute(base as usize + MAPPING_SET_ACTIVE) };
    for &(_, m, src, anchor) in made.iter() {
        if m == 0 {
            continue;
        }
        let Some((_, anchor_active, _)) = anchor_mapping(anchor) else { continue };
        let Some(mb) = copy(m, 0x48) else { continue };
        let active = mb[0x41] == 1;
        if anchor_active != active {
            set_active(m as usize, u8::from(anchor_active));
        }
        if anchor_active && let Some(val) = record_value(find_insert, base as usize, src) && !list_has(val, m) {
            append(val as usize, val as usize, m as usize);
        }
    }
}

fn action_blocked(hash: u32) -> bool {
    let _ = action_bindings();
    hash != 0 && BLOCKED.get().is_some_and(|b| b.contains(&hash))
}

/// (name hash, name) of every `INPUT_...` line at the start.
fn action_bindings() -> &'static [(u32, String)] {
    static A: OnceLock<Vec<(u32, String)>> = OnceLock::new();
    A.get_or_init(|| {
        let text = larp_hle::native::bindings_text().unwrap_or_default();
        let mut out = Vec::new();
        let mut blocked: Vec<u32> = Vec::new();
        let mut anchors: Vec<(u32, u32)> = Vec::new();
        for line in text.lines() {
            let line = line.split(['#', ';']).next().unwrap_or("").trim();
            let Some((name, keys)) = line.split_once('=') else { continue };
            let name = name.trim();
            if !name.to_ascii_uppercase().starts_with("INPUT_") {
                continue;
            }
            let hash = action_hash(name);
            // "... @ INPUT_<anchor>": the context that owns the anchor action's mapping owns
            // the mapping made for this action when the game has none (CREATE_ANCHORS).
            let keys = match keys.split_once('@') {
                Some((k, anchor)) => {
                    anchors.push((hash, action_hash(anchor.trim())));
                    k
                }
                None => keys,
            };
            if keys.split(',').any(|k| k.trim().eq_ignore_ascii_case("NONE")) && !blocked.contains(&hash) {
                blocked.push(hash);
            }
            out.push((hash, name.to_ascii_uppercase()));
        }
        let txt: Vec<String> = out.iter().map(|(h, n)| format!("{n} ({h:#010x})")).collect();
        tracing::info!(actions = %txt.join("; "), blocked = format_args!("{blocked:#010x?}"), "native input: bindings by action name (blocked: no pad-line keys)");
        let _ = BLOCKED.set(blocked);
        let _ = CREATE_ANCHORS.set(anchors);
        out
    })
}

/// A key source as the virtual key GetAsyncKeyState reads (mouse buttons 1/2/4/5/6).
pub(crate) fn source_vk(s: u32) -> u32 {
    match s {
        0x1000 => 0x01,
        0x1001 => 0x02,
        0x1002 => 0x04,
        0x1003 => 0x05,
        0x1004 => 0x06,
        s if s < 0x100 => s,
        _ => 0,
    }
}

/// Stand-ins on stage and threshold mappings: one analog source each, fed by
/// [`feed_combos`].
static VALUES: std::sync::Mutex<Vec<Standin>> = std::sync::Mutex::new(Vec::new());
static VALUE_FED: [AtomicU32; STANDINS] = [const { AtomicU32::new(0) }; STANDINS];
const VALUE_BASE: u32 = 0x2200;

fn value_src(n: usize) -> u32 {
    VALUE_BASE + n as u32
}

fn value_source(standin: Standin) -> Option<u32> {
    native_live::place(&VALUES, standin).map(value_src)
}

/// What a second source is fed. With one, the title reads the entry as the two
/// ends of an axis: the pad button, first, counts negative and is ignored. So
/// the second source repeats the pad, a little stronger, and wins with a
/// positive value.
fn combo_value(keys: bool, pad: f32) -> f32 {
    (pad * 1.02).max(f32::from(u8::from(keys)))
}

/// How far a controller holds the button of pad source `source`.
fn pad_value(source: u32) -> f32 {
    let (buttons, left, right) = larp_hle::native::pad_buttons();
    match source {
        LT_SOURCE => left,
        RT_SOURCE => right,
        _ => f32::from(u8::from(NATIVE_PAD.iter().any(|p| p.1 == source && buttons & p.0 != 0))),
    }
}

fn feed_combos() {
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: the game's own function at its address in this build.
    let set: extern "win64" fn(usize, *mut f32, u32, *const u32, f32) = unsafe { std::mem::transmute(base + KBM_SET_SOURCE) };
    let front = our_window_in_front();
    let menu = !larp_hle::native::mouse_captured();
    let pool_aiming = stroke_aiming();
    let mirror = shop_mirror();
    // The gym's set: the left mouse reaches nothing, and both triggers are the depth ([`native_gym`]).
    let gym_up = GYM_ACTIVE.load(Ordering::Relaxed);
    let all = VALUES.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    native_live::read(|live| {
        for (n, standin) in all.iter().enumerate() {
            // In menus the mouse clicks the menu: no trigger on a mouse button.
            // Pool's aim: the fire button (left mouse) is the stroke only ([`native_pool`], on the stick), not
            // melee, vehicle fire or the rest of what the left mouse works: the title leaves the aim at any of them.
            let trigger = matches!(standin.button, LT_SOURCE | RT_SOURCE);
            let down = |vk: u32| (vk_down(vk) && !shop_zoom_button(live, mirror, standin.action, vk) && !((pool_aiming || gym_up) && vk == 0x01) && !(gym_up && vk == 0x02 && !trigger) && !pool_key_masked(standin.action, vk, pool_aiming)) || pool_tip_held(standin.action);
            let held = pool_table_camera(live, standin.action, front).unwrap_or_else(|| standin.held(live, !menu, menu, down));
            let mut value = if front { combo_value(held, pad_value(standin.button)) } else { 0.0 };
            // Pool's aim: the fire button (left mouse) does not accept anything.
            if pool_aiming && is_accept_action(standin.action) {
                value = 0.0;
            }
            // The gym's set: the triggers' stand-ins stay 0; the depth goes in on the pretend pad's own analog
            // triggers ([`larp_hle::native::set_gym_triggers`]).
            if gym_up && trigger {
                value = 0.0;
            }
            let mut state = f32::from_bits(VALUE_FED[n].load(Ordering::Relaxed));
            if state == value {
                continue;
            }
            let flags: u32 = 3;
            set(base + KBM_DEVICE, &mut state, value_src(n), &flags, value);
            VALUE_FED[n].store(value.to_bits(), Ordering::Relaxed);
        }
    });
}

/// Stand-ins on plain mappings, as BUTTON-type sources of the KBM device
/// (the mouse-button range) with pressed 7 / released 0xb events and 1.0 / 0.0,
/// exactly as a mouse button arrives (W as an axis-type copy
/// 0x2200 did not drive VEH_ACCELERATE; LMB 0x1000 did).
static PRESSES: std::sync::Mutex<Vec<Standin>> = std::sync::Mutex::new(Vec::new());
static PRESS_FED: [AtomicU32; STANDINS] = [const { AtomicU32::new(0) }; STANDINS];
/// Stand-in n as a KBM source: 0x1020..0x103f for 0..31, 0x1060.. from 32.
fn button_src(n: usize) -> u32 {
    if n < 32 { 0x1020 + n as u32 } else { 0x1060 + (n - 32) as u32 }
}

fn press_source(standin: Standin) -> Option<u32> {
    native_live::place(&PRESSES, standin).map(button_src)
}

fn feed_action_buttons() {
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: the game's own function at its address in this build.
    let set: extern "win64" fn(usize, *mut f32, u32, *const u32, f32) = unsafe { std::mem::transmute(base + KBM_SET_SOURCE) };
    let front = our_window_in_front();
    let captured = larp_hle::native::mouse_captured();
    let pool_aiming = stroke_aiming();
    let mirror = shop_mirror();
    // The gym's set: both triggers hold the depth; the left mouse reaches nothing else ([`native_gym`]).
    let gym_up = GYM_ACTIVE.load(Ordering::Relaxed);
    let all = PRESSES.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    let mut close_aim = false;
    let mut horn = false;
    native_live::read(|live| {
        let aim_key = |vk: u32| live.buttons.get(&LT_SOURCE).is_some_and(|keys| keys.contains(&vk));
        let aim_held = live.buttons.get(&LT_SOURCE).is_some_and(|keys| keys.iter().any(|&vk| vk_down(vk)));
        let aiming = pad_value(LT_SOURCE) > 0.3 || aim_held;
        let aims = aim_press(AIM_PRESS.load(Ordering::Relaxed), aim_held, FOOT_AIM_ACTIVE.load(Ordering::Relaxed));
        AIM_PRESS.store(aims, Ordering::Relaxed);
        for (n, standin) in all.iter().enumerate() {
            // Pool's aim: the left mouse is the stroke only ([`feed_combos`]).
            let trigger = matches!(standin.button, LT_SOURCE | RT_SOURCE);
            let key = |vk: u32| (vk_down(vk) && !swap_wheel_masked(standin.action, vk, aiming) && !hangup_masked(standin.action, aim_key(vk), aims) && !shop_zoom_button(live, mirror, standin.action, vk) && !((pool_aiming || gym_up) && vk == 0x01) && !(gym_up && vk == 0x02 && !trigger) && !pool_key_masked(standin.action, vk, pool_aiming)) || pool_tip_held(standin.action);
            let mut down = pool_table_camera(live, standin.action, front).unwrap_or_else(|| front && standin.held(live, captured, !captured, key));
            let mut value: f32 = if down { 1.0 } else { 0.0 };
            // Pool's aim: the fire button (left mouse) does not accept anything.
            if pool_aiming && is_accept_action(standin.action) {
                (down, value) = (false, 0.0);
            } else if gym_up && trigger {
                // The gym's set: these are KBM mouse-button sources, read all or nothing (a 0.1 depth pulled the
                // whole rep); the depth is the pretend pad's analog triggers ([`larp_hle::native::set_gym_triggers`]).
                (down, value) = (false, 0.0);
            } else if aiming && standin.action == close_aim_hash() && CLOSE_AIM_ACTIVE.load(Ordering::Relaxed) {
                // As the pretend pad's stick click: from a key the zoom starts and drops at once (live).
                close_aim |= down;
                (down, value) = (false, 0.0);
            } else if standin.action == horn_hash() && HORN_ACTIVE.load(Ordering::Relaxed) {
                // As the pretend pad's left stick click: from a key the horn only taps.
                horn |= down;
                (down, value) = (false, 0.0);
            }
            let mut state = f32::from_bits(PRESS_FED[n].load(Ordering::Relaxed));
            if state == value {
                continue;
            }
            // Pressed 7, released 0xb.
            let flags: u32 = if down { 7 } else { 0xb };
            set(base + KBM_DEVICE, &mut state, button_src(n), &flags, value);
            PRESS_FED[n].store(value.to_bits(), Ordering::Relaxed);
        }
    });
    larp_hle::native::set_close_aim(close_aim);
    larp_hle::native::set_horn(horn);
}

/// Mapping objects to patch: every control's own list, plus every mapping the
/// records of the pad sources (0x3000-0x3013) list in A or B. Deduplicated.
fn mapping_candidates(base: u64, c: &[u8], count: usize) -> Vec<u64> {
    let mut out: Vec<u64> = Vec::new();
    for i in 0..count {
        let obj = &c[i * CONTROL_SIZE..(i + 1) * CONTROL_SIZE];
        let (n, mptr) = (rd_u32(obj, 4) as usize, rd_u64(obj, 8));
        if n == 0 || n > 16 {
            continue;
        }
        if let Some(list) = copy(mptr, n * 8) {
            out.extend((0..n).map(|k| rd_u64(&list, k * 8)));
        }
    }
    if let Some(h) = copy(base + SOURCES_CAP as u64, 16) {
        let (groups, gptr) = (rd_u32(&h, 0) as usize & 0x0fff_ffff, rd_u64(&h, 8));
        if let Some(m) = (groups > 0 && groups < 4096).then(|| copy(gptr, groups * 0x790)).flatten() {
            for g in 0..groups {
                let blk = &m[g * 0x790..(g + 1) * 0x790];
                for j in 0..16 {
                    let r = &blk[0x10 + j * 0x78..0x10 + (j + 1) * 0x78];
                    if blk[j] >= 0x80 || !(0x3000..=0x3013).contains(&rd_u32(r, 0)) {
                        continue;
                    }
                    for (n, p) in [(rd_u32(r, 0xc) as usize, rd_u64(r, 0x10)), (rd_u32(r, 0x1c) as usize, rd_u64(r, 0x20))] {
                        if n == 0 || n > 256 {
                            continue;
                        }
                        if let Some(l) = copy(p, n * 8) {
                            out.extend((0..n).map(|q| rd_u64(&l, q * 8)));
                        }
                    }
                }
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out.retain(|&m| m > 0x1_0000 && (m >> 47) == 0);
    out
}

// ---------------------------------------------------------------------------
// Menu scroll wheel: the notches become pulses of the WheelUp / WheelDown virtual keys.
// ---------------------------------------------------------------------------

/// The wheel's virtual keys.
const WHEEL_UP_VK: u32 = 0x0a;
const WHEEL_DOWN_VK: u32 = 0x0b;
static WHEEL_UP_HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static WHEEL_DOWN_HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static WHEEL_PENDING: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
/// Frames left in the current pulse: > 2 held, 1..=2 released (gap), 0 idle.
static WHEEL_PULSE: AtomicU32 = AtomicU32::new(0);

/// A key as the action-button feed reads it: the wheel's virtual keys from the pulse, the
/// rest from the keyboard.
fn vk_down(vk: u32) -> bool {
    // The menus' and map's pointer (the layer's own) clicks and scrolls there as pad presses.
    if larp_hle::native::menu_pointer() && matches!(vk, 0x01 | 0x02 | 0x04 | 0x05 | 0x06 | WHEEL_UP_VK | WHEEL_DOWN_VK) {
        return false;
    }
    match vk {
        WHEEL_UP_VK => WHEEL_UP_HELD.load(Ordering::Relaxed),
        WHEEL_DOWN_VK => WHEEL_DOWN_HELD.load(Ordering::Relaxed),
        // SAFETY: a plain query.
        _ => (unsafe { GetAsyncKeyState(vk as i32) }) < 0,
    }
}

/// Each frame (input update): wheel notches become pulses of the WheelUp / WheelDown virtual
/// keys, which work whatever is bound to them. Up to 10 notches queued.
fn feed_menu_scroll() {
    let notches = larp_hle::native::menu_scroll_notches();
    // In play too (the wheel's virtual keys drive whatever is bound to them there).
    let front = our_window_in_front();
    if !front {
        WHEEL_PENDING.store(0, Ordering::Relaxed);
        WHEEL_PULSE.store(0, Ordering::Relaxed);
        WHEEL_UP_HELD.store(false, Ordering::Relaxed);
        WHEEL_DOWN_HELD.store(false, Ordering::Relaxed);
        return;
    }
    let queued = WHEEL_PENDING.load(Ordering::Relaxed);
    let held_up = WHEEL_UP_HELD.load(Ordering::Relaxed);
    let held_down = WHEEL_DOWN_HELD.load(Ordering::Relaxed);
    // The wheel turned back: what was queued the other way is dropped and the press under way
    // let go, so the new way starts at once (the scope's zoom went on the old way, then the turn
    // back only cancelled it).
    let turned = (notches > 0 && (queued < 0 || held_down)) || (notches < 0 && (queued > 0 || held_up));
    if turned && (held_up || held_down) {
        WHEEL_UP_HELD.store(false, Ordering::Relaxed);
        WHEEL_DOWN_HELD.store(false, Ordering::Relaxed);
        WHEEL_PULSE.store(0, Ordering::Relaxed);
    }
    let pending = if turned { notches.clamp(-10, 10) } else { (queued + notches).clamp(-10, 10) };
    WHEEL_PENDING.store(pending, Ordering::Relaxed);
    // Time-based pulse (state 1 = held, 2 = gap, 0 = idle): each notch is a key held
    // WHEEL_HOLD_MS, then released for WHEEL_GAP_MS. Holding it 2 input updates was too
    // short for the game's control update to see (nothing ever reacted to it).
    const WHEEL_HOLD_MS: u64 = 100;
    const WHEEL_GAP_MS: u64 = 60;
    static EPOCH: OnceLock<std::time::Instant> = OnceLock::new();
    static WHEEL_T: AtomicU64 = AtomicU64::new(0);
    let now = EPOCH.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64;
    let pulse = WHEEL_PULSE.load(Ordering::Relaxed);
    let since = now.saturating_sub(WHEEL_T.load(Ordering::Relaxed));
    if pulse == 1 {
        if since >= WHEEL_HOLD_MS {
            WHEEL_UP_HELD.store(false, Ordering::Relaxed);
            WHEEL_DOWN_HELD.store(false, Ordering::Relaxed);
            WHEEL_PULSE.store(2, Ordering::Relaxed);
            WHEEL_T.store(now, Ordering::Relaxed);
        }
        return;
    }
    if pulse == 2 {
        if since < WHEEL_GAP_MS {
            return;
        }
        WHEEL_PULSE.store(0, Ordering::Relaxed);
    }
    if pending == 0 {
        return;
    }
    let up = pending > 0;
    WHEEL_PENDING.store(pending - pending.signum(), Ordering::Relaxed);
    if up {
        WHEEL_UP_HELD.store(true, Ordering::Relaxed);
    } else {
        WHEEL_DOWN_HELD.store(true, Ordering::Relaxed);
    }
    WHEEL_PULSE.store(1, Ordering::Relaxed);
    WHEEL_T.store(now, Ordering::Relaxed);
}

/// Delta-mode minigames: stick deflection per mouse count.
const DELTA_SCALE: f32 = 0.0015;

#[cfg(test)]
mod combo_tests {
    use super::combo_value;

    #[test]
    fn the_second_source_beats_the_pad_it_repeats() {
        assert_eq!(combo_value(false, 0.0), 0.0);
        assert_eq!(combo_value(true, 0.0), 1.0);
        assert!(combo_value(false, 1.0) > 1.0);
        assert!(combo_value(true, 1.0) > 1.0);
        assert!(combo_value(false, 0.4) > 0.4);
    }
}

#[cfg(test)]
mod pointing_tests {
    use super::{PointMode, STEP_COUNTS, STEP_PAUSE, STEP_PUSH, STEP_REST, Stepper, action_hash, builtin_pointing, mode_of, owes_zero, parse_pointing_table, strongest};

    #[test]
    fn a_stepped_menu_moves_once_per_movement() {
        let start = std::time::Instant::now();
        let mut steps = Stepper::default();
        // A little motion adds up; the larger axis wins.
        assert_eq!(steps.feed((0, -(STEP_COUNTS - 1)), start), [0.0, 0.0]);
        assert_eq!(steps.feed((3, -1), start), [0.0, -1.0]);
        // Held for the push, then let go; motion meanwhile is dropped.
        assert_eq!(steps.feed((900, 0), start + STEP_PUSH / 2), [0.0, -1.0]);
        assert_eq!(steps.feed((900, 0), start + STEP_PUSH), [0.0, 0.0]);
        assert_eq!(steps.feed((0, 0), start + STEP_PUSH + STEP_REST), [0.0, 0.0]);
        assert_eq!(steps.feed((STEP_COUNTS, 0), start + STEP_PUSH + STEP_REST), [1.0, 0.0]);

        // Motion left short of a move is forgotten after a pause.
        let mut steps = Stepper::default();
        assert_eq!(steps.feed((0, STEP_COUNTS - 1), start), [0.0, 0.0]);
        assert_eq!(steps.feed((0, 1), start + STEP_PAUSE), [0.0, 0.0]);
        assert_eq!(steps.feed((0, STEP_COUNTS - 1), start + STEP_PAUSE), [0.0, 1.0]);
    }

    #[test]
    fn the_table_has_its_rows() {
        let t = builtin_pointing();
        assert_eq!(t.len(), 26);
        let at = |n: &str| t.iter().find(|x| x.0 == action_hash(n)).map(|x| x.1);
        assert_eq!(at("INPUT_SHOP_MENU_STICK_LEFT"), Some(PointMode::Turn));
        assert_eq!(at("INPUT_LOCKPICK_RIGHT_LR"), Some(PointMode::Position));
        assert_eq!(at("INPUT_LOCKPICK_SINGLE_STICK_UD"), Some(PointMode::Position));
        assert_eq!(at("INPUT_SCRIPT_RIGHT_AXIS_Y"), Some(PointMode::Delta));
        assert_eq!(at("INPUT_MINIGAME_ROTATE_RIGHT_STICK_Y"), Some(PointMode::Delta));
        assert_eq!(at("INPUT_0x7E8DB55C"), Some(PointMode::Step));
        assert_eq!(at("INPUT_MINIGAME_FISHING_RIGHT_AXIS_X"), Some(PointMode::Reel));
        assert_eq!(at("INPUT_GAME_MENU_RIGHT_AXIS_Y"), Some(PointMode::Scroll));
        assert_eq!(at("INPUT_MINIGAME_TOPDOWN_AIM_UD"), Some(PointMode::Aim));
        // Pool: each of the actions its table turns on, by joaat.
        for name in ["ADJUST_AIM_LR", "SHOOT_UD", "REPOSITION_CUE_BALL_LR", "REPOSITION_CUE_BALL_UD", "SET_POWER", "SET_CUE_BALL_POSITION", "RESET_SPIN"] {
            assert_eq!(at(&format!("INPUT_MINIGAME_POOL_{name}")), Some(PointMode::Pool), "{name}");
        }
        assert_eq!(super::pool_axes().len(), 3);
        assert_eq!(action_hash("INPUT_MINIGAME_FISHING_RIGHT_AXIS_X"), 0x4fd4e558);
        assert_eq!(action_hash("INPUT_LOCKPICK_SINGLE_STICK_LR"), 0x8ca2e22a);
        assert_eq!(action_hash("INPUT_LOCKPICK_SINGLE_STICK_UD"), 0xbba2a415);
        assert_eq!(action_hash("INPUT_SCRIPT_RIGHT_AXIS_X"), 0xa6b769e9);
        assert_eq!(action_hash("INPUT_MINIGAME_ROTATE_RIGHT_STICK_X"), 0x39ce21f8);
    }

    #[test]
    fn the_users_line_adds_without_duplicates() {
        let t = builtin_pointing();
        // The old ini line's right-ring hashes are the table's LOCKPICK_RIGHT names.
        assert_eq!(action_hash("INPUT_LOCKPICK_RIGHT_LR"), 0xbd2044f6);
        assert_eq!(action_hash("INPUT_LOCKPICK_RIGHT_UD"), 0x1aaae62a);
        let user = [0xbd2044f6, 0x1aaae62a, action_hash("INPUT_LOCKPICK_SINGLE_STICK_LR"), 0x1234];
        for h in &user[..3] {
            assert_eq!(mode_of(t, &user, *h), Some(PointMode::Position));
        }
        assert_eq!(mode_of(t, &user, 0x1234), Some(PointMode::Position));
        assert_eq!(mode_of(t, &user, 0x4321), None);
        // The table's mode wins over a user's position for a delta action.
        assert_eq!(mode_of(&[(7, PointMode::Delta)], &[7], 7), Some(PointMode::Delta));
    }

    #[test]
    fn position_beats_delta() {
        use PointMode::{Delta, Position};
        assert_eq!(strongest([Delta, Position, Delta].into_iter()), Some(Position));
        assert_eq!(strongest([Position, Delta].into_iter()), Some(Position));
        assert_eq!(strongest([Delta].into_iter()), Some(Delta));
        assert_eq!(strongest(std::iter::empty()), None);
    }

    #[test]
    fn the_shops_mirror_takes_the_mouse_from_the_books_wheel() {
        use PointMode::{Scroll, Turn};
        assert_eq!(strongest([Scroll, Turn].into_iter()), Some(Turn));
    }

    #[test]
    fn the_mirror_turns_with_the_mouse_and_rests_with_it() {
        let (start, frame) = (std::time::Instant::now(), std::time::Duration::from_millis(16));
        let mut turns = super::Turner::default();
        assert_eq!(turns.feed((500, 0), start), [0.0; 2]);
        let slow = turns.feed((2, 0), start + frame);
        assert!(slow[0] >= super::TURN_LEAST && slow[0] < 0.5 && slow[1] == 0.0, "{slow:?}");
        let fast = turns.feed((-200, 200), start + frame * 2);
        assert!(fast[0] < 0.0 && fast[1] > 0.0 && fast[0].hypot(fast[1]) <= 1.001, "{fast:?}");
        let rest = (3..20).map(|n| turns.feed((0, 0), start + frame * n)).last();
        assert_eq!(rest, Some([0.0; 2]));
    }

    #[test]
    fn the_aim_key_hangs_up_only_when_it_does_not_aim() {
        let hang_up = action_hash("INPUT_PHONE_NOTIFICATION_REJECT");
        assert!(super::hangup_masked(hang_up, true, true));
        assert!(!super::hangup_masked(hang_up, true, false));
        assert!(!super::hangup_masked(hang_up, false, true));
        assert!(!super::hangup_masked(action_hash("INPUT_GAME_MENU_CANCEL"), true, true));
        // An aim stays one until the key is let go.
        assert!(super::aim_press(false, true, true));
        assert!(super::aim_press(true, true, false));
        assert!(!super::aim_press(true, false, true));
        assert!(!super::aim_press(false, true, false));
    }

    #[test]
    fn the_wheel_swaps_hands_only_outside_the_aim() {
        let swap = action_hash("INPUT_ITEM_HAND_SWAP");
        assert!(super::swap_wheel_masked(swap, super::WHEEL_UP_VK, true));
        assert!(!super::swap_wheel_masked(swap, super::WHEEL_UP_VK, false));
        assert!(!super::swap_wheel_masked(swap, 0x25, true));
        assert!(!super::swap_wheel_masked(action_hash("INPUT_SNIPER_ZOOM_IN_SECONDARY"), super::WHEEL_UP_VK, true));
    }

    #[test]
    fn right_mouse_is_not_back_in_the_mirror_only() {
        let live = super::native_live::parse("LT = Mouse2\nRT = Mouse1\n", |name| match name {
            "LT" => Some(super::LT_SOURCE),
            "RT" => Some(super::RT_SOURCE),
            _ => None,
        });
        let back = action_hash(super::MENU_BACK);
        assert!(super::shop_zoom_button(&live, true, back, 0x02));
        assert!(!super::shop_zoom_button(&live, false, back, 0x02));
        assert!(!super::shop_zoom_button(&live, true, back, 0xa2));
        assert!(!super::shop_zoom_button(&live, true, 0, 0x02));
    }

    #[test]
    fn one_zero_on_leaving_a_mode() {
        use PointMode::{Delta, Position};
        assert!(owes_zero(Some(Delta), None));
        assert!(owes_zero(Some(Position), None));
        assert!(owes_zero(Some(Delta), Some(Position)));
        assert!(!owes_zero(Some(Delta), Some(Delta)));
        assert!(!owes_zero(None, Some(Delta)));
        assert!(!owes_zero(None, None));
    }

    #[test]
    fn malformed_rows_are_skipped() {
        let t = parse_pointing_table("# c\n\nINPUT_A\tX\tdelta\nINPUT_B\tZ\tdelta\nINPUT_C\tX\tsideways\nINPUT_D\tY\nINPUT_E\tY\tposition # c\n");
        assert_eq!(t, [(action_hash("INPUT_A"), PointMode::Delta), (action_hash("INPUT_E"), PointMode::Position)]);
    }
}
