//! Sub-buffer allocator for small `Pool::Copies` buffers (`<= 36 KiB`).
//!
//! D3D12 aligns every standalone `ID3D12Resource` buffer allocation to 64 KiB,
//! which turned ~5,900 tiny `Taken` (2–4 KiB) and `Uploaded` (0.3–4 KiB)
//! buffers into ~360 MB of VRAM for only ~15 MB of payload. This module packs
//! them into shared 2 MiB buffers across 4 fixed size classes that are exact
//! multiples of `1_536 B` (`3 * 512 B`):
//! - Bin 0: `1_536 B` (`1..=1_536`)
//! - Bin 1: `4_608 B` (`1_537..=4_608`)
//! - Bin 2: `18_432 B` (`4_609..=18_432`)
//! - Bin 3: `36_864 B` (`18_433..=36_864`)
//!
//! Every slot offset is simultaneously divisible by `1, 2, 4, 8, 12, 16` (all
//! DXGI typed formats including `R32G32B32`), `256` (CBV), `512` (texture copy
//! placement), and `4`/`16` (`RAW` / `raw_window`). Three separate pools match
//! the underlying D3D12 heap/flag types:
//! - `TAKEN_POOL`: `DEFAULT` UAV buffers for `Taken` (non-readback, non-AliasPool)
//! - `UPLOADED_DIRECT_POOL`: `GPU_UPLOAD` mapped buffers for `LARP_OBJECT_DIRECT=1`
//! - `UPLOADED_DEFAULT_POOL`: `DEFAULT` UAV buffers for `Uploaded` when direct is off
//!
//! Opt-out via `LARP_SUBBUF=0`.

use std::collections::VecDeque;
use std::sync::atomic::{
    AtomicU32, AtomicU64,
    Ordering::{Acquire, Relaxed, Release},
};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

/// Shared arena buffer size (2 MiB).
pub(crate) const ARENA_BYTES: u64 = 2 << 20;

/// Fixed slot sizes (all exact multiples of 1,536 B = 3 * 512 B).
pub(crate) const CLASSES: [u64; 4] = [1_536, 4_608, 18_432, 36_864];

/// Whether sub-buffer packing is enabled (`LARP_SUBBUF`, default on).
pub(crate) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = !matches!(
            std::env::var("LARP_SUBBUF").ok().as_deref().map(str::trim),
            Some("0" | "off" | "false" | "no" | "OFF" | "FALSE" | "NO")
        );
        tracing::info!(on, "perf: sub-buffer pack small Pool::Copies buffers (LARP_SUBBUF)");
        on
    })
}

/// Maps `len` bytes into `(bin_index, slot_bytes)`, or `None` if ineligible.
#[inline]
pub(crate) fn class_for(len: u64) -> Option<(usize, u64)> {
    if len == 0 {
        return None;
    }
    for (idx, &slot_bytes) in CLASSES.iter().enumerate() {
        if len <= slot_bytes {
            return Some((idx, slot_bytes));
        }
    }
    None
}

struct ArenaStats {
    live: AtomicU64,
    kept: AtomicU64,
}

static STATS: ArenaStats = ArenaStats {
    live: AtomicU64::new(0),
    kept: AtomicU64::new(0),
};

/// Live slot bytes and kept arena bytes across all sub-buffer pools.
pub(crate) fn stats() -> (u64, u64) {
    (STATS.live.load(Relaxed), STATS.kept.load(Relaxed))
}

struct ArenaFree {
    next: u32,
    freed: VecDeque<(u32, u64)>,
    live_slots: u32,
}

struct ArenaCore<B> {
    buffer: B,
    /// Persistent CPU mapping base for `GPU_UPLOAD` arenas; 0 for `DEFAULT`.
    map: usize,
    slot_bytes: u64,
    capacity_slots: u32,
    /// Hint of free (unbumped + freed) slots so `try_alloc` skips full arenas without locking.
    avail: AtomicU32,
    state: Mutex<ArenaFree>,
    stats: &'static ArenaStats,
}

impl<B> Drop for ArenaCore<B> {
    fn drop(&mut self) {
        self.stats.kept.fetch_sub(ARENA_BYTES, Relaxed);
    }
}

struct SubSlotCore<B> {
    arena: Arc<ArenaCore<B>>,
    slot: u32,
    ready_fn: fn() -> u64,
}

impl<B> Drop for SubSlotCore<B> {
    fn drop(&mut self) {
        let mut st = self.arena.state.lock().unwrap_or_else(|e| e.into_inner());
        // Sample `ready_after` while holding `state` so `freed` stays strictly
        // non-decreasing for both `front()` reuse checks and `back()` sweep checks.
        let ready_after = (self.ready_fn)();
        st.freed.push_back((self.slot, ready_after));
        st.live_slots -= 1;
        // Release while holding `state` so any reader observing `avail > 0`
        // with Acquire sees this newly pushed entry under the mutex.
        self.arena.avail.fetch_add(1, Release);
        drop(st);
        self.arena.stats.live.fetch_sub(self.arena.slot_bytes, Relaxed);
    }
}

struct RawAlloc<B> {
    arena: Arc<ArenaCore<B>>,
    slot: u32,
    offset: u64,
    slot_bytes: u64,
    needs_zero: bool,
}

struct PoolCore<B> {
    bins: [Vec<Arc<ArenaCore<B>>>; 4],
    stats: &'static ArenaStats,
}

impl<B> PoolCore<B> {
    const fn new(stats: &'static ArenaStats) -> Self {
        Self {
            bins: [Vec::new(), Vec::new(), Vec::new(), Vec::new()],
            stats,
        }
    }

    fn try_alloc(&mut self, bin: usize, slot_bytes: u64, finished: u64, allow_reuse: bool) -> Option<RawAlloc<B>> {
        for arena in &self.bins[bin] {
            if arena.avail.load(Acquire) == 0 {
                continue;
            }
            let mut st = arena.state.lock().unwrap_or_else(|e| e.into_inner());
            if allow_reuse && st.freed.front().is_some_and(|&(_, ready)| finished >= ready) {
                let (slot, _) = st.freed.pop_front().unwrap();
                st.live_slots += 1;
                arena.avail.fetch_sub(1, Relaxed);
                drop(st);
                self.stats.live.fetch_add(slot_bytes, Relaxed);
                return Some(RawAlloc {
                    arena: arena.clone(),
                    slot,
                    offset: u64::from(slot) * slot_bytes,
                    slot_bytes,
                    needs_zero: true,
                });
            }
            if st.next < arena.capacity_slots {
                let slot = st.next;
                st.next += 1;
                st.live_slots += 1;
                arena.avail.fetch_sub(1, Relaxed);
                drop(st);
                self.stats.live.fetch_add(slot_bytes, Relaxed);
                return Some(RawAlloc {
                    arena: arena.clone(),
                    slot,
                    offset: u64::from(slot) * slot_bytes,
                    slot_bytes,
                    needs_zero: false,
                });
            }
        }
        None
    }

    fn push_arena_and_alloc(&mut self, bin: usize, slot_bytes: u64, buffer: B, map: usize) -> RawAlloc<B> {
        let capacity_slots = (ARENA_BYTES / slot_bytes) as u32;
        debug_assert!(capacity_slots > 0);
        self.stats.kept.fetch_add(ARENA_BYTES, Relaxed);
        self.stats.live.fetch_add(slot_bytes, Relaxed);
        let arena = Arc::new(ArenaCore {
            buffer,
            map,
            slot_bytes,
            capacity_slots,
            avail: AtomicU32::new(capacity_slots - 1),
            state: Mutex::new(ArenaFree {
                next: 1,
                freed: VecDeque::new(),
                live_slots: 1,
            }),
            stats: self.stats,
        });
        self.bins[bin].push(arena.clone());
        RawAlloc {
            arena,
            slot: 0,
            offset: 0,
            slot_bytes,
            needs_zero: false,
        }
    }

    /// Re-checks `try_alloc` before publishing a newly created arena so racing
    /// burst creators share one winner arena and drop losers outside the lock.
    fn alloc_or_publish(
        &mut self,
        bin: usize,
        slot_bytes: u64,
        finished: u64,
        allow_reuse: bool,
        buffer: B,
        map: usize,
    ) -> (RawAlloc<B>, Option<B>) {
        if let Some(raw) = self.try_alloc(bin, slot_bytes, finished, allow_reuse) {
            (raw, Some(buffer))
        } else {
            (self.push_arena_and_alloc(bin, slot_bytes, buffer, map), None)
        }
    }

    /// Removes empty arenas (all slots returned and past `finished`), keeping
    /// at most 1 warm spare empty arena per bin.
    fn sweep(&mut self, finished: u64) -> Vec<Arc<ArenaCore<B>>> {
        let mut retired = Vec::new();
        for bin in &mut self.bins {
            let mut empty_seen = 0usize;
            let mut idx = bin.len();
            while idx > 0 {
                idx -= 1;
                let is_empty_and_done = {
                    let st = bin[idx].state.lock().unwrap_or_else(|e| e.into_inner());
                    st.live_slots == 0 && st.freed.back().is_none_or(|&(_, ready)| finished >= ready)
                };
                if is_empty_and_done && Arc::strong_count(&bin[idx]) == 1 {
                    empty_seen += 1;
                    if empty_seen > 1 {
                        retired.push(bin.swap_remove(idx));
                    }
                }
            }
        }
        retired
    }
}

/// Retains a sub-allocated slot inside its shared 2 MiB arena until final drop.
pub(crate) struct SubSlot(#[allow(dead_code)] SubSlotCore<ID3D12Resource>);

// SAFETY: `ID3D12Resource` is free-threaded and `map` is stored as `usize`.
unsafe impl Send for SubSlot {}
// SAFETY: as above.
unsafe impl Sync for SubSlot {}

/// Sub-allocated slot returned to `shadow.rs`.
pub(crate) struct Allocation {
    pub(crate) buffer: ID3D12Resource,
    pub(crate) offset: u64,
    pub(crate) slot_bytes: u64,
    /// Persistent CPU write-combined pointer (`!is_null()` for `GPU_UPLOAD` arenas).
    pub(crate) map: *mut u8,
    pub(crate) slot: SubSlot,
}

static TAKEN_POOL: Mutex<PoolCore<ID3D12Resource>> = Mutex::new(PoolCore::new(&STATS));
static UPLOADED_DIRECT_POOL: Mutex<PoolCore<ID3D12Resource>> = Mutex::new(PoolCore::new(&STATS));
static UPLOADED_DEFAULT_POOL: Mutex<PoolCore<ID3D12Resource>> = Mutex::new(PoolCore::new(&STATS));

fn zero_and_finish_slot<T: Clone>(
    raw: RawAlloc<T>,
    default_heap: bool,
    ready_fn: fn() -> u64,
    queue_zero: impl FnOnce(&T, u64, u64) -> bool,
) -> Option<(RawAlloc<T>, SubSlotCore<T>)> {
    let slot = SubSlotCore {
        arena: raw.arena.clone(),
        slot: raw.slot,
        ready_fn,
    };
    // Perform zeroing strictly AFTER dropping `pool`'s mutex so we never invert
    // locks against `ownedslab::PENDING_ZEROS`.
    if raw.needs_zero {
        if default_heap {
            if !queue_zero(&raw.arena.buffer, raw.offset, raw.slot_bytes) {
                drop(slot);
                return None;
            }
        } else if raw.arena.map != 0 {
            let dst = (raw.arena.map + raw.offset as usize) as *mut u8;
            // SAFETY: `finished() >= ready_after` guarantees no GPU submission reads this slot.
            unsafe {
                std::ptr::write_bytes(dst, 0, raw.slot_bytes as usize);
            }
            #[cfg(target_arch = "x86_64")]
            // SAFETY: drains write-combining stores before publication.
            unsafe {
                std::arch::x86_64::_mm_sfence();
            }
            #[cfg(not(target_arch = "x86_64"))]
            std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
        }
    }
    Some((raw, slot))
}

fn alloc_from(
    pool: &Mutex<PoolCore<ID3D12Resource>>,
    len: u64,
    default_heap: bool,
    make: impl FnOnce() -> Option<(ID3D12Resource, usize)>,
) -> Option<Allocation> {
    if !enabled() {
        return None;
    }
    let (bin, slot_bytes) = class_for(len)?;
    let allow_reuse = !default_heap || crate::ownedslab::zero_source_ok();
    let finished = crate::host::finished();
    let existing = {
        let mut p = pool.lock().unwrap_or_else(|e| e.into_inner());
        p.try_alloc(bin, slot_bytes, finished, allow_reuse)
    };
    let (raw, loser) = match existing {
        Some(raw) => (raw, None),
        None => {
            let (buffer, map) = make()?;
            let mut p = pool.lock().unwrap_or_else(|e| e.into_inner());
            p.alloc_or_publish(bin, slot_bytes, finished, allow_reuse, buffer, map)
        }
    };
    drop(loser);
    let (raw, slot) = zero_and_finish_slot(
        raw,
        default_heap,
        crate::host::started,
        crate::ownedslab::queue_sub_zero,
    )?;
    let slot = SubSlot(slot);
    let buffer = raw.arena.buffer.clone();
    let map = if raw.arena.map != 0 {
        (raw.arena.map + raw.offset as usize) as *mut u8
    } else {
        std::ptr::null_mut()
    };
    Some(Allocation {
        buffer,
        offset: raw.offset,
        slot_bytes: raw.slot_bytes,
        map,
        slot,
    })
}

/// Sub-allocates a small non-readback, non-AliasPool `Taken` buffer (`DEFAULT`).
pub(crate) fn alloc_taken(len: u64) -> Option<Allocation> {
    alloc_from(&TAKEN_POOL, len, true, || {
        let buffer = crate::host::host()?.owned_title_buffer(ARENA_BYTES, None)?;
        crate::host::name(&buffer, || format!("subbuf taken arena ({} MiB)", ARENA_BYTES >> 20));
        Some((buffer, 0))
    })
}

/// Sub-allocates a small direct-mapped `Uploaded` buffer (`GPU_UPLOAD`).
pub(crate) fn alloc_uploaded_direct(len: u64) -> Option<Allocation> {
    alloc_from(&UPLOADED_DIRECT_POOL, len, false, || {
        let (buffer, map) = crate::host::host()?
            .card_mapped_buffer_as(crate::hostmem::Pool::Copies, ARENA_BYTES, true)
            .filter(|(_, m)| !m.is_null())?;
        crate::host::name(&buffer, || format!("subbuf uploaded direct arena ({} MiB)", ARENA_BYTES >> 20));
        Some((buffer, map as usize))
    })
}

/// Sub-allocates a small non-direct `Uploaded` buffer (`DEFAULT`).
pub(crate) fn alloc_uploaded_default(len: u64) -> Option<Allocation> {
    alloc_from(&UPLOADED_DEFAULT_POOL, len, true, || {
        let buffer = crate::host::host()?.uav_buffer(crate::hostmem::Pool::Copies, ARENA_BYTES)?;
        crate::host::name(&buffer, || format!("subbuf uploaded default arena ({} MiB)", ARENA_BYTES >> 20));
        Some((buffer, 0))
    })
}

/// Retires completely idle sub-buffer arenas, keeping at most 1 warm spare per bin.
pub(crate) fn sweep() {
    if !enabled() {
        return;
    }
    let finished = crate::host::finished();
    let mut retired = Vec::new();
    for pool in [&TAKEN_POOL, &UPLOADED_DIRECT_POOL, &UPLOADED_DEFAULT_POOL] {
        let Ok(mut p) = pool.try_lock() else { continue };
        retired.extend(p.sweep(finished));
    }
    if !retired.is_empty() {
        let count = retired.len();
        let mb = (count as u64 * ARENA_BYTES) >> 20;
        tracing::debug!(count, mb, "subbuf: retired empty arena(s)");
        let buffers: Vec<ID3D12Resource> = retired.into_iter().map(|a| a.buffer.clone()).collect();
        crate::host::retire(buffers);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    static TEST_STARTED: AtomicU64 = AtomicU64::new(0);
    fn test_started() -> u64 {
        TEST_STARTED.load(Relaxed)
    }

    #[test]
    fn size_classes_align_to_1536_for_all_dxgi_and_d3d12_rules() {
        assert_eq!(class_for(0), None);
        assert_eq!(class_for(1), Some((0, 1_536)));
        assert_eq!(class_for(1_536), Some((0, 1_536)));
        assert_eq!(class_for(1_537), Some((1, 4_608)));
        assert_eq!(class_for(4_608), Some((1, 4_608)));
        assert_eq!(class_for(4_609), Some((2, 18_432)));
        assert_eq!(class_for(18_432), Some((2, 18_432)));
        assert_eq!(class_for(18_433), Some((3, 36_864)));
        assert_eq!(class_for(36_864), Some((3, 36_864)));
        assert_eq!(class_for(36_865), None);

        for &slot_bytes in &CLASSES {
            for align in [1u64, 2, 4, 8, 12, 16, 256, 512] {
                assert_eq!(slot_bytes % align, 0, "slot {slot_bytes} must align to {align}");
            }
            assert!(ARENA_BYTES / slot_bytes > 0);
        }
    }

    #[test]
    fn pool_bumps_reuses_after_fence_and_sweeps_empty_arenas() {
        static TEST_STATS: ArenaStats = ArenaStats {
            live: AtomicU64::new(0),
            kept: AtomicU64::new(0),
        };
        let mut pool = PoolCore::<u32>::new(&TEST_STATS);
        let (bin, slot_bytes) = class_for(200).unwrap();

        // Bump slot 0 in arena 1.
        TEST_STARTED.store(10, Relaxed);
        let a0 = pool.push_arena_and_alloc(bin, slot_bytes, 1, 0);
        assert_eq!((a0.slot, a0.offset, a0.needs_zero), (0, 0, false));
        let s0 = SubSlotCore { arena: a0.arena, slot: a0.slot, ready_fn: test_started };

        // Bump slot 1 in the same arena.
        let a1 = pool.try_alloc(bin, slot_bytes, 9, true).expect("bumps fresh slot");
        assert_eq!((a1.slot, a1.offset, a1.needs_zero), (1, slot_bytes, false));
        let s1 = SubSlotCore { arena: a1.arena, slot: a1.slot, ready_fn: test_started };
        assert_eq!(TEST_STATS.live.load(Relaxed), 2 * slot_bytes);
        assert_eq!(TEST_STATS.kept.load(Relaxed), ARENA_BYTES);

        // Return slot 0 at submission 10; before finished reaches 10, it must NOT be reused.
        drop(s0);
        let a2 = pool.try_alloc(bin, slot_bytes, 9, true).expect("skips unready freed slot");
        assert_eq!((a2.slot, a2.needs_zero), (2, false));
        let s2 = SubSlotCore { arena: a2.arena, slot: a2.slot, ready_fn: test_started };

        // Once finished >= 10, slot 0 is reused with needs_zero = true.
        let reused = pool.try_alloc(bin, slot_bytes, 10, true).expect("reuses fenced slot");
        assert_eq!((reused.slot, reused.offset, reused.needs_zero), (0, 0, true));
        let s_reused = SubSlotCore { arena: reused.arena, slot: reused.slot, ready_fn: test_started };

        // Drop everything and push a second empty arena: sweep keeps 1 warm spare and retires 1.
        drop((s1, s2, s_reused));
        let spare = pool.push_arena_and_alloc(bin, slot_bytes, 2, 0);
        drop(SubSlotCore { arena: spare.arena, slot: spare.slot, ready_fn: test_started });
        assert_eq!(pool.bins[bin].len(), 2);
        assert!(pool.sweep(9).is_empty(), "must not sweep while freed slots wait for fence 10");
        let retired = pool.sweep(10);
        assert_eq!(retired.len(), 1);
        assert_eq!(pool.bins[bin].len(), 1);
        drop(retired);
        pool.bins[bin].clear();
        assert_eq!(TEST_STATS.live.load(Relaxed), 0);
        assert_eq!(TEST_STATS.kept.load(Relaxed), 0);
    }

    #[test]
    fn competing_creator_uses_winner_arena_and_drops_loser() {
        static TEST_STATS: ArenaStats = ArenaStats {
            live: AtomicU64::new(0),
            kept: AtomicU64::new(0),
        };
        let mut pool = PoolCore::<u32>::new(&TEST_STATS);
        let (bin, slot_bytes) = class_for(30_000).unwrap();

        // Winner publishes arena 1 (slot 0).
        let (w, loser0) = pool.alloc_or_publish(bin, slot_bytes, 0, true, 1, 0);
        assert!(loser0.is_none());
        assert_eq!(w.arena.buffer, 1);
        let ws = SubSlotCore { arena: w.arena, slot: w.slot, ready_fn: test_started };

        // Competing creator arrives with arena 2: must reuse winner arena 1 and return loser 2.
        let (c, loser1) = pool.alloc_or_publish(bin, slot_bytes, 0, true, 2, 0);
        assert_eq!(loser1, Some(2));
        assert_eq!(c.arena.buffer, 1);
        assert_eq!(c.slot, 1);
        assert_eq!(TEST_STATS.kept.load(Relaxed), ARENA_BYTES);
        assert_eq!(pool.bins[bin].len(), 1);
        let cs = SubSlotCore { arena: c.arena, slot: c.slot, ready_fn: test_started };

        // Exhaust arena 1 and confirm `avail == 0` skips it cleanly and publishes arena 3.
        let mut held = vec![ws, cs];
        while let Some(a) = pool.try_alloc(bin, slot_bytes, 0, true) {
            held.push(SubSlotCore { arena: a.arena, slot: a.slot, ready_fn: test_started });
        }
        assert_eq!(pool.bins[bin][0].avail.load(Acquire), 0);
        let (overflow, loser2) = pool.alloc_or_publish(bin, slot_bytes, 0, true, 3, 0);
        assert!(loser2.is_none());
        assert_eq!(overflow.arena.buffer, 3);
        held.push(SubSlotCore { arena: overflow.arena, slot: overflow.slot, ready_fn: test_started });
        assert_eq!(pool.bins[bin].len(), 2);

        drop(held);
        pool.bins[bin].clear();
        assert_eq!(TEST_STATS.live.load(Relaxed), 0);
        assert_eq!(TEST_STATS.kept.load(Relaxed), 0);
    }

    #[test]
    fn reused_default_slot_queues_nonzero_offset_and_rolls_back_on_failure() {
        static TEST_STATS: ArenaStats = ArenaStats {
            live: AtomicU64::new(0),
            kept: AtomicU64::new(0),
        };
        let mut pool = PoolCore::<u32>::new(&TEST_STATS);
        let (bin, slot_bytes) = class_for(200).unwrap();

        TEST_STARTED.store(5, Relaxed);
        let a0 = pool.push_arena_and_alloc(bin, slot_bytes, 7, 0);
        let (a0, s0) = zero_and_finish_slot(a0, true, test_started, |_, _, _| {
            panic!("fresh slot must not queue zero fill");
        })
        .expect("fresh slot succeeds");
        assert_eq!((a0.slot, a0.offset), (0, 0));

        let a1 = pool.try_alloc(bin, slot_bytes, 4, true).expect("bumps slot 1");
        let (a1, s1) = zero_and_finish_slot(a1, true, test_started, |_, _, _| {
            panic!("fresh slot 1 must not queue zero fill");
        })
        .expect("fresh slot 1 succeeds");
        assert_eq!((a1.slot, a1.offset), (1, slot_bytes));

        // Return slot 1 and verify reuse queues its exact non-zero byte offset.
        drop(s1);
        let reused_ok = pool.try_alloc(bin, slot_bytes, 5, true).expect("reuses slot 1");
        let mut seen = Vec::new();
        let (reused_ok, s1_again) = zero_and_finish_slot(reused_ok, true, test_started, |buf, off, sz| {
            seen.push((*buf, off, sz));
            true
        })
        .expect("reused slot succeeds when zeroing queues");
        assert_eq!(seen, vec![(7, slot_bytes, slot_bytes)]);
        assert_eq!(reused_ok.offset, slot_bytes);

        // If zero queuing fails, allocation returns None and the slot returns safely to the pool.
        drop(s1_again);
        let reused_fail = pool.try_alloc(bin, slot_bytes, 5, true).expect("reuses slot 1 again");
        let mut failed_seen = Vec::new();
        assert!(
            zero_and_finish_slot(reused_fail, true, test_started, |buf, off, sz| {
                failed_seen.push((*buf, off, sz));
                false
            })
            .is_none()
        );
        assert_eq!(failed_seen, vec![(7, slot_bytes, slot_bytes)]);

        drop((a0, a1, reused_ok, s0));
        let retired = pool.sweep(5);
        drop(retired);
        pool.bins[bin].clear();
        assert_eq!(TEST_STATS.live.load(Relaxed), 0);
        assert_eq!(TEST_STATS.kept.load(Relaxed), 0);
    }
}
