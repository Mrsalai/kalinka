//! Persistent local storage: a host folder of the title's own
//! (`runtime::Title::storage`, under the data directory, never the cache)
//! with the quota its manifest declares, seen by the title as a drive
//! (`files`).
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::path::Path;

use super::xasync::{self, AsyncBlock, E_ABORT};
use super::xgameruntime::{
    Guid, HRESULT, Interface, Methods, NOT_SUPPORTED, Object, S_OK, add_ref, missing, put,
    put_string,
};
use crate::runtime;

pub const PROVIDER: Guid = Guid::new(
    0xf4fa_f4d4,
    0x2d04,
    0x4fce,
    [0xb3, 0xe0, 0x47, 0x4a, 0x71, 0x3a, 0x3e, 0x84],
);
pub const IID: Guid = Guid::new(
    0xd294_11df,
    0x0794,
    0x4553,
    [0x8b, 0x27, 0x95, 0xfc, 0x02, 0xd0, 0xf7, 0x5d],
);

/// As the title (2026) asks for it; it calls 0x20 (path) and 0x28
/// (space) with the same arguments.
pub const IID_2026: Guid = Guid::new(
    0x41a4_e10c,
    0x5a7e,
    0x41d9,
    [0x8c, 0x37, 0x37, 0xbd, 0xe6, 0x2a, 0x07, 0xd6],
);

pub static OBJECT: Object = Object::new("persistent local storage", &VTABLE);
pub const INTERFACES: &[Interface] = &[(PROVIDER, IID, &OBJECT), (PROVIDER, IID_2026, &OBJECT)];

const E_FAIL: HRESULT = 0x8000_4005_u32 as i32;

type This = *const Object;

/// The path titles get: the root of a virtual drive over the folder. On the
/// console storage is a drive of its own, and titles rely on it: Minecraft
/// keeps only what precedes the path's last `:\` and mounts that as a
/// drive, so a host folder such as `C:\Users\..` would make it write to the
/// root of `C:`. None (the path calls fail) before the title is set.
fn folder() -> Option<String> {
    let storage = runtime::title().storage;
    if storage.as_os_str().is_empty() {
        return None;
    }
    photo_export::start(&storage);
    super::files::mount(&storage).map(|letter| format!("{letter}:\\"))
}

extern "system" fn path_size(_: This, out: *mut usize) -> HRESULT {
    match folder() {
        Some(path) => put(out, path.len() + 1),
        None => NOT_SUPPORTED,
    }
}

/// A buffer too small for the path fails with `E_FAIL`, the documented
/// Xbox result (a PC gets `ERROR_INSUFFICIENT_BUFFER`).
extern "system" fn path(_: This, size: usize, buffer: *mut u8, used: *mut usize) -> HRESULT {
    match folder() {
        Some(path) if size <= path.len() => E_FAIL,
        Some(path) => put_string(&path, size, buffer, used),
        None => NOT_SUPPORTED,
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpaceInfo {
    /// Writable now.
    pub available_free: u64,
    /// Left in the quota.
    pub total_free: u64,
    pub used: u64,
    /// The quota.
    pub total: u64,
}

fn used_bytes(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => used_bytes(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

/// What the host disk under `dir` has free (unlimited if unknown).
pub(crate) fn disk_free(dir: &Path) -> u64 {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0;
    let null = std::ptr::null_mut();
    // SAFETY: a NUL-terminated path and a valid output.
    let ok = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free,
            null,
            null,
        )
    };
    if ok != 0 {
        return free;
    }
    u64::MAX
}

fn space() -> SpaceInfo {
    let title = runtime::title();
    let used = used_bytes(&title.storage);
    let free = title.storage_bytes.saturating_sub(used);
    SpaceInfo {
        // Writable now: the quota's rest, as far as the host disk allows.
        available_free: free.min(disk_free(&title.storage)),
        total_free: free,
        used,
        total: title.storage_bytes,
    }
}

extern "system" fn space_info(_: This, out: *mut SpaceInfo) -> HRESULT {
    put(out, space())
}

/// Tells our prompts apart from other calls on the same block.
static PROMPT: u8 = 0;

/// There is nobody to ask: granted when the quota has room, else declined.
extern "system" fn prompt_for_space(_: This, bytes: u64, block: *mut AsyncBlock) -> HRESULT {
    let hr = if bytes <= space().total_free {
        S_OK
    } else {
        E_ABORT
    };
    xasync::finished(block, (&raw const PROMPT).cast(), hr)
}

extern "system" fn prompt_result(_: This, block: *mut AsyncBlock) -> HRESULT {
    let none = std::ptr::null_mut();
    xasync::XAsyncGetResult(block, (&raw const PROMPT).cast(), 0, none, none.cast())
}

static VTABLE: Methods<8> = Methods([
    missing::<0> as *const (),
    add_ref as *const (),
    add_ref as *const (),
    path_size as *const (),        // 0x18
    path as *const (),             // 0x20
    space_info as *const (),       // 0x28
    prompt_for_space as *const (), // 0x30
    prompt_result as *const (),    // 0x38
]);

/// Automatically exports full-size in-game gallery photos (phone camera,
/// handheld camera, etc.) written to persistent local storage as RAGE `ASAV`
/// containers with embedded JPEGs, saving clean `.jpg` copies to
/// `display::screenshot_dir()` without modifying the title's own storage files.
mod photo_export {
    use std::collections::HashSet;
    use std::path::{Path, PathBuf};
    use std::sync::OnceLock;
    use std::time::Duration;

    use crate::modules::display;

    const ASAV_MAGIC: &[u8; 4] = b"ASAV";
    const PHOTO_UTF16: &[u8; 10] = b"P\0H\0O\0T\0O\0";
    const JPEG_TAG: &[u8; 4] = b"JPEG";
    const JPEG_SOI: &[u8; 3] = &[0xFF, 0xD8, 0xFF];
    const JPEG_EOI: &[u8; 2] = &[0xFF, 0xD9];

    static STARTED: OnceLock<()> = OnceLock::new();

    pub fn start(storage_dir: &Path) {
        let dir = storage_dir.to_path_buf();
        STARTED.get_or_init(|| {
            let _ = std::thread::Builder::new()
                .name("gallery-photo-export".into())
                .spawn(move || run_watcher(dir));
        });
    }

    /// Returns true if `name` is a gallery thumbnail (e.g. `GA811_*`, `GA812_*`)
    /// rather than a full-size photo (`GA411_*`, `GA412_*`, etc.).
    fn is_thumbnail_name(name: &str) -> bool {
        let upper = name.to_ascii_uppercase();
        upper.starts_with("GA8")
    }

    fn sanitize_name(name: &str) -> String {
        name.chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect()
    }

    /// Extracts the embedded JPEG byte slice from a RAGE `ASAV` `PHOTO` container.
    pub(super) fn extract_asav_jpeg(data: &[u8]) -> Option<&[u8]> {
        if data.len() < 400 || !data.starts_with(ASAV_MAGIC) {
            return None;
        }
        let header_end = data.len().min(256);
        if !data[..header_end]
            .windows(PHOTO_UTF16.len())
            .any(|w| w == PHOTO_UTF16)
        {
            return None;
        }
        let tag_search_end = data.len().min(512);
        let tag_pos = data[..tag_search_end]
            .windows(JPEG_TAG.len())
            .position(|w| w == JPEG_TAG)?;
        let header_after_tag = tag_pos + 12;
        if header_after_tag > data.len() {
            return None;
        }
        let cap = u32::from_le_bytes(data[tag_pos + 4..tag_pos + 8].try_into().ok()?) as usize;
        let len = u32::from_le_bytes(data[tag_pos + 8..tag_pos + 12].try_into().ok()?) as usize;

        if len >= 5 && header_after_tag + len <= data.len() {
            let candidate = &data[header_after_tag..header_after_tag + len];
            if candidate.starts_with(JPEG_SOI) && candidate.ends_with(JPEG_EOI) {
                return Some(candidate);
            }
        }

        // Fallback: scan within the declared JPEG buffer capacity (or remainder).
        let region_end = if cap > 0 {
            data.len().min(header_after_tag.saturating_add(cap))
        } else {
            data.len()
        };
        let region = &data[header_after_tag..region_end];
        let soi = region.windows(JPEG_SOI.len()).position(|w| w == JPEG_SOI)?;
        let eoi = region[soi..]
            .windows(JPEG_EOI.len())
            .rposition(|w| w == JPEG_EOI)?;
        let end = soi + eoi + JPEG_EOI.len();
        (end > soi + 3).then_some(&region[soi..end])
    }

    /// Collects already-exported source photo names from existing `*_NAME.jpg`
    /// files in `out_dir` so restarts never create duplicate exports.
    fn load_existing_exports(out_dir: &Path) -> HashSet<String> {
        let mut seen = HashSet::new();
        let Ok(entries) = std::fs::read_dir(out_dir) else {
            return seen;
        };
        for entry in entries.flatten() {
            let fname = entry.file_name();
            let Some(s) = fname.to_str() else {
                continue;
            };
            let Some(stem) = s.strip_suffix(".jpg") else {
                continue;
            };
            // Filename format: GTA6_YYYY-MM-DD_HH-MM-SS_<source_name>.jpg
            // (with optional _<seq> before <source_name>).
            if let Some(pos) = stem.find("_GA") {
                seen.insert(stem[pos + 1..].to_string());
            }
        }
        seen
    }

    fn export_one(
        storage_dir: &Path,
        name: &str,
        out_dir: &Path,
        exported: &mut HashSet<String>,
        retries: usize,
        capture_live_raw: bool,
    ) {
        if name.is_empty() || is_thumbnail_name(name) {
            return;
        }
        let clean = sanitize_name(name);
        if clean.is_empty() || exported.contains(&clean) {
            return;
        }
        let src = storage_dir.join(name);

        // If this is a newly taken live Phone/Handheld Camera photo (e.g. GA411_*,
        // GA412_*) and RAW capture is enabled, grab the full-resolution UI-free
        // pre-tonemap linear HDR scene immediately while the camera is still framed.
        let live_raw = if capture_live_raw
            && clean.to_ascii_uppercase().starts_with("GA4")
            && (larp_gpu::capture::photo::raw_enabled()
                || larp_gpu::capture::photo::tiff_enabled()
                || larp_gpu::capture::photo::photo_scale() > 1.001)
        {
            match larp_gpu::capture::photo::capture_raw_scene() {
                Ok(cap) => Some(cap),
                Err(err) => {
                    tracing::debug!(source = %name, %err, "gallery photo: live RAW capture skipped");
                    None
                }
            }
        } else {
            None
        };

        for attempt in 0..=retries {
            match std::fs::read(&src) {
                Ok(bytes) => {
                    if let Some(jpeg) = extract_asav_jpeg(&bytes) {
                        if let Err(err) = std::fs::create_dir_all(out_dir) {
                            tracing::warn!(dir = %out_dir.display(), %err, "gallery photo: could not create output dir");
                            return;
                        }
                        let stem = format!("{}_{clean}", display::screenshot_stem());
                        let dest = out_dir.join(format!("{stem}.jpg"));
                        match std::fs::write(&dest, jpeg) {
                            Ok(()) => {
                                exported.insert(clean.clone());
                                tracing::info!(
                                    source = %name,
                                    path = %dest.display(),
                                    bytes = jpeg.len(),
                                    "gallery photo: exported locally"
                                );
                                if let Some(cap) = live_raw {
                                    let hq_png = out_dir.join(format!("{stem}_HQ.png"));
                                    if let Err(err) = std::fs::write(&hq_png, &cap.png) {
                                        tracing::warn!(path = %hq_png.display(), %err, "gallery photo: failed to write HQ PNG");
                                    }
                                    if let Some(tiff) = cap.tiff {
                                        let raw_tif = out_dir.join(format!("{stem}_RAW.tif"));
                                        match std::fs::write(&raw_tif, &tiff) {
                                            Ok(()) => tracing::info!(
                                                source = %name,
                                                tiff = %raw_tif.display(),
                                                width = cap.width,
                                                height = cap.height,
                                                pre_tonemap_hdr = cap.pre_tonemap_hdr,
                                                "gallery photo: exported full-res 16-bit TIFF"
                                            ),
                                            Err(err) => tracing::warn!(path = %raw_tif.display(), %err, "gallery photo: failed to write 16-bit TIFF"),
                                        }
                                    }
                                    if let Some(exr) = cap.exr {
                                        let raw_exr = out_dir.join(format!("{stem}_RAW.exr"));
                                        match std::fs::write(&raw_exr, &exr) {
                                            Ok(()) => tracing::info!(
                                                source = %name,
                                                exr = %raw_exr.display(),
                                                png = %hq_png.display(),
                                                width = cap.width,
                                                height = cap.height,
                                                pre_tonemap_hdr = cap.pre_tonemap_hdr,
                                                "gallery photo: exported full-res RAW OpenEXR + HQ PNG"
                                            ),
                                            Err(err) => tracing::warn!(path = %raw_exr.display(), %err, "gallery photo: failed to write RAW EXR"),
                                        }
                                    }
                                }
                                return;
                            }
                            Err(err) => {
                                tracing::warn!(path = %dest.display(), %err, "gallery photo: failed to write JPEG");
                                return;
                            }
                        }
                    }
                    // Not an ASAV photo at all (e.g. settings/cloudcache) once non-empty and wrong magic.
                    if bytes.len() >= 4 && !bytes.starts_with(ASAV_MAGIC) {
                        return;
                    }
                }
                Err(_) => {}
            }
            if attempt < retries {
                std::thread::sleep(Duration::from_millis(60));
            }
        }
    }

    fn run_watcher(storage_dir: PathBuf) {
        let out_dir = display::screenshot_dir();
        let mut exported = load_existing_exports(&out_dir);

        // Backfill any unexported photos already in storage.
        if let Ok(entries) = std::fs::read_dir(&storage_dir) {
            for entry in entries.flatten() {
                if entry.file_type().is_ok_and(|t| t.is_file()) {
                    if let Some(name) = entry.file_name().to_str() {
                        export_one(&storage_dir, name, &out_dir, &mut exported, 0, false);
                    }
                }
            }
        }

        #[cfg(windows)]
        watch_windows(&storage_dir, &out_dir, &mut exported);
    }

    #[cfg(windows)]
    fn watch_windows(storage_dir: &Path, out_dir: &Path, exported: &mut HashSet<String>) {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::Storage::FileSystem::{
            CreateFileW, FILE_ACTION_ADDED, FILE_ACTION_MODIFIED, FILE_ACTION_RENAMED_NEW_NAME,
            FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_FILE_NAME,
            FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FILE_NOTIFY_INFORMATION,
            FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
            ReadDirectoryChangesW,
        };

        let _ = std::fs::create_dir_all(storage_dir);
        let wide: Vec<u16> = storage_dir.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: valid NUL-terminated path and Win32 directory handle parameters.
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                FILE_LIST_DIRECTORY,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            tracing::debug!(dir = %storage_dir.display(), "gallery photo: could not open storage watcher");
            return;
        }

        let mut buf = vec![0u32; 4096];
        let mut bytes_returned = 0u32;
        let filter =
            FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE;

        loop {
            // SAFETY: `buf` is 4-byte aligned and valid for `buf.len() * 4` bytes.
            let ok = unsafe {
                ReadDirectoryChangesW(
                    handle,
                    buf.as_mut_ptr().cast(),
                    (buf.len() * std::mem::size_of::<u32>()) as u32,
                    0,
                    filter,
                    &mut bytes_returned,
                    std::ptr::null_mut(),
                    None,
                )
            };
            if ok == 0 {
                break;
            }
            if bytes_returned == 0 {
                continue;
            }

            let byte_ptr = buf.as_ptr().cast::<u8>();
            let mut offset = 0usize;
            while offset < bytes_returned as usize {
                // SAFETY: `ReadDirectoryChangesW` guarantees aligned `FILE_NOTIFY_INFORMATION`
                // records within `bytes_returned`.
                let info = unsafe { &*byte_ptr.add(offset).cast::<FILE_NOTIFY_INFORMATION>() };
                let name_units = (info.FileNameLength as usize) / 2;
                let name_slice =
                    unsafe { std::slice::from_raw_parts(info.FileName.as_ptr(), name_units) };
                let name = String::from_utf16_lossy(name_slice);

                if matches!(
                    info.Action,
                    FILE_ACTION_ADDED | FILE_ACTION_MODIFIED | FILE_ACTION_RENAMED_NEW_NAME
                ) {
                    export_one(storage_dir, &name, out_dir, exported, 10, true);
                }

                if info.NextEntryOffset == 0 {
                    break;
                }
                offset += info.NextEntryOffset as usize;
            }
        }

        // SAFETY: valid handle opened by `CreateFileW`.
        unsafe {
            CloseHandle(handle);
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn synthetic_asav(jpeg: &[u8]) -> Vec<u8> {
            let mut buf = vec![0u8; 396 + jpeg.len() + 64];
            buf[0..4].copy_from_slice(ASAV_MAGIC);
            buf[40..50].copy_from_slice(PHOTO_UTF16);
            buf[384..388].copy_from_slice(JPEG_TAG);
            let cap = (jpeg.len() as u32) + 64;
            let len = jpeg.len() as u32;
            buf[388..392].copy_from_slice(&cap.to_le_bytes());
            buf[392..396].copy_from_slice(&len.to_le_bytes());
            buf[396..396 + jpeg.len()].copy_from_slice(jpeg);
            buf
        }

        #[test]
        fn extracts_valid_asav_jpeg() {
            let jpeg = [0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0xFF, 0xD9];
            let asav = synthetic_asav(&jpeg);
            assert_eq!(extract_asav_jpeg(&asav), Some(&jpeg[..]));
        }

        #[test]
        fn rejects_non_asav_and_incomplete_jpeg() {
            assert_eq!(extract_asav_jpeg(b"NOT_ASAV"), None);
            let mut bad = synthetic_asav(&[0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x00]);
            bad[396 + 4] = 0x00;
            bad[396 + 5] = 0x00;
            assert_eq!(extract_asav_jpeg(&bad), None);
        }

        #[test]
        fn skips_ga8_thumbnails_only() {
            assert!(is_thumbnail_name("GA811_1066940975"));
            assert!(is_thumbnail_name("GA812_2146645965"));
            assert!(!is_thumbnail_name("GA411_1066940975"));
            assert!(!is_thumbnail_name("GA412_2146645965"));
            assert!(!is_thumbnail_name("GA413_999999"));
        }
    }
}
