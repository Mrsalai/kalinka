//! Optional, non-owning resource census. Reads are observed at command recording,
//! not hardware samples. A view's finest visible LOD is a bound, never grounds
//! to throw away texels. Untagged bytes remain explicitly unknown.
use super::{POOLS, Place, Pool};
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{LazyLock, Mutex, OnceLock};
use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

const WINDOW: u64 = 300;

fn period() -> u64 {
    static EVERY: OnceLock<u64> = OnceLock::new();
    *EVERY.get_or_init(|| {
        std::env::var("LARP_RESOURCE_REPORT_FRAMES")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0)
    })
}

#[inline]
pub(crate) fn enabled() -> bool {
    period() != 0
}

#[derive(Clone, Copy)]
struct Resource {
    id: u64,
    pool: Pool,
    bytes: u64,
    sparse_id: Option<u64>,
    width: u64,
    height: u32,
    depth: u16,
    format: i32,
    levels: u16,
    flags: i32,
    last: Option<u64>,
    finest_view: Option<u32>,
}

impl Resource {
    /// Keep the read history on the live record. Resolve the physical size
    /// only on its snapshot, omitting empty and already unmapped buffers.
    fn snapshot(mut self, held: &BTreeMap<u64, u64>) -> Option<Self> {
        if let Some(id) = self.sparse_id {
            self.bytes = *held.get(&id)?;
        }
        (self.bytes != 0).then_some(self)
    }

    fn read(&mut self, frame: u64, mip: Option<u32>) {
        self.last = Some(frame.max(self.last.unwrap_or(0)));
        if let Some(level) = mip.filter(|&l| l < u32::from(self.levels)) {
            self.finest_view = Some(self.finest_view.unwrap_or(level).min(level));
        }
    }

    fn recent(&self, now: u64) -> bool {
        self.last
            .is_some_and(|last| now.saturating_sub(last) < WINDOW)
    }
}

type Map = HashMap<usize, Resource>;
static LIVE: LazyLock<[Mutex<Map>; 64]> =
    LazyLock::new(|| std::array::from_fn(|_| Mutex::new(Map::new())));

fn entries(key: usize) -> std::sync::MutexGuard<'static, Map> {
    LIVE[(key >> 6) % LIVE.len()]
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

// Lives in the D3D12 private-data tag. No strong resource reference.
pub(super) struct Ticket(usize, u64);

impl Drop for Ticket {
    fn drop(&mut self) {
        let mut map = entries(self.0);
        if map.get(&self.0).is_some_and(|r| r.id == self.1) {
            map.remove(&self.0);
        }
    }
}

pub(super) fn register(
    resource: &ID3D12Resource,
    pool: Pool,
    bytes: u64,
    d: &D3D12_RESOURCE_DESC,
    sparse_id: Option<u64>,
) -> Ticket {
    static SERIAL: AtomicU64 = AtomicU64::new(1);
    let id = SERIAL.fetch_add(1, Relaxed);
    let key = resource.as_raw() as usize;
    entries(key).insert(
        key,
        Resource {
            id,
            pool,
            bytes,
            sparse_id,
            width: d.Width,
            height: d.Height,
            depth: d.DepthOrArraySize,
            format: d.Format.0,
            levels: d.MipLevels,
            flags: d.Flags.0,
            last: None,
            finest_view: None,
        },
    );
    Ticket(key, id)
}

#[inline]
pub(crate) fn read(resource: &ID3D12Resource, mip: Option<u32>) {
    if enabled() {
        let key = resource.as_raw() as usize;
        if let Some(r) = entries(key).get_mut(&key) {
            r.read(crate::frame::current(), mip);
        }
    }
}

static REUSED_WORDS: AtomicU64 = AtomicU64::new(0);
static EMPTY: AtomicU64 = AtomicU64::new(0);

pub(crate) fn saved_table(words: usize) {
    if enabled() {
        REUSED_WORDS.fetch_add(words as u64, Relaxed);
    }
}

pub(crate) fn empty_command() {
    if enabled() {
        EMPTY.fetch_add(1, Relaxed);
    }
}

static WAITS: AtomicU64 = AtomicU64::new(0);
static WAIT_US: AtomicU64 = AtomicU64::new(0);
static LONGEST_US: AtomicU64 = AtomicU64::new(0);

pub(crate) fn feed_wait(us: u64) {
    if enabled() {
        WAITS.fetch_add(1, Relaxed);
        WAIT_US.fetch_add(us, Relaxed);
        LONGEST_US.fetch_max(us, Relaxed);
    }
}

static TRANSLATORS: [[AtomicU64; 2]; 32] = [const { [AtomicU64::new(0), AtomicU64::new(0)] }; 32];
static BC_CREATED: AtomicU64 = AtomicU64::new(0);
static BC_CHANGED: AtomicU64 = AtomicU64::new(0);

pub(crate) fn translated(worker: usize, ns: u64) {
    if let Some([jobs, busy]) = TRANSLATORS.get(worker) {
        jobs.fetch_add(1, Relaxed);
        busy.fetch_add(ns, Relaxed);
    }
}

pub(crate) fn compressed(format: u32) -> bool {
    matches!(format, 70..=84 | 94..=99)
}

pub(crate) fn mapped(source: u32, output: u32) {
    if enabled() && compressed(source) {
        BC_CREATED.fetch_add(1, Relaxed);
        if !compressed(output) {
            BC_CHANGED.fetch_add(1, Relaxed);
        }
    }
}

pub(crate) fn tick(frame: u64) {
    let n = period();
    if n == 0 || !frame.is_multiple_of(n) {
        return;
    }
    for (worker, [jobs, busy]) in TRANSLATORS.iter().enumerate() {
        let jobs = jobs.swap(0, Relaxed);
        let busy_us = busy.swap(0, Relaxed) / 1000;
        if jobs > 0 || busy_us > 0 {
            tracing::info!(frame, worker, jobs, busy_us, "list translation");
        }
    }
    let account = super::now();
    tracing::info!(
        frame,
        table_words = REUSED_WORDS.swap(0, Relaxed),
        empty_commands = EMPTY.swap(0, Relaxed),
        "redundant work skipped"
    );
    let mut usage = [[0u64; 3]; POOLS.len()];
    let mut rows = Vec::new();
    let held = crate::sparse::held_bytes();
    for stripe in LIVE.iter() {
        let map = stripe.lock().unwrap_or_else(|e| e.into_inner());
        rows.extend(map.values().filter_map(|r| r.snapshot(&held)));
    }
    for r in &rows {
        let [tracked, read, sampled] = &mut usage[r.pool as usize];
        *tracked += r.bytes;
        if r.recent(frame) {
            *read += r.bytes;
        }
        if r.finest_view.is_some() {
            *sampled += r.bytes;
        }
    }
    for pool in [Pool::Textures, Pool::Streamed] {
        let mut single = 0;
        let mut writable = 0;
        let mut chain = 0;
        let mut bc = 0;
        let mut coarse_views = 0;
        for r in rows.iter().filter(|r| r.pool as usize == pool as usize) {
            if compressed(r.format as u32) {
                bc += r.bytes;
            }
            if r.flags & 7 != 0 {
                writable += r.bytes;
            } else if r.levels <= 1 {
                single += r.bytes;
            } else {
                chain += r.bytes;
                if r.finest_view.is_some_and(|m| m > 0) {
                    coarse_views += r.bytes;
                }
            }
        }
        tracing::info!(
            frame,
            ?pool,
            single,
            writable,
            chain,
            bc,
            coarse_views,
            "texture inventory"
        );
    }
    tracing::info!(
        frame,
        bc = BC_CREATED.swap(0, Relaxed),
        expanded = BC_CHANGED.swap(0, Relaxed),
        "BC texture mappings"
    );
    for pool in POOLS {
        let [tracked, read, srv] = usage[pool as usize];
        let allocated = account.pools[pool as usize][Place::Card as usize];
        if allocated != 0 || tracked != 0 {
            tracing::info!(
                frame,
                ?pool,
                allocated,
                tracked,
                read,
                srv,
                window = WINDOW,
                "resource working set"
            );
        }
    }
    tracing::info!(
        frame,
        interval_frames = n,
        count = WAITS.swap(0, Relaxed),
        total_us = WAIT_US.swap(0, Relaxed),
        max_us = LONGEST_US.swap(0, Relaxed),
        "heapfeed writer waits"
    );
    let key = |r: &Resource| (std::cmp::Reverse(r.bytes), r.id);
    if rows.len() > 50 {
        rows.select_nth_unstable_by_key(50, key);
        rows.truncate(50);
    }
    rows.sort_unstable_by_key(key);
    for r in rows {
        tracing::info!(frame, id = r.id, pool = ?r.pool, bytes = r.bytes, dxgi = r.format, width = r.width,
            height = r.height, depth = r.depth, levels = r.levels, flags = r.flags, last_read = ?r.last,
            finest_srv = ?r.finest_view, "resource top 50");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texture() -> Resource {
        Resource {
            id: 0,
            pool: Pool::Textures,
            bytes: 123,
            sparse_id: None,
            width: 9,
            height: 2,
            depth: 1,
            format: 1,
            levels: 4,
            flags: 0,
            last: None,
            finest_view: None,
        }
    }

    #[test]
    fn sparse_snapshots_follow_backing_without_charging_virtual_width_or_stale_ids() {
        let mut r = Resource {
            pool: Pool::Geometry,
            width: 256 << 20,
            bytes: 0,
            sparse_id: Some(0),
            ..texture()
        };
        r.read(15, None);
        let mut held = BTreeMap::from([(0, 8 << 20), (1, 64 << 20)]);
        let first = r.snapshot(&held).unwrap();
        assert_eq!(first.bytes, 8 << 20);
        assert_eq!(first.width, 256 << 20);
        assert!(first.recent(314));
        held.insert(0, 4 << 20);
        assert_eq!(r.snapshot(&held).unwrap().bytes, 4 << 20);
        held.insert(0, 0);
        assert!(r.snapshot(&held).is_none());
        held.remove(&0);
        assert!(r.snapshot(&held).is_none());
        assert_eq!(texture().snapshot(&held).unwrap().bytes, 123);
    }

    #[test]
    fn window_counts_once_and_view_bounds_never_claim_sampling() {
        let mut r = texture();
        assert!(!r.recent(0));
        r.read(50, Some(4));
        assert_eq!(r.finest_view, None);
        r.read(53, Some(3));
        r.read(52, Some(1));
        assert_eq!(r.finest_view, Some(1));
        assert!(r.recent(352));
        assert!(!r.recent(353));
    }
}
