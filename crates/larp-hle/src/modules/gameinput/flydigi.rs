//! Native Flydigi ForceAdapt adaptive trigger bridge (Windows HID).
//!
//! Translates the title's live PS5 DualSense 11-byte trigger payloads (from
//! [`super::playstation::triggers`], already scaled by `LARP_DS_TRIGGER_STRENGTH`
//! and F10 intensity) into Flydigi ForceAdapt HID output reports on the
//! vendor-defined HID interface (`Usage Page 0xFFA0`):
//! - **Apex 4 (V1 protocol, DInput mode):** `VID 0x04B4`, `PID 0x2412`,
//!   `OutputReportByteLength >= 64` -> 15-byte `0x05 0xA0 0x01` report with
//!   `apply = 0` so 2.4 GHz wireless dongles apply/release without stalling.
//! - **Apex 5 / Vader 5 Pro (V2 protocol):** `VID 0x37D7`,
//!   `(PID >> 12) == 0x2`, `OutputReportByteLength >= 32` -> 32-byte
//!   `0x03 0x5A 0xA5 0x51` report with `apply = 1`.
//!
//! Protocol framing and DualSense-to-ForceAdapt translation parameters follow
//! the MIT-licensed `ReynArts/ApexSenseBridge` wire specification (`Apex4Protocol`,
//! `Apex5Protocol`, `AdaptiveTriggerTranslation`).

#![cfg_attr(not(any(windows, test)), allow(dead_code))]

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};

#[cfg(not(any(windows, test)))]
use super::PadState;
#[cfg(any(windows, test))]
use super::{
    A, B, DOWN, LEFT, LEFT_SHOULDER, LEFT_STICK, MENU, PadState, RIGHT, RIGHT_SHOULDER,
    RIGHT_STICK, UP, VIEW, X, Y,
};

/// Flydigi Apex 4 USB Vendor ID (Cypress / Flydigi V1 protocol in DInput mode).
pub(crate) const APEX4_VID: u16 = 0x04B4;
/// Flydigi Apex 4 USB Product ID in DInput mode.
pub(crate) const APEX4_PID: u16 = 0x2412;
/// Flydigi V2 USB Vendor ID (Apex 5 / Vader 5 Pro).
pub(crate) const FLYDIGI_V2_VID: u16 = 0x37D7;
/// Flydigi V2 controller product family (`pid >> 12`).
pub(crate) const FLYDIGI_V2_CONTROLLER_FAMILY: u16 = 0x2;
/// Flydigi vendor-defined HID usage page for ForceAdapt commands.
pub(crate) const FLYDIGI_VENDOR_USAGE_PAGE: u16 = 0xFFA0;
/// Minimum HID output report length for the Apex 4 64-byte ForceAdapt interface.
pub(crate) const APEX4_MIN_OUTPUT_REPORT_LEN: u16 = 64;
/// Minimum HID output report length for the V2 32-byte ForceAdapt interface.
pub(crate) const APEX5_MIN_OUTPUT_REPORT_LEN: u16 = 32;

const APEX4_CMD_REPORT_ID: u8 = 0x05;
const APEX4_CMD_RUMBLE: u8 = 0x0F;
const APEX4_CMD_SET_FORCE_TRIGGER_DINPUT: u8 = 0xA0;
const APEX4_FORCE_TRIGGER_EFFECT_FAMILY: u8 = 0x01;
const APEX4_FORCE_TRIGGER_REPORT_LEN: usize = 15;
const APEX4_INPUT_REPORT_ID: u8 = 0x04;
const APEX4_STATE_MARKER: u8 = 0xFE;

const APEX5_CMD_REPORT_ID: u8 = 0x03;
const APEX5_INPUT_REPORT_ID: u8 = 0x04;
const APEX5_MAGIC0: u8 = 0x5A;
const APEX5_MAGIC1: u8 = 0xA5;
const APEX5_CMD_SET_RUMBLE: u8 = 0x12;
const APEX5_CMD_SET_FORCE_TRIGGER: u8 = 0x51;
const APEX5_CMD_INPUT_REPORT: u8 = 0xEF;
const APEX5_FORCE_TRIGGER_PAYLOAD_LEN: u8 = 10;
const APEX5_FORCE_TRIGGER_REPORT_LEN: usize = 32;

/// Detected Flydigi ForceAdapt wire protocol generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FlydigiProtocol {
    Apex4V1,
    Apex5V2,
}

/// Target trigger on a Flydigi ForceAdapt controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum TriggerSide {
    Left = 1,
    Right = 2,
}

/// Flydigi ForceAdapt trigger mode wire values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
#[repr(u8)]
pub(crate) enum TriggerMode {
    Normal = 0,
    Race = 1,
    /// Wire enum: Sniper; physical behavior: recoil / rattle vibration.
    RecoilRattle = 2,
    /// Wire enum: Recoil; physical behavior: sniper wall / breakthrough.
    SniperBreak = 3,
    Lock = 4,
    Vibration = 5,
}

/// Five-byte ForceAdapt parameter payload paired with side and mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ForceTriggerCommand {
    pub(crate) side: TriggerSide,
    pub(crate) mode: TriggerMode,
    pub(crate) params: [u8; 5],
}

impl ForceTriggerCommand {
    pub(crate) const fn normal(side: TriggerSide) -> Self {
        Self {
            side,
            mode: TriggerMode::Normal,
            params: [0; 5],
        }
    }
}

/// Parses USB (`vid_XXXX&pid_YYYY`) or Bluetooth (`vid&0002XXXX_pid&YYYY`)
/// vendor and product IDs from a Windows HID device path string.
#[cfg(any(windows, test))]
pub(crate) fn path_vid_pid(path: &str) -> Option<(u16, u16)> {
    let lower = path.to_ascii_lowercase();
    let hex = |key: &str| -> Option<u16> {
        let at = lower.find(key)? + key.len();
        u16::from_str_radix(lower.get(at..at + 4)?, 16).ok()
    };
    let vid = hex("vid_").or_else(|| hex("vid&0002"))?;
    let pid = hex("pid_").or_else(|| hex("pid&"))?;
    Some((vid, pid))
}

/// Fast path-string pre-filter matching only supported Flydigi VID/PIDs so
/// HID scanning never calls `CreateFileW` on unrelated devices.
#[cfg(any(windows, test))]
pub(crate) fn is_flydigi_hid_path(path: &str) -> bool {
    let Some((vid, pid)) = path_vid_pid(path) else {
        return false;
    };
    (vid == APEX4_VID && pid == APEX4_PID)
        || (vid == FLYDIGI_V2_VID && (pid >> 12) == FLYDIGI_V2_CONTROLLER_FAMILY)
}

/// Classifies a HID interface as a supported Flydigi ForceAdapt vendor
/// endpoint (`Apex4V1` in DInput mode or `Apex5V2` for Apex 5 / Vader 5 Pro).
#[cfg(any(windows, test))]
pub(crate) const fn classify_flydigi_interface(
    vid: u16,
    pid: u16,
    usage_page: u16,
    output_report_len: u16,
) -> Option<FlydigiProtocol> {
    if usage_page != FLYDIGI_VENDOR_USAGE_PAGE {
        return None;
    }
    if vid == APEX4_VID && pid == APEX4_PID && output_report_len >= APEX4_MIN_OUTPUT_REPORT_LEN {
        return Some(FlydigiProtocol::Apex4V1);
    }
    if vid == FLYDIGI_V2_VID
        && (pid >> 12) == FLYDIGI_V2_CONTROLLER_FAMILY
        && output_report_len >= APEX5_MIN_OUTPUT_REPORT_LEN
    {
        return Some(FlydigiProtocol::Apex5V2);
    }
    None
}

fn stroke_for_zone(zone: usize) -> u8 {
    const MAX_STROKE: usize = 192;
    ((zone * MAX_STROKE + 5) / 10) as u8
}

#[derive(Clone, Copy)]
struct ZoneRange {
    first: usize,
    last: usize,
}

fn scan_zones(mask: u16) -> ZoneRange {
    let mut first = 10usize;
    let mut last = 0usize;
    for zone in 0..10usize {
        if (mask & (1u16 << zone)) != 0 {
            if zone < first {
                first = zone;
            }
            last = zone;
        }
    }
    ZoneRange { first, last }
}

fn make_break(side: TriggerSide, mut zones: ZoneRange, strength: u32) -> ForceTriggerCommand {
    if zones.first == zones.last {
        zones.last = (zones.first + 1).min(9);
        zones.first = zones.last.saturating_sub(1);
    }
    let start = stroke_for_zone(zones.first);
    let length = stroke_for_zone(zones.last).saturating_sub(start).max(1);
    let resistance = (strength.saturating_mul(8)).min(255) as u8;
    ForceTriggerCommand {
        side,
        mode: TriggerMode::SniperBreak,
        params: [start, length, resistance.max(1), 0, 0],
    }
}

fn make_bow(
    side: TriggerSide,
    zones: ZoneRange,
    draw_strength: u32,
    snap_force: u32,
) -> ForceTriggerCommand {
    const LAST_ZONE: usize = 9;
    const STRONG_SNAP: u32 = 7;
    let start = stroke_for_zone(zones.first);
    let resistance = (draw_strength.saturating_mul(8)).min(255) as u8;
    if zones.first >= zones.last || zones.last >= LAST_ZONE || snap_force < STRONG_SNAP {
        ForceTriggerCommand {
            side,
            mode: TriggerMode::Race,
            params: [start, resistance.max(1), 0, 0, 0],
        }
    } else {
        let length = stroke_for_zone(zones.last).saturating_sub(start).max(1);
        ForceTriggerCommand {
            side,
            mode: TriggerMode::SniperBreak,
            params: [start, length, resistance.max(1), 0, 0],
        }
    }
}

/// Translates an encoded 11-byte DualSense adaptive trigger payload into a
/// Flydigi ForceAdapt command.
///
/// Handles `0x00`/`0x05` (Off), `0x21` (Feedback / MultiFeedback / Slope),
/// `0x22` (Bow), `0x23` (Galloping), `0x25` (Weapon break), `0x26` (Vibration /
/// MultiVibration), and `0x27` (Machine).
pub(crate) fn translate_dualsense(side: TriggerSide, effect: [u8; 11]) -> ForceTriggerCommand {
    let mode = effect[0];
    if mode == 0x00 || mode == 0x05 {
        return ForceTriggerCommand::normal(side);
    }
    let mask = u16::from_le_bytes([effect[1], effect[2]]);
    if mask == 0 || (mask & !0x03FF) != 0 {
        return ForceTriggerCommand::normal(side);
    }
    let zones = scan_zones(mask);
    let start = stroke_for_zone(zones.first);

    match mode {
        0x22 => make_bow(
            side,
            zones,
            u32::from(effect[3] & 0x07) + 1,
            u32::from((effect[3] >> 3) & 0x07) + 1,
        ),
        0x25 => make_break(side, zones, u32::from(effect[3] & 0x07) + 1),
        0x23 => {
            if effect[4] == 0 {
                return ForceTriggerCommand::normal(side);
            }
            ForceTriggerCommand {
                side,
                mode: TriggerMode::RecoilRattle,
                params: [start, 1, 60, effect[4], 0],
            }
        }
        0x27 => {
            if effect[4] == 0 {
                return ForceTriggerCommand::normal(side);
            }
            let avg = (u32::from(effect[3] & 0x07) + u32::from((effect[3] >> 3) & 0x07)) / 2 + 1;
            ForceTriggerCommand {
                side,
                mode: TriggerMode::RecoilRattle,
                params: [start, 1, (avg * 10).min(255) as u8, effect[4], 0],
            }
        }
        0x21 | 0x26 => {
            let packed = u32::from_le_bytes([effect[3], effect[4], effect[5], effect[6]]);
            let mut strengths = [0u32; 10];
            let mut peak = 0u32;
            for (zone, slot) in strengths.iter_mut().enumerate() {
                if (mask & (1u16 << zone)) != 0 {
                    let s = ((packed >> (zone * 3)) & 0x07) + 1;
                    *slot = s;
                    if s > peak {
                        peak = s;
                    }
                }
            }
            if mode == 0x21 {
                let resistance = (peak * 8).clamp(1, 255) as u8;
                return ForceTriggerCommand {
                    side,
                    mode: TriggerMode::Race,
                    params: [start, resistance, 0, 0, 0],
                };
            }
            let frequency = effect[9];
            if frequency == 0 {
                return ForceTriggerCommand::normal(side);
            }
            let mut first = zones.first;
            while first < 9 && strengths[first] * 2 < peak {
                first += 1;
            }
            let mut sum = 0u32;
            let mut count = 0u32;
            for &s in &strengths[first..10] {
                if s != 0 {
                    sum += s;
                    count += 1;
                }
            }
            let mut amplitude = if count > 0 {
                (sum * 10 + count / 2) / count
            } else {
                1
            };
            if frequency < 10 {
                amplitude /= 2;
            }
            ForceTriggerCommand {
                side,
                mode: TriggerMode::RecoilRattle,
                params: [
                    stroke_for_zone(first),
                    1,
                    amplitude.clamp(1, 255) as u8,
                    frequency,
                    0,
                ],
            }
        }
        _ => ForceTriggerCommand::normal(side),
    }
}

/// Builds a 15-byte Flydigi Apex 4 ForceAdapt HID output report, zero-padded to
/// `output_report_len` (at least 15 bytes).
///
/// The `apply` byte (`report[3]`) is kept at `0` because setting it to `1`
/// stalls the Apex 4 firmware main loop for ~1 second over the 2.4 GHz dongle;
/// live effects apply and release immediately with `apply = 0`.
#[cfg(any(windows, test))]
pub(crate) fn build_apex4_report(cmd: ForceTriggerCommand, output_report_len: usize) -> Vec<u8> {
    let mut report = vec![0u8; output_report_len.max(APEX4_FORCE_TRIGGER_REPORT_LEN)];
    report[0] = APEX4_CMD_REPORT_ID;
    report[1] = APEX4_CMD_SET_FORCE_TRIGGER_DINPUT;
    report[2] = APEX4_FORCE_TRIGGER_EFFECT_FAMILY;
    report[3] = 0; // apply = false (avoids 2.4 GHz receiver stall)
    report[4] = cmd.side as u8;
    report[5] = cmd.mode as u8;
    report[6..11].copy_from_slice(&cmd.params);
    if cmd.mode == TriggerMode::Race && report[6] == 0 && report[8] == 1 {
        report[8] = 0;
    }
    report
}

/// Builds a 32-byte Flydigi V2 (`VID 0x37D7`, Apex 5 / Vader 5 Pro)
/// ForceAdapt HID output report, zero-padded to `output_report_len`.
///
/// V2 firmware (`0x03 0x5A 0xA5 0x51`) activates live RAM trigger parameters
/// when `report[5] = 1` (unlike V1's `0x05 0xA0` framing); this does not write
/// non-volatile EEPROM/flash.
#[cfg(any(windows, test))]
pub(crate) fn build_apex5_report(cmd: ForceTriggerCommand, output_report_len: usize) -> Vec<u8> {
    let mut report = vec![0u8; output_report_len.max(APEX5_FORCE_TRIGGER_REPORT_LEN)];
    report[0] = APEX5_CMD_REPORT_ID;
    report[1] = APEX5_MAGIC0;
    report[2] = APEX5_MAGIC1;
    report[3] = APEX5_CMD_SET_FORCE_TRIGGER;
    report[4] = APEX5_FORCE_TRIGGER_PAYLOAD_LEN;
    report[5] = 1; // apply = true on V2 firmware
    report[6] = cmd.side as u8;
    report[7] = cmd.mode as u8;
    report[8..13].copy_from_slice(&cmd.params);
    if cmd.mode == TriggerMode::Race && report[8] == 0 && report[10] == 1 {
        report[10] = 0;
    }
    report
}

/// Builds a ForceAdapt HID output report for the detected Flydigi protocol.
#[cfg(any(windows, test))]
pub(crate) fn build_report(
    protocol: FlydigiProtocol,
    cmd: ForceTriggerCommand,
    output_report_len: usize,
) -> Vec<u8> {
    match protocol {
        FlydigiProtocol::Apex4V1 => build_apex4_report(cmd, output_report_len),
        FlydigiProtocol::Apex5V2 => build_apex5_report(cmd, output_report_len),
    }
}

/// Builds a Flydigi V1 (Apex 4) rumble HID output report (`0x05 0x0F low high`).
#[cfg(any(windows, test))]
pub(crate) fn build_apex4_rumble_report(low: u8, high: u8, output_report_len: usize) -> Vec<u8> {
    let mut report = vec![0u8; output_report_len.max(4)];
    report[0] = APEX4_CMD_REPORT_ID;
    report[1] = APEX4_CMD_RUMBLE;
    report[2] = low;
    report[3] = high;
    report
}

/// Builds a Flydigi V2 (Apex 5 / Vader 5 Pro) rumble HID output report
/// (`0x03 0x5A 0xA5 0x12 6 low high`).
#[cfg(any(windows, test))]
pub(crate) fn build_apex5_rumble_report(low: u8, high: u8, output_report_len: usize) -> Vec<u8> {
    let mut report = vec![0u8; output_report_len.max(APEX5_FORCE_TRIGGER_REPORT_LEN)];
    report[0] = APEX5_CMD_REPORT_ID;
    report[1] = APEX5_MAGIC0;
    report[2] = APEX5_MAGIC1;
    report[3] = APEX5_CMD_SET_RUMBLE;
    report[4] = 6;
    report[5] = low;
    report[6] = high;
    report
}

#[cfg(any(windows, test))]
pub(crate) fn build_rumble_report(
    protocol: FlydigiProtocol,
    low: u8,
    high: u8,
    output_report_len: usize,
) -> Vec<u8> {
    match protocol {
        FlydigiProtocol::Apex4V1 => build_apex4_rumble_report(low, high, output_report_len),
        FlydigiProtocol::Apex5V2 => build_apex5_rumble_report(low, high, output_report_len),
    }
}

fn decode_dpad_and_buttons(b_low: u8, b_high: u8) -> u32 {
    let mut buttons = 0u32;
    if (b_low & 0x01) != 0 {
        buttons |= UP;
    }
    if (b_low & 0x02) != 0 {
        buttons |= RIGHT;
    }
    if (b_low & 0x04) != 0 {
        buttons |= DOWN;
    }
    if (b_low & 0x08) != 0 {
        buttons |= LEFT;
    }
    if (b_low & 0x10) != 0 {
        buttons |= A;
    }
    if (b_low & 0x20) != 0 {
        buttons |= B;
    }
    if (b_low & 0x40) != 0 {
        buttons |= VIEW;
    }
    if (b_low & 0x80) != 0 {
        buttons |= X;
    }
    if (b_high & 0x01) != 0 {
        buttons |= Y;
    }
    if (b_high & 0x02) != 0 {
        buttons |= MENU;
    }
    if (b_high & 0x04) != 0 {
        buttons |= LEFT_SHOULDER;
    }
    if (b_high & 0x08) != 0 {
        buttons |= RIGHT_SHOULDER;
    }
    if (b_high & 0x40) != 0 {
        buttons |= LEFT_STICK;
    }
    if (b_high & 0x80) != 0 {
        buttons |= RIGHT_STICK;
    }
    buttons
}

fn stick_u8_x(raw: u8) -> f32 {
    if raw == 0x7F {
        return 0.0;
    }
    let centered = f32::from(raw) - 127.0;
    if centered < 0.0 {
        (centered / 127.0).clamp(-1.0, 1.0)
    } else {
        (centered / 128.0).clamp(-1.0, 1.0)
    }
}

fn stick_i16(raw: i16) -> f32 {
    (f32::from(raw) / 32767.0).clamp(-1.0, 1.0)
}

/// Parses a Flydigi V1 (Apex 4 DInput) HID input report (`0x04 0xFE ...`)
/// into a [`PadState`].
pub(crate) fn parse_v1_input_report(data: &[u8]) -> Option<PadState> {
    if data.len() < 25 || data[0] != APEX4_INPUT_REPORT_ID || data[1] != APEX4_STATE_MARKER {
        return None;
    }
    Some(PadState {
        buttons: decode_dpad_and_buttons(data[9], data[10]),
        left_trigger: f32::from(data[23]) / 255.0,
        right_trigger: f32::from(data[24]) / 255.0,
        left_x: stick_u8_x(data[17]),
        // V1 Y axes are 0=up, 255=down; GameInput PadState uses +1.0=up.
        left_y: -stick_u8_x(data[19]),
        right_x: stick_u8_x(data[21]),
        right_y: -stick_u8_x(data[22]),
    })
}

/// Parses a Flydigi V2 (Apex 5 / Vader 5 Pro) HID input report
/// (`[0x04] 0x5A 0xA5 0xEF ...`) into a [`PadState`].
pub(crate) fn parse_v2_input_report(data: &[u8]) -> Option<PadState> {
    let payload = if data.len() >= 18
        && data[0] == APEX5_INPUT_REPORT_ID
        && data[1] == APEX5_MAGIC0
        && data[2] == APEX5_MAGIC1
    {
        &data[1..]
    } else if data.len() >= 17 && data[0] == APEX5_MAGIC0 && data[1] == APEX5_MAGIC1 {
        data
    } else {
        return None;
    };
    if payload.len() < 17 || payload[2] != APEX5_CMD_INPUT_REPORT {
        return None;
    }
    let lx = i16::from_le_bytes([payload[3], payload[4]]);
    let ly = i16::from_le_bytes([payload[5], payload[6]]);
    let rx = i16::from_le_bytes([payload[7], payload[8]]);
    let ry = i16::from_le_bytes([payload[9], payload[10]]);
    Some(PadState {
        buttons: decode_dpad_and_buttons(payload[11], payload[12]),
        left_trigger: f32::from(payload[15]) / 255.0,
        right_trigger: f32::from(payload[16]) / 255.0,
        left_x: stick_i16(lx),
        // V2 signed 16-bit Y axes are already +32767=up, matching PadState.
        left_y: stick_i16(ly),
        right_x: stick_i16(rx),
        right_y: stick_i16(ry),
    })
}

#[cfg(any(windows, test))]
pub(crate) fn parse_input_report(protocol: FlydigiProtocol, data: &[u8]) -> Option<PadState> {
    match protocol {
        FlydigiProtocol::Apex4V1 => parse_v1_input_report(data),
        FlydigiProtocol::Apex5V2 => parse_v2_input_report(data),
    }
}

#[cfg(windows)]
static STARTED: AtomicBool = AtomicBool::new(false);
#[cfg(windows)]
static STOP_STATE: Mutex<bool> = Mutex::new(false);
#[cfg(windows)]
static STOP_WAKE: Condvar = Condvar::new();
#[cfg(windows)]
static WORKER: Mutex<Option<std::thread::JoinHandle<()>>> = Mutex::new(None);
#[cfg(any(windows, test))]
static LATEST_PAD: Mutex<Option<(FlydigiProtocol, PadState)>> = Mutex::new(None);
#[cfg(any(windows, test))]
static ASSIGNED_SLOT: AtomicUsize = AtomicUsize::new(usize::MAX);
/// Packed `(low_u8 << 8) | high_u8` wanted rumble speeds for the connected Flydigi pad.
#[cfg(any(windows, test))]
static WANTED_RUMBLE: AtomicU32 = AtomicU32::new(0);

#[cfg(windows)]
fn is_stopping() -> bool {
    *STOP_STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Sleeps up to `dur`, waking immediately if [`stop`] is called.
#[cfg(windows)]
fn sleep_or_stop(dur: std::time::Duration) {
    let guard = STOP_STATE.lock().unwrap_or_else(|e| e.into_inner());
    if !*guard {
        let _ = STOP_WAKE.wait_timeout(guard, dur);
    }
}

/// Returns the connected Flydigi DInput controller's latest [`PadState`] for
/// `slot` (claiming the first free slot not taken by XInput or PlayStation HID).
///
/// For V2 pads (`VID 0x37D7`) that may also expose XInput alongside their
/// vendor ForceAdapt endpoint, skips claiming a duplicate virtual slot while an
/// XInput controller is already active.
#[cfg(any(windows, test))]
pub(super) fn pad_for_slot(slot: usize, any_xinput: bool) -> Option<PadState> {
    let entry = *LATEST_PAD.lock().unwrap_or_else(|e| e.into_inner());
    let Some((protocol, pad)) = entry else {
        if ASSIGNED_SLOT.load(Ordering::Relaxed) == slot {
            ASSIGNED_SLOT.store(usize::MAX, Ordering::Relaxed);
        }
        return None;
    };
    if protocol == FlydigiProtocol::Apex5V2 && any_xinput {
        if ASSIGNED_SLOT.load(Ordering::Relaxed) == slot {
            ASSIGNED_SLOT.store(usize::MAX, Ordering::Relaxed);
        }
        return None;
    }
    let current = ASSIGNED_SLOT.load(Ordering::Relaxed);
    if current == slot {
        return Some(pad);
    }
    if current == usize::MAX
        && ASSIGNED_SLOT
            .compare_exchange(usize::MAX, slot, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
    {
        return Some(pad);
    }
    None
}

#[cfg(not(any(windows, test)))]
pub(super) fn pad_for_slot(_slot: usize, _any_xinput: bool) -> Option<PadState> {
    None
}

/// Queues rumble speeds if `slot` belongs to the connected Flydigi DInput pad.
/// Returns `true` if handled so the caller skips `XInputSetState`.
#[cfg(any(windows, test))]
pub(super) fn rumble_slot(slot: usize, low: u16, high: u16) -> bool {
    if ASSIGNED_SLOT.load(Ordering::Acquire) != slot {
        return false;
    }
    let packed = (u32::from(low >> 8) << 8) | u32::from(high >> 8);
    WANTED_RUMBLE.store(packed, Ordering::Release);
    true
}

#[cfg(not(any(windows, test)))]
pub(super) fn rumble_slot(_slot: usize, _low: u16, _high: u16) -> bool {
    false
}

/// Starts the background Flydigi HID input, rumble, and ForceAdapt bridge
/// thread on Windows. Path pre-filtering avoids opening unrelated HID devices;
/// `LARP_DS_TRIGGERS=0` disables only adaptive trigger effects while keeping
/// 1000 Hz DInput and rumble active.
pub(super) fn start() {
    #[cfg(windows)]
    {
        if STARTED.swap(true, Ordering::AcqRel) {
            return;
        }
        *STOP_STATE.lock().unwrap_or_else(|e| e.into_inner()) = false;
        match std::thread::Builder::new()
            .name("larp-flydigi".into())
            .spawn(win::run_loop)
        {
            Ok(handle) => {
                *WORKER.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
            }
            Err(e) => {
                tracing::warn!(error = %e, "flydigi: could not start bridge thread");
                STARTED.store(false, Ordering::Release);
            }
        }
    }
}

/// Signals the Flydigi bridge thread to release both adaptive triggers to
/// `Normal` and stop rumble, wakes any pending sleep, and joins the worker
/// thread before returning.
pub(super) fn stop() {
    #[cfg(windows)]
    {
        {
            let mut stopping = STOP_STATE.lock().unwrap_or_else(|e| e.into_inner());
            *stopping = true;
            STOP_WAKE.notify_all();
        }
        if let Some(handle) = WORKER.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = handle.join();
        }
        STARTED.store(false, Ordering::Release);
    }
}

#[cfg(windows)]
mod win {
    use std::mem::size_of;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Devices::HumanInterfaceDevice::{
        HIDD_ATTRIBUTES, HIDP_CAPS, HIDP_STATUS_SUCCESS, HidD_FreePreparsedData,
        HidD_GetAttributes, HidD_GetPreparsedData, HidP_GetCaps,
    };
    use windows_sys::Win32::Foundation::{
        CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, ReadFile, WriteFile,
    };

    use super::{
        APEX4_PID, APEX4_VID, ASSIGNED_SLOT, FLYDIGI_VENDOR_USAGE_PAGE, FlydigiProtocol,
        ForceTriggerCommand, LATEST_PAD, TriggerSide, WANTED_RUMBLE, build_report,
        build_rumble_report, classify_flydigi_interface, is_flydigi_hid_path, is_stopping,
        parse_input_report, sleep_or_stop, translate_dualsense,
    };

    const SCAN_INTERVAL: Duration = Duration::from_secs(1);
    const POLL_INTERVAL: Duration = Duration::from_millis(8);
    const WRITE_PACING: Duration = Duration::from_millis(16);

    struct OpenFlydigi {
        handle: HANDLE,
        path_nul: Vec<u16>,
        protocol: FlydigiProtocol,
        input_len: usize,
        output_len: usize,
    }

    impl Drop for OpenFlydigi {
        fn drop(&mut self) {
            // SAFETY: owned valid Win32 HID file handle.
            unsafe { CloseHandle(self.handle) };
        }
    }

    fn write_report(dev: &OpenFlydigi, report: &[u8]) -> bool {
        let mut written = 0u32;
        // SAFETY: synchronous write to a live HID handle with a valid buffer.
        let ok = unsafe {
            WriteFile(
                dev.handle,
                report.as_ptr(),
                report.len() as u32,
                &mut written,
                std::ptr::null_mut(),
            )
        };
        ok != 0 && written as usize == report.len()
    }

    fn release_triggers_and_rumble(dev: &OpenFlydigi) {
        let stop_rumble = build_rumble_report(dev.protocol, 0, 0, dev.output_len);
        let left = build_report(
            dev.protocol,
            ForceTriggerCommand::normal(TriggerSide::Left),
            dev.output_len,
        );
        let right = build_report(
            dev.protocol,
            ForceTriggerCommand::normal(TriggerSide::Right),
            dev.output_len,
        );
        let _ = write_report(dev, &stop_rumble);
        std::thread::sleep(WRITE_PACING);
        let _ = write_report(dev, &left);
        std::thread::sleep(WRITE_PACING);
        let _ = write_report(dev, &right);
    }

    fn spawn_input_reader(
        path_nul: Vec<u16>,
        protocol: FlydigiProtocol,
        input_len: usize,
        done: Arc<AtomicBool>,
    ) {
        let _ = std::thread::Builder::new()
            .name("larp-flydigi-in".into())
            .spawn(move || {
                // SAFETY: NUL-terminated HID path; separate read-only handle so
                // blocking 1000 Hz input reads never stall trigger/rumble writes.
                let handle = unsafe {
                    CreateFileW(
                        path_nul.as_ptr(),
                        GENERIC_READ,
                        FILE_SHARE_READ | FILE_SHARE_WRITE,
                        std::ptr::null(),
                        OPEN_EXISTING,
                        0,
                        std::ptr::null_mut(),
                    )
                };
                if handle == INVALID_HANDLE_VALUE {
                    return;
                }
                let mut buf = vec![0u8; input_len.max(64)];
                while !done.load(Ordering::Acquire) && !is_stopping() {
                    let mut read = 0u32;
                    // SAFETY: live read handle and valid buffer.
                    let ok = unsafe {
                        ReadFile(
                            handle,
                            buf.as_mut_ptr(),
                            buf.len() as u32,
                            &mut read,
                            std::ptr::null_mut(),
                        )
                    };
                    if ok == 0 || done.load(Ordering::Acquire) || is_stopping() {
                        break;
                    }
                    if let Some(pad) = parse_input_report(protocol, &buf[..read as usize]) {
                        *LATEST_PAD.lock().unwrap_or_else(|e| e.into_inner()) =
                            Some((protocol, pad));
                    }
                }
                // SAFETY: owned valid Win32 HID file handle.
                unsafe { CloseHandle(handle) };
            });
    }

    fn open_flydigi() -> Option<OpenFlydigi> {
        static DEGRADED_WARNED: AtomicBool = AtomicBool::new(false);
        for path in super::super::playstation::hid_paths() {
            if !is_flydigi_hid_path(&String::from_utf16_lossy(&path)) {
                continue;
            }
            let mut name = path;
            name.push(0);
            // SAFETY: NUL-terminated Win32 HID interface path; shared open so
            // our input reader thread can share the endpoint cleanly.
            let handle = unsafe {
                CreateFileW(
                    name.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    0,
                    std::ptr::null_mut(),
                )
            };
            if handle == INVALID_HANDLE_VALUE {
                continue;
            }
            let mut attrs = HIDD_ATTRIBUTES {
                Size: size_of::<HIDD_ATTRIBUTES>() as u32,
                ..Default::default()
            };
            // SAFETY: live HID handle and valid attributes struct.
            let attr_ok = unsafe { HidD_GetAttributes(handle, &mut attrs) };
            if !attr_ok {
                unsafe { CloseHandle(handle) };
                continue;
            }
            let mut preparsed = 0;
            // SAFETY: live HID handle.
            if !unsafe { HidD_GetPreparsedData(handle, &mut preparsed) } {
                unsafe { CloseHandle(handle) };
                continue;
            }
            let mut caps = HIDP_CAPS::default();
            // SAFETY: valid preparsed data, freed immediately after query.
            let status = unsafe { HidP_GetCaps(preparsed, &mut caps) };
            unsafe { HidD_FreePreparsedData(preparsed) };
            if status == HIDP_STATUS_SUCCESS {
                if let Some(protocol) = classify_flydigi_interface(
                    attrs.VendorID,
                    attrs.ProductID,
                    caps.UsagePage,
                    caps.OutputReportByteLength,
                ) {
                    return Some(OpenFlydigi {
                        handle,
                        path_nul: name,
                        protocol,
                        input_len: usize::from(caps.InputReportByteLength),
                        output_len: usize::from(caps.OutputReportByteLength),
                    });
                }
                if attrs.VendorID == APEX4_VID
                    && attrs.ProductID == APEX4_PID
                    && caps.UsagePage == FLYDIGI_VENDOR_USAGE_PAGE
                    && caps.OutputReportByteLength > 0
                    && caps.OutputReportByteLength < 64
                    && !DEGRADED_WARNED.swap(true, Ordering::Relaxed)
                {
                    tracing::warn!(
                        output_len = caps.OutputReportByteLength,
                        "flydigi: Apex 4 exposed degraded 32-byte vendor HID; switch to full DInput mode (O + A) for native adaptive triggers"
                    );
                }
            }
            unsafe { CloseHandle(handle) };
        }
        None
    }

    pub(super) fn run_loop() {
        while !is_stopping() {
            let Some(dev) = open_flydigi() else {
                sleep_or_stop(SCAN_INTERVAL);
                continue;
            };
            tracing::info!(
                protocol = ?dev.protocol,
                input_len = dev.input_len,
                output_len = dev.output_len,
                "flydigi: native DInput gamepad, rumble, and ForceAdapt adaptive triggers connected"
            );
            super::super::playstation::set_flydigi_connected(true);
            *LATEST_PAD.lock().unwrap_or_else(|e| e.into_inner()) =
                Some((dev.protocol, super::PadState::default()));

            let reader_done = Arc::new(AtomicBool::new(false));
            spawn_input_reader(
                dev.path_nul.clone(),
                dev.protocol,
                dev.input_len,
                Arc::clone(&reader_done),
            );

            let mut sent_left = ForceTriggerCommand::normal(TriggerSide::Left);
            let mut sent_right = ForceTriggerCommand::normal(TriggerSide::Right);
            let mut sent_rumble = 0u32;
            let mut last_write = Instant::now() - WRITE_PACING;

            // Ensure triggers and motors start clean on connect.
            release_triggers_and_rumble(&dev);

            while !is_stopping() {
                let (next_left, next_right) = if super::super::playstation::enabled() {
                    let wanted = super::super::playstation::triggers();
                    (
                        translate_dualsense(TriggerSide::Left, wanted.left),
                        translate_dualsense(TriggerSide::Right, wanted.right),
                    )
                } else {
                    (
                        ForceTriggerCommand::normal(TriggerSide::Left),
                        ForceTriggerCommand::normal(TriggerSide::Right),
                    )
                };
                let next_rumble = WANTED_RUMBLE.load(Ordering::Acquire);

                let mut disconnected = false;
                if next_left != sent_left {
                    if let Some(wait) = WRITE_PACING.checked_sub(last_write.elapsed()) {
                        std::thread::sleep(wait);
                    }
                    let pkt = build_report(dev.protocol, next_left, dev.output_len);
                    if write_report(&dev, &pkt) {
                        sent_left = next_left;
                        last_write = Instant::now();
                    } else {
                        disconnected = true;
                    }
                }
                if !disconnected && next_right != sent_right {
                    if let Some(wait) = WRITE_PACING.checked_sub(last_write.elapsed()) {
                        std::thread::sleep(wait);
                    }
                    let pkt = build_report(dev.protocol, next_right, dev.output_len);
                    if write_report(&dev, &pkt) {
                        sent_right = next_right;
                        last_write = Instant::now();
                    } else {
                        disconnected = true;
                    }
                }
                if !disconnected && next_rumble != sent_rumble {
                    if let Some(wait) = WRITE_PACING.checked_sub(last_write.elapsed()) {
                        std::thread::sleep(wait);
                    }
                    let low = ((next_rumble >> 8) & 0xFF) as u8;
                    let high = (next_rumble & 0xFF) as u8;
                    let pkt = build_rumble_report(dev.protocol, low, high, dev.output_len);
                    if write_report(&dev, &pkt) {
                        sent_rumble = next_rumble;
                        last_write = Instant::now();
                    } else {
                        disconnected = true;
                    }
                }
                if disconnected {
                    tracing::info!(
                        protocol = ?dev.protocol,
                        "flydigi: ForceAdapt interface disconnected"
                    );
                    break;
                }
                sleep_or_stop(POLL_INTERVAL);
            }

            reader_done.store(true, Ordering::Release);
            if is_stopping() {
                release_triggers_and_rumble(&dev);
            }
            *LATEST_PAD.lock().unwrap_or_else(|e| e.into_inner()) = None;
            ASSIGNED_SLOT.store(usize::MAX, Ordering::Release);
            WANTED_RUMBLE.store(0, Ordering::Release);
            super::super::playstation::set_flydigi_connected(false);
            drop(dev);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::gameinput::ps5_trigger::{Trigger, encode};

    #[test]
    fn hid_path_prefilter_matches_only_flydigi_vid_pid() {
        // Supported Apex 4 V1 (USB & BT, mixed case)
        assert!(is_flydigi_hid_path(
            r"\\?\hid#vid_04b4&pid_2412&mi_00#7&1234&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}"
        ));
        assert!(is_flydigi_hid_path(
            r"\\?\HID#VID_04B4&PID_2412&Col02#8&abcd#{4d1e55b2-f16f-11cf-88cb-001111000030}"
        ));
        // Supported V2 family (0x37D7, PID 0x2xxx)
        assert!(is_flydigi_hid_path(
            r"\\?\hid#vid_37d7&pid_2501&mi_01#7&5678#{4d1e55b2-f16f-11cf-88cb-001111000030}"
        ));
        assert!(is_flydigi_hid_path(
            r"\\?\hid#{00001124-0000-1000-8000-00805f9b34fb}_vid&000237d7_pid&2501#8&1#{4d1e55b2}"
        ));
        // Unrelated devices MUST be rejected before CreateFileW is ever called.
        assert!(!is_flydigi_hid_path(
            r"\\?\hid#vid_054c&pid_0ce6#7&1234#{4d1e55b2}"
        ));
        assert!(!is_flydigi_hid_path(
            r"\\?\hid#vid_045e&pid_028e#7&1234#{4d1e55b2}"
        ));
        assert!(!is_flydigi_hid_path(
            r"\\?\hid#vid_046d&pid_c547#7&1234#{4d1e55b2}"
        ));
        assert!(!is_flydigi_hid_path(
            r"\\?\hid#vid_37d7&pid_1001#7&1234#{4d1e55b2}"
        ));
        assert!(!is_flydigi_hid_path(
            r"\\?\hid#vid_04b4&pid_9999#7&1234#{4d1e55b2}"
        ));
    }

    #[test]
    fn v2_pad_does_not_duplicate_when_xinput_is_active() {
        let state = PadState {
            buttons: A,
            ..PadState::default()
        };
        *LATEST_PAD.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((FlydigiProtocol::Apex5V2, state));
        ASSIGNED_SLOT.store(usize::MAX, Ordering::Release);
        assert_eq!(pad_for_slot(1, true), None);
        assert_eq!(pad_for_slot(0, false), Some(state));
        // Apex 4 V1 (DInput-only) still claims a free slot even when another XInput pad is present.
        *LATEST_PAD.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((FlydigiProtocol::Apex4V1, state));
        ASSIGNED_SLOT.store(usize::MAX, Ordering::Release);
        assert_eq!(pad_for_slot(1, true), Some(state));
        // Clean up global test state.
        *LATEST_PAD.lock().unwrap_or_else(|e| e.into_inner()) = None;
        ASSIGNED_SLOT.store(usize::MAX, Ordering::Release);
    }

    #[test]
    fn flydigi_interface_classifier_matches_apex4_v1_and_apex5_v2() {
        assert_eq!(
            classify_flydigi_interface(0x04B4, 0x2412, 0xFFA0, 64),
            Some(FlydigiProtocol::Apex4V1)
        );
        assert_eq!(classify_flydigi_interface(0x04B4, 0x2412, 0xFFA0, 32), None);
        assert_eq!(classify_flydigi_interface(0x04B4, 0x2412, 0x0001, 64), None);
        assert_eq!(classify_flydigi_interface(0x045E, 0x028E, 0xFFA0, 64), None);

        // V2 family (Apex 5 / Vader 5 Pro: VID 0x37D7, PID 0x2xxx, 32-byte report).
        assert_eq!(
            classify_flydigi_interface(0x37D7, 0x2501, 0xFFA0, 32),
            Some(FlydigiProtocol::Apex5V2)
        );
        assert_eq!(classify_flydigi_interface(0x37D7, 0x2501, 0xFFA0, 16), None);
        assert_eq!(classify_flydigi_interface(0x37D7, 0x1001, 0xFFA0, 32), None);
    }

    #[test]
    fn dualsense_effects_translate_to_expected_forceadapt_commands() {
        // Off / release -> Normal
        assert_eq!(
            translate_dualsense(TriggerSide::Right, encode(Trigger::Off)),
            ForceTriggerCommand::normal(TriggerSide::Right)
        );
        assert_eq!(
            translate_dualsense(TriggerSide::Left, [0u8; 11]),
            ForceTriggerCommand::normal(TriggerSide::Left)
        );

        // Weapon break (zones 2..6, strength 8) -> SniperBreak
        let weapon = translate_dualsense(
            TriggerSide::Right,
            encode(Trigger::Weapon {
                start: 2,
                end: 6,
                strength: 8,
            }),
        );
        assert_eq!(weapon.mode, TriggerMode::SniperBreak);
        assert_eq!(weapon.side, TriggerSide::Right);
        assert_eq!(weapon.params[0], 38); // (2*192+5)/10 = 38
        assert_eq!(weapon.params[1], 77); // (6*192+5)/10 - 38 = 115 - 38 = 77
        assert_eq!(weapon.params[2], 64); // strength 8 * 8

        // Feedback (from zone 5, strength 4) -> Race resistance
        let fb = translate_dualsense(
            TriggerSide::Left,
            encode(Trigger::Feedback {
                position: 5,
                strength: 4,
            }),
        );
        assert_eq!(fb.mode, TriggerMode::Race);
        assert_eq!(fb.params[0], 96); // (5*192+5)/10 = 96
        assert_eq!(fb.params[1], 32); // strength 4 * 8

        // Vibration (zone 4, amp 8, 30 Hz) -> RecoilRattle
        let vib = translate_dualsense(
            TriggerSide::Right,
            encode(Trigger::Vibration {
                position: 4,
                amplitude: 8,
                frequency: 30,
            }),
        );
        assert_eq!(vib.mode, TriggerMode::RecoilRattle);
        assert_eq!(vib.params[0], 77); // (4*192+5)/10 = 77
        assert_eq!(vib.params[1], 1);
        assert_eq!(vib.params[2], 80); // amp 8 * 10
        assert_eq!(vib.params[3], 30); // frequency
    }

    #[test]
    fn apex4_report_framing_keeps_apply_zero_and_pads_to_64_bytes() {
        let cmd = ForceTriggerCommand {
            side: TriggerSide::Right,
            mode: TriggerMode::SniperBreak,
            params: [38, 77, 64, 0, 0],
        };
        let pkt = build_apex4_report(cmd, 64);
        assert_eq!(pkt.len(), 64);
        assert_eq!(
            &pkt[..11],
            &[0x05, 0xA0, 0x01, 0x00, 2, 3, 38, 77, 64, 0, 0]
        );
        assert!(pkt[11..].iter().all(|&b| b == 0));

        // Race with start == 0 clears matchInput byte (report[8]).
        let race = ForceTriggerCommand {
            side: TriggerSide::Left,
            mode: TriggerMode::Race,
            params: [0, 48, 1, 0, 0],
        };
        let rpkt = build_apex4_report(race, 64);
        assert_eq!(rpkt[6], 0);
        assert_eq!(rpkt[7], 48);
        assert_eq!(rpkt[8], 0);
    }

    #[test]
    fn apex5_v2_report_framing_uses_5a_a5_cmd81_and_apply_one() {
        let cmd = ForceTriggerCommand {
            side: TriggerSide::Right,
            mode: TriggerMode::SniperBreak,
            params: [38, 77, 64, 0, 0],
        };
        let pkt = build_apex5_report(cmd, 32);
        assert_eq!(pkt.len(), 32);
        assert_eq!(
            &pkt[..13],
            &[0x03, 0x5A, 0xA5, 0x51, 10, 1, 2, 3, 38, 77, 64, 0, 0]
        );
        assert!(pkt[13..].iter().all(|&b| b == 0));

        // Race with start == 0 clears matchInput byte (report[10]).
        let race = ForceTriggerCommand {
            side: TriggerSide::Left,
            mode: TriggerMode::Race,
            params: [0, 48, 1, 0, 0],
        };
        let rpkt = build_apex5_report(race, 32);
        assert_eq!(rpkt[8], 0);
        assert_eq!(rpkt[9], 48);
        assert_eq!(rpkt[10], 0);
    }

    #[test]
    fn flydigi_v1_and_v2_input_and_rumble_packets_decode_and_encode() {
        // V1 (Apex 4 DInput): 0x04 0xFE, D-pad UP + A + RB + L3, left stick full UP, right trigger 100%.
        let mut v1 = [0u8; 32];
        v1[0] = 0x04;
        v1[1] = 0xFE;
        v1[9] = 0x01 | 0x10; // UP | A
        v1[10] = 0x08 | 0x40; // RB | L3
        v1[17] = 0x7F; // LX center
        v1[19] = 0x00; // LY full UP -> +1.0
        v1[21] = 0xFF; // RX full RIGHT -> +1.0
        v1[22] = 0x7F; // RY center
        v1[23] = 0x00; // LT 0
        v1[24] = 0xFF; // RT 1.0
        let pad1 = parse_v1_input_report(&v1).expect("valid v1 report");
        assert_eq!(pad1.buttons, UP | A | RIGHT_SHOULDER | LEFT_STICK);
        assert_eq!(pad1.left_x, 0.0);
        assert!((pad1.left_y - 1.0).abs() < 1e-4);
        assert!((pad1.right_x - 1.0).abs() < 1e-4);
        assert_eq!(pad1.right_y, 0.0);
        assert_eq!(pad1.left_trigger, 0.0);
        assert!((pad1.right_trigger - 1.0).abs() < 1e-4);

        // V2 (Apex 5 / Vader 5): 0x04 0x5A 0xA5 0xEF, B + MENU, LY=+32767 (UP), LT=255.
        let mut v2 = [0u8; 32];
        v2[0] = 0x04;
        v2[1] = 0x5A;
        v2[2] = 0xA5;
        v2[3] = 0xEF;
        v2[6..8].copy_from_slice(&32767i16.to_le_bytes()); // payload[5..7] = LY
        v2[12] = 0x20; // payload[11] = B
        v2[13] = 0x02; // payload[12] = MENU
        v2[16] = 255; // payload[15] = LT
        let pad2 = parse_v2_input_report(&v2).expect("valid v2 report");
        assert_eq!(pad2.buttons, B | MENU);
        assert!((pad2.left_y - 1.0).abs() < 1e-4);
        assert!((pad2.left_trigger - 1.0).abs() < 1e-4);

        // Rumble packets
        let r1 = build_apex4_rumble_report(0x80, 0x40, 64);
        assert_eq!(r1.len(), 64);
        assert_eq!(&r1[..4], &[0x05, 0x0F, 0x80, 0x40]);
        let r2 = build_apex5_rumble_report(0x80, 0x40, 32);
        assert_eq!(r2.len(), 32);
        assert_eq!(&r2[..7], &[0x03, 0x5A, 0xA5, 0x12, 6, 0x80, 0x40]);
    }
}
