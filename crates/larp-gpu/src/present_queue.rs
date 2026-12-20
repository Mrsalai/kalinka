//! How many presents may be in the air at once: the layer's pre-rendered
//! frames setting (`prerender_frames`), and whether a frame over that limit
//! waits for one to land or is dropped instead (`drop_extra_frames`).
//!
//! Presents are sent ahead ([`crate::host::late`]): the copy and planes of
//! each present run as a flight of their own, not waited for. The title can
//! therefore run ahead of the card: every present it makes adds a flight,
//! and what is on the screen falls a frame or more behind the input the
//! title has already taken. A limit of N holds at most N of those flights in
//! the air: the present waits for the oldest to land before sending its own
//! (the delay the input now has is at most what N frames take), or, with
//! `drop_extra_frames`, is not shown at all (the screen keeps the last
//! picture; the frame is lost).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// `prerender_frames`: 0 no limit (default), 1 to 4 presents in the air.
static PRERENDER: AtomicU32 = AtomicU32::new(0);
/// `drop_extra_frames`: a present over the limit is dropped, not held.
static DROP_EXTRA: AtomicBool = AtomicBool::new(false);

/// Sets the limit; `None` or 0 is no limit.
pub fn set_prerender(frames: Option<u32>) {
    PRERENDER.store(frames.unwrap_or(0).min(4), Ordering::Relaxed);
}

/// The limit: 0 no limit, else 1 to 4.
pub fn prerender() -> u32 {
    PRERENDER.load(Ordering::Relaxed)
}

/// Sets whether a present over the limit is dropped.
pub fn set_drop_extra(on: bool) {
    DROP_EXTRA.store(on, Ordering::Relaxed);
}

/// Whether a present over the limit is dropped.
pub fn drop_extra() -> bool {
    DROP_EXTRA.load(Ordering::Relaxed)
}

/// The fence that leaves room for one more present under the current limit.
pub(crate) fn wait_fence(flights: impl Iterator<Item = u64>, finished: u64, limit: u32) -> Option<u64> {
    if limit == 0 {
        return None;
    }
    let mut pending: Vec<_> = flights.filter(|&fence| fence > finished).collect();
    let index = pending.len().checked_sub(limit as usize)?;
    Some(*pending.select_nth_unstable(index).1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lowering_the_limit_waits_for_enough_flights_to_land() {
        let flights = [30, 10, 40, 20];
        assert_eq!(wait_fence(flights.into_iter(), 10, 1), Some(40));
        assert_eq!(wait_fence(flights.into_iter(), 10, 2), Some(30));
        assert_eq!(wait_fence(flights.into_iter(), 10, 3), Some(20));
        assert_eq!(wait_fence(flights.into_iter(), 10, 4), None);
        assert_eq!(wait_fence(flights.into_iter(), 10, 0), None);
    }

    #[test]
    fn the_limit_is_zero_or_one_to_four() {
        set_prerender(None);
        assert_eq!(prerender(), 0);
        set_prerender(Some(0));
        assert_eq!(prerender(), 0);
        for n in 1..=4 {
            set_prerender(Some(n));
            assert_eq!(prerender(), n);
        }
        set_prerender(Some(9));
        assert_eq!(prerender(), 4);
        set_prerender(None);
    }

    #[test]
    fn dropping_is_off_by_default_and_switches() {
        set_drop_extra(true);
        assert!(drop_extra());
        set_drop_extra(false);
        assert!(!drop_extra());
    }
}
