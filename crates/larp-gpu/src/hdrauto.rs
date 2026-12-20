//! Windows HDR switched on for the game (`LARP_HDR=1`, the launcher's HDR on) on the primary monitor,
//! when it can show HDR and Windows has it off; switched off
//! again when the game ends ([`restore`]), only if this run turned it on. `LARP_HDR_AUTO=0`: left as it is.
//! After RHI's HDR Auto-Toggle (RankFTW/RHI, GPL-3.0; its `HdrAutoToggle`); written here against Windows'
//! display-config calls. Ported from larp-frontier (GPL-3.0-or-later), crates/larp-gpu/src/hdrauto.rs.

use std::sync::Mutex;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Luid {
    low: u32,
    high: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Header {
    kind: u32,
    size: u32,
    adapter: Luid,
    id: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct PathInfo {
    source_adapter: Luid,
    source_id: u32,
    source_mode: u32,
    source_flags: u32,
    target_adapter: Luid,
    target_id: u32,
    target_rest: [u32; 9],
    flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ModeInfo {
    bytes: [u32; 16],
}

#[repr(C)]
struct ColorInfo {
    header: Header,
    value: u32,
    encoding: u32,
    bits: u32,
}

#[repr(C)]
struct ColorState {
    header: Header,
    value: u32,
}

#[repr(C)]
struct SourceName {
    header: Header,
    name: [u16; 32],
}

const QDC_ONLY_ACTIVE_PATHS: u32 = 2;
const GET_SOURCE_NAME: u32 = 1;
const GET_ADVANCED_COLOR_INFO: u32 = 9;
const SET_ADVANCED_COLOR_STATE: u32 = 10;

#[link(name = "user32")]
unsafe extern "system" {
    fn GetDisplayConfigBufferSizes(flags: u32, paths: *mut u32, modes: *mut u32) -> i32;
    fn QueryDisplayConfig(
        flags: u32,
        paths: *mut u32,
        path: *mut PathInfo,
        modes: *mut u32,
        mode: *mut ModeInfo,
        topology: *mut u32,
    ) -> i32;
    fn DisplayConfigGetDeviceInfo(packet: *mut Header) -> i32;
    fn DisplayConfigSetDeviceInfo(packet: *const Header) -> i32;
    fn EnumDisplayDevicesW(
        device: *const u16,
        number: u32,
        info: *mut DisplayDeviceW,
        flags: u32,
    ) -> i32;
}

#[repr(C)]
struct DisplayDeviceW {
    cb: u32,
    device_name: [u16; 32],
    device_string: [u16; 128],
    state_flags: u32,
    device_id: [u16; 128],
    device_key: [u16; 128],
}

/// The GDI device name of the primary display (`\\.\DISPLAY1`), or empty.
fn primary_device() -> String {
    let mut dd = DisplayDeviceW {
        cb: size_of::<DisplayDeviceW>() as u32,
        device_name: [0; 32],
        device_string: [0; 128],
        state_flags: 0,
        device_id: [0; 128],
        device_key: [0; 128],
    };
    // SAFETY: Windows' own call with a buffer of the size it says.
    let ok = unsafe { EnumDisplayDevicesW(std::ptr::null(), 0, &mut dd, 0) } != 0;
    if !ok || dd.state_flags & 4 == 0 {
        return String::new();
    }
    let end = dd.device_name.iter().position(|&c| c == 0).unwrap_or(32);
    String::from_utf16_lossy(&dd.device_name[..end])
}

/// The target this run switched HDR on for (to switch it off at the end).
static TURNED_ON: Mutex<Option<(Luid, u32)>> = Mutex::new(None);

/// The active display path whose source is the GDI device `device` (`\\.\DISPLAY1`): its target.
fn target_of(device: &str) -> Option<(Luid, u32)> {
    let (mut np, mut nm) = (0u32, 0u32);
    // SAFETY: Windows' own calls with buffers of the sizes it gives.
    unsafe {
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm) != 0 {
            return None;
        }
        let mut paths = vec![
            PathInfo {
                source_adapter: Luid::default(),
                source_id: 0,
                source_mode: 0,
                source_flags: 0,
                target_adapter: Luid::default(),
                target_id: 0,
                target_rest: [0; 9],
                flags: 0
            };
            np as usize
        ];
        let mut modes = vec![ModeInfo { bytes: [0; 16] }; nm as usize];
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut np,
            paths.as_mut_ptr(),
            &mut nm,
            modes.as_mut_ptr(),
            std::ptr::null_mut(),
        ) != 0
        {
            return None;
        }
        for p in &paths[..np as usize] {
            let mut n = SourceName {
                header: Header {
                    kind: GET_SOURCE_NAME,
                    size: size_of::<SourceName>() as u32,
                    adapter: p.source_adapter,
                    id: p.source_id,
                },
                name: [0; 32],
            };
            if DisplayConfigGetDeviceInfo(&mut n.header) != 0 {
                continue;
            }
            let end = n.name.iter().position(|&c| c == 0).unwrap_or(32);
            if String::from_utf16_lossy(&n.name[..end]).eq_ignore_ascii_case(device) {
                return Some((p.target_adapter, p.target_id));
            }
        }
    }
    None
}

/// (supported, on) of HDR on a target.
fn state(t: (Luid, u32)) -> Option<(bool, bool)> {
    let mut c = ColorInfo {
        header: Header {
            kind: GET_ADVANCED_COLOR_INFO,
            size: size_of::<ColorInfo>() as u32,
            adapter: t.0,
            id: t.1,
        },
        value: 0,
        encoding: 0,
        bits: 0,
    };
    // SAFETY: a packet of the size it says.
    (unsafe { DisplayConfigGetDeviceInfo(&mut c.header) } == 0)
        .then_some((c.value & 1 != 0, c.value & 2 != 0))
}

fn set(t: (Luid, u32), on: bool) -> bool {
    let s = ColorState {
        header: Header {
            kind: SET_ADVANCED_COLOR_STATE,
            size: size_of::<ColorState>() as u32,
            adapter: t.0,
            id: t.1,
        },
        value: u32::from(on),
    };
    // SAFETY: a packet of the size it says.
    unsafe { DisplayConfigSetDeviceInfo(&s.header) == 0 }
}

/// Restores Windows HDR on an unhandled exception (the title's fastfail, an
/// access violation in the host). A hard kill (`TerminateProcess`) and power
/// loss cannot be caught.
unsafe extern "system" fn on_unhandled(
    _: *const windows_sys::Win32::System::Diagnostics::Debug::EXCEPTION_POINTERS,
) -> i32 {
    restore();
    windows_sys::Win32::System::Diagnostics::Debug::EXCEPTION_CONTINUE_SEARCH
}

/// Installs [`on_unhandled`] once per process.
fn watch_for_crash() {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: Windows' own call; `on_unhandled` stays valid for the
        // process lifetime and chains to whatever filter was there before.
        unsafe {
            windows_sys::Win32::System::Diagnostics::Debug::SetUnhandledExceptionFilter(Some(
                on_unhandled,
            ));
        }
    });
}

/// At the start, before the swap chain is made: Windows HDR on for the game's monitor if the game is to
/// show HDR, the monitor can, and it is off.
pub fn start() {
    if !crate::hdr::hdr_enabled() || !crate::hdr::hdr_auto_enabled() {
        return;
    }
    let device = primary_device();
    let Some(t) = target_of(&device) else {
        tracing::info!(
            device,
            "HDR auto-toggle: the monitor's display path not found; Windows HDR left as it is"
        );
        return;
    };
    match state(t) {
        Some((true, false)) => {
            if set(t, true) {
                *TURNED_ON.lock().unwrap_or_else(|e| e.into_inner()) = Some(t);
                watch_for_crash();
                tracing::info!(
                    device,
                    "HDR auto-toggle: Windows HDR switched on for the game (off again when it ends; LARP_HDR_AUTO=0 leaves it)"
                );
                // The display takes a moment to change mode.
                std::thread::sleep(std::time::Duration::from_millis(1500));
            } else {
                tracing::warn!(device, "HDR auto-toggle: Windows refused to switch HDR on");
            }
        }
        Some((false, _)) => tracing::info!(
            device,
            "HDR auto-toggle: this monitor cannot show HDR; the game runs in SDR"
        ),
        Some((true, true)) => tracing::info!(device, "HDR auto-toggle: Windows HDR already on"),
        None => tracing::info!(device, "HDR auto-toggle: the monitor's HDR state not read"),
    }
}

/// At the end: Windows HDR off again if [`start`] switched it on.
pub fn restore() {
    if let Some(t) = TURNED_ON.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = set(t, false);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn layouts() {
        assert_eq!(size_of::<super::Header>(), 20);
        assert_eq!(size_of::<super::PathInfo>(), 72);
        assert_eq!(size_of::<super::ModeInfo>(), 64);
        assert_eq!(size_of::<super::ColorInfo>(), 32);
        assert_eq!(size_of::<super::ColorState>(), 24);
        assert_eq!(size_of::<super::SourceName>(), 84);
    }
}
