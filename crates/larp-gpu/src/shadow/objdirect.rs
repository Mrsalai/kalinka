//! `LARP_OBJECT_DIRECT=1` (opt-in, default off; LarpCity #5707, after Nipeno's
//! `RicerBoy/DropItLikeItsHot#289` design): a buffer object's copy in card
//! memory the CPU maps (`Shadow::uploaded_copy`), written in place at first use
//! and at a write lock's close / open-use submission where that is as safe as
//! the queued upload it replaces. First use adapted from ka1qux/clancy-larp
//! b7352bf0, retaining the cut and copy guards here.
//!
//! **4 KiB Striped Dirty Tracking (`LARP_OBJECT_STRIPED=1`, opt-in, default off):**
//! Large ring/pool buffer objects (such as the two multi-MiB rings kept locked
//! across the render frame) are partitioned into [`STRIPE`] (4 KiB) stripes,
//! each with its own `[last_queued_sub, first_sub_seeing_direct]` marks and a
//! 256-bit `blake3` content hash of the bytes last sent to the GPU. At a close
//! or open-use upload:
//! - Stripes whose title bytes match the last sent `blake3` hash are skipped
//!   (0 PCIe WC writes, 0 staging bytes, 0 GPU `CopyBufferRegion` copies).
//! - Changed stripes whose own marks are free are written directly in place
//!   into the mapped `GPU_UPLOAD` buffer (coalesced into contiguous WC copies).
//! - Only changed stripes whose own marks are busy (or any dirty stripe during
//!   `post_cut`) fall back to sub-range queued `OwnedSend` uploads (`at`, `len`)
//!   cut from a single contiguous staging piece.
//!
//! Write-mark invariant (same as `LARP_HEAP_DIRECT` in `heapfeed/direct.rs`):
//! per-stripe marks order new in-place writes against older host-queued copies
//! (`marks[s][0]`) and against the first host submission that saw the previous
//! in-place write (`marks[s][1]`, plus `post_cut`). Caveat (why this mode is
//! opt-in): if the title modifies a sub-range within a 4 KiB stripe while
//! another sub-range of the same 4 KiB stripe is still being read by an
//! in-flight GPU command list, the in-place WC rewrite of the whole 4 KiB
//! stripe rewrites those neighboring untouched bytes in place; GPU-read safety
//! then relies on the title's own GPU fences / ring-buffer lifetime discipline
//! not sharing a 4 KiB stripe between CPU writes and in-flight GPU reads.
//!
//! Lock order is strictly `Direct::close_lock` -> `OWNED_SENDS` ->
//! `Direct::state` (never inverted). Title memory snapshots and `blake3`
//! hashing run under `Direct::close_lock` *outside* `OWNED_SENDS` so closes
//! on different objects proceed in parallel without blocking the submit thread.
//!
//! PCIe safety: the copy's mapping is write-combined card memory. It is only
//! ever written (title memory is read into a cached thread-local buffer for
//! hashing and copying; never read from the card back, not even by diagnostics:
//! [`check`] excludes direct objects from every read-back path). The
//! write-combining drain after the bytes land is an `SFENCE` on x86-64
//! (cheaper than a full `SeqCst` fence); other architectures keep the `SeqCst`
//! fence.

use std::cell::RefCell;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering::{Relaxed, Release}};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use super::{OWNED_SENDS, OWNED_WAITING, OwnedSend, Shadow};

/// Page-sized stripe granularity for per-subrange marks and dirty-hash tracking (4 KiB).
pub(super) const STRIPE: usize = 4096;

/// A stripe's mark while a queued upload covering it waits for a take.
const PENDING: u64 = u64::MAX;

/// Max retained capacity of the thread-local title snapshot buffer (16 MiB).
const SNAPSHOT_KEEP: usize = 16 << 20;
/// Max retained capacity of the thread-local stripe hash buffer (`SNAPSHOT_KEEP / STRIPE`).
const MAX_HASHES_KEEP: usize = SNAPSHOT_KEEP / STRIPE;

thread_local! {
    /// Reusable cached-RAM buffer for reading and hashing title bytes before
    /// copying dirty stripes to write-combined `GPU_UPLOAD` or staging memory.
    static SNAPSHOT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    /// Reusable stripe-hash buffer populated outside `OWNED_SENDS`.
    static HASHES: RefCell<Vec<blake3::Hash>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn with_snapshot<R>(len: usize, f: impl FnOnce(&mut [u8]) -> R) -> R {
    SNAPSHOT.with(|cell| match cell.try_borrow_mut() {
        Ok(mut buf) => {
            if buf.len() < len {
                buf.resize(len, 0);
            }
            let out = f(&mut buf[..len]);
            if len <= SNAPSHOT_KEEP && buf.capacity() > SNAPSHOT_KEEP {
                buf.truncate(SNAPSHOT_KEEP);
                buf.shrink_to(SNAPSHOT_KEEP);
            }
            out
        }
        Err(_) => {
            let mut buf = vec![0u8; len];
            f(&mut buf)
        }
    })
}

fn with_hashes<R>(count: usize, f: impl FnOnce(&mut [blake3::Hash]) -> R) -> R {
    HASHES.with(|cell| match cell.try_borrow_mut() {
        Ok(mut buf) => {
            if buf.len() < count {
                buf.resize(count, blake3::Hash::from_bytes([0; 32]));
            }
            let out = f(&mut buf[..count]);
            if count <= MAX_HASHES_KEEP && buf.capacity() > MAX_HASHES_KEEP {
                buf.truncate(MAX_HASHES_KEEP);
                buf.shrink_to(MAX_HASHES_KEEP);
            }
            out
        }
        Err(_) => {
            let mut buf = vec![blake3::Hash::from_bytes([0; 32]); count];
            f(&mut buf)
        }
    })
}

/// Cryptographic 256-bit content hash over a stripe (SIMD-accelerated via `blake3`).
#[inline]
pub(super) fn hash_stripe(bytes: &[u8]) -> blake3::Hash {
    blake3::hash(bytes)
}

fn parse_striped(value: Option<&str>) -> bool {
    matches!(
        value.map(str::trim),
        Some(v) if v == "1"
            || v.eq_ignore_ascii_case("on")
            || v.eq_ignore_ascii_case("true")
            || v.eq_ignore_ascii_case("yes")
    )
}

pub(super) fn striped_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = parse_striped(std::env::var("LARP_OBJECT_STRIPED").ok().as_deref());
        if on {
            tracing::info!("buffer objects: striped dirty-tracking enabled (LARP_OBJECT_STRIPED=1)");
        }
        on
    })
}

/// Per-object writer serialization and last-sent stripe content hashes.
pub(super) struct DirectState {
    hashes: Box<[Option<blake3::Hash>]>,
}

impl DirectState {
    /// Updates every stripe's hash from a full-object snapshot (`bytes.len() == len`).
    pub(super) fn record_full(&mut self, bytes: &[u8]) {
        for (s, slot) in self.hashes.iter_mut().enumerate() {
            let start = s * STRIPE;
            if start >= bytes.len() {
                self.hashes[s..].fill(None);
                break;
            }
            let end = (start + STRIPE).min(bytes.len());
            *slot = Some(hash_stripe(&bytes[start..end]));
        }
    }
}

/// What a buffer object's copy in card memory the CPU maps has.
pub(super) struct Direct {
    /// Where the CPU maps the copy's buffer (`len` bytes at least).
    map: usize,
    /// Object length in bytes.
    len: usize,
    /// Per-4KiB-stripe marks: `[last_queued_sub (or PENDING), first_sub_seeing_direct]`.
    marks: Box<[[AtomicU64; 2]]>,
    /// Serializes concurrent `close_striped` calls on the same object so title
    /// snapshots and `blake3` hashing run completely outside `OWNED_SENDS`
    /// without reordering newer/older snapshots.
    /// Lock order: `close_lock` -> `OWNED_SENDS` -> `state` (never inverted).
    close_lock: Mutex<()>,
    /// Held while bytes are written in place (and by the check), so two
    /// closes write in turn. Taken with `OWNED_SENDS` held, in that order only.
    state: Mutex<DirectState>,
}

impl Direct {
    pub(super) fn new(map: *mut u8, len: usize) -> Direct {
        let stripes = len.max(1).div_ceil(STRIPE);
        let marks: Vec<[AtomicU64; 2]> = (0..stripes).map(|_| [AtomicU64::new(0), AtomicU64::new(0)]).collect();
        let hashes = vec![None; stripes].into_boxed_slice();
        Direct {
            map: map as usize,
            len,
            marks: marks.into_boxed_slice(),
            close_lock: Mutex::new(()),
            state: Mutex::new(DirectState { hashes }),
        }
    }

    #[inline]
    fn stripe_range(&self, at: u64, len: u64) -> Range<usize> {
        let n = self.marks.len();
        if n == 0 || len == 0 {
            return 0..0;
        }
        let start = ((at as usize) / STRIPE).min(n);
        let end = (at.saturating_add(len) as usize).div_ceil(STRIPE).min(n);
        start..end.max(start)
    }

    /// Called under OWNED_SENDS. A queued fallback must also take this
    /// lock before reading, so it cannot pass an unfinished first write.
    pub(super) fn lock(&self) -> MutexGuard<'_, DirectState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whole-object reservation (used on first use and when `LARP_OBJECT_STRIPED` is disabled).
    fn reserve_all(&self, finished: u64, cut: u64, post_cut: bool) -> Option<MutexGuard<'_, DirectState>> {
        if post_cut {
            return None;
        }
        for m in &self.marks {
            if !crate::heapfeed::direct_may_write(m[0].load(Relaxed), m[1].load(Relaxed), finished, cut) {
                return None;
            }
        }
        for m in &self.marks {
            m[1].fetch_max(cut + 1, Relaxed);
        }
        Some(self.lock())
    }
}

/// `LARP_OBJECT_DIRECT`: since the last line:
/// - `[0..2]`: closes/bytes written directly in place
/// - `[2..4]`: closes/bytes queued via staging + GPU `CopyBufferRegion`
/// - `[4..6]`: closes fully skipped / unchanged bytes skipped by striped hashing
static COUNTS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];

/// An upload of `shadow` covering `[at, at + len)` was queued (under
/// `OWNED_SENDS`): those stripes are pending until a take.
pub(super) fn queued(shadow: &Shadow, at: u64, len: u64) {
    if let Some(d) = &shadow.object_direct {
        for s in d.stripe_range(at, len) {
            d.marks[s][0].store(PENDING, Relaxed);
        }
    }
}

/// Submission `number` took the queued upload of `shadow` covering
/// `[at, at + len)` (under `OWNED_SENDS`; a take empties the list).
pub(super) fn taken(shadow: &Shadow, at: u64, len: u64, number: u64) {
    if let Some(d) = &shadow.object_direct {
        for s in d.stripe_range(at, len) {
            d.marks[s][0].store(number, Relaxed);
        }
    }
}

/// RAII guard for a single write entered via `direct_write_enter(1)`: guarantees
/// `SFENCE` + `direct_write_done` runs even on unwind so `wait_written` never deadlocks.
struct WriteEpoch(u64);

impl WriteEpoch {
    fn enter() -> Self {
        Self(crate::heapfeed::direct_write_enter(1))
    }
}

impl Drop for WriteEpoch {
    fn drop(&mut self) {
        // Drain write-combined stores before letting the next writer or cut proceed.
        crate::heapfeed::direct_write_done(self.0, 1);
    }
}

/// A whole-object write reserved before the table publishes a new copy, or at
/// close when `LARP_OBJECT_STRIPED` is disabled. A cut cannot pass the reservation until
/// the mapped stores have drained.
pub(super) struct Write<'a> {
    shadow: &'a Arc<Shadow>,
    object: &'a crate::bufobj::Object,
    direct: &'a Direct,
    why: crate::bufobj::Sent,
    // Drop `_epoch` before `writing` (`DirectState` lock) so WC stores drain
    // before the next writer enters.
    _epoch: WriteEpoch,
    writing: MutexGuard<'a, DirectState>,
}

/// Decide under OWNED_SENDS so a cut cannot miss the shared write epoch.
/// At first use the copy is still private, so its own lock is uncontended.
/// None leaves the ordinary queued upload responsible for the bytes.
pub(super) fn begin(shadow: &Arc<Shadow>, why: crate::bufobj::Sent) -> Option<Write<'_>> {
    let direct = shadow.object_direct.as_deref()?;
    let object = shadow.uploaded.as_deref()?;
    let _sends = OWNED_SENDS.lock().unwrap_or_else(|e| e.into_inner());
    let (finished, cut) = (crate::host::finished(), crate::heapfeed::direct_cut());
    let Some(writing) = direct.reserve_all(finished, cut, crate::heapfeed::post_cut()) else {
        if matches!(why, crate::bufobj::Sent::Close) {
            COUNTS[2].fetch_add(1, Relaxed);
            COUNTS[3].fetch_add(shadow.len, Relaxed);
        }
        return None;
    };
    let _epoch = WriteEpoch::enter();
    Some(Write { shadow, object, direct, why, _epoch, writing })
}

impl Write<'_> {
    /// No table or send lock is held over the title read.
    pub(super) fn finish(mut self) {
        #[cfg(feature = "diagnostics")]
        check::written(self.shadow);
        let len = self.shadow.len as usize;
        if striped_enabled() {
            with_snapshot(len, |snap| {
                if !crate::host::read_title(self.object.start as *const u8, snap) {
                    snap.fill(0);
                }
                // SAFETY: the copy is mapped whole and held alive by shadow.
                // The per-copy lock excludes any overlapping writes.
                unsafe {
                    std::ptr::copy_nonoverlapping(snap.as_ptr(), self.direct.map as *mut u8, len);
                }
                self.writing.record_full(snap);
                crate::bufobj::sent(self.object, self.why, snap);
            });
        } else {
            // SAFETY: the copy is mapped whole and held alive by shadow.
            let into = unsafe { std::slice::from_raw_parts_mut(self.direct.map as *mut u8, len) };
            super::write_object(self.object, self.why, into);
        }
        if matches!(self.why, crate::bufobj::Sent::Close) {
            COUNTS[0].fetch_add(1, Relaxed);
            COUNTS[1].fetch_add(self.shadow.len, Relaxed);
        }
    }
}

/// Coalesces sorted stripe indices into contiguous `[start_byte, end_byte)` runs.
fn push_run(runs: &mut Vec<(usize, usize)>, start: usize, end: usize) {
    if let Some(last) = runs.last_mut()
        && last.1 == start
    {
        last.1 = end;
    } else {
        runs.push((start, end));
    }
}

/// Reusable classification buffers for [`Direct::classify_stripes`].
#[derive(Default)]
struct StripePlan {
    direct_stripes: Vec<(usize, blake3::Hash)>,
    queued_stripes: Vec<(usize, blake3::Hash)>,
    direct_runs: Vec<(usize, usize)>,
    queued_runs: Vec<(usize, usize)>,
    skipped_bytes: u64,
    direct_bytes: u64,
    queued_bytes: u64,
}

impl StripePlan {
    fn clear(&mut self) {
        self.direct_stripes.clear();
        self.queued_stripes.clear();
        self.direct_runs.clear();
        self.queued_runs.clear();
        self.skipped_bytes = 0;
        self.direct_bytes = 0;
        self.queued_bytes = 0;
    }
}

/// Maps coalesced queued destination runs `[run_start, run_end)` onto contiguous
/// upload staging sub-ranges `(upload_offset, dest_at, run_len)`.
fn queued_send_ranges(base_offset: u64, queued_runs: &[(usize, usize)]) -> impl Iterator<Item = (u64, u64, u64)> + '_ {
    let mut cursor = 0u64;
    queued_runs.iter().map(move |&(run_start, run_end)| {
        let run_len = (run_end - run_start) as u64;
        let send_offset = base_offset + cursor;
        cursor += run_len;
        (send_offset, run_start as u64, run_len)
    })
}

impl Direct {
    /// Classifies every 4 KiB stripe using precomputed `hashes` (computed
    /// outside `OWNED_SENDS`) into unchanged-skipped, direct in-place WC
    /// writes, or queued sub-range GPU copies without mutating marks or hashes.
    fn classify_stripes_hashed(
        &self,
        state: &DirectState,
        hashes: &[blake3::Hash],
        len: usize,
        finished: u64,
        cut: u64,
        post_cut: bool,
        plan: &mut StripePlan,
    ) {
        plan.clear();
        for s in 0..self.marks.len() {
            let start = s * STRIPE;
            if start >= len {
                break;
            }
            let end = (start + STRIPE).min(len);
            let h = hashes[s];
            if state.hashes[s] == Some(h) {
                plan.skipped_bytes += (end - start) as u64;
                continue;
            }
            let can_direct = !post_cut
                && crate::heapfeed::direct_may_write(
                    self.marks[s][0].load(Relaxed),
                    self.marks[s][1].load(Relaxed),
                    finished,
                    cut,
                );
            if can_direct {
                plan.direct_stripes.push((s, h));
                push_run(&mut plan.direct_runs, start, end);
                plan.direct_bytes += (end - start) as u64;
            } else {
                plan.queued_stripes.push((s, h));
                push_run(&mut plan.queued_runs, start, end);
                plan.queued_bytes += (end - start) as u64;
            }
        }
    }

    #[cfg(test)]
    fn classify_stripes(
        &self,
        state: &DirectState,
        snap: &[u8],
        finished: u64,
        cut: u64,
        post_cut: bool,
        plan: &mut StripePlan,
    ) {
        let len = snap.len();
        let mut hashes = vec![blake3::Hash::from_bytes([0; 32]); self.marks.len()];
        for (s, slot) in hashes.iter_mut().enumerate() {
            let start = s * STRIPE;
            if start >= len {
                break;
            }
            let end = (start + STRIPE).min(len);
            *slot = hash_stripe(&snap[start..end]);
        }
        self.classify_stripes_hashed(state, &hashes, len, finished, cut, post_cut, plan);
    }
}

/// Copies coalesced queued runs from `snap` into a contiguous staging cut at
/// `data` / `offset` and appends one [`OwnedSend`] per run, marking only the
/// first run (`i == 0`) as owning the staging piece and destination copy.
#[allow(clippy::too_many_arguments)]
fn push_queued_runs<C: Clone, U: Clone>(
    out: &mut Vec<OwnedSend<C, U>>,
    copy: &C,
    dst_at: u64,
    upload: &U,
    offset: u64,
    data: *mut u8,
    arena: Option<usize>,
    snap: &[u8],
    queued_runs: &[(usize, usize)],
) {
    for (i, (send_offset, at, run_len)) in queued_send_ranges(offset, queued_runs).enumerate() {
        let cursor = (send_offset - offset) as usize;
        // SAFETY: `data` points to a staging cut holding all `queued_runs` bytes;
        // `cursor + run_len` stays inside the cut and `at + run_len <= snap.len()`.
        unsafe {
            std::ptr::copy_nonoverlapping(
                snap.as_ptr().add(at as usize),
                data.add(cursor),
                run_len as usize,
            );
        }
        out.push(OwnedSend {
            copy: copy.clone(),
            upload: upload.clone(),
            dst_at,
            offset: send_offset,
            at,
            len: run_len,
            arena,
            owns_piece: i == 0,
        });
    }
}

/// Striped dirty-tracked close/open-use upload for a `LARP_OBJECT_DIRECT`
/// buffer object. Returns `true` when handled (skip, direct, queued sub-ranges,
/// or OOM reported); returns `false` if this shadow is not a direct object or
/// `LARP_OBJECT_STRIPED` is disabled.
pub(super) fn close_striped(shadow: &Arc<Shadow>) -> bool {
    if !striped_enabled() {
        return false;
    }
    let (Some(direct), Some(object)) = (shadow.object_direct.as_deref(), shadow.uploaded.as_deref()) else {
        return false;
    };
    let len = shadow.len as usize;
    debug_assert_eq!(len, direct.len);
    let mut made: Option<crate::staging::Made> = None;

    // Serialize closes on this object ONLY (`close_lock` -> `OWNED_SENDS` ->
    // `state`) so title reads and `blake3` hashing stay completely outside
    // `OWNED_SENDS` while remaining ordered per object.
    let _close = direct.close_lock.lock().unwrap_or_else(|e| e.into_inner());

    with_snapshot(len, |snap| {
        with_hashes(direct.marks.len(), |hashes| {
            if !crate::host::read_title(object.start as *const u8, snap) {
                snap.fill(0);
            }
            for (s, slot) in hashes.iter_mut().enumerate() {
                let start = s * STRIPE;
                if start >= len {
                    break;
                }
                let end = (start + STRIPE).min(len);
                *slot = hash_stripe(&snap[start..end]);
            }

            let mut plan = StripePlan::default();

            loop {
                let mut sends = OWNED_SENDS.lock().unwrap_or_else(|e| e.into_inner());
                let mut state = direct.lock();
                let (finished, cut, post_cut) =
                    (crate::host::finished(), crate::heapfeed::direct_cut(), crate::heapfeed::post_cut());

                direct.classify_stripes_hashed(&state, hashes, len, finished, cut, post_cut, &mut plan);

                // Cut one contiguous staging piece for all queued runs BEFORE
                // mutating any marks or hashes so an arena-growth retry is atomic.
                if plan.queued_bytes > 0 {
                    match sends.staging.cut_from(plan.queued_bytes, &mut made) {
                        Ok(piece) => {
                            let crate::staging::Piece { buffer: upload, offset, data, arena } = piece;
                            push_queued_runs(
                                &mut sends.sends,
                                shadow,
                                shadow.base_offset(),
                                &upload,
                                offset,
                                data,
                                arena,
                                snap,
                                &plan.queued_runs,
                            );
                            for &(s, h) in &plan.queued_stripes {
                                direct.marks[s][0].store(PENDING, Relaxed);
                                state.hashes[s] = Some(h);
                            }
                            OWNED_WAITING.store(true, Release);
                        }
                        Err(want) => {
                            drop(state);
                            drop(sends);
                            drop(made.take());
                            match want.make_for_close() {
                                Some(m) => {
                                    made = Some(m);
                                    continue;
                                }
                                None => {
                                    super::no_upload(shadow);
                                    return;
                                }
                            }
                        }
                    }
                }

                // Publish direct-stripe marks & hashes and enter the write epoch
                // under `OWNED_SENDS`, then drop `OWNED_SENDS` before WC PCIe copies
                // and `bufobj::sent`.
                if plan.direct_bytes > 0 {
                    for &(s, h) in &plan.direct_stripes {
                        direct.marks[s][1].fetch_max(cut + 1, Relaxed);
                        state.hashes[s] = Some(h);
                    }
                    let epoch = WriteEpoch::enter();
                    drop(sends);
                    drop(made);
                    #[cfg(feature = "diagnostics")]
                    check::written(shadow);
                    for &(run_start, run_end) in &plan.direct_runs {
                        // SAFETY: `direct.map` maps `len` bytes and `state` serializes writers.
                        unsafe {
                            std::ptr::copy_nonoverlapping(
                                snap.as_ptr().add(run_start),
                                (direct.map + run_start) as *mut u8,
                                run_end - run_start,
                            );
                        }
                    }
                    drop(epoch);
                    crate::bufobj::sent(object, crate::bufobj::Sent::Close, snap);
                    drop(state);
                } else {
                    drop(sends);
                    drop(made);
                    crate::bufobj::sent(object, crate::bufobj::Sent::Close, snap);
                    drop(state);
                }

                // Telemetry: track exact byte totals across direct, queued, and unchanged-skipped.
                if plan.skipped_bytes > 0 {
                    COUNTS[5].fetch_add(plan.skipped_bytes, Relaxed);
                }
                if plan.direct_bytes > 0 {
                    COUNTS[0].fetch_add(1, Relaxed);
                    COUNTS[1].fetch_add(plan.direct_bytes, Relaxed);
                }
                if plan.queued_bytes > 0 {
                    COUNTS[2].fetch_add(1, Relaxed);
                    COUNTS[3].fetch_add(plan.queued_bytes, Relaxed);
                }
                if plan.direct_bytes == 0 && plan.queued_bytes == 0 {
                    COUNTS[4].fetch_add(1, Relaxed);
                }
                return;
            }
        });
    });
    true
}

/// Diagnostics, `LARP_OBJECT_DIRECT`: buffer objects' copies written in
/// place. Never reads the card back: the copies sit in write-combined card
/// memory, and a CPU read of them would crawl over PCIe, so direct objects
/// are excluded from every read-back and only their guard conditions are
/// re-checked here. Up to [`check::EACH`] copies a submission, in turn.
#[cfg(feature = "diagnostics")]
pub(crate) mod check {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    use std::sync::{Arc, Mutex, Weak};

    use super::Shadow;

    /// Copies written in place checked a submission at most.
    pub(crate) const EACH: usize = 16;

    /// The copies written in place so far, by address.
    static COPIES: Mutex<Vec<(usize, Weak<Shadow>)>> = Mutex::new(Vec::new());
    static NEXT: AtomicU64 = AtomicU64::new(0);
    /// Since the last line: re-checked, passed over (a lock open, left, or an
    /// upload pending); direct copies are never read back over PCIe.
    static COUNTS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

    /// `shadow` was written in place: watched from now on.
    pub(super) fn written(shadow: &Arc<Shadow>) {
        let at = Arc::as_ptr(shadow) as usize;
        let mut copies = COPIES.lock().unwrap_or_else(|e| e.into_inner());
        if !copies.iter().any(|(a, w)| *a == at && w.strong_count() > 0) {
            copies.retain(|(_, w)| w.strong_count() > 0);
            copies.push((at, Arc::downgrade(shadow)));
        }
    }

    /// At a submission: the next copies' guard conditions re-checked. The
    /// card's bytes are deliberately NOT read: write-combined card memory
    /// must never be read back over PCIe ([`super`]).
    pub(crate) fn sweep() {
        let picked: Vec<Arc<Shadow>> = {
            let copies = COPIES.lock().unwrap_or_else(|e| e.into_inner());
            if copies.is_empty() {
                return;
            }
            let from = NEXT.fetch_add(EACH as u64, Relaxed) as usize;
            (0..EACH.min(copies.len())).filter_map(|k| copies[(from + k) % copies.len()].1.upgrade()).collect()
        };
        let finished = crate::host::finished();
        for copy in picked {
            let (Some(object), Some(d)) = (&copy.uploaded, &copy.object_direct) else { continue };
            let pending = d.marks.iter().any(|m| m[0].load(Relaxed) > finished);
            // Under its lock, so a close writing in place meanwhile is
            // ordered against this look: the guards it decided by still hold.
            let _writing = d.lock();
            if object.lock_open() || !object.in_class() || pending {
                COUNTS[1].fetch_add(1, Relaxed);
                continue;
            }
            COUNTS[0].fetch_add(1, Relaxed);
        }
    }

    /// The line, since the last one.
    pub(super) fn line() {
        let [checked, passed] = std::array::from_fn(|i| COUNTS[i].swap(0, Relaxed));
        if checked + passed > 0 {
            tracing::debug!(
                "buffer objects' copies written in place (LARP_OBJECT_DIRECT): {checked} re-checked, \
                 {passed} passed over (a lock open, left the class or an upload pending); never read back over PCIe"
            );
        }
    }
}

/// `LARP_OBJECT_DIRECT`'s line with the frame line, when in use.
pub(crate) fn line(frames: f64) {
    if !crate::bufobj::direct_wanted() {
        return;
    }
    #[cfg(feature = "diagnostics")]
    check::line();
    let c: [u64; 6] = std::array::from_fn(|i| COUNTS[i].swap(0, Relaxed));
    let total_bytes = c[1] + c[3] + c[5];
    let dirty_bytes = c[1] + c[3];
    let direct_of_dirty_pct = if dirty_bytes == 0 {
        0.0
    } else {
        100.0 * c[1] as f64 / dirty_bytes as f64
    };
    let skipped_pct = if total_bytes == 0 {
        0.0
    } else {
        100.0 * c[5] as f64 / total_bytes as f64
    };
    tracing::info!(
        "buffer objects at closes (LARP_OBJECT_DIRECT=1) per frame: in-place {:.1} ({:.2} MB, {:.1}% of dirty), \
         unchanged skipped {:.1} whole ({:.2} MB, {:.1}% of total), queued GPU copy {:.1} ({:.2} MB)",
        c[0] as f64 / frames,
        c[1] as f64 / 1e6 / frames,
        direct_of_dirty_pct,
        c[4] as f64 / frames,
        c[5] as f64 / 1e6 / frames,
        skipped_pct,
        c[2] as f64 / frames,
        c[3] as f64 / 1e6 / frames,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mapped_first_write_serializes_closes_and_marks_the_next_cut() {
        let mut byte = 0u8;
        let direct = Direct::new(&raw mut byte, 1);
        let first = direct.reserve_all(8, 10, false).expect("the new mapping has no pending copies");
        assert_eq!(direct.marks[0][1].load(Relaxed), 11);
        assert!(direct.state.try_lock().is_err());
        drop(first);
        // A later close before the cut can replace the same bytes. Once
        // the cut has seen them, the GPU must finish before the next one.
        assert!(direct.reserve_all(8, 10, false).is_some());
        assert!(direct.reserve_all(10, 11, false).is_none());
        assert!(direct.reserve_all(11, 11, false).is_some());
        assert_eq!(direct.marks[0][1].load(Relaxed), 12);
    }

    #[test]
    fn mapped_first_write_falls_back_across_a_cut_or_queued_copy() {
        let mut byte = 0u8;
        let direct = Direct::new(&raw mut byte, 1);
        assert!(direct.reserve_all(8, 10, true).is_none());
        direct.marks[0][0].store(PENDING, Relaxed);
        assert!(direct.reserve_all(8, 10, false).is_none());
        direct.marks[0][0].store(11, Relaxed);
        assert!(direct.reserve_all(10, 11, false).is_none());
        assert_eq!(direct.marks[0][1].load(Relaxed), 0);
        assert!(direct.reserve_all(11, 11, false).is_some());
        assert_eq!(direct.marks[0][1].load(Relaxed), 12);
    }

    #[test]
    fn striped_marks_and_hashes_isolate_independent_ring_slices() {
        assert!(!parse_striped(None));
        assert!(!parse_striped(Some("")));
        assert!(!parse_striped(Some("0")));
        assert!(!parse_striped(Some("off")));
        assert!(!parse_striped(Some("false")));
        assert!(parse_striped(Some("1")));
        assert!(parse_striped(Some(" 1 ")));
        assert!(parse_striped(Some("on")));
        assert!(parse_striped(Some("TRUE")));
        assert!(parse_striped(Some("yes")));

        // 3 stripes (12 KiB) simulating a 3-slice ring buffer object.
        let mut backing = vec![0u8; 3 * STRIPE];
        let direct = Direct::new(backing.as_mut_ptr(), backing.len());
        assert_eq!(direct.marks.len(), 3);
        assert_eq!(direct.stripe_range(0, STRIPE as u64), 0..1);
        assert_eq!(direct.stripe_range(STRIPE as u64, STRIPE as u64), 1..2);
        assert_eq!(direct.stripe_range(STRIPE as u64 + 100, STRIPE as u64), 1..3);
        // Edge cases: zero length and offset past end clamp cleanly.
        assert_eq!(direct.stripe_range(0, 0), 0..0);
        assert_eq!(direct.stripe_range(10 * STRIPE as u64, STRIPE as u64), 3..3);

        // Busy stripe 0 must not block direct write on stripe 1.
        direct.marks[0][1].store(11, Relaxed);
        assert!(!crate::heapfeed::direct_may_write(
            direct.marks[0][0].load(Relaxed),
            direct.marks[0][1].load(Relaxed),
            10,
            11,
        ));
        assert!(crate::heapfeed::direct_may_write(
            direct.marks[1][0].load(Relaxed),
            direct.marks[1][1].load(Relaxed),
            10,
            11,
        ));

        // 256-bit blake3 hash detects single-bit changes anywhere in a stripe, and
        // `DirectState::record_full` tracks each stripe independently.
        let mut slice = vec![0x5Au8; 2 * STRIPE + 123];
        let mut st = direct.lock();
        st.record_full(&slice);
        assert_eq!(st.hashes[0], Some(hash_stripe(&slice[..STRIPE])));
        assert_eq!(st.hashes[1], Some(hash_stripe(&slice[STRIPE..2 * STRIPE])));
        assert_eq!(st.hashes[2], Some(hash_stripe(&slice[2 * STRIPE..])));
        slice[STRIPE + 7] ^= 1;
        assert_eq!(st.hashes[0], Some(hash_stripe(&slice[..STRIPE])));
        assert_ne!(st.hashes[1], Some(hash_stripe(&slice[STRIPE..2 * STRIPE])));
        assert_eq!(st.hashes[2], Some(hash_stripe(&slice[2 * STRIPE..])));
        drop(st);

        // Contiguous runs coalesce cleanly while disjoint runs stay separate.
        let mut runs = Vec::new();
        push_run(&mut runs, 0, STRIPE);
        push_run(&mut runs, STRIPE, 2 * STRIPE);
        push_run(&mut runs, 3 * STRIPE, 3 * STRIPE + 512);
        assert_eq!(runs, vec![(0, 2 * STRIPE), (3 * STRIPE, 3 * STRIPE + 512)]);
    }

    #[test]
    fn classify_stripes_routes_post_cut_and_busy_stripes_to_coalesced_queued_sends() {
        // 5 stripes (4 full 4 KiB stripes + 512 B partial tail).
        let len = 4 * STRIPE + 512;
        let mut backing = vec![0u8; len];
        let direct = Direct::new(backing.as_mut_ptr(), len);
        let mut snap = vec![0x11u8; len];
        {
            let mut st = direct.lock();
            st.record_full(&snap);
        }

        // Modify stripes 0, 1, 3, 4 (leaving stripe 2 unchanged).
        snap[10] ^= 0xFF;
        snap[STRIPE + 20] ^= 0xFF;
        snap[3 * STRIPE + 30] ^= 0xFF;
        snap[4 * STRIPE + 40] ^= 0xFF;

        // Mark stripe 0 as PENDING queued copy, stripe 1 as InFlight direct,
        // stripe 3 and 4 as free (marks = [0, 0]).
        direct.marks[0][0].store(PENDING, Relaxed);
        direct.marks[1][1].store(11, Relaxed);

        let st = direct.lock();
        let mut plan = StripePlan::default();

        // Normal (post_cut = false): stripe 2 skipped; 0 & 1 coalesced into one
        // queued run; 3 & 4 coalesced into one direct run.
        direct.classify_stripes(&st, &snap, 10, 11, false, &mut plan);
        assert_eq!(plan.skipped_bytes, STRIPE as u64);
        assert_eq!(plan.queued_runs, vec![(0, 2 * STRIPE)]);
        assert_eq!(plan.queued_bytes, (2 * STRIPE) as u64);
        assert_eq!(plan.direct_runs, vec![(3 * STRIPE, len)]);
        assert_eq!(plan.direct_bytes, (STRIPE + 512) as u64);

        // Post-cut (post_cut = true): EVERY dirty stripe is forced to queued
        // (zero direct writes), while unchanged stripe 2 stays skipped and the
        // two disjoint dirty runs produce exact contiguous staging offsets.
        direct.classify_stripes(&st, &snap, 10, 11, true, &mut plan);
        assert_eq!(plan.skipped_bytes, STRIPE as u64);
        assert_eq!(plan.direct_bytes, 0);
        assert!(plan.direct_runs.is_empty());
        assert_eq!(plan.queued_runs, vec![(0, 2 * STRIPE), (3 * STRIPE, len)]);
        assert_eq!(plan.queued_bytes, (3 * STRIPE + 512) as u64);

        let sends: Vec<(u64, u64, u64)> = queued_send_ranges(1024, &plan.queued_runs).collect();
        assert_eq!(
            sends,
            vec![
                (1024, 0, (2 * STRIPE) as u64),
                (1024 + (2 * STRIPE) as u64, (3 * STRIPE) as u64, (STRIPE + 512) as u64),
            ]
        );
    }

    #[test]
    fn record_full_clears_all_trailing_stripe_hashes() {
        let mut backing = vec![0u8; 4 * STRIPE];
        let direct = Direct::new(backing.as_mut_ptr(), backing.len());
        let full = vec![0xAAu8; 4 * STRIPE];
        let mut st = direct.lock();
        st.record_full(&full);
        assert!(st.hashes.iter().all(Option::is_some));
        // Recording a shorter slice must clear EVERY trailing slot, not just slot 1.
        st.record_full(&full[..STRIPE]);
        assert!(st.hashes[0].is_some());
        assert_eq!(st.hashes[1], None);
        assert_eq!(st.hashes[2], None);
        assert_eq!(st.hashes[3], None);
    }

    #[test]
    fn multi_run_queued_send_ownership_marks_only_first_run() {
        let runs = [(0usize, STRIPE), (2 * STRIPE, 3 * STRIPE), (5 * STRIPE, 6 * STRIPE)];
        let mut snap = vec![0u8; 6 * STRIPE];
        snap[0..STRIPE].fill(0x11);
        snap[2 * STRIPE..3 * STRIPE].fill(0x22);
        snap[5 * STRIPE..6 * STRIPE].fill(0x33);

        let exercise = |arena: Option<usize>, base_offset: u64, sub: u64| {
            let mut staging_buf = vec![0u8; 3 * STRIPE];
            let mut out: Vec<OwnedSend<u32, u32>> = Vec::new();
            push_queued_runs(
                &mut out,
                &77u32,
                0x200,
                &99u32,
                base_offset,
                staging_buf.as_mut_ptr(),
                arena,
                &snap,
                &runs,
            );
            assert_eq!(out.len(), 3);
            assert_eq!(&staging_buf[0..STRIPE], &vec![0x11u8; STRIPE][..]);
            assert_eq!(&staging_buf[STRIPE..2 * STRIPE], &vec![0x22u8; STRIPE][..]);
            assert_eq!(&staging_buf[2 * STRIPE..3 * STRIPE], &vec![0x33u8; STRIPE][..]);

            // Seed `waiting = 2` so a bug that decrements on all 3 runs drops
            // `waiting` to 0 instead of 1 (not masked by `saturating_sub`).
            let mut staging = crate::staging::Staging::for_test_with_arena(0u32, 2);
            let mut taken_runs: Vec<(u64, u64)> = Vec::new();
            let drained = crate::shadow::take_owned_sends(out, &mut staging, sub, |send| {
                taken_runs.push((send.at, send.len));
            });
            assert_eq!(
                taken_runs,
                vec![
                    (0, STRIPE as u64),
                    ((2 * STRIPE) as u64, STRIPE as u64),
                    ((5 * STRIPE) as u64, STRIPE as u64),
                ]
            );

            let mut retired_uploads = Vec::new();
            let mut retired_copies = Vec::new();
            for send in drained {
                send.retire_with(|u| retired_uploads.push(u), |c| retired_copies.push(c));
            }
            (
                staging.arena_waiting(0),
                staging.arena_sent_in(0),
                retired_uploads,
                retired_copies,
            )
        };

        // Shared arena: 1 `staging.taken` decrement (2 -> 1), 0 upload buffer
        // retirements, and 1 copy retirement across 3 disjoint runs.
        let (waiting, sent_in, retired_uploads, retired_copies) = exercise(Some(0), 128, 42);
        assert_eq!(waiting, 1, "shared arena must decrement waiting once per cut");
        assert_eq!(sent_in, 42);
        assert!(retired_uploads.is_empty(), "shared arena must not retire upload buffer");
        assert_eq!(retired_copies, vec![77u32], "copy must be retired once per cut");

        // Dedicated upload: 0 arena decrements (stays 2), 1 dedicated upload
        // retirement, and 1 copy retirement across 3 disjoint runs.
        let (waiting, sent_in, retired_uploads, retired_copies) = exercise(None, 0, 43);
        assert_eq!(waiting, 2, "dedicated upload must not decrement arena waiting");
        assert_eq!(sent_in, 0);
        assert_eq!(retired_uploads, vec![99u32], "dedicated upload must be retired once per cut");
        assert_eq!(retired_copies, vec![77u32], "copy must be retired once per cut");
    }
}
