//! The display and what the system shell does for a title: HDR mode, screen
//! timeout deferrals, launching URIs, screenshots.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::ffi::{c_char, c_void};
use std::io::Write;
#[cfg(any(test, not(windows)))]
use std::time::{SystemTime, UNIX_EPOCH};

use super::xgameruntime::{
    Guid, HRESULT, Interface, Methods, NOT_SUPPORTED, Object, add_ref, missing, put, text,
};

/// HDR mode; asked for with this interface id since 2020.
pub const HDR_PROVIDER: Guid = Guid::new(
    0x03f0_fe74,
    0xfdd9,
    0x4e5c,
    [0xb6, 0x30, 0xf9, 0x33, 0x9c, 0x47, 0xac, 0xc5],
);
pub const HDR_IID: Guid = Guid::new(
    0x35f0_7670,
    0x706e,
    0x4bfb,
    [0x94, 0x76, 0x09, 0x07, 0x98, 0xc5, 0xeb, 0xf3],
);
/// Launching URIs and screen timeout deferrals; the interface id is the
/// provider's.
pub const SHELL: Guid = Guid::new(
    0x1b33_9674,
    0x328d,
    0x4283,
    [0xa2, 0x00, 0x31, 0x71, 0xf1, 0x8d, 0x36, 0x39],
);
/// Screenshots and clips.
pub const CAPTURE_PROVIDER: Guid = Guid::new(
    0xa4f1_aee2,
    0x4bf1,
    0x4485,
    [0xb0, 0x08, 0xa7, 0xc2, 0x6d, 0x52, 0xac, 0x27],
);
/// As the title (2026) asks for it; it calls 0x28 (take a
/// screenshot) with the public API's arguments.
pub const CAPTURE_IID_2026: Guid = Guid::new(
    0x22e6_72d7,
    0xb4e3,
    0x406c,
    [0xbd, 0x50, 0x8f, 0x0d, 0x25, 0x23, 0x6f, 0x9e],
);

pub static HDR_OBJECT: Object = Object::new("hdr", &HDR_VTABLE);
pub static SHELL_OBJECT: Object = Object::new("shell", &SHELL_VTABLE);
pub static CAPTURE_OBJECT: Object = Object::new("capture", &CAPTURE_VTABLE);

pub const INTERFACES: &[Interface] = &[
    (HDR_PROVIDER, HDR_IID, &HDR_OBJECT),
    (SHELL, SHELL, &SHELL_OBJECT),
    (CAPTURE_PROVIDER, CAPTURE_IID_2026, &CAPTURE_OBJECT),
];

type This = *const Object;

/// 1: enabled (HDR10 when `hdr = on` / `LARP_HDR=1` and the Windows display is in HDR),
/// 2: disabled (SDR).
extern "system" fn try_enable_hdr(_: This, preference: u32, info: *mut c_void) -> u32 {
    if let Some([min, max, max_full]) = larp_gpu::hdr::display_info() {
        if !info.is_null() {
            // XDisplayHdrModeInfo: { f32 minToneMapLuminance, maxToneMapLuminance, maxFullFrameToneMapLuminance }
            // SAFETY: title-provided out struct of 3 f32s.
            unsafe {
                info.cast::<[f32; 3]>().write([min, max, max_full]);
            }
        }
        tracing::info!(preference, min, max, max_full, "HDR mode: enabled (HDR10)");
        return 1;
    }
    tracing::debug!(preference, "HDR mode: disabled (SDR presentation)");
    2
}

/// Nothing launches URIs for the title: no store, browser or console app
/// exists here, and the console's are online services.
extern "system" fn launch_uri(_: This, _user: *const c_void, uri: *const c_char) -> HRESULT {
    tracing::debug!(uri = text(uri).unwrap_or_default(), "URI: not launched");
    NOT_SUPPORTED
}

/// A deferral keeps the host display on, as on the console, through a
/// power request; the handle is that request.
extern "system" fn acquire_deferral(_: This, out: *mut *mut c_void) -> HRESULT {
    use windows_sys::Win32::System::Power::{
        PowerCreateRequest, PowerRequestDisplayRequired, PowerSetRequest,
    };
    use windows_sys::Win32::System::Threading::{
        POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT,
    };
    if out.is_null() {
        return super::xasync::E_INVALIDARG;
    }
    let mut reason: Vec<u16> = "Title display deferral\0".encode_utf16().collect();
    let mut context = REASON_CONTEXT {
        Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
        ..Default::default()
    };
    context.Reason.SimpleReasonString = reason.as_mut_ptr();
    // SAFETY: a valid context; the string is copied by the call.
    let request = unsafe { PowerCreateRequest(&context) };
    if request as isize == -1 {
        return last_error();
    }
    // SAFETY: the request we just created.
    if unsafe { PowerSetRequest(request, PowerRequestDisplayRequired) } == 0 {
        let hr = last_error();
        // SAFETY: as above; not handed out.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(request) };
        return hr;
    }
    put(out, request)
}

extern "system" fn close_deferral(_: This, handle: *mut c_void) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Power::{PowerClearRequest, PowerRequestDisplayRequired};
    if !handle.is_null() {
        // SAFETY: a request from `acquire_deferral`.
        unsafe {
            PowerClearRequest(handle, PowerRequestDisplayRequired);
            CloseHandle(handle);
        }
    }
}

fn last_error() -> HRESULT {
    // SAFETY: no preconditions.
    let code = unsafe { windows_sys::Win32::Foundation::GetLastError() };
    (0x8007_0000 | (code & 0xffff)) as i32
}

/// XAppCaptureTakeScreenshotResult from XAppCapture.h.
#[repr(C)]
struct XAppCaptureTakeScreenshotResult {
    local_id: [u8; 250],
    available_formats: u16,
}

const _: () = assert!(size_of::<XAppCaptureTakeScreenshotResult>() == 252);
const _: () = assert!(align_of::<XAppCaptureTakeScreenshotResult>() == 2);
const _: () = assert!(std::mem::offset_of!(XAppCaptureTakeScreenshotResult, local_id) == 0);
const _: () =
    assert!(std::mem::offset_of!(XAppCaptureTakeScreenshotResult, available_formats) == 250);

impl XAppCaptureTakeScreenshotResult {
    fn sdr(id: &str) -> Option<Self> {
        const SDR: u16 = 1;
        let mut result = Self {
            local_id: [0; 250],
            available_formats: SDR,
        };
        if id.len() >= result.local_id.len() {
            return None;
        }
        result.local_id[..id.len()].copy_from_slice(id.as_bytes());
        Some(result)
    }
}

extern "system" fn take_screenshot(
    _: This,
    _user: *const c_void,
    result: *mut XAppCaptureTakeScreenshotResult,
) -> HRESULT {
    screenshot_with(result, save_screenshot)
}

type Screenshot = Result<XAppCaptureTakeScreenshotResult, Box<dyn std::error::Error>>;

fn screenshot_with(
    result: *mut XAppCaptureTakeScreenshotResult,
    save: impl FnOnce() -> Screenshot,
) -> HRESULT {
    use windows_sys::Win32::Foundation::E_FAIL;

    if result.is_null() {
        return super::xasync::E_INVALIDARG;
    }
    match save() {
        Ok(value) => put(result, value),
        Err(e) => {
            static FIRST: std::sync::Once = std::sync::Once::new();
            FIRST.call_once(|| tracing::warn!(error = %e, "screenshot: PNG not saved, check the data directory and try again in photo mode (said once)"));
            E_FAIL
        }
    }
}

#[cfg(windows)]
fn windows_pictures_dir() -> Option<std::path::PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;

    #[repr(C)]
    struct KnownFolderGuid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    // FOLDERID_Pictures: {33E28130-4E1E-4676-835A-98395C3BC3BB}
    const FOLDERID_PICTURES: KnownFolderGuid = KnownFolderGuid {
        data1: 0x33e2_8130,
        data2: 0x4e1e,
        data3: 0x4676,
        data4: [0x83, 0x5a, 0x98, 0x39, 0x5c, 0x3b, 0xc3, 0xbb],
    };

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHGetKnownFolderPath(
            rfid: *const KnownFolderGuid,
            flags: u32,
            token: *mut c_void,
            path: *mut *mut u16,
        ) -> HRESULT;
    }

    let mut raw: *mut u16 = std::ptr::null_mut();
    // SAFETY: valid GUID pointer and out pointer; freed via CoTaskMemFree on S_OK.
    let hr = unsafe { SHGetKnownFolderPath(&FOLDERID_PICTURES, 0, std::ptr::null_mut(), &mut raw) };
    if hr < 0 || raw.is_null() {
        return None;
    }
    // SAFETY: null-terminated UTF-16 string allocated by SHGetKnownFolderPath.
    let path = unsafe {
        let mut len = 0usize;
        while *raw.add(len) != 0 {
            len += 1;
        }
        let wide = std::slice::from_raw_parts(raw, len);
        let os = OsString::from_wide(wide);
        windows::Win32::System::Com::CoTaskMemFree(Some(raw.cast()));
        std::path::PathBuf::from(os)
    };
    (!path.as_os_str().is_empty()).then_some(path)
}

pub(crate) fn screenshot_dir() -> std::path::PathBuf {
    if let Some(custom) = std::env::var_os("LARP_SCREENSHOT_DIR") {
        if !custom.is_empty() {
            return std::path::PathBuf::from(custom);
        }
    }
    #[cfg(windows)]
    if let Some(pics) = windows_pictures_dir() {
        return pics.join("Grand Theft Auto VI");
    }
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        return std::path::PathBuf::from(profile)
            .join("Pictures")
            .join("Grand Theft Auto VI");
    }
    if let Ok(cfg) = larp_core::config::Config::load() {
        if let Ok(dir) = cfg.data_subdir("screenshots") {
            return dir;
        }
    }
    std::path::PathBuf::from("screenshots")
}

pub(crate) fn screenshot_stem() -> String {
    static LAST_SEC: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    static SAME_SEC_SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::SYSTEMTIME;
        use windows_sys::Win32::System::SystemInformation::GetLocalTime;
        let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
        // SAFETY: valid out pointer to SYSTEMTIME.
        unsafe { GetLocalTime(&mut st) };
        let key = (u64::from(st.wYear) << 36)
            | (u64::from(st.wMonth) << 32)
            | (u64::from(st.wDay) << 24)
            | (u64::from(st.wHour) << 16)
            | (u64::from(st.wMinute) << 8)
            | u64::from(st.wSecond);
        let prev = LAST_SEC.swap(key, std::sync::atomic::Ordering::Relaxed);
        let n = if prev == key {
            SAME_SEC_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
        } else {
            SAME_SEC_SEQ.store(1, std::sync::atomic::Ordering::Relaxed);
            1
        };
        if n == 1 {
            return format!(
                "GTA6_{:04}-{:02}-{:02}_{:02}-{:02}-{:02}",
                st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
            );
        }
        return format!(
            "GTA6_{:04}-{:02}-{:02}_{:02}-{:02}-{:02}_{n}",
            st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
        );
    }

    #[cfg(not(windows))]
    {
        let ts_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let seq = SAME_SEC_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        let _ = LAST_SEC.load(std::sync::atomic::Ordering::Relaxed);
        format!("GTA6_{ts_ms}_{seq}")
    }
}

fn save_screenshot() -> Screenshot {
    let folder = screenshot_dir();
    std::fs::create_dir_all(&folder)?;
    let captured = larp_gpu::capture::photo::capture_photo()?;
    let local_id = screenshot_stem();
    let result = XAppCaptureTakeScreenshotResult::sdr(&local_id).ok_or("screenshot ID too long")?;
    let path = folder.join(format!("{local_id}.png"));
    larp_core::policy::ensure_outside_repo(&path)?;
    write_new(&path, |file| file.write_all(&captured.png))?;
    if let Some(tiff) = captured.tiff {
        let tiff_path = folder.join(format!("{local_id}.tif"));
        larp_core::policy::ensure_outside_repo(&tiff_path)?;
        write_new(&tiff_path, |file| file.write_all(&tiff))?;
        tracing::info!(
            path = %tiff_path.display(),
            width = captured.width,
            height = captured.height,
            pre_tonemap_hdr = captured.pre_tonemap_hdr,
            %local_id,
            "screenshot: saved 16-bit TIFF"
        );
    }
    if let Some(exr) = captured.exr {
        let exr_path = folder.join(format!("{local_id}.exr"));
        larp_core::policy::ensure_outside_repo(&exr_path)?;
        write_new(&exr_path, |file| file.write_all(&exr))?;
        tracing::info!(
            path = %path.display(),
            exr = %exr_path.display(),
            width = captured.width,
            height = captured.height,
            pre_tonemap_hdr = captured.pre_tonemap_hdr,
            %local_id,
            "screenshot: saved PNG + RAW OpenEXR"
        );
    } else {
        tracing::info!(
            path = %path.display(),
            width = captured.width,
            height = captured.height,
            %local_id,
            "screenshot: saved PNG"
        );
    }
    Ok(result)
}

fn write_new(
    path: &std::path::Path,
    write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let mut file = std::fs::File::create_new(path)?;
    if let Err(error) = write(&mut file) {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(error);
    }
    Ok(())
}

static HDR_VTABLE: Methods<5> = Methods([
    missing::<0> as *const (),
    add_ref as *const (),
    add_ref as *const (),
    missing::<3> as *const (),
    try_enable_hdr as *const (), // 0x20
]);

static SHELL_VTABLE: Methods<6> = Methods([
    missing::<0> as *const (),
    add_ref as *const (),
    add_ref as *const (),
    launch_uri as *const (),       // 0x18
    acquire_deferral as *const (), // 0x20
    close_deferral as *const (),   // 0x28
]);

static CAPTURE_VTABLE: Methods<6> = Methods([
    missing::<0> as *const (),
    add_ref as *const (),
    add_ref as *const (),
    missing::<3> as *const (),    // 0x18 diagnostic screenshot
    missing::<4> as *const (),    // 0x20 diagnostic clip
    take_screenshot as *const (), // 0x28
]);

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::E_FAIL;

    #[test]
    fn screenshot_layout_and_sdr_id_are_exact() {
        type Output = XAppCaptureTakeScreenshotResult;
        assert_eq!((size_of::<Output>(), align_of::<Output>()), (252, 2));
        assert_eq!(std::mem::offset_of!(Output, local_id), 0);
        assert_eq!(std::mem::offset_of!(Output, available_formats), 250);
        assert_eq!(CAPTURE_VTABLE.0[5], take_screenshot as *const ());
        let max = Output::sdr(&"a".repeat(249)).unwrap();
        assert_eq!(&max.local_id[..249], &[b'a'; 249]);
        assert_eq!(max.local_id[249], 0);
        assert_eq!(max.available_formats, 1);
        assert!(Output::sdr(&"a".repeat(250)).is_none());
    }

    #[test]
    fn screenshot_writes_only_on_success_and_preserves_guards() {
        assert_eq!(
            take_screenshot(null(), null(), null_mut()),
            super::super::xasync::E_INVALIDARG
        );
        let mut guarded = [0xA5A5u16; 128];
        let out = guarded[1..]
            .as_mut_ptr()
            .cast::<XAppCaptureTakeScreenshotResult>();
        assert_eq!(
            screenshot_with(out, || Err("readback failed".into())),
            E_FAIL
        );
        assert_eq!(guarded, [0xA5A5; 128]);
        assert_eq!(
            screenshot_with(out, || Ok(
                XAppCaptureTakeScreenshotResult::sdr("id").unwrap()
            )),
            0
        );
        assert_eq!(guarded[0], 0xA5A5);
        assert_eq!(guarded[1], u16::from_ne_bytes(*b"id"));
        assert_eq!(guarded[2..126], [0; 124]);
        assert_eq!(guarded[126], 1);
        assert_eq!(guarded[127], 0xA5A5);
    }

    #[test]
    fn screenshot_collision_and_failed_writes_never_remove_another_file() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("photo-test-{}-{nonce}.png", std::process::id()));
        let denied = std::io::ErrorKind::PermissionDenied;
        for bytes in [b"".as_slice(), b"partial"] {
            let failure = write_new(&path, |file| {
                file.write_all(bytes)?;
                Err(denied.into())
            });
            assert_eq!(failure.unwrap_err().kind(), denied);
            assert!(!path.exists());
        }
        write_new(&path, |file| file.write_all(b"complete")).unwrap();
        let collision = write_new(&path, |_| unreachable!()).unwrap_err();
        assert_eq!(collision.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&path).unwrap(), b"complete");
        std::fs::remove_file(path).unwrap();
    }
}
