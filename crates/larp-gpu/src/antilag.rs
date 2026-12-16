//! AMD Anti-Lag 2: the driver holds the title's update thread just before a
//! game tick reads its input, so a frame does not wait in the queue behind
//! another (what Reflex is on NVIDIA, [`crate::reflex`], whose place in the
//! tick it takes). Off by default; `anti_lag` in the settings (F10), live, or
//! `LARP_ANTILAG2=1`. Native Windows with a Radeon driver that has it.
//!
//! Taken from PR #1114 (ilovetoscam), itself adapted from LarpCity 5258cb8a
//! (gabrielcorreabsb via RedHex and eikkapine/jaxe), after GPUOpen's
//! AntiLag2-SDK 390aa4a8 `ffx_antilag2_dx12.h`: the state is given only when
//! it changes, and a null update right before the input is read waits.
//!
//! With FSR frame generation the driver is told where the title's frame has
//! been sent and, at each present, whether the picture is a generated one.
//! With DLSS or XeSS frame generation it stands aside, and with FSR's where
//! the graphics queue presents (no [`crate::presentqueue`]): on an RX 9070 XT
//! the driver then held every tick for 140 to 190 ms, 5 to 7 frames a second
//! in place of 45. A wait that long again and again ends it anywhere.

// Copyright (c) 2024 Advanced Micro Devices, Inc. All rights reserved.
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
// The above copyright notice and this permission notice shall be included in
// all copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
// THE SOFTWARE.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use windows::core::{GUID, HRESULT, Interface};

/// `IAmdExtAntiLagApi` (`44085fbe-e839-40c5-bf38-0ebc5ab4d0a6`).
const IID_ANTI_LAG: GUID = GUID::from_u128(0x44085fbe_e839_40c5_bf38_0ebc5ab4d0a6);

/// SDK `APIData_v1`: 32 bytes.
#[repr(C)]
struct ApiDataV1 {
    size: u32,
    version: u32,
    /// [`MODE_ON`] or [`MODE_OFF`].
    mode: u32,
    control: *const u8,
    control_len: u32,
    max_fps: u32,
}
const _: () = assert!(std::mem::size_of::<ApiDataV1>() == 32);

/// The SDK's modes (`ffx_antilag2_dx12.h`: 0 quiet, 1 on, 2 off).
const MODE_ON: u32 = 1;
const MODE_OFF: u32 = 2;

impl ApiDataV1 {
    fn mode(mode: u32) -> ApiDataV1 {
        ApiDataV1 { size: 32, version: 1, mode, control: std::ptr::null(), control_len: 0, max_fps: 0 }
    }
}

/// `IUnknown` + `Update`.
#[repr(C)]
struct Vtbl {
    _query: usize,
    _add_ref: usize,
    release: unsafe extern "system" fn(this: *mut c_void) -> u32,
    update: unsafe extern "system" fn(this: *mut c_void, data: *mut c_void) -> HRESULT,
}

// AMD AntiLag2-SDK ffx_antilag2_dx12.h, APIData_v2 and Context.
// Explicit padding keeps all bytes initialized across the driver boundary.
#[repr(C)]
struct FrameData {
    size: u32,
    version: u32,
    flags: u32,
    pad: u32,
    index: u64,
    reserved: [u64; 19],
}

#[derive(Clone, Copy)]
enum Signal {
    EndRendering,
    Present(bool),
}

impl Signal {
    fn packet(self) -> FrameData {
        let flags = match self {
            Self::EndRendering => 1 << 5,
            Self::Present(interpolated) => (1 << 2) | ((interpolated as u32) << 3),
        };
        FrameData { size: 176, version: 2, flags, pad: 0, index: 0, reserved: [0; 19] }
    }
}

/// The driver's interface.
struct Api(*mut c_void);

const _: () = {
    assert!(std::mem::size_of::<FrameData>() == 176);
    assert!(std::mem::offset_of!(FrameData, index) == 16);
};
// SAFETY: the SDK permits render, input and presentation threads to share this interface.
unsafe impl Send for Api {}
// SAFETY: immutable after publication. Only the input thread changes the mode.
unsafe impl Sync for Api {}

impl Api {
    fn signal(&self, signal: Signal) -> HRESULT {
        let mut data = signal.packet();
        // SAFETY: same live SDK interface as update, with a v2 packet for this call.
        unsafe {
            let vtbl = *(self.0 as *const *const Vtbl);
            ((*vtbl).update)(self.0, std::ptr::from_mut(&mut data).cast())
        }
    }

    /// Set a mode only on changes. A null payload performs the per-frame wait.
    fn update(&self, mode: Option<u32>) -> HRESULT {
        let mut data = mode.map(ApiDataV1::mode);
        // SAFETY: live interface returned by AmdExtD3DCreateInterface; first word is its vtable;
        // `data` lives through the call.
        unsafe {
            let vtbl = *(self.0 as *const *const Vtbl);
            ((*vtbl).update)(self.0, data.as_mut().map_or(std::ptr::null_mut(), |d| std::ptr::from_mut(d).cast()))
        }
    }
}

impl Drop for Api {
    fn drop(&mut self) {
        // SAFETY: `Api` owns the one reference AmdExtD3DCreateInterface handed
        // out; releasing it once here frees an interface `create()` refused.
        unsafe {
            let vtbl = *(self.0 as *const *const Vtbl);
            ((*vtbl).release)(self.0);
        }
    }
}

fn create(device: &windows::Win32::Graphics::Direct3D12::ID3D12Device) -> Result<Api, String> {
    use windows::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
    use windows::core::s;
    type Create = unsafe extern "C" fn(
        outer: *mut c_void,
        riid: *const GUID,
        out: *mut *mut c_void,
    ) -> HRESULT;
    // SAFETY: queries already-loaded AMD D3D12 user-mode driver DLL.
    let module = unsafe { GetModuleHandleA(s!("amdxc64.dll")) }
        .map_err(|_| "amdxc64.dll not loaded".to_owned())?;
    // SAFETY: resolves documented AMD extension factory export.
    let proc = unsafe { GetProcAddress(module, s!("AmdExtD3DCreateInterface")) }
        .ok_or_else(|| "driver does not export AmdExtD3DCreateInterface".to_owned())?;
    // SAFETY: matches AMD Anti-Lag 2 SDK factory signature.
    let create_fn: Create = unsafe { std::mem::transmute(proc) };
    let mut out = std::ptr::null_mut();
    // SAFETY: host D3D12 device passed as outer IUnknown; out is local stack storage.
    let hr = unsafe { create_fn(device.as_raw(), &IID_ANTI_LAG, &mut out) };
    if hr.is_err() || out.is_null() {
        return Err(format!("driver returned no IAmdExtAntiLagApi ({hr:?})"));
    }
    let api = Api(out);
    let hr = api.update(Some(MODE_OFF));
    if hr.0 != 0 {
        return Err(format!("driver refused Anti-Lag 2 initialization ({hr:?})"));
    }
    Ok(api)
}

/// A change of the state where there is one, then the wait while it is on.
fn advance(enabled: &mut bool, suspended: bool, mut call: impl FnMut(Option<u32>) -> HRESULT) -> Result<(), HRESULT> {
    let desired = !suspended;
    if *enabled != desired {
        let hr = call(Some(if desired { MODE_ON } else { MODE_OFF }));
        if hr.is_err() {
            return Err(hr);
        }
        *enabled = desired;
    }
    if desired {
        let hr = call(None);
        if hr.is_err() {
            return Err(hr);
        }
    }
    Ok(())
}

static API: OnceLock<Result<Api, String>> = OnceLock::new();
/// Asked for (settings); the driver has it on; it refused a frame's signal.
static WANTED: AtomicBool = AtomicBool::new(false);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static REFUSED: AtomicBool = AtomicBool::new(false);
/// The driver held tick after tick far too long ([`Holds`]): off until asked
/// for anew.
static STUCK: AtomicBool = AtomicBool::new(false);
/// The waits since the log's last line.
static WAITS: AtomicU64 = AtomicU64::new(0);
static WAITED_US: AtomicU64 = AtomicU64::new(0);
static LONGEST_US: AtomicU64 = AtomicU64::new(0);

/// Asks for it, from any thread at any time; taken at the next game tick.
pub fn set(on: bool) {
    if WANTED.swap(on, Ordering::AcqRel) != on {
        REFUSED.store(false, Ordering::Release);
        STUCK.store(false, Ordering::Release);
    }
}

/// For the settings menu: how it stands now.
pub fn status() -> String {
    if !WANTED.load(Ordering::Acquire) {
        return String::new();
    }
    if !here() {
        return "Not there: needs a Radeon card on Windows.".to_owned();
    }
    if let Some(Err(why)) = API.get() {
        return format!("Not there: {why}.");
    }
    if STUCK.load(Ordering::Acquire) {
        return "Stopped: the driver held the frames far too long. Off and on again tries anew.".to_owned();
    }
    if ACTIVE.load(Ordering::Acquire) {
        return String::new();
    }
    if REFUSED.load(Ordering::Acquire) {
        return "Paused: the driver refused it with frame generation.".to_owned();
    }
    if crate::xefg::presents() || crate::dlssfg::dlss_wanted() {
        return "Paused while DLSS or XeSS frame generation is on.".to_owned();
    }
    if crate::dlssfg::generated_each() != 0 && !crate::presentqueue::on() {
        return "Paused: with FSR frame generation it needs LARP_PRESENT_QUEUE=1.".to_owned();
    }
    "Given to the driver at the next game tick.".to_owned()
}

/// Whether this card and system can have it at all (false until the host's
/// device is made).
pub fn here() -> bool {
    larp_shader::emit::host_is_amd() && !crate::host::on_wine()
}

/// Whether it stands aside: not asked for, another generator's, or the
/// driver refused a signal and frames are being generated.
fn suspend(wanted: bool, other: bool, generating: bool, fsr: bool, refused: bool) -> bool {
    !wanted || other || (generating && (!fsr || refused))
}

/// Waits of the driver in a row that no frame rate worth playing at needs.
struct Holds(u32);

impl Holds {
    const LONG_US: u64 = 60_000;
    const MOST: u32 = 10;

    /// True once there were too many.
    fn add(&mut self, waited_us: u64) -> bool {
        self.0 = if waited_us < Self::LONG_US { 0 } else { self.0 + 1 };
        self.0 >= Self::MOST && std::mem::take(&mut self.0) != 0
    }
}

fn refuse(hr: HRESULT) {
    if !REFUSED.swap(true, Ordering::AcqRel) {
        tracing::warn!(?hr, "Anti-Lag 2: the driver refused a frame's signal; paused while frames are generated");
    }
}

/// Never waits for the input side's lock: the driver may be holding that
/// thread back for the very submission or present in progress here.
fn signal(signal: Signal) {
    if !ACTIVE.load(Ordering::Acquire) || REFUSED.load(Ordering::Acquire) {
        return;
    }
    if let Some(Ok(api)) = API.get() {
        let hr = api.signal(signal);
        if hr.is_err() {
            refuse(hr);
        }
    }
}

/// With FSR frame generation, once a frame of the title: all of it was sent.
pub(crate) fn end_rendering() {
    signal(Signal::EndRendering);
}

/// With FSR frame generation, right before each present.
pub(crate) fn before_flip(interpolated: bool) {
    signal(Signal::Present(interpolated));
}

/// The title's update thread is about to run a game tick, which reads the
/// input: the driver's wait, where it is on.
pub(crate) fn tick_start() {
    if !here() {
        return;
    }
    // Held by the one thread that ticks; never by one that presents.
    static ENABLED: Mutex<bool> = Mutex::new(false);
    let mut enabled = ENABLED.lock().unwrap_or_else(|e| e.into_inner());
    let suspended = suspend(
        WANTED.load(Ordering::Acquire),
        crate::xefg::presents() || crate::dlssfg::dlss_wanted(),
        crate::dlssfg::generated_each() != 0,
        crate::dlssfg::running() == Some(crate::dlssfg::Generator::Fsr) && crate::presentqueue::on(),
        REFUSED.load(Ordering::Acquire),
    ) || STUCK.load(Ordering::Acquire);
    if suspended && !*enabled {
        return;
    }
    if API.get().is_none() {
        let Some(host) = crate::host::host() else { return };
        let made = create(&host.device);
        match &made {
            Ok(_) => tracing::info!("Anti-Lag 2: the driver has it"),
            Err(why) => tracing::warn!(%why, "Anti-Lag 2: not available"),
        }
        let _ = API.set(made);
    }
    let Some(Ok(api)) = API.get() else { return };
    let was = *enabled;
    let before = Instant::now();
    let result = advance(&mut enabled, suspended, |mode| api.update(mode));
    ACTIVE.store(*enabled && result.is_ok(), Ordering::Release);
    if let Err(hr) = result {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| tracing::warn!(?hr, "Anti-Lag 2: the driver refused an update (said once)"));
    } else if was != *enabled {
        tracing::info!(on = *enabled, "Anti-Lag 2: switched");
    }
    if *enabled {
        let waited = before.elapsed().as_micros() as u64;
        crate::host::note_hitch_us(crate::host::HITCH_REFLEX, waited);
        WAITS.fetch_add(1, Ordering::Relaxed);
        WAITED_US.fetch_add(waited, Ordering::Relaxed);
        LONGEST_US.fetch_max(waited, Ordering::Relaxed);
        static HOLDS: Mutex<Holds> = Mutex::new(Holds(0));
        if HOLDS.lock().unwrap_or_else(|e| e.into_inner()).add(waited) {
            STUCK.store(true, Ordering::Release);
            tracing::warn!(
                waited_ms = waited / 1000,
                "Anti-Lag 2: the driver held {} frames in a row far too long; off until it is switched on again",
                Holds::MOST
            );
        }
    }
}

/// The log's line, on and off, so that the two can be compared.
pub(crate) fn line() {
    if !here() {
        return;
    }
    let waits = WAITS.swap(0, Ordering::Relaxed);
    let waited = WAITED_US.swap(0, Ordering::Relaxed);
    let longest = LONGEST_US.swap(0, Ordering::Relaxed);
    let Some((frames, median, p95)) = crate::latency::take() else { return };
    tracing::info!(
        "latency: input read to present {median:.1} ms (95% within {p95:.1}) over {frames} frames; Anti-Lag 2 {}, {waits} waits, {:.1} ms on average, the longest {:.1} ms",
        if ACTIVE.load(Ordering::Acquire) { "on" } else { "off" },
        waited as f64 / 1e3 / waits.max(1) as f64,
        longest as f64 / 1e3,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_runs_when_asked_for_and_stands_aside_for_other_generators() {
        for mask in 0u8..32 {
            let [wanted, other, generating, fsr, refused] = [1, 2, 4, 8, 16].map(|b| mask & b != 0);
            let runs = wanted && !other && (!generating || (fsr && !refused));
            assert_eq!(!suspend(wanted, other, generating, fsr, refused), runs);
        }
    }

    #[test]
    fn only_long_waits_in_a_row_stop_it() {
        let mut holds = Holds(0);
        for _ in 0..3 {
            assert!((1..Holds::MOST).all(|_| !holds.add(190_000)));
            assert!(!holds.add(12_000));
        }
        assert!((1..Holds::MOST).all(|_| !holds.add(140_000)));
        assert!(holds.add(140_000));
        assert!(!holds.add(140_000), "counted anew");
    }

    #[test]
    fn generated_then_real_has_one_end_marker_and_two_frame_types() {
        let frames = [Signal::EndRendering, Signal::Present(true), Signal::Present(false)];
        assert_eq!(frames.map(|s| s.packet().flags), [32, 12, 4]);
        for s in frames {
            let p = s.packet();
            assert_eq!((p.size, p.version, p.index, p.reserved), (176, 2, 0, [0; 19]));
        }
    }

    #[test]
    fn only_transitions_send_state_and_only_real_ticks_wait() {
        let mut enabled = false;
        let mut calls = Vec::new();
        for fg in [true, false, false, true, true, false] {
            advance(&mut enabled, fg, |arg| {
                calls.push(arg);
                HRESULT(0)
            }).unwrap();
        }
        assert_eq!(calls, [Some(MODE_ON), None, None, Some(MODE_OFF), Some(MODE_ON), None]);
    }

    #[test]
    fn refused_transitions_preserve_previous_mode_and_skip_sleep() {
        for mut enabled in [false, true] {
            let previous = enabled;
            assert!(advance(&mut enabled, previous, |arg| {
                assert!(arg.is_some());
                HRESULT(-1)
            }).is_err());
            assert_eq!(enabled, previous);
        }
    }

    #[test]
    #[ignore = "requires native Windows with a supported Radeon driver"]
    fn radeon_device_anti_lag_smoke() {
        use windows::Win32::Graphics::{Direct3D::D3D_FEATURE_LEVEL_12_0, Direct3D12::*, Dxgi::*};
        // SAFETY: local DXGI enumeration and D3D12 creation, COM wrappers own the returned references.
        let device: ID3D12Device = unsafe {
            let factory = CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0)).unwrap();
            let adapter = (0..).map_while(|i| factory.EnumAdapters1(i).ok())
                .find(|a| a.GetDesc1().unwrap().VendorId == 0x1002).expect("AMD adapter");
            let mut device = None;
            D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device).unwrap();
            device.unwrap()
        };
        static TEST_API: OnceLock<Api> = OnceLock::new();
        let api = TEST_API.get_or_init(|| create(&device).unwrap());
        let mut enabled = false;
        for fg in [false, false, true, true, false, true] {
            advance(&mut enabled, fg, |arg| api.update(arg)).unwrap();
        }
        assert!(!enabled);
        advance(&mut enabled, false, |arg| api.update(arg)).unwrap();
        use windows::Win32::Graphics::Dxgi::Common::*;
        // SAFETY: offscreen composition chain, no HWND or display changes.
        unsafe {
            let factory = CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0)).unwrap();
            let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()).unwrap();
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: 128,
                Height: 64,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                Scaling: DXGI_SCALING_STRETCH,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                ..Default::default()
            };
            let swap: IDXGISwapChain3 = factory.CreateSwapChainForComposition(&queue, &desc, None).unwrap().cast().unwrap();
            api.signal(Signal::EndRendering).ok().unwrap();
            for generated in [true, false] {
                api.signal(Signal::Present(generated)).ok().unwrap();
                let result = swap.Present(0, DXGI_PRESENT(0));
                println!("offscreen Present interpolated={generated}: {result:?}");
                result.ok().unwrap();
            }
            device.GetDeviceRemovedReason().unwrap();
        }
        advance(&mut enabled, true, |arg| api.update(arg)).unwrap();
    }
}
