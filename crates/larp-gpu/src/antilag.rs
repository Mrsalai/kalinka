//! AMD Anti-Lag 2: the Radeon driver holds the title's update thread at the
//! start of a game tick until the card can take the frame that tick makes,
//! so the frame's input is read as late as it can be. AMD's counterpart of
//! Reflex ([`crate::reflex`]), and called at the same places:
//!
//! - [`tick`] just before the game tick reads the pads
//!   (`reflex::tick_begin`): the driver's delay.
//! - [`end_of_frame`] where the title's frame goes to be presented, after
//!   its work is submitted (`crate::queue`): a frame generation marker.
//! - [`frame_type`] before each present: whether the picture is a generated
//!   one (FSR frame generation's presents in `crate::dlssfg`, the host's own
//!   in `crate::host`).
//!
//! The interface is the driver's own (`amdxc64.dll`'s
//! `AmdExtD3DCreateInterface`, `IAmdExtAntiLagApi`), as AMD's Anti-Lag 2 SDK
//! (`ffx_antilag2_dx12.h`, MIT, GPUOpen-LibrariesAndSDKs/AntiLag2-SDK) uses
//! it; the structures and numbers below are that header's.
//!
//! Asked for by the `anti_lag` option (`LARP_ANTI_LAG`, default on) and only
//! looked for on an AMD host device; what is asked is given to the driver
//! at the next tick or present. It pauses while frame generation runs:
//! with the layer's own, the driver's delay held frames for about 200 ms
//! (5 FPS) on RX 9070 cards (`LARP_ANTILAG_WITH_FG=1` keeps it for
//! testing), and XeSS frame generation runs Intel's XeLL pacer, which
//! Reflex pauses for too.
//!
//! Ported from VGLALALA/vodka-rdna (3844904, 58caaa3).

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Instant;

use windows::core::{GUID, HRESULT, Interface};

/// `IAmdExtAntiLagApi`'s IID.
const IID_ANTI_LAG: GUID = GUID::from_u128(0x44085fbe_e839_40c5_bf38_0ebc5ab4d0a6);

/// `APIData_v1`: the mode (1 on, 2 off) and a frame rate limit (0 none).
#[repr(C)]
struct ApiDataV1 {
    size: u32,
    version: u32,
    mode: u32,
    control: *const u8,
    control_len: u32,
    max_fps: u32,
}

/// `APIData_v2`: the frame generation markers.
#[repr(C)]
struct ApiDataV2 {
    size: u32,
    version: u32,
    flags: u32,
    frame: u64,
    reserved: [u64; 19],
}

const _: () = assert!(size_of::<ApiDataV1>() == 32 && size_of::<ApiDataV2>() == 176);

/// `APIData_v2::Flags` bits.
const SIGNAL_FG_FRAME_TYPE: u32 = 1 << 2;
const IS_INTERPOLATED_FRAME: u32 = 1 << 3;
const SIGNAL_END_OF_FRAME: u32 = 1 << 5;

/// The interface's vtable: IUnknown's three, then `UpdateAntiLagState`.
#[repr(C)]
struct Vtbl {
    query_interface: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    update: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT,
}

/// The driver's interface (kept for the process: the host device is too).
struct Api(*mut c_void);
// SAFETY: a driver COM object the SDK calls from the update, render and
// present threads alike.
unsafe impl Send for Api {}
unsafe impl Sync for Api {}

impl Api {
    fn update(&self, data: *mut c_void) -> HRESULT {
        // SAFETY: a live IAmdExtAntiLagApi and a structure of the version it
        // names, or null (the delay).
        unsafe {
            let vtbl = *(self.0 as *const *const Vtbl);
            ((*vtbl).update)(self.0, data)
        }
    }
}

static API: OnceLock<Result<Api, String>> = OnceLock::new();
/// Asked for (0 off, 1 on), given to the driver (`NONE` before the first),
/// and whether the driver took it.
static WANTED: AtomicU8 = AtomicU8::new(1);
static GIVEN: AtomicU8 = AtomicU8::new(NONE);
static ACTIVE: AtomicBool = AtomicBool::new(false);
const NONE: u8 = u8::MAX;

/// Since the last line: delays, their microseconds and the longest; calls
/// the driver refused.
static DELAYS: AtomicU64 = AtomicU64::new(0);
static DELAYED_US: AtomicU64 = AtomicU64::new(0);
static LONGEST_US: AtomicU64 = AtomicU64::new(0);
static REFUSED: AtomicU64 = AtomicU64::new(0);

/// Asks for Anti-Lag 2 on or off, from any thread at any time.
pub fn set(on: bool) {
    WANTED.store(u8::from(on), Relaxed);
}

/// Why Anti-Lag 2 is held off while it is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pause {
    /// XeSS frame generation runs Intel's XeLL pacer: two limiters on one
    /// frame (Reflex pauses there too).
    XeLL,
    /// The layer's own frame generation runs (`crate::dlssfg`).
    FrameGeneration,
}

impl Pause {
    fn text(self) -> &'static str {
        match self {
            Pause::XeLL => "Paused while XeSS frame generation uses Intel XeLL.",
            Pause::FrameGeneration => "Paused while frame generation runs.",
        }
    }
}

/// Whether what is asked for is held off: by XeLL whatever else is asked,
/// by the layer's frame generation unless `LARP_ANTILAG_WITH_FG=1`.
fn pause(wanted: bool, xell: bool, generating: bool, with_fg: bool) -> Option<Pause> {
    if !wanted {
        None
    } else if xell {
        Some(Pause::XeLL)
    } else if generating && !with_fg {
        Some(Pause::FrameGeneration)
    } else {
        None
    }
}

fn pause_now() -> Option<Pause> {
    pause(
        WANTED.load(Relaxed) != 0,
        crate::xefg::reserves_latency(),
        crate::dlssfg::running().is_some(),
        with_fg(),
    )
}

/// `LARP_ANTILAG_WITH_FG=1`: keep Anti-Lag 2 on while the layer's frame
/// generation runs.
fn with_fg() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LARP_ANTILAG_WITH_FG").is_some_and(|v| v == "1"))
}

/// For the settings menu: how it stands now.
pub fn status() -> String {
    let wanted = WANTED.load(Relaxed);
    if wanted == 0 {
        return String::new();
    }
    if let Some(pause) = pause_now() {
        return pause.text().to_owned();
    }
    let missing = API.get().and_then(|api| api.as_ref().err());
    status_of(
        wanted,
        GIVEN.load(Relaxed),
        ACTIVE.load(Relaxed),
        missing.map(String::as_str),
    )
}

fn status_of(wanted: u8, given: u8, active: bool, missing: Option<&str>) -> String {
    if wanted == 0 {
        return String::new();
    }
    if given != wanted {
        return "Given to the driver at the title's next frame.".to_owned();
    }
    match missing {
        Some(why) => format!("Not there: {why}."),
        None if !active => "The driver refused it.".to_owned(),
        None => String::new(),
    }
}

fn load() -> Result<Api, String> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let host = crate::host::host().ok_or("no host device")?;
    if crate::vendor::policy().vendor != crate::vendor::Vendor::Amd {
        return Err("Anti-Lag 2 requires an AMD adapter".to_owned());
    }
    let name: Vec<u16> = "amdxc64.dll\0".encode_utf16().collect();
    // SAFETY: a terminated name; the D3D12 runtime loads the module for an
    // AMD device and keeps it while the device lives.
    let module = unsafe { GetModuleHandleW(name.as_ptr()) };
    if module.is_null() {
        return Err("amdxc64.dll is not loaded (not AMD's Windows driver)".into());
    }
    // SAFETY: a loaded module and a terminated name.
    let create = unsafe { GetProcAddress(module, c"AmdExtD3DCreateInterface".as_ptr().cast()) }
        .ok_or("the driver has no AmdExtD3DCreateInterface (update the AMD driver)")?;
    type Create = unsafe extern "C" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
    // SAFETY: the export is of that signature (the SDK's declaration).
    let create: Create = unsafe { std::mem::transmute(create) };
    let mut api: *mut c_void = std::ptr::null_mut();
    // SAFETY: the host device as the outer object, our out pointer.
    let hr = unsafe { create(host.device.as_raw(), &IID_ANTI_LAG, &mut api) };
    if hr.is_err() || api.is_null() {
        return Err(format!(
            "the driver has no Anti-Lag 2 ({hr:?}; Adrenalin 24.x or newer has it)"
        ));
    }
    let api = Api(api);
    // Off to begin with, as the SDK's Initialize does.
    let hr = api.update(&mut v1(false) as *mut ApiDataV1 as *mut c_void);
    if hr.is_err() {
        // SAFETY: the reference the driver gave us.
        unsafe {
            let vtbl = *(api.0 as *const *const Vtbl);
            ((*vtbl).release)(api.0);
        }
        return Err(format!("the driver refused Anti-Lag 2 ({hr:?})"));
    }
    Ok(api)
}

fn v1(on: bool) -> ApiDataV1 {
    ApiDataV1 {
        size: size_of::<ApiDataV1>() as u32,
        version: 1,
        mode: if on { 1 } else { 2 },
        control: std::ptr::null(),
        control_len: 0,
        max_fps: 0,
    }
}

/// The interface while Anti-Lag 2 is on; a change of what is asked for is
/// given to the driver first.
fn api() -> Option<&'static Api> {
    let wanted = wanted_now();
    if GIVEN.load(Relaxed) != wanted {
        give(wanted);
    }
    if !ACTIVE.load(Relaxed) {
        return None;
    }
    API.get()?.as_ref().ok()
}

/// What is asked for, off while [`pause`] holds it.
fn wanted_now() -> u8 {
    match pause_now() {
        None => WANTED.load(Relaxed),
        Some(pause) => {
            static SAID: [AtomicBool; 2] = [const { AtomicBool::new(false) }; 2];
            if !SAID[pause as usize].swap(true, Relaxed) {
                tracing::info!("Anti-Lag 2: {}", pause.text());
            }
            0
        }
    }
}

#[cold]
fn give(wanted: u8) {
    static GIVING: Mutex<()> = Mutex::new(());
    let _one = GIVING.lock().unwrap_or_else(PoisonError::into_inner);
    if GIVEN.load(Relaxed) == wanted {
        return;
    }
    let on = wanted != 0;
    // Off with the driver's interface never looked for: nothing to tell it.
    let api = if on {
        Some(API.get_or_init(load))
    } else {
        API.get()
    };
    let active = match api {
        None => false,
        Some(Err(why)) => {
            if on {
                tracing::info!("Anti-Lag 2: not available: {why}");
            }
            false
        }
        Some(Ok(api)) => {
            let hr = api.update(&mut v1(on) as *mut ApiDataV1 as *mut c_void);
            if hr.is_err() {
                tracing::warn!(?hr, "Anti-Lag 2: the driver refused the mode");
                false
            } else if on {
                tracing::info!(
                    "Anti-Lag 2: on; the update thread waits before each game tick for as long as the driver says"
                );
                true
            } else {
                tracing::info!("Anti-Lag 2: off");
                false
            }
        }
    };
    ACTIVE.store(active, Relaxed);
    GIVEN.store(wanted, Relaxed);
}

/// The title's update thread is about to run a game tick (and read the
/// pads): the driver's delay.
pub(crate) fn tick() {
    let Some(api) = api() else { return };
    let _zone = larp_tracy::zone!("Anti-Lag 2: the driver's delay before the game tick");
    let before = Instant::now();
    // S_OK and S_FALSE are both fine (the SDK's Update).
    if api.update(std::ptr::null_mut()).is_err() {
        REFUSED.fetch_add(1, Relaxed);
    }
    let waited = before.elapsed().as_micros() as u64;
    // The slot of the latency limiter's wait; Reflex has none on this card.
    crate::host::note_hitch_us(crate::host::HITCH_REFLEX, waited);
    DELAYS.fetch_add(1, Relaxed);
    DELAYED_US.fetch_add(waited, Relaxed);
    LONGEST_US.fetch_max(waited, Relaxed);
}

fn mark(flags: u32) {
    let Some(api) = api() else { return };
    let mut data = ApiDataV2 {
        size: size_of::<ApiDataV2>() as u32,
        version: 2,
        flags,
        frame: 0,
        reserved: [0; 19],
    };
    if api
        .update(&mut data as *mut ApiDataV2 as *mut c_void)
        .is_err()
    {
        REFUSED.fetch_add(1, Relaxed);
    }
}

/// The title's frame goes to be presented: its work has been submitted (the
/// SDK's `MarkEndOfFrameRendering`; needed with frame generation, harmless
/// without).
pub(crate) fn end_of_frame() {
    mark(SIGNAL_END_OF_FRAME);
}

/// Just before a present: whether its picture is a generated one (the SDK's
/// `SetFrameGenFrameType`).
pub(crate) fn frame_type(generated: bool) {
    mark(frame_type_flags(generated));
}

fn frame_type_flags(generated: bool) -> u32 {
    SIGNAL_FG_FRAME_TYPE | if generated { IS_INTERPOLATED_FRAME } else { 0 }
}

/// The log's line of what was counted since the last, while it is on.
pub(crate) fn line() {
    if !ACTIVE.load(Relaxed) {
        return;
    }
    let delays = DELAYS.swap(0, Relaxed);
    tracing::debug!(
        "Anti-Lag 2 since the last line: {} delays before a game tick, {:.1} ms on average, the longest {:.1} ms; calls refused {}",
        delays,
        DELAYED_US.swap(0, Relaxed) as f64 / 1e3 / delays.max(1) as f64,
        LONGEST_US.swap(0, Relaxed) as f64 / 1e3,
        REFUSED.swap(0, Relaxed),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_structures_and_flags_are_the_sdks() {
        // unused0, unused1, signalFgFrameType, isInterpolatedFrame,
        // signalGetUserInputIdx, signalEndOfFrameIdx: bits 0..5.
        assert_eq!(SIGNAL_FG_FRAME_TYPE, 4);
        assert_eq!(IS_INTERPOLATED_FRAME, 8);
        assert_eq!(SIGNAL_END_OF_FRAME, 32);
        assert_eq!(frame_type_flags(false), 4);
        assert_eq!(frame_type_flags(true), 12);
        assert_eq!(std::mem::offset_of!(ApiDataV1, control), 16);
        assert_eq!(std::mem::offset_of!(ApiDataV1, max_fps), 28);
        assert_eq!(std::mem::offset_of!(ApiDataV2, frame), 16);
        assert_eq!(v1(true).mode, 1);
        assert_eq!(v1(false).mode, 2);
    }

    #[test]
    fn frame_generation_pauses_it_unless_kept_and_xell_always() {
        assert_eq!(pause(false, true, true, false), None);
        assert_eq!(pause(true, false, false, false), None);
        assert_eq!(
            pause(true, false, true, false),
            Some(Pause::FrameGeneration)
        );
        assert_eq!(pause(true, false, true, true), None);
        for (generating, with_fg) in [(false, false), (true, false), (true, true)] {
            assert_eq!(pause(true, true, generating, with_fg), Some(Pause::XeLL));
        }
    }

    #[test]
    fn the_menu_says_what_holds_it() {
        assert_eq!(status_of(0, 0, false, Some("no host device")), "");
        assert_eq!(
            status_of(1, NONE, false, None),
            "Given to the driver at the title's next frame."
        );
        assert_eq!(
            status_of(1, 0, false, None),
            "Given to the driver at the title's next frame."
        );
        assert_eq!(
            status_of(1, 1, false, Some("no host device")),
            "Not there: no host device."
        );
        assert_eq!(status_of(1, 1, false, None), "The driver refused it.");
        assert_eq!(status_of(1, 1, true, None), "");
    }
}
