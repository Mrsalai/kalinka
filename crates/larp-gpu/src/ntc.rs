//! Optional LibNTC payload preparation. This module only owns CPU-side data;
//! publication as a game texture requires the resident sampling path.
#![allow(dead_code)]

use std::ffi::{c_char, c_void, CStr};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::NonNull;
use std::sync::{Arc, Mutex, OnceLock};
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D12::ID3D12Device;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B4G4R4A4_UNORM, DXGI_FORMAT_R32_TYPELESS, DXGI_SAMPLE_DESC};

static GAME_BUILD: OnceLock<[u8; 32]> = OnceLock::new();
static RESIDENT_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static RESIDENT_COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static PROXY_COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static DEFERRED_WAKE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static QUERIED_TEXTURES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static CONVERTED_TEXTURES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static REPLACED_BC1_BYTES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static RESIDENT_CACHE_BYTES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static RAW_VERIFIED_MIPS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Lock-free panel snapshot. Savings are an estimate: replaced BC1 resources
/// and evicted NTC resources can remain alive until GPU/descriptor retirement.
pub(crate) struct OverlayStats {
    pub queried: u64,
    pub converted: u64,
    pub saved_bytes: i128,
}
pub(crate) fn overlay_stats() -> Option<OverlayStats> {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    if !*ENABLED.get_or_init(|| std::env::var("VODKA_NTC_RESIDENT").as_deref() == Ok("1")) { return None; }
    use std::sync::atomic::Ordering::Relaxed;
    Some(OverlayStats { queried: QUERIED_TEXTURES.load(Relaxed), converted: CONVERTED_TEXTURES.load(Relaxed),
        saved_bytes: i128::from(REPLACED_BC1_BYTES.load(Relaxed)) - i128::from(RESIDENT_CACHE_BYTES.load(Relaxed)) })
}
pub(crate) fn set_queried_textures(count: usize) {
    QUERIED_TEXTURES.fetch_max(count as u64, std::sync::atomic::Ordering::Relaxed);
}
fn replaced_handles() -> &'static Mutex<std::collections::HashMap<u64, u64>> {
    static HANDLES: OnceLock<Mutex<std::collections::HashMap<u64, u64>>> = OnceLock::new();
    HANDLES.get_or_init(Default::default)
}
pub(crate) fn note_proxy_published(handle: u64, native_bytes: u64) {
    let mut handles = replaced_handles().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(old) = handles.insert(handle, native_bytes) {
        REPLACED_BC1_BYTES.fetch_sub(old, std::sync::atomic::Ordering::Relaxed);
    }
    REPLACED_BC1_BYTES.fetch_add(native_bytes, std::sync::atomic::Ordering::Relaxed);
}
pub(crate) fn note_proxy_removed(handle: u64) {
    if !has_proxy() { return; }
    if let Some(bytes) = replaced_handles().lock().unwrap_or_else(|e| e.into_inner()).remove(&handle) {
        REPLACED_BC1_BYTES.fetch_sub(bytes, std::sync::atomic::Ordering::Relaxed);
    }
}

pub(crate) fn resident_generation() -> u64 { RESIDENT_GENERATION.load(std::sync::atomic::Ordering::Acquire) }
pub(crate) fn has_resident() -> bool { RESIDENT_COUNT.load(std::sync::atomic::Ordering::Acquire) != 0 }
pub(crate) fn has_proxy() -> bool { PROXY_COUNT.load(std::sync::atomic::Ordering::Acquire) != 0 }
pub(crate) fn minimum_vram_savings() -> u64 {
    static MINIMUM: OnceLock<u64> = OnceLock::new();
    *MINIMUM.get_or_init(|| std::env::var("VODKA_NTC_MIN_VRAM_SAVINGS_KIB").ok()
        .and_then(|v| v.parse::<u64>().ok()).unwrap_or(64).saturating_mul(1024))
}
fn worthwhile_vram_replacement(native: Option<u64>, ntc: u64, minimum: u64) -> bool {
    native.is_some_and(|native| native > ntc && native - ntc >= minimum)
}
pub(crate) fn proxy_created() { PROXY_COUNT.fetch_add(1, std::sync::atomic::Ordering::Release); }
pub(crate) fn proxy_retired() { PROXY_COUNT.fetch_sub(1, std::sync::atomic::Ordering::Release); }
pub(crate) fn invalidate_bindings() { RESIDENT_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Release); }

// Counts bytes made available in CPU-visible staging, not physical PCIe
// transactions. The driver and ReBAR determine actual bus traffic.
static NATIVE_STAGED_BYTES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static NTC_STAGED_BYTES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static NATIVE_STAGE_EVENTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static NATIVE_SOURCE_AVOIDED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static NATIVE_FOOTPRINT_AVOIDED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(crate) fn note_native_staged(bytes: u64) {
    use std::sync::atomic::Ordering::Relaxed;
    NATIVE_STAGED_BYTES.fetch_add(bytes, Relaxed);
    if NATIVE_STAGE_EVENTS.fetch_add(1, Relaxed) % 128 == 0 {
        tracing::info!(native_staged_bytes = NATIVE_STAGED_BYTES.load(Relaxed),
            ntc_staged_bytes = NTC_STAGED_BYTES.load(Relaxed),
            native_source_bytes_avoided = NATIVE_SOURCE_AVOIDED.load(Relaxed),
            native_bc1_footprint_bytes_avoided = NATIVE_FOOTPRINT_AVOIDED.load(Relaxed),
            "NTC experiment staging totals (not measured PCIe traffic)");
    }
}


pub(crate) fn note_native_avoided(raw: u64, footprint: u64) {
    use std::sync::atomic::Ordering::Relaxed;
    let raw_total = NATIVE_SOURCE_AVOIDED.fetch_add(raw, Relaxed) + raw;
    let footprint_total = NATIVE_FOOTPRINT_AVOIDED.fetch_add(footprint, Relaxed) + footprint;
    tracing::info!(raw_source_bytes = raw, bc1_footprint_bytes = footprint,
        raw_source_total = raw_total, bc1_footprint_total = footprint_total,
        "NTC mip queued for GPU BC1 reconstruction; native CPU upload skipped");
}

/// Called with the hash of the unmodified executable before game startup.
pub fn set_game_build(build: [u8; 32]) {
    let _ = GAME_BUILD.set(build);
    if std::env::var("VODKA_NTC_RESIDENT").as_deref() == Ok("1") {
        // Index metadata before the first streaming burst. This does not
        // load NTC payloads or start GPU work at startup.
        let _ = std::thread::Builder::new().name("ntc-cache-index".into()).spawn(|| {
            let _ = catalog();
            let _ = raw_payload_worker();
        });
    }
}

pub(crate) fn game_build() -> Option<[u8; 32]> { GAME_BUILD.get().copied() }

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
struct Info {
    width: u32, height: u32, color_mips: u32,
    latent_width: u32, latent_height: u32, latent_mips: u32, layers: u32,
    weight_bytes: usize, inference_bytes: usize, subresources: usize,
}
#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Subresource {
    width: u32, height: u32, row_pitch: u32, mip: u32, layer: u32,
    data: *const u8, size: usize,
}
unsafe extern "C" {
    fn vodka_ntc_error() -> *const c_char;
    fn vodka_ntc_load(dll: *const u16, device: *mut c_void, bytes: *const u8, size: usize) -> *mut c_void;
    fn vodka_ntc_free(payload: *mut c_void);
    fn vodka_ntc_info(payload: *const c_void, info: *mut Info) -> bool;
    fn vodka_ntc_weights(payload: *const c_void) -> *const u8;
    fn vodka_ntc_constants(payload: *const c_void) -> *const u8;
    fn vodka_ntc_subresource(payload: *const c_void, index: usize, result: *mut Subresource) -> bool;
    fn vodka_ntc_fused(payload: *const c_void, mip: u32, first: *mut i32, last: *mut i32) -> bool;
}

struct Payload(NonNull<c_void>);
impl Drop for Payload { fn drop(&mut self) { unsafe { vodka_ntc_free(self.0.as_ptr()) } } }

/// Prepared bytes are owned independently of the DLL and can be transferred
/// to the render queue without keeping transient LibNTC objects alive.
pub(crate) struct Prepared {
    info: Info,
    source_digest: blake3::Hash,
    pub(crate) weights: Vec<u8>,
    pub(crate) constants: Vec<u8>,
    pub(crate) latent: Vec<Latent>,
    pub(crate) fused: Vec<(u32, u32)>,
}
pub(crate) struct Latent {
    pub(crate) width: u32, pub(crate) height: u32, pub(crate) row_pitch: u32,
    pub(crate) mip: u32, pub(crate) layer: u32, pub(crate) bytes: Vec<u8>,
}

/// Asset/build identity and exact source-mip checksums for one cached chain.
/// A matching cache index alone never marks a GPU resource ready.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct CacheIndex {
    build: [u8; 32],
    content: crate::mips::Content,
    width: u32,
    height: u32,
    format: u32,
    first: u32,
    ntc_crc: u32,
    mip_crc: Vec<u32>,
    raw_hashes: Option<Vec<[u8; 32]>>,
}
impl CacheIndex {
    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, &'static str> {
        let read = |at: usize| -> Option<u32> {
            Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
        };
        if bytes.get(..8) != Some(b"VNTCID01") { return Err("unsupported NTC index"); }
        let version = read(8).ok_or("missing NTC index version")?;
        if !matches!(version, 1 | 2 | 3) { return Err("unsupported NTC index"); }
        let head = if version == 3 { 76 } else { 72 };
        let build = bytes.get(12..44).ok_or("truncated NTC index")?.try_into().map_err(|_| "invalid build identity")?;
        let content = crate::mips::Content { path: read(44).ok_or("missing asset path")?, index: read(48).ok_or("missing asset index")? };
        let width = read(52).ok_or("missing width")?;
        let height = read(56).ok_or("missing height")?;
        let first = read(60).ok_or("missing first mip")?;
        let count = read(64).ok_or("missing mip count")?;
        let ntc_crc = read(68).ok_or("missing NTC checksum")?;
        let format = if version == 3 { read(72).ok_or("missing source format")? } else { 1 };
        if !matches!(format, 1 | 2 | 3 | 4 | 5 | 7) { return Err("unsupported source format"); }
        if width == 0 || height == 0 || width > 16384 || height > 16384 || count == 0 || count > 16 ||
            first.checked_add(count).is_none_or(|end| end > u32::BITS - width.max(height).leading_zeros()) ||
            bytes.len() != head + count as usize * (if version >= 2 { 36 } else { 4 }) {
            return Err("invalid NTC index geometry");
        }
        let mip_crc = (0..count as usize).map(|i| read(head + i * 4).unwrap()).collect();
        let raw_hashes = if version >= 2 {
            let start = head + count as usize * 4;
            Some((0..count as usize).map(|i| bytes[start + i * 32..start + (i + 1) * 32].try_into().unwrap()).collect())
        } else { None };
        Ok(Self { build, content, width, height, format, first, ntc_crc, mip_crc, raw_hashes })
    }

    fn matches_identity(&self, build: &[u8; 32], identity: &crate::mips::NtcIdentity,
        requested: std::ops::Range<u32>) -> bool {
        &self.build == build && self.content == identity.content && self.width == identity.width &&
            self.height == identity.height && self.format == identity.format && requested.start < requested.end && requested.start >= self.first &&
            requested.end <= self.first + self.mip_crc.len() as u32 && requested.end <= identity.full_mips
    }

    pub(crate) fn matches(&self, build: &[u8; 32], identity: &crate::mips::NtcIdentity,
        requested: std::ops::Range<u32>, ntc_bytes: &[u8]) -> bool {
        self.matches_identity(build, identity, requested) && zlib_rs::crc32::crc32(0, ntc_bytes) == self.ntc_crc
    }

    pub(crate) fn matches_source_mip(&self, game_level: u32, bc1: &[u8]) -> bool {
        game_level.checked_sub(self.first).and_then(|n| self.mip_crc.get(n as usize))
            .is_some_and(|expected| zlib_rs::crc32::crc32(0, bc1) == *expected)
    }

    fn matches_raw_mip(&self, game_level: u32, fingerprint: &[u8; 32]) -> bool {
        game_level.checked_sub(self.first).and_then(|n| self.raw_hashes.as_ref()?.get(n as usize))
            .is_some_and(|expected| fingerprint == expected)
    }
}

struct Candidate {
    index: CacheIndex,
    path: std::path::PathBuf,
    payload: Option<(Arc<[u8]>, blake3::Hash)>,
    verified: u16,
}

#[derive(Clone)]
pub(crate) struct VerifiedChain {
    pub(crate) bytes: Arc<[u8]>,
    pub(crate) digest: blake3::Hash,
    pub(crate) first_game_mip: u32,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
struct AssetKey { content: crate::mips::Content, width: u32, height: u32, format: u32 }
impl AssetKey {
    fn of(identity: &crate::mips::NtcIdentity) -> Self {
        Self { content: identity.content, width: identity.width, height: identity.height, format: identity.format }
    }
}
#[derive(Default)]
struct Catalog {
    candidates: Vec<Candidate>,
    by_asset: std::collections::HashMap<AssetKey, Vec<usize>>,
    revision: u64,
}
impl Catalog {
    fn add(&mut self, candidate: Candidate) {
        let key = AssetKey { content: candidate.index.content, width: candidate.index.width, height: candidate.index.height, format: candidate.index.format };
        self.by_asset.entry(key).or_default().push(self.candidates.len());
        self.candidates.push(candidate);
    }
    fn candidates_for<'a>(&'a self, identity: &crate::mips::NtcIdentity) -> impl Iterator<Item = &'a Candidate> + 'a {
        self.by_asset.get(&AssetKey::of(identity)).into_iter().flatten().map(move |&i| &self.candidates[i])
    }

    fn load_payload(&mut self, i: usize) {
        const PAYLOAD_BUDGET: usize = 256 * 1024 * 1024;
        if self.candidates[i].payload.is_some() { return; }
        let path = self.candidates[i].path.clone();
        let crc = self.candidates[i].index.ntc_crc;
        let size = std::fs::metadata(&path).ok().and_then(|m| usize::try_from(m.len()).ok()).unwrap_or(0);
        if size == 0 || size > PAYLOAD_BUDGET { return; }
        if let Ok(data) = std::fs::read(&path) {
            if data.len() == size && zlib_rs::crc32::crc32(0, &data) == crc {
                let digest = blake3::hash(&data);
                self.accept_payload(i, data, digest);
            }
        }
    }

    fn accept_payload(&mut self, i: usize, data: Vec<u8>, digest: blake3::Hash) {
        const PAYLOAD_BUDGET: usize = 256 * 1024 * 1024;
        if self.candidates[i].payload.is_some() { return; }
        let size = data.len();
        if size == 0 || size > PAYLOAD_BUDGET { return; }
        let mut held: usize = self.candidates.iter().filter_map(|c| c.payload.as_ref()).map(|p| p.0.len()).sum();
        for (n, candidate) in self.candidates.iter_mut().enumerate() {
            if held.saturating_add(size) <= PAYLOAD_BUDGET { break; }
            if n != i {
                if let Some((old, _)) = candidate.payload.take() { held = held.saturating_sub(old.len()); }
            }
        }
        if held.saturating_add(size) <= PAYLOAD_BUDGET {
            self.candidates[i].payload = Some((data.into(), digest));
        }
    }

    fn note(&mut self, content: crate::mips::Content, width: u32, height: u32, format: u32, level: u32, bytes: &[u8]) -> bool {
        let mut matched = false;
        let indices = self.by_asset.get(&AssetKey { content, width, height, format }).cloned().unwrap_or_default();
        for i in indices {
            let index = &self.candidates[i].index;
            let Some(bit) = level.checked_sub(index.first).filter(|&n| n < index.mip_crc.len() as u32) else { continue };
            let source_matches = index.matches_source_mip(level, bytes);
            let before = self.candidates[i].verified;
            let had_payload = self.candidates[i].payload.is_some();
            if source_matches {
                self.candidates[i].verified |= 1 << bit;
                if !had_payload { self.load_payload(i); }
                matched |= self.candidates[i].payload.is_some();
            } else { self.candidates[i].verified &= !(1 << bit); }
            if before != self.candidates[i].verified || had_payload != self.candidates[i].payload.is_some() {
                self.revision = self.revision.wrapping_add(1);
            }
        }
        matched
    }

    fn ready(&self, build: &[u8; 32], identity: &crate::mips::NtcIdentity, requested: std::ops::Range<u32>) -> Option<VerifiedChain> {
        self.candidates_for(identity).filter(|c| c.index.raw_hashes.is_some())
            .chain(self.candidates_for(identity).filter(|c| c.index.raw_hashes.is_none()))
            .find_map(|candidate| {
            if !candidate.index.matches_identity(build, identity, requested.clone()) { return None; }
            let verified = requested.clone().all(|mip| {
                let bit = mip - candidate.index.first;
                candidate.verified & (1 << bit) != 0
            });
            let (bytes, digest) = candidate.payload.as_ref()?;
            verified.then(|| VerifiedChain { bytes: bytes.clone(), digest: *digest,
                first_game_mip: candidate.index.first })
        })
    }

    fn matching_raw(&self, build: &[u8; 32], identity: &crate::mips::NtcIdentity,
        mip: u32, fingerprint: &[u8; 32]) -> Vec<VerifiedChain> {
        self.candidates_for(identity).filter_map(|candidate| {
            if !candidate.index.matches_identity(build, identity, identity.held_first..identity.full_mips) ||
                !candidate.index.matches_raw_mip(mip, fingerprint) { return None; }
            let (bytes, digest) = candidate.payload.as_ref()?;
            Some(VerifiedChain { bytes: bytes.clone(), digest: *digest, first_game_mip: candidate.index.first })
        }).collect()
    }

    /// Scan on the background capture worker. Bounds keep malformed cache
    /// files from turning an optional experiment into an unbounded allocation.
    fn load(build: &[u8; 32], dir: &Path) -> Self {
        let mut catalog = Self::default();
        let Ok(entries) = std::fs::read_dir(dir) else { return catalog };
        // Limit index records, not arbitrary directory entries: the cache
        // also contains metadata and many .skip files, which must not hide
        // otherwise valid NTC chains from the catalog.
        for entry in entries.filter_map(Result::ok)
            .filter(|entry| entry.path().extension().is_some_and(|e| e == "vni"))
            .take(16384) {
            let sidecar = entry.path();
            let Ok(meta) = entry.metadata() else { continue };
            if meta.len() > 652 { continue; }
            let Ok(data) = std::fs::read(&sidecar) else { continue };
            let Ok(index) = CacheIndex::parse(&data) else { continue };
            if &index.build != build { continue; }
            let Some(name) = sidecar.file_stem() else { continue };
            let texture = sidecar.with_file_name(name);
            let Ok(meta) = std::fs::metadata(&texture) else { continue };
            if meta.len() == 0 || meta.len() > 256 * 1024 * 1024 { continue; }
            catalog.add(Candidate { index, path: texture, payload: None, verified: 0 });
        }
        catalog
    }
}

static CATALOG: OnceLock<Mutex<Catalog>> = OnceLock::new();

/// Check whether this streamed mip has a fingerprinted full-chain candidate
/// before spending CPU time hashing its tiled bytes.
pub(crate) fn has_raw_candidate(identity: &crate::mips::NtcIdentity, mip: u32) -> bool {
    let (Some(build), Some(catalog)) = (GAME_BUILD.get(), CATALOG.get()) else { return false };
    let Ok(catalog) = catalog.try_lock() else { return false };
    let found = catalog.candidates_for(identity).any(|candidate| candidate.index.raw_hashes.is_some() &&
        candidate.index.matches_identity(build, identity, identity.held_first..identity.full_mips) &&
        mip >= candidate.index.first && mip < candidate.index.first + candidate.index.mip_crc.len() as u32);
    found
}

#[derive(Clone, Copy)]
struct PayloadRequest {
    identity: crate::mips::NtcIdentity,
    native_allocation: Option<u64>,
}

fn raw_payload_worker() -> Option<&'static std::sync::mpsc::SyncSender<AssetKey>> {
    static WORKER: OnceLock<Option<std::sync::mpsc::SyncSender<AssetKey>>> = OnceLock::new();
    WORKER.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::sync_channel::<AssetKey>(128);
        std::thread::Builder::new().name("ntc-payload-load".into()).spawn(move || {
            for asset in rx {
                let Some(catalog) = CATALOG.get() else { continue };
                let candidates = {
                    let catalog = catalog.lock().unwrap_or_else(|e| e.into_inner());
                    catalog.by_asset.get(&asset).into_iter().flatten().filter_map(|&i| {
                        let candidate = &catalog.candidates[i];
                        (candidate.verified != 0 && candidate.payload.is_none())
                            .then(|| (candidate.path.clone(), candidate.index.ntc_crc))
                    }).collect::<Vec<_>>()
                };
                let mut loaded = false;
                for (path, crc) in candidates {
                    let Ok(meta) = std::fs::metadata(&path) else { continue };
                    if meta.len() == 0 || meta.len() > 256 * 1024 * 1024 { continue; }
                    let Ok(data) = std::fs::read(&path) else { continue };
                    if data.len() as u64 != meta.len() || zlib_rs::crc32::crc32(0, &data) != crc { continue; }
                    let digest = blake3::hash(&data);
                    let mut catalog = catalog.lock().unwrap_or_else(|e| e.into_inner());
                    let index = catalog.by_asset.get(&asset).into_iter().flatten().copied().find(|&i| {
                        let c = &catalog.candidates[i];
                        c.path == path && c.index.ntc_crc == crc && c.verified != 0 && c.payload.is_none()
                    });
                    if let Some(i) = index {
                        catalog.accept_payload(i, data, digest);
                        loaded |= catalog.candidates[i].payload.is_some();
                    }
                }
                let request = raw_payload_pending().lock().unwrap_or_else(|e| e.into_inner()).remove(&asset);
                if loaded { invalidate_bindings(); }
                if let Some(request) = request {
                    enqueue_verified(request.identity, request.native_allocation);
                }
            }
        }).ok()?;
        Some(tx)
    }).as_ref()
}

fn raw_payload_pending() -> &'static Mutex<std::collections::HashMap<AssetKey, PayloadRequest>> {
    static PENDING: OnceLock<Mutex<std::collections::HashMap<AssetKey, PayloadRequest>>> = OnceLock::new();
    PENDING.get_or_init(Default::default)
}

/// Verify a cached mip against the actual streamed tiled bytes. Loading the
/// NTC file remains on a worker; the streaming thread never waits for disk.
pub(crate) fn note_raw(identity: &crate::mips::NtcIdentity, mip: u32, fingerprint: &[u8; 32],
    native_allocation: Option<u64>) {
    let (Some(build), Some(catalog)) = (GAME_BUILD.get(), CATALOG.get()) else { return };
    let Ok(mut catalog) = catalog.try_lock() else { return };
    let asset = AssetKey::of(identity);
    let indices = catalog.by_asset.get(&asset).cloned().unwrap_or_default();
    let mut changed = false;
    let mut needs_payload = false;
    for i in indices {
        let candidate = &mut catalog.candidates[i];
        if !candidate.index.matches_identity(build, identity, identity.held_first..identity.full_mips) { continue; }
        let Some(bit) = mip.checked_sub(candidate.index.first).filter(|&n| n < candidate.index.mip_crc.len() as u32) else { continue };
        if candidate.index.raw_hashes.is_none() { continue; }
        let before = candidate.verified;
        if candidate.index.matches_raw_mip(mip, fingerprint) {
            candidate.verified |= 1 << bit;
            needs_payload |= candidate.payload.is_none();
        } else {
            candidate.verified &= !(1 << bit);
        }
        changed |= before != candidate.verified;
    }
    drop(catalog);
    if changed {
        let count = RAW_VERIFIED_MIPS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        if count == 1 || count % 256 == 0 {
            tracing::info!(count, "NTC streamed mip fingerprint verification updated");
        }
        invalidate_bindings();
    }
    // Queue completed chains from streaming itself: descriptor fast paths
    // need not revisit a texture just to start its resident upload.
    enqueue_verified(*identity, native_allocation);
    if needs_payload {
        if let Some(worker) = raw_payload_worker() {
            if let Ok(mut pending) = raw_payload_pending().try_lock() {
                let request = PayloadRequest { identity: *identity, native_allocation };
                let is_new = pending.insert(asset, request).is_none();
                if is_new && worker.try_send(asset).is_err() { pending.remove(&asset); }
            }
        }
    }
}

fn catalog() -> &'static Mutex<Catalog> {
    CATALOG.get_or_init(|| {
        if std::env::var("VODKA_NTC_RESIDENT").as_deref() != Ok("1") { return Mutex::new(Catalog::default()); }
        let Some(build) = GAME_BUILD.get() else { return Mutex::new(Catalog::default()) };
        let dir = std::env::var_os("VODKA_NTC_CHAIN_DIR").map(std::path::PathBuf::from)
            .or_else(|| std::env::var_os("VODKA_NTC_CACHE_DIR").map(|p| std::path::PathBuf::from(p).join("chains")))
            .or_else(|| std::env::var_os("LOCALAPPDATA").map(|p| std::path::PathBuf::from(p).join("Vodka").join("ntc-cache").join("chains")));
        let found = dir.as_deref().map_or_else(Catalog::default, |dir| Catalog::load(build, dir));
        CONVERTED_TEXTURES.store(found.by_asset.len() as u64, std::sync::atomic::Ordering::Relaxed);
        tracing::info!(candidates = found.candidates.len(), "NTC cached texture chains indexed");
        Mutex::new(found)
    })
}

/// Discover newly published chains after a background conversion. Existing
/// verified records are retained; the caller replays the captured source mips.
pub(crate) fn refresh_catalog() {
    let Some(build) = GAME_BUILD.get() else { return };
    let dir = std::env::var_os("VODKA_NTC_CHAIN_DIR").map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("VODKA_NTC_CACHE_DIR").map(|p| std::path::PathBuf::from(p).join("chains")))
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(|p| std::path::PathBuf::from(p).join("Vodka").join("ntc-cache").join("chains")));
    let Some(dir) = dir else { return };
    let found = Catalog::load(build, &dir);
    let mut current = catalog().lock().unwrap_or_else(|e| e.into_inner());
    let mut known: std::collections::HashSet<_> = current.candidates.iter().map(|old| old.path.clone()).collect();
    for candidate in found.candidates {
        if known.insert(candidate.path.clone()) {
            current.add(candidate);
        }
    }
    CONVERTED_TEXTURES.store(current.by_asset.len() as u64, std::sync::atomic::Ordering::Relaxed);
}

/// Keep catalog I/O off the loading thread and coalesce overlapping refreshes.
pub(crate) fn refresh_catalog_async() -> bool {
    static RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if RUNNING.swap(true, std::sync::atomic::Ordering::AcqRel) { return false; }
    if std::thread::Builder::new().name("ntc-startup-index".into()).spawn(|| {
        struct Done;
        impl Drop for Done {
            fn drop(&mut self) { RUNNING.store(false, std::sync::atomic::Ordering::Release); }
        }
        let _done = Done;
        refresh_catalog();
    }).is_err() {
        RUNNING.store(false, std::sync::atomic::Ordering::Release);
        return false;
    }
    true
}

/// Called on the background detiling worker, never on the streaming thread.
pub(crate) fn note_source(content: crate::mips::Content, width: u32, height: u32, format: u32, level: u32, bytes: &[u8]) -> bool {
    if std::env::var("VODKA_NTC_RESIDENT").as_deref() != Ok("1") { return false; }
    let mut guard = catalog().lock().unwrap_or_else(|e| e.into_inner());
    let before = guard.revision;
    let matched = guard.note(content, width, height, format, level, bytes);
    let changed = guard.revision != before;
    drop(guard);
    if changed { RESIDENT_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Release); }
    matched
}

/// The deferred writer uses this to upgrade legacy cache entries with tiled
/// fingerprints, even when their decoded BC1 checksum already matches.
pub(crate) fn has_raw_index(content: crate::mips::Content, width: u32, height: u32, format: u32,
    level: u32, fingerprint: &[u8; 32]) -> bool {
    if std::env::var("VODKA_NTC_RESIDENT").as_deref() != Ok("1") { return false; }
    let guard = catalog().lock().unwrap_or_else(|e| e.into_inner());
    let found = guard.by_asset.get(&AssetKey { content, width, height, format }).into_iter().flatten()
        .any(|&i| guard.candidates[i].index.matches_raw_mip(level, fingerprint));
    found
}

/// A candidate can only be selected after every requested original mip has
/// been verified. The returned bytes are immutable and own their storage.
pub(crate) fn ready_chain(identity: &crate::mips::NtcIdentity, requested: std::ops::Range<u32>) -> Option<VerifiedChain> {
    let build = GAME_BUILD.get()?;
    // Never scan or wait on the rendering/streaming thread: a busy or not
    // yet initialized catalog simply keeps the native texture for now.
    let catalog = CATALOG.get()?.try_lock().ok()?;
    let ready = catalog.ready(build, identity, requested.clone());
    if ready.is_none() {
        static SAID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let candidate = catalog.candidates_for(identity)
            .find(|candidate| candidate.index.matches_identity(build, identity, requested.clone()))
            .or_else(|| catalog.candidates_for(identity).next());
        if let Some(candidate) = candidate {
            if SAID.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 32 {
                tracing::info!(path = format_args!("{:08x}", identity.content.path), index = identity.content.index,
                    requested_first = requested.start, requested_end = requested.end,
                    chain_first = candidate.index.first, chain_end = candidate.index.first + candidate.index.mip_crc.len() as u32,
                    verified_mask = format_args!("{:#x}", candidate.verified), payload_loaded = candidate.payload.is_some(),
                    "NTC cached chain not yet ready for this texture");
            }
        }
    }
    ready
}
impl Prepared {
    /// Predict the committed GPU allocation before creating a duplicate.
    fn resident_allocation_bytes(&self, device: &ID3D12Device) -> Result<u64, String> {
        let latent = D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: self.info.latent_width.into(), Height: self.info.latent_height,
            DepthOrArraySize: self.info.layers.try_into().map_err(|_| "too many latent layers")?,
            MipLevels: self.info.latent_mips.try_into().map_err(|_| "too many latent mips")?,
            Format: DXGI_FORMAT_B4G4R4A4_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default() };
        let constants_offset = align(self.weights.len() as u64, 256).ok_or("weights size overflow")?;
        let parameters_bytes = align(constants_offset.checked_add(self.constants.len() as u64).ok_or("parameters overflow")?, 256)
            .ok_or("parameters alignment overflow")?;
        let parameters = buffer_desc(parameters_bytes);
        let texture_bytes = unsafe { device.GetResourceAllocationInfo(0, &[latent]) }.SizeInBytes;
        let parameter_bytes = unsafe { device.GetResourceAllocationInfo(0, &[parameters]) }.SizeInBytes;
        if texture_bytes == u64::MAX || parameter_bytes == u64::MAX { return Err("D3D12 rejected NTC allocation".into()); }
        texture_bytes.checked_add(parameter_bytes).ok_or_else(|| "allocation size overflow".into())
    }

    pub(crate) fn digest(&self) -> blake3::Hash { self.source_digest }
    pub(crate) fn load(device: &ID3D12Device, dll: &Path, bytes: &[u8]) -> Result<Self, String> {
        let wide: Vec<u16> = dll.as_os_str().encode_wide().chain(Some(0)).collect();
        let raw = unsafe { vodka_ntc_load(wide.as_ptr(), device.as_raw(), bytes.as_ptr(), bytes.len()) };
        let payload = Payload(NonNull::new(raw).ok_or_else(|| unsafe {
            let p = vodka_ntc_error();
            if p.is_null() { "LibNTC preparation failed".to_owned() } else { CStr::from_ptr(p).to_string_lossy().into_owned() }
        })?);
        let ptr = payload.0.as_ptr();
        let mut info = Info::default();
        if !unsafe { vodka_ntc_info(ptr, &mut info) } { return Err("missing NTC metadata".into()); }
        // All pointers stay valid while `payload` is alive, and its lengths
        // originate in the checked native bridge.
        let weights = unsafe { std::slice::from_raw_parts(vodka_ntc_weights(ptr), info.weight_bytes) }.to_vec();
        let constants = unsafe { std::slice::from_raw_parts(vodka_ntc_constants(ptr), info.inference_bytes) }.to_vec();
        let mut latent = Vec::with_capacity(info.subresources);
        for i in 0..info.subresources {
            let mut s = Subresource::default();
            if !unsafe { vodka_ntc_subresource(ptr, i, &mut s) } || s.data.is_null() { return Err("missing NTC latent".into()); }
            let bytes = unsafe { std::slice::from_raw_parts(s.data, s.size) }.to_vec();
            latent.push(Latent { width: s.width, height: s.height, row_pitch: s.row_pitch, mip: s.mip, layer: s.layer, bytes });
        }
        let mut fused = Vec::with_capacity(info.color_mips as usize);
        for mip in 0..info.color_mips {
            let (mut first, mut last) = (-1, -1);
            if !unsafe { vodka_ntc_fused(ptr, mip, &mut first, &mut last) } || first < 0 || last < first || last >= info.color_mips as i32 {
                return Err("invalid NTC fused mip range".into());
            }
            fused.push((first as u32, last as u32));
        }
        Ok(Self { info, source_digest: blake3::hash(bytes), weights, constants, latent, fused })
    }

    pub(crate) fn dimensions(&self) -> (u32, u32, u32) { (self.info.width, self.info.height, self.info.color_mips) }
    pub(crate) fn latent_dimensions(&self) -> (u32, u32, u32, u32) {
        (self.info.latent_width, self.info.latent_height, self.info.latent_mips, self.info.layers)
    }

    /// Verify that this texture set can represent the exact contiguous range
    /// the title wants. NTC mip zero maps to `first_game_mip`.
    pub(crate) fn matches_game_mips(&self, full_width: u32, full_height: u32,
        first_game_mip: u32, requested: std::ops::Range<u32>) -> bool {
        let Some(end) = first_game_mip.checked_add(self.info.color_mips) else { return false };
        full_width > 0 && full_height > 0 && first_game_mip < 32 &&
            self.info.width == full_width.checked_shr(first_game_mip).unwrap_or(0).max(1) &&
            self.info.height == full_height.checked_shr(first_game_mip).unwrap_or(0).max(1) &&
            requested.start < requested.end && requested.start >= first_game_mip && requested.end <= end
    }

    pub(crate) fn matches_chain(&self, chain: &VerifiedChain, identity: &crate::mips::NtcIdentity,
        requested: std::ops::Range<u32>) -> bool {
        self.source_digest == chain.digest && self.matches_game_mips(identity.width, identity.height, chain.first_game_mip, requested)
    }
}

/// One immutable resident texture set and its staging resource. The caller
/// must keep this alive through completion of the list recorded by `record`.
pub(crate) struct ResidentUpload {
    source_digest: blake3::Hash,
    pub(crate) latents: ID3D12Resource,
    pub(crate) parameters: ID3D12Resource,
    upload: Option<ID3D12Resource>,
    footprints: Vec<D3D12_PLACED_SUBRESOURCE_FOOTPRINT>,
    parameters_at: u64,
    parameters_bytes: u64,
    pub(crate) constants_offset: u64,
    pub(crate) copied_texel_bytes: u64,
    pub(crate) copied_parameter_bytes: u64,
    pub(crate) allocation_bytes: u64,
}

fn align(value: u64, boundary: u64) -> Option<u64> {
    value.checked_add(boundary - 1).map(|v| v & !(boundary - 1))
}

fn committed(device: &ID3D12Device, heap_type: D3D12_HEAP_TYPE, desc: &D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES) -> Result<ID3D12Resource, String> {
    let heap = D3D12_HEAP_PROPERTIES { Type: heap_type, CreationNodeMask: 1, VisibleNodeMask: 1, ..Default::default() };
    let mut resource: Option<ID3D12Resource> = None;
    unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, desc, state, None, &mut resource) }
        .map_err(|e| e.to_string())?;
    resource.ok_or_else(|| "D3D12 returned no NTC resource".into())
}

fn buffer_desc(size: u64) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_BUFFER, Width: size, Height: 1,
        DepthOrArraySize: 1, MipLevels: 1, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR, ..Default::default() }
}

impl Prepared {
    /// Allocate and stage latent texels and inference parameters. Padding is
    /// only in the upload footprint; the NTC contents remain unchanged.
    pub(crate) fn stage(&self, device: &ID3D12Device) -> Result<ResidentUpload, String> {
        let d = D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: self.info.latent_width.into(), Height: self.info.latent_height,
            DepthOrArraySize: self.info.layers.try_into().map_err(|_| "too many latent layers")?,
            MipLevels: self.info.latent_mips.try_into().map_err(|_| "too many latent mips")?,
            Format: DXGI_FORMAT_B4G4R4A4_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default() };
        let n: u32 = self.latent.len().try_into().map_err(|_| "too many latent subresources")?;
        if n != self.info.layers.checked_mul(self.info.latent_mips).ok_or("latent count overflow")? {
            return Err("latent count mismatch".into());
        }
        let mut footprints = vec![D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(); n as usize];
        let mut rows = vec![0u32; n as usize];
        let mut row_sizes = vec![0u64; n as usize];
        let mut texture_bytes = 0u64;
        unsafe { device.GetCopyableFootprints(&d, 0, n, 0, Some(footprints.as_mut_ptr()),
            Some(rows.as_mut_ptr()), Some(row_sizes.as_mut_ptr()), Some(&mut texture_bytes)) };
        if texture_bytes == u64::MAX { return Err("D3D12 rejected latent footprints".into()); }
        let parameters_at = align(texture_bytes, 512).ok_or("upload size overflow")?;
        let constants_offset = align(self.weights.len() as u64, 256).ok_or("weights size overflow")?;
        let parameters_bytes = align(constants_offset.checked_add(self.constants.len() as u64).ok_or("parameters overflow")?, 256)
            .ok_or("parameters alignment overflow")?;
        let upload_bytes = parameters_at.checked_add(parameters_bytes).ok_or("upload size overflow")?;
        let parameter_desc = buffer_desc(parameters_bytes);
        let latents = committed(device, D3D12_HEAP_TYPE_DEFAULT, &d, D3D12_RESOURCE_STATE_COPY_DEST)?;
        let parameters = committed(device, D3D12_HEAP_TYPE_DEFAULT, &parameter_desc, D3D12_RESOURCE_STATE_COPY_DEST)?;
        let upload = committed(device, D3D12_HEAP_TYPE_UPLOAD, &buffer_desc(upload_bytes), D3D12_RESOURCE_STATE_GENERIC_READ)?;
        let mut ptr = std::ptr::null_mut();
        unsafe { upload.Map(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }), Some(&mut ptr)) }.map_err(|e| e.to_string())?;
        let mut copied = 0u64;
        let staged = (|| -> Result<(), String> {
            for (i, src) in self.latent.iter().enumerate() {
                let fp = footprints[i];
                let row: usize = row_sizes[i].try_into().map_err(|_| "row too large")?;
                if src.mip != i as u32 % self.info.latent_mips || src.layer != i as u32 / self.info.latent_mips ||
                    rows[i] != src.height || row > src.row_pitch as usize || row > fp.Footprint.RowPitch as usize ||
                    fp.Footprint.Width != src.width || fp.Footprint.Height != src.height {
                    return Err("NTC latent footprint mismatch".into());
                }
                for y in 0..rows[i] as usize {
                    let source = y.checked_mul(src.row_pitch as usize).ok_or("source overflow")?;
                    let target = (fp.Offset as usize).checked_add(y * fp.Footprint.RowPitch as usize).ok_or("target overflow")?;
                    let data = src.bytes.get(source..source + row).ok_or("short latent row")?;
                    if target.checked_add(row).is_none_or(|end| end > upload_bytes as usize) { return Err("short upload buffer".into()); }
                    unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), (ptr as *mut u8).add(target), row) };
                    copied += row as u64;
                }
            }
            unsafe {
                std::ptr::copy_nonoverlapping(self.weights.as_ptr(), (ptr as *mut u8).add(parameters_at as usize), self.weights.len());
                std::ptr::copy_nonoverlapping(self.constants.as_ptr(), (ptr as *mut u8).add((parameters_at + constants_offset) as usize), self.constants.len());
            }
            Ok(())
        })();
        unsafe { upload.Unmap(0, None) };
        staged?;
        let texture_alloc = unsafe { device.GetResourceAllocationInfo(0, &[d]) }.SizeInBytes;
        let parameter_alloc = unsafe { device.GetResourceAllocationInfo(0, &[parameter_desc]) }.SizeInBytes;
        Ok(ResidentUpload { source_digest: self.source_digest, latents, parameters, upload: Some(upload), footprints, parameters_at, parameters_bytes,
            constants_offset, copied_texel_bytes: copied, copied_parameter_bytes: self.weights.len() as u64 + self.constants.len() as u64,
            allocation_bytes: texture_alloc.checked_add(parameter_alloc).ok_or("allocation size overflow")? })
    }
}

impl ResidentUpload {
    pub(crate) fn matches_prepared(&self, prepared: &Prepared) -> bool { self.source_digest == prepared.source_digest }
    /// Populate three caller-reserved slots of a shader-visible view heap and
    /// one slot of its sampler heap. The heaps and this resource must remain
    /// alive, and the slots must not be overwritten until all users retire.
    pub(crate) unsafe fn write_descriptors(&self, device: &ID3D12Device, prepared: &Prepared,
        view: [D3D12_CPU_DESCRIPTOR_HANDLE; 3], sampler_slot: D3D12_CPU_DESCRIPTOR_HANDLE) -> Result<(), String> {
        unsafe { self.write_views(device, prepared, view)?; Self::write_sampler(device, sampler_slot); }
        Ok(())
    }

    /// Populate the view slots separately, for a host heap that keeps its
    /// latent sampler in a separate shader-visible sampler heap.
    pub(crate) unsafe fn write_views(&self, device: &ID3D12Device, prepared: &Prepared,
        view: [D3D12_CPU_DESCRIPTOR_HANDLE; 3]) -> Result<(), String> {
        if prepared.weights.len() % 4 != 0 || prepared.weights.len() / 4 > u32::MAX as usize ||
            prepared.constants.len() > u32::MAX as usize || prepared.constants.is_empty() {
            return Err("invalid NTC descriptor sizes".into());
        }
        let latents = D3D12_SHADER_RESOURCE_VIEW_DESC { Format: DXGI_FORMAT_B4G4R4A4_UNORM,
            ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2DARRAY, Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Texture2DArray: D3D12_TEX2D_ARRAY_SRV {
                MipLevels: prepared.info.latent_mips, ArraySize: prepared.info.layers, ..Default::default() } } };
        let weights = D3D12_SHADER_RESOURCE_VIEW_DESC { Format: DXGI_FORMAT_R32_TYPELESS,
            ViewDimension: D3D12_SRV_DIMENSION_BUFFER, Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Buffer: D3D12_BUFFER_SRV { NumElements: (prepared.weights.len() / 4) as u32,
                Flags: D3D12_BUFFER_SRV_FLAG_RAW, ..Default::default() } } };
        let size: u32 = align(prepared.constants.len() as u64, 256).and_then(|n| n.try_into().ok())
            .ok_or("NTC constant buffer size overflow")?;
        unsafe {
            device.CreateShaderResourceView(&self.latents, Some(&latents), view[0]);
            device.CreateShaderResourceView(&self.parameters, Some(&weights), view[1]);
            device.CreateConstantBufferView(Some(&D3D12_CONSTANT_BUFFER_VIEW_DESC {
                BufferLocation: self.parameters.GetGPUVirtualAddress() + self.constants_offset, SizeInBytes: size,
            }), view[2]);
        }
        Ok(())
    }

    pub(crate) unsafe fn write_sampler(device: &ID3D12Device, slot: D3D12_CPU_DESCRIPTOR_HANDLE) {
        let sampler = D3D12_SAMPLER_DESC { Filter: D3D12_FILTER_MIN_MAG_LINEAR_MIP_POINT,
            AddressU: D3D12_TEXTURE_ADDRESS_MODE_WRAP, AddressV: D3D12_TEXTURE_ADDRESS_MODE_WRAP,
            AddressW: D3D12_TEXTURE_ADDRESS_MODE_WRAP, ComparisonFunc: D3D12_COMPARISON_FUNC_ALWAYS,
            MaxLOD: f32::MAX, ..Default::default() };
        unsafe { device.CreateSampler(&sampler, slot) };
    }

    /// Record upload and state transitions; keep `self` alive until GPU completion.
    pub(crate) unsafe fn record(&self, list: &ID3D12GraphicsCommandList) {
        let upload = self.upload.as_ref().expect("NTC staging already released");
        for (sub, footprint) in self.footprints.iter().enumerate() {
            let dst = D3D12_TEXTURE_COPY_LOCATION { pResource: unsafe { std::mem::transmute_copy(&self.latents) },
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: sub as u32 } };
            let src = D3D12_TEXTURE_COPY_LOCATION { pResource: unsafe { std::mem::transmute_copy(upload) },
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: *footprint } };
            unsafe { list.CopyTextureRegion(&dst, 0, 0, 0, &src, None) };
        }
        unsafe { list.CopyBufferRegion(&self.parameters, 0, upload, self.parameters_at, self.parameters_bytes) };
        let read = D3D12_RESOURCE_STATES(D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE.0 | D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE.0);
        unsafe { list.ResourceBarrier(&[crate::host::transition(&self.latents, D3D12_RESOURCE_STATE_COPY_DEST, read),
            crate::host::transition(&self.parameters, D3D12_RESOURCE_STATE_COPY_DEST, read)]) };
    }
}

/// One GPU NTC-to-BC1 pass. It is initialized by the resident worker, so
/// a streaming completion never compiles a pipeline or waits for it.
struct TranscodePass { root: ID3D12RootSignature, pipeline: ID3D12PipelineState }

fn transcode_pass() -> Option<&'static TranscodePass> {
    static PASS: OnceLock<Option<TranscodePass>> = OnceLock::new();
    PASS.get_or_init(|| {
        let make = || -> Result<TranscodePass, String> {
            let host = crate::host::host().ok_or("host device unavailable")?;
            let path = std::env::var_os("VODKA_NTC_TRANSCODE_DXIL").ok_or("NTC transcode shader not configured")?;
            let dxil = std::fs::read(path).map_err(|e| e.to_string())?;
            if dxil.is_empty() || dxil.len() > 8 * 1024 * 1024 { return Err("invalid NTC transcode shader".into()); }
            create_transcode_pass(&host.device, &dxil)

        };
        match make() {
            Ok(pass) => Some(pass),
            Err(error) => { tracing::warn!(%error, "NTC-to-BC1 GPU pass unavailable; keeping native upload"); None }
        }
    }).as_ref()
}

fn create_transcode_pass(device: &ID3D12Device, dxil: &[u8]) -> Result<TranscodePass, String> {
    let ranges = [
        D3D12_DESCRIPTOR_RANGE { RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV, NumDescriptors: 2,
            BaseShaderRegister: 0, OffsetInDescriptorsFromTableStart: 0, ..Default::default() },
        D3D12_DESCRIPTOR_RANGE { RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_CBV, NumDescriptors: 1,
            BaseShaderRegister: 0, OffsetInDescriptorsFromTableStart: 2, ..Default::default() },
        D3D12_DESCRIPTOR_RANGE { RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_UAV, NumDescriptors: 1,
            BaseShaderRegister: 0, OffsetInDescriptorsFromTableStart: 3, ..Default::default() },
    ];
    let sampler_range = D3D12_DESCRIPTOR_RANGE { RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SAMPLER,
        NumDescriptors: 1, BaseShaderRegister: 0, OffsetInDescriptorsFromTableStart: 0, ..Default::default() };
    let params = [
        D3D12_ROOT_PARAMETER { ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
            Anonymous: D3D12_ROOT_PARAMETER_0 { DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                NumDescriptorRanges: ranges.len() as u32, pDescriptorRanges: ranges.as_ptr() } },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL },
        D3D12_ROOT_PARAMETER { ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
            Anonymous: D3D12_ROOT_PARAMETER_0 { DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                NumDescriptorRanges: 1, pDescriptorRanges: &sampler_range } },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL },
        D3D12_ROOT_PARAMETER { ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
            Anonymous: D3D12_ROOT_PARAMETER_0 { Constants: D3D12_ROOT_CONSTANTS {
                ShaderRegister: 1, RegisterSpace: 0, Num32BitValues: 5 } },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL },
    ];
    let desc = D3D12_ROOT_SIGNATURE_DESC { NumParameters: params.len() as u32,
        pParameters: params.as_ptr(), ..Default::default() };
    unsafe {
        let mut blob = None;
        D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)
            .map_err(|e| e.to_string())?;
        let blob: windows::Win32::Graphics::Direct3D::ID3DBlob = blob.ok_or("no transcode root")?;
        let root: ID3D12RootSignature = device.CreateRootSignature(0,
            std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize()))
            .map_err(|e| e.to_string())?;
        let pipeline: ID3D12PipelineState = device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::transmute_copy(&root),
            CS: D3D12_SHADER_BYTECODE { pShaderBytecode: dxil.as_ptr().cast(), BytecodeLength: dxil.len() },
            ..Default::default()
        }).map_err(|e| e.to_string())?;
        Ok(TranscodePass { root, pipeline })
    }
}

// Sample NVML on a background thread. Streaming checks an atomic snapshot;
// stale, unavailable, or ambiguous multi-GPU readings keep the native path.
static GPU_HEADROOM: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
fn gpu_threshold() -> u32 {
    static THRESHOLD: OnceLock<u32> = OnceLock::new();
    *THRESHOLD.get_or_init(|| std::env::var("VODKA_NTC_GPU_THRESHOLD").ok()
        .and_then(|v| v.parse::<u32>().ok()).unwrap_or(75).clamp(1, 100))
}
fn unix_seconds() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}
fn start_gpu_monitor() {
    static START: OnceLock<()> = OnceLock::new();
    START.get_or_init(|| {
        let _ = std::thread::Builder::new().name("ntc-gpu-headroom".into()).spawn(|| unsafe {
            use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
            type Init = unsafe extern "C" fn() -> i32;
            type Count = unsafe extern "C" fn(*mut u32) -> i32;
            type Device = unsafe extern "C" fn(u32, *mut *mut std::ffi::c_void) -> i32;
            #[repr(C)] struct Util { gpu: u32, memory: u32 }
            type Usage = unsafe extern "C" fn(*mut std::ffi::c_void, *mut Util) -> i32;
            let name: Vec<u16> = "nvml.dll".encode_utf16().chain(Some(0)).collect();
            let module = LoadLibraryW(name.as_ptr());
            if module.is_null() { tracing::warn!("NVML unavailable; NTC mip transcode remains on the native path"); return; }
            let (Some(init), Some(count), Some(device), Some(usage)) = (
                GetProcAddress(module, c"nvmlInit_v2".as_ptr().cast()),
                GetProcAddress(module, c"nvmlDeviceGetCount_v2".as_ptr().cast()),
                GetProcAddress(module, c"nvmlDeviceGetHandleByIndex_v2".as_ptr().cast()),
                GetProcAddress(module, c"nvmlDeviceGetUtilizationRates".as_ptr().cast()),
            ) else { tracing::warn!("NVML entry points unavailable; NTC mip transcode remains native"); return };
            let init: Init = std::mem::transmute(init);
            let count: Count = std::mem::transmute(count);
            let device: Device = std::mem::transmute(device);
            let usage: Usage = std::mem::transmute(usage);
            let mut n = 0;
            if init() != 0 || count(&mut n) != 0 || n == 0 { return; }
            let configured = std::env::var("VODKA_NTC_GPU_INDEX").ok().and_then(|s| s.parse::<u32>().ok());
            if n > 1 && configured.is_none() {
                tracing::warn!("multiple NVIDIA GPUs; set VODKA_NTC_GPU_INDEX to enable headroom-gated mip transcode");
                return;
            }
            let mut gpu = std::ptr::null_mut();
            if device(configured.unwrap_or(0), &mut gpu) != 0 { return; }
            let mut was_free = false;
            loop {
                let mut sample = Util { gpu: 100, memory: 100 };
                let free = if usage(gpu, &mut sample) == 0 {
                    GPU_HEADROOM.store((unix_seconds() << 8) | u64::from(sample.gpu.min(100)),
                        std::sync::atomic::Ordering::Release);
                    sample.gpu < gpu_threshold()
                } else {
                    GPU_HEADROOM.store(0, std::sync::atomic::Ordering::Release);
                    false
                };
                if free && !was_free { invalidate_bindings(); }
                let wake = DEFERRED_WAKE.load(std::sync::atomic::Ordering::Acquire);
                if free && wake != 0 && unix_seconds() >= wake &&
                    DEFERRED_WAKE.compare_exchange(wake, 0, std::sync::atomic::Ordering::AcqRel,
                        std::sync::atomic::Ordering::Relaxed).is_ok() {
                    invalidate_bindings();
                }
                was_free = free;
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        });
    });
}
fn gpu_has_headroom() -> bool {
    let value = GPU_HEADROOM.load(std::sync::atomic::Ordering::Acquire);
    let when = value >> 8;
    when != 0 && unix_seconds().saturating_sub(when) <= 2 && (value & 255) < u64::from(gpu_threshold())
}

static TRANSCODE_BYTES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static TRANSCODE_JOBS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
struct TranscodeBudget(u64);
impl TranscodeBudget {
    fn reserve(bytes: u64) -> Option<Self> {
        use std::sync::atomic::Ordering::AcqRel;
        TRANSCODE_JOBS.fetch_update(AcqRel, std::sync::atomic::Ordering::Relaxed,
            |count| (count < 8).then_some(count + 1)).ok()?;
        if TRANSCODE_BYTES.fetch_update(AcqRel, std::sync::atomic::Ordering::Relaxed,
            |used| used.checked_add(bytes).filter(|&sum| sum <= 128 * 1024 * 1024)).is_err() {
            TRANSCODE_JOBS.fetch_sub(1, AcqRel);
            return None;
        }
        Some(Self(bytes))
    }
}
impl Drop for TranscodeBudget {
    fn drop(&mut self) {
        use std::sync::atomic::Ordering::AcqRel;
        TRANSCODE_BYTES.fetch_sub(self.0, AcqRel);
        TRANSCODE_JOBS.fetch_sub(1, AcqRel);
    }
}

/// Private one-use output and descriptors, retired only after its GPU list.
pub(crate) struct Transcode {
    pub(crate) output: ID3D12Resource,
    pub(crate) footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
    views: ID3D12DescriptorHeap,
    samplers: ID3D12DescriptorHeap,
    resident: Arc<Resident>,
    budget: TranscodeBudget,
    params: [u32; 5],
}

impl Transcode {
    fn prepare(resident: Arc<Resident>, first_game_mip: u32, game_mip: u32,
        width: u32, height: u32, footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT) -> Option<Arc<Self>> {
        let _ = transcode_pass()?;
        let host = crate::host::host()?;
        Self::prepare_with_device(&host.device, resident, first_game_mip, game_mip, width, height, footprint)
    }

    fn prepare_with_device(device: &ID3D12Device, resident: Arc<Resident>, first_game_mip: u32, game_mip: u32,
        width: u32, height: u32, footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT) -> Option<Arc<Self>> {
        let relative = game_mip.checked_sub(first_game_mip)?;
        let format = match footprint.Footprint.Format.0 {
            70..=72 => 1, 73..=75 => 2, 76..=78 => 3,
            79 | 80 => 4, 82 | 83 => 5, 97..=99 => 7,
            _ => return None,
        };
        let block_bytes = if format == 1 || format == 4 { 8 } else { 16 };
        if relative >= resident.prepared.info.color_mips || width == 0 || height == 0 ||
            footprint.Footprint.Depth != 1 || footprint.Footprint.Width != width || footprint.Footprint.Height != height ||
            footprint.Footprint.RowPitch < width.div_ceil(4).checked_mul(block_bytes)? { return None; }
        let bytes = u64::from(footprint.Footprint.RowPitch).checked_mul(u64::from(height.div_ceil(4)))?;
        if bytes == 0 || bytes > 128 * 1024 * 1024 || bytes % 4 != 0 { return None; }
        let budget = TranscodeBudget::reserve(bytes)?;
        let mut desc = buffer_desc(bytes);
        desc.Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
        let output = committed(device, D3D12_HEAP_TYPE_DEFAULT, &desc, D3D12_RESOURCE_STATE_UNORDERED_ACCESS).ok()?;
        unsafe {
            let views: ID3D12DescriptorHeap = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: 4,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE, ..Default::default() }).ok()?;
            let samplers: ID3D12DescriptorHeap = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER, NumDescriptors: 1,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE, ..Default::default() }).ok()?;
            let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
            let base = views.GetCPUDescriptorHandleForHeapStart().ptr;
            let cpu = |i| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: base + i * step };
            resident.upload.write_descriptors(device, &resident.prepared,
                [cpu(0), cpu(1), cpu(2)], samplers.GetCPUDescriptorHandleForHeapStart()).ok()?;
            let uav = D3D12_UNORDERED_ACCESS_VIEW_DESC { Format: DXGI_FORMAT_R32_TYPELESS,
                ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Buffer: D3D12_BUFFER_UAV {
                    NumElements: (bytes / 4).try_into().ok()?, Flags: D3D12_BUFFER_UAV_FLAG_RAW,
                    ..Default::default() } } };
            device.CreateUnorderedAccessView(&output, None::<&ID3D12Resource>, Some(&uav), cpu(3));
            let mut footprint = footprint;
            footprint.Offset = 0;
            Some(Arc::new(Self { output, footprint, views, samplers, resident, budget,
                params: [relative, width, height, footprint.Footprint.RowPitch, format] }))
        }
    }

    /// The caller keeps this object alive through execution and copies its
    /// buffer only after this method's UAV-to-copy transition.
    pub(crate) unsafe fn record(&self, list: &ID3D12GraphicsCommandList) {
        let pass = transcode_pass().expect("prepared NTC transcode pass");
        unsafe { self.record_with(list, pass); }
    }

    unsafe fn record_with(&self, list: &ID3D12GraphicsCommandList, pass: &TranscodePass) {
        unsafe {
            list.SetDescriptorHeaps(&[Some(self.views.clone()), Some(self.samplers.clone())]);
            list.SetComputeRootSignature(&pass.root);
            list.SetPipelineState(&pass.pipeline);
            list.SetComputeRootDescriptorTable(0, self.views.GetGPUDescriptorHandleForHeapStart());
            list.SetComputeRootDescriptorTable(1, self.samplers.GetGPUDescriptorHandleForHeapStart());
            list.SetComputeRoot32BitConstants(2, 5, self.params.as_ptr().cast(), 0);
            list.Dispatch(self.params[1].div_ceil(4).div_ceil(8), self.params[2].div_ceil(4).div_ceil(8), 1);
            list.ResourceBarrier(&[crate::host::transition(&self.output, D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_COPY_SOURCE)]);
        }
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
struct TranscodeKey {
    digest: [u8; 32], first: u32, mip: u32, width: u32, height: u32, pitch: u32, format: i32,
}
struct TranscodeJob {
    key: TranscodeKey, resident: Arc<Resident>,
    footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
}
enum TranscodeState { Queued, Ready { prepared: Arc<Transcode>, at: std::time::Instant } }
struct TranscodePool {
    entries: Arc<Mutex<std::collections::HashMap<TranscodeKey, TranscodeState>>>,
    sender: std::sync::mpsc::SyncSender<TranscodeJob>,
}

fn transcode_pool() -> Option<&'static TranscodePool> {
    static POOL: OnceLock<Option<TranscodePool>> = OnceLock::new();
    POOL.get_or_init(|| {
        let entries = Arc::new(Mutex::new(std::collections::HashMap::new()));
        let target = entries.clone();
        let (sender, receiver) = std::sync::mpsc::sync_channel::<TranscodeJob>(8);
        std::thread::Builder::new().name("ntc-mip-prepare".into()).spawn(move || {
            loop {
                match receiver.recv_timeout(std::time::Duration::from_secs(5)) {
                    Ok(job) => {
                        let ready = Transcode::prepare(job.resident, job.key.first, job.key.mip,
                            job.key.width, job.key.height, job.footprint);
                        let mut entries = target.lock().unwrap_or_else(|e| e.into_inner());
                        if matches!(entries.get(&job.key), Some(TranscodeState::Queued)) {
                            if let Some(prepared) = ready {
                                entries.insert(job.key, TranscodeState::Ready { prepared, at: std::time::Instant::now() });
                            } else { entries.remove(&job.key); }
                        }
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        let mut entries = target.lock().unwrap_or_else(|e| e.into_inner());
                        entries.retain(|_, value| match value {
                            TranscodeState::Queued => true,
                            TranscodeState::Ready { at, .. } => at.elapsed() < std::time::Duration::from_secs(30),
                        });
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        }).ok()?;
        Some(TranscodePool { entries, sender })
    }).as_ref()
}

fn request_transcode(resident: Arc<Resident>, mip: u32,
    width: u32, height: u32, footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT, take_ready: bool) -> Option<Arc<Transcode>> {
    let pool = transcode_pool()?;
    let key = TranscodeKey { digest: resident.digest, first: resident.first_game_mip, mip, width, height,
        pitch: footprint.Footprint.RowPitch, format: footprint.Footprint.Format.0 };
    let mut entries = pool.entries.try_lock().ok()?;
    if matches!(entries.get(&key), Some(TranscodeState::Ready { .. })) {
        if !take_ready { return None; }
        return match entries.remove(&key) { Some(TranscodeState::Ready { prepared, .. }) => Some(prepared), _ => None };
    }
    if entries.contains_key(&key) { return None; }
    if entries.len() >= 8 {
        let victim = entries.iter().find_map(|(key, value)| matches!(value, TranscodeState::Ready { .. }).then_some(*key));
        if let Some(victim) = victim { entries.remove(&victim); }
        if entries.len() >= 8 { return None; }
    }
    entries.insert(key, TranscodeState::Queued);
    if pool.sender.try_send(TranscodeJob { key, resident, footprint }).is_err() { entries.remove(&key); }
    None
}

/// A chain is made resident on a worker and published only after the upload
/// list completes. A draw may clone this without waiting on the worker.
pub(crate) struct Resident {
    pub(crate) prepared: Prepared,
    pub(crate) upload: ResidentUpload,
    digest: [u8; 32],
    first_game_mip: u32,
    created: std::time::Instant,
}

/// Request one fallback mip from a pinned resident chain without holding a
/// second copy of the compressed payload in system memory.
pub(crate) fn prepare_restoration_mip(resident: Arc<Resident>, mip: u32, width: u32, height: u32,
    footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT) -> Option<Arc<Transcode>> {
    request_transcode(resident, mip, width, height, footprint, true)
}

enum ResidentState { Queued, Failed, Deferred(std::time::Instant), Ready(Arc<Resident>) }

fn schedule_deferred(until: std::time::Instant) {
    let seconds = until.saturating_duration_since(std::time::Instant::now()).as_secs().saturating_add(1);
    let wake = unix_seconds().saturating_add(seconds);
    let _ = DEFERRED_WAKE.fetch_update(std::sync::atomic::Ordering::AcqRel,
        std::sync::atomic::Ordering::Relaxed, |current| Some(if current == 0 { wake } else { current.min(wake) }));
}
fn defer_resident() -> ResidentState {
    defer_resident_for(std::time::Duration::from_secs(15))
}
fn defer_resident_for(delay: std::time::Duration) -> ResidentState {
    let until = std::time::Instant::now() + delay;
    schedule_deferred(until);
    ResidentState::Deferred(until)
}
#[derive(Default)]
struct ResidentCache {
    entries: std::collections::HashMap<blake3::Hash, ResidentState>,
    bytes: u64,
}
struct ResidentJob { chain: VerifiedChain, identity: crate::mips::NtcIdentity, native_allocation: Option<u64> }
struct ResidentWorker {
    cache: Arc<Mutex<ResidentCache>>,
    sender: std::sync::mpsc::SyncSender<ResidentJob>,
}

/// Use a private queue so waiting for an experimental upload does not take
/// Vodka's submission lock or wait for unrelated game lists.
fn upload_and_wait(device: &ID3D12Device, upload: &ResidentUpload) -> Result<(), String> {
    use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject, INFINITE};
    unsafe {
        let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
            Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default()
        }).map_err(|e| e.to_string())?;
        let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).map_err(|e| e.to_string())?;
        let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).map_err(|e| e.to_string())?;
        upload.record(&list);
        list.Close().map_err(|e| e.to_string())?;
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).map_err(|e| e.to_string())?;
        let event = CreateEventW(None, false, false, None).map_err(|e| e.to_string())?;
        let result = (|| {
            // Register the event before submitting any GPU work: a failure
            // here must not leave an untracked upload in flight.
            fence.SetEventOnCompletion(1, event).map_err(|e| e.to_string())?;
            queue.ExecuteCommandLists(&[Some(list.cast().map_err(|e: windows::core::Error| e.to_string())?)]);
            queue.Signal(&fence, 1).map_err(|e| e.to_string())?;
            if WaitForSingleObject(event, INFINITE) != WAIT_OBJECT_0 { return Err("NTC upload fence wait failed".to_owned()); }
            device.GetDeviceRemovedReason().map_err(|e| e.to_string())?;
            Ok(())
        })();
        let _ = CloseHandle(event);
        result
    }
}

fn resident_worker() -> Option<&'static ResidentWorker> {
    static WORKER: OnceLock<Option<ResidentWorker>> = OnceLock::new();
    WORKER.get_or_init(|| {
        // Until shader insertion is connected, staging is a separate explicit
        // experiment: duplicating native textures otherwise only costs VRAM.
        if std::env::var("VODKA_NTC_STAGE_RESIDENT").as_deref() != Ok("1") ||
            std::env::var("VODKA_NTC_RESIDENT").as_deref() != Ok("1") { return None; }
        let dll = std::path::PathBuf::from(std::env::var_os("VODKA_NTC_DLL")?);
        start_gpu_monitor();
        let cache = Arc::new(Mutex::new(ResidentCache::default()));
        let shared = cache.clone();
        let retired = cache.clone();
        std::thread::Builder::new().name("vodka-ntc-retire".into()).spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_secs(5));
            let mut cache = retired.lock().unwrap_or_else(|e| e.into_inner());
            let expired: Vec<_> = cache.entries.iter().filter_map(|(key, state)| match state {
                ResidentState::Ready(resident) if resident.created.elapsed() >= std::time::Duration::from_secs(20)
                    && Arc::strong_count(resident) == 1 => Some(*key),
                _ => None,
            }).collect();
            for key in expired {
                if let Some(ResidentState::Ready(old)) = cache.entries.remove(&key) {
                    cache.bytes = cache.bytes.saturating_sub(old.upload.allocation_bytes);
                    RESIDENT_CACHE_BYTES.store(cache.bytes, std::sync::atomic::Ordering::Relaxed);
                    RESIDENT_COUNT.fetch_sub(1, std::sync::atomic::Ordering::Release);
                    cache.entries.insert(key, defer_resident_for(std::time::Duration::from_secs(300)));
                    invalidate_bindings();
                }
            }
        }).ok()?;
        let (sender, receiver) = std::sync::mpsc::sync_channel::<ResidentJob>(8);
        std::thread::Builder::new().name("vodka-ntc-upload".into()).spawn(move || {
            for job in receiver {
                // Queueing is cheap and happens as soon as the streamed
                // mips match. GPU allocations and uploads still wait on the
                // worker until the game leaves enough headroom.
                while !gpu_has_headroom() {
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
                let result = (|| -> Result<Resident, String> {
                    let host = crate::host::host().ok_or("host device unavailable")?;
                    let mut prepared = Prepared::load(&host.device, &dll, &job.chain.bytes)?;
                    let range = job.identity.held_first..job.identity.full_mips;
                    if !prepared.matches_chain(&job.chain, &job.identity, range) {
                        return Err("NTC mip chain no longer matches the requested texture".into());
                    }
                    let native = job.native_allocation.ok_or("NTC native allocation unavailable")?;
                    let predicted = prepared.resident_allocation_bytes(&host.device)?;
                    if !worthwhile_vram_replacement(Some(native), predicted, minimum_vram_savings()) {
                        return Err("NTC replacement would not save enough VRAM".into());
                    }
                    if predicted > 128 * 1024 * 1024 { return Err("NTC texture exceeds resident budget".into()); }
                    if crate::cardmem::figures().is_none_or(|f| f.budget == 0 || f.used.saturating_add(predicted) > f.target()) {
                        return Err("NTC handoff lacks VRAM headroom".into());
                    }
                    let mut upload = prepared.stage(&host.device)?;
                    if !worthwhile_vram_replacement(job.native_allocation, upload.allocation_bytes, minimum_vram_savings()) {
                        return Err("NTC replacement would not save enough VRAM".into());
                    }
                    // Each texture owns committed resources today; reject
                    // payloads that alone would exceed the cache budget.
                    if upload.allocation_bytes > 128 * 1024 * 1024 { return Err("NTC texture exceeds resident budget".into()); }
                    {
                        let mut cache = shared.lock().unwrap_or_else(|e| e.into_inner());
                        while cache.bytes.saturating_add(upload.allocation_bytes) > 128 * 1024 * 1024 {
                            let victim = cache.entries.iter().find_map(|(key, state)| match state {
                                ResidentState::Ready(old) if Arc::strong_count(old) == 1 => Some(*key),
                                _ => None,
                            });
                            let Some(victim) = victim else { return Err("NTC resident budget pinned".into()) };
                            if let Some(ResidentState::Ready(old)) = cache.entries.remove(&victim) {
                                cache.bytes = cache.bytes.saturating_sub(old.upload.allocation_bytes);
                                RESIDENT_CACHE_BYTES.store(cache.bytes, std::sync::atomic::Ordering::Relaxed);
                                RESIDENT_COUNT.fetch_sub(1, std::sync::atomic::Ordering::Release);
                                invalidate_bindings();
                            }
                        }
                    }
                    upload_and_wait(&host.device, &upload)?;
                    // This transfer occurred even if the cache cannot keep
                    // the resulting allocation after its budget check.
                    NTC_STAGED_BYTES.fetch_add(upload.copied_texel_bytes + upload.copied_parameter_bytes,
                        std::sync::atomic::Ordering::Relaxed);
                    // The fence waits for the upload; no GPU command can read
                    // staging after this point. Keep only descriptor metadata.
                    upload.upload = None;
                    if transcode_pass().is_some() { start_gpu_monitor(); let _ = transcode_pool(); }
                    prepared.latent.clear();
                    Ok(Resident { prepared, upload, digest: *job.chain.digest.as_bytes(), first_game_mip: job.chain.first_game_mip,
                        created: std::time::Instant::now() })
                })();
                let mut cache = shared.lock().unwrap_or_else(|e| e.into_inner());
                let state = match result {
                    Ok(resident) if cache.bytes + resident.upload.allocation_bytes <= 128 * 1024 * 1024 => {
                        cache.bytes += resident.upload.allocation_bytes;
                        RESIDENT_CACHE_BYTES.store(cache.bytes, std::sync::atomic::Ordering::Relaxed);
                        let native_bc1_bytes: u64 = (job.identity.held_first..job.identity.full_mips).map(|level| {
                            let width = job.identity.width.checked_shr(level).unwrap_or(0).max(1);
                            let height = job.identity.height.checked_shr(level).unwrap_or(0).max(1);
                            u64::from(width.div_ceil(4)) * u64::from(height.div_ceil(4)) * if matches!(job.identity.format, 1 | 4) { 8 } else { 16 }
                        }).sum();
                        let potential_replacement_savings = job.native_allocation.map(|native|
                            i128::from(native) - i128::from(resident.upload.allocation_bytes));
                        tracing::info!(latent = resident.upload.copied_texel_bytes,
                            parameters = resident.upload.copied_parameter_bytes,
                            ntc_allocation = resident.upload.allocation_bytes, native_bc1_bytes,
                            native_allocation = ?job.native_allocation,
                            potential_replacement_savings = ?potential_replacement_savings,
                            actual_extra_allocation = resident.upload.allocation_bytes,
                            native_bc1_still_resident = true,
                            "NTC resident upload completed; native texture remains allocated");
                        ResidentState::Ready(Arc::new(resident))
                    }
                    // A pinned resident can become evictable later. Capacity
                    // pressure is not a permanent failure of this texture.
                    Ok(_) => defer_resident(),
                    Err(error) if matches!(error.as_str(), "NTC resident budget pinned" | "NTC native allocation unavailable" | "NTC replacement would not save enough VRAM" | "NTC handoff lacks VRAM headroom") => defer_resident(),
                    Err(error) => { tracing::warn!(%error, "NTC resident upload failed; using native texture"); ResidentState::Failed }
                };
                let became_ready = matches!(&state, ResidentState::Ready(_));
                cache.entries.insert(job.chain.digest, state);
                if became_ready { RESIDENT_COUNT.fetch_add(1, std::sync::atomic::Ordering::Release); }
                drop(cache);
                if became_ready { RESIDENT_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Release); }
            }
        }).ok()?;
        Some(ResidentWorker { cache, sender })
    }).as_ref()
}

/// Non-blocking lookup/queue. Missing, busy, full, or failed entries leave
/// the caller on its native texture. No title pointer crosses threads.
pub(crate) fn request_resident(view: &crate::descriptor::View) -> Option<Arc<Resident>> {
    if let Some(resident) = crate::mips::ntc_proxy_resident(view) { return Some(resident); }
    let identity = crate::mips::ntc_identity(view)?;
    let chain = ready_chain(&identity, identity.held_first..identity.full_mips)?;
    let native_allocation = crate::mips::ntc_native_allocation(view);
    enqueue_chain(identity, chain, native_allocation)
}

fn enqueue_verified(identity: crate::mips::NtcIdentity, native_allocation: Option<u64>) {
    if let Some(chain) = ready_chain(&identity, identity.held_first..identity.full_mips) {
        let _ = enqueue_chain(identity, chain, native_allocation);
    }
}

fn enqueue_chain(identity: crate::mips::NtcIdentity, chain: VerifiedChain, native_allocation: Option<u64>) -> Option<Arc<Resident>> {
    let worker = resident_worker()?;
    let mut cache = worker.cache.try_lock().ok()?;
    if let Some(state) = cache.entries.get(&chain.digest) {
        match state {
            ResidentState::Ready(resident) => return Some(resident.clone()),
            ResidentState::Deferred(until) if std::time::Instant::now() >= *until => {},
            ResidentState::Deferred(until) => { schedule_deferred(*until); return None; },
            _ => return None,
        }
    }
    cache.entries.remove(&chain.digest);
    if cache.entries.len() >= 128 {
        let victim = cache.entries.iter().find_map(|(key, state)| match state {
            ResidentState::Failed | ResidentState::Deferred(_) => Some(*key),
            ResidentState::Ready(old) if Arc::strong_count(old) == 1 => Some(*key),
            _ => None,
        });
        if let Some(victim) = victim {
            if let Some(ResidentState::Ready(old)) = cache.entries.remove(&victim) {
                cache.bytes = cache.bytes.saturating_sub(old.upload.allocation_bytes);
                RESIDENT_CACHE_BYTES.store(cache.bytes, std::sync::atomic::Ordering::Relaxed);
                RESIDENT_COUNT.fetch_sub(1, std::sync::atomic::Ordering::Release);
                invalidate_bindings();
            }
        }
        if cache.entries.len() >= 128 { return None; }
    }
    let digest = chain.digest;
    cache.entries.insert(digest, ResidentState::Queued);
    if worker.sender.try_send(ResidentJob { chain, identity, native_allocation }).is_err() { cache.entries.remove(&digest); }
    None
}

/// Avoid hashing unrelated streaming data when there is no resident indexed
/// chain for this asset and mip.
pub(crate) fn can_transcode(identity: &crate::mips::NtcIdentity, mip: u32) -> bool {
    if !has_resident() || !gpu_has_headroom() { return false; }
    let Some(build) = GAME_BUILD.get() else { return false };
    let Some(catalog) = CATALOG.get().and_then(|c| c.try_lock().ok()) else { return false };
    let digests: Vec<_> = catalog.candidates_for(identity).filter_map(|candidate| {
        if candidate.index.raw_hashes.is_some() &&
            candidate.index.matches_identity(build, identity, identity.held_first..identity.full_mips) &&
            mip.checked_sub(candidate.index.first).is_some_and(|n| (n as usize) < candidate.index.mip_crc.len()) {
            candidate.payload.as_ref().map(|(_, digest)| *digest)
        } else { None }
    }).collect();
    drop(catalog);
    if digests.is_empty() { return false; }
    let Some(worker) = resident_worker() else { return false };
    let Ok(cache) = worker.cache.try_lock() else { return false };
    digests.iter().any(|digest| matches!(cache.entries.get(digest), Some(ResidentState::Ready(_))))
}

/// Use only an already resident chain whose fingerprint matches this exact
/// landed tiled mip. Misses do no waiting and keep the original upload.
pub(crate) fn transcode_for_raw(identity: &crate::mips::NtcIdentity, mip: u32, fingerprint: &[u8; 32],
    footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT) -> Option<Arc<Transcode>> {
    if !has_resident() { return None; }
    let build = GAME_BUILD.get()?;
    let chains = CATALOG.get()?.try_lock().ok()?.matching_raw(build, identity, mip, fingerprint);
    let worker = resident_worker()?;
    let (chain, resident) = {
        let cache = worker.cache.try_lock().ok()?;
        chains.into_iter().find_map(|chain| match cache.entries.get(&chain.digest) {
            Some(ResidentState::Ready(resident)) => Some((chain, resident.clone())),
            _ => None,
        })?
    };
    if !resident.prepared.matches_chain(&chain, identity, mip..mip.checked_add(1)?) { return None; }
    let width = identity.width.checked_shr(mip).unwrap_or(0).max(1);
    let height = identity.height.checked_shr(mip).unwrap_or(0).max(1);
    request_transcode(resident, mip, width, height, footprint, true)
}

/// Standalone sampling dispatch, used to validate the same resident data that
/// a game-shader integration must bind. The output is one float4 in a UAV.
struct SamplerPass {
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
    views: ID3D12DescriptorHeap,
    output: ID3D12Resource,
}
impl SamplerPass {
    fn new(device: &ID3D12Device, resident: &ResidentUpload, prepared: &Prepared, shader: &[u8]) -> Result<Self, String> {
        let ranges = [
            D3D12_DESCRIPTOR_RANGE { RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV, NumDescriptors: 2, BaseShaderRegister: 0,
                RegisterSpace: 0, OffsetInDescriptorsFromTableStart: 0 },
            D3D12_DESCRIPTOR_RANGE { RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_UAV, NumDescriptors: 1, BaseShaderRegister: 0,
                RegisterSpace: 0, OffsetInDescriptorsFromTableStart: 2 },
        ];
        let params = [
            D3D12_ROOT_PARAMETER { ParameterType: D3D12_ROOT_PARAMETER_TYPE_CBV,
                Anonymous: D3D12_ROOT_PARAMETER_0 { Descriptor: D3D12_ROOT_DESCRIPTOR { ShaderRegister: 0, RegisterSpace: 0 } },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL },
            D3D12_ROOT_PARAMETER { ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                Anonymous: D3D12_ROOT_PARAMETER_0 { Constants: D3D12_ROOT_CONSTANTS { ShaderRegister: 1, RegisterSpace: 0, Num32BitValues: 7 } },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL },
            D3D12_ROOT_PARAMETER { ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 { DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE { NumDescriptorRanges: 2, pDescriptorRanges: ranges.as_ptr() } },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL },
        ];
        let sampler = D3D12_STATIC_SAMPLER_DESC { Filter: D3D12_FILTER_MIN_MAG_LINEAR_MIP_POINT,
            AddressU: D3D12_TEXTURE_ADDRESS_MODE_WRAP, AddressV: D3D12_TEXTURE_ADDRESS_MODE_WRAP,
            AddressW: D3D12_TEXTURE_ADDRESS_MODE_WRAP, ShaderRegister: 0, MaxLOD: f32::MAX,
            ComparisonFunc: D3D12_COMPARISON_FUNC_ALWAYS, ..Default::default() };
        let root_desc = D3D12_ROOT_SIGNATURE_DESC { NumParameters: 3, pParameters: params.as_ptr(),
            NumStaticSamplers: 1, pStaticSamplers: &sampler, Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE };
        let mut output_desc = buffer_desc(16);
        output_desc.Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
        let output = committed(device, D3D12_HEAP_TYPE_DEFAULT, &output_desc, D3D12_RESOURCE_STATE_UNORDERED_ACCESS)?;
        unsafe {
            let mut blob = None;
            D3D12SerializeRootSignature(&root_desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None).map_err(|e| format!("serialize NTC root: {e}"))?;
            let blob: windows::Win32::Graphics::Direct3D::ID3DBlob = blob.ok_or("no root signature")?;
            let root: ID3D12RootSignature = device.CreateRootSignature(0,
                std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize())).map_err(|e| format!("create NTC root: {e}"))?;
            let pipeline: ID3D12PipelineState = device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root), CS: D3D12_SHADER_BYTECODE { pShaderBytecode: shader.as_ptr().cast(), BytecodeLength: shader.len() },
                ..Default::default() }).map_err(|e| format!("create NTC pipeline: {e}"))?;
            let views: ID3D12DescriptorHeap = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: 3,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE, ..Default::default() }).map_err(|e| e.to_string())?;
            let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
            let base = views.GetCPUDescriptorHandleForHeapStart().ptr;
            let cpu = |i| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: base + i * step };
            let latents = D3D12_SHADER_RESOURCE_VIEW_DESC { Format: DXGI_FORMAT_B4G4R4A4_UNORM,
                ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2DARRAY, Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Texture2DArray: D3D12_TEX2D_ARRAY_SRV {
                    MipLevels: prepared.info.latent_mips, ArraySize: prepared.info.layers, ..Default::default() } } };
            device.CreateShaderResourceView(&resident.latents, Some(&latents), cpu(0));
            let weights = D3D12_SHADER_RESOURCE_VIEW_DESC { Format: DXGI_FORMAT_R32_TYPELESS,
                ViewDimension: D3D12_SRV_DIMENSION_BUFFER, Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Buffer: D3D12_BUFFER_SRV { NumElements: (prepared.weights.len() / 4) as u32,
                    Flags: D3D12_BUFFER_SRV_FLAG_RAW, ..Default::default() } } };
            device.CreateShaderResourceView(&resident.parameters, Some(&weights), cpu(1));
            let uav = D3D12_UNORDERED_ACCESS_VIEW_DESC { ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Buffer: D3D12_BUFFER_UAV { NumElements: 1,
                    StructureByteStride: 16, ..Default::default() } }, ..Default::default() };
            device.CreateUnorderedAccessView(&output, None::<&ID3D12Resource>, Some(&uav), cpu(2));
            Ok(Self { root, pipeline, views, output })
        }
    }

    unsafe fn record(&self, list: &ID3D12GraphicsCommandList, resident: &ResidentUpload, parameters: &[u32; 7]) {
        unsafe {
            list.SetDescriptorHeaps(&[Some(self.views.clone())]);
            list.SetComputeRootSignature(&self.root);
            list.SetPipelineState(&self.pipeline);
            list.SetComputeRootConstantBufferView(0, resident.parameters.GetGPUVirtualAddress() + resident.constants_offset);
            list.SetComputeRoot32BitConstants(1, 7, parameters.as_ptr().cast(), 0);
            list.SetComputeRootDescriptorTable(2, self.views.GetGPUDescriptorHandleForHeapStart());
            list.Dispatch(1, 1, 1);
        }
    }
}

/// Validation of DXC-linked Vodka DXIL reading the same resident resources
/// through directly indexed view and sampler heaps.
#[cfg(test)]
struct LinkedSamplerPass {
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
    views: ID3D12DescriptorHeap,
    samplers: ID3D12DescriptorHeap,
    output: ID3D12Resource,
    _map: ID3D12Resource,
}
#[cfg(test)]
impl LinkedSamplerPass {
    fn new(device: &ID3D12Device, resident: &ResidentUpload, prepared: &Prepared, shader: &[u8]) -> Result<Self, String> {
        let param = D3D12_ROOT_PARAMETER { ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
            Anonymous: D3D12_ROOT_PARAMETER_0 { Descriptor: D3D12_ROOT_DESCRIPTOR { ShaderRegister: 0, RegisterSpace: 1 } },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL };
        let root_desc = D3D12_ROOT_SIGNATURE_DESC { NumParameters: 1, pParameters: &param, NumStaticSamplers: 0,
            pStaticSamplers: std::ptr::null(), Flags: D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED |
                D3D12_ROOT_SIGNATURE_FLAG_SAMPLER_HEAP_DIRECTLY_INDEXED };
        let mut output_desc = buffer_desc(16);
        output_desc.Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
        let output = committed(device, D3D12_HEAP_TYPE_DEFAULT, &output_desc, D3D12_RESOURCE_STATE_UNORDERED_ACCESS)?;
        let map = committed(device, D3D12_HEAP_TYPE_UPLOAD, &buffer_desc(52), D3D12_RESOURCE_STATE_GENERIC_READ)?;
        unsafe {
            let map_words = [1u32, 48, 1, 0, 42, 0, 1, 2, 0, 0, 0, 4, 19];
            let mut mapped = std::ptr::null_mut();
            map.Map(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }), Some(&mut mapped)).map_err(|e| e.to_string())?;
            std::ptr::copy_nonoverlapping(map_words.as_ptr(), mapped.cast::<u32>(), map_words.len());
            map.Unmap(0, None);
            let mut blob = None;
            D3D12SerializeRootSignature(&root_desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None).map_err(|e| format!("serialize linked root: {e}"))?;
            let blob: windows::Win32::Graphics::Direct3D::ID3DBlob = blob.ok_or("no root signature")?;
            let root: ID3D12RootSignature = device.CreateRootSignature(0,
                std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize())).map_err(|e| format!("create linked root: {e}"))?;
            let pipeline: ID3D12PipelineState = device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root), CS: D3D12_SHADER_BYTECODE { pShaderBytecode: shader.as_ptr().cast(), BytecodeLength: shader.len() },
                ..Default::default() }).map_err(|e| format!("create linked pipeline: {e}"))?;
            let views: ID3D12DescriptorHeap = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: 4,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE, ..Default::default() }).map_err(|e| e.to_string())?;
            let samplers: ID3D12DescriptorHeap = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER, NumDescriptors: 1,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE, ..Default::default() }).map_err(|e| e.to_string())?;
            let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
            let base = views.GetCPUDescriptorHandleForHeapStart().ptr;
            let cpu = |i| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: base + i * step };
            resident.write_descriptors(device, prepared, [cpu(0), cpu(1), cpu(2)], samplers.GetCPUDescriptorHandleForHeapStart())?;
            let desc = D3D12_SHADER_RESOURCE_VIEW_DESC { Format: DXGI_FORMAT_R32_TYPELESS,
                ViewDimension: D3D12_SRV_DIMENSION_BUFFER, Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Buffer: D3D12_BUFFER_SRV { NumElements: 13,
                    Flags: D3D12_BUFFER_SRV_FLAG_RAW, ..Default::default() } } };
            device.CreateShaderResourceView(&map, Some(&desc), cpu(3));
            Ok(Self { root, pipeline, views, samplers, output, _map: map })
        }
    }
    unsafe fn record(&self, list: &ID3D12GraphicsCommandList) {
        unsafe {
            list.SetDescriptorHeaps(&[Some(self.views.clone()), Some(self.samplers.clone())]);
            list.SetComputeRootSignature(&self.root);
            list.SetPipelineState(&self.pipeline);
            list.SetComputeRootUnorderedAccessView(0, self.output.GetGPUVirtualAddress());
            list.Dispatch(1, 1, 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
    use windows::Win32::Graphics::Direct3D12::D3D12CreateDevice;

    #[test]
    fn resident_admission_requires_a_real_vram_saving() {
        assert!(!worthwhile_vram_replacement(None, 64, 1));
        assert!(!worthwhile_vram_replacement(Some(64), 64, 0));
        assert!(!worthwhile_vram_replacement(Some(64), 128, 1));
        assert!(!worthwhile_vram_replacement(Some(128), 64, 65));
        assert!(worthwhile_vram_replacement(Some(128), 64, 64));
    }

    #[test]
    fn cache_index_matches_build_asset_chain_and_each_source_mip() {
        let build = [0x42; 32];
        let ntc = b"compressed texture set";
        let mips = [b"fine mip".as_slice(), b"coarse mip".as_slice()];
        let mut index = b"VNTCID01".to_vec();
        index.extend_from_slice(&1u32.to_le_bytes());
        index.extend_from_slice(&build);
        for n in [7u32, 9, 1024, 512, 1, 2, zlib_rs::crc32::crc32(0, ntc)] { index.extend_from_slice(&n.to_le_bytes()); }
        for mip in mips { index.extend_from_slice(&zlib_rs::crc32::crc32(0, mip).to_le_bytes()); }
        let cache = CacheIndex::parse(&index).unwrap();
        let identity = crate::mips::NtcIdentity { content: crate::mips::Content { path: 7, index: 9 }, width: 1024,
            height: 512, format: 1, full_mips: 11, shown_first: 1, host_base: 1, held_first: 1 };
        assert!(cache.matches(&build, &identity, 1..3, ntc));
        assert!(!cache.matches(&[0; 32], &identity, 1..3, ntc));
        assert!(!cache.matches(&build, &identity, 0..2, ntc));
        assert!(!cache.matches(&build, &identity, 1..4, ntc));
        assert!(!cache.matches(&build, &identity, 1..3, b"modified"));
        assert!(cache.matches_source_mip(1, mips[0]));
        assert!(cache.matches_source_mip(2, mips[1]));
        assert!(!cache.matches_source_mip(2, mips[0]));
        assert!(!cache.matches_source_mip(3, mips[1]));
        assert!(CacheIndex::parse(&index[..index.len() - 1]).is_err());
        let mut changed = identity;
        changed.content.index += 1;
        assert!(!cache.matches(&build, &changed, 1..3, ntc));
        changed = identity;
        changed.format = 7;
        assert!(!cache.matches(&build, &changed, 1..3, ntc));
        let mut v3 = index[..72].to_vec();
        v3[8..12].copy_from_slice(&3u32.to_le_bytes());
        v3.extend_from_slice(&7u32.to_le_bytes());
        v3.extend_from_slice(&index[72..]);
        v3.extend_from_slice(&[0u8; 64]);
        let bc7 = CacheIndex::parse(&v3).unwrap();
        assert!(bc7.matches(&build, &changed, 1..3, ntc));
        assert!(!bc7.matches(&build, &identity, 1..3, ntc));

        let dir = std::env::temp_dir().join(format!("vodka-ntc-catalog-test-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let texture = dir.join("texture.ntc");
        let sidecar = dir.join("texture.ntc.vni");
        std::fs::write(&texture, ntc).unwrap();
        std::fs::write(&sidecar, &index).unwrap();
        let mut catalog = Catalog::load(&build, &dir);
        assert_eq!(catalog.candidates.len(), 1);
        assert!(catalog.ready(&build, &identity, 1..3).is_none());
        assert!(catalog.note(identity.content, identity.width, identity.height, identity.format, 1, mips[0]));
        assert!(catalog.note(identity.content, identity.width, identity.height, identity.format, 2, mips[1]));
        assert!(catalog.ready(&build, &identity, 1..3).is_some());
        assert!(!catalog.note(identity.content, identity.width, identity.height, identity.format, 2, b"changed"));
        assert!(catalog.ready(&build, &identity, 1..3).is_none());
        assert!(Catalog::load(&[0; 32], &dir).candidates.is_empty());
        std::fs::write(&texture, b"corrupt").unwrap();
        let mut corrupt = Catalog::load(&build, &dir);
        assert_eq!(corrupt.candidates.len(), 1);
        assert!(!corrupt.note(identity.content, identity.width, identity.height, identity.format, 1, mips[0]));
        assert!(corrupt.ready(&build, &identity, 1..3).is_none());
        std::fs::remove_file(texture).unwrap();
        std::fs::remove_file(sidecar).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn fingerprinted_index_requires_the_exact_mip_hash() {
        let mut data = b"VNTCID01".to_vec();
        data.extend_from_slice(&2u32.to_le_bytes());
        data.extend_from_slice(&[7; 32]);
        for value in [11u32, 12, 64, 64, 1, 2, 42] { data.extend_from_slice(&value.to_le_bytes()); }
        data.extend_from_slice(&123u32.to_le_bytes());
        data.extend_from_slice(&456u32.to_le_bytes());
        data.extend_from_slice(&[0x11; 32]);
        data.extend_from_slice(&[0x22; 32]);
        let index = CacheIndex::parse(&data).unwrap();
        assert!(index.matches_raw_mip(1, &[0x11; 32]));
        assert!(index.matches_raw_mip(2, &[0x22; 32]));
        assert!(!index.matches_raw_mip(1, &[0x22; 32]));
        assert!(!index.matches_raw_mip(3, &[0x11; 32]));
        assert!(CacheIndex::parse(&data[..data.len() - 1]).is_err());
        data[8..12].copy_from_slice(&1u32.to_le_bytes());
        data.truncate(72 + 8);
        assert!(!CacheIndex::parse(&data).unwrap().matches_raw_mip(1, &[0x11; 32]));
    }

    #[test]
    #[ignore = "requires a chain and index produced by texture_ntc_chain.py"]
    fn python_chain_index_matches_runtime_parser() {
        let path = std::path::PathBuf::from(std::env::var_os("VODKA_NTC_INDEX_TEST").unwrap());
        let mut sidecar = path.as_os_str().to_owned();
        sidecar.push(".vni");
        let index = CacheIndex::parse(&std::fs::read(sidecar).unwrap()).unwrap();
        let ntc = std::fs::read(path).unwrap();
        let identity = crate::mips::NtcIdentity { content: crate::mips::Content { path: 0x0424cb40, index: 1394 },
            width: 512, height: 512, format: 1, full_mips: 10, shown_first: 0, host_base: 0, held_first: 0 };
        let hash = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
        let build = blake3::Hash::from_hex(hash).unwrap();
        assert!(index.matches(build.as_bytes(), &identity, 0..4, &ntc));
        let source = std::env::temp_dir().join("codex-ntc-chain-test/mip-00.bc1");
        assert!(index.matches_source_mip(0, &std::fs::read(source).unwrap()));
        let digest = blake3::hash(&ntc);
        let mut catalog = Catalog::default();
        catalog.add(Candidate { index, path: std::path::PathBuf::new(), payload: Some((ntc.into(), digest)), verified: 0 });
        assert!(catalog.ready(build.as_bytes(), &identity, 0..4).is_none());
        for level in 0..4 {
            let source = std::env::temp_dir().join(format!("codex-ntc-chain-test/mip-{level:02}.bc1"));
            let bytes = std::fs::read(source).unwrap();
            catalog.note(identity.content, identity.width, identity.height, identity.format, level, &bytes);
        }
        assert!(catalog.ready(build.as_bytes(), &identity, 0..4).is_some());
        catalog.note(identity.content, identity.width, identity.height, identity.format, 2, b"different mip");
        assert!(catalog.ready(build.as_bytes(), &identity, 0..4).is_none());
        assert!(catalog.ready(build.as_bytes(), &identity, 0..2).is_some());
    }

    #[test]
    #[ignore = "requires the configured NTC DLL, fixture, reference shader, transcode shader and D3D12 GPU"]
    fn gpu_transcode_outputs_bc1_matching_resident_sample() {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject, INFINITE};
        use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_BC1_UNORM;
        let mut device: Option<ID3D12Device> = None;
        unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device).unwrap() };
        let device = device.unwrap();
        let dll = std::path::PathBuf::from(std::env::var_os("VODKA_NTC_TEST_DLL").unwrap());
        let data = std::fs::read(std::env::var_os("VODKA_NTC_TEST_INPUT").unwrap()).unwrap();
        let prepared = Prepared::load(&device, &dll, &data).unwrap();
        let (width, height, mip_count) = prepared.dimensions();
        assert!(mip_count > 0);
        let mip = mip_count - 1;
        let mip_width = width.checked_shr(mip).unwrap_or(0).max(1);
        let mip_height = height.checked_shr(mip).unwrap_or(0).max(1);
        let staged = prepared.stage(&device).unwrap();
        upload_and_wait(&device, &staged).unwrap();
        let reference_dxil = std::fs::read(std::env::var_os("VODKA_NTC_TEST_SHADER").unwrap()).unwrap();
        let reference = SamplerPass::new(&device, &staged, &prepared, &reference_dxil).unwrap();
        let chain = VerifiedChain { digest: blake3::hash(&data), bytes: data.into(), first_game_mip: 0 };
        let resident = Arc::new(Resident { prepared, upload: staged, digest: *chain.digest.as_bytes(), first_game_mip: 0,
            created: std::time::Instant::now() });
        let desc = D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(width), Height: height, DepthOrArraySize: 1, MipLevels: mip_count as u16,
            Format: DXGI_FORMAT_BC1_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, ..Default::default() };
        let mut fp = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
        unsafe { device.GetCopyableFootprints(&desc, mip, 1, 0, Some(&mut fp), None, None, None); }
        let pass = create_transcode_pass(&device,
            &std::fs::read(std::env::var_os("VODKA_NTC_TEST_TRANSCODE_SHADER").unwrap()).unwrap()).unwrap();
        let converted = Transcode::prepare_with_device(&device, resident.clone(), chain.first_game_mip, mip,
            mip_width, mip_height, fp).unwrap();
        let readback = committed(&device, D3D12_HEAP_TYPE_READBACK, &buffer_desc(512), D3D12_RESOURCE_STATE_COPY_DEST).unwrap();
        unsafe {
            let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() }).unwrap();
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
            converted.record_with(&list, &pass);
            list.CopyBufferRegion(&readback, 0, &converted.output, 0, 8);
            reference.record(&list, &resident.upload, &[ (0.5f32 / mip_width as f32).to_bits(),
                (0.5f32 / mip_height as f32).to_bits(), (mip as f32).to_bits(), 0, 0, 0, 0 ]);
            list.ResourceBarrier(&[crate::host::transition(&reference.output,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
            list.CopyBufferRegion(&readback, 256, &reference.output, 0, 16);
            list.Close().unwrap();
            queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            let event = CreateEventW(None, false, false, None).unwrap();
            queue.Signal(&fence, 1).unwrap();
            fence.SetEventOnCompletion(1, event).unwrap();
            WaitForSingleObject(event, INFINITE);
            CloseHandle(event).unwrap();
            let mut ptr = std::ptr::null_mut();
            readback.Map(0, None, Some(&mut ptr)).unwrap();
            let block = std::slice::from_raw_parts(ptr.cast::<u8>(), 8);
            let a = u16::from_le_bytes([block[0], block[1]]) as u32;
            let b = u16::from_le_bytes([block[2], block[3]]) as u32;
            let index = u32::from_le_bytes(block[4..8].try_into().unwrap()) & 3;
            let rgb = |n: u32| [((n >> 11) & 31) as f32 / 31.0,
                ((n >> 5) & 63) as f32 / 63.0, (n & 31) as f32 / 31.0];
            let (x, y) = (rgb(a), rgb(b));
            let expected = std::slice::from_raw_parts((ptr as *const u8).add(256).cast::<f32>(), 4);
            if expected[3] < 0.5 { assert!(a <= b && index == 3); }
            else { assert!(a > b || index != 3); }
            for channel in 0..3 {
                let decoded = match index {
                    0 => x[channel], 1 => y[channel],
                    2 if a > b => (2.0 * x[channel] + y[channel]) / 3.0,
                    2 => (x[channel] + y[channel]) / 2.0,
                    3 if a > b => (x[channel] + 2.0 * y[channel]) / 3.0,
                    _ => 0.0,
                };
                if expected[3] >= 0.5 { assert!((decoded - expected[channel]).abs() < 0.4); }
            }
            readback.Unmap(0, None);
        }
    }

    #[test]
    #[ignore = "requires a matching LibNTC DLL, NTC texture and D3D12 device"]
    fn prepares_resident_payload_and_preserves_mip_mapping() {
        let mut debug: Option<ID3D12Debug> = None;
        if unsafe { D3D12GetDebugInterface(&mut debug) }.is_ok() {
            if let Some(debug) = debug { unsafe { debug.EnableDebugLayer() } }
        }
        let mut device: Option<ID3D12Device> = None;
        unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device) }.unwrap();
        let device = device.unwrap();
        let dll = std::env::var_os("VODKA_NTC_TEST_DLL").unwrap();
        let data = std::fs::read(std::env::var_os("VODKA_NTC_TEST_INPUT").unwrap()).unwrap();
        let prepared = Prepared::load(&device, Path::new(&dll), &data).unwrap();
        assert_eq!(prepared.dimensions(), (512, 512, 4));
        assert!(prepared.matches_game_mips(1024, 1024, 1, 1..5));
        assert!(!prepared.matches_game_mips(1024, 1024, 1, 0..4));
        assert!(!prepared.matches_game_mips(1024, 1024, 1, 1..6));
        assert!(!prepared.matches_game_mips(1024, 512, 1, 1..5));
        let identity = crate::mips::NtcIdentity { content: crate::mips::Content { path: 1, index: 2 },
            width: 512, height: 512, format: 1, full_mips: 10, shown_first: 0, host_base: 0, held_first: 0 };
        let mut chain = VerifiedChain { digest: blake3::hash(&data), bytes: data.clone().into(), first_game_mip: 0 };
        assert!(prepared.matches_chain(&chain, &identity, 0..4));
        chain.digest = blake3::hash(b"different chain");
        assert!(!prepared.matches_chain(&chain, &identity, 0..4));
        assert_eq!(prepared.fused.len(), 4);
        assert!(prepared.fused.iter().enumerate().all(|(mip, &(first, last))| first <= mip as u32 && mip as u32 <= last));
        assert!(!prepared.weights.is_empty() && !prepared.constants.is_empty());
        let (_, _, mips, layers) = prepared.latent_dimensions();
        assert_eq!(prepared.latent.len(), (mips * layers) as usize);
        for (i, sub) in prepared.latent.iter().enumerate() {
            assert_eq!((sub.mip, sub.layer), ((i as u32) % mips, (i as u32) / mips));
            assert!(sub.bytes.len() >= sub.row_pitch as usize * sub.height as usize);
        }
        // Execute the staged copies and read every subresource and the
        // inference parameters back to verify real GPU upload contents.
        unsafe {
            use windows::Win32::Foundation::CloseHandle;
            use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject, INFINITE};
            let staged = prepared.stage(&device).unwrap();
            upload_and_wait(&device, &staged).unwrap();
            let size = staged.parameters_at + staged.parameters_bytes;
            let readback = committed(&device, D3D12_HEAP_TYPE_READBACK, &buffer_desc(size + 48), D3D12_RESOURCE_STATE_COPY_DEST).unwrap();
            let shader = std::fs::read(std::env::var_os("VODKA_NTC_TEST_SHADER").unwrap()).unwrap();
            let sampler = SamplerPass::new(&device, &staged, &prepared, &shader).unwrap();
            let linked_shader = std::fs::read(std::env::var_os("VODKA_NTC_TEST_LINKED_SHADER").unwrap()).unwrap();
            let linked = LinkedSamplerPass::new(&device, &staged, &prepared, &linked_shader).unwrap_or_else(|error| {
                if let Ok(messages) = device.cast::<ID3D12InfoQueue>() {
                    for i in 0..messages.GetNumStoredMessages() {
                        let mut size = 0;
                        if messages.GetMessage(i, None, &mut size).is_err() || size == 0 { continue; }
                        let mut storage = vec![0u64; size.div_ceil(8)];
                        let message = storage.as_mut_ptr().cast::<D3D12_MESSAGE>();
                        if messages.GetMessage(i, Some(message), &mut size).is_ok() {
                            let text = std::slice::from_raw_parts((*message).pDescription, (*message).DescriptionByteLength);
                            eprintln!("D3D12: {}", String::from_utf8_lossy(text));
                        }
                    }
                }
                panic!("{error}")
            });
            let mapped = std::env::var_os("VODKA_NTC_TEST_MAPPED_SHADER").map(|path| {
                LinkedSamplerPass::new(&device, &staged, &prepared, &std::fs::read(path).unwrap()).unwrap()
            });
            let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() }).unwrap();
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
            sampler.record(&list, &staged, &[0.37f32.to_bits(), 0.42f32.to_bits(), 1.25f32.to_bits(), 0, 1, 1, 0]);
            list.ResourceBarrier(&[crate::host::transition(&sampler.output, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
            list.CopyBufferRegion(&readback, size, &sampler.output, 0, 16);
            linked.record(&list);
            list.ResourceBarrier(&[crate::host::transition(&linked.output, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
            list.CopyBufferRegion(&readback, size + 16, &linked.output, 0, 4);
            if let Some(mapped) = &mapped {
                mapped.record(&list);
                list.ResourceBarrier(&[crate::host::transition(&mapped.output, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
                list.CopyBufferRegion(&readback, size + 24, &mapped.output, 0, 8);
            }
            let read = D3D12_RESOURCE_STATES(D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE.0 | D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE.0);
            list.ResourceBarrier(&[crate::host::transition(&staged.latents, read, D3D12_RESOURCE_STATE_COPY_SOURCE),
                crate::host::transition(&staged.parameters, read, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
            for (i, fp) in staged.footprints.iter().enumerate() {
                let from = D3D12_TEXTURE_COPY_LOCATION { pResource: std::mem::transmute_copy(&staged.latents),
                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: i as u32 } };
                let to = D3D12_TEXTURE_COPY_LOCATION { pResource: std::mem::transmute_copy(&readback),
                    Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: *fp } };
                list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
            }
            list.CopyBufferRegion(&readback, staged.parameters_at, &staged.parameters, 0, staged.parameters_bytes);
            list.Close().unwrap();
            queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            let event = CreateEventW(None, false, false, None).unwrap();
            queue.Signal(&fence, 1).unwrap();
            fence.SetEventOnCompletion(1, event).unwrap();
            WaitForSingleObject(event, INFINITE);
            let _ = CloseHandle(event);
            let mut ptr = std::ptr::null_mut();
            readback.Map(0, None, Some(&mut ptr)).unwrap();
            let got = std::slice::from_raw_parts(ptr as *const u8, size as usize + 48);
            for (s, fp) in prepared.latent.iter().zip(&staged.footprints) {
                let width = s.width as usize * 2;
                for y in 0..s.height as usize {
                    let actual = fp.Offset as usize + y * fp.Footprint.RowPitch as usize;
                    let expected = y * s.row_pitch as usize;
                    assert_eq!(&got[actual..actual + width], &s.bytes[expected..expected + width]);
                }
            }
            let base = staged.parameters_at as usize;
            assert_eq!(&got[base..base + prepared.weights.len()], prepared.weights);
            let at = base + staged.constants_offset as usize;
            assert_eq!(&got[at..at + prepared.constants.len()], prepared.constants);
            let color: Vec<f32> = got[size as usize..size as usize + 16].chunks_exact(4)
                .map(|x| f32::from_le_bytes(x.try_into().unwrap())).collect();
            assert!(color.iter().all(|x| x.is_finite() && *x >= -0.1 && *x <= 1.1), "invalid sampled color: {color:?}");
            assert_ne!(color, [1.0, 0.0, 1.0, 1.0], "NTC inference failed");
            let linked_color = f32::from_le_bytes(got[size as usize + 16..size as usize + 20].try_into().unwrap());
            assert!((linked_color - color[0]).abs() < 1e-4, "linked sample {linked_color} != reference {}", color[0]);
            if mapped.is_some() {
                let actual = f32::from_le_bytes(got[size as usize + 24..size as usize + 28].try_into().unwrap());
                let fallback = f32::from_le_bytes(got[size as usize + 28..size as usize + 32].try_into().unwrap());
                assert!((actual - color[0]).abs() < 1e-4, "mapped sample {actual} != reference {}", color[0]);
                assert_eq!(fallback, 0.75, "unmapped descriptor must retain the native sample");
                println!("mapped GPU sample {actual}; native fallback {fallback}");
            }
            println!("resident sample, fractional game mip 1.25: {color:?}");
            println!("Vodka-generated linked shader sample: {linked_color}");
            readback.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }));
            println!("resident GPU upload: latent={} parameter={} allocated={}", staged.copied_texel_bytes, staged.copied_parameter_bytes, staged.allocation_bytes);
        }
        assert!(Prepared::load(&device, Path::new(&dll), b"bad").is_err());
    }
}
