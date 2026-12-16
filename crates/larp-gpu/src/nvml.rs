//! The device's own free memory, from NVML (Proton's `nvml.dll` forwards to the
//! Linux library). The system's budget (vkd3d's) ignores display buffers, other
//! processes and the driver's overhead, and the driver misbehaves where the card
//! is truly full: this gives [`ceiling`], what the device can hold in all.
//!
//! One background thread, started once; it is never on the render path.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::Duration;

use windows_sys::Win32::Foundation::{GetLastError, HMODULE};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

const POLL: Duration = Duration::from_millis(250);

/// The ceiling in bytes; 0: none (no NVML, or no device picked).
static CEILING: AtomicU64 = AtomicU64::new(0);
/// The system's latest count of the card's memory in use ([`note_used`]).
static USED: AtomicU64 = AtomicU64::new(0);
static STARTED: AtomicBool = AtomicBool::new(false);
/// Consecutive failed reads after which the ceiling is let go.
const LOST_AFTER: u32 = 4;

/// The most the device can hold in all: what the system counts in use here
/// plus the device's free. The layer's own allocations cancel out of it.
pub(crate) fn ceiling_of(used: u64, free: u64) -> u64 {
    used.saturating_add(free)
}

pub(crate) fn ceiling() -> u64 {
    CEILING.load(Relaxed)
}

/// The system's latest `used`, for the thread's next ceiling.
pub(crate) fn note_used(used: u64) {
    USED.store(used, Relaxed);
}

/// The one device whose total is within 5% of the adapter's `dedicated`
/// bytes; none for no match or several.
fn pick(totals: &[u64], dedicated: u64) -> Option<usize> {
    let near = |t: u64| t.abs_diff(dedicated) <= dedicated / 20;
    let mut found = totals.iter().enumerate().filter(|&(_, &t)| near(t));
    match (found.next(), found.next()) {
        (Some((i, _)), None) if dedicated != 0 => Some(i),
        _ => None,
    }
}

pub(crate) fn started() -> bool {
    STARTED.load(Relaxed)
}

/// Starts the thread, once, when the adapter's memory is known (`dedicated`
/// nonzero: else a later call tries again).
pub(crate) fn start(dedicated: u64) {
    if dedicated == 0 || STARTED.swap(true, Relaxed) {
        return;
    }
    let spawned = std::thread::Builder::new().name("larp-nvml".into()).spawn(move || run(dedicated));
    if let Err(error) = spawned {
        tracing::info!(%error, "NVML: the thread did not start; no device ceiling");
    }
}

/// The count of failed reads in a row after one more read, `ok` or not.
fn streak(errors: u32, ok: bool) -> u32 {
    if ok { 0 } else { errors.saturating_add(1) }
}

#[repr(C)]
#[derive(Default)]
struct Memory {
    total: u64,
    free: u64,
    used: u64,
}

fn run(dedicated: u64) {
    if let Err(why) = poll(dedicated) {
        CEILING.store(0, Relaxed);
        tracing::info!("NVML: {why}; no device ceiling");
    }
}

/// Where Proton keeps its `nvml.dll`: each `WINEDLLPATH` entry's PE folder, as a
/// Wine path. Proton puts its NVML folder there and deletes any copy from the
/// prefix, but Wine's loader does not search it for a plain `nvml.dll`.
pub(crate) fn proton_candidates(winedllpath: &str) -> Vec<String> {
    winedllpath
        .split(':')
        .filter(|entry| entry.starts_with('/'))
        .map(|entry| format!("Z:{}\\x86_64-windows\\nvml.dll", entry.trim_end_matches('/').replace('/', "\\")))
        .collect()
}

fn load(name: &str) -> HMODULE {
    let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
    // SAFETY: a null-terminated name.
    unsafe { LoadLibraryW(wide.as_ptr()) }
}

fn poll(dedicated: u64) -> Result<(), String> {
    let mut module = load("nvml.dll");
    if module.is_null() {
        let path = std::env::var("WINEDLLPATH").unwrap_or_default();
        if let Some(found) = proton_candidates(&path).iter().map(|c| load(c)).find(|m| !m.is_null()) {
            module = found;
        }
    }
    if module.is_null() {
        // SAFETY: reads this thread's last error, left by the failed load.
        let error = unsafe { GetLastError() };
        return Err(format!("nvml.dll did not load (error {error})"));
    }
    macro_rules! export {
        ($name:literal) => {
            // SAFETY: a null-terminated name, a module that stays loaded.
            match unsafe { GetProcAddress(module, concat!($name, "\0").as_ptr()) } {
                // SAFETY: the export has the signature NVML's header gives it,
                // which the place this goes to declares.
                Some(export) => unsafe { std::mem::transmute(export) },
                None => return Err(concat!("nvml.dll has no ", $name).into()),
            }
        };
    }
    let init: unsafe extern "C" fn() -> i32 = export!("nvmlInit_v2");
    let count: unsafe extern "C" fn(*mut u32) -> i32 = export!("nvmlDeviceGetCount_v2");
    let handle: unsafe extern "C" fn(u32, *mut *mut c_void) -> i32 = export!("nvmlDeviceGetHandleByIndex_v2");
    let info: unsafe extern "C" fn(*mut c_void, *mut Memory) -> i32 = export!("nvmlDeviceGetMemoryInfo");
    let check = |what: &str, code: i32| if code == 0 { Ok(()) } else { Err(format!("{what} returned {code}")) };
    // SAFETY: NVML's documented calls, with out pointers of our own.
    unsafe {
        check("nvmlInit_v2", init())?;
        let mut n = 0u32;
        check("nvmlDeviceGetCount_v2", count(&mut n))?;
        let mut devices = Vec::new();
        let mut totals = Vec::new();
        for i in 0..n {
            let mut d = std::ptr::null_mut();
            check("nvmlDeviceGetHandleByIndex_v2", handle(i, &mut d))?;
            let mut m = Memory::default();
            check("nvmlDeviceGetMemoryInfo", info(d, &mut m))?;
            devices.push(d);
            totals.push(m.total);
        }
        let device = pick(&totals, dedicated)
            .map(|i| devices[i])
            .ok_or_else(|| format!("no one device of {n} matches the adapter's {} MB", dedicated >> 20))?;
        tracing::info!("NVML: device ceiling on ({} MB device)", dedicated >> 20);
        let mut errors = 0;
        loop {
            let mut m = Memory::default();
            let ok = info(device, &mut m) == 0;
            errors = streak(errors, ok);
            if ok {
                CEILING.store(ceiling_of(USED.load(Relaxed), m.free), Relaxed);
            } else if errors == LOST_AFTER {
                CEILING.store(0, Relaxed);
                tracing::info!("NVML: {LOST_AFTER} reads in a row failed; no device ceiling until one succeeds");
            }
            std::thread::sleep(POLL);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_error_streak_resets_on_success() {
        let mut errors = 0;
        for want in [1, 2, 3, LOST_AFTER] {
            errors = streak(errors, false);
            assert_eq!(errors, want);
        }
        assert_eq!(streak(errors, true), 0);
    }

    #[test]
    fn nvml_picks_the_one_device_matching_the_adapter() {
        const GB: u64 = 1 << 30;
        assert_eq!(pick(&[], 16 * GB), None);
        assert_eq!(pick(&[8 * GB], 16 * GB), None);
        assert_eq!(pick(&[8 * GB, 16 * GB - (200 << 20)], 16 * GB), Some(1));
        assert_eq!(pick(&[16 * GB, 16 * GB], 16 * GB), None);
        assert_eq!(pick(&[16 * GB], 0), None);
    }

    #[test]
    fn proton_nvml_is_looked_up_in_each_winedllpath_entry() {
        assert_eq!(
            proton_candidates("/opt/p/files/lib/wine/nvidia-libs/nvml/wine/:relative:/usr/lib/wine"),
            [
                "Z:\\opt\\p\\files\\lib\\wine\\nvidia-libs\\nvml\\wine\\x86_64-windows\\nvml.dll",
                "Z:\\usr\\lib\\wine\\x86_64-windows\\nvml.dll",
            ]
        );
        assert!(proton_candidates("").is_empty());
    }
}
