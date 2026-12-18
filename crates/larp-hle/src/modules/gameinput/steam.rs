//! Steam Controller 2026 input mapping, independent of SDL and Windows.
//!
//! SDL owns device discovery and sampling. This module turns SDL's normalized
//! touchpad and sensor samples into the existing gamepad state, relative camera
//! deltas, and semantic finite haptic events. The SDL thread translates those
//! events into the narrowly allowlisted Triton pad-tick output report.

use std::time::Duration;

use super::{A, B, DOWN, LEFT, LEFT_SHOULDER, LEFT_STICK, MENU, PadState, RIGHT, RIGHT_SHOULDER, RIGHT_STICK, UP, VIEW, X, Y};

const MOUSE_COUNTS_PER_RADIAN: f32 = 1.0 / 0.0015;
const GYRO_MIN_SAMPLE: Duration = Duration::from_micros(3_500);
const GYRO_MAX_GAP: Duration = Duration::from_millis(35);
const TRACKPAD_MAX_STEP: f32 = 0.25;
const DIRECTION_HYSTERESIS: f32 = 0.08;
// Triton 0x82 command gains are limited to -23..=24 dB. These defaults
// follow the observed Steam profile: -3 dB for ticks and -14 dB for clicks.
const HAPTIC_COMMAND_TICK: u8 = 0x01;
const HAPTIC_COMMAND_CLICK: u8 = 0x02;
const HAPTIC_CLICK_GAIN_DB: i8 = -14;
const HAPTIC_RELEASE_GAIN_DB: i8 = -14;
const HAPTIC_SUBTLE_GAIN_DB: i8 = -3;
const SLIDE_HAPTIC_DISTANCE: f32 = 0.006;
const HAPTIC_INTENSITY_NEUTRAL_PERCENT: i16 = 50;
const SLIDE_HAPTIC_INTERVAL_TICKS: u64 = 16;
/// Experimental HID output remains opt-in until validated on physical USB/Puck hardware.
const HAPTICS_ENABLED_BY_DEFAULT: bool = false;
pub(super) fn enabled() -> bool {
    env_bool("LARP_STEAM_CONTROLLER", false)
}

/// Match only the first-stage USB/Puck Triton devices. Bluetooth remains
/// intentionally excluded until its transport and button mapping are validated.
pub(super) fn is_device(vendor: u16, product: u16) -> bool {
    vendor == 0x28DE && matches!(product, 0x1302 | 0x1304 | 0x1305)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LeftMode {
    Dpad,
    Analog,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LeftAlgorithm {
    Hybrid,
    Absolute,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HapticReportKind { Command, Pulse, LfoTone, LogSweep, Script }
impl HapticReportKind {
    fn from_env() -> Self {
        match env_string("LARP_STEAM_HAPTIC_REPORT").as_deref().map(str::trim) {
            Some("pulse") => Self::Pulse,
            Some("tone") => Self::LfoTone,
            Some("sweep") => Self::LogSweep,
            Some("script") => Self::Script,
            _ => Self::Command,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PaddleAction {
    None,
    Gyro,
    Button(u32),
}

impl PaddleAction {
    fn parse(value: Option<String>) -> Self {
        match value.as_deref().unwrap_or("none").trim().to_ascii_lowercase().as_str() {
            "gyro" => Self::Gyro,
            "a" => Self::Button(A),
            "b" => Self::Button(B),
            "x" => Self::Button(X),
            "y" => Self::Button(Y),
            "lb" => Self::Button(LEFT_SHOULDER),
            "rb" => Self::Button(RIGHT_SHOULDER),
            "view" => Self::Button(VIEW),
            "menu" => Self::Button(MENU),
            "ls" => Self::Button(LEFT_STICK),
            "rs" => Self::Button(RIGHT_STICK),
            _ => Self::None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Settings {
    pub enabled: bool,
    left_enabled: bool,
    left_mode: LeftMode,
    left_algorithm: LeftAlgorithm,
    left_sensitivity: f32,
    left_deadzone: f32,
    right_enabled: bool,
    right_sensitivity: f32,
    haptics_enabled: bool,
    pub(super) haptic_intensity_percent: i16,
    left_haptics_enabled: bool,
    right_haptics_enabled: bool,
    pub grip_rumble_enabled: bool,
    pub grip_rumble_intensity_percent: i16,
    pub haptic_report: HapticReportKind,
    pub haptic_script_id: u8,
    gyro_enabled: bool,
    gyro_sensitivity: f32,
    gyro_deadzone: f32,
    gyro_invert_x: bool,
    gyro_invert_y: bool,
    gyro_on_right_pad: bool,
    gyro_on_right_stick: bool,
    gyro_on_left_stick: bool,
    gyro_on_left_grip: bool,
    gyro_on_right_grip: bool,
    shake_action: PaddleAction,
    paddles: [PaddleAction; 4],
}

impl Settings {
    pub fn from_env() -> Self {
        Self {
            enabled: enabled(),
            left_enabled: env_bool("LARP_STEAM_LEFT_ENABLED", true),
            left_mode: match env_string("LARP_STEAM_LEFT_MODE").as_deref() {
                Some("analog") => LeftMode::Analog,
                _ => LeftMode::Dpad,
            },
            left_algorithm: match env_string("LARP_STEAM_LEFT_ALGORITHM").as_deref() {
                Some("absolute") => LeftAlgorithm::Absolute,
                _ => LeftAlgorithm::Hybrid,
            },
            left_sensitivity: env_float("LARP_STEAM_LEFT_SENSITIVITY", 1.0, 0.1, 3.0),
            left_deadzone: env_float("LARP_STEAM_LEFT_DEADZONE", 0.10, 0.0, 0.5),
            right_enabled: env_bool("LARP_STEAM_RIGHT_ENABLED", true),
            right_sensitivity: env_float("LARP_STEAM_RIGHT_SENSITIVITY", 1400.0, 100.0, 6000.0),
            haptics_enabled: env_bool("LARP_STEAM_HAPTICS", HAPTICS_ENABLED_BY_DEFAULT),
            haptic_intensity_percent: env_float("LARP_STEAM_HAPTIC_INTENSITY", 50.0, -10.0, 100.0).round() as i16,
            left_haptics_enabled: env_bool("LARP_STEAM_LEFT_HAPTICS", true),
            right_haptics_enabled: env_bool("LARP_STEAM_RIGHT_HAPTICS", true),
            grip_rumble_enabled: env_bool("LARP_STEAM_GRIP_RUMBLE", true),
            grip_rumble_intensity_percent: env_float("LARP_STEAM_GRIP_RUMBLE_INTENSITY", 100.0, 0.0, 200.0).round() as i16,
            haptic_report: HapticReportKind::from_env(),
            haptic_script_id: env_string("LARP_STEAM_HAPTIC_SCRIPT").and_then(|v| v.trim().parse::<u8>().ok()).filter(|v| (1..=16).contains(v)).unwrap_or(3),
            gyro_enabled: env_bool("LARP_STEAM_GYRO_ENABLED", true),
            gyro_sensitivity: env_float("LARP_STEAM_GYRO_SENSITIVITY", 5.0, 0.05, 5.0),
            gyro_deadzone: env_float("LARP_STEAM_GYRO_DEADZONE", 0.025, 0.0, 0.5),
            gyro_invert_x: env_bool("LARP_STEAM_GYRO_INVERT_X", false),
            gyro_invert_y: env_bool("LARP_STEAM_GYRO_INVERT_Y", false),
            gyro_on_right_pad: env_bool("LARP_STEAM_GYRO_RIGHT_PAD", true),
            gyro_on_right_stick: env_bool("LARP_STEAM_GYRO_RIGHT_STICK", true),
            gyro_on_left_stick: env_bool("LARP_STEAM_GYRO_LEFT_STICK", false),
            gyro_on_left_grip: env_bool("LARP_STEAM_GYRO_LEFT_GRIP", false),
            gyro_on_right_grip: env_bool("LARP_STEAM_GYRO_RIGHT_GRIP", false),
            shake_action: PaddleAction::parse(env_string("LARP_STEAM_SHAKE_ACTION")),
            paddles: [
                PaddleAction::parse(env_string("LARP_STEAM_PADDLE_LEFT_TOP")),
                PaddleAction::parse(env_string("LARP_STEAM_PADDLE_LEFT_BOTTOM")),
                PaddleAction::parse(env_string("LARP_STEAM_PADDLE_RIGHT_TOP")),
                PaddleAction::parse(env_string("LARP_STEAM_PADDLE_RIGHT_BOTTOM")),
            ],
        }
    }

    pub fn gyro_enabled(&self) -> bool {
        self.enabled && self.gyro_enabled
    }

    /// Whether the Steam mapper owns the physical left-pad click instead of
    /// forwarding it through the ordinary SDL View-button mapping.
    pub fn left_touchpad_mapper_enabled(&self) -> bool {
        self.enabled && self.left_enabled
    }

    pub fn haptics_enabled(&self) -> bool {
        self.enabled && self.haptics_enabled
            && (self.left_haptics_enabled || self.right_haptics_enabled)
    }

    pub fn accelerometer_enabled(&self) -> bool {
        self.enabled && self.shake_action != PaddleAction::None
    }

    /// SDL's low/high rumble channels map to Triton's left/right 0x80 lanes.
    /// Keep this gain separate from trackpad command intensity.
    pub fn grip_rumble_speeds(&self, low: u16, high: u16) -> (u16, u16) {
        if !self.grip_rumble_enabled {
            return (0, 0);
        }
        let scale = f32::from(self.grip_rumble_intensity_percent.clamp(0, 200)) / 100.0;
        let apply = |value: u16| (f32::from(value) * scale).round().clamp(0.0, 65535.0) as u16;
        (apply(low), apply(high))
    }
}

fn env_string(key: &str) -> Option<String> {
    std::env::var(key).ok()
}

fn env_bool(key: &str, default: bool) -> bool {
    parse_bool(env_string(key).as_deref(), default)
}

fn parse_bool(value: Option<&str>, default: bool) -> bool {
    match value.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("1" | "true" | "yes" | "on") => true,
        Some("0" | "false" | "no" | "off") => false,
        _ => default,
    }
}

fn env_float(key: &str, default: f32, min: f32, max: f32) -> f32 {
    env_string(key)
        .and_then(|value| value.trim().parse::<f32>().ok())
        .filter(|value| value.is_finite())
        .unwrap_or(default)
        .clamp(min, max)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Touch {
    pub down: bool,
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Input {
    pub left: Touch,
    pub right: Touch,
    pub left_click: bool,
    pub left_stick_touch: bool,
    pub right_stick_touch: bool,
    pub left_grip_touch: bool,
    pub right_grip_touch: bool,
    /// SDL reports radians per second in the controller's sensor axes.
    pub gyro: [f32; 3],
    pub gyro_valid: bool,
    pub gyro_timestamp_ns: u64,
    /// SDL reports acceleration in metres per second squared.
    pub accelerometer: [f32; 3],
    pub accelerometer_valid: bool,
    pub accelerometer_timestamp_ns: u64,
    /// Left upper, left lower, right upper, right lower.
    pub paddles: [bool; 4],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct HapticEffect {
    pub command: u8,
    pub gain_db: i8,
}

impl HapticEffect {
    const fn tick(gain_db: i8) -> Self {
        Self { command: HAPTIC_COMMAND_TICK, gain_db }
    }

    const fn click(gain_db: i8) -> Self {
        Self { command: HAPTIC_COMMAND_CLICK, gain_db }
    }

    /// The +50% setting is the neutral point (no amplitude change).
    /// Values below/above it scale the baseline amplitude; the Triton command
    /// accepts integer dB, so round the converted offset to the nearest dB.
    pub(super) fn with_intensity(self, percent: i16) -> Self {
        let adjustment = percent.clamp(-10, 100) - HAPTIC_INTENSITY_NEUTRAL_PERCENT;
        let scale = (1.0 + f32::from(adjustment) / 100.0).max(0.01);
        let offset_db = (20.0 * scale.log10()).round() as i8;
        Self { gain_db: self.gain_db.saturating_add(offset_db).clamp(-23, 24), ..self }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Haptics {
    /// Physical click/release feedback for the left touchpad only.
    pub left: Option<HapticEffect>,
    /// Sparse movement texture for right-pad camera control.
    pub right: Option<HapticEffect>,
}

#[derive(Default)]
struct SlideFeedback {
    touching: bool,
    anchor: [f32; 2],
    last_tick: Option<u64>,
}

impl SlideFeedback {
    /// Initial contact establishes a baseline; only actual right-pad movement emits a tick.
    fn update(&mut self, touch: Touch, tick: u64) -> bool {
        if !touch.down || !touch.x.is_finite() || !touch.y.is_finite() {
            self.touching = false;
            return false;
        }
        let position = [touch.x, touch.y];
        if !self.touching {
            self.touching = true;
            self.anchor = position;
            return false;
        }
        let dx = position[0] - self.anchor[0];
        let dy = position[1] - self.anchor[1];
        if dx * dx + dy * dy < SLIDE_HAPTIC_DISTANCE * SLIDE_HAPTIC_DISTANCE {
            return false;
        }
        self.anchor = position;
        if self.last_tick.is_some_and(|last| tick.saturating_sub(last) < SLIDE_HAPTIC_INTERVAL_TICKS) {
            return false;
        }
        self.last_tick = Some(tick);
        true
    }

    fn reset(&mut self) {
        self.touching = false;
        self.anchor = [0.0; 2];
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Output {
    pub pad: PadState,
    pub mouse_delta: [i32; 2],
    pub haptics: Haptics,
}

#[derive(Default)]
pub(super) struct Processor {
    left_touching: bool,
    left_origin: [f32; 2],
    left_direction: Option<u8>,
    left_clicking: bool,
    right_touching: bool,
    right_previous: [f32; 2],
    right_slide: SlideFeedback,
    tick: u64,
    mouse_fraction: [f32; 2],
    last_gyro_sample_ns: Option<u64>,
    last_accel_sample_ns: Option<u64>,
    accel_gravity: Option<[f32; 3]>,
    shake_until_tick: u64,
    shake_cooldown_until_tick: u64,
}

impl Processor {
    pub fn update(&mut self, input: Input, mut pad: PadState, settings: Settings) -> Output {
        self.tick = self.tick.wrapping_add(1);
        if !settings.enabled {
            return Output { pad, mouse_delta: [0; 2], haptics: Haptics::default() };
        }

        let mut gyro_paddle = false;
        for (down, action) in input.paddles.into_iter().zip(settings.paddles) {
            if !down {
                continue;
            }
            match action {
                PaddleAction::None => {}
                PaddleAction::Gyro => gyro_paddle = true,
                PaddleAction::Button(button) => pad.buttons |= button,
            }
        }
        if settings.shake_action != PaddleAction::None && self.update_shake(input) {
            match settings.shake_action {
                PaddleAction::None => {}
                PaddleAction::Gyro => gyro_paddle = true,
                PaddleAction::Button(button) => pad.buttons |= button,
            }
        }

        let mut haptics = Haptics::default();
        // Left-pad physical clicks remain tactile independently of camera movement.
        let left_haptics_allowed = settings.haptics_enabled && settings.left_haptics_enabled;
        if !settings.left_enabled {
            self.left_analog_reset();
            self.left_direction = None;
            self.left_clicking = false;
        } else {
            match settings.left_mode {
                LeftMode::Dpad => {
                    self.left_analog_reset();
                    let clicking = input.left.down && input.left_click;
                    if left_haptics_allowed {
                        if clicking && !self.left_clicking {
                            haptics.left = Some(HapticEffect::click(HAPTIC_CLICK_GAIN_DB));
                        } else if !clicking && self.left_clicking {
                            haptics.left = Some(HapticEffect::click(HAPTIC_RELEASE_GAIN_DB));
                        }
                    }
                    self.left_clicking = clicking;

                    if clicking {
                        if let Some(sector) = direction_sector(
                            input.left.x,
                            input.left.y,
                            settings.left_deadzone.min(0.35),
                            self.left_direction,
                        ) {
                            // Direction changes are input only; left-pad movement is silent.
                            self.left_direction = Some(sector);
                            pad.buttons |= direction_buttons(sector);
                        }
                    } else {
                        self.left_direction = None;
                    }
                }
                LeftMode::Analog => {
                    self.left_direction = None;
                    let clicking = input.left.down && input.left_click;
                    if left_haptics_allowed {
                        if clicking && !self.left_clicking {
                            haptics.left = Some(HapticEffect::click(HAPTIC_CLICK_GAIN_DB));
                        } else if !clicking && self.left_clicking {
                            haptics.left = Some(HapticEffect::click(HAPTIC_RELEASE_GAIN_DB));
                        }
                    }
                    self.left_clicking = clicking;
                    if input.left.down {
                        if !self.left_touching {
                            self.left_origin = [input.left.x, input.left.y];
                        }
                        self.left_touching = true;
                        let center = match settings.left_algorithm {
                            LeftAlgorithm::Hybrid => self.left_origin,
                            LeftAlgorithm::Absolute => [0.5, 0.5],
                        };
                        let stick = analog_stick(
                            [input.left.x - center[0], center[1] - input.left.y],
                            settings.left_sensitivity,
                            settings.left_deadzone,
                        );
                        // Keep the physical stick usable: the more deliberate input wins.
                        let physical = [pad.left_x, pad.left_y];
                        if length_sq(stick) >= length_sq(physical) {
                            pad.left_x = stick[0];
                            pad.left_y = stick[1];
                        }
                    } else {
                        self.left_analog_reset();
                    }
                }
            }
        }

        let mut mouse = [0.0; 2];
        if settings.right_enabled && input.right.down {
            if self.right_touching {
                let dx = (input.right.x - self.right_previous[0]).clamp(-TRACKPAD_MAX_STEP, TRACKPAD_MAX_STEP);
                let dy = (input.right.y - self.right_previous[1]).clamp(-TRACKPAD_MAX_STEP, TRACKPAD_MAX_STEP);
                mouse = [dx * settings.right_sensitivity, dy * settings.right_sensitivity];
            }
            self.right_touching = true;
            self.right_previous = [input.right.x, input.right.y];
            if settings.haptics_enabled
                && settings.right_haptics_enabled
                && self.right_slide.update(input.right, self.tick)
            {
                haptics.right = Some(HapticEffect::tick(HAPTIC_SUBTLE_GAIN_DB));
            }
        } else {
            self.right_touching = false;
            self.right_previous = [0.0; 2];
            self.right_slide.reset();
        }

        let gyro_active = settings.gyro_enabled
            && ((settings.gyro_on_right_pad && input.right.down)
                || (settings.gyro_on_right_stick && input.right_stick_touch)
                || (settings.gyro_on_left_stick && input.left_stick_touch)
                || (settings.gyro_on_left_grip && input.left_grip_touch)
                || (settings.gyro_on_right_grip && input.right_grip_touch)
                || gyro_paddle);
        let gyro = self.gyro_delta(input, gyro_active, settings);
        mouse[0] += gyro[0];
        mouse[1] += gyro[1];

        Output {
            pad,
            mouse_delta: self.quantize(mouse),
            haptics,
        }
    }

    fn left_analog_reset(&mut self) {
        self.left_touching = false;
        self.left_origin = [0.0; 2];
    }

    /// Detect a deliberate shake from high-pass acceleration. The gravity
    /// estimate follows slow orientation changes; a short cooldown prevents
    /// one physical shake from producing a burst of repeated button presses.
    fn update_shake(&mut self, input: Input) -> bool {
        if !input.accelerometer_valid
            || input.accelerometer_timestamp_ns == 0
            || input.accelerometer.iter().any(|value| !value.is_finite())
        {
            return self.tick <= self.shake_until_tick;
        }
        if self.last_accel_sample_ns.is_some_and(|last| input.accelerometer_timestamp_ns <= last) {
            return self.tick <= self.shake_until_tick;
        }

        let previous_timestamp = self.last_accel_sample_ns.replace(input.accelerometer_timestamp_ns);
        let sample = input.accelerometer;
        let Some(mut gravity) = self.accel_gravity else {
            self.accel_gravity = Some(sample);
            return false;
        };
        let dt = previous_timestamp
            .map(|last| (input.accelerometer_timestamp_ns - last) as f32 / 1_000_000_000.0)
            .unwrap_or(0.01)
            .clamp(0.001, 0.1);
        let alpha = dt / (0.5 + dt);
        for axis in 0..3 {
            gravity[axis] += (sample[axis] - gravity[axis]) * alpha;
        }
        self.accel_gravity = Some(gravity);

        let dynamic = [
            sample[0] - gravity[0],
            sample[1] - gravity[1],
            sample[2] - gravity[2],
        ];
        let magnitude = (dynamic[0] * dynamic[0] + dynamic[1] * dynamic[1] + dynamic[2] * dynamic[2]).sqrt();
        if magnitude >= 8.0 && self.tick >= self.shake_cooldown_until_tick {
            self.shake_until_tick = self.tick.saturating_add(80);
            self.shake_cooldown_until_tick = self.tick.saturating_add(400);
        }
        self.tick <= self.shake_until_tick
    }

    /// Explicitly forget the current sensor clock after SDL restarts the
    /// sensor stream. The next sample establishes a fresh baseline.
    pub fn reset_gyro_timestamp(&mut self) {
        self.last_gyro_sample_ns = None;
    }

    fn gyro_delta(&mut self, input: Input, active: bool, settings: Settings) -> [f32; 2] {
        if !active {
            self.reset_gyro_timestamp();
            return [0.0; 2];
        }
        if !input.gyro_valid
            || input.gyro.iter().any(|v| !v.is_finite())
        {
            // No new sensor event is not the same as a new (zero) sample.
            return [0.0; 2];
        }
        let Some(dt) = gyro_sample_interval(
            &mut self.last_gyro_sample_ns,
            input.gyro_timestamp_ns,
        ) else {
            return [0.0; 2];
        };

        // Sensor axes: SDL Triton maps yaw to Y and pitch to X. Convert the
        // integrated angle to the same relative-count units as the right pad.
        // Triton's positive yaw currently moves the camera in the opposite
        // direction from the right-pad convention. Correct the hardware axis
        // here; the user inversion option remains an additional toggle.
        let mut yaw = -deadzone(input.gyro[1], settings.gyro_deadzone);
        let mut pitch = deadzone(input.gyro[0], settings.gyro_deadzone);
        if settings.gyro_invert_x {
            yaw = -yaw;
        }
        if settings.gyro_invert_y {
            pitch = -pitch;
        }
        let scale = dt.as_secs_f32() * settings.gyro_sensitivity * MOUSE_COUNTS_PER_RADIAN;
        [yaw * scale, -pitch * scale]
    }

    fn quantize(&mut self, delta: [f32; 2]) -> [i32; 2] {
        std::array::from_fn(|axis| {
            let value = if delta[axis].is_finite() { delta[axis] } else { 0.0 };
            let accumulated = value + self.mouse_fraction[axis];
            let whole = accumulated.trunc();
            self.mouse_fraction[axis] = accumulated - whole;
            whole.clamp(i32::MIN as f32, i32::MAX as f32) as i32
        })
    }
}

/// Returns a usable interval between sensor samples. If the device or
/// SDL restarts its sensor clock, move the baseline to the regressed
/// timestamp immediately so subsequent samples can resume instead of being
/// ignored forever.
fn gyro_sample_interval(last: &mut Option<u64>, timestamp_ns: u64) -> Option<Duration> {
    if timestamp_ns == 0 {
        return None;
    }
    let previous = last.replace(timestamp_ns)?;
    if timestamp_ns <= previous {
        return None;
    }
    let interval = Duration::from_nanos(timestamp_ns - previous);
    (interval >= GYRO_MIN_SAMPLE && interval <= GYRO_MAX_GAP).then_some(interval)
}

fn length_sq(v: [f32; 2]) -> f32 {
    v[0] * v[0] + v[1] * v[1]
}

fn deadzone(value: f32, threshold: f32) -> f32 {
    if value.abs() <= threshold {
        0.0
    } else {
        value.signum() * (value.abs() - threshold)
    }
}

fn analog_stick(offset: [f32; 2], sensitivity: f32, deadzone: f32) -> [f32; 2] {
    let mut x = (offset[0] * 2.0 * sensitivity).clamp(-1.0, 1.0);
    let mut y = (offset[1] * 2.0 * sensitivity).clamp(-1.0, 1.0);
    let magnitude = (x * x + y * y).sqrt();
    if magnitude <= deadzone || magnitude == 0.0 {
        return [0.0; 2];
    }
    let normalized = [x / magnitude, y / magnitude];
    let scaled = ((magnitude.min(1.0) - deadzone) / (1.0 - deadzone)).clamp(0.0, 1.0);
    x = normalized[0] * scaled;
    y = normalized[1] * scaled;
    [x, y]
}

fn direction_sector(x: f32, y: f32, deadzone: f32, previous: Option<u8>) -> Option<u8> {
    let dx = x - 0.5;
    let dy = 0.5 - y;
    if !dx.is_finite() || !dy.is_finite() || dx * dx + dy * dy < deadzone * deadzone {
        return None;
    }
    let angle = dy.atan2(dx);
    let sector = ((angle / std::f32::consts::FRAC_PI_4).round() as i32).rem_euclid(8) as u8;
    let Some(previous) = previous else {
        return Some(sector);
    };
    let center = f32::from(previous) * std::f32::consts::FRAC_PI_4;
    let mut difference = (angle - center).abs();
    if difference > std::f32::consts::PI {
        difference = std::f32::consts::TAU - difference;
    }
    if difference <= std::f32::consts::FRAC_PI_8 + DIRECTION_HYSTERESIS {
        Some(previous)
    } else {
        Some(sector)
    }
}

fn direction_buttons(sector: u8) -> u32 {
    match sector % 8 {
        0 => RIGHT,
        1 => UP | RIGHT,
        2 => UP,
        3 => UP | LEFT,
        4 => LEFT,
        5 => DOWN | LEFT,
        6 => DOWN,
        _ => DOWN | RIGHT,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> Settings {
        Settings {
            enabled: true,
            left_enabled: true,
            left_mode: LeftMode::Dpad,
            left_algorithm: LeftAlgorithm::Hybrid,
            left_sensitivity: 1.0,
            left_deadzone: 0.10,
            right_enabled: true,
            right_sensitivity: 1400.0,
            haptics_enabled: true,
            haptic_intensity_percent: 50,
            left_haptics_enabled: true,
            right_haptics_enabled: true,
            gyro_enabled: true,
            gyro_sensitivity: 5.0,
            gyro_deadzone: 0.0,
            gyro_invert_x: false,
            gyro_invert_y: false,
            gyro_on_right_pad: true,
            gyro_on_right_stick: true,
            gyro_on_left_stick: false,
            gyro_on_left_grip: false,
            gyro_on_right_grip: false,
            shake_action: PaddleAction::None,
            grip_rumble_enabled: true,
            grip_rumble_intensity_percent: 100,
            haptic_report: HapticReportKind::Command,
            haptic_script_id: 3,
            paddles: [PaddleAction::None; 4],
        }
    }

    fn input_at(angle: f32, click: bool) -> Input {
        Input {
            left: Touch {
                down: true,
                x: 0.5 + angle.cos() * 0.4,
                y: 0.5 - angle.sin() * 0.4,
                },
            left_click: click,
            ..Default::default()
        }
    }

    #[test]
    fn grip_rumble_is_scaled_independently_and_can_be_disabled() {
        let mut s = settings();
        assert_eq!(s.grip_rumble_speeds(12_000, 30_000), (12_000, 30_000));
        s.grip_rumble_intensity_percent = 50;
        assert_eq!(s.grip_rumble_speeds(12_000, 30_000), (6_000, 15_000));
        s.grip_rumble_intensity_percent = 200;
        assert_eq!(s.grip_rumble_speeds(40_000, 40_000), (65_535, 65_535));
        s.grip_rumble_enabled = false;
        assert_eq!(s.grip_rumble_speeds(12_000, 30_000), (0, 0));
    }

    #[test]
    fn shake_action_uses_accelerometer_high_pass_and_cooldown() {
        let mut s = settings();
        s.shake_action = PaddleAction::Button(A);
        let mut processor = Processor::default();
        let baseline = Input { accelerometer: [0.0, 9.8, 0.0], accelerometer_valid: true, accelerometer_timestamp_ns: 1_000_000, ..Default::default() };
        assert_eq!(processor.update(baseline, PadState::default(), s).pad.buttons, 0);
        let shake = Input { accelerometer: [12.0, 9.8, 0.0], accelerometer_valid: true, accelerometer_timestamp_ns: 11_000_000, ..Default::default() };
        assert_eq!(processor.update(shake, PadState::default(), s).pad.buttons, A);
        let repeated = Input { accelerometer: [12.0, 9.8, 0.0], accelerometer_valid: true, accelerometer_timestamp_ns: 21_000_000, ..Default::default() };
        assert_eq!(processor.update(repeated, PadState::default(), s).pad.buttons, A);
    }

    #[test]
    fn left_grip_touch_can_gate_gyro_independently() {
        let mut s = settings();
        s.gyro_on_right_pad = false;
        s.gyro_on_right_stick = false;
        s.gyro_on_left_grip = true;
        let mut processor = Processor::default();
        let baseline = Input { left_grip_touch: true, gyro: [0.0, 1.0, 0.0], gyro_valid: true, gyro_timestamp_ns: 1_000_000, ..Default::default() };
        assert_eq!(processor.update(baseline, PadState::default(), s).mouse_delta, [0, 0]);
        let moved = Input { left_grip_touch: true, gyro: [0.0, 1.0, 0.0], gyro_valid: true, gyro_timestamp_ns: 11_000_000, ..Default::default() };
        assert_ne!(processor.update(moved, PadState::default(), s).mouse_delta[0], 0);
    }

    #[test]
    fn right_grip_touch_can_gate_gyro_independently() {
        let mut s = settings();
        s.gyro_on_right_pad = false;
        s.gyro_on_right_stick = false;
        s.gyro_on_right_grip = true;
        let mut processor = Processor::default();
        let baseline = Input { right_grip_touch: true, gyro: [0.0, 1.0, 0.0], gyro_valid: true, gyro_timestamp_ns: 1_000_000, ..Default::default() };
        assert_eq!(processor.update(baseline, PadState::default(), s).mouse_delta, [0, 0]);
        let moved = Input { right_grip_touch: true, gyro: [0.0, 1.0, 0.0], gyro_valid: true, gyro_timestamp_ns: 11_000_000, ..Default::default() };
        assert_ne!(processor.update(moved, PadState::default(), s).mouse_delta[0], 0);
    }

    #[test]
    fn left_touchpad_click_is_owned_only_when_mapper_and_left_pad_are_enabled() {
        let mut s = settings();
        assert!(s.left_touchpad_mapper_enabled());
        s.left_enabled = false;
        assert!(!s.left_touchpad_mapper_enabled());
        s.left_enabled = true;
        s.enabled = false;
        assert!(!s.left_touchpad_mapper_enabled());
    }

    #[test]
    fn haptics_are_disabled_by_default_and_can_be_enabled_explicitly() {
        assert!(!parse_bool(None, HAPTICS_ENABLED_BY_DEFAULT));
        assert!(!parse_bool(Some("0"), HAPTICS_ENABLED_BY_DEFAULT));
        assert!(!parse_bool(Some("false"), HAPTICS_ENABLED_BY_DEFAULT));
        assert!(parse_bool(Some("1"), HAPTICS_ENABLED_BY_DEFAULT));
        assert!(parse_bool(Some("true"), HAPTICS_ENABLED_BY_DEFAULT));
    }

    #[test]
    fn haptic_intensity_uses_plus_50_as_neutral_and_keeps_the_full_range() {
        let click = HapticEffect::click(HAPTIC_CLICK_GAIN_DB);
        assert_eq!(click.with_intensity(-10).gain_db, -22); // 0.4x baseline
        assert_eq!(click.with_intensity(40).gain_db, -15);
        assert_eq!(click.with_intensity(50).gain_db, -14); // neutral
        assert_eq!(click.with_intensity(60).gain_db, -13);
        assert_eq!(click.with_intensity(100).gain_db, -10); // 1.5x baseline
        assert_eq!(click.with_intensity(500).gain_db, -10); // clamped to +100
        let tick = HapticEffect::tick(HAPTIC_SUBTLE_GAIN_DB);
        assert_eq!(tick.with_intensity(50).gain_db, -3);
        assert_eq!(tick.with_intensity(100).gain_db, 1);
    }

    #[test]
    fn dpad_has_all_eight_sectors_and_diagonals() {
        let expected = [RIGHT, UP | RIGHT, UP, UP | LEFT, LEFT, DOWN | LEFT, DOWN, DOWN | RIGHT];
        for (sector, buttons) in expected.into_iter().enumerate() {
            let out = direction_sector(
                0.5 + (sector as f32 * std::f32::consts::FRAC_PI_4).cos() * 0.4,
                0.5 - (sector as f32 * std::f32::consts::FRAC_PI_4).sin() * 0.4,
                0.1,
                None,
            );
            assert_eq!(out.map(direction_buttons), Some(buttons));
        }
    }

    #[test]
    fn dpad_requires_touch_and_physical_click() {
        let mut processor = Processor::default();
        let s = settings();
        let out = processor.update(input_at(0.0, false), PadState::default(), s);
        assert_eq!(out.pad.buttons, 0);
        let mut no_touch = input_at(0.0, true);
        no_touch.left.down = false;
        let out = processor.update(no_touch, PadState::default(), s);
        assert_eq!(out.pad.buttons, 0);
    }

    #[test]
    fn held_dpad_direction_changes_without_sticking_old_direction() {
        let mut processor = Processor::default();
        let s = settings();
        let first = processor.update(input_at(0.0, true), PadState::default(), s);
        assert_eq!(first.pad.buttons, RIGHT);
        let second = processor.update(input_at(std::f32::consts::FRAC_PI_2, true), PadState::default(), s);
        assert_eq!(second.pad.buttons, UP);
        let released = processor.update(input_at(std::f32::consts::FRAC_PI_2, false), PadState::default(), s);
        assert_eq!(released.pad.buttons, 0);
    }

    #[test]
    fn dpad_hysteresis_keeps_small_boundary_motion_in_the_current_sector() {
        let right = direction_sector(0.5 + 0.4 * 0.99, 0.5 - 0.4 * 0.1, 0.1, None);
        let near_boundary = direction_sector(0.5 + 0.4 * 0.95, 0.5 - 0.4 * 0.31, 0.1, right);
        assert_eq!(right, Some(0));
        assert_eq!(near_boundary, Some(0));
    }

    #[test]
    fn hybrid_analog_stick_uses_touch_origin_and_returns_to_neutral() {
        let mut processor = Processor::default();
        let mut s = settings();
        s.left_mode = LeftMode::Analog;
        let mut input = Input { left: Touch { down: true, x: 0.25, y: 0.25 }, ..Default::default() };
        let first = processor.update(input, PadState::default(), s);
        assert_eq!([first.pad.left_x, first.pad.left_y], [0.0, 0.0]);
        // Move half a pad-width from the touch origin to reach full stick deflection.
        input.left.x = 0.75;
        input.left.y = 0.25;
        let moved = processor.update(input, PadState::default(), s);
        assert!(moved.pad.left_x > 0.9);
        let lifted = processor.update(Input::default(), PadState::default(), s);
        assert_eq!([lifted.pad.left_x, lifted.pad.left_y], [0.0, 0.0]);
    }

    #[test]
    fn analog_deadzone_and_diagonal_are_normalized() {
        assert_eq!(analog_stick([0.01, 0.01], 1.0, 0.15), [0.0, 0.0]);
        let diagonal = analog_stick([0.5, 0.5], 2.0, 0.0);
        assert!((length_sq(diagonal) - 1.0).abs() < 0.0001);
    }

    #[test]
    fn relative_right_pad_starts_without_jump_and_stops_on_lift() {
        let mut processor = Processor::default();
        let s = settings();
        let mut input = Input { right: Touch { down: true, x: 0.5, y: 0.5 }, ..Default::default() };
        assert_eq!(processor.update(input, PadState::default(), s).mouse_delta, [0, 0]);
        input.right.x = 0.6;
        let moved = processor.update(input, PadState::default(), s);
        assert_eq!(moved.mouse_delta[0], 140);
        let lifted = processor.update(Input::default(), PadState::default(), s);
        assert_eq!(lifted.mouse_delta, [0, 0]);
    }

    #[test]
    fn generated_haptic_gains_fit_triton_command_range() {
        for gain in [HAPTIC_CLICK_GAIN_DB, HAPTIC_RELEASE_GAIN_DB, HAPTIC_SUBTLE_GAIN_DB] {
            assert!((-23i8..=24).contains(&gain), "out-of-range haptic gain: {gain} dB");
        }
    }

    #[test]
    fn left_pad_haptics_are_click_and_release_only_even_during_camera_control() {
        let mut processor = Processor::default();
        let mut input = Input {
            left: Touch { down: true, x: 0.9, y: 0.5 },
            right: Touch { down: true, x: 0.5, y: 0.5 },
            ..Default::default()
        };
        let touched = processor.update(input, PadState::default(), settings());
        assert_eq!(touched.haptics, Haptics::default());

        input.left_click = true;
        let pressed = processor.update(input, PadState::default(), settings());
        assert_eq!(pressed.haptics.left, Some(HapticEffect::click(HAPTIC_CLICK_GAIN_DB)));
        assert_eq!(pressed.haptics.right, None);

        input.left.x = 0.5;
        input.left.y = 0.1;
        input.right.x += 0.02;
        let moved = processor.update(input, PadState::default(), settings());
        assert_ne!(moved.mouse_delta, [0, 0]);
        assert_eq!(moved.haptics.left, None, "left-pad sector movement is silent");
        assert_eq!(moved.haptics.right, Some(HapticEffect::tick(HAPTIC_SUBTLE_GAIN_DB)));

        input.left_click = false;
        let released = processor.update(input, PadState::default(), settings());
        assert_eq!(released.haptics.left, Some(HapticEffect::click(HAPTIC_RELEASE_GAIN_DB)));
    }

    #[test]
    fn right_camera_slide_emits_rate_limited_haptics_only_on_right() {
        let mut processor = Processor::default();
        let mut input = Input {
            left: Touch { down: true, x: 0.5, y: 0.5 },
            right: Touch { down: true, x: 0.5, y: 0.5 },
            ..Default::default()
        };
        let touched = processor.update(input, PadState::default(), settings());
        assert_eq!(touched.haptics, Haptics::default());

        input.left.x += 0.02;
        input.right.x += 0.02;
        let moved = processor.update(input, PadState::default(), settings());
        assert_eq!(moved.haptics.left, None);
        assert_eq!(moved.haptics.right, Some(HapticEffect::tick(HAPTIC_SUBTLE_GAIN_DB)));

        input.right.x += 0.02;
        let throttled = processor.update(input, PadState::default(), settings());
        assert_eq!(throttled.haptics.right, None);
        for _ in 0..SLIDE_HAPTIC_INTERVAL_TICKS {
            assert_eq!(processor.update(input, PadState::default(), settings()).haptics.right, None);
        }
        input.right.x += 0.02;
        assert_eq!(
            processor.update(input, PadState::default(), settings()).haptics.right,
            Some(HapticEffect::tick(HAPTIC_SUBTLE_GAIN_DB))
        );
    }

    #[test]
    fn analog_left_pad_click_has_press_and_release_haptics_without_sliding() {
        let mut processor = Processor::default();
        let mut s = settings();
        s.left_mode = LeftMode::Analog;
        let mut input = Input {
            left: Touch { down: true, x: 0.5, y: 0.5 },
            ..Default::default()
        };
        let touched = processor.update(input, PadState::default(), s);
        assert_eq!(touched.haptics.left, None);

        input.left_click = true;
        let pressed = processor.update(input, PadState::default(), s);
        assert_eq!(pressed.haptics.left, Some(HapticEffect::click(HAPTIC_CLICK_GAIN_DB)));

        input.left_click = false;
        let released = processor.update(input, PadState::default(), s);
        assert_eq!(released.haptics.left, Some(HapticEffect::click(HAPTIC_RELEASE_GAIN_DB)));
    }

    #[test]
    fn left_haptics_can_be_disabled_globally_or_individually() {
        let mut processor = Processor::default();
        let mut s = settings();
        s.left_haptics_enabled = false;
        let pressed = processor.update(input_at(0.0, true), PadState::default(), s);
        assert_eq!(pressed.haptics, Haptics::default());

        s.left_haptics_enabled = true;
        s.haptics_enabled = false;
        let still_disabled = processor.update(input_at(0.0, true), PadState::default(), s);
        assert_eq!(still_disabled.haptics, Haptics::default());
    }

    #[test]
    fn gyro_timestamp_regression_rebases_and_stream_resumes() {
        let mut last = None;
        assert_eq!(gyro_sample_interval(&mut last, 50_000_000), None);
        assert_eq!(
            gyro_sample_interval(&mut last, 60_000_000),
            Some(Duration::from_millis(10))
        );

        // A sensor clock reset must establish a new baseline, not pin the
        // processor forever to the larger pre-reset timestamp.
        assert_eq!(gyro_sample_interval(&mut last, 2_000_000), None);
        assert_eq!(last, Some(2_000_000));
        assert_eq!(
            gyro_sample_interval(&mut last, 12_000_000),
            Some(Duration::from_millis(10))
        );
    }

    #[test]
    fn duplicate_or_zero_gyro_timestamps_never_produce_a_delta() {
        let mut last = None;
        assert_eq!(gyro_sample_interval(&mut last, 10_000_000), None);
        assert_eq!(gyro_sample_interval(&mut last, 10_000_000), None);
        assert_eq!(last, Some(10_000_000));
        assert_eq!(gyro_sample_interval(&mut last, 0), None);
        assert_eq!(last, Some(10_000_000));
        assert_eq!(
            gyro_sample_interval(&mut last, 20_000_000),
            Some(Duration::from_millis(10))
        );
    }

    #[test]
    fn gyro_horizontal_axis_matches_right_pad_direction_and_can_be_inverted() {
        let mut processor = Processor::default();
        let mut s = settings();
        s.gyro_on_right_pad = false;
        s.gyro_on_right_stick = true;
        let mut input = Input {
            right_stick_touch: true,
            gyro: [0.0, 1.0, 0.0],
            gyro_valid: true,
            gyro_timestamp_ns: 1_000_000,
            ..Default::default()
        };
        // First fresh sample establishes the timestamp baseline.
        assert_eq!(processor.update(input, PadState::default(), s).mouse_delta, [0, 0]);
        input.gyro_timestamp_ns = 5_000_000;
        let normal = processor.update(input, PadState::default(), s).mouse_delta;
        assert!(normal[0] < 0, "positive Triton yaw must move opposite to the previous inverted mapping");

        let mut inverted = Processor::default();
        s.gyro_invert_x = true;
        input.gyro_timestamp_ns = 1_000_000;
        inverted.update(input, PadState::default(), s);
        input.gyro_timestamp_ns = 5_000_000;
        let reversed = inverted.update(input, PadState::default(), s).mouse_delta;
        assert!(reversed[0] > 0);
        assert_eq!(normal[1], 0);
        assert_eq!(reversed[1], 0);
    }

    #[test]
    fn gyro_requires_a_gate_and_reactivation_has_no_delta_jump() {
        let mut processor = Processor::default();
        let mut s = settings();
        s.gyro_on_right_pad = false;
        s.gyro_on_right_stick = true;
        let mut input = Input {
            gyro: [0.5, 1.0, 0.0],
            gyro_valid: true,
            gyro_timestamp_ns: 1_000_000,
            ..Default::default()
        };
        let inactive = processor.update(input, PadState::default(), s);
        assert_eq!(inactive.mouse_delta, [0, 0]);
        input.right_stick_touch = true;
        input.gyro_timestamp_ns = 5_000_000;
        let activated = processor.update(input, PadState::default(), s);
        assert_eq!(activated.mouse_delta, [0, 0]);
        input.gyro_timestamp_ns = 9_000_000;
        let moved = processor.update(input, PadState::default(), s);
        assert!(moved.mouse_delta[0] < 0, "positive Triton yaw follows the corrected negative camera direction");
        let repeated = processor.update(input, PadState::default(), s);
        assert_eq!(repeated.mouse_delta, [0, 0]);
        input.right_stick_touch = false;
        let released = processor.update(input, PadState::default(), s);
        assert_eq!(released.mouse_delta, [0, 0]);
    }

    #[test]
    fn gyro_activates_on_any_enabled_gate_and_continues_when_one_releases() {
        let mut processor = Processor::default();
        let mut s = settings();
        s.gyro_on_right_pad = true;
        s.gyro_on_right_stick = false;
        s.paddles[0] = PaddleAction::Gyro;
        let mut input = Input {
            right: Touch { down: true, x: 0.5, y: 0.5 },
            gyro: [0.5, 1.0, 0.0],
            gyro_valid: true,
            gyro_timestamp_ns: 1_000_000,
            paddles: [false, false, false, false],
            ..Default::default()
        };
        let first = processor.update(input, PadState::default(), s);
        assert_eq!(first.mouse_delta, [0, 0]);
        input.right.down = false;
        input.paddles[0] = true;
        input.gyro_timestamp_ns = 5_000_000;
        let second = processor.update(input, PadState::default(), s);
        assert!(second.mouse_delta[0] < 0, "positive Triton yaw follows the corrected negative camera direction");
    }

    #[test]
    fn gyro_paddles_are_or_gates_and_paddles_can_map_buttons() {
        let mut processor = Processor::default();
        let mut s = settings();
        s.gyro_on_right_pad = false;
        s.gyro_on_right_stick = false;
        s.paddles[0] = PaddleAction::Gyro;
        s.paddles[1] = PaddleAction::Button(A);
        let mut input = Input {
            paddles: [true, true, false, false],
            gyro: [0.5, 1.0, 0.0],
            gyro_valid: true,
            gyro_timestamp_ns: 1_000_000,
            ..Default::default()
        };
        let first = processor.update(input, PadState::default(), s);
        assert_eq!(first.pad.buttons & A, A);
        assert_eq!(first.mouse_delta, [0, 0]);
        input.gyro_timestamp_ns = 5_000_000;
        let next = processor.update(input, PadState::default(), s);
        assert!(next.mouse_delta[0] < 0, "positive Triton yaw follows the corrected negative camera direction");
    }

    #[test]
    fn disabled_left_pad_does_not_disable_right_pad() {
        let mut processor = Processor::default();
        let mut s = settings();
        s.left_enabled = false;
        let mut input = Input {
            left: Touch { down: true, x: 0.9, y: 0.5 },
            left_click: true,
            right: Touch { down: true, x: 0.5, y: 0.5 },
            ..Default::default()
        };
        let first = processor.update(input, PadState::default(), s);
        assert_eq!(first.pad.buttons, 0);
        assert_eq!(first.mouse_delta, [0, 0]);
        input.right.x = 0.6;
        let moved = processor.update(input, PadState::default(), s);
        assert_eq!(moved.mouse_delta[0], 140);
    }

    #[test]
    fn only_supported_steam_triton_vid_pid_pairs_are_selected() {
        for product in [0x1302, 0x1304, 0x1305] {
            assert!(is_device(0x28DE, product));
        }
        assert!(!is_device(0x28DE, 0x1303)); // Bluetooth is outside the USB/Puck first stage.
        assert!(!is_device(0x054C, 0x1302));
        assert!(!is_device(0x28DE, 0x1205));
    }

    #[test]
    fn disabled_controller_does_not_change_existing_pad_state() {
        let mut processor = Processor::default();
        let mut s = settings();
        s.enabled = false;
        let base = PadState { buttons: A, left_x: 0.25, ..Default::default() };
        let out = processor.update(Input::default(), base, s);
        assert_eq!(out.pad, base);
        assert_eq!(out.mouse_delta, [0, 0]);
    }
}
