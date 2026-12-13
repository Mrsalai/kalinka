//! Driver identity, native cache selection and offline maintenance.
use super::{blobs, pack};
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::Interface;

/// Archive payload order, also used for the per-file counts and byte limits.
pub const TRANSFER_FILES: [&str; 3] = super::created::lists::FILES;
pub const TRANSFER_LIMITS: [u64; 3] = [512 << 20, 512 << 20, 16 << 20];

/// Keep the exclusive handle alive for the entire snapshot or publication.
pub fn transfer_lock(dir: &Path) -> io::Result<File> {
    super::created::lists::transfer::check_paths(dir)?;
    lock(dir, "activity.lock", false)
}

/// Validate a complete, privately staged archive without starting D3D12.
pub fn validate_transfer(dir: &Path) -> io::Result<[usize; 3]> {
    super::created::lists::transfer::validate(dir)
}

/// The caller holds transfer_lock(dir); incoming is a private staging directory.
pub fn import_transfer(dir: &Path, incoming: &Path) -> io::Result<[usize; 3]> {
    super::created::lists::transfer::merge(dir, incoming)
}

const STAMP: &str = "last-driver.txt";
static SESSION: OnceLock<(PathBuf, bool)> = OnceLock::new();

fn driver_id(adapter: &IDXGIAdapter1) -> Option<String> {
    // SAFETY: a live adapter and an interface identifier supplied by DXGI.
    unsafe {
        let d = adapter.GetDesc1().ok()?;
        let v = adapter.CheckInterfaceSupport(&IDXGIDevice::IID).ok()? as u64;
        Some(format!(
            "{:04x}-{:04x}-{}.{}.{}.{}",
            d.VendorId,
            d.DeviceId,
            v >> 48,
            (v >> 32) & 65535,
            (v >> 16) & 65535,
            v & 65535
        ))
    }
}

// The launcher's read-only status query must not start a D3D12 device,
// load plugins or edit a driver profile. Follow host::select_device's
// ordering for this preview and for the standalone cache migration.
// Compilation always uses the adapter selected by the actual host.
fn driver() -> Option<String> {
    // SAFETY: the factory and its adapters are owned DXGI interfaces.
    let factory = unsafe { CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0)) }.ok()?;
    let preferred = factory.cast::<IDXGIFactory6>().ok();
    let enumerate = |high: bool| {
        (0..)
            .map_while(|i| unsafe {
                if let Some(f) = preferred.as_ref().filter(|_| high) {
                    f.EnumAdapterByGpuPreference::<IDXGIAdapter1>(i, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE).ok()
                } else {
                    factory.EnumAdapters1(i).ok()
                }
            })
            .filter_map(|adapter| {
                // SAFETY: a live adapter returned by the factory above.
                let d = unsafe { adapter.GetDesc1() }.ok()?;
                (d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0
                    && (d.VendorId, d.DeviceId) != (0x1414, 0x8c))
                    .then_some((adapter, d.DedicatedVideoMemory))
            })
            .collect::<Vec<_>>()
    };
    let mut adapters = if preferred.is_some() { enumerate(true) } else { Vec::new() };
    if adapters.is_empty() {
        adapters = enumerate(false);
        adapters.sort_by_key(|(_, vram)| std::cmp::Reverse(*vram));
    }
    driver_id(&adapters.first()?.0)
}

fn packed_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("pipelines-{id}.pack"))
}

fn cached_driver(dir: &Path) -> Option<String> {
    let s = fs::read_to_string(dir.join(STAMP)).ok()?;
    let s = s.trim();
    (!s.is_empty()
        && s.len() <= 80
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')))
    .then(|| s.to_owned())
}

fn lock(dir: &Path, name: &str, shared: bool) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(name))?;
    let result = if shared {
        file.try_lock_shared()
    } else {
        file.try_lock()
    };
    result.map_err(|_| {
        io::Error::other("pipeline cache is in use. Close the game and warm workers first")
    })?;
    Ok(file)
}

fn seed_path() -> io::Result<PathBuf> {
    Ok(std::env::current_exe()?.with_file_name("pipeline-lists"))
}

/// Keep the lock handles until the command exits. Import personal lists
/// before either the runtime or offline workers read them. Defer migration
/// until the host has selected a usable device, after mods and settings.
pub fn start(dir: &Path, worker: bool) -> io::Result<(File, Option<File>)> {
    let access = lock(dir, "activity.lock", true)?;
    let session = if worker {
        None
    } else {
        Some(lock(dir, "session.lock", false)?)
    };
    if !worker && let Err(e) = super::created::lists::merge(dir, &seed_path()?) {
        tracing::warn!(error = %e, "skipping pipeline list import");
    }
    SESSION.set((dir.to_owned(), worker))
        .map_err(|_| io::Error::other("pipeline cache session already started"))?;
    Ok((access, session))
}

/// Called with the adapter that actually passed the host's D3D12 tests.
/// No session is registered during diagnostics or read-only cache queries.
pub(crate) fn activate(selected: &IDXGIAdapter1) {
    let Some((dir, worker)) = SESSION.get() else { return };
    if crate::host::on_wine() || crate::pix::capturing() {
        return;
    }
    let Some(id) = driver_id(selected) else { return };
    if let Err(error) = open_pack(dir, *worker, &id) {
        tracing::warn!(%error, "pipeline pack unavailable, keeping existing cache files");
    }
}

/// Import legacy entries without creating a D3D12 device. The caller keeps
/// the guards from `start` alive until the command finishes.
pub fn prepare(dir: &Path) -> io::Result<()> {
    if crate::host::on_wine() || crate::pix::capturing() {
        return Ok(());
    }
    let id = driver().ok_or_else(|| io::Error::other("cannot identify a hardware adapter and driver"))?;
    open_pack(dir, false, &id)
}

fn open_pack(dir: &Path, worker: bool, id: &str) -> io::Result<()> {
    let path = packed_path(dir, id);
    if !path.try_exists()? {
        // Only the parent migrates. If it could not, every worker stays
        // on the same loose-file backend instead of creating an empty pack.
        if worker {
            return Ok(());
        }
        if !dir.join(STAMP).try_exists()? {
            let migrated = pack::migrate(&dir.join("blobs"), &path)?;
            if migrated != 0 {
                tracing::info!(migrated, "pipeline pack: imported and verified old blobs");
            }
        }
    }
    let pack = pack::Pack::open(&path)?;
    let _ = blobs::PACK.set(pack);
    if !worker && cached_driver(dir).as_deref() != Some(id) {
        let tmp = dir.join(format!("last-driver.{}.part", std::process::id()));
        fs::write(&tmp, id)?;
        fs::rename(tmp, dir.join(STAMP))?;
    }
    Ok(())
}

// Resolve the actual volume including directory mount points. A failed
// query (network drive, permission, unsupported device) stays unknown.
fn seek_penalty(dir: &Path) -> Option<bool> {
    use std::os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::{
        Storage::FileSystem::*,
        System::{IO::DeviceIoControl, Ioctl::*},
    };
    let absolute = std::path::absolute(dir).ok()?;
    let existing = absolute
        .ancestors()
        .find(|p| p.exists())?
        .canonicalize()
        .ok()?;
    let path: Vec<_> = existing.as_os_str().encode_wide().chain([0]).collect();
    let mut mount = vec![0; 32768];
    let mut volume = [0; 64];
    // SAFETY: the input is NUL terminated. The output arrays have the
    // specified number of UTF-16 code units.
    unsafe {
        if GetVolumePathNameW(path.as_ptr(), mount.as_mut_ptr(), mount.len() as u32) == 0
            || GetVolumeNameForVolumeMountPointW(
                mount.as_ptr(),
                volume.as_mut_ptr(),
                volume.len() as u32,
            ) == 0
        {
            return None;
        }
    }
    let n = volume.iter().position(|&c| c == 0)?;
    let name = String::from_utf16_lossy(&volume[..n]);
    let device = OpenOptions::new()
        .read(true)
        .access_mode(0)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(name.trim_end_matches('\\'))
        .ok()?;
    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceSeekPenaltyProperty,
        QueryType: PropertyStandardQuery,
        ..Default::default()
    };
    let mut output = DEVICE_SEEK_PENALTY_DESCRIPTOR::default();
    let mut returned = 0;
    // SAFETY: synchronous call on a live volume handle, with the query
    // and descriptor buffers sized in bytes.
    let ok = unsafe {
        DeviceIoControl(
            device.as_raw_handle(),
            IOCTL_STORAGE_QUERY_PROPERTY,
            (&raw const query).cast(),
            size_of_val(&query) as u32,
            (&raw mut output).cast(),
            size_of_val(&output) as u32,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    (ok != 0 && returned as usize >= size_of_val(&output)).then_some(output.IncursSeekPenalty)
}

pub fn status(dir: &Path, json: bool) -> io::Result<()> {
    let seed = &seed_path()?;
    let current = driver();
    let cached = cached_driver(dir);
    let changed = matches!((&current,&cached),(Some(a),Some(b)) if a!=b);
    let penalty = seek_penalty(dir);
    let seeded = super::created::lists::present(seed);
    let total = super::created::lists::count(dir)?.max(if seeded {
        super::created::lists::count(seed)?
    } else {
        0
    });
    let ready = match current.as_ref().map(|id| packed_path(dir, id)) {
        Some(p) if p.try_exists()? => pack::count(&p)?,
        _ if changed => 0,
        _ => pack::legacy(&dir.join("blobs"))?.len(),
    };
    if json {
        // Both driver strings are restricted to ASCII letters, digits, periods, underscores and hyphens.
        let quoted = |value: Option<String>| value.map_or("null".into(), |s| format!("\"{s}\""));
        let disk = penalty.map_or("null".into(), |b| b.to_string());
        println!(
            r#"{{"total":{total},"ready":{ready},"driver":{},"cachedDriver":{},"driverChanged":{changed},"seekPenalty":{disk},"hasSeed":{seeded}}}"#,
            quoted(current),
            quoted(cached)
        );
    } else {
        println!(
            "Pipeline cache: {ready} host blobs, {total} listed creations. Driver {current:?}, previous {cached:?}, seek penalty {penalty:?}, seed {seeded}"
        );
    }
    Ok(())
}

// Keep an exact copy of any file before replacing it. Interrupted checks
// leave either the old file or a fully synced replacement.
pub(super) fn backup(path: &Path) -> io::Result<PathBuf> {
    let folder = path
        .parent()
        .ok_or_else(|| io::Error::other("no parent"))?
        .join("repair-backups");
    fs::create_dir_all(&folder)?;
    let name = path.file_name().unwrap().to_string_lossy();
    let time = std::time::UNIX_EPOCH
        .elapsed()
        .unwrap_or_default()
        .as_nanos();
    let copy = folder.join(format!("{name}.{time}.bak"));
    let mut output = File::create_new(&copy)?;
    io::copy(&mut File::open(path)?, &mut output)?;
    output.sync_all()?;
    println!("Backup: {}", copy.display());
    Ok(copy)
}

/// Offline check only. Never modify active data or an unknown file type.
pub fn check(dir: &Path) -> io::Result<()> {
    let _guard = lock(dir, "activity.lock", false)?;
    let mut repaired = super::created::lists::repair(dir)?;
    let legacy = pack::legacy(&dir.join("blobs"))?;
    let mut bad = 0;
    for (_, file) in &legacy {
        if pack::old_payload(file)?.is_none() {
            let dest = dir
                .join("repair-backups")
                .join(file.parent().unwrap().file_name().unwrap());
            fs::create_dir_all(&dest)?;
            let name = file.file_name().unwrap().to_string_lossy();
            let time = std::time::UNIX_EPOCH
                .elapsed()
                .unwrap_or_default()
                .as_nanos();
            fs::rename(file, dest.join(format!("{name}.{time}.bak")))?;
            bad += 1;
        }
    }
    repaired += bad;
    println!("Legacy: {} files, {bad} damaged", legacy.len());
    for item in fs::read_dir(dir)? {
        let item = item?;
        let name = item.file_name();
        let Some(id) = name
            .to_str()
            .and_then(|s| s.strip_prefix("pipelines-"))
            .and_then(|s| s.strip_suffix(".pack"))
        else {
            continue;
        };
        if !item.file_type()?.is_file()
            || id.is_empty()
            || !id
                .bytes()
                .all(|b| b.is_ascii_hexdigit() || matches!(b, b'.' | b'-'))
        {
            continue;
        }
        let (valid, removed) = pack::repair(&item.path())?;
        println!("Driver {id}: {valid} valid blobs, {removed} damaged entries or tails");
        repaired += removed;
    }
    println!("Cache check complete: {repaired} repairs");
    Ok(())
}
