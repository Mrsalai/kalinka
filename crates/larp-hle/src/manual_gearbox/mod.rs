//! Manual gearbox for GTA VI (Xbox Series build 1.0.2.1) on VIctory-family
//! layers. Drop this folder into your layer's crate, call [`install`] with the title's
//! mapped image base before title code runs, and pass every gamepad reading through
//! [`filter_pad`]. See README.md / AI-INSTALL.md / SPEC.md beside it.
//! License: GPL-3.0-or-later (derived from VIctory's call hooks).
//!
//! (Build 1.0.2.1; RVAs from the preferred base 0x140000000.)
//!
//! The game's gearbox already has a lowest and a highest allowed gear: its
//! update 0x145199c60 (rcx = the gearbox) ends by clamping the gear it wants
//! (`+0xcc`) into `[+0xdc, +0xd8]`, then shifts there with its own clutch,
//! shift time and torque cut, and its rev limiter (0x14519e150) cuts the
//! throttle at the top of a gear. Manual mode holds both limits on the gear
//! the driver picked for the length of that update (restored on its
//! return), so the car shifts only when told, with the game's own shift.
//!
//! Gearbox fields: `+0x08` handling, `+0x28` ratios (f32 per gear, index
//! `+0xe4` reverse (negative), `+0xe8` first, up to `+0xd4 - 1` top),
//! `+0x74`, `+0x78` the speed-to-revs factors, `+0xc4` engaged gear, `+0xcc`
//! wanted gear, `+0xd8` / `+0xdc` highest / lowest allowed gear. The update's
//! arguments (seen in a drive, 2026-12-04): xmm1 the throttle (0 to 1, the
//! pad's RT a little smoothed), xmm2 / xmm3 the engine's idle and top speed
//! (rad/s: 78.54 = 750 rpm, 628.3 = 6000 rpm; the engine's `+0x74`, `+0x70`),
//! the fifth (stack) the engine's speed now (rad/s; the update multiplies it
//! by 60/2pi).
//!
//! Which gearbox is the player's: the one whose throttle follows the pad's
//! RT (a partly pressed trigger, or a released one while AI cars drive on,
//! tells them apart). Only that one is touched; every other vehicle drives
//! as before.
//!
//! Controls (pad, while the player drives): B and X pressed together switch
//! manual on and off (`VICTORY_MANUAL=1` starts on; not L3 + R3: that is the
//! game's special ability); B shifts up, X down (taps; holding either past
//! [`TAP`] gives the game its own action back, in automatic at once). A
//! downshift that would over-rev is refused. `VICTORY_MANUAL_KEYS=up,down`
//! picks other buttons (names: A B X Y LB RB LS RS UP DOWN LEFT RIGHT VIEW).
//! LB held (manual) is the clutch: the gearbox's drive state (`+0x50`) is 3, no
//! torque to the wheels, from each update's return to the next's entry, where
//! the game's own comes back (`VICTORY_MANUAL_CLUTCH=<button>`, `off` none).
//! Optional layer hooks: [`set_in_vehicle`] (the game's word on sitting in a
//! vehicle: nothing on foot) and [`set_reading_sink`] (readings for a gauge).
//! `VICTORY_MANUAL_LOG=1` logs the gearboxes twice a second.
//! `VICTORY_MANUAL_HUD=<file>`: a line for the gear display (`Gear-Overlay.ps1`)
//! is kept in that file, rewritten when it changes (at most ten times a second):
//! `<driving 0/1> <manual 0/1> <gear: R, N or 1..> <revs share> <rpm> <refused 0/1>`.

use std::sync::atomic::{
    AtomicBool, AtomicI32, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed,
};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

mod config;
pub use config::{Binding, Input, Mode, Settings};
mod gauge;

mod hook;
use hook as callhook;
use hook::Regs;

const PREFERRED: usize = 0x1_4000_0000;
/// The Xbox Series X 1.0.2.1 executable whose update RVA and gearbox layout were verified.
pub const SUPPORTED_BUILD_HASH: &str =
    "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
const UPDATE: usize = 0x0519_9c60;
/// `push r15; push r14; push r13; push r12`.
const UPDATE_PROLOGUE: [u8; 8] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54];

const RATIOS: u64 = 0x28;
const ENGAGED: u64 = 0xc4;
const WANTED: u64 = 0xcc;
const GEARS: u64 = 0xd4;
const HIGHEST: u64 = 0xd8;
const LOWEST: u64 = 0xdc;
const REVERSE: u64 = 0xe4;
const FIRST: u64 = 0xe8;
/// The gearbox's drive state (`0x145199b70`, after the update, gives the wheels the engine's torque by it:
/// 0 all, 1 and 2 all unless the byte at +0x6c is set, 3 none, 4 times the clutch at +0x58, others none).
const DRIVE_STATE: u64 = 0x50;
/// The state the clutch held puts it in: no torque to the wheels.
const DRIVE_NONE: i32 = 3;

/// A press shorter than this is a shift; longer, the game gets the button.
const TAP: Duration = Duration::from_millis(250);
/// A downshift landing above this share of the gear's top revs is refused
/// (a "money shift"); up to it the car lands at or past the top and the
/// game's own limiter and engine braking take it from there (playtest,
/// 2026-12-04: a downshift should bring the revs up to the top).
const OVER_REV: f32 = 1.15;

/// Pad buttons (the GameInput bits `modules::gameinput` uses).
pub mod pad {
    pub const A: u32 = 0x4;
    pub const B: u32 = 0x8;
    pub const X: u32 = 0x10;
    pub const Y: u32 = 0x20;
    pub const UP: u32 = 0x40;
    pub const DOWN: u32 = 0x80;
    pub const LEFT: u32 = 0x100;
    pub const RIGHT: u32 = 0x200;
    pub const LB: u32 = 0x400;
    pub const RB: u32 = 0x800;
    pub const LS: u32 = 0x1000;
    pub const RS: u32 = 0x2000;
    pub const VIEW: u32 = 0x2;

    pub fn named(name: &str) -> Option<u32> {
        Some(match name.trim().to_ascii_uppercase().as_str() {
            "A" => A,
            "B" => B,
            "X" => X,
            "Y" => Y,
            "UP" => UP,
            "DOWN" => DOWN,
            "LEFT" => LEFT,
            "RIGHT" => RIGHT,
            "LB" => LB,
            "RB" => RB,
            "LS" | "L3" => LS,
            "RS" | "R3" => RS,
            "VIEW" => VIEW,
            _ => return None,
        })
    }
}

static BASE: AtomicUsize = AtomicUsize::new(0);
static AFTER: AtomicUsize = AtomicUsize::new(0);
static INSTALLED: AtomicBool = AtomicBool::new(false);
static ENABLED: AtomicBool = AtomicBool::new(false);
/// Manual mode on (the driver's switch).
static MANUAL: AtomicBool = AtomicBool::new(false);
/// Shifts asked for and not yet applied: + up, - down.
static PENDING: AtomicI32 = AtomicI32::new(0);
/// Automatic mode reverse selector: false = Drive (D, forward only), true = Reverse (R).
static AUTO_REVERSE: AtomicBool = AtomicBool::new(false);
/// Auto selector: -1 = R, 0 = N, 1 = D.
static AUTO_GEAR: AtomicI32 = AtomicI32::new(1);
/// Manual Sequential neutral flag (sits between R and 1st).
static SEQ_NEUTRAL: AtomicBool = AtomicBool::new(false);
/// Whether the currently selected gear (manual or automatic) is Reverse.
static ACTIVE_REVERSE: AtomicBool = AtomicBool::new(false);
/// Timestamp (ms) when engine revs dropped to idle while clutch is out (0 when moving).
static CAR_IDLE_SINCE: AtomicU64 = AtomicU64::new(0);
/// Mirror of `Settings::stop_and_go` for lock-free access inside the gearbox hook.
static STOP_AND_GO: AtomicBool = AtomicBool::new(false);
/// Mirror of `Settings::neutral_behavior` for lock-free access inside hooks.
static NEUTRAL_BEHAVIOR: AtomicBool = AtomicBool::new(false);
/// Mirror of `Settings::gauge_enabled` for lock-free access.
static GAUGE_ENABLED: AtomicBool = AtomicBool::new(true);
static GAUGE_MPH: AtomicBool = AtomicBool::new(false);
/// Live H-pattern mode flag (true = H-pattern, false = sequential), synced by `settings_changed`.
static H_PATTERN: AtomicBool = AtomicBool::new(false);
/// Edge tracker for the live mode-toggle key (Numpad 9 / 0x69, driven by G29 Red Enter button 24).
static MODE_TOGGLE_HELD: AtomicBool = AtomicBool::new(false);
const MODE_TOGGLE_VK: u8 = 0x69;
/// Live-tunable stick settings mirrored from `manual-gearbox.ini` (f32 bits).
static PS_DEADZONE: AtomicU32 = AtomicU32::new(0.15_f32.to_bits());
static WHEEL_ANTI_DEADZONE: AtomicU32 = AtomicU32::new(0.08_f32.to_bits());
static WHEEL_CURVE: AtomicU32 = AtomicU32::new(0.58_f32.to_bits());
/// H-pattern selection: 1..=6 forward gear, -1 Reverse (R), 0 none yet.
static H_GEAR: AtomicI32 = AtomicI32::new(0);
/// The pad's triggers as last read (f32 bits): left, right.
static TRIGGERS: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];
/// The player's gearbox, and when it was last updated (ms since start).
static PLAYER: AtomicU64 = AtomicU64::new(0);
static PLAYER_SEEN: AtomicU64 = AtomicU64::new(0);
/// The gear manual mode holds (gearbox index), -1 for none yet.
static HELD: AtomicI32 = AtomicI32::new(-1);
/// For the display: the player's engaged gear as a driver counts it (0
/// reverse, 1 first, ...), the revs as a share of the top (f32 bits), rpm,
/// and when a downshift was last refused (ms).
static SHOWN_GEAR: AtomicI32 = AtomicI32::new(-1);
static SHOWN_REVS: AtomicU32 = AtomicU32::new(0);
static SHOWN_RPM: AtomicU32 = AtomicU32::new(0);
static REFUSED_AT: AtomicU64 = AtomicU64::new(0);
static GAUGE_LAST_MS: AtomicU64 = AtomicU64::new(0);
static GAUGE_VISIBLE: AtomicBool = AtomicBool::new(false);
static GAUGE_WATCHDOG: AtomicBool = AtomicBool::new(false);
static H_GATE_ACTIVE: AtomicBool = AtomicBool::new(false);
static GAUGE_CONFIRMED_PLAYER: AtomicBool = AtomicBool::new(false);
static EXIT_PENDING_AT: AtomicU64 = AtomicU64::new(0);
static LAST_PEDAL_MS: AtomicU64 = AtomicU64::new(0);
static SPEED_EST: Mutex<SpeedEstimator> = Mutex::new(SpeedEstimator {
    speed_kmh: 0.0,
    last_ms: 0,
});

static START: LazyLock<Instant> = LazyLock::new(Instant::now);
static H_GEAR_SIDE: Mutex<[bool; 7]> = Mutex::new([false; 7]);

fn ms() -> u64 {
    START.elapsed().as_millis() as u64
}

fn env_on(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| v == "1")
}

static LOG: LazyLock<bool> = LazyLock::new(|| env_on("VICTORY_MANUAL_LOG"));
/// `VICTORY_MANUAL_DUMP=1`: the player's gearbox and its handling data in the log, once a car (to find more
/// of the car's figures: its power, its brakes).
static DUMP: LazyLock<bool> = LazyLock::new(|| env_on("VICTORY_MANUAL_DUMP"));

/// Whether `len` bytes at `at` are committed and readable (one region).
fn readable(at: u64, len: u64) -> bool {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_NOACCESS, VirtualQuery,
    };
    // SAFETY: a query of our own address space into a struct of ours.
    let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    let n = unsafe {
        VirtualQuery(
            at as *const _,
            &mut info,
            std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
        )
    };
    n != 0
        && info.State == MEM_COMMIT
        && info.Protect & (PAGE_NOACCESS | PAGE_GUARD) == 0
        && at + len <= info.BaseAddress as u64 + info.RegionSize as u64
}

/// # Safety
/// `gb` is a live gearbox.
unsafe fn dump(gb: u64, idle: f32, top: f32) {
    let words = |at: u64, len: u64| -> String {
        (0..len / 4)
            .map(|i| {
                // SAFETY: the caller's promise for the gearbox; the handling pointer checked below.
                let bits: u32 = unsafe { rd(at, 4 * i) };
                let v = f32::from_bits(bits);
                if v.is_finite() && v != 0.0 && v.abs() > 1e-6 && v.abs() < 1e7 {
                    format!("{v}")
                } else {
                    format!("#{bits:x}")
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    };
    tracing::info!(gearbox = format_args!("{gb:#x}"), idle_rpm = idle * 9.549_297, top_rpm = top * 9.549_297, words = %words(gb, 0x100), "manual gearbox dump: gearbox");
    // SAFETY: as above.
    let handling: u64 = unsafe { rd(gb, 0x08) };
    // `VICTORY_MANUAL_DUMP_DIR=<folder>`: 64 KB around it in a file (raw bytes, 4 KB pages that are not
    // readable left zero), named by the transmission's address, for offline search.
    if pointer_ok(handling)
        && let Some(dir) = std::env::var_os("VICTORY_MANUAL_DUMP_DIR")
    {
        let from = (handling & !0xfff).saturating_sub(0x8000);
        let mut bytes = vec![0u8; 0x10000];
        for page in 0..16u64 {
            let at = from + page * 0x1000;
            if readable(at, 0x1000) {
                // SAFETY: committed, readable, a page of our own address space.
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        at as *const u8,
                        bytes.as_mut_ptr().add(page as usize * 0x1000),
                        0x1000,
                    )
                };
            }
        }
        let path = std::path::Path::new(&dir).join(format!(
            "handling-{handling:x}-from-{from:x}-idle{:.0}-top{:.0}.bin",
            idle * 9.549_297,
            top * 9.549_297
        ));
        match std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, &bytes)) {
            Ok(()) => tracing::info!(path = %path.display(), "manual gearbox dump: 64 KB written"),
            Err(e) => tracing::warn!(error = %e, "manual gearbox dump: not written"),
        }
    }
    if pointer_ok(handling) {
        for part in (0..4u64).take_while(|p| readable(handling + p * 0x100, 0x100)) {
            tracing::info!(handling = format_args!("{handling:#x}"), from = format_args!("+{:#x}", part * 0x100), words = %words(handling + part * 0x100, 0x100), "manual gearbox dump: handling");
        }
    }
}

pub fn settings() -> Settings {
    config::current()
}

pub fn save_settings(settings: Settings) -> std::io::Result<std::path::PathBuf> {
    config::save(settings)
}

pub fn load_settings(path: std::path::PathBuf) {
    config::load(path);
}

pub fn installed() -> bool {
    INSTALLED.load(Relaxed)
}

pub fn ps_deadzone() -> f32 {
    f32::from_bits(PS_DEADZONE.load(Relaxed))
}

pub fn wheel_steering() -> (f32, f32) {
    (
        f32::from_bits(WHEEL_ANTI_DEADZONE.load(Relaxed)),
        f32::from_bits(WHEEL_CURVE.load(Relaxed)),
    )
}

fn settings_changed(settings: Settings) {
    ENABLED.store(settings.enabled, Relaxed);
    STOP_AND_GO.store(settings.stop_and_go, Relaxed);
    NEUTRAL_BEHAVIOR.store(settings.neutral_behavior, Relaxed);
    GAUGE_ENABLED.store(settings.gauge_enabled, Relaxed);
    GAUGE_MPH.store(settings.gauge_mph, Relaxed);
    if !settings.gauge_enabled && GAUGE_VISIBLE.swap(false, Relaxed) {
        gauge::hide();
    }
    if !settings.neutral_behavior {
        SEQ_NEUTRAL.store(false, Relaxed);
        if AUTO_GEAR.load(Relaxed) == 0 {
            AUTO_GEAR.store(1, Relaxed);
        }
    }
    H_PATTERN.store(settings.mode == Mode::HPattern, Relaxed);
    PS_DEADZONE.store(settings.ps_deadzone.clamp(0.0, 0.50).to_bits(), Relaxed);
    WHEEL_ANTI_DEADZONE.store(settings.wheel_anti_deadzone.clamp(0.0, 0.40).to_bits(), Relaxed);
    WHEEL_CURVE.store(settings.wheel_curve.clamp(0.25, 2.50).to_bits(), Relaxed);
    H_GEAR.store(0, Relaxed);
    if let Ok(mut side) = H_GEAR_SIDE.lock() {
        *side = [false; 7];
    }
    if !settings.enabled {
        MANUAL.store(false, Relaxed);
        AUTO_REVERSE.store(false, Relaxed);
        AUTO_GEAR.store(1, Relaxed);
        SEQ_NEUTRAL.store(false, Relaxed);
        ACTIVE_REVERSE.store(false, Relaxed);
        CAR_IDLE_SINCE.store(0, Relaxed);
        PENDING.store(0, Relaxed);
        CLUTCH.store(false, Relaxed);
        H_GATE_ACTIVE.store(false, Relaxed);
        GAUGE_CONFIRMED_PLAYER.store(false, Relaxed);
        if GAUGE_VISIBLE.swap(false, Relaxed) {
            gauge::hide();
        }
        larp_gpu::overlay::hide_bottom_right();
    }
}
/// What the gearbox shows of the player's car, for a layer's gauge ([`set_reading_sink`]).
#[derive(Clone, Copy, Debug)]
pub struct Reading {
    /// Engine revs now.
    pub rpm: f32,
    /// The engine's top (its rev limiter), rpm.
    pub top_rpm: f32,
    /// -1 reverse, 0 neutral, 1.. the forward gears.
    pub gear: i32,
    /// The clutch button is held.
    pub clutch: bool,
    /// Manual (else automatic).
    pub manual: bool,
}

static IN_VEHICLE: std::sync::OnceLock<fn() -> Option<bool>> = std::sync::OnceLock::new();
static SINK: std::sync::OnceLock<fn(Reading)> = std::sync::OnceLock::new();

/// Optional, from the layer, once: whether the player sits in a vehicle by the game's own word (for example
/// the natives IS_PED_SITTING_IN_ANY_VEHICLE and not IS_PED_ON_FOOT, see SPEC.md); `None` when it cannot
/// tell. With it the mod never acts on foot (the player's car is otherwise found by its throttle alone, and
/// a parked car beside the player can look like it). Without it, as before.
pub fn set_in_vehicle(f: fn() -> Option<bool>) {
    let _ = IN_VEHICLE.set(f);
}

/// Optional, from the layer, once: called with each update of the player's gearbox while the player sits in
/// a vehicle, for a gauge drawn by the layer (rpm, limiter, gear, clutch).
pub fn set_reading_sink(f: fn(Reading)) {
    let _ = SINK.set(f);
}

fn in_vehicle() -> Option<bool> {
    IN_VEHICLE.get().and_then(|f| f())
}

/// The clutch is held (manual, driving).
static CLUTCH: AtomicBool = AtomicBool::new(false);
/// The player's gearbox and its own drive state, while the clutch held replaced it (put back at the next
/// update's entry, so the gearbox's own logic never sees ours).
static DRIVE_SAVED: Mutex<Vec<(u64, i32)>> = Mutex::new(Vec::new());

fn reset_vehicle_session(now: u64) {
    PLAYER.store(0, Relaxed);
    HELD.store(-1, Relaxed);
    PENDING.store(0, Relaxed);
    AUTO_REVERSE.store(false, Relaxed);
    AUTO_GEAR.store(1, Relaxed);
    SEQ_NEUTRAL.store(false, Relaxed);
    ACTIVE_REVERSE.store(false, Relaxed);
    CAR_IDLE_SINCE.store(0, Relaxed);
    H_GEAR.store(0, Relaxed);
    H_GATE_ACTIVE.store(false, Relaxed);
    CLUTCH.store(false, Relaxed);
    GAUGE_CONFIRMED_PLAYER.store(false, Relaxed);
    EXIT_PENDING_AT.store(0, Relaxed);
    if let Ok(mut side) = H_GEAR_SIDE.lock() {
        *side = [false; 7];
    }
    if let Ok(mut est) = SPEED_EST.lock() {
        est.speed_kmh = 0.0;
        est.last_ms = now;
    }
    if let Ok(mut finder) = FINDER.lock() {
        finder.player = 0;
        finder.candidates.clear();
    }
}

fn save_drive_state(saved: &mut Vec<(u64, i32)>, gb: u64, own: i32) {
    if !(0..=4).contains(&own) || own == DRIVE_NONE {
        return;
    }
    if saved.iter().any(|(saved_gb, _)| *saved_gb == gb) {
        return;
    }
    if saved.len() >= 16 {
        saved.remove(0);
    }
    saved.push((gb, own));
}

fn take_drive_state(saved: &mut Vec<(u64, i32)>, gb: u64) -> Option<i32> {
    let idx = saved.iter().position(|(saved_gb, _)| *saved_gb == gb)?;
    Some(saved.swap_remove(idx).1)
}

/// Whether the player drives a car with a gearbox right now.
fn driving() -> bool {
    // The layer's word first ([`set_in_vehicle`]): on foot beside a car whose throttle looks like the pad's,
    // nothing.
    in_vehicle() != Some(false)
        && PLAYER.load(Relaxed) != 0
        && ms().saturating_sub(PLAYER_SEEN.load(Relaxed)) < 300
}

/// Pad-side state of the two shift buttons.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Key {
    Up,
    /// Just pressed: held back while it may still become the switch.
    Deciding(Instant),
    /// Manual: held back; a tap shifts, a hold gives the game its button.
    Shift(Instant),
    /// The game has it.
    Passed,
    /// Part of the switch: held back until let go.
    Switch,
}

struct PadSide {
    keys: [Key; 2],
    /// A tap held back in automatic is given to the game until then.
    pulse: [Option<Instant>; 2],
}

static PAD: Mutex<PadSide> = Mutex::new(PadSide {
    keys: [Key::Up, Key::Up],
    pulse: [None, None],
});

/// Both shift buttons pressed this close together: the switch.
const TOGETHER: Duration = Duration::from_millis(150);
/// How long a held-back tap is given to the game in automatic.
const PULSE: Duration = Duration::from_millis(60);

fn binding_down(input: Input, buttons: u32, keys: &[u8]) -> bool {
    match input {
        Input::Unbound => false,
        Input::Pad(bit) => buttons & bit != 0,
        Input::Key(vk) => keys.contains(&vk),
    }
}

fn pad_binding(input: Input) -> u32 {
    match input {
        Input::Pad(bit) => bit,
        Input::Unbound | Input::Key(_) => 0,
    }
}

fn remove_key_binding(keys: &mut Vec<u8>, input: Input) {
    if let Input::Key(vk) = input {
        keys.retain(|key| *key != vk);
    }
}

/// Maps the physical brake/gas triggers when dedicated reverse (no stop-and-go) is active.
/// - `stop_and_go = true`: stock GTA behavior (LT brakes and reverses at a stop).
/// - `active_reverse = false` (D or 1..=6): LT always brakes (clutch in or out), suppressed only if the game unexpectedly slipped into reverse.
/// - `active_reverse = true` (R): RT drives backward (mapped to game LT), LT always brakes (mapped to game RT).
fn filter_triggers(
    left_trigger: f32,
    right_trigger: f32,
    stop_and_go: bool,
    active_reverse: bool,
    unexpected_reverse: bool,
) -> (f32, f32) {
    if stop_and_go {
        return (left_trigger, right_trigger);
    }
    if active_reverse {
        (right_trigger, left_trigger)
    } else {
        let brake = if unexpected_reverse { 0.0 } else { left_trigger };
        (brake, right_trigger)
    }
}

/// Filters the merged gamepad and keyboard reading before the title sees it.
/// Returns `(buttons, left_trigger, right_trigger)`.
pub fn filter_input(
    buttons: u32,
    left_trigger: f32,
    right_trigger: f32,
    keys: &mut Vec<u8>,
    now: Instant,
) -> (u32, f32, f32) {
    if !INSTALLED.load(Relaxed) {
        return (buttons, left_trigger, right_trigger);
    }
    let settings = config::current();
    if !settings.enabled {
        return (buttons, left_trigger, right_trigger);
    }
    let mode_key_down = keys.contains(&MODE_TOGGLE_VK);
    if mode_key_down {
        keys.retain(|key| *key != MODE_TOGGLE_VK);
    }
    if mode_key_down && !MODE_TOGGLE_HELD.swap(true, Relaxed) {
        // Cycle: Manual H-Pattern -> Manual Sequential -> Auto (Gear 3=D, Gear 4=R; paddles D/R) -> Manual H-Pattern
        let (next_manual, next_h) = match (MANUAL.load(Relaxed), H_PATTERN.load(Relaxed)) {
            (true, true) => (true, false),
            (true, false) => (false, true),
            (false, _) => (true, true),
        };
        MANUAL.store(next_manual, Relaxed);
        H_PATTERN.store(next_h, Relaxed);
        HELD.store(-1, Relaxed);
        H_GEAR.store(0, Relaxed);
        PENDING.store(0, Relaxed);
        SEQ_NEUTRAL.store(false, Relaxed);
        if !next_manual {
            AUTO_GEAR.store(1, Relaxed);
            AUTO_REVERSE.store(false, Relaxed);
            ACTIVE_REVERSE.store(false, Relaxed);
        }
        if let Ok(mut side) = H_GEAR_SIDE.lock() {
            *side = [false; 7];
        }
        tracing::info!(
            mode = match (next_manual, next_h) {
                (true, true) => "manual-h-pattern",
                (true, false) => "manual-sequential",
                (false, _) => "auto",
            },
            "manual gearbox mode cycled"
        );
    } else if !mode_key_down {
        MODE_TOGGLE_HELD.store(false, Relaxed);
    }
    let up_binding = settings.binding(Binding::ShiftUp);
    let down_binding = settings.binding(Binding::ShiftDown);
    let shift_buttons = (pad_binding(up_binding), pad_binding(down_binding));
    let shift_down = [
        binding_down(up_binding, buttons, keys),
        binding_down(down_binding, buttons, keys),
    ];
    let is_driving = driving();
    let mut side = PAD.lock().unwrap_or_else(PoisonError::into_inner);
    let manual = MANUAL.load(Relaxed);
    let (mut out, shift, toggled) = step_with(
        &mut side,
        buttons,
        shift_down,
        now,
        is_driving,
        manual,
        shift_buttons,
        true,
    );
    drop(side);
    if is_driving && manual {
        remove_key_binding(keys, up_binding);
        remove_key_binding(keys, down_binding);
    }
    // In manual, in a car (by the layer's word when it has one, else the found car): the clutch button is
    // the clutch's alone, held or not, so the game never gets it there.
    let in_car = match in_vehicle() {
        Some(inside) => inside,
        None => is_driving,
    };
    let clutch_key = settings.binding(Binding::Clutch);
    let ours = clutch_key != Input::Unbound && MANUAL.load(Relaxed) && in_car;
    let clutch = ours && binding_down(clutch_key, buttons, keys);
    if CLUTCH.swap(clutch, Relaxed) != clutch && *LOG {
        tracing::info!(
            clutch,
            "manual gearbox: clutch {}",
            if clutch { "in" } else { "out" }
        );
    }
    if ours {
        out &= !pad_binding(clutch_key);
        remove_key_binding(keys, clutch_key);
    }
    if toggled {
        let on = !MANUAL.load(Relaxed);
        MANUAL.store(on, Relaxed);
        HELD.store(-1, Relaxed);
        PENDING.store(0, Relaxed);
        H_GEAR.store(0, Relaxed);
        SEQ_NEUTRAL.store(false, Relaxed);
        if !on {
            AUTO_GEAR.store(1, Relaxed);
            AUTO_REVERSE.store(false, Relaxed);
            ACTIVE_REVERSE.store(false, Relaxed);
        }
        tracing::info!(
            manual = on,
            "manual gearbox switched {}",
            if on { "on" } else { "off" }
        );
    }
    if shift != 0 {
        if MANUAL.load(Relaxed) {
            PENDING.fetch_add(shift, Relaxed);
        } else {
            let next = if NEUTRAL_BEHAVIOR.load(Relaxed) {
                (AUTO_GEAR.load(Relaxed) + shift.signum()).clamp(-1, 1)
            } else if shift < 0 {
                -1
            } else {
                1
            };
            AUTO_GEAR.store(next, Relaxed);
            let rev = next == -1;
            AUTO_REVERSE.store(rev, Relaxed);
            ACTIVE_REVERSE.store(rev, Relaxed);
            if *LOG {
                tracing::info!(auto_gear = next, "manual gearbox: automatic selector changed");
            }
        }
    }
    let mut gear_side = H_GEAR_SIDE.lock().unwrap_or_else(PoisonError::into_inner);
    let h_active = H_PATTERN.load(Relaxed) && is_driving;
    if !h_active {
        // Clear latched edges when not driving / not in H-pattern so a shifter
        // already sitting in a gate is picked up as soon as driving resumes.
        *gear_side = [false; 7];
        H_GATE_ACTIVE.store(false, Relaxed);
    } else {
        let gates = [
            (Binding::Gear(1), 1),
            (Binding::Gear(2), 2),
            (Binding::Gear(3), 3),
            (Binding::Gear(4), 4),
            (Binding::Gear(5), 5),
            (Binding::Gear(6), 6),
            (Binding::Reverse, -1),
        ];
        let mut rising: Option<i32> = None;
        let mut held_target: Option<i32> = None;
        let mut held_count = 0usize;
        for (index, (binding, target)) in gates.into_iter().enumerate() {
            let input = settings.binding(binding);
            let down = binding_down(input, buttons, keys);
            if down {
                held_count += 1;
                held_target = Some(target);
                if !gear_side[index] {
                    rising = Some(target);
                }
                out &= !pad_binding(input);
                remove_key_binding(keys, input);
            }
            gear_side[index] = down;
        }
        // Prefer a fresh rising edge; otherwise pick up a single gate that is already held down.
        let chosen = rising.or(if held_count == 1 { held_target } else { None });
        H_GATE_ACTIVE.store(chosen.is_some(), Relaxed);
        if let Some(target) = chosen {
            if MANUAL.load(Relaxed) {
                GAUGE_CONFIRMED_PLAYER.store(true, Relaxed);
            }
            if MANUAL.load(Relaxed) {
                if H_GEAR.swap(target, Relaxed) != target && *LOG {
                    tracing::info!(target, "manual gearbox: H-pattern selected");
                }
                ACTIVE_REVERSE.store(target == -1, Relaxed);
            } else {
                // In Auto mode: Gear 3 selects D, Gear 4 (or Reverse gate) selects R.
                let next_auto = match target {
                    3 => Some(1),
                    4 | -1 => Some(-1),
                    _ => None,
                };
                if let Some(ag) = next_auto {
                    AUTO_GEAR.store(ag, Relaxed);
                    let rev = ag == -1;
                    if AUTO_REVERSE.swap(rev, Relaxed) != rev && *LOG {
                        tracing::info!(reverse = rev, target, "manual gearbox: auto D/R selector");
                    }
                    ACTIVE_REVERSE.store(rev, Relaxed);
                }
            }
        }
    }
    drop(gear_side);
    let idle_since = CAR_IDLE_SINCE.load(Relaxed);
    let stopped = idle_since != 0 && ms().saturating_sub(idle_since) >= 150;
    let (out_lt, out_rt) = if in_car {
        filter_triggers(
            left_trigger,
            right_trigger,
            settings.stop_and_go,
            ACTIVE_REVERSE.load(Relaxed),
            stopped,
        )
    } else {
        (left_trigger, right_trigger)
    };
    // Track exit-vehicle button (Y / Triangle or keyboard F) and pedal activity for fast gauge hide.
    let now_ms = ms();
    if left_trigger > 0.06 || right_trigger > 0.06 || clutch {
        LAST_PEDAL_MS.store(now_ms, Relaxed);
        EXIT_PENDING_AT.store(0, Relaxed);
    } else if GAUGE_VISIBLE.load(Relaxed) && ((buttons & pad::Y) != 0 || keys.contains(&0x46)) {
        let _ = EXIT_PENDING_AT.compare_exchange(0, now_ms.max(1), Relaxed, Relaxed);
    }
    // Store the triggers actually sent to the game so FINDER tracks the real throttle.
    TRIGGERS[0].store(out_lt.to_bits(), Relaxed);
    TRIGGERS[1].store(out_rt.to_bits(), Relaxed);
    (out, out_lt, out_rt)
}

/// One pad reading through the filter: the buttons the title gets, the
/// shift asked for (+n, -n, 0), and whether the switch (both shift buttons
/// together) was pressed. On foot everything passes untouched.
#[cfg(test)]
fn step(
    side: &mut PadSide,
    buttons: u32,
    now: Instant,
    driving: bool,
    manual: bool,
    keys: (u32, u32),
) -> (u32, i32, bool) {
    step_with(
        side,
        buttons,
        [buttons & keys.0 != 0, buttons & keys.1 != 0],
        now,
        driving,
        manual,
        keys,
        true,
    )
}

fn step_with(
    side: &mut PadSide,
    buttons: u32,
    pressed: [bool; 2],
    now: Instant,
    driving: bool,
    manual: bool,
    keys: (u32, u32),
    allow_shift: bool,
) -> (u32, i32, bool) {
    let masks = [keys.0, keys.1];
    let mut out = buttons;
    let mut shift = 0;
    let mut toggled = false;
    if !driving {
        for i in 0..2 {
            side.keys[i] = if pressed[i] { Key::Passed } else { Key::Up };
            side.pulse[i] = None;
        }
        return (out, 0, false);
    }
    // Newly pressed: deciding.
    for i in 0..2 {
        if pressed[i] && side.keys[i] == Key::Up {
            side.keys[i] = Key::Deciding(now);
        }
    }
    // Both deciding: the switch.
    if let (Key::Deciding(a), Key::Deciding(b)) = (side.keys[0], side.keys[1])
        && (a.max(b) - a.min(b)) <= TOGETHER
    {
        side.keys = [Key::Switch, Key::Switch];
        toggled = true;
    }
    for (i, dir) in [(0, 1), (1, -1)] {
        let down = pressed[i];
        side.keys[i] = match (down, side.keys[i]) {
            (true, Key::Deciding(t)) if now.duration_since(t) >= TOGETHER => {
                if manual {
                    Key::Shift(t)
                } else {
                    Key::Passed
                }
            }
            (true, Key::Shift(t)) if now.duration_since(t) >= TAP => Key::Passed,
            (true, k) => k,
            (false, Key::Deciding(_)) => {
                if manual && allow_shift {
                    shift += dir;
                } else if !manual {
                    // Emit shift in automatic mode so tap X -> R and tap B -> D work.
                    if allow_shift {
                        shift += dir;
                    }
                    side.pulse[i] = Some(now + PULSE);
                } else {
                    side.pulse[i] = Some(now + PULSE);
                }
                Key::Up
            }
            (false, Key::Shift(t)) => {
                if allow_shift && now.duration_since(t) < TAP {
                    shift += dir;
                }
                Key::Up
            }
            (false, _) => Key::Up,
        };
        if down && side.keys[i] != Key::Passed {
            out &= !masks[i];
        }
        match side.pulse[i] {
            Some(until) if now < until => out |= masks[i],
            Some(_) => side.pulse[i] = None,
            None => {}
        }
    }
    (out, shift, toggled)
}

/// The player's gearbox: the one whose throttle follows the pad's RT. Each
/// update is evidence: a partly pressed trigger the throttle follows is
/// strong (+3), a full or released one it agrees with weak (+1: parked and
/// stopped cars agree with a released trigger, cars on the gas with a full
/// one), any disagreement costs [`NEEDED`]. The player is kept until its own
/// evidence fails, so a moment where every car looks alike (a red light)
/// changes nothing.
struct Finder {
    candidates: Vec<(u64, u32, u64)>,
    player: u64,
}

const NEEDED: u32 = 8;

static FINDER: Mutex<Finder> = Mutex::new(Finder {
    candidates: Vec::new(),
    player: 0,
});

impl Finder {
    /// `throttle` the update's, `rt` the pad's right trigger, `cut` whether
    /// the game may be holding the throttle shut itself (a shift under way,
    /// the limiter); whether `gearbox` is the player's.
    fn see(&mut self, gearbox: u64, throttle: f32, rt: f32, cut: bool, now: u64) -> bool {
        self.candidates.retain(|c| now.saturating_sub(c.2) < 2000);
        if !self.candidates.iter().any(|c| c.0 == self.player) {
            self.player = 0;
        }
        let gain = if rt > 0.05 && rt < 0.95 {
            if (throttle - rt).abs() < 0.15 {
                4
            } else if throttle > 0.05 && throttle < rt {
                // Smoothed engine throttle ramping up behind RT on launch: do not reset.
                0
            } else {
                -1
            }
        } else if rt <= 0.05 {
            if throttle < 0.05 {
                2
            } else if throttle > 0.3 {
                -1
            } else {
                0
            }
        } else if throttle > 0.70 {
            4
        } else if throttle > 0.05 {
            // Launching under full gas before smoothed throttle reaches 0.70: do not reset.
            0
        } else {
            -1
        };
        let at = match self.candidates.iter().position(|c| c.0 == gearbox) {
            Some(at) => at,
            None => {
                self.candidates.push((gearbox, 0, now));
                self.candidates.len() - 1
            }
        };
        // A shut throttle under a pressed trigger is the game's doing while it shifts or limits.
        let gain = if gain < 0 && cut && throttle < 0.05 {
            0
        } else {
            gain
        };
        // The player loses its place slowly (a stray update), a stranger at once.
        let cost = if self.player == gearbox { 4 } else { NEEDED };
        let c = &mut self.candidates[at];
        c.2 = now;
        c.1 = match gain {
            g if g > 0 => (c.1 + g as u32).min(NEEDED * 4),
            g if g < 0 => c.1.saturating_sub(cost),
            _ => c.1,
        };
        let score = c.1;
        if self.player == gearbox && score < NEEDED / 2 {
            self.player = 0;
        }
        if self.player == 0 && score >= NEEDED {
            let best = self.candidates.iter().map(|c| c.1).max().unwrap_or(0);
            if score >= best {
                self.player = gearbox;
            }
        }
        self.player == gearbox
    }
}

/// A gearbox as read at the update's entry.
#[derive(Clone, Copy, Debug)]
struct Box_ {
    engaged: i32,
    wanted: i32,
    gears: i32,
    highest: i32,
    lowest: i32,
    reverse: i32,
    first: i32,
}

impl Box_ {
    /// Whether this looks like a gearbox with a reverse-less forward range to pick in.
    fn sane(&self) -> bool {
        self.gears >= 2
            && self.gears <= 16
            && self.first >= 0
            && self.first < self.gears
            && self.engaged >= 0
            && self.engaged < self.gears
            && self.highest < self.gears
            && self.lowest >= 0
            && self.lowest <= self.highest
    }
    /// Active top forward gear index, respecting both the gearbox ratio count
    /// (e.g. 3-, 6-, or 8-speed vehicles) and the game's active `highest` cap.
    fn top(&self) -> i32 {
        (self.gears - 1).min(self.highest.max(self.first))
    }
    fn has_reverse(&self) -> bool {
        self.reverse >= 0 && self.reverse < self.first
    }
}

/// The gear to hold after the pending shifts: `revs(g)` is the share of
/// gear `g`'s top revs at the present speed (None when unknown).
/// Dedicated reverse sits below first: downshift from 1st to enter R,
/// upshift from R to enter 1st.
fn decide(b: &Box_, held: i32, mut pending: i32, revs: impl Fn(i32) -> Option<f32>) -> (i32, i32) {
    let mut gear = if b.has_reverse() && held == b.reverse {
        b.reverse
    } else if held >= b.first && held <= b.top() {
        held
    } else if b.has_reverse() && b.engaged == b.reverse {
        b.reverse
    } else {
        b.engaged.max(b.first)
    };
    let mut refused = 0;
    while pending > 0 {
        if b.has_reverse() && gear == b.reverse {
            gear = b.first;
        } else if gear < b.top() {
            gear += 1;
        }
        pending -= 1;
    }
    while pending < 0 {
        if gear > b.first {
            if revs(gear - 1).is_some_and(|r| r > OVER_REV) {
                refused += 1;
            } else {
                gear -= 1;
            }
        } else if gear == b.first && b.has_reverse() {
            gear = b.reverse;
        }
        pending += 1;
    }
    (gear, refused)
}

/// The limits to write in manual mode: strictly the selected gear.
/// In forward gears (including 1st), braking never drops into reverse.
fn limits(b: &Box_, gear: i32) -> (i32, i32) {
    if b.has_reverse() && gear == b.reverse {
        let rev = b.reverse.clamp(b.lowest, b.highest);
        return (rev, rev);
    }
    let gear = gear.clamp(b.lowest.max(b.first), b.highest.max(b.first));
    (gear, gear)
}

/// The limits to write in automatic mode:
/// - Drive (reverse = false): forward gears only (braking stops at 1st, never reverses).
/// - Reverse (reverse = true): locked strictly in R.
fn auto_limits(b: &Box_, reverse: bool) -> (i32, i32) {
    if reverse && b.has_reverse() {
        let rev = b.reverse.clamp(b.lowest, b.highest);
        return (rev, rev);
    }
    let highest = b.highest.max(b.first);
    let lowest = b.lowest.max(b.first).min(highest);
    (highest, lowest)
}

fn direct_gear(
    b: &Box_,
    held: i32,
    requested: i32,
    revs: impl Fn(i32) -> Option<f32>,
) -> (i32, i32) {
    let current = if b.has_reverse() && held == b.reverse {
        b.reverse
    } else if held >= b.first && held <= b.top() {
        held
    } else if b.has_reverse() && b.engaged == b.reverse {
        b.reverse
    } else {
        b.engaged.max(b.first)
    };
    if requested == -1 {
        return if b.has_reverse() {
            (b.reverse, 0)
        } else {
            (current, 0)
        };
    }
    if !(1..=6).contains(&requested) {
        return (current, 0);
    }
    let target = (b.first + requested - 1)
        .min(b.top())
        .clamp(b.lowest.max(b.first), b.highest.max(b.first));
    if b.engaged >= b.first
        && target < b.engaged
        && revs(target).is_some_and(|share| share > OVER_REV)
    {
        return (current, 1);
    }
    (target, 0)
}

/// Computes the gear shown on the gauge by tracing GTA's actual engaged gear (`shown_gear`).
/// Only reports Neutral (0) when the driver intentionally selected Neutral via our clutch-cut
/// neutral logic (since GTA itself has no separate Neutral gear index).
#[allow(clippy::too_many_arguments)]
fn traced_display_gear(
    shown_gear: i32,
    manual: bool,
    h_pattern: bool,
    neutral_behavior: bool,
    h_gate_active: bool,
    h_gear: i32,
    seq_neutral: bool,
    held: i32,
    auto_gear: i32,
) -> i32 {
    let intentional_neutral = neutral_behavior
        && if manual {
            if h_pattern {
                !h_gate_active || !matches!(h_gear, -1 | 1..=6)
            } else {
                seq_neutral || held < 0
            }
        } else {
            auto_gear == 0
        };
    if intentional_neutral {
        0
    } else if shown_gear == -1 {
        -1
    } else {
        shown_gear.max(1)
    }
}

thread_local! {
    /// Updates under way on this thread: the return address, the gearbox,
    /// and its limits before we wrote them.
    static UNDER_WAY: std::cell::RefCell<Vec<(u64, u64, i32, i32)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// # Safety
/// `at` is a live gearbox (the update's own argument).
unsafe fn rd<T: Copy>(at: u64, off: u64) -> T {
    // SAFETY: the caller's promise.
    unsafe { ((at + off) as *const T).read_unaligned() }
}

/// # Safety
/// As [`rd`], during the update.
unsafe fn wr<T: Copy>(at: u64, off: u64, v: T) {
    // SAFETY: the caller's promise.
    unsafe { ((at + off) as *mut T).write_unaligned(v) }
}

fn pointer_ok(at: u64) -> bool {
    at >= 0x1_0000 && at >> 47 == 0 && at & 7 == 0
}

unsafe extern "C" fn update_entered(regs: *mut Regs) {
    // SAFETY: the thunk's saved registers, during this call.
    let regs = unsafe { &mut *regs };
    let gb = regs.rcx;
    if !pointer_ok(gb) {
        return;
    }
    // The drive state the clutch/neutral replaced after the last update: restore this car's own first.
    if let Some(state) = DRIVE_SAVED
        .lock()
        .ok()
        .and_then(|mut s| take_drive_state(&mut s, gb))
    {
        // SAFETY: the gearbox the title is about to update.
        unsafe { wr(gb, DRIVE_STATE, state) };
    }
    if !ENABLED.load(Relaxed) {
        return;
    }
    // SAFETY: the update's float arguments as the thunk saved them; the fifth
    // argument on the caller's stack, above the return address (`ret` is that slot).
    let (throttle, idle, redline, revs_now) = unsafe {
        (
            callhook::saved_xmm_f32(regs, 1),
            callhook::saved_xmm_f32(regs, 2),
            callhook::saved_xmm_f32(regs, 3),
            ((&raw const regs.ret as u64 + 0x28) as *const f32).read_unaligned(),
        )
    };
    // SAFETY: the gearbox the title is about to update.
    let b = unsafe {
        Box_ {
            engaged: rd(gb, ENGAGED),
            wanted: rd(gb, WANTED),
            gears: rd(gb, GEARS),
            highest: rd(gb, HIGHEST),
            lowest: rd(gb, LOWEST),
            reverse: rd(gb, REVERSE),
            first: rd(gb, FIRST),
        }
    };
    let now = ms();
    let triggers = [
        f32::from_bits(TRIGGERS[0].load(Relaxed)),
        f32::from_bits(TRIGGERS[1].load(Relaxed)),
    ];
    let cut = b.engaged != b.wanted || (redline > 0.0 && revs_now >= 0.95 * redline);
    let player = FINDER.lock().unwrap_or_else(PoisonError::into_inner).see(
        gb,
        throttle,
        triggers[1],
        cut,
        now,
    );
    if player {
        if PLAYER.swap(gb, Relaxed) != gb {
            HELD.store(-1, Relaxed);
            PENDING.store(0, Relaxed);
            AUTO_REVERSE.store(false, Relaxed);
            AUTO_GEAR.store(1, Relaxed);
            SEQ_NEUTRAL.store(false, Relaxed);
            ACTIVE_REVERSE.store(false, Relaxed);
            CAR_IDLE_SINCE.store(0, Relaxed);
            GAUGE_CONFIRMED_PLAYER.store(false, Relaxed);
            if let Ok(mut est) = SPEED_EST.lock() {
                est.speed_kmh = 0.0;
                est.last_ms = now;
            }
            tracing::info!(
                gearbox = format_args!("{gb:#x}"),
                gears = b.gears,
                first = b.first,
                "manual gearbox: the player's car found"
            );
            if *DUMP {
                // SAFETY: the gearbox the title is updating; its handling pointer checked before it is read.
                unsafe { dump(gb, idle, redline) };
            }
        }
        PLAYER_SEEN.store(now, Relaxed);
        // Only treat this car as actively driven for the gauge once real throttle correlation occurs
        // (avoids showing the gauge on foot next to parked/stopped AI cars matching rt == 0.0).
        let rt_now = triggers[1];
        if (rt_now > 0.06 && rt_now < 0.95 && (throttle - rt_now).abs() < 0.15)
            || (rt_now >= 0.95 && throttle > 0.70)
        {
            GAUGE_CONFIRMED_PLAYER.store(true, Relaxed);
        }
    }
    if *LOG {
        log_line(
            gb,
            &b,
            [throttle, idle, redline, revs_now],
            triggers,
            player,
        );
    }
    if player && b.sane() {
        let gear = if b.engaged < b.first {
            0
        } else {
            b.engaged - b.first + 1
        };
        SHOWN_GEAR.store(gear, Relaxed);
        let share = if redline > 0.0 {
            (revs_now / redline).clamp(0.0, 1.5)
        } else {
            0.0
        };
        SHOWN_REVS.store(share.to_bits(), Relaxed);
        SHOWN_RPM.store((revs_now * 9.549_297).max(0.0) as u32, Relaxed);
        // The layer's gauge ([`set_reading_sink`]): in manual and automatic alike, only while the player sits
        // in a vehicle.
        let shown_gear = if b.has_reverse() && b.engaged == b.reverse {
            -1
        } else if b.engaged < b.first {
            0
        } else {
            b.engaged - b.first + 1
        };
        if in_vehicle() != Some(false) {
            let rpm_now = (revs_now * 9.549_297).max(0.0);
            let top_rpm = (redline * 9.549_297).max(0.0);
            let idle_rpm = (idle * 9.549_297).max(0.0);
            let clutch_now = CLUTCH.load(Relaxed);
            let manual_now = MANUAL.load(Relaxed);
            // SAFETY: ratio table of a sane gearbox has `gears` entries.
            let ratio_now = unsafe {
                let table: u64 = rd(gb, RATIOS);
                if pointer_ok(table & !7) && b.engaged >= 0 && b.engaged < b.gears {
                    ((table + 4 * b.engaged as u64) as *const f32).read_unaligned()
                } else {
                    0.0
                }
            };
            let display_gear = traced_display_gear(
                shown_gear,
                manual_now,
                H_PATTERN.load(Relaxed),
                NEUTRAL_BEHAVIOR.load(Relaxed),
                H_GATE_ACTIVE.load(Relaxed),
                H_GEAR.load(Relaxed),
                SEQ_NEUTRAL.load(Relaxed),
                HELD.load(Relaxed),
                AUTO_GEAR.load(Relaxed),
            );
            let engaged_for_speed = !clutch_now && display_gear != 0;
            let speed_kmh = SPEED_EST
                .lock()
                .map(|mut est| {
                    est.step(
                        now,
                        rpm_now,
                        idle_rpm,
                        ratio_now,
                        triggers[0],
                        triggers[1],
                        engaged_for_speed,
                    )
                })
                .unwrap_or(0);
            let rpm_share = if top_rpm > 0.0 {
                (rpm_now / top_rpm).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let refused_at = REFUSED_AT.load(Relaxed);
            let refused_now = refused_at != 0 && now.saturating_sub(refused_at) < 600;
            update_gauge(now, display_gear, speed_kmh, rpm_share, refused_now);
            if let Some(sink) = SINK.get() {
                sink(Reading {
                    rpm: rpm_now,
                    top_rpm,
                    gear: shown_gear,
                    clutch: clutch_now,
                    manual: manual_now,
                });
            }
        }
    }
    if !player || PLAYER.load(Relaxed) != gb || !b.sane() || in_vehicle() == Some(false) {
        return;
    }
    let stop_and_go = STOP_AND_GO.load(Relaxed);
    let in_unexpected_reverse = b.has_reverse() && b.engaged == b.reverse && !ACTIVE_REVERSE.load(Relaxed);
    if in_unexpected_reverse {
        let _ = CAR_IDLE_SINCE.compare_exchange(0, now.max(1), Relaxed, Relaxed);
    } else {
        CAR_IDLE_SINCE.store(0, Relaxed);
    }
    if !MANUAL.load(Relaxed) {
        if stop_and_go {
            ACTIVE_REVERSE.store(false, Relaxed);
            return;
        }
        let auto_rev = AUTO_REVERSE.load(Relaxed);
        ACTIVE_REVERSE.store(auto_rev && b.has_reverse(), Relaxed);
        let (highest, lowest) = auto_limits(&b, auto_rev);
        UNDER_WAY.with(|u| u.borrow_mut().push((regs.ret, gb, b.highest, b.lowest)));
        // SAFETY: the player's gearbox during its update; restored on return.
        unsafe {
            wr(gb, HIGHEST, highest);
            wr(gb, LOWEST, lowest);
        }
        regs.ret = AFTER.load(Relaxed) as u64;
        return;
    }
    // SAFETY: the ratio table of a sane gearbox has `gears` entries.
    let ratios: Vec<f32> = unsafe {
        let table: u64 = rd(gb, RATIOS);
        if !pointer_ok(table & !7) {
            return;
        }
        (0..b.gears as u64)
            .map(|g| ((table + 4 * g) as *const f32).read_unaligned())
            .collect()
    };
    // The engine's revs in gear `g` at this road speed, as a share of its top:
    // they scale with the ratio (the wheels turn as fast in either gear).
    let now_ratio = ratios.get(b.engaged as usize).copied().unwrap_or(0.0);
    let revs = |g: i32| {
        let r = ratios.get(g as usize).copied()?;
        let share = revs_now * r / now_ratio / redline;
        (share.is_finite() && r > 0.0).then_some(share)
    };
    // Only when the numbers look like an engine turning in a forward gear.
    let trusted = now_ratio > 0.0
        && redline > idle
        && idle > 0.0
        && revs_now >= 0.0
        && revs_now <= 1.5 * redline;
    let pending = PENDING.swap(0, Relaxed);
    let held = HELD.load(Relaxed);
    let (gear, refused) = if H_PATTERN.load(Relaxed) {
        let requested = H_GEAR.load(Relaxed);
        if requested != 0 {
            PENDING.store(0, Relaxed);
            direct_gear(
                &b,
                held,
                requested,
                |g| if trusted { revs(g) } else { None },
            )
        } else {
            decide(&b, held, pending, |g| if trusted { revs(g) } else { None })
        }
    } else {
        // Sequential R <-> N <-> 1 stepping (when neutral_behavior is enabled)
        if !NEUTRAL_BEHAVIOR.load(Relaxed) {
            SEQ_NEUTRAL.store(false, Relaxed);
            decide(&b, held, pending, |g| if trusted { revs(g) } else { None })
        } else {
        let mut p_left = pending;
        let mut cur_held = held;
        let mut cur_n = SEQ_NEUTRAL.load(Relaxed);
        while p_left != 0 {
            if cur_n {
                cur_n = false;
                if p_left > 0 {
                    cur_held = b.first;
                    p_left -= 1;
                } else {
                    cur_held = if b.has_reverse() { b.reverse } else { b.first };
                    p_left += 1;
                }
            } else if p_left < 0 && cur_held == b.first && b.has_reverse() {
                cur_n = true;
                p_left += 1;
            } else if p_left > 0 && b.has_reverse() && cur_held == b.reverse {
                cur_n = true;
                p_left -= 1;
            } else {
                break;
            }
        }
        SEQ_NEUTRAL.store(cur_n, Relaxed);
        if cur_n {
            (cur_held.max(b.first), 0)
        } else {
            decide(&b, cur_held, p_left, |g| if trusted { revs(g) } else { None })
        }
        }
    };
    if refused > 0 {
        REFUSED_AT.store(now.max(1), Relaxed);
        tracing::info!(gear, "manual gearbox: downshift refused (over-rev)");
    }
    HELD.store(gear, Relaxed);
    ACTIVE_REVERSE.store(!stop_and_go && !SEQ_NEUTRAL.load(Relaxed) && b.has_reverse() && gear == b.reverse, Relaxed);
    let (highest, lowest) = if stop_and_go && b.has_reverse() && gear == b.first {
        (gear.clamp(b.lowest.max(b.first), b.highest.max(b.first)), b.reverse.clamp(b.lowest, b.highest))
    } else {
        limits(&b, gear)
    };
    UNDER_WAY.with(|u| u.borrow_mut().push((regs.ret, gb, b.highest, b.lowest)));
    // SAFETY: the player's gearbox during its update; restored on return.
    unsafe {
        wr(gb, HIGHEST, highest);
        wr(gb, LOWEST, lowest);
    }
    regs.ret = AFTER.load(Relaxed) as u64;
}

unsafe extern "C" fn update_returned(_rax: u64, slot: *mut u64) {
    let Some((ret, gb, highest, lowest)) = UNDER_WAY.with(|u| u.borrow_mut().pop()) else {
        // Every taken return was pushed: cannot happen.
        std::process::abort();
    };
    // SAFETY: the stub's slot; the gearbox the update just finished with.
    unsafe {
        *slot = ret;
        wr(gb, HIGHEST, highest);
        wr(gb, LOWEST, lowest);
        if PLAYER.load(Relaxed) == gb {
            let engaged: i32 = rd(gb, ENGAGED);
            let reverse: i32 = rd(gb, REVERSE);
            let first: i32 = rd(gb, FIRST);
            let unexpected_reverse = !STOP_AND_GO.load(Relaxed)
                && !ACTIVE_REVERSE.load(Relaxed)
                && reverse >= 0
                && reverse < first
                && engaged == reverse;
            // True in-game Neutral in Manual H-pattern when no gate is held (or Manual Sequential
            // before a gear is picked): disconnect drive torque just like holding the clutch.
            let in_neutral = NEUTRAL_BEHAVIOR.load(Relaxed)
                && if MANUAL.load(Relaxed) {
                    (H_PATTERN.load(Relaxed) && !H_GATE_ACTIVE.load(Relaxed))
                        || (!H_PATTERN.load(Relaxed) && (SEQ_NEUTRAL.load(Relaxed) || HELD.load(Relaxed) < 0))
                } else {
                    AUTO_GEAR.load(Relaxed) == 0
                };
            // The clutch held, neutral, or the game slipped into reverse while a forward gear is selected:
            // no torque to the wheels for the rest of this step.
            if CLUTCH.load(Relaxed) || in_neutral || unexpected_reverse {
                let own: i32 = rd(gb, DRIVE_STATE);
                if (0..=4).contains(&own) && own != DRIVE_NONE {
                    if let Ok(mut saved) = DRIVE_SAVED.lock() {
                        save_drive_state(&mut saved, gb, own);
                    }
                    wr(gb, DRIVE_STATE, DRIVE_NONE);
                }
            }
        }
    }
}

fn log_line(gb: u64, b: &Box_, engine: [f32; 4], triggers: [f32; 2], player: bool) {
    static LAST: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());
    let now = ms();
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    last.retain(|l| now.saturating_sub(l.1) < 5000);
    if let Some(l) = last.iter_mut().find(|l| l.0 == gb) {
        if now.saturating_sub(l.1) < 500 {
            return;
        }
        l.1 = now;
    } else if last.len() < 12 {
        last.push((gb, now));
    } else {
        return;
    }
    tracing::info!(
        gearbox = format_args!("{gb:#x}"),
        engaged = b.engaged,
        wanted = b.wanted,
        gears = b.gears,
        highest = b.highest,
        lowest = b.lowest,
        reverse = b.reverse,
        first = b.first,
        throttle = engine[0],
        rpm = engine[3] * 9.549_297,
        idle_rpm = engine[1] * 9.549_297,
        top_rpm = engine[2] * 9.549_297,
        lt = triggers[0],
        rt = triggers[1],
        player,
        manual = MANUAL.load(Relaxed),
        held = HELD.load(Relaxed),
        "manual gearbox: seen"
    );
}

/// Stateful vehicle speed estimator (km/h) combining drivetrain wheel speed
/// under throttle with coasting drag, braking deceleration and instant stops.
struct SpeedEstimator {
    speed_kmh: f32,
    last_ms: u64,
}

impl SpeedEstimator {
    #[allow(clippy::too_many_arguments)]
    fn step(
        &mut self,
        now: u64,
        rpm: f32,
        idle_rpm: f32,
        ratio: f32,
        brake: f32,
        throttle: f32,
        engaged: bool,
    ) -> u32 {
        let dt = if self.last_ms == 0 {
            0.016
        } else {
            (now.saturating_sub(self.last_ms) as f32 / 1000.0).clamp(0.0, 0.25)
        };
        self.last_ms = now;

        let wheel_valid = rpm.is_finite() && rpm >= 0.0 && ratio.is_finite() && ratio.abs() > 0.05;
        let wheel_kmh = if wheel_valid {
            (rpm * 0.036_37 / ratio.abs()).clamp(0.0, 450.0)
        } else {
            0.0
        };

        if engaged && wheel_valid && throttle > 0.05 {
            // Track drivetrain wheel speed smoothly when accelerating/cruising in gear.
            let alpha = (dt * 12.0).min(1.0);
            self.speed_kmh += (wheel_kmh - self.speed_kmh) * alpha;
        } else {
            // Off-throttle, clutch pressed or neutral: coast down with drag + brake force.
            let drag = 0.035 * self.speed_kmh + 3.2;
            let brake_decel = if brake > 0.05 { brake * 58.0 } else { 0.0 };
            self.speed_kmh = (self.speed_kmh - (drag + brake_decel) * dt).max(0.0);
            // If still in gear with clutch out and wheel speed is actually above current coast,
            // allow only a gentle drop rather than snapping abruptly below idle.
            if idle_rpm > 0.0 && rpm <= idle_rpm * 1.08 && throttle <= 0.05 && brake > 0.25 {
                self.speed_kmh = (self.speed_kmh - 80.0 * dt).max(0.0);
            }
            if self.speed_kmh < 2.5 && throttle <= 0.05 {
                self.speed_kmh = 0.0;
            }
        }
        self.speed_kmh.round().clamp(0.0, 450.0) as u32
    }
}

fn update_gauge(now: u64, gear: i32, speed_kmh: u32, rpm_share: f32, refused: bool) {
    if !GAUGE_WATCHDOG.swap(true, Relaxed) {
        let _ = std::thread::Builder::new()
            .name("vodka-vehicle-gauge-watchdog".into())
            .spawn(|| loop {
                std::thread::sleep(Duration::from_millis(40));
                let t = ms();
                let exit_at = EXIT_PENDING_AT.load(Relaxed);
                let exited = exit_at != 0
                    && t.saturating_sub(exit_at) >= 650
                    && t.saturating_sub(LAST_PEDAL_MS.load(Relaxed)) >= 650;
                let left_car = exited
                    || t.saturating_sub(PLAYER_SEEN.load(Relaxed)) > 180
                    || in_vehicle() == Some(false)
                    || !ENABLED.load(Relaxed);
                let stale = left_car
                    || !GAUGE_ENABLED.load(Relaxed)
                    || !GAUGE_CONFIRMED_PLAYER.load(Relaxed);
                if left_car && PLAYER.load(Relaxed) != 0 {
                    reset_vehicle_session(t);
                }
                if stale && GAUGE_VISIBLE.swap(false, Relaxed) {
                    GAUGE_CONFIRMED_PLAYER.store(false, Relaxed);
                    EXIT_PENDING_AT.store(0, Relaxed);
                    gauge::hide();
                }
            });
    }
    if !GAUGE_ENABLED.load(Relaxed) || !GAUGE_CONFIRMED_PLAYER.load(Relaxed) {
        if GAUGE_VISIBLE.swap(false, Relaxed) {
            gauge::hide();
        }
        return;
    }
    let last = GAUGE_LAST_MS.load(Relaxed);
    if !refused && now.saturating_sub(last) < 33 && GAUGE_VISIBLE.load(Relaxed) {
        return;
    }
    GAUGE_LAST_MS.store(now, Relaxed);
    GAUGE_VISIBLE.store(true, Relaxed);
    gauge::update(gauge::GaugeState {
        visible: true,
        gear,
        speed_kmh,
        mph: GAUGE_MPH.load(Relaxed),
        rpm_share,
        refused,
    });
}

/// The display's line now.
fn hud_line() -> String {
    let gear = match SHOWN_GEAR.load(Relaxed) {
        g if g < 0 => "N".to_owned(),
        0 => "R".to_owned(),
        g => g.to_string(),
    };
    let refused =
        ms().saturating_sub(REFUSED_AT.load(Relaxed)) < 600 && REFUSED_AT.load(Relaxed) != 0;
    format!(
        "{} {} {} {:.3} {} {} {}",
        u8::from(driving()),
        u8::from(MANUAL.load(Relaxed)),
        gear,
        f32::from_bits(SHOWN_REVS.load(Relaxed)),
        SHOWN_RPM.load(Relaxed),
        u8::from(refused),
        u8::from(CLUTCH.load(Relaxed))
    )
}

/// Keeps `VICTORY_MANUAL_HUD`'s file up to date (a thread of ours: no file
/// work in the title's update).
fn hud_thread(path: std::path::PathBuf) {
    let _ = std::thread::Builder::new()
        .name("victory-manual-hud".into())
        .spawn(move || {
            let mut last = String::new();
            loop {
                std::thread::sleep(Duration::from_millis(100));
                let line = hud_line();
                if line != last {
                    let tmp = path.with_extension("tmp");
                    if std::fs::write(&tmp, &line).is_ok() {
                        let _ = std::fs::rename(&tmp, &path);
                    }
                    last = line;
                }
            }
        });
}

/// Installs the gearbox hook (always: it only acts on the player's car,
/// and only in manual mode).
///
/// # Safety
/// `base` is the title's mapped image, and no title code runs yet.
pub unsafe fn install(base: usize) {
    if std::env::var("VICTORY_MANUAL").is_ok_and(|v| v == "0" || v == "off") {
        tracing::info!("manual gearbox disabled by VICTORY_MANUAL");
        return;
    }
    let settings = config::current();
    if !settings.enabled {
        tracing::info!(
            "manual gearbox disabled in F10 > Controls; enable it and restart to install the hook"
        );
        return;
    }
    BASE.store(base, Relaxed);
    MANUAL.store(settings.start_manual || env_on("VICTORY_MANUAL"), Relaxed);
    let stub = match callhook::after_stub(update_returned) {
        Ok(stub) => stub,
        Err(e) => {
            tracing::warn!(error = %e, "manual gearbox not installed: no stub");
            return;
        }
    };
    AFTER.store(stub, Relaxed);
    if let Some(path) = std::env::var_os("VICTORY_MANUAL_HUD") {
        hud_thread(path.into());
    }
    // SAFETY: the caller's promise; `hook_entry` checks the prologue.
    match unsafe { callhook::hook_entry(base + UPDATE, &UPDATE_PROLOGUE, update_entered) } {
        Ok(()) => {
            INSTALLED.store(true, Relaxed);
            tracing::info!(
                at = format_args!("{:#x}", PREFERRED + UPDATE),
                manual = MANUAL.load(Relaxed),
                mode = ?settings.mode,
                "manual gearbox hooked (F10 > Controls configures it)"
            )
        }
        Err(e) => {
            tracing::warn!(error = %e, "manual gearbox: update 0x145199c60 not hooked (another build?)")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gearbox() -> Box_ {
        // Reverse at 0, first at 1, six forward gears (0..=6).
        Box_ {
            engaged: 2,
            wanted: 2,
            gears: 7,
            highest: 6,
            lowest: 0,
            reverse: 0,
            first: 1,
        }
    }

    fn fresh() -> PadSide {
        PadSide {
            keys: [Key::Up, Key::Up],
            pulse: [None, None],
        }
    }

    #[test]
    fn taps_shift_and_holds_pass_through() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let mut s = fresh();
        let keys = (pad::B, pad::X);
        // A tap of B while driving in manual: hidden from the title, one shift up.
        assert_eq!(
            step(&mut s, pad::B | pad::A, ms(0), true, true, keys),
            (pad::A, 0, false)
        );
        assert_eq!(
            step(&mut s, pad::A, ms(100), true, true, keys),
            (pad::A, 1, false)
        );
        // A slower tap (past the switch window, inside the tap time): still a shift, down.
        assert_eq!(
            step(&mut s, pad::X, ms(200), true, true, keys),
            (0, 0, false)
        );
        assert_eq!(
            step(&mut s, pad::X, ms(380), true, true, keys),
            (0, 0, false)
        );
        assert_eq!(step(&mut s, 0, ms(420), true, true, keys), (0, -1, false));
        // Held past the tap time: the title gets X, no shift.
        assert_eq!(
            step(&mut s, pad::X, ms(500), true, true, keys),
            (0, 0, false)
        );
        assert_eq!(
            step(&mut s, pad::X, ms(700), true, true, keys),
            (0, 0, false)
        );
        assert_eq!(
            step(&mut s, pad::X, ms(800), true, true, keys),
            (pad::X, 0, false)
        );
        assert_eq!(step(&mut s, 0, ms(900), true, true, keys), (0, 0, false));
        // On foot: untouched, at once.
        assert_eq!(
            step(&mut s, pad::B, ms(1000), false, true, keys),
            (pad::B, 0, false)
        );
        assert_eq!(step(&mut s, 0, ms(1050), false, true, keys), (0, 0, false));
    }

    #[test]
    fn automatic_gives_the_buttons_back() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let mut s = fresh();
        let keys = (pad::B, pad::X);
        // Held: the title gets it after the switch window.
        assert_eq!(
            step(&mut s, pad::B, ms(0), true, false, keys),
            (0, 0, false)
        );
        assert_eq!(
            step(&mut s, pad::B, ms(200), true, false, keys),
            (pad::B, 0, false)
        );
        assert_eq!(step(&mut s, 0, ms(300), true, false, keys), (0, 0, false));
        // A quick tap: emits shift for R/D in automatic and pulses the button back.
        assert_eq!(
            step(&mut s, pad::X, ms(400), true, false, keys),
            (0, 0, false)
        );
        assert_eq!(
            step(&mut s, 0, ms(450), true, false, keys),
            (pad::X, -1, false)
        );
        assert_eq!(
            step(&mut s, 0, ms(480), true, false, keys),
            (pad::X, 0, false)
        );
        assert_eq!(step(&mut s, 0, ms(520), true, false, keys), (0, 0, false));
    }

    #[test]
    fn both_shift_buttons_together_switch_once_and_are_hidden() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let mut s = fresh();
        let keys = (pad::B, pad::X);
        let both = pad::B | pad::X;
        assert_eq!(
            step(&mut s, pad::B, ms(0), true, false, keys),
            (0, 0, false)
        );
        assert_eq!(step(&mut s, both, ms(60), true, false, keys), (0, 0, true));
        assert_eq!(
            step(&mut s, both, ms(400), true, false, keys),
            (0, 0, false)
        );
        assert_eq!(
            step(&mut s, pad::X, ms(450), true, true, keys),
            (0, 0, false)
        );
        assert_eq!(step(&mut s, 0, ms(500), true, true, keys), (0, 0, false));
        // Too far apart: not the switch (B passes in automatic, X is decided on its own).
        assert_eq!(
            step(&mut s, pad::B, ms(600), true, false, keys),
            (0, 0, false)
        );
        assert_eq!(
            step(&mut s, pad::B, ms(800), true, false, keys),
            (pad::B, 0, false)
        );
        assert_eq!(
            step(&mut s, both, ms(900), true, false, keys),
            (pad::B, 0, false)
        );
        // L3 + R3 are the game's (its special ability): never touched.
        let sticks = pad::LS | pad::RS;
        assert_eq!(
            step(&mut fresh(), sticks, ms(0), true, false, keys),
            (sticks, 0, false)
        );
    }

    #[test]
    fn shifts_include_dedicated_reverse_and_refuse_over_rev() {
        let b = gearbox();
        let free = |_| Some(0.5);
        assert_eq!(decide(&b, -1, 1, free), (3, 0));
        assert_eq!(decide(&b, 6, 2, free), (6, 0));
        // Downshifting from 1st enters dedicated Reverse (0), and upshifting returns to 1st.
        assert_eq!(decide(&b, 1, -1, free), (0, 0));
        assert_eq!(decide(&b, 0, -1, free), (0, 0));
        assert_eq!(decide(&b, 0, 1, free), (1, 0));
        // Down from 4 to 3 would land at 1.2 of 3rd's top revs: refused.
        assert_eq!(
            decide(&b, 4, -1, |g| Some(if g == 3 { 1.2 } else { 0.6 })),
            (4, 1)
        );
        // Unknown revs: allowed.
        assert_eq!(decide(&b, 4, -1, |_| None), (3, 0));
        // In reverse (engaged 0), held unknown: stays in reverse.
        let mut r = b;
        r.engaged = 0;
        assert_eq!(decide(&r, -1, 0, free), (0, 0));
        assert_eq!(decide(&r, -1, 1, free), (1, 0));
    }

    #[test]
    fn h_pattern_selects_forward_gears_and_reverse_and_refuses_money_shifts() {
        let b = gearbox();
        assert_eq!(direct_gear(&b, 2, 5, |_| Some(0.5)), (5, 0));
        assert_eq!(direct_gear(&b, 2, 0, |_| Some(0.5)), (2, 0));
        assert_eq!(direct_gear(&b, 2, -1, |_| Some(0.5)), (0, 0));
        assert_eq!(direct_gear(&b, 0, 1, |_| Some(0.5)), (1, 0));
        assert_eq!(direct_gear(&b, 4, 1, |gear| Some(if gear == 1 { 1.2 } else { 0.5 })), (4, 1));
        assert_eq!(direct_gear(&b, 2, 6, |_| Some(0.5)), (6, 0));
    }

    #[test]
    fn limits_never_allow_brake_to_reverse_from_first() {
        let b = gearbox();
        assert_eq!(limits(&b, 3), (3, 3));
        assert_eq!(limits(&b, 1), (1, 1));
        assert_eq!(limits(&b, 0), (0, 0));
        assert_eq!(auto_limits(&b, false), (6, 1));
        assert_eq!(auto_limits(&b, true), (0, 0));
        let mut capped = b;
        capped.highest = 2; // a mission caps the car at second
        assert_eq!(limits(&capped, 5), (2, 2));
        assert_eq!(auto_limits(&capped, false), (2, 1));
        let mut no_reverse = b;
        no_reverse.reverse = -1;
        assert_eq!(limits(&no_reverse, 1), (1, 1));
        assert_eq!(auto_limits(&no_reverse, true), (6, 1));
    }

    fn finder() -> Finder {
        Finder {
            candidates: Vec::new(),
            player: 0,
        }
    }

    #[test]
    fn the_player_is_the_car_following_a_partly_pressed_trigger() {
        let mut f = finder();
        let mut player = false;
        for i in 0..NEEDED {
            let t = 0.3 + i as f32 * 0.01;
            // Smoothed: a little behind the trigger (seen 0.953 for 0.941, 0.773 for 0.796).
            player = f.see(0x1000, t - 0.03, t, false, u64::from(i));
            assert!(
                !f.see(0x2000, 1.0, t, false, u64::from(i)),
                "an AI car at full throttle"
            );
        }
        assert!(player);
        // The throttle stops following: no longer.
        for i in 0..20 {
            player = f.see(0x1000, 0.9, 0.4, false, 200 + i);
        }
        assert!(!player);
    }

    #[test]
    fn floored_and_released_find_the_player_and_a_red_light_keeps_it() {
        let mut f = finder();
        let (me, parked, ai) = (0x1000, 0x2000, 0x3000);
        let mut t = 0;
        let mut tick = |f: &mut Finder, rt: f32, mine: f32, theirs: f32| {
            t += 1;
            let r = (
                f.see(me, mine, rt, false, t),
                f.see(parked, 0.0, rt, false, t),
                f.see(ai, theirs, rt, false, t),
            );
            r
        };
        // Floored, AI also on the gas: the parked car drops out; nobody is sure yet.
        for _ in 0..10 {
            tick(&mut f, 1.0, 1.0, 1.0);
        }
        // Released, AI keeps going: it drops out too.
        for _ in 0..30 {
            tick(&mut f, 0.0, 0.0, 1.0);
        }
        assert_eq!(tick(&mut f, 0.0, 0.0, 1.0), (true, false, false));
        // A red light: everyone at rest, for a long time. Still the player.
        for _ in 0..200 {
            tick(&mut f, 0.0, 0.0, 0.0);
        }
        assert_eq!(tick(&mut f, 1.0, 1.0, 0.0), (true, false, false));
    }

    #[test]
    fn a_shift_or_the_limiter_shutting_the_throttle_keeps_the_player() {
        let mut f = finder();
        for i in 0..NEEDED {
            f.see(0x1000, 0.5, 0.5, false, u64::from(i));
        }
        // Floored, but the game holds the throttle shut while it shifts: no loss.
        for i in 0..50 {
            assert!(f.see(0x1000, 0.0, 1.0, true, 100 + i));
        }
        // An AI car at full throttle all along never takes over.
        for i in 0..200 {
            assert!(!f.see(0x2000, 1.0, 1.0, false, 200 + i));
            assert!(f.see(0x1000, 1.0, 1.0, false, 200 + i));
        }
    }

    #[test]
    fn filter_triggers_enforces_dedicated_reverse_when_stop_and_go_is_off() {
        // Stop & go ON: untouched in every state.
        assert_eq!(filter_triggers(0.8, 0.2, true, false, true), (0.8, 0.2));
        assert_eq!(filter_triggers(0.8, 0.5, true, true, false), (0.8, 0.5));
        // Forward gear: brake always passes through unless the gearbox slipped into unexpected reverse.
        assert_eq!(filter_triggers(0.75, 0.0, false, false, false), (0.75, 0.0));
        assert_eq!(filter_triggers(1.0, 0.0, false, false, true), (0.0, 0.0));
        // Reverse gear: RT drives backward (game LT), LT always brakes (game RT).
        assert_eq!(filter_triggers(0.6, 0.9, false, true, false), (0.9, 0.6));
        assert_eq!(filter_triggers(1.0, 0.0, false, true, true), (0.0, 1.0));
        assert_eq!(filter_triggers(0.0, 0.85, false, true, true), (0.85, 0.0));
    }

    #[test]
    fn drive_saved_never_records_drive_none_and_keeps_multiple_cars() {
        let mut saved = Vec::new();
        save_drive_state(&mut saved, 0x1000, DRIVE_NONE);
        assert!(saved.is_empty());
        save_drive_state(&mut saved, 0x1000, 1);
        save_drive_state(&mut saved, 0x1000, 2);
        save_drive_state(&mut saved, 0x2000, 4);
        assert_eq!(take_drive_state(&mut saved, 0x1000), Some(1));
        assert_eq!(take_drive_state(&mut saved, 0x1000), None);
        assert_eq!(take_drive_state(&mut saved, 0x2000), Some(4));
    }

    #[test]
    fn selector_respects_vehicle_gear_count_and_traces_engaged_gear() {
        // 3-speed car: reverse=0, first=1, gears=4 (indices 0..=3)
        let three_speed = Box_ {
            engaged: 2,
            wanted: 2,
            gears: 4,
            highest: 3,
            lowest: 0,
            reverse: 0,
            first: 1,
        };
        assert_eq!(decide(&three_speed, 3, 1, |_| Some(0.5)), (3, 0));
        assert_eq!(direct_gear(&three_speed, 2, 6, |_| Some(0.5)), (3, 0));

        // 8-speed car: reverse=0, first=1, gears=9 (indices 0..=8)
        let eight_speed = Box_ {
            engaged: 6,
            wanted: 6,
            gears: 9,
            highest: 8,
            lowest: 0,
            reverse: 0,
            first: 1,
        };
        assert_eq!(decide(&eight_speed, 6, 1, |_| Some(0.5)), (7, 0));
        assert_eq!(decide(&eight_speed, 7, 2, |_| Some(0.5)), (8, 0));

        // Display traces GTA's actual engaged gear (shown_gear), never a blindly requested gear.
        // H-pattern requested 6 on a 3-speed car while GTA engaged 3 -> displays 3.
        assert_eq!(traced_display_gear(3, true, true, true, true, 6, false, 3, 1), 3);
        // H-pattern requested R (-1) while GTA is still in 1 -> displays 1 until GTA switches.
        assert_eq!(traced_display_gear(1, true, true, true, true, -1, false, 1, 1), 1);
        // Once GTA engages R (-1) -> displays R (-1).
        assert_eq!(traced_display_gear(-1, true, true, true, true, -1, false, 0, 1), -1);
        // H-pattern Neutral (no gate held) with neutral_behavior on -> displays N (0).
        assert_eq!(traced_display_gear(1, true, true, true, false, 2, false, 2, 1), 0);
        // Sequential Neutral with neutral_behavior on -> displays N (0).
        assert_eq!(traced_display_gear(1, true, false, true, false, 0, true, 1, 1), 0);
        // Automatic requested R (-1) while GTA still engaged 1 -> displays 1 until GTA switches.
        assert_eq!(traced_display_gear(1, false, false, true, false, 0, false, -1, -1), 1);
        assert_eq!(traced_display_gear(-1, false, false, true, false, 0, false, -1, -1), -1);
        // Automatic Neutral -> displays N (0).
        assert_eq!(traced_display_gear(1, false, false, true, false, 0, false, -1, 0), 0);
    }
}
