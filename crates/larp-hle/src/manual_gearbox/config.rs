use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, PoisonError};

use super::pad;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Sequential,
    HPattern,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Binding {
    ShiftUp,
    ShiftDown,
    Clutch,
    Gear(u8),
    Reverse,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Input {
    Unbound,
    Pad(u32),
    Key(u8),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub enabled: bool,
    pub start_manual: bool,
    pub stop_and_go: bool,
    pub neutral_behavior: bool,
    pub gauge_enabled: bool,
    pub gauge_mph: bool,
    pub mode: Mode,
    pub ps_deadzone: f32,
    pub wheel_anti_deadzone: f32,
    pub wheel_curve: f32,
    bindings: [Input; 10],
}

impl Default for Settings {
    fn default() -> Self {
        let mut bindings = [Input::Unbound; 10];
        bindings[0] = Input::Pad(pad::B);
        bindings[1] = Input::Pad(pad::X);
        // Unbound by default so it does not conflict with LB in-game.
        bindings[2] = Input::Unbound;
        Self {
            enabled: false,
            start_manual: false,
            stop_and_go: false,
            neutral_behavior: false,
            gauge_enabled: true,
            gauge_mph: false,
            mode: Mode::Sequential,
            ps_deadzone: 0.15,
            wheel_anti_deadzone: 0.08,
            wheel_curve: 0.58,
            bindings,
        }
    }
}

impl Settings {
    pub fn binding(self, binding: Binding) -> Input {
        self.bindings[index(binding)]
    }

    pub fn set_binding(&mut self, binding: Binding, input: Input) {
        self.bindings[index(binding)] = input;
    }

    pub fn validate(self) -> io::Result<()> {
        for input in self.bindings {
            match input {
                Input::Unbound => {}
                Input::Pad(bit) if valid_pad(bit) => {}
                Input::Key(vk) if !matches!(vk, 0 | 0x1b | 0x79) => {}
                _ => return Err(io::Error::other("invalid manual gearbox binding")),
            }
        }
        let mut assigned = Vec::new();
        for input in self.bindings {
            if input != Input::Unbound {
                if assigned.contains(&input) {
                    return Err(io::Error::other(
                        "manual gearbox bindings must be unique",
                    ));
                }
                assigned.push(input);
            }
        }
        Ok(())
    }
}

fn index(binding: Binding) -> usize {
    match binding {
        Binding::ShiftUp => 0,
        Binding::ShiftDown => 1,
        Binding::Clutch => 2,
        Binding::Gear(gear @ 1..=6) => 2 + gear as usize,
        Binding::Gear(_) => unreachable!("H-pattern gear bindings are numbered 1 through 6"),
        Binding::Reverse => 9,
    }
}

fn valid_pad(bit: u32) -> bool {
    matches!(
        bit,
        pad::A
            | pad::B
            | pad::X
            | pad::Y
            | pad::UP
            | pad::DOWN
            | pad::LEFT
            | pad::RIGHT
            | pad::LB
            | pad::RB
            | pad::LS
            | pad::RS
            | pad::VIEW
    )
}

struct Store {
    path: Option<PathBuf>,
    settings: Settings,
}

static STORE: LazyLock<Mutex<Store>> = LazyLock::new(|| {
    Mutex::new(Store {
        path: None,
        settings: Settings::default(),
    })
});
static NEXT: AtomicU64 = AtomicU64::new(0);

fn lock() -> std::sync::MutexGuard<'static, Store> {
    STORE.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn current() -> Settings {
    lock().settings
}

pub fn load(path: PathBuf) {
    let mut settings = Settings::default();
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            for (line_no, line) in text.lines().enumerate() {
                let line = line.trim();
                if line.is_empty() || line.starts_with([';', '#', '[']) {
                    continue;
                }
                let Some((key, value)) = line.split_once('=') else {
                    tracing::warn!(path = %path.display(), line = line_no + 1, "manual gearbox settings: invalid line");
                    continue;
                };
                let key = key.trim();
                let value = value.trim();
                let parsed = match key {
                    "enabled" => parse_bool(value).map(|v| settings.enabled = v),
                    "start_manual" => parse_bool(value).map(|v| settings.start_manual = v),
                    "stop_and_go" => parse_bool(value).map(|v| settings.stop_and_go = v),
                    "neutral_behavior" => parse_bool(value).map(|v| settings.neutral_behavior = v),
                    "gauge_enabled" => parse_bool(value).map(|v| settings.gauge_enabled = v),
                    "gauge_mph" => parse_bool(value).map(|v| settings.gauge_mph = v),
                    "mode" => match value {
                        "sequential" => Some(settings.mode = Mode::Sequential),
                        "h-pattern" => Some(settings.mode = Mode::HPattern),
                        _ => None,
                    },
                    "ps_deadzone" => value
                        .parse::<f32>()
                        .ok()
                        .filter(|v| v.is_finite())
                        .map(|v| settings.ps_deadzone = v.clamp(0.0, 0.50)),
                    "wheel_anti_deadzone" => value
                        .parse::<f32>()
                        .ok()
                        .filter(|v| v.is_finite())
                        .map(|v| settings.wheel_anti_deadzone = v.clamp(0.0, 0.40)),
                    "wheel_curve" => value
                        .parse::<f32>()
                        .ok()
                        .filter(|v| v.is_finite())
                        .map(|v| settings.wheel_curve = v.clamp(0.25, 2.50)),
                    "shift_up" => {
                        parse_input(value).map(|v| settings.set_binding(Binding::ShiftUp, v))
                    }
                    "shift_down" => {
                        parse_input(value).map(|v| settings.set_binding(Binding::ShiftDown, v))
                    }
                    "clutch" => {
                        parse_input(value).map(|v| settings.set_binding(Binding::Clutch, v))
                    }
                    "gear_1" => {
                        parse_input(value).map(|v| settings.set_binding(Binding::Gear(1), v))
                    }
                    "gear_2" => {
                        parse_input(value).map(|v| settings.set_binding(Binding::Gear(2), v))
                    }
                    "gear_3" => {
                        parse_input(value).map(|v| settings.set_binding(Binding::Gear(3), v))
                    }
                    "gear_4" => {
                        parse_input(value).map(|v| settings.set_binding(Binding::Gear(4), v))
                    }
                    "gear_5" => {
                        parse_input(value).map(|v| settings.set_binding(Binding::Gear(5), v))
                    }
                    "gear_6" => {
                        parse_input(value).map(|v| settings.set_binding(Binding::Gear(6), v))
                    }
                    "reverse" => {
                        parse_input(value).map(|v| settings.set_binding(Binding::Reverse, v))
                    }
                    _ => {
                        tracing::warn!(path = %path.display(), line = line_no + 1, key, "manual gearbox settings: unknown key");
                        continue;
                    }
                };
                if parsed.is_none() {
                    tracing::warn!(path = %path.display(), line = line_no + 1, key, value, "manual gearbox settings: invalid value");
                }
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %e, "manual gearbox settings: could not read")
        }
    }
    if let Ok(value) = std::env::var("VICTORY_MANUAL_KEYS") {
        let mut keys = value.split(',').map(pad::named);
        match (keys.next().flatten(), keys.next().flatten()) {
            (Some(up), Some(down)) if up != down => {
                settings.set_binding(Binding::ShiftUp, Input::Pad(up));
                settings.set_binding(Binding::ShiftDown, Input::Pad(down));
            }
            _ => {
                tracing::warn!(keys = %value, "VICTORY_MANUAL_KEYS: expected two different pad buttons")
            }
        }
    }
    if let Ok(value) = std::env::var("VICTORY_MANUAL_CLUTCH") {
        let clutch = if matches!(value.trim(), "0" | "off" | "none") {
            Some(Input::Unbound)
        } else {
            pad::named(&value).map(Input::Pad)
        };
        if let Some(clutch) = clutch {
            settings.set_binding(Binding::Clutch, clutch);
        } else {
            tracing::warn!(clutch = %value, "VICTORY_MANUAL_CLUTCH: invalid pad button");
        }
    }
    if let Err(e) = settings.validate() {
        tracing::warn!(path = %path.display(), error = %e, "manual gearbox settings: invalid bindings after environment overrides; defaults used");
        settings = Settings::default();
    }
    let mut store = lock();
    store.path = Some(path);
    store.settings = settings;
    super::settings_changed(settings);
}

pub fn save(settings: Settings) -> io::Result<PathBuf> {
    settings.validate()?;
    let mut store = lock();
    let path = store
        .path
        .as_ref()
        .ok_or_else(|| io::Error::other("manual gearbox settings path is not loaded"))?
        .clone();
    let previous = match std::fs::read_to_string(&path) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let text = encode(settings);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let temporary =
        path.with_extension(format!("manual-gearbox.{}.{}.new", std::process::id(), id));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    use std::io::Write as _;
    let result = (|| {
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        let current = match std::fs::read_to_string(&path) {
            Ok(text) => Some(text),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        if current != previous {
            return Err(io::Error::other(
                "manual gearbox settings changed while saving",
            ));
        }
        std::fs::rename(&temporary, &path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result?;
    store.settings = settings;
    super::settings_changed(settings);
    Ok(path)
}

fn parse_bool(value: &str) -> Option<bool> {
    match value {
        "true" | "1" | "on" => Some(true),
        "false" | "0" | "off" => Some(false),
        _ => None,
    }
}

fn parse_input(value: &str) -> Option<Input> {
    if value == "none" {
        return Some(Input::Unbound);
    }
    if let Some(value) = value.strip_prefix("pad:") {
        let bit = parse_number(value)?;
        return valid_pad(bit).then_some(Input::Pad(bit));
    }
    if let Some(value) = value.strip_prefix("key:") {
        let vk = parse_number(value)?;
        return (vk <= u32::from(u8::MAX)).then_some(Input::Key(vk as u8));
    }
    None
}

fn parse_number(value: &str) -> Option<u32> {
    value.strip_prefix("0x").map_or_else(
        || value.parse().ok(),
        |hex| u32::from_str_radix(hex, 16).ok(),
    )
}

fn format_input(input: Input) -> String {
    match input {
        Input::Unbound => "none".to_owned(),
        Input::Pad(bit) => format!("pad:0x{bit:x}"),
        Input::Key(vk) => format!("key:0x{vk:02x}"),
    }
}

fn encode(settings: Settings) -> String {
    let mut out = String::from(
        "; Manual gearbox settings. Bind H-pattern gates to distinct x360ce buttons or keyboard keys.\n\
         ; F10 > Controls captures a keyboard key or virtual-pad button; Delete clears a binding.\n",
    );
    out.push_str(&format!(
        "enabled = {}\nstart_manual = {}\nstop_and_go = {}\nneutral_behavior = {}\ngauge_enabled = {}\ngauge_mph = {}\nmode = {}\nps_deadzone = {:.2}\nwheel_anti_deadzone = {:.2}\nwheel_curve = {:.2}\n",
        settings.enabled,
        settings.start_manual,
        settings.stop_and_go,
        settings.neutral_behavior,
        settings.gauge_enabled,
        settings.gauge_mph,
        match settings.mode {
            Mode::Sequential => "sequential",
            Mode::HPattern => "h-pattern",
        },
        settings.ps_deadzone,
        settings.wheel_anti_deadzone,
        settings.wheel_curve,
    ));
    for (binding, key) in [
        (Binding::ShiftUp, "shift_up"),
        (Binding::ShiftDown, "shift_down"),
        (Binding::Clutch, "clutch"),
        (Binding::Gear(1), "gear_1"),
        (Binding::Gear(2), "gear_2"),
        (Binding::Gear(3), "gear_3"),
        (Binding::Gear(4), "gear_4"),
        (Binding::Gear(5), "gear_5"),
        (Binding::Gear(6), "gear_6"),
        (Binding::Reverse, "reverse"),
    ] {
        out.push_str(&format!(
            "{key} = {}\n",
            format_input(settings.binding(binding))
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_inert_and_keep_stock_sequential_controls() {
        let settings = Settings::default();
        assert!(!settings.enabled);
        assert!(!settings.stop_and_go);
        assert_eq!(settings.binding(Binding::ShiftUp), Input::Pad(pad::B));
        assert_eq!(settings.binding(Binding::ShiftDown), Input::Pad(pad::X));
        assert_eq!(settings.binding(Binding::Clutch), Input::Unbound);
        assert_eq!(settings.binding(Binding::Gear(1)), Input::Unbound);
        assert_eq!(settings.binding(Binding::Reverse), Input::Unbound);
    }

    #[test]
    fn h_pattern_gear_bindings_must_be_unique_and_not_conflict_with_shifts() {
        let mut settings = Settings::default();
        settings.mode = Mode::HPattern;
        settings.set_binding(Binding::Gear(1), Input::Pad(pad::A));
        settings.set_binding(Binding::Gear(2), Input::Pad(pad::A));
        assert!(settings.validate().is_err());
        settings.set_binding(Binding::Gear(2), Input::Pad(pad::Y));
        assert!(settings.validate().is_ok());
        settings.set_binding(Binding::Gear(3), Input::Pad(pad::B));
        assert!(settings.validate().is_err());
        settings.set_binding(Binding::Gear(3), Input::Unbound);
        settings.set_binding(Binding::Clutch, Input::Pad(pad::A));
        assert!(settings.validate().is_err());
    }

    #[test]
    fn config_round_trips_keyboard_and_pad_bindings() {
        let mut settings = Settings::default();
        settings.enabled = true;
        settings.mode = Mode::HPattern;
        settings.set_binding(Binding::Gear(1), Input::Key(b'1'));
        settings.set_binding(Binding::Gear(2), Input::Pad(pad::A));
        settings.set_binding(Binding::Reverse, Input::Key(b'R'));
        let text = encode(settings);
        assert!(text.contains("enabled = true"));
        assert!(text.contains("mode = h-pattern"));
        assert!(text.contains("gear_1 = key:0x31"));
        assert!(text.contains("gear_2 = pad:0x4"));
        assert!(text.contains("reverse = key:0x52"));
    }
}
