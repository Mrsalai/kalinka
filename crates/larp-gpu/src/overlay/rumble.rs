//! The controller rumble meter, on the output's right side, halfway down
//! ([`super::show_rumble`]): the title's low (left / large) and high
//! (right / small) motor requests as two meters with live percentages, a
//! recent-peak tick and a short history graph.
//!
//! Fed directly from `larp_hle::modules::gameinput::set_rumble`, before the
//! host filters or routes the request, so it shows requests even with no
//! controller connected or when a pad is driven directly over HID. Controlled
//! from the launcher or `LARP_RUMBLE_METER=off|on|auto` and by the F10
//! `rumble_meter` setting: On keeps it visible, Auto shows it while the title
//! is rumbling (with an `auto` status hint in the title row), and Off hides
//! it. Its place is shifted by the F10 `rumble_meter_x` and `rumble_meter_y`
//! settings as percentages of the screen (`overlay::ask_rumble_x` /
//! `ask_rumble_y`).

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use std::collections::VecDeque;

use super::{Band, Panel, Row, Span, Tone};

/// The panel's width in characters.
const COLUMNS: u16 = 28;
/// The graph has a bar for each three pixels of it before scaling.
const HISTORY: usize = COLUMNS as usize * super::CELL_W as usize / 3;
/// How often the history gets a sample (about 2.2 seconds of history).
const SAMPLE_EVERY: Duration = Duration::from_millis(20);
/// How often the panel is rebuilt while shown.
const REFRESH: Duration = Duration::from_millis(50);
/// Auto mode hides the panel after this long without a rumble request.
const QUIET: Duration = Duration::from_millis(1200);

const LOW_COLOR: [u8; 3] = [64, 198, 255];
const HIGH_COLOR: [u8; 3] = [255, 150, 64];

/// Latest title request: low and high motor speeds (u16) and both trigger
/// levels (u16), packed low in the least significant 16 bits.
static LEVELS: AtomicU64 = AtomicU64::new(0);
/// Meter mode: Off (hidden), On (always visible), Auto (visible while the
/// title is rumbling, plus a short status hold after switching to Auto).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Off = 0,
    On = 1,
    Auto = 2,
}

impl Mode {
    /// The mode for the `rumble_meter` setting's value (`larp_game` settings:
    /// off 0, on 1, auto 2).
    pub fn from_setting(value: f64) -> Mode {
        match value {
            0.0 => Mode::Off,
            1.0 => Mode::On,
            _ => Mode::Auto,
        }
    }
}

/// The current mode, or 3 when unread (load the start mode from the environment).
static MODE: AtomicU8 = AtomicU8::new(3);
const UNREAD: u8 = 3;
/// Whether the meter's panel is currently shown.
static SHOWN: AtomicBool = AtomicBool::new(false);
static START: OnceLock<Mode> = OnceLock::new();
static STATE: Mutex<Option<State>> = Mutex::new(None);

/// Notes the newest rumble levels from the title. `low` and `high` are the
/// 16-bit motor speeds, the triggers 0.0..=1.0.
pub fn report(low: u16, high: u16, left_trigger: f32, right_trigger: f32) {
    let trigger = |v: f32| {
        if v.is_nan() {
            0
        } else {
            (v.clamp(0.0, 1.0) * f32::from(u16::MAX)) as u16
        }
    };
    let packed = u64::from(low)
        | (u64::from(high) << 16)
        | (u64::from(trigger(left_trigger)) << 32)
        | (u64::from(trigger(right_trigger)) << 48);
    LEVELS.store(packed, Ordering::Relaxed);
}

fn parse_mode(value: &str) -> Mode {
    match value.trim().to_ascii_lowercase().as_str() {
        "" | "0" | "off" | "false" | "no" => Mode::Off,
        "auto" | "activity" => Mode::Auto,
        "1" | "on" | "true" | "yes" | "always" => Mode::On,
        other => {
            tracing::warn!(value = other, "rumble meter: unknown LARP_RUMBLE_METER value, off");
            Mode::Off
        }
    }
}

fn start_mode() -> Mode {
    *START.get_or_init(|| parse_mode(&std::env::var("LARP_RUMBLE_METER").unwrap_or_default()))
}

/// Sets `rumble_meter`: a choice takes effect on the next frame, and `None`
/// (the setting's default) follows `LARP_RUMBLE_METER` again, the launcher's
/// value at the start.
pub fn set_mode(mode: Option<Mode>) {
    MODE.store(mode.map_or(UNREAD, |m| m as u8), Ordering::Release);
}

/// `rumble_meter` as it stands (the launch variable until chosen).
pub fn mode() -> Mode {
    match MODE.load(Ordering::Acquire) {
        0 => Mode::Off,
        1 => Mode::On,
        2 => Mode::Auto,
        _ => {
            let start = start_mode() as u8;
            let _ = MODE.compare_exchange(UNREAD, start, Ordering::AcqRel, Ordering::Acquire);
            match MODE.load(Ordering::Acquire) {
                1 => Mode::On,
                2 => Mode::Auto,
                _ => Mode::Off,
            }
        }
    }
}

struct State {
    last: Option<Instant>,
    disp: [f32; 2],
    peak: [f32; 2],
    peak_at: [Option<Instant>; 2],
    /// Combined motor strength history (low, high), oldest first.
    hist: VecDeque<[f32; 2]>,
    next_sample: Option<Instant>,
    refreshed: Option<Instant>,
    last_active: Option<Instant>,
    last_panel: Option<Panel>,
    visible: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            last: None,
            disp: [0.0; 2],
            peak: [0.0; 2],
            peak_at: [None; 2],
            hist: VecDeque::with_capacity(HISTORY + 1),
            next_sample: None,
            refreshed: None,
            last_active: None,
            last_panel: None,
            visible: false,
        }
    }
}

impl State {
    /// Advances smoothing, peaks and history from the newest target levels.
    fn advance(&mut self, now: Instant, raw: [f32; 2], dt: f32) {
        for i in 0..2 {
            let target = raw[i];
            let tau = if target > self.disp[i] { 0.025 } else { 0.09 };
            let response = 1.0 - (-dt / tau).exp();
            self.disp[i] += (target - self.disp[i]) * response;
            if self.disp[i] < 0.004 {
                self.disp[i] = 0.0;
            }
            if self.disp[i] >= self.peak[i] {
                self.peak[i] = self.disp[i];
                self.peak_at[i] = Some(now);
            } else if self.peak_at[i]
                .is_some_and(|at| now.saturating_duration_since(at) > Duration::from_millis(900))
            {
                self.peak[i] = (self.peak[i] - 2.0 * dt).max(self.disp[i]);
            }
        }
        let level = self.disp[0].max(self.disp[1]);
        if level > 0.02 || raw[0] > 0.02 || raw[1] > 0.02 {
            self.last_active = Some(now);
        }
        if self.next_sample.is_none_or(|at| now >= at) {
            self.next_sample = Some(now + SAMPLE_EVERY);
            self.hist.push_back([self.disp[0], self.disp[1]]);
            if self.hist.len() > HISTORY {
                self.hist.pop_front();
            }
        }
    }

    fn panel(&self, mode: Mode) -> Panel {
        let mut rows = Vec::with_capacity(6);
        rows.push(Row {
            band: Band::Title,
            spans: vec![
                span(0, "RUMBLE", Tone::Heading),
                right(
                    match mode {
                        Mode::Auto => "auto",
                        Mode::On | Mode::Off => "on",
                    },
                    Tone::Dim,
                ),
            ],
        });
        for (name, color, value, peak) in [
            ("LOW", LOW_COLOR, self.disp[0], self.peak[0]),
            ("HIGH", HIGH_COLOR, self.disp[1], self.peak[1]),
        ] {
            let percent = format!("{:>3}%", (value * 100.0).round() as i32);
            rows.push(Row {
                band: Band::Plain,
                spans: vec![span(0, name, Tone::Rgb(color)), right(percent, Tone::Text)],
            });
            let scale = |v: f32| (v.clamp(0.0, 1.0) * f32::from(u16::MAX)).round() as u16;
            let parts = if value > 0.004 { vec![(scale(value), color)] } else { Vec::new() };
            let mark = (peak > 0.01).then(|| scale(peak));
            rows.push(Row {
                band: Band::Meter { parts, mark, thick: 6 },
                spans: Vec::new(),
            });
        }
        let bars = self
            .hist
            .iter()
            .map(|&[low, high]| {
                let (value, tone) = if low >= high {
                    (low, Tone::Rgb(LOW_COLOR))
                } else {
                    (high, Tone::Rgb(HIGH_COLOR))
                };
                ((value.clamp(0.0, 1.0) * 255.0).round() as u8, tone)
            })
            .collect();
        rows.push(Row { band: Band::Bars(bars), spans: Vec::new() });
        Panel { columns: COLUMNS, rows }
    }
}

fn span(column: u16, text: impl Into<String>, tone: Tone) -> Span {
    Span { column, text: text.into(), tone }
}

fn right(text: impl Into<String>, tone: Tone) -> Span {
    let text = text.into();
    span(COLUMNS.saturating_sub(text.chars().count() as u16), text, tone)
}

/// One of the title's frames reached the host's present. Hidden, this is a
/// flag check and an atomic read; shown, it advances the meters and rebuilds
/// the panel at [`REFRESH`].
pub(crate) fn frame() {
    let current = mode();
    if current == Mode::Off {
        if SHOWN.swap(false, Ordering::AcqRel) {
            super::hide_rumble();
        }
        return;
    }
    let now = Instant::now();
    let mut held = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let state = held.get_or_insert_with(State::default);
    let dt = state
        .last
        .map(|last| now.saturating_duration_since(last).as_secs_f32().min(0.1))
        .unwrap_or(1.0 / 60.0);
    state.last = Some(now);

    let packed = LEVELS.load(Ordering::Relaxed);
    let low = (packed & 0xffff) as u16;
    let high = ((packed >> 16) & 0xffff) as u16;
    let raw = [f32::from(low) / 65535.0, f32::from(high) / 65535.0];
    state.advance(now, raw, dt);

    let active = state
        .last_active
        .is_some_and(|at| now.saturating_duration_since(at) < QUIET);
    let want_visible = match current {
        Mode::On => true,
        Mode::Auto => active,
        Mode::Off => false,
    };
    if !want_visible {
        if SHOWN.swap(false, Ordering::AcqRel) {
            super::hide_rumble();
        }
        state.visible = false;
        return;
    }
    if !state.visible {
        let panel = state.panel(current);
        super::show_rumble(panel.clone());
        state.last_panel = Some(panel);
        state.refreshed = Some(now);
        state.visible = true;
        SHOWN.store(true, Ordering::Release);
        return;
    }
    if state
        .refreshed
        .is_some_and(|at| now.saturating_duration_since(at) < REFRESH)
    {
        return;
    }
    state.refreshed = Some(now);
    let panel = state.panel(current);
    if state.last_panel.as_ref() != Some(&panel) {
        super::show_rumble(panel.clone());
        state.last_panel = Some(panel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_values_parse_to_off_on_or_auto() {
        assert_eq!(parse_mode(""), Mode::Off);
        assert_eq!(parse_mode("off"), Mode::Off);
        assert_eq!(parse_mode("1"), Mode::On);
        assert_eq!(parse_mode("on"), Mode::On);
        assert_eq!(parse_mode("auto"), Mode::Auto);
        assert_eq!(parse_mode("bogus"), Mode::Off);
    }

    #[test]
    fn meter_smooths_peaks_and_history() {
        let mut state = State::default();
        let start = Instant::now();
        for i in 0..20 {
            let now = start + Duration::from_millis(i * 20);
            state.advance(now, [1.0, 0.0], 0.02);
        }
        assert!(state.disp[0] > 0.9, "low should have risen: {}", state.disp[0]);
        assert!(state.disp[1] < 0.05, "high should stay low: {}", state.disp[1]);
        assert!(state.peak[0] >= state.disp[0]);
        assert!(!state.hist.is_empty() && state.hist.len() <= HISTORY);
        let loud = state.disp[0];
        for i in 20..80 {
            let now = start + Duration::from_millis(i * 20);
            state.advance(now, [0.0, 0.0], 0.02);
        }
        assert!(state.disp[0] < 0.05, "low should have fallen: {}", state.disp[0]);
        assert!(state.peak[0] > state.disp[0], "peak should linger above the bar");
        assert!(loud > state.disp[0]);
    }

    #[test]
    fn panel_has_both_meters_and_history() {
        let mut state = State::default();
        let start = Instant::now();
        for i in 0..10 {
            state.advance(start + Duration::from_millis(i * 20), [0.5, 0.25], 0.02);
        }
        let panel = state.panel(Mode::On);
        assert_eq!(panel.columns, COLUMNS);
        assert_eq!(panel.rows[0].band, Band::Title);
        assert!(panel.rows.iter().any(|r| matches!(r.band, Band::Meter { .. })));
        assert!(panel.rows.iter().any(|r| matches!(r.band, Band::Bars(_))));
        let text: Vec<String> = panel
            .rows
            .iter()
            .flat_map(|r| r.spans.iter().map(|s| s.text.clone()))
            .collect();
        assert!(text.iter().any(|t| t == "RUMBLE"));
        assert!(text.iter().any(|t| t == "LOW"));
        assert!(text.iter().any(|t| t == "HIGH"));
        assert!(text.iter().any(|t| t == "on"));
        let auto = state.panel(Mode::Auto);
        let auto_text: Vec<String> = auto
            .rows
            .iter()
            .flat_map(|r| r.spans.iter().map(|s| s.text.clone()))
            .collect();
        assert!(auto_text.iter().any(|t| t == "auto"));
    }
}
