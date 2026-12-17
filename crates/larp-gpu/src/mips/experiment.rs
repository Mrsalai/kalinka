//! Opt-in streamed-texture replacement experiment. This does not bypass the
//! original storage reads and therefore cannot demonstrate transfer savings.

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::Graphics::Direct3D12::D3D12_PLACED_SUBRESOURCE_FOOTPRINT;
use super::{Content, Hosted, Shape};

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(super) struct Key { path: u32, index: u32, width: u32, height: u32, format: u32 }

pub(super) fn bc_format(format: i32) -> Option<u32> {
    match format {
        70..=72 => Some(1), 73..=75 => Some(2), 76..=78 => Some(3),
        79 | 80 => Some(4), 82 | 83 => Some(5), 97..=99 => Some(7),
        _ => None,
    }
}

fn parse(s: &str) -> Option<Key> {
    let mut p = s.split(':');
    let path = p.next()?.trim_start_matches("0x");
    let result = Key {
        path: u32::from_str_radix(path, 16).ok()?,
        index: p.next()?.parse().ok()?,
        width: p.next()?.parse().ok()?,
        height: p.next()?.parse().ok()?,
        format: 1,
    };
    (p.next().is_none() && result.width != 0 && result.height != 0).then_some(result)
}

fn read_target(name: &str) -> Option<Key> {
        let value = std::env::var(name).ok()?;
        let result = parse(&value);
        if result.is_none() {
            tracing::warn!(name, "texture experiment: invalid target; expected hex-path:index:width:height");
        }
        result
}

#[derive(Clone, Copy, Default)]
pub(super) struct Mode { pub replace: bool, pub capture: bool, pub scan: Option<Key>, pub ntc: Option<Key> }

impl Mode {
    pub(super) fn active(self) -> bool { self.replace || self.capture || self.scan.is_some() }
}

static SCANNED: OnceLock<Mutex<HashSet<Key>>> = OnceLock::new();

fn scan_dir() -> Option<&'static std::ffi::OsStr> {
    static DIR: OnceLock<Option<std::ffi::OsString>> = OnceLock::new();
    DIR.get_or_init(|| std::env::var_os("VODKA_TEXTURE_SCAN_DIR")).as_deref()
}

fn listing() -> bool {
    static LIST: OnceLock<bool> = OnceLock::new();
    *LIST.get_or_init(|| std::env::var("VODKA_TEXTURE_LIST_BC1").as_deref() == Ok("1"))
}

pub(super) fn selected(content: Option<Content>, shape: &Shape, hosted: &Hosted, cpu: bool, hashes: bool) -> Mode {
    static REPLACE: OnceLock<Option<Key>> = OnceLock::new();
    static CAPTURE: OnceLock<Option<Key>> = OnceLock::new();
    static NTC: OnceLock<Option<Key>> = OnceLock::new();
    static NTC_ALL: OnceLock<bool> = OnceLock::new();
    let wanted = *REPLACE.get_or_init(|| read_target("VODKA_TEXTURE_REPLACE_BC1"));
    let capture = *CAPTURE.get_or_init(|| read_target("VODKA_TEXTURE_CAPTURE_BC1"));
    let ntc_all = *NTC_ALL.get_or_init(|| std::env::var("VODKA_TEXTURE_NTC_BC1").as_deref() == Ok("*"));
    let ntc = *NTC.get_or_init(|| if ntc_all { None } else { read_target("VODKA_TEXTURE_NTC_BC1") });
    if wanted.is_none() && capture.is_none() && ntc.is_none() && !ntc_all && !listing() && scan_dir().is_none() { return Mode::default(); }
    let Some(content) = content else { return Mode::default() };
    let layout = shape.layout();
    let d = &layout.desc;
    // Only a single-slice BC1 2D texture with no title CPU readers. Do not
    // change an image while the kept-texture comparison is enabled.
    let format = hosted.desc().Format.0;
    let Some(bc) = bc_format(format) else { return Mode::default() };
    if cpu || hashes
        || d.dimension != larp_formats::texture::Dimension::Tex2d
        || d.samples != 1 || layout.slices != 1 || layout.thick
    { return Mode::default(); }
    let key = Key { path: content.path, index: content.index, width: d.width, height: d.height, format: bc };
    if listing() {
        static SEEN: OnceLock<Mutex<HashSet<Key>>> = OnceLock::new();
        if let Ok(mut seen) = SEEN.get_or_init(|| Mutex::new(HashSet::new())).lock() {
            if seen.len() < 100 && seen.insert(key) {
                tracing::info!(path = format_args!("{:08x}", key.path), index = key.index,
                    width = key.width, height = key.height, mips = d.mips, format,
                    "texture experiment: BC1 candidate");
            }
        }
    }
    let scan = if scan_dir().is_some() && key.width >= 256 && key.height >= 256 {
        SCANNED.get_or_init(|| Mutex::new(HashSet::new())).lock().ok()
            .and_then(|set| (set.len() < 512 && !set.contains(&key)).then_some(key))
    } else { None };
    Mode { replace: bc == 1 && wanted == Some(key), capture: bc == 1 && capture == Some(key),
        scan: if bc == 1 { scan } else { None }, ntc: (ntc_all || ntc == Some(key)).then_some(key) }
}

/// Fingerprint both tiled bytes and the layout interpreting them.
pub(super) fn raw_fingerprint(layout: &larp_formats::texture::Layout, level: u32, raw: &[u8]) -> [u8; 32] {
    let mut hash = blake3::Hasher::new();
    hash.update(b"vodka-ntc-tiled-mip-v1\0");
    let d = &layout.desc;
    let dimension = match d.dimension { larp_formats::texture::Dimension::Tex1d => 1u32,
        larp_formats::texture::Dimension::Tex2d => 2, larp_formats::texture::Dimension::Tex3d => 3 };
    for value in [dimension, d.width, d.height, d.depth, d.mips, d.element_bytes, d.block,
        d.samples, d.swizzle.0, layout.block[0], layout.block[1], layout.block[2], level] {
        hash.update(&value.to_le_bytes());
    }
    hash.update(&layout.alignment.to_le_bytes());
    hash.update(&layout.slice_size.to_le_bytes());
    if let Some(mip) = layout.mips.get(level as usize) {
        for value in [mip.width, mip.height, mip.depth, mip.pitch, mip.rows, mip.depth_pitch] {
            hash.update(&value.to_le_bytes());
        }
        hash.update(&mip.offset.to_le_bytes());
        if let Some(tail) = mip.tail {
            hash.update(&[1]);
            for value in [tail.offset, tail.x, tail.y, tail.z] { hash.update(&value.to_le_bytes()); }
        } else { hash.update(&[0]); }
    }
    hash.update(raw);
    *hash.finalize().as_bytes()
}

#[cfg(feature = "ntc")]
pub(super) fn identity(key: Key, shape: &Shape) -> crate::mips::NtcIdentity {
    let (host_base, held_first) = shape.levels();
    crate::mips::NtcIdentity { content: Content { path: key.path, index: key.index },
        width: key.width, height: key.height, format: key.format, full_mips: shape.layout().desc.mips,
        shown_first: held_first, host_base, held_first }
}

type Piece = (u32, u32, u32, D3D12_PLACED_SUBRESOURCE_FOOTPRINT, u32, u64, u64);
struct Deferred {
    key: Key, layout: larp_formats::texture::Layout, shift: u32, offset: u64,
    bytes: Vec<u8>, pieces: Vec<(u32, u32)>, parts: Vec<Piece>, total: usize,
}
static DEFERRED_QUEUED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(feature = "ntc")]
static ENCODER_LOCK: Mutex<()> = Mutex::new(());
#[cfg(feature = "ntc")]
static STARTUP_RESERVED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(feature = "ntc")]
pub(super) fn arm_startup() {
    let enabled = std::env::var("VODKA_NTC_RESIDENT").as_deref() == Ok("1") &&
        std::env::var("VODKA_NTC_STARTUP_SECONDS").ok().and_then(|s| s.parse::<u64>().ok()) != Some(0);
    STARTUP_RESERVED.store(enabled, Ordering::Release);
}

#[cfg(feature = "ntc")]
pub(super) fn cancel_startup() { STARTUP_RESERVED.store(false, Ordering::Release); }

/// Scan the prior session's candidate journal and spend a bounded amount of
/// loading-screen time on conversions. The helper owns the scan and reports
/// its progress; the title thread enforces the wall-clock limit.
#[cfg(feature = "ntc")]
pub(super) fn startup_cache_pass() {
    static START: OnceLock<()> = OnceLock::new();
    START.get_or_init(|| {
        struct ReleaseStartup;
        impl Drop for ReleaseStartup { fn drop(&mut self) { cancel_startup(); } }
        let _release_startup = ReleaseStartup;
        if std::env::var("VODKA_NTC_RESIDENT").as_deref() != Ok("1") { return; }
        let seconds = std::env::var("VODKA_NTC_STARTUP_SECONDS").ok()
            .and_then(|v| v.parse::<u64>().ok()).unwrap_or(360).min(900);
        if seconds == 0 { return; }
        let Some(build) = crate::ntc::game_build() else { return };
        let Some(batch) = std::env::var_os("VODKA_NTC_BATCH_HELPER") else { return };
        let Some(helper) = std::env::var_os("VODKA_NTC_CHAIN_HELPER") else { return };
        let Some(cli) = std::env::var_os("VODKA_NTC_CLI") else { return };
        let python = std::env::var_os("VODKA_NTC_PYTHON").unwrap_or_else(|| "python".into());
        let root = std::env::var_os("VODKA_NTC_CACHE_DIR").map(std::path::PathBuf::from)
            .or_else(|| std::env::var_os("LOCALAPPDATA").map(|p| std::path::PathBuf::from(p).join("Vodka").join("ntc-cache")))
            .unwrap_or_else(|| std::env::temp_dir().join("Vodka").join("ntc-cache"));
        let build = blake3::Hash::from_bytes(build).to_hex().to_string();
        let pending = root.join("pending").join(&build);
        if !pending.join("queue.txt").is_file() { return; }
        let output = std::env::var_os("VODKA_NTC_CHAIN_DIR").map(std::path::PathBuf::from).unwrap_or_else(|| root.join("chains"));
        let progress = std::env::temp_dir().join(format!("vodka-ntc-startup-{}.progress", std::process::id()));
        let _ = std::fs::remove_file(&progress);
        // The in-game worker may have started while render phases were being
        // made. Never run two encoders over the same cache files.
        let encoder = ENCODER_LOCK.try_lock().ok();
        let limit = std::env::var("VODKA_NTC_STARTUP_LIMIT").ok()
            .and_then(|v| v.parse::<u32>().ok()).unwrap_or(u32::MAX);
        let limit = if encoder.is_some() { limit } else { 0 };
        let deadline = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()).saturating_add(seconds);
        let mut command = std::process::Command::new(python);
        command.arg(batch).arg("--output").arg(output).arg("--helper").arg(helper)
            .arg("--cli").arg(cli).arg("--game-build").arg(build)
            .arg("--limit").arg(limit.to_string()).arg("--startup-pending").arg(pending)
            .env("PYTHONUTF8", "1").env("VODKA_NTC_PARENT_PID", std::process::id().to_string())
            .env("VODKA_NTC_STARTUP_DEADLINE", deadline.to_string())
            .env("VODKA_NTC_STARTUP_PROGRESS", &progress)
            .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null());
        if let Some(steps) = std::env::var_os("VODKA_NTC_STEPS") { command.arg("--steps").arg(steps); }
        if let Some(bpp) = std::env::var_os("VODKA_NTC_BPP") { command.arg("--bpp").arg(bpp); }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000); // CREATE_NO_WINDOW
        }
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => { tracing::warn!(%error, "NTC startup cache pass could not start"); return; }
        };
        tracing::info!(seconds, limit, "NTC startup cache pass started");
        let start = std::time::Instant::now();
        let budget = std::time::Duration::from_secs(seconds);
        let mut refresh_time = start;
        let mut refreshed_conversions = 0;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => { tracing::info!(?status, "NTC startup cache pass finished"); break; }
                Err(error) => { tracing::warn!(%error, "NTC startup cache pass failed"); let _ = child.kill(); let _ = child.wait(); break; }
                Ok(None) => {}
            }
            let elapsed = start.elapsed();
            if elapsed >= budget {
                let _ = child.kill();
                let _ = child.wait();
                tracing::info!(seconds, "NTC startup cache pass reached its time limit");
                break;
            }
            let values = std::fs::read_to_string(&progress).ok().map(|s| {
                s.split_whitespace().filter_map(|n| n.parse::<u64>().ok()).collect::<Vec<_>>()
            });
            if let Some([queried, _, _, converted, ..]) = values.as_deref() {
                crate::ntc::set_queried_textures((*queried).min(usize::MAX as u64) as usize);
                if *converted > refreshed_conversions && refresh_time.elapsed() >= std::time::Duration::from_secs(5)
                    && crate::ntc::refresh_catalog_async() {
                    refreshed_conversions = *converted;
                    refresh_time = std::time::Instant::now();
                }
            }
            startup_progress_panel(values.as_deref(), budget.saturating_sub(elapsed));
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        crate::overlay::hide_top();
        let _ = std::fs::remove_file(&progress);
        let _ = std::thread::Builder::new().name("ntc-startup-index".into())
            .spawn(crate::ntc::refresh_catalog);
        drop(encoder);
    });
}

#[cfg(feature = "ntc")]
fn startup_progress_panel(values: Option<&[u64]>, remaining: std::time::Duration) {
    use crate::overlay::{Band, Panel, Row, Span, Tone};
    let (text, filled) = match values {
        Some([_queried, total, checked, converted]) if *total > 0 => (
            format!("NTC {checked}/{total} checked, {converted} converted"),
            (u128::from((*checked).min(*total)) * u128::from(u16::MAX) / u128::from(*total)) as u16,
        ),
        Some([queried, ..]) => (format!("NTC: {queried} textures queried"), 0),
        _ => ("NTC: querying saved textures...".to_owned(), 0),
    };
    let left = format!("{} s remaining", remaining.as_secs().saturating_add(1));
    crate::overlay::show_at_top(Panel { columns: 40, rows: vec![
        Row { band: Band::Plain, spans: vec![Span { column: 0, text, tone: Tone::Text }] },
        Row { band: Band::Plain, spans: vec![Span { column: 0, text: left, tone: Tone::Dim }] },
        Row { band: Band::Meter { parts: vec![(filled, crate::overlay::accent_rgb())], mark: None, thick: 4 }, spans: Vec::new() },
    ] });
}

/// Persist new candidates in a bounded writer; process only jobs that existed
/// at startup. All image encoding and disk writes stay off the streaming path.
fn deferred_sender() -> &'static std::sync::mpsc::SyncSender<Deferred> {
    static SENDER: OnceLock<std::sync::mpsc::SyncSender<Deferred>> = OnceLock::new();
    SENDER.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::sync_channel::<Deferred>(8);
        std::thread::spawn(move || {
            let root = std::env::var_os("VODKA_NTC_CACHE_DIR").map(std::path::PathBuf::from)
                .or_else(|| std::env::var_os("LOCALAPPDATA").map(|p| std::path::PathBuf::from(p).join("Vodka").join("ntc-cache")))
                .unwrap_or_else(|| std::env::temp_dir().join("Vodka").join("ntc-cache"));
            #[cfg(feature = "ntc")]
            let resident = std::env::var("VODKA_NTC_RESIDENT").as_deref() == Ok("1");
            #[cfg(not(feature = "ntc"))]
            let resident = false;
            #[cfg(feature = "ntc")]
            let build = if resident {
                let Some(build) = crate::ntc::game_build() else {
                    tracing::warn!("NTC cache disabled: game build identity unavailable");
                    return;
                };
                Some(blake3::Hash::from_bytes(build).to_hex().to_string())
            } else { None };
            #[cfg(not(feature = "ntc"))]
            let build: Option<String> = None;
            let dir = match &build { Some(build) => root.join("pending").join(build), None => root.join("pending") };
            if let Err(error) = std::fs::create_dir_all(&dir) {
                tracing::warn!(%error, "NTC deferred cache directory unavailable");
                return;
            }
            // First sight persists a flag; a subsequent read submits that key
            // to the background encoder, which waits for GPU headroom.
            // The append-only journal records first-seen order across runs.
            // Duplicate mip reads do not move a texture to the back.
            let journal = dir.join("queue.txt");
            let mut queued: HashSet<String> = std::fs::read_to_string(&journal)
                .unwrap_or_default().lines().map(str::to_owned).collect();
            #[cfg(feature = "ntc")]
            crate::ntc::set_queried_textures(queued.len());
            let (encode_tx, encode_rx) = std::sync::mpsc::sync_channel::<(Key, Vec<std::path::PathBuf>)>(64);
            let inflight = std::sync::Arc::new(Mutex::new(HashSet::<Key>::new()));
            let encoding = inflight.clone();
            let encoder_root = root.clone();
            let encoder_build = build.clone();
            std::thread::Builder::new().name("ntc-cache-encoder".into()).spawn(move || {
                for (key, paths) in encode_rx {
                    if let Some(build) = encoder_build.as_deref() {
                        #[cfg(feature = "ntc")]
                        let _encoder = {
                            while STARTUP_RESERVED.load(Ordering::Acquire) {
                                std::thread::sleep(std::time::Duration::from_millis(100));
                            }
                            ENCODER_LOCK.lock().unwrap_or_else(|e| e.into_inner())
                        };
                        match prepare_if_changed(&encoder_root, build, key, &paths) {
                            Ok(changed) => {
                                #[cfg(feature = "ntc")]
                                if changed {
                                    crate::ntc::refresh_catalog();
                                    for path in &paths {
                                        let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
                                        let Some(level) = name.split("_mip").nth(1).and_then(|s| s.get(..2)).and_then(|s| s.parse().ok()) else { continue };
                                        if let Ok(data) = std::fs::read(path) {
                                            if let Some(bytes) = data.get(8..) {
                                                crate::ntc::note_source(Content { path: key.path, index: key.index }, key.width, key.height, key.format, level, bytes);
                                            }
                                        }
                                    }
                                }
                            }
                            Err(error) => tracing::warn!(%error, "NTC background conversion failed; will retry on a later load"),
                        }
                    }
                    encoding.lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
                }
            }).ok();
            for job in rx {
                DEFERRED_QUEUED.fetch_sub(1, Ordering::Relaxed);
                let key = job.key;
                let name = if key.format == 1 { format!("{:08x}:{}:{}:{}", key.path, key.index, key.width, key.height) }
                    else { format!("{:08x}:{}:{}:{}:{}", key.path, key.index, key.width, key.height, key.format) };
                let previously_queued = queued.contains(&name);
                let missing = persist_deferred(&dir, job);
                if missing && previously_queued && resident {
                    let prefix = if key.format == 1 { format!("{:08x}_{}_{}x{}_mip", key.path, key.index, key.width, key.height) }
                        else { format!("{:08x}_{}_{}x{}_f{}_mip", key.path, key.index, key.width, key.height, key.format) };
                    let paths: Vec<_> = std::fs::read_dir(&dir).ok().into_iter().flatten().filter_map(Result::ok)
                        .map(|entry| entry.path()).filter(|path| path.file_name().and_then(|n| n.to_str())
                            .is_some_and(|n| n.starts_with(&prefix) && n.ends_with(".job"))).collect();
                    let mut active = inflight.lock().unwrap_or_else(|e| e.into_inner());
                    if !paths.is_empty() && active.insert(key) && encode_tx.try_send((key, paths)).is_err() {
                        active.remove(&key);
                    }
                }
                if missing && !queued.contains(&name) {
                    use std::io::Write;
                    let result = std::fs::OpenOptions::new().create(true).append(true).open(&journal)
                        .and_then(|mut file| writeln!(file, "{name}"));
                    match result {
                        Ok(()) => {
                            queued.insert(name);
                            #[cfg(feature = "ntc")]
                            crate::ntc::set_queried_textures(queued.len());
                        }
                        Err(error) => tracing::warn!(%error, "NTC queue journal unavailable; will retry"),
                    }
                }
            }

        });
        tx
    })
}

fn persist_deferred(dir: &std::path::Path, job: Deferred) -> bool {
    use std::io::Write;
    let whole = job.offset == 0 && job.bytes.len() as u64 >= job.layout.size;
    let layout = if whole { job.layout.clone() } else {
        super::relocated(&job.layout, 0, job.offset, job.bytes.len() as u64, &job.pieces, job.shift)
    };
    let parts: Vec<_> = job.parts.iter().map(|p| crate::texture::Part {
        mip: p.0 - job.shift, slice: 0, footprint: p.3, rows: p.4,
    }).collect();
    let mut linear = vec![0u8; job.total];
    if !crate::texture::detile_into(&layout, &job.bytes, linear.as_mut_ptr(), &parts) { return false; }
    let mut missing = false;
    for (level, _, _, f, rows, row_bytes, _) in job.parts {
        let width = job.key.width.checked_shr(level).unwrap_or(0).max(1);
        let height = job.key.height.checked_shr(level).unwrap_or(0).max(1);
        let Ok(row_bytes) = usize::try_from(row_bytes) else { continue };
        if f.Footprint.Depth != 1 || row_bytes > f.Footprint.RowPitch as usize
            || row_bytes != ((width as usize + 3) / 4) * if matches!(job.key.format, 1 | 4) { 8 } else { 16 }
            || rows as usize != (height as usize + 3) / 4 { continue; }
        let mut bytes = Vec::with_capacity(row_bytes * rows as usize);
        for row in 0..rows as usize {
            let start = f.Offset as usize + row * f.Footprint.RowPitch as usize;
            let Some(part) = linear.get(start..start + row_bytes) else { return missing };
            bytes.extend_from_slice(part);
        }
        #[cfg(feature = "ntc")]
        { missing |= !crate::ntc::note_source(Content { path: job.key.path, index: job.key.index },
            job.key.width, job.key.height, job.key.format, level, &bytes); }
        #[cfg(not(feature = "ntc"))]
        { missing = true; }
        let hash = blake3::hash(&bytes).to_hex();
        let suffix = if job.key.format == 1 { String::new() } else { format!("_f{}", job.key.format) };
        let file = format!("{:08x}_{}_{}x{}{}_mip{:02}_{}.job", job.key.path, job.key.index,
            job.key.width, job.key.height, suffix, level, hash);
        let target = dir.join(file);
        // Fingerprint the exact tiled bytes that the native upload would use.
        // This lets a future load verify identity without detiling on its path.
        if let Some(relative) = level.checked_sub(job.shift) {
            let (start, end) = super::place(&job.layout, relative, 0);
            if let (Some(start), Some(end)) = (start.checked_sub(job.offset), end.checked_sub(job.offset)) {
                if let (Ok(start), Ok(end)) = (usize::try_from(start), usize::try_from(end)) {
                    if let Some(raw) = job.bytes.get(start..end) {
                        let raw_path = target.with_extension("raw");
                        let raw_tmp = target.with_extension("raw.tmp");
                        let fingerprint = raw_fingerprint(&job.layout, relative, raw);
                        #[cfg(feature = "ntc")]
                        if !crate::ntc::has_raw_index(Content { path: job.key.path, index: job.key.index },
                            job.key.width, job.key.height, job.key.format, level, &fingerprint) { missing = true; }
                        if std::fs::read(&raw_path).ok().is_none_or(|existing| existing.as_slice() != fingerprint.as_slice()) {
                            let result = std::fs::write(&raw_tmp, fingerprint).and_then(|_| {
                                if raw_path.exists() { std::fs::remove_file(&raw_path)?; }
                                std::fs::rename(&raw_tmp, &raw_path)
                            });
                            if result.is_err() { let _ = std::fs::remove_file(&raw_tmp); }
                        }
                    }
                }
            }
        }
        if target.exists() { continue; }
        let temp = target.with_extension("tmp");
        let result = (|| -> std::io::Result<()> {
            let mut file = std::fs::File::create(&temp)?;
            file.write_all(&width.to_le_bytes())?;
            file.write_all(&height.to_le_bytes())?;
            file.write_all(&bytes)?;
            std::fs::rename(&temp, &target)
        })();
        if let Err(error) = result {
            let _ = std::fs::remove_file(&temp);
            tracing::warn!(%error, "NTC deferred mip could not be saved");
        }
    }
    missing
}

/// Remember successful and deliberately skipped batches. A changed source,
/// fingerprint, or encoder configuration makes the texture eligible again.
fn prepare_if_changed(root: &std::path::Path, build: &str, key: Key,
    pending: &[std::path::PathBuf]) -> std::io::Result<bool> {
    let mut paths = pending.to_vec();
    paths.sort();
    let mut hash = blake3::Hasher::new();
    hash.update(b"vodka-ntc-batch-result-v2\0");
    for name in ["VODKA_NTC_STEPS", "VODKA_NTC_BPP", "VODKA_NTC_MIN_SAVINGS_KIB"] {
        let value = std::env::var(name).unwrap_or_default();
        hash.update(&(value.len() as u64).to_le_bytes());
        hash.update(value.as_bytes());
    }
    for name in ["VODKA_NTC_BATCH_HELPER", "VODKA_NTC_CHAIN_HELPER", "VODKA_NTC_CLI"] {
        let path = std::env::var_os(name).map(std::path::PathBuf::from);
        if let Some(meta) = path.as_deref().and_then(|path| std::fs::metadata(path).ok()) {
            hash.update(&meta.len().to_le_bytes());
            let modified = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos());
            hash.update(&modified.to_le_bytes());
        } else { hash.update(&0u64.to_le_bytes()); }
    }
    for path in &paths {
        let name = path.file_name().and_then(|n| n.to_str()).ok_or_else(|| std::io::Error::other("invalid mip job name"))?;
        hash.update(name.as_bytes());
        let meta = std::fs::metadata(path)?;
        hash.update(&meta.len().to_le_bytes());
        let modified = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());
        hash.update(&modified.to_le_bytes());
        match std::fs::read(path.with_extension("raw")) {
            Ok(raw) => { hash.update(&(raw.len() as u64).to_le_bytes()); hash.update(&raw); }
            Err(_) => { hash.update(&0u64.to_le_bytes()); }
        }
    }
    let source_signature = *hash.finalize().as_bytes();
    let output = std::env::var_os("VODKA_NTC_CHAIN_DIR").map(std::path::PathBuf::from).unwrap_or_else(|| root.join("chains"));
    let signature = |artifact: [u8; 32]| {
        let mut combined = blake3::Hasher::new();
        combined.update(&source_signature);
        combined.update(&artifact);
        *combined.finalize().as_bytes()
    };
    let dir = root.join("pending").join(build).join("done");
    std::fs::create_dir_all(&dir)?;
    let marker = dir.join(format!("{:08x}_{}_{}x{}_f{}.done", key.path, key.index, key.width, key.height, key.format));
    if let Some(artifacts) = chain_artifacts(&output, key)? {
        let current = signature(artifacts);
        if std::fs::read(&marker).ok().is_some_and(|data| data.as_slice() == current.as_slice()) { return Ok(false); }
    }
    prepare_chains(root, build, &paths)?;
    // A successful helper may have found only incomplete input. Do not mark
    // that as built, and notice when cached outputs later disappear.
    let Some(artifacts) = chain_artifacts(&output, key)? else { return Ok(false) };
    let temp = marker.with_extension("tmp");
    std::fs::write(&temp, signature(artifacts))?;
    if marker.exists() { std::fs::remove_file(&marker)?; }
    std::fs::rename(temp, marker)?;
    Ok(true)
}

fn chain_artifacts(dir: &std::path::Path, key: Key) -> std::io::Result<Option<[u8; 32]>> {
    let suffix = if key.format == 1 { String::new() } else { format!("_f{}", key.format) };
    let prefix = format!("{:08x}_{}_{}x{}{}_", key.path, key.index, key.width, key.height, suffix);
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(&prefix) || !(name.ends_with(".ntc") || name.ends_with(".ntc.vni") || name.ends_with(".skip")) { continue; }
        let size = entry.metadata()?.len();
        found.push((name, size));
    }
    if found.is_empty() { return Ok(None); }
    found.sort();
    let mut hash = blake3::Hasher::new();
    hash.update(b"vodka-ntc-chain-artifacts-v1\0");
    for (name, size) in found { hash.update(name.as_bytes()); hash.update(&size.to_le_bytes()); }
    Ok(Some(*hash.finalize().as_bytes()))
}

fn prepare_chains(root: &std::path::Path, build: &str, pending: &[std::path::PathBuf]) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind, Write};
    use std::process::{Command, Stdio};
    if pending.is_empty() { return Ok(()); }
    let batch = std::env::var_os("VODKA_NTC_BATCH_HELPER").ok_or_else(|| Error::new(ErrorKind::NotFound, "VODKA_NTC_BATCH_HELPER missing"))?;
    let helper = std::env::var_os("VODKA_NTC_CHAIN_HELPER").ok_or_else(|| Error::new(ErrorKind::NotFound, "VODKA_NTC_CHAIN_HELPER missing"))?;
    let cli = std::env::var_os("VODKA_NTC_CLI").ok_or_else(|| Error::new(ErrorKind::NotFound, "VODKA_NTC_CLI missing"))?;
    let python = std::env::var_os("VODKA_NTC_PYTHON").unwrap_or_else(|| "python".into());
    let output = std::env::var_os("VODKA_NTC_CHAIN_DIR").map(std::path::PathBuf::from).unwrap_or_else(|| root.join("chains"));
    let mut command = Command::new(python);
    command.arg(batch).arg("--output").arg(output).arg("--helper").arg(helper)
        .arg("--cli").arg(cli).arg("--game-build").arg(build);
    if let Some(steps) = std::env::var_os("VODKA_NTC_STEPS") { command.arg("--steps").arg(steps); }
    if let Some(bpp) = std::env::var_os("VODKA_NTC_BPP") { command.arg("--bpp").arg(bpp); }
    let mut child = command.env("PYTHONUTF8", "1").env("VODKA_NTC_PARENT_PID", std::process::id().to_string()).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::inherit()).spawn()?;
    let result = (|| {
        let mut stdin = child.stdin.take().ok_or_else(|| Error::other("missing batch stdin"))?;
        for path in pending {
            let name = path.to_str().ok_or_else(|| Error::new(ErrorKind::InvalidData, "non-Unicode cache path"))?;
            if name.contains(['\r', '\n']) { return Err(Error::new(ErrorKind::InvalidData, "invalid cache path")); }
            writeln!(stdin, "{name}")?;
        }
        Ok(())
    })();
    let status = child.wait()?;
    result?;
    if !status.success() { return Err(Error::other("NTC batch encoder failed")); }
    Ok(())
}

fn prepare_deferred(path: &std::path::Path) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind, Write};
    use std::process::{Command, Stdio};
    let helper = std::env::var_os("VODKA_NTC_HELPER").ok_or_else(|| Error::new(ErrorKind::NotFound, "VODKA_NTC_HELPER missing"))?;
    let cli = std::env::var_os("VODKA_NTC_CLI").ok_or_else(|| Error::new(ErrorKind::NotFound, "VODKA_NTC_CLI missing"))?;
    let bytes = std::fs::read(path)?;
    if bytes.len() < 8 { return Err(Error::new(ErrorKind::InvalidData, "truncated deferred mip")); }
    let width = u32::from_le_bytes(bytes[0..4].try_into().unwrap());
    let height = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
    if width < 32 || height < 32 || width > 16384 || height > 16384
        || u64::from(width.div_ceil(4)) * u64::from(height.div_ceil(4)) * 8 != (bytes.len() - 8) as u64 {
        return Err(Error::new(ErrorKind::InvalidData, "invalid deferred mip geometry"));
    }
    let python = std::env::var_os("VODKA_NTC_PYTHON").unwrap_or_else(|| "python".into());
    let mut child = Command::new(python).arg(helper).arg(width.to_string()).arg(height.to_string()).arg(cli)
        .env("VODKA_NTC_PREPARE_ONLY", "1").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::inherit()).spawn()?;
    let sent = child.stdin.take().unwrap().write_all(&bytes[8..]);
    let status = child.wait()?;
    sent?;
    if !status.success() { return Err(Error::other("NTC encoder failed")); }
    std::fs::remove_file(path)
}

/// Snapshot a landed read for background detiling and later compression.
pub(super) fn defer_read(key: Key, layout: &larp_formats::texture::Layout, shift: u32, offset: u64,
    bytes: &[u8], pieces: &[(u32, u32)], parts: &[Piece], total: u64) {
    // `GetCopyableFootprints` may omit the last row's padding from its byte
    // count, while `detile_into` writes the full row pitch. Reserve it too.
    let Some(total) = parts.iter().try_fold(total, |end, p| {
        p.3.Offset.checked_add(u64::from(p.3.Footprint.RowPitch)
            .checked_mul(u64::from(p.4))?.checked_mul(u64::from(p.3.Footprint.Depth))?).map(|x| end.max(x))
    }) else { return };
    let Ok(total) = usize::try_from(total) else { return };
    if bytes.len() > 16 * 1024 * 1024 || total > 32 * 1024 * 1024 { return; }
    if DEFERRED_QUEUED.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| (n < 8).then_some(n + 1)).is_err() { return; }
    let job = Deferred { key, layout: layout.clone(), shift, offset, bytes: bytes.to_vec(),
        pieces: pieces.to_vec(), parts: parts.to_vec(), total };
    if deferred_sender().try_send(job).is_err() {
        DEFERRED_QUEUED.fetch_sub(1, Ordering::Relaxed);
        tracing::debug!("NTC deferred queue full or unavailable; keeping original mip");
    }
}

/// Save one preview mip per candidate; never retain title pointers.
/// # Safety
/// The footprint must be entirely within the mapped upload allocation.
pub(super) unsafe fn scan_bc1(data: *const u8, f: &D3D12_PLACED_SUBRESOURCE_FOOTPRINT, rows: u32, row_bytes: u64, level: u32, key: Key) {
    let Some(dir) = scan_dir() else { return };
    if key.width.checked_shr(level).unwrap_or(0).max(1) < 64 || key.height.checked_shr(level).unwrap_or(0).max(1) < 64 { return; }
    let Ok(mut seen) = SCANNED.get_or_init(|| Mutex::new(HashSet::new())).lock() else { return };
    if seen.len() >= 512 || seen.contains(&key) { return; }
    let pitch = f.Footprint.RowPitch as usize;
    let Ok(row_bytes) = usize::try_from(row_bytes) else { return };
    if row_bytes > pitch || row_bytes % 8 != 0 || f.Footprint.Depth != 1 { return; }
    let Some(len) = row_bytes.checked_mul(rows as usize) else { return };
    let mut output = vec![0; len];
    for row in 0..rows as usize {
        // SAFETY: the caller guarantees the footprint and row_bytes <= pitch.
        unsafe { std::ptr::copy_nonoverlapping(data.add(f.Offset as usize + row * pitch), output.as_mut_ptr().add(row * row_bytes), row_bytes) };
    }
    let path = std::path::PathBuf::from(dir).join(format!("{:08x}_{}_{}x{}_mip{level:02}.bc1", key.path, key.index, key.width, key.height));
    match std::fs::write(&path, &output) {
        Ok(()) => { seen.insert(key); tracing::info!(level, bytes = len, path = %path.display(), "texture experiment: captured candidate"); }
        Err(error) => tracing::warn!(%error, path = %path.display(), "texture experiment: candidate capture failed"),
    }
}

/// Save compact BC1 block rows, without the GPU upload footprint's padding.
/// Capture is diagnostic-only and may stall the streaming worker.
/// # Safety
/// The complete footprint must be inside the mapped upload allocation.
pub(super) unsafe fn capture_bc1(data: *const u8, footprint: &D3D12_PLACED_SUBRESOURCE_FOOTPRINT, rows: u32, row_bytes: u64, level: u32) {
    let Some(dir) = std::env::var_os("VODKA_TEXTURE_CAPTURE_DIR") else { return };
    let pitch = footprint.Footprint.RowPitch as usize;
    let Ok(row_bytes) = usize::try_from(row_bytes) else { return };
    if row_bytes > pitch || row_bytes % 8 != 0 || footprint.Footprint.Depth != 1 { return; }
    let Some(len) = row_bytes.checked_mul(rows as usize) else { return };
    static CAPTURED: OnceLock<Mutex<HashSet<u32>>> = OnceLock::new();
    let Ok(mut captured) = CAPTURED.get_or_init(|| Mutex::new(HashSet::new())).lock() else { return };
    if captured.contains(&level) { return; }
    let mut output = vec![0u8; len];
    for row in 0..rows as usize {
        // SAFETY: caller guarantees the footprint, and row_bytes <= pitch.
        let source = unsafe { data.add(footprint.Offset as usize + row * pitch) };
        unsafe { std::ptr::copy_nonoverlapping(source, output.as_mut_ptr().add(row * row_bytes), row_bytes) };
    }
    let path = std::path::PathBuf::from(dir).join(format!("mip-{level:02}.bc1"));
    match std::fs::write(&path, &output) {
        Ok(()) => { captured.insert(level); tracing::info!(level, bytes = len, path = %path.display(), "texture experiment: captured BC1 mip"); }
        Err(error) => tracing::warn!(%error, path = %path.display(), "texture experiment: capture failed"),
    }
}

/// Paint one BC1 footprint magenta, leaving D3D row padding untouched.
///
/// # Safety
/// `data` points to the mapped allocation containing the complete footprint.
pub(super) unsafe fn fill_bc1(data: *mut u8, footprint: &D3D12_PLACED_SUBRESOURCE_FOOTPRINT, rows: u32, row_bytes: u64) {
    let pitch = footprint.Footprint.RowPitch as usize;
    let Ok(row_bytes) = usize::try_from(row_bytes) else { return };
    if row_bytes > pitch || row_bytes % 8 != 0 || footprint.Footprint.Depth != 1 { return; }
    const BLOCK: [u8; 8] = [0x1f, 0xf8, 0x1f, 0xf8, 0, 0, 0, 0];
    for row in 0..rows as usize {
        // SAFETY: caller guarantees the footprint is within the mapped allocation;
        // row_bytes is checked against the footprint pitch above.
        let ptr = unsafe { data.add(footprint.Offset as usize + row * pitch) };
        for at in (0..row_bytes).step_by(8) {
            unsafe { std::ptr::copy_nonoverlapping(BLOCK.as_ptr(), ptr.add(at), 8) };
        }
    }
    static WRITES: AtomicU64 = AtomicU64::new(0);
    if WRITES.fetch_add(1, Ordering::Relaxed) == 0 {
        tracing::info!("texture experiment: replaced first streamed BC1 mip with magenta");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D12::D3D12_SUBRESOURCE_FOOTPRINT;

    #[test]
    fn artifact_signature_changes_when_cached_chain_is_removed() {
        let dir = std::env::temp_dir().join(format!("vodka-ntc-artifacts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let key = Key { path: 1, index: 2, width: 64, height: 64, format: 1 };
        let payload = dir.join("00000001_2_64x64_test.ntc");
        let index = dir.join("00000001_2_64x64_test.ntc.vni");
        std::fs::write(&payload, b"payload").unwrap();
        std::fs::write(&index, b"index").unwrap();
        let original = chain_artifacts(&dir, key).unwrap().unwrap();
        std::fs::remove_file(&payload).unwrap();
        assert_ne!(chain_artifacts(&dir, key).unwrap(), Some(original));
        std::fs::remove_file(&index).unwrap();
        assert!(chain_artifacts(&dir, key).unwrap().is_none());
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn selection_requires_complete_identity() {
        assert_eq!(parse("0x1234abcd:42:1024:512"), Some(Key { path: 0x1234abcd, index: 42, width: 1024, height: 512, format: 1 }));
        for bad in ["123:1:1", "bad:1:0:5", "z:1:4:4", "1:2:3:4:5"] { assert_eq!(parse(bad), None); }
    }

    #[test]
    fn tiled_fingerprint_includes_layout_and_source_bytes() {
        use larp_formats::texture::{Desc, Dimension, Layout, Swizzle};
        let desc = Desc { dimension: Dimension::Tex2d, width: 64, height: 64, depth: 1,
            mips: 2, element_bytes: 8, block: 4, samples: 1, swizzle: Swizzle::LINEAR };
        let layout = Layout::new(&desc).unwrap();
        let a = raw_fingerprint(&layout, 0, b"source");
        assert_eq!(a, raw_fingerprint(&layout, 0, b"source"));
        assert_ne!(a, raw_fingerprint(&layout, 1, b"source"));
        assert_ne!(a, raw_fingerprint(&layout, 0, b"changed"));
        let mut altered = desc;
        altered.width = 128;
        assert_ne!(a, raw_fingerprint(&Layout::new(&altered).unwrap(), 0, b"source"));
    }

    #[test]
    fn writes_only_bc1_rows() {
        let f = D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: 8, Footprint: D3D12_SUBRESOURCE_FOOTPRINT { RowPitch: 24, Depth: 1, ..Default::default() } };
        let mut bytes = [0x55; 64];
        unsafe { fill_bc1(bytes.as_mut_ptr(), &f, 2, 16) };
        for start in [8, 16, 32, 40] { assert_eq!(&bytes[start..start + 8], &[0x1f, 0xf8, 0x1f, 0xf8, 0, 0, 0, 0]); }
        assert_eq!(&bytes[24..32], &[0x55; 8]);
        assert_eq!(&bytes[48..], &[0x55; 16]);
    }

    #[test]
    fn deferred_snapshot_preserves_original_mip_bytes() {
        use larp_formats::texture::{Desc, Dimension, Layout, Swizzle};
        let layout = Layout::new(&Desc { dimension: Dimension::Tex2d, width: 64, height: 64, depth: 1,
            mips: 1, element_bytes: 8, block: 4, samples: 1, swizzle: Swizzle::LINEAR }).unwrap();
        let f = D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: 0, Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
            Width: 64, Height: 64, RowPitch: 256, Depth: 1, ..Default::default() } };
        let job = Deferred { key: Key { path: 1, index: 2, width: 64, height: 64, format: 1 }, shift: 0, offset: 0,
            bytes: vec![0x55; layout.size as usize], layout, pieces: vec![(0, 0)],
            parts: vec![(0, 0, 0, f, 16, 128, 4096)], total: 4096 };
        let dir = std::env::temp_dir().join(format!("vodka-ntc-deferred-test-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        persist_deferred(&dir, job);
        let paths: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "job")).collect();
        assert_eq!(paths.len(), 1);
        let saved = std::fs::read(&paths[0]).unwrap();
        assert_eq!(&saved[..8], &[64, 0, 0, 0, 64, 0, 0, 0]);
        assert_eq!(saved.len(), 8 + 2048);
        assert!(saved[8..].iter().all(|&b| b == 0x55));
        std::fs::remove_file(&paths[0]).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn deferred_snapshot_relocates_a_partial_mip_read() {
        use larp_formats::texture::{Desc, Dimension, Layout, Swizzle};
        let layout = Layout::new(&Desc { dimension: Dimension::Tex2d, width: 128, height: 128, depth: 1,
            mips: 2, element_bytes: 8, block: 4, samples: 1, swizzle: Swizzle::LINEAR }).unwrap();
        let (start, end) = super::super::place(&layout, 1, 0);
        let f = D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: 0, Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
            Width: 64, Height: 64, RowPitch: 256, Depth: 1, ..Default::default() } };
        let job = Deferred { key: Key { path: 1, index: 2, width: 128, height: 128, format: 1 }, shift: 0, offset: start,
            bytes: vec![0x6a; (end - start) as usize], layout, pieces: vec![(1, 0)],
            parts: vec![(1, 0, 1, f, 16, 128, 4096)], total: 4096 };
        let dir = std::env::temp_dir().join(format!("vodka-ntc-partial-test-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        persist_deferred(&dir, job);
        let paths: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "job")).collect();
        assert_eq!(paths.len(), 1);
        assert!(paths[0].file_name().unwrap().to_string_lossy().contains("mip01"));
        let saved = std::fs::read(&paths[0]).unwrap();
        assert_eq!(&saved[..8], &[64, 0, 0, 0, 64, 0, 0, 0]);
        assert_eq!(saved.len(), 8 + 2048);
        assert!(saved[8..].iter().all(|&b| b == 0x6a));
        std::fs::remove_file(&paths[0]).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    #[ignore = "requires configured NVIDIA NTC CLI, Python, Pillow and CUDA GPU"]
    fn deferred_job_prepares_cache_and_is_removed() {
        let root = std::path::PathBuf::from(std::env::var_os("VODKA_NTC_CACHE_DIR").unwrap());
        std::fs::create_dir_all(&root).unwrap();
        let job = root.join("deferred-integration-test.job");
        let mut data = Vec::new();
        data.extend_from_slice(&64u32.to_le_bytes());
        data.extend_from_slice(&64u32.to_le_bytes());
        data.extend_from_slice(&[0u8; 2048]);
        std::fs::write(&job, data).unwrap();
        prepare_deferred(&job).unwrap();
        assert!(!job.exists());
        assert!(std::fs::read_dir(root).unwrap().filter_map(Result::ok).any(|e| {
            e.path().extension().is_some_and(|x| x == "ntc" || x == "skip")
        }));
    }

    #[test]
    #[ignore = "requires the NTC encoder, Pillow and the four-mip BC1 fixture"]
    fn deferred_jobs_produce_an_indexed_chain() {
        use std::io::Write;
        let root = std::env::temp_dir().join(format!("vodka-ntc-chain-worker-test-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let mut jobs = Vec::new();
        for level in 0..4u32 {
            let fixture = std::env::temp_dir().join(format!("codex-ntc-chain-test/mip-{level:02}.bc1"));
            let job = root.join(format!("0424cb40_1394_512x512_mip{level:02}_{level:064x}.job"));
            let mut file = std::fs::File::create(&job).unwrap();
            file.write_all(&(512u32 >> level).to_le_bytes()).unwrap();
            file.write_all(&(512u32 >> level).to_le_bytes()).unwrap();
            file.write_all(&std::fs::read(fixture).unwrap()).unwrap();
            jobs.push(job);
        }
        let build = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
        prepare_chains(&root, build, &jobs).unwrap();
        assert!(std::fs::read_dir(root.join("chains")).unwrap().filter_map(Result::ok)
            .any(|entry| entry.path().extension().is_some_and(|ext| ext == "vni")));
        assert!(jobs.iter().all(|job| job.exists()));
        std::fs::remove_dir_all(root).unwrap();
    }
}
