//! Report exceptional paths with the existing light frame counters.
//! No logging under queue locks. CPU waits are measured only on the slow paths.
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;

static RETURNED: AtomicU64 = AtomicU64::new(0);
static STALE: AtomicU64 = AtomicU64::new(0);
static ARENA_MAX: AtomicU64 = AtomicU64::new(0);
static FENCE_MAX: AtomicU64 = AtomicU64::new(0);
static READ_MAX: AtomicU64 = AtomicU64::new(0);

pub(super) fn cancelled(bytes: u64) {
    RETURNED.fetch_add(bytes, Relaxed);
}
pub(super) fn stale() {
    STALE.fetch_add(1, Relaxed);
}
pub(super) fn arena(elapsed: Duration) {
    ARENA_MAX.fetch_max(elapsed.as_micros() as u64, Relaxed);
}
pub(crate) fn fence(elapsed: Duration) {
    FENCE_MAX.fetch_max(elapsed.as_micros() as u64, Relaxed);
}
pub(super) fn reader(elapsed: Duration) {
    READ_MAX.fetch_max(elapsed.as_micros() as u64, Relaxed);
}
pub(crate) fn report() {
    let returned_bytes = RETURNED.swap(0, Relaxed);
    let stale = STALE.swap(0, Relaxed);
    let arena_max_us = ARENA_MAX.swap(0, Relaxed);
    let residency_max_us = FENCE_MAX.swap(0, Relaxed);
    let reader_max_us = READ_MAX.swap(0, Relaxed);
    if returned_bytes != 0 || stale != 0 || arena_max_us.max(residency_max_us).max(reader_max_us) >= 1000 {
        tracing::info!(returned_bytes, stale, arena_max_us, residency_max_us, reader_max_us, "ridge_upload");
    }
}
