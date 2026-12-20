//! Optional NVML telemetry for the active D3D12 adapter.

use std::ffi::c_void;
use std::ptr::null_mut;

use windows::Win32::Foundation::LUID;
use windows::Win32::Graphics::Direct3D12::ID3D12Device;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, DXGI_ERROR_NOT_FOUND, IDXGIFactory4,
};
use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};

type Device = *mut c_void;
type InitOrShutdown = unsafe extern "C" fn() -> i32;
type Count = unsafe extern "C" fn(*mut u32) -> i32;
type ByIndex = unsafe extern "C" fn(u32, *mut Device) -> i32;
type Temperature = unsafe extern "C" fn(Device, u32, *mut u32) -> i32;
type PowerUsage = unsafe extern "C" fn(Device, *mut u32) -> i32;
#[cfg(feature = "replay")]
type ClockInfo = unsafe extern "C" fn(Device, u32, *mut u32) -> i32;

struct Nvml {
    module: HMODULE,
    shutdown: Option<InitOrShutdown>,
}

impl Drop for Nvml {
    fn drop(&mut self) {
        // SAFETY: balance our successful init, if any, before releasing the DLL.
        unsafe {
            if let Some(shutdown) = self.shutdown {
                shutdown();
            }
            FreeLibrary(self.module);
        }
    }
}

pub(crate) struct Telemetry {
    _nvml: Nvml,
    gpu: Device,
    temperature: Option<Temperature>,
    power: Option<PowerUsage>,
    #[cfg(feature = "replay")]
    clock: Option<ClockInfo>,
}

// NVML indices and DXGI enumeration order are independent. Some Windows
// drivers do not export nvmlDeviceGetLuid. Require a single NVIDIA board
// in both enumerations and match the selected D3D device by LUID in DXGI.
fn unique_target(target: LUID, boards: &[LUID]) -> bool {
    boards == [target] && target != LUID::default()
}

fn only_nvidia(target: LUID) -> Option<bool> {
    // SAFETY: the factory owns its adapter references throughout enumeration.
    unsafe {
        let factory = CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0)).ok()?;
        let mut boards = Vec::new();
        for index in 0.. {
            let desc = match factory.EnumAdapters1(index) {
                Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => return Some(unique_target(target, &boards)),
                result => result.ok()?.GetDesc1().ok()?,
            };
            if crate::vendor::Vendor::from(desc.VendorId) == crate::vendor::Vendor::Nvidia {
                boards.push(desc.AdapterLuid);
            }
        }
        None
    }
}

impl Telemetry {
    pub(crate) fn new(device: &ID3D12Device) -> Option<Self> {
        // SAFETY: the borrowed D3D12 device is live. Linked nodes share a LUID.
        let (target, nodes) = unsafe { (device.GetAdapterLuid(), device.GetNodeCount()) };
        if nodes != 1 || !only_nvidia(target)? {
            return None;
        }
        // SAFETY: NUL-terminated name, restricted to the system directory.
        let module = unsafe {
            LoadLibraryExW(
                windows_sys::w!("nvml.dll"),
                null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
        Self::from_module(module)
    }

    // Takes ownership of the system library handle, including on an early return.
    fn from_module(module: HMODULE) -> Option<Self> {
        if module.is_null() {
            return None;
        }
        let mut nvml = Nvml {
            module,
            shutdown: None,
        };
        macro_rules! symbol {
            ($name:literal, $ty:ty) => {{
                // SAFETY: each name below is paired with its NVML C signature.
                // The guard owns the module throughout lookup and use.
                unsafe {
                    let proc = GetProcAddress(module, windows_sys::s!($name))?;
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(proc)
                }
            }};
        }
        let init = symbol!("nvmlInit_v2", InitOrShutdown);
        let shutdown = symbol!("nvmlShutdown", InitOrShutdown);
        let count = symbol!("nvmlDeviceGetCount_v2", Count);
        let by_index = symbol!("nvmlDeviceGetHandleByIndex_v2", ByIndex);
        let temperature = (|| Some(symbol!("nvmlDeviceGetTemperature", Temperature)))();
        let power = (|| Some(symbol!("nvmlDeviceGetPowerUsage", PowerUsage)))();
        #[cfg(feature = "replay")]
        let clock = (|| Some(symbol!("nvmlDeviceGetClockInfo", ClockInfo)))();

        // SAFETY: NVML is initialized before enumeration. All outputs are writable.
        unsafe {
            if init() != 0 {
                return None;
            }
            nvml.shutdown = Some(shutdown);
            let mut n = 0;
            let mut gpu = null_mut();
            if !single_device(count(&mut n), n) || by_index(0, &mut gpu) != 0 || gpu.is_null() {
                return None;
            }
            Some(Self {
                _nvml: nvml,
                gpu,
                temperature,
                power,
                #[cfg(feature = "replay")]
                clock,
            })
        }
    }

    pub(crate) fn celsius(&self) -> Option<u32> {
        const NVML_TEMPERATURE_GPU: u32 = 0;
        let mut degrees = 0;
        // SAFETY: the session owns the live device and the output is writable.
        let status = unsafe { (self.temperature?)(self.gpu, NVML_TEMPERATURE_GPU, &mut degrees) };
        (status == 0 && degrees != u32::MAX).then_some(degrees)
    }

    pub(crate) fn watts(&self) -> Option<f32> {
        let read = self.power?;
        let mut mw = 0;
        // SAFETY: the session owns the live device and the output is writable.
        let status = unsafe { read(self.gpu, &mut mw) };
        power_watts(status, mw)
    }

    #[cfg(feature = "replay")]
    pub(crate) fn mhz(&self) -> Option<u32> {
        const NVML_CLOCK_GRAPHICS: u32 = 0;
        let mut mhz = 0;
        // SAFETY: self keeps the library and NVML session alive for this handle.
        let status = unsafe { (self.clock?)(self.gpu, NVML_CLOCK_GRAPHICS, &mut mhz) };
        (status == 0 && mhz != 0).then_some(mhz)
    }
}

fn single_device(status: i32, count: u32) -> bool {
    status == 0 && count == 1
}

fn power_watts(status: i32, mw: u32) -> Option<f32> {
    (status == 0 && mw != 0 && mw != u32::MAX).then_some(mw as f32 * 0.001)
}

/// Owned by the panel worker. Avoid running NVML shutdown and FreeLibrary
/// from a thread-local destructor. Retry a failed probe on the next F9
/// session or adapter change, not on every refresh.
#[derive(Default)]
pub(crate) struct PanelProbe {
    key: Option<(u32, LUID)>,
    telemetry: Option<Telemetry>,
}

impl PanelProbe {
    pub(crate) fn get(&mut self, session: u32, host: &crate::host::Host) -> Option<&Telemetry> {
        // SAFETY: the host owns this D3D12 device for the call.
        let luid = unsafe { host.device.GetAdapterLuid() };
        self.get_or_open(session, luid, || Telemetry::new(&host.device))
    }

    fn get_or_open(&mut self, session: u32, luid: LUID, open: impl FnOnce() -> Option<Telemetry>) -> Option<&Telemetry> {
        if self.key != Some((session, luid)) {
            self.telemetry = None;
            self.telemetry = open();
            self.key = Some((session, luid));
        }
        self.telemetry.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_nvml_is_cached_until_adapter_or_session_changes() {
        let mut probe = PanelProbe::default();
        let a = LUID { LowPart: 1, HighPart: 0 };
        let b = LUID { LowPart: 2, HighPart: 0 };
        let mut attempts = 0;
        for (session, luid) in [(0, a), (0, a), (0, b), (1, b), (1, b)] {
            assert!(probe.get_or_open(session, luid, || {
                attempts += 1;
                Telemetry::from_module(null_mut())
            }).is_none());
        }
        assert_eq!(attempts, 3);
    }

    #[test]
    fn ambiguous_devices_or_wrong_adapter_hide_readings() {
        let a = LUID { LowPart: 1, HighPart: 0 };
        let b = LUID { LowPart: 1, HighPart: 1 };
        assert!(unique_target(a, &[a]));
        assert!(!unique_target(a, &[]));
        assert!(!unique_target(a, &[b]));
        assert!(!unique_target(a, &[a, b]));
        assert!(!unique_target(a, &[b, a]));
        assert!(!unique_target(LUID::default(), &[LUID::default()]));
        assert!(single_device(0, 1));
        assert!(!single_device(0, 0));
        assert!(!single_device(0, 2));
        assert!(!single_device(3, 1));
    }

    #[test]
    fn hud_uses_milliwatts_and_omits_unavailable_power() {
        assert!((power_watts(0, 173_250).unwrap() - 173.25).abs() < 0.001);
        assert_eq!(power_watts(3, 12_500), None);
        assert_eq!(power_watts(0, 0), None);
        assert_eq!(power_watts(0, u32::MAX), None);
    }
}
