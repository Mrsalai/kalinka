//! Host pads through SDL3's gamepad API: XInput's pads, the DualShock 4 and
//! DualSense, and Steam Controller (2026) over USB, Bluetooth and its Puck.

//! `SDL3.dll` is loaded at run time from the folder `LARP_SDL_PATH` names,
//! else from beside the executable; without it, or when SDL's gamepads do
//! not start, the pads come from XInput (`super::host`). The keyboard is
//! read as with XInput (`host::keys`).
//!
//! One thread owns SDL. It starts it, then every [`TICK`] updates the pads,
//! opens those that came and closes those that went, writes each slot's
//! state into a snapshot, and applies the motor speeds the title asked for.
//! [`Sdl::pad`] reads the snapshot and never calls SDL. Pads take the lowest
//! free slot in the order SDL lists them (the order they connected); a slot
//! is free again when its pad goes. A pad beyond the slots gets one when
//! one is free.
//!
//! SDL has no packet number: the thread counts the changes of each pad's
//! state it sees, and that count stands in for XInput's in the counters and
//! the edge lines ([`super::Packets`]): it rises by more than one between
//! two polls when the pad changed more than once between them.
//!
//! SDL's video subsystem is not started, so SDL makes no window to show;
//! its joystick code makes message-only windows, which no enumeration of
//! windows lists.

use std::collections::BTreeMap;
use std::ffi::{CStr, OsStr, c_char, c_int, c_void};
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::mpsc::{RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows_sys::Win32::Devices::HumanInterfaceDevice::{
    HIDP_CAPS, HIDP_STATUS_SUCCESS, HidD_FreePreparsedData, HidD_GetPreparsedData, HidP_GetCaps,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE,
    INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, WriteFile,
};
use windows_sys::Win32::System::IO::{
    CancelIoEx, GetOverlappedResult, GetOverlappedResultEx, OVERLAPPED,
};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Threading::CreateEventW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
};

use super::{
    A, B, DOWN, KeyState, LEFT, LEFT_SHOULDER, LEFT_STICK, MENU, Motors, PADS, Packets, PadState,
    RIGHT, RIGHT_SHOULDER, RIGHT_STICK, Rumbler, Source, UP, VIEW, X, Y, host, lock,
};

/// The thread's period. XInput is read at each poll (`super::POLL`, 8 ms);
/// a snapshot is at most this much older than SDL's state when a poll
/// reads it.
const TICK: Duration = Duration::from_millis(1);
/// How long the hub's start waits for SDL to start before it gives up on it.
const START_WAIT: Duration = Duration::from_secs(10);
/// SDL runs a rumble for a duration; the title, as XInput, sets a speed
/// that holds until the next. A speed is sent for this long and sent again
/// after [`RUMBLE_RESEND`] (SDL then only moves its end), so it holds until
/// the title changes it, and ends by itself should this thread stop.
const RUMBLE_HOLD_MS: u32 = 2000;
const RUMBLE_RESEND: Duration = Duration::from_secs(1);
/// A trigger at least this far down (of 32767) counts as down in the edge
/// lines: half way, as XInput's 128 of 255.
const TRIGGER_DOWN: i16 = 16384;

const SDL_INIT_GAMEPAD: u32 = 0x2000;

/// `SDL_GamepadButton` by position (south: Xbox A, PlayStation cross), and
/// our bit for it. Touchpad click (20) maps to `VIEW` alongside Back (4),
/// matching native PlayStation HID (`super::playstation`). Not given to the
/// title: guide, paddles, misc.
/// SDL standard gamepad button index -> physical Steam Controller control ID.
const BUTTONS: [(c_int, &str); 15] = [
    (0, "a"),
    (1, "b"),
    (2, "x"),
    (3, "y"),
    (4, "back"),
    (5, "guide"),
    (6, "start"),
    (7, "left_stick_click"),
    (8, "right_stick_click"),
    (9, "left_bumper"),
    (10, "right_bumper"),
    (11, "dpad_up"),
    (12, "dpad_down"),
    (13, "dpad_left"),
    (14, "dpad_right"),
];

/// Steam Triton-specific joystick button indices exposed by SDL's HIDAPI driver.
const TRITON_BUTTONS: [(c_int, &str); 7] = [
    (11, "qam"),
    (12, "right_paddle_1"),
    (13, "left_paddle_1"),
    (14, "right_paddle_2"),
    (15, "left_paddle_2"),
    (16, "right_trackpad_click"),
    (17, "left_trackpad_click"),
];

/// The launcher writes this file beside vodka.exe. It is read once per game
/// process; changing it in the launcher takes effect on the next launch.
const STEAM_CONTROLLER_FILE: &str = "steam-controller.ini";

#[derive(Clone, Debug)]
struct ControllerSettings {
    button_map: BTreeMap<String, String>,
    gyro_enabled: bool,
    gyro_activation: String,
    gyro_sensitivity: f32,
    gyro_invert_x: bool,
    gyro_invert_y: bool,
    left_trackpad_mode: String,
    right_trackpad_mode: String,
    right_trackpad_sensitivity: f32,
    haptics_enabled: bool,
}

impl Default for ControllerSettings {
    fn default() -> Self {
        Self {
            button_map: [
                ("a", "A"), ("b", "B"), ("x", "X"), ("y", "Y"),
                ("back", "View"), ("guide", "Menu"), ("start", "Menu"),
                ("left_stick_click", "LS"), ("right_stick_click", "RS"),
                ("left_bumper", "LB"), ("right_bumper", "RB"),
                ("dpad_up", "DpadUp"), ("dpad_down", "DpadDown"),
                ("dpad_left", "DpadLeft"), ("dpad_right", "DpadRight"),
                ("qam", "View"), ("left_paddle_1", "LB"), ("right_paddle_1", "RB"),
                ("left_paddle_2", "LS"), ("right_paddle_2", "RS"),
                ("left_trackpad_click", "View"), ("right_trackpad_click", "View"),
            ]
            .into_iter()
            .map(|(id, target)| (id.to_owned(), target.to_owned()))
            .collect(),
            gyro_enabled: true,
            gyro_activation: "touch".into(),
            gyro_sensitivity: 1.5,
            gyro_invert_x: false,
            gyro_invert_y: false,
            left_trackpad_mode: "stick".into(),
            right_trackpad_mode: "camera".into(),
            right_trackpad_sensitivity: 1.5,
            haptics_enabled: true,
        }
    }
}

impl ControllerSettings {
    fn target_bit(&self, id: &str) -> u32 {
        match self.button_map.get(id).map(String::as_str).unwrap_or("None") {
            "A" => A,
            "B" => B,
            "X" => X,
            "Y" => Y,
            "LB" => LEFT_SHOULDER,
            "RB" => RIGHT_SHOULDER,
            "LS" => LEFT_STICK,
            "RS" => RIGHT_STICK,
            "Menu" => MENU,
            "View" => VIEW,
            "DpadUp" => UP,
            "DpadDown" => DOWN,
            "DpadLeft" => LEFT,
            "DpadRight" => RIGHT,
            _ => 0,
        }
    }

    fn from_ini(text: &str) -> Self {
        let mut settings = Self::default();
        let mut section = String::new();
        for raw in text.trim_start_matches('\u{feff}').lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with([';', '#']) {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                section = line[1..line.len() - 1].to_ascii_lowercase();
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let (key, value) = (key.trim(), value.trim());
            match section.as_str() {
                "buttons" => {
                    let valid_id = BUTTONS.iter().any(|(_, id)| *id == key)
                        || TRITON_BUTTONS.iter().any(|(_, id)| *id == key);
                    if valid_id && matches!(value, "None" | "A" | "B" | "X" | "Y" | "LB" | "RB" | "LS" | "RS" | "Menu" | "View" | "DpadUp" | "DpadDown" | "DpadLeft" | "DpadRight") {
                        settings.button_map.insert(key.to_owned(), value.to_owned());
                    }
                }
                "gyro" => match key.to_ascii_lowercase().as_str() {
                    "enabled" => if let Some(value) = parse_bool(value) { settings.gyro_enabled = value; },
                    "activation" if matches!(value, "always" | "touch") => settings.gyro_activation = value.to_owned(),
                    "sensitivity" => if let Ok(value) = value.parse::<f32>() {
                        if value.is_finite() && (0.1..=10.0).contains(&value) { settings.gyro_sensitivity = value; }
                    },
                    "invert_x" => if let Some(value) = parse_bool(value) { settings.gyro_invert_x = value; },
                    "invert_y" => if let Some(value) = parse_bool(value) { settings.gyro_invert_y = value; },
                    _ => {}
                },
                "trackpads" => match key.to_ascii_lowercase().as_str() {
                    "left" if matches!(value, "stick" | "dpad" | "off") => settings.left_trackpad_mode = value.to_owned(),
                    // Older launcher profiles called this mode "stick"; it is now the camera mode.
                    "right" if value == "stick" => settings.right_trackpad_mode = "camera".to_owned(),
                    "right" if matches!(value, "camera" | "off") => settings.right_trackpad_mode = value.to_owned(),
                    "right_sensitivity" => if let Ok(value) = value.parse::<f32>() {
                        if value.is_finite() && (0.1..=10.0).contains(&value) { settings.right_trackpad_sensitivity = value; }
                    },
                    _ => {}
                },
                "haptics" if key.eq_ignore_ascii_case("enabled") => {
                    if let Some(value) = parse_bool(value) { settings.haptics_enabled = value; }
                },
                _ => {}
            }
        }
        settings
    }

    fn load() -> Self {
        let path = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join(STEAM_CONTROLLER_FILE)));
        path.and_then(|path| fs::read_to_string(path).ok())
            .map_or_else(Self::default, |text| Self::from_ini(&text))
    }
}

fn parse_bool(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn controller_settings() -> &'static ControllerSettings {
    static SETTINGS: std::sync::LazyLock<ControllerSettings> =
        std::sync::LazyLock::new(ControllerSettings::load);
    &SETTINGS
}

fn default_controller_settings() -> &'static ControllerSettings {
    static SETTINGS: std::sync::LazyLock<ControllerSettings> = std::sync::LazyLock::new(|| {
        let mut settings = ControllerSettings::default();
        // Non-Steam gamepads retain their previous ungated gyro behavior.
        settings.gyro_activation = "always".into();
        settings
    });
    &SETTINGS
}

fn is_steam_controller_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.contains("steam controller") || name.contains("steam triton")
}
/// `SDL_GamepadAxis`: left x and y, right x and y, left and right trigger.
const AXES: usize = 6;

/// SDL's hints for a process that is not SDL's app, set before it starts
/// (`SDL_hints.h`).
const HINTS: [(&CStr, &CStr); 4] = [
    // SDL would set the system timer to 1 ms for the process: the title's
    // timing would then differ with SDL3.dll there or not.
    (c"SDL_TIMER_RESOLUTION", c"0"),
    // SDL would turn SIGINT and SIGTERM into a quit event nobody here reads
    // (documented for POSIX; set wherever).
    (c"SDL_NO_SIGNAL_HANDLERS", c"1"),
    // The pads are read whatever window has focus, as XInput reads them;
    // focus is the layer's to judge (the keyboard's).
    (c"SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS", c"1"),
    (c"SDL_JOYSTICK_HIDAPI_STEAM", c"1"),
];

/// Hints that keep SDL away from Sony's pads (its HIDAPI drivers and its
/// gamepad list), so the layer's own HID reader (`playstation.rs`) owns them:
/// only that reader sends the title's adaptive-trigger effects, light bar and
/// PS5 rumble. SDL would otherwise read them first and the HID reader would
/// stand aside (larpcity/larp's docs: "Not with SDL3.dll").
const PS_TO_HID_HINTS: [(&CStr, &CStr); 3] = [
    (c"SDL_JOYSTICK_HIDAPI_PS4", c"0"),
    (c"SDL_JOYSTICK_HIDAPI_PS5", c"0"),
    (
        c"SDL_GAMECONTROLLER_IGNORE_DEVICES",
        c"0x054C/0x05C4,0x054C/0x09CC,0x054C/0x0BA0,0x054C/0x0CE6,0x054C/0x0DF2",
    ),
];

/// An explicit Native preference takes precedence over an inherited
/// LARP_DS_SDL=1. Otherwise keep SDL and disabled-reader overrides.
fn prefer_hid(mode: super::playstation::Mode, sdl_requested: bool) -> bool {
    use super::playstation::Mode;
    match mode {
        Mode::Native => true,
        Mode::Off => false,
        Mode::Auto | Mode::Both => !sdl_requested,
    }
}

fn ps_pads_to_hid() -> bool {
    prefer_hid(
        super::playstation::mode(),
        std::env::var("LARP_DS_SDL").is_ok_and(|v| v.trim() == "1"),
    )
}

type Gamepad = *mut c_void;
type Export = unsafe extern "system" fn() -> isize;

/// The SDL functions used, with their signatures from SDL 3.4's headers.
macro_rules! api {
    ($($field:ident: $name:literal => $ty:ty,)* ; optional {
        $($optional_field:ident: $optional_name:literal => $optional_ty:ty,)*
    }) => {
        struct Api {
            $($field: $ty,)*
            $($optional_field: Option<$optional_ty>,)*
        }

        impl Api {
            fn bind(find: impl Fn(&CStr) -> Result<Export, String>) -> Result<Api, String> {
                Ok(Api {
                    $($field: {
                        let f = find($name)?;
                        // SAFETY: SDL's export of that name, of that signature.
                        unsafe { std::mem::transmute::<Export, $ty>(f) }
                    },)*
                    $($optional_field: find($optional_name).ok().map(|f| {
                        // SAFETY: SDL's optional export has the declared signature.
                        unsafe { std::mem::transmute::<Export, $optional_ty>(f) }
                    }),)*
                })
            }
        }
    };
}

api! {
    get_version: c"SDL_GetVersion" => unsafe extern "C" fn() -> c_int,
    set_main_ready: c"SDL_SetMainReady" => unsafe extern "C" fn(),
    set_hint: c"SDL_SetHint" => unsafe extern "C" fn(*const c_char, *const c_char) -> bool,
    init: c"SDL_Init" => unsafe extern "C" fn(u32) -> bool,
    quit: c"SDL_Quit" => unsafe extern "C" fn(),
    get_error: c"SDL_GetError" => unsafe extern "C" fn() -> *const c_char,
    free: c"SDL_free" => unsafe extern "C" fn(*mut c_void),
    set_joystick_events_enabled: c"SDL_SetJoystickEventsEnabled" => unsafe extern "C" fn(bool),
    set_gamepad_events_enabled: c"SDL_SetGamepadEventsEnabled" => unsafe extern "C" fn(bool),
    update_gamepads: c"SDL_UpdateGamepads" => unsafe extern "C" fn(),
    get_gamepads: c"SDL_GetGamepads" => unsafe extern "C" fn(*mut c_int) -> *mut u32,
    open_gamepad: c"SDL_OpenGamepad" => unsafe extern "C" fn(u32) -> Gamepad,
    close_gamepad: c"SDL_CloseGamepad" => unsafe extern "C" fn(Gamepad),
    gamepad_connected: c"SDL_GamepadConnected" => unsafe extern "C" fn(Gamepad) -> bool,
    get_gamepad_name: c"SDL_GetGamepadName" => unsafe extern "C" fn(Gamepad) -> *const c_char,
    get_gamepad_joystick: c"SDL_GetGamepadJoystick" => unsafe extern "C" fn(Gamepad) -> *mut c_void,
    get_joystick_button: c"SDL_GetJoystickButton" => unsafe extern "C" fn(*mut c_void, c_int) -> bool,
    get_gamepad_button: c"SDL_GetGamepadButton" => unsafe extern "C" fn(Gamepad, c_int) -> bool,
    get_gamepad_axis: c"SDL_GetGamepadAxis" => unsafe extern "C" fn(Gamepad, c_int) -> i16,
    rumble_gamepad: c"SDL_RumbleGamepad" => unsafe extern "C" fn(Gamepad, u16, u16, u32) -> bool,
    get_gamepad_path: c"SDL_GetGamepadPath" => unsafe extern "C" fn(Gamepad) -> *const c_char,
    num_gamepad_touchpads: c"SDL_GetNumGamepadTouchpads" => unsafe extern "C" fn(Gamepad) -> c_int,
    gamepad_touchpad_finger: c"SDL_GetGamepadTouchpadFinger" => unsafe extern "C" fn(Gamepad, c_int, c_int, *mut bool, *mut f32, *mut f32, *mut f32) -> bool,
    gamepad_has_sensor: c"SDL_GamepadHasSensor" => unsafe extern "C" fn(Gamepad, c_int) -> bool,
    set_gamepad_sensor_enabled: c"SDL_SetGamepadSensorEnabled" => unsafe extern "C" fn(Gamepad, c_int, bool) -> bool,
    get_gamepad_sensor_data: c"SDL_GetGamepadSensorData" => unsafe extern "C" fn(Gamepad, c_int, *mut f32, c_int) -> bool,
    ; optional {
        gamepad_has_capsense: c"SDL_GamepadHasCapSense" => unsafe extern "C" fn(Gamepad, c_int) -> bool,
        get_gamepad_capsense: c"SDL_GetGamepadCapSense" => unsafe extern "C" fn(Gamepad, c_int) -> bool,
    }
}

impl Api {
    /// `SDL3.dll` from `LARP_SDL_PATH`'s folder or the executable's, and its
    /// path.
    fn load() -> Result<(Api, PathBuf), String> {
        let folder = match std::env::var_os("LARP_SDL_PATH").filter(|p| !p.is_empty()) {
            Some(folder) => PathBuf::from(folder),
            None => std::env::current_exe()
                .map_err(|e| format!("no SDL3.dll: the executable's folder is not known ({e})"))?
                .parent()
                .map(PathBuf::from)
                .unwrap_or_default(),
        };
        let path = folder.join("SDL3.dll");
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: a terminated path.
        let module = unsafe { LoadLibraryW(wide.as_ptr()) };
        if module.is_null() {
            return Err(format!(
                "SDL3.dll not loaded from {} ({}; LARP_SDL_PATH names its folder)",
                path.display(),
                std::io::Error::last_os_error()
            ));
        }
        let api = Api::bind(|name| {
            // SAFETY: a loaded module and a terminated name.
            unsafe { GetProcAddress(module, name.as_ptr().cast()) }
                .ok_or_else(|| format!("{} has no {}", path.display(), name.to_string_lossy()))
        })?;
        Ok((api, path))
    }

    /// SDL's message for the last error on this thread.
    fn error(&self) -> String {
        // SAFETY: SDL's own string, valid until its next call on this thread.
        unsafe { text((self.get_error)()) }
    }

    /// The pads SDL lists now, in the order they connected; `None` when SDL
    /// fails to say.
    fn gamepads(&self) -> Option<Vec<u32>> {
        let mut count = 0;
        // SAFETY: room for the count.
        let list = unsafe { (self.get_gamepads)(&mut count) };
        if list.is_null() {
            return None;
        }
        // SAFETY: SDL's array of `count` ids, freed with SDL_free.
        let ids = unsafe { std::slice::from_raw_parts(list, count.max(0) as usize) }.to_vec();
        // SAFETY: as above.
        unsafe { (self.free)(list.cast()) };
        Some(ids)
    }
}

/// A C string of SDL's, or "" for none.
///
/// # Safety
/// `s` is null or a terminated string.
unsafe fn text(s: *const c_char) -> String {
    if s.is_null() {
        String::new()
    } else {
        // SAFETY: the caller's.
        unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned()
    }
}

fn is_playstation_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("dualsense")
        || lower.contains("dualshock")
        || lower.contains("playstation")
        || lower.contains("ps5")
        || lower.contains("ps4")
        || lower.contains("sony")
}

/// A slot's pad as the poll reads it.
#[derive(Clone, Copy)]
struct Snapshot {
    id: u32,
    state: PadState,
    /// What is down, in [`Packets`]' layout.
    down: u32,
    /// The changes of the slot's state the thread has seen.
    changes: u32,
    /// Whether this pad is a PlayStation controller (DualSense / DualShock 4).
    is_playstation: bool,
}

/// Between the thread and the source.
struct Shared {
    pads: Mutex<[Option<Snapshot>; PADS]>,
    /// The motor speeds the title asked for last per slot (low, high) that
    /// the thread has not sent yet.
    rumble: Mutex<[Option<Motors>; PADS]>,
}

/// The source: SDL's pads, the keyboard as with XInput.
pub(super) struct Sdl {
    shared: Arc<Shared>,
    packets: Packets,
}

impl Source for Sdl {
    fn pad(&mut self, slot: usize) -> Option<(PadState, u32)> {
        let Some(pad) = lock(&self.shared.pads)[slot] else {
            self.packets.gone(slot);
            return None;
        };
        self.packets.read(slot, pad.changes, pad.down);
        Some((pad.state, pad.id))
    }

    fn pad_is_playstation(&self, slot: usize) -> bool {
        lock(&self.shared.pads)[slot].is_some_and(|p| p.is_playstation)
    }

    fn keys(&mut self) -> Vec<KeyState> {
        host::keys()
    }

    /// Leaves the speeds for the thread, which owns SDL.
    fn rumbler(&self) -> Rumbler {
        let shared = self.shared.clone();
        Box::new(move |slot, request| lock(&shared.rumble)[slot] = Some(request))
    }
}

/// Starts SDL on a thread of its own and, once its gamepads run and the pads
/// there are open, the source over them; why not, when it does not start.
pub(super) fn start() -> Result<Box<dyn Source>, String> {
    let shared = Arc::new(Shared {
        pads: Mutex::new([None; PADS]),
        rumble: Mutex::new([None; PADS]),
    });
    // Unbuffered: a thread that starts after the wait gave up finds no one
    // to tell, and stops SDL.
    let (ready, started) = std::sync::mpsc::sync_channel(0);
    let theirs = shared.clone();
    std::thread::spawn(move || {
        larp_tracy::thread_name("gameinput: sdl");
        run(ready, &theirs);
    });
    match started.recv_timeout(START_WAIT) {
        Ok(Ok(what)) => {
            tracing::info!("host pads: from {what}");
            Ok(Box::new(Sdl {
                shared,
                packets: Packets::default(),
            }))
        }
        Ok(Err(why)) => Err(why),
        Err(RecvTimeoutError::Timeout) => Err(format!(
            "SDL's gamepads did not start within {} s",
            START_WAIT.as_secs()
        )),
        Err(RecvTimeoutError::Disconnected) => Err("SDL's thread ended before SDL started".into()),
    }
}

/// SDL loaded, its hints set and its gamepads started.
fn sdl() -> Result<(Api, String), String> {
    let (api, path) = Api::load()?;
    // SAFETY: SDL's functions, called on the one thread that calls SDL, with
    // terminated strings.
    unsafe {
        // SDL_Init refuses a process whose entry point is not SDL's without it.
        (api.set_main_ready)();
        for (name, value) in HINTS {
            (api.set_hint)(name.as_ptr(), value.as_ptr());
        }
        if ps_pads_to_hid() {
            for (name, value) in PS_TO_HID_HINTS {
                (api.set_hint)(name.as_ptr(), value.as_ptr());
            }
            tracing::info!("host pads: PlayStation pads left to the HID reader (adaptive triggers, light bar, rumble). LARP_DS_SDL=1 selects SDL in Auto or Both mode only");
        }
        if !(api.init)(SDL_INIT_GAMEPAD) {
            let why = api.error();
            (api.quit)();
            return Err(format!("SDL's gamepads did not start: {why}"));
        }
        // Nothing reads SDL's events here: the state is read from the pads.
        (api.set_joystick_events_enabled)(false);
        (api.set_gamepad_events_enabled)(false);
    }
    // SAFETY: as above.
    let version = unsafe { (api.get_version)() };
    let what = format!(
        "SDL {}.{}.{} ({})",
        version / 1_000_000,
        version / 1000 % 1000,
        version % 1000,
        path.display()
    );
    Ok((api, what))
}

/// A second, shared HID handle used only for Steam Triton output reports.
/// SDL 3.4.x exposes SDL_SendGamepadEffect, but its stable Steam driver rejects
/// short haptic output reports. A shared handle lets VODKA send report 0x81
/// without replacing SDL's controller discovery, input, or grip-rumble path.
struct HapticOutput {
    handle: HANDLE,
    event: HANDLE,
    report_len: usize,
}

const HAPTIC_WRITE_TIMEOUT_MS: u32 = 100;

impl HapticOutput {
    fn open(path: &str) -> Result<Self, u32> {
        if path.is_empty() {
            return Err(0);
        }
        let wide: Vec<u16> = OsStr::new(path).encode_wide().chain([0]).collect();
        // SAFETY: a terminated SDL HID path; the handle is shared with SDL's HIDAPI handle.
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(unsafe { GetLastError() });
        }

        // windows-sys 0.61 models PHIDP_PREPARSED_DATA as isize.
        let mut preparsed: isize = 0;
        // SAFETY: the HID handle is open and preparsed receives the device data.
        if !unsafe { HidD_GetPreparsedData(handle, &mut preparsed) } {
            let error = unsafe { GetLastError() };
            unsafe { CloseHandle(handle) };
            return Err(error);
        }
        let mut caps = HIDP_CAPS::default();
        // SAFETY: preparsed data was returned by HidD_GetPreparsedData.
        let status = unsafe { HidP_GetCaps(preparsed, &mut caps) };
        // SAFETY: release preparsed data after reading the capabilities.
        unsafe { HidD_FreePreparsedData(preparsed) };
        let report_len = usize::from(caps.OutputReportByteLength);
        if status != HIDP_STATUS_SUCCESS || report_len < 8 {
            unsafe { CloseHandle(handle) };
            return Err(status as u32);
        }

        // Auto-reset event; the SDL owner thread is the only writer on this handle.
        // SAFETY: no name or security attributes are required.
        let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
        if event.is_null() {
            let error = unsafe { GetLastError() };
            unsafe { CloseHandle(handle) };
            return Err(error);
        }
        Ok(Self {
            handle,
            event,
            report_len,
        })
    }

    /// Sends one short HID output report, padded to the device's declared
    /// output-report length as HIDAPI's Windows backend does.
    fn send(&self, report: &[u8]) -> Result<(), u32> {
        if report.is_empty() || report.len() > self.report_len {
            return Err(0);
        }
        let mut buffer = vec![0u8; self.report_len];
        buffer[..report.len()].copy_from_slice(report);

        // SAFETY: initialize the OVERLAPPED structure before assigning its event.
        let mut overlapped: OVERLAPPED = unsafe { std::mem::zeroed() };
        overlapped.hEvent = self.event;
        // SAFETY: buffer and OVERLAPPED remain alive until the operation completes.
        let started = unsafe {
            WriteFile(
                self.handle,
                buffer.as_ptr(),
                buffer.len() as u32,
                std::ptr::null_mut(),
                &mut overlapped,
            )
        };
        if started == 0 {
            let error = unsafe { GetLastError() };
            if error != ERROR_IO_PENDING {
                return Err(error);
            }
        }

        let mut written = 0u32;
        // SAFETY: the overlapped write was started above; buffer and OVERLAPPED remain alive.
        if unsafe {
            GetOverlappedResultEx(
                self.handle,
                &overlapped,
                &mut written,
                HAPTIC_WRITE_TIMEOUT_MS,
                0,
            )
        } != 0
        {
            return if written as usize == buffer.len() {
                Ok(())
            } else {
                Err(0)
            };
        }

        let error = unsafe { GetLastError() };
        // SAFETY: cancel and drain the outstanding operation before dropping its buffer.
        unsafe {
            CancelIoEx(self.handle, &overlapped);
            GetOverlappedResult(self.handle, &overlapped, &mut written, 1);
        }
        Err(error)
    }
}

impl Drop for HapticOutput {
    fn drop(&mut self) {
        // SAFETY: both handles are owned by this value and closed exactly once.
        unsafe {
            CloseHandle(self.event);
            CloseHandle(self.handle);
        }
    }
}

/// Triton HID report 0x81: side (1 left / 2 right), 2 ms on-time,
/// no off-time and one pulse.
fn trackpad_haptic_pulse(side: usize) -> [u8; 8] {
    [0x81, (side + 1) as u8, 0xD0, 0x07, 0, 0, 1, 0]
}

/// A pad SDL opened, in a slot.
struct Pad {
    id: u32,
    gamepad: Gamepad,
    name: String,
    raw: Raw,
    haptic: Option<HapticOutput>,
    /// The speeds being held, and when they were last sent.
    rumble: Option<(Motors, Instant)>,
}

/// A pad's state as SDL gives it: our button bits, the axes.
#[derive(Clone, Copy, Default, PartialEq)]
struct Raw {
    buttons: u32,
    axes: [i16; AXES],
    /// Left and right trackpad finger 0: normalized x/y and pressure.
    trackpads: [[f32; 3]; 2],
    /// Gyroscope angular velocity in radians/second (pitch, yaw, roll).
    gyro: [f32; 3],
    /// SDL 3.6+ capsense: left/right stick touch, left/right grip touch. The support flag tracks right-stick touch.
    capsense: [bool; 4],
    capsense_supported: bool,
    /// Apply the launcher profile only to Steam Controller devices.
    steam_controller: bool,
}


/// A process environment override takes precedence over the per-device profile.
fn gyro_camera_enabled(settings: &ControllerSettings) -> bool {
    static OVERRIDE: std::sync::LazyLock<Option<bool>> = std::sync::LazyLock::new(|| {
        std::env::var("LARP_STEAM_GYRO").ok().map(|value| {
            matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes")
        })
    });
    OVERRIDE.unwrap_or(settings.gyro_enabled)
}

/// Multiplier converting angular velocity (rad/s) to the game's right-stick range.
fn gyro_sensitivity(settings: &ControllerSettings) -> f32 {
    static OVERRIDE: std::sync::LazyLock<Option<f32>> = std::sync::LazyLock::new(|| {
        std::env::var("LARP_STEAM_GYRO_SENSITIVITY").ok()
            .and_then(|value| value.trim().parse::<f32>().ok())
            .filter(|value| value.is_finite() && *value > 0.0 && *value <= 20.0)
    });
    OVERRIDE.unwrap_or(settings.gyro_sensitivity)
}

fn mapped_buttons_from(
    mut pressed: impl FnMut(c_int) -> bool,
    settings: &ControllerSettings,
    table: &[(c_int, &str)],
) -> u32 {
    table
        .iter()
        .filter(|&&(button, _)| pressed(button))
        .fold(0, |all, (_, id)| all | settings.target_bit(id))
}

fn trackpad_dpad_bits(pad: [f32; 3]) -> u32 {
    if pad[2] <= 0.05 { return 0; }
    let x = (pad[0] - 0.5) * 2.0;
    let y = (0.5 - pad[1]) * 2.0;
    (if x < -0.28 { LEFT } else if x > 0.28 { RIGHT } else { 0 })
        | (if y < -0.28 { DOWN } else if y > 0.28 { UP } else { 0 })
}

/// Scales a virtual stick without allowing diagonal input to exceed the unit circle.
fn scale_stick(x: f32, y: f32, sensitivity: f32) -> (f32, f32) {
    let x = x * sensitivity;
    let y = y * sensitivity;
    let magnitude = x.hypot(y);
    if magnitude > 1.0 {
        (x / magnitude, y / magnitude)
    } else {
        (x, y)
    }
}

impl Raw {
    fn read(api: &Api, gamepad: Gamepad) -> Raw {
        // SAFETY: an open gamepad and SDL's button, axis, touchpad and sensor APIs.
        unsafe {
            let mut trackpads = [[0.5, 0.5, 0.0]; 2];
            if (api.num_gamepad_touchpads)(gamepad) >= 2 {
                for (touchpad, state) in trackpads.iter_mut().enumerate() {
                    let mut down = false;
                    let mut x = 0.5;
                    let mut y = 0.5;
                    let mut pressure = 0.0;
                    let _ = (api.gamepad_touchpad_finger)(
                        gamepad, touchpad as c_int, 0, &mut down, &mut x, &mut y, &mut pressure,
                    );
                    if down && x.is_finite() && y.is_finite() && pressure.is_finite() {
                        *state = [x.clamp(0.0, 1.0), y.clamp(0.0, 1.0), pressure.clamp(0.0, 1.0)];
                    }
                }
            }
            let mut gyro = [0.0f32; 3];
            if (api.gamepad_has_sensor)(gamepad, 2) {
                let _ = (api.get_gamepad_sensor_data)(gamepad, 2, gyro.as_mut_ptr(), 3);
            }
            // SDL reports SI units; ignore transient invalid sensor samples.
            if !gyro.iter().all(|v| v.is_finite()) {
                gyro = [0.0; 3];
            }
            // SDL 3.6+ exposes right-stick capacitive touch at capsense index 1.
            let capsense_supported = api.gamepad_has_capsense.is_some()
                && api.get_gamepad_capsense.is_some()
                && (api.gamepad_has_capsense.unwrap())(gamepad, 1);
            let capsense = if capsense_supported {
                std::array::from_fn(|i| (api.get_gamepad_capsense.unwrap())(gamepad, i as c_int))
            } else {
                [false; 4]
            };
            let joystick = (api.get_gamepad_joystick)(gamepad);
            let name = text((api.get_gamepad_name)(gamepad));
            let steam_controller = is_steam_controller_name(&name);
            let settings = if steam_controller {
                controller_settings()
            } else {
                default_controller_settings()
            };
            let mut buttons = mapped_buttons_from(
                |button| (api.get_gamepad_button)(gamepad, button),
                settings,
                &BUTTONS,
            );
            if !joystick.is_null() {
                buttons |= mapped_buttons_from(
                    |button| (api.get_joystick_button)(joystick, button),
                    settings,
                    &TRITON_BUTTONS,
                );
            }
            Raw {
                buttons,
                axes: std::array::from_fn(|axis| (api.get_gamepad_axis)(gamepad, axis as c_int)),
                trackpads,
                gyro,
                capsense,
                capsense_supported,
                steam_controller,
            }
        }
    }

    /// Raw values, no dead zone, as XInput's (`host::convert`): sticks -1
    /// to 1 with up positive (SDL's y is positive down), triggers 0 to 1.
    fn state(&self) -> PadState {
        let settings = if self.steam_controller {
            controller_settings()
        } else {
            default_controller_settings()
        };
        self.state_with(settings)
    }

    fn state_with(&self, settings: &ControllerSettings) -> PadState {
        let [
            left_x,
            left_y,
            right_x,
            right_y,
            left_trigger,
            right_trigger,
        ] = self.axes.map(f32::from);
        let stick = |v: f32| (v / 32767.0).clamp(-1.0, 1.0);
        let trigger = |v: f32| (v / 32767.0).clamp(0.0, 1.0);
        // A touched pad acts as a virtual stick around its center.
        let pad_stick = |pad: [f32; 3]| {
            let x = (pad[0] - 0.5) * 2.0;
            let y = (0.5 - pad[1]) * 2.0;
            let magnitude = x.hypot(y);
            if pad[2] <= 0.05 || magnitude <= 0.12 {
                (0.0, 0.0)
            } else {
                let scale = ((magnitude - 0.12) / 0.88).clamp(0.0, 1.0) / magnitude;
                (x * scale, y * scale)
            }
        };
        let mut buttons = self.buttons;
        let (left_x, left_y) = if settings.left_trackpad_mode == "stick" && self.trackpads[0][2] > 0.05 {
            pad_stick(self.trackpads[0])
        } else {
            if settings.left_trackpad_mode == "dpad" {
                buttons |= trackpad_dpad_bits(self.trackpads[0]);
            }
            (stick(left_x), stick(-left_y))
        };
        let right_pad_touched = settings.right_trackpad_mode == "camera" && self.trackpads[1][2] > 0.05;
        let any_trackpad_touched = self.trackpads.iter().any(|pad| pad[2] > 0.05);
        let gyro_touch_active = any_trackpad_touched || (self.capsense_supported && self.capsense[1]);
        let gyro_active = gyro_camera_enabled(settings)
            && (settings.gyro_activation != "touch" || gyro_touch_active);
        let gyro_output = if gyro_active {
            let gain = gyro_sensitivity(settings);
            let invert_x = settings.gyro_invert_x;
            let invert_y = settings.gyro_invert_y;
            let x = self.gyro[1] * gain * if invert_x { -1.0 } else { 1.0 };
            let y = -self.gyro[0] * gain * if invert_y { -1.0 } else { 1.0 };
            (x.clamp(-1.0, 1.0), y.clamp(-1.0, 1.0))
        } else {
            (0.0, 0.0)
        };
        let (right_x, right_y) = if right_pad_touched {
            let (x, y) = pad_stick(self.trackpads[1]);
            let (pad_x, pad_y) = scale_stick(x, y, settings.right_trackpad_sensitivity);
            if settings.gyro_activation == "touch" && gyro_active {
                ((pad_x + gyro_output.0).clamp(-1.0, 1.0), (pad_y + gyro_output.1).clamp(-1.0, 1.0))
            } else {
                (pad_x, pad_y)
            }
        } else if gyro_active {
            if settings.gyro_activation == "touch" {
                (
                    (stick(right_x) + gyro_output.0).clamp(-1.0, 1.0),
                    (stick(-right_y) + gyro_output.1).clamp(-1.0, 1.0),
                )
            } else {
                gyro_output
            }
        } else {
            (stick(right_x), stick(-right_y))
        };
        PadState {
            buttons,
            left_trigger: trigger(left_trigger),
            right_trigger: trigger(right_trigger),
            left_x,
            left_y,
            right_x,
            right_y,
        }
    }

    /// What is down, in [`Packets`]' layout: XInput's button bits, the
    /// triggers past half way above them.
    fn down(&self) -> u32 {
        let pad_dpad = if self.steam_controller && controller_settings().left_trackpad_mode == "dpad" {
            trackpad_dpad_bits(self.trackpads[0])
        } else {
            0
        };
        u32::from(host::xinput_buttons(self.buttons | pad_dpad))
            | u32::from(self.axes[4] >= TRIGGER_DOWN) << 16
            | u32::from(self.axes[5] >= TRIGGER_DOWN) << 17
    }
}

/// What the thread keeps across ticks.
struct Thread<'a> {
    api: Api,
    shared: &'a Shared,
    pads: [Option<Pad>; PADS],
    /// Per slot, the changes of its state seen, a pad coming counting as
    /// one: it only rises, whichever pad is in the slot.
    changes: [u32; PADS],
    /// Pads SDL did not open, not tried again while it lists them.
    refused: Vec<u32>,
    /// SDL refused a rumble (said once).
    rumble_refused: bool,
    trackpad_pressed: [[bool; 2]; PADS],
}

/// The thread that owns SDL: starts it, tells `ready` how it went, then
/// ticks for as long as the process runs.
fn run(ready: SyncSender<Result<String, String>>, shared: &Shared) {
    let (api, what) = match sdl() {
        Ok(started) => started,
        Err(why) => {
            let _ = ready.send(Err(why));
            return;
        }
    };
    let mut thread = Thread {
        api,
        shared,
        pads: [const { None }; PADS],
        changes: [0; PADS],
        refused: Vec::new(),
        rumble_refused: false,
        trackpad_pressed: [[false; 2]; PADS],
    };
    // The first poll sees the pads there are.
    thread.tick();
    if ready.send(Ok(what)).is_err() {
        thread.stop();
        return;
    }
    loop {
        std::thread::sleep(TICK);
        thread.tick();
    }
}

impl Thread<'_> {
    fn tick(&mut self) {
        pump();
        // SAFETY: SDL's call, on its thread.
        unsafe { (self.api.update_gamepads)() };
        self.plug();
        self.read();
        self.trackpad_haptics();
        self.rumble();
    }

    /// Closes the pads that went, opens those that came.
    fn plug(&mut self) {
        let Some(listed) = self.api.gamepads() else {
            return;
        };
        for slot in 0..PADS {
            let Some(pad) = &self.pads[slot] else {
                continue;
            };
            // SAFETY: an open gamepad.
            if listed.contains(&pad.id) && unsafe { (self.api.gamepad_connected)(pad.gamepad) } {
                continue;
            }
            tracing::info!(slot, "host pads: disconnected: {}", pad.name);
            // SAFETY: an open gamepad, closed once.
            unsafe { (self.api.close_gamepad)(pad.gamepad) };
            self.pads[slot] = None;
            lock(&self.shared.pads)[slot] = None;
        }
        self.refused.retain(|id| listed.contains(id));
        for id in listed {
            if self.refused.contains(&id) || self.pads.iter().flatten().any(|p| p.id == id) {
                continue;
            }
            let Some(slot) = self.pads.iter().position(Option::is_none) else {
                return;
            };
            // SAFETY: an id SDL listed.
            let gamepad = unsafe { (self.api.open_gamepad)(id) };
            if gamepad.is_null() {
                tracing::warn!(
                    id,
                    "host pads: SDL did not open a pad, it is left out: {}",
                    self.api.error()
                );
                self.refused.push(id);
                continue;
            }
            // SAFETY: an open gamepad; its name or null.
            let name = unsafe { text((self.api.get_gamepad_name)(gamepad)) };
            // SDL owns sensor state on this thread. Enable the gyro when
            // present; it remains inert unless LARP_STEAM_GYRO=1 is set.
            if unsafe { (self.api.gamepad_has_sensor)(gamepad, 2) } {
                let _ = unsafe { (self.api.set_gamepad_sensor_enabled)(gamepad, 2, true) };
            }
            let is_playstation = is_playstation_name(&name);
            let haptic = if is_steam_controller_name(&name) {
                // SAFETY: the gamepad is open; SDL returns its HID device path.
                let path = unsafe { text((self.api.get_gamepad_path)(gamepad)) };
                match HapticOutput::open(&path) {
                    Ok(output) => Some(output),
                    Err(error) => {
                        tracing::warn!(
                            slot,
                            error,
                            "host pads: Steam Controller connected, but its shared HID haptic handle could not be opened"
                        );
                        None
                    }
                }
            } else {
                None
            };
            tracing::info!(slot, is_playstation, "host pads: connected: {name}");
            let raw = Raw::read(&self.api, gamepad);
            self.pads[slot] = Some(Pad {
                id,
                gamepad,
                name,
                raw,
                haptic,
                rumble: None,
            });
            self.changes[slot] = self.changes[slot].wrapping_add(1);
            lock(&self.shared.pads)[slot] = Some(Snapshot {
                id,
                state: raw.state(),
                down: raw.down(),
                changes: self.changes[slot],
                is_playstation,
            });
        }
    }

    /// The open pads' states into the snapshot.
    fn read(&mut self) {
        let mut changed = [None; PADS];
        for (slot, pad) in self.pads.iter_mut().enumerate() {
            let Some(pad) = pad else {
                continue;
            };
            let raw = Raw::read(&self.api, pad.gamepad);
            if raw != pad.raw {
                pad.raw = raw;
                self.changes[slot] = self.changes[slot].wrapping_add(1);
                changed[slot] = Some(Snapshot {
                    id: pad.id,
                    state: raw.state(),
                    down: raw.down(),
                    changes: self.changes[slot],
                    is_playstation: is_playstation_name(&pad.name),
                });
            }
        }
        if changed.iter().any(Option::is_some) {
            let mut snapshot = lock(&self.shared.pads);
            for (slot, pad) in changed.into_iter().enumerate() {
                if pad.is_some() {
                    snapshot[slot] = pad;
                }
            }
        }
    }

    /// Send an independent HD haptic pulse on a trackpad pressure click.
    fn trackpad_haptics(&mut self) {
        for (slot, pad) in self.pads.iter().enumerate() {
            let Some(pad) = pad else {
                self.trackpad_pressed[slot] = [false; 2];
                continue;
            };
            if !pad.raw.steam_controller || !controller_settings().haptics_enabled {
                self.trackpad_pressed[slot] = [false; 2];
                continue;
            }
            let Some(haptic) = pad.haptic.as_ref() else {
                self.trackpad_pressed[slot] = [false; 2];
                continue;
            };
            for side in 0..2 {
                let pressed = pad.raw.trackpads[side][2] >= 0.62;
                let rising = pressed && !self.trackpad_pressed[slot][side];
                self.trackpad_pressed[slot][side] = pressed;
                if !rising {
                    continue;
                }
                let report = trackpad_haptic_pulse(side);
                if let Err(error) = haptic.send(&report) {
                    tracing::debug!(
                        slot,
                        side,
                        error,
                        "host pads: Steam Controller trackpad haptic pulse could not be sent"
                    );
                }
            }
        }
    }

    /// Sends the speeds the title asked for, and again those held (a request
    /// for an empty slot is dropped, as XInput's fails); 0, 0 stops.
    fn rumble(&mut self) {
        let asked = std::mem::take(&mut *lock(&self.shared.rumble));
        for (slot, pad) in self.pads.iter_mut().enumerate() {
            let Some(pad) = pad else {
                continue;
            };
            let held = pad
                .rumble
                .filter(|(request, sent)| {
                    request.speeds() == (0, 0) || sent.elapsed() >= RUMBLE_RESEND
                })
                .map(|(request, _)| request);
            let Some(request) = asked[slot].or(held) else {
                continue;
            };
            let speeds @ (low, high) = request.speeds();
            let stop = speeds == (0, 0);
            // SAFETY: an open gamepad.
            let sent = unsafe {
                (self.api.rumble_gamepad)(
                    pad.gamepad,
                    low,
                    high,
                    if stop { 0 } else { RUMBLE_HOLD_MS },
                )
            };
            if !sent && !self.rumble_refused {
                self.rumble_refused = true;
                tracing::warn!(
                    slot,
                    "host pads: SDL refused a rumble, the pad stays still: {}",
                    self.api.error()
                );
            }
            pad.rumble = (!stop).then(|| (request, Instant::now()));
        }
    }

    /// Closes the pads and stops SDL.
    fn stop(&mut self) {
        for pad in self.pads.iter_mut().filter_map(Option::take) {
            // SAFETY: an open gamepad, closed once.
            unsafe { (self.api.close_gamepad)(pad.gamepad) };
        }
        // SAFETY: SDL's call, on the thread that started it.
        unsafe { (self.api.quit)() };
    }
}

/// The messages of this thread's windows: any window SDL made on it gets
/// them here, as an app's event loop would give them.
fn pump() {
    // SAFETY: room for a message; a message taken is handed on as is.
    unsafe {
        let mut message: MSG = std::mem::zeroed();
        while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn left_trackpad_dpad_maps_touch_position_to_xinput_directions() {
        assert_eq!(trackpad_dpad_bits([0.5, 0.5, 1.0]), 0);
        assert_eq!(trackpad_dpad_bits([0.0, 0.5, 1.0]), LEFT);
        assert_eq!(trackpad_dpad_bits([1.0, 0.5, 1.0]), RIGHT);
        assert_eq!(trackpad_dpad_bits([0.5, 0.0, 1.0]), UP);
        assert_eq!(trackpad_dpad_bits([0.5, 1.0, 1.0]), DOWN);
        assert_eq!(trackpad_dpad_bits([0.0, 0.0, 1.0]), LEFT | UP);
        assert_eq!(trackpad_dpad_bits([0.0, 0.5, 0.0]), 0);
    }

    #[test]
    fn explicit_native_wins_over_sdl_without_changing_other_modes() {
        use super::super::playstation::Mode;
        for sdl in [false, true] {
            assert!(prefer_hid(Mode::Native, sdl));
            assert!(!prefer_hid(Mode::Off, sdl));
            assert_eq!(prefer_hid(Mode::Auto, sdl), !sdl);
            assert_eq!(prefer_hid(Mode::Both, sdl), !sdl);
        }
    }

    #[test]
    fn touchpad_click_and_back_both_map_to_view() {
        const SDL_GAMEPAD_BUTTON_BACK: c_int = 4;
        const TRITON_RIGHT_TOUCHPAD_CLICK: c_int = 16;
        const TRITON_LEFT_TOUCHPAD_CLICK: c_int = 17;

        let settings = ControllerSettings::default();
        assert_eq!(mapped_buttons_from(|b| b == SDL_GAMEPAD_BUTTON_BACK, &settings, &BUTTONS), VIEW);
        assert_eq!(mapped_buttons_from(|b| b == TRITON_RIGHT_TOUCHPAD_CLICK, &settings, &TRITON_BUTTONS), VIEW);
        assert_eq!(mapped_buttons_from(|b| b == TRITON_LEFT_TOUCHPAD_CLICK, &settings, &TRITON_BUTTONS), VIEW);

        let raw = Raw {
            buttons: mapped_buttons_from(|b| b == TRITON_RIGHT_TOUCHPAD_CLICK, &settings, &TRITON_BUTTONS),
            axes: [0; AXES],
            trackpads: [[0.5, 0.5, 0.0]; 2],
            gyro: [0.0; 3],
            capsense: [false; 4],
            capsense_supported: false,
            steam_controller: false,
        };
        assert_eq!(raw.state().buttons, VIEW);
        // XINPUT_GAMEPAD_BACK (0x0020) is reflected in edge-line `down()`.
        assert_eq!(raw.down(), 0x0020);
    }

    #[test]
    fn both_trackpads_are_centered_at_rest() {
        let raw = Raw {
            buttons: 0,
            axes: [0; AXES],
            trackpads: [[0.5, 0.5, 0.0], [0.5, 0.5, 0.0]],
            gyro: [0.0; 3],
            capsense: [false; 4],
            capsense_supported: false,
            steam_controller: false,
        };
        let state = raw.state();
        assert_eq!((state.left_x, state.left_y), (0.0, 0.0));
        assert_eq!((state.right_x, state.right_y), (0.0, 0.0));
    }

    #[test]
    fn touch_activation_gates_gyro_on_either_trackpad_or_right_stick_touch() {
        let mut settings = ControllerSettings::default();
        settings.gyro_activation = "touch".into();
        settings.gyro_sensitivity = 1.5;

        let resting = Raw {
            buttons: 0,
            axes: [0; AXES],
            trackpads: [[0.5, 0.5, 0.0]; 2],
            gyro: [0.0, 0.5, 0.0],
            capsense: [false; 4],
            capsense_supported: true,
            steam_controller: true,
        };
        let inactive = resting.state_with(&settings);
        assert_eq!(inactive.right_x, 0.0);
        assert_eq!(inactive.right_y, 0.0);

        let left_pad_touch = Raw {
            trackpads: [[0.8, 0.5, 1.0], [0.5, 0.5, 0.0]],
            ..resting
        }.state_with(&settings);
        assert!((0.74..0.76).contains(&left_pad_touch.right_x));

        let right_stick_touch = Raw {
            axes: [0, 0, 6553, 0, 0, 0],
            capsense: [false, true, false, false],
            ..resting
        }.state_with(&settings);
        assert!((0.94..0.96).contains(&right_stick_touch.right_x));

        let no_right_stick_sensor = Raw {
            capsense: [false, true, false, false],
            capsense_supported: false,
            ..resting
        }.state_with(&settings);
        assert_eq!(no_right_stick_sensor.right_x, 0.0);
    }

    #[test]
    fn touch_activation_combines_gyro_with_right_trackpad_camera() {
        let mut settings = ControllerSettings::default();
        settings.gyro_activation = "touch".into();
        let raw = Raw {
            buttons: 0,
            axes: [0; AXES],
            trackpads: [[0.5, 0.5, 0.0], [0.5, 0.5, 1.0]],
            gyro: [0.0, 0.5, 0.0],
            capsense: [false; 4],
            capsense_supported: false,
            steam_controller: true,
        };
        let state = raw.state_with(&settings);
        assert!((0.74..0.76).contains(&state.right_x));
    }

    #[test]
    fn right_trackpad_drives_camera_stick() {
        let raw = Raw {
            buttons: 0,
            axes: [0; AXES],
            trackpads: [[0.5, 0.5, 0.0], [1.0, 0.0, 1.0]],
            gyro: [0.0; 3],
            capsense: [false; 4],
            capsense_supported: false,
            steam_controller: false,
        };
        let state = raw.state();
        // A diagonal touch is normalized to unit length, so each component
        // is approximately 1/sqrt(2), not independently clamped to 1.
        assert!((0.70..0.72).contains(&state.right_x));
        assert!((0.70..0.72).contains(&state.right_y));
    }

    #[test]
    fn right_trackpad_camera_sensitivity_scales_radially_without_exceeding_unit_circle() {
        let raw = Raw {
            buttons: 0,
            axes: [0; AXES],
            trackpads: [[0.5, 0.5, 0.0], [0.8, 0.5, 1.0]],
            gyro: [0.0; 3],
            capsense: [false; 4],
            capsense_supported: false,
            steam_controller: true,
        };
        let mut settings = ControllerSettings::default();
        settings.right_trackpad_sensitivity = 1.0;
        let normal = raw.state_with(&settings);
        settings.right_trackpad_sensitivity = 1.5;
        let boosted = raw.state_with(&settings);
        assert!(boosted.right_x > normal.right_x);
        assert_eq!(boosted.right_y, 0.0);

        let diagonal = Raw {
            trackpads: [[0.5, 0.5, 0.0], [1.0, 0.0, 1.0]],
            ..raw
        }.state_with(&settings);
        assert!((diagonal.right_x.hypot(diagonal.right_y) - 1.0).abs() < 0.001);
    }

    #[test]
    fn launcher_controller_profile_changes_physical_button_targets_and_trackpad_modes() {
        let settings = ControllerSettings::from_ini(
            "[buttons]\na=B\nright_paddle_1=None\n[gyro]\nenabled=false\nactivation=touch\nsensitivity=2.5\ninvert_y=true\n[trackpads]\nleft=off\nright=stick\n",
        );
        assert_eq!(mapped_buttons_from(|b| b == 0, &settings, &BUTTONS), B);
        assert_eq!(mapped_buttons_from(|b| b == 12, &settings, &TRITON_BUTTONS), 0);
        assert!(!settings.gyro_enabled);
        assert_eq!(settings.gyro_activation, "touch");
        assert_eq!(settings.gyro_sensitivity, 2.5);
        assert!(settings.gyro_invert_y);
        assert_eq!(settings.left_trackpad_mode, "off");
        assert_eq!(settings.right_trackpad_mode, "camera");

        let raw = Raw {
            buttons: 0,
            axes: [0; AXES],
            trackpads: [[1.0, 0.5, 1.0], [1.0, 0.5, 1.0]],
            gyro: [0.0; 3],
            capsense: [false; 4],
            capsense_supported: false,
            steam_controller: true,
        };
        let mapped = raw.state_with(&settings);
        assert_eq!((mapped.left_x, mapped.left_y), (0.0, 0.0));
        assert!(mapped.right_x > 0.9);
    }

    #[test]
    fn trackpad_haptic_reports_target_each_side_and_use_the_triton_pulse_format() {
        assert_eq!(trackpad_haptic_pulse(0), [0x81, 1, 0xD0, 0x07, 0, 0, 1, 0]);
        assert_eq!(trackpad_haptic_pulse(1), [0x81, 2, 0xD0, 0x07, 0, 0, 1, 0]);
    }

    #[test]
    fn unmapped_sdl_buttons_do_not_leak_bits() {
        // Unmapped standard buttons do not leak bits into the XInput layout.
        // SDL's Guide button (5) is intentionally mapped to XInput MENU.
        let settings = ControllerSettings::default();
        assert_eq!(mapped_buttons_from(|b| b == 5, &settings, &BUTTONS), MENU);
        // Miscellaneous standard buttons outside the mapped XInput layout are ignored.
        assert_eq!(mapped_buttons_from(|b| matches!(b, 15..=25), &settings, &BUTTONS), 0);
        assert_eq!(mapped_buttons_from(|b| b == 0 || b == 6, &settings, &BUTTONS), A | MENU);
        assert_eq!(
            TRITON_BUTTONS.iter().filter(|(index, _)| matches!(*index, 12..=15)).count(),
            4
        );
    }
}
