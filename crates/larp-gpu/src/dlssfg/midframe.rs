//! Single-queue FSR pacing, adapted from brutalizer69's GPU-work midpoint
//! controller (https://github.com/larpcity/larp/pull/5629).
//! The title can submit most of a frame before the CPU timer fires. Place
//! the kept picture between batches and learn the split from fence progress.

use std::collections::VecDeque;
use std::sync::atomic::{
    AtomicUsize,
    Ordering::{Acquire, Relaxed, Release},
};
use std::time::{Duration, Instant};

pub(super) const POLL: Duration = Duration::from_micros(500);

// The submission path only counts while FSR is active. Zero means that
// we're learning the next frame's size but have no picture to inject.
const OFF: usize = usize::MAX;
pub(super) struct Batches {
    target: AtomicUsize,
    lists: AtomicUsize,
}

impl Batches {
    pub(super) const fn new() -> Self {
        Self {
            target: AtomicUsize::new(OFF),
            lists: AtomicUsize::new(0),
        }
    }

    pub(super) fn set_active(&self, active: bool) {
        self.lists.store(0, Relaxed);
        self.target.store(if active { 0 } else { OFF }, Release);
    }

    pub(super) fn begin_frame(&self) -> usize {
        self.arm(0);
        self.lists.swap(0, Relaxed)
    }

    pub(super) fn arm(&self, target: usize) {
        self.target.store(target, Release);
    }

    pub(super) fn submitted(&self, count: usize) -> bool {
        let target = self.target.load(Acquire);
        if count == 0 || target == OFF {
            return false;
        }
        let before = self.lists.fetch_add(count, Relaxed);
        target > before && target - before <= count
    }

    // Recheck both values under PRESENTING. The worker may have claimed
    // this picture, or the title may already have started a new frame.
    pub(super) fn reached(&self) -> bool {
        let target = self.target.load(Acquire);
        target != OFF && target != 0 && self.lists.load(Relaxed) >= target
    }
}

#[derive(Clone, Copy)]
enum Picture {
    Generated,
    Injected,
}

pub(super) struct Pacer {
    lists: f64,
    split: f64,
    pending: VecDeque<(u64, Picture)>,
    generated: Option<Instant>,
    injected: Option<Instant>,
    // Generated copy's fence, CPU entry, and the expected half interval.
    anchor: Option<(u64, Instant, Duration)>,
    fallback: Option<Instant>,
}

impl Pacer {
    pub(super) fn new() -> Self {
        Self {
            lists: 0.0,
            split: 0.5,
            pending: VecDeque::new(),
            generated: None,
            injected: None,
            anchor: None,
            fallback: None,
        }
    }

    pub(super) fn target(&mut self, lists: usize, each: u32) -> usize {
        if each != 1 || lists < 4 {
            self.lists = 0.0;
            return 0;
        }
        self.lists = if self.lists == 0.0 {
            lists as f64
        } else {
            0.85 * self.lists + 0.15 * lists as f64
        };
        (self.lists * self.split).round().max(1.0) as usize
    }

    pub(super) fn interrupt(&mut self) {
        self.pending.clear();
        self.generated = None;
        self.injected = None;
        self.anchor = None;
        self.fallback = None;
    }

    pub(super) fn start(&mut self, fence: u64, entered: Instant, due: Instant) {
        // Never train on a partial pair if the observer fell behind.
        if self.pending.len() >= 12 {
            self.interrupt();
        }
        self.pending.push_back((fence, Picture::Generated));
        let half = due.saturating_duration_since(entered);
        self.anchor = Some((fence, entered, half));
        // Bound the timer even if no more submissions or fences arrive.
        self.fallback = due.checked_add(half);
    }

    pub(super) fn injected(&mut self, fence: u64) {
        self.pending.push_back((fence, Picture::Injected));
        self.anchor = None;
        self.fallback = None;
    }

    pub(super) fn deadline(&self, due: Instant) -> Instant {
        self.fallback.unwrap_or(due)
    }

    pub(super) fn observing(&self) -> bool {
        !self.pending.is_empty()
    }

    /// True if the current queue drained early enough to prefer the timer.
    pub(super) fn observe(&mut self, done: u64, now: Instant) -> bool {
        let mut shallow = false;
        if let Some((fence, entered, half)) = self.anchor
            && done >= fence
        {
            self.anchor = None;
            shallow = now.saturating_duration_since(entered) < half / 2;
            if shallow {
                self.fallback = None;
            } else if let Some(safety) = now.checked_add(half) {
                self.fallback = self.fallback.map(|limit| limit.min(safety));
            }
        }
        while self
            .pending
            .front()
            .is_some_and(|&(value, _)| value <= done)
        {
            match self.pending.pop_front().unwrap().1 {
                Picture::Injected => self.injected = Some(now),
                Picture::Generated => {
                    if let (Some(start), Some(mid)) = (self.generated, self.injected.take()) {
                        let first = mid.saturating_duration_since(start).as_secs_f64();
                        let second = now.saturating_duration_since(mid).as_secs_f64();
                        let total = first + second;
                        // Reject coalesced observations and discontinuities.
                        if first >= 0.0001 && second >= 0.0001 && (0.004..=0.150).contains(&total) {
                            let error = (first / total - 0.5).clamp(-0.2, 0.2);
                            self.split = (self.split - 0.1 * error).clamp(0.1, 0.9);
                        }
                    }
                    self.generated = Some(now);
                }
            }
        }
        shallow
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_crossing_can_claim_and_rechecks_after_lock() {
        let b = Batches::new();
        assert!(!b.submitted(500));
        b.set_active(true);
        assert_eq!(b.begin_frame(), 0);
        b.arm(8);
        assert!(!b.submitted(0));
        assert!(!b.submitted(6));
        assert!(b.submitted(4));
        assert!(b.reached());
        assert!(!b.submitted(5));
        b.arm(0); // timer wins before the submission thread gets the lock
        assert!(!b.reached());
        assert_eq!(b.begin_frame(), 15);
        b.arm(8);
        assert!(!b.reached());
        b.set_active(false);
        assert!(!b.submitted(16));
    }

    #[test]
    fn tiny_frames_and_other_multipliers_do_not_arm() {
        let mut p = Pacer::new();
        assert_eq!(p.target(120, 1), 60);
        assert_eq!(p.target(80, 1), 57);
        assert_eq!(p.target(2, 1), 0);
        assert_eq!(p.target(120, 0), 0);
        assert_eq!(p.target(120, 2), 0);
        assert_eq!(p.target(32, 1), 16);
    }

    #[test]
    fn fallback_is_bounded_and_shallow_queues_keep_the_cpu_timer() {
        let t = Instant::now();
        let ms = Duration::from_millis;
        let due = t + ms(10);
        let mut p = Pacer::new();
        p.start(1, t, due);
        assert_eq!(p.deadline(due), t + ms(20));
        assert!(!p.observe(0, t + ms(2)));
        assert!(p.observe(1, t + ms(3)));
        assert_eq!(p.deadline(due), due);
        p.interrupt();
        p.start(2, t, due);
        assert!(!p.observe(2, t + ms(7)));
        assert_eq!(p.deadline(due), t + ms(17));
        p.interrupt();
        assert!(!p.observing());
        assert_eq!(p.deadline(due), due);
    }

    #[test]
    fn follows_variable_frame_times_and_clamps_both_directions() {
        let mut p = Pacer::new();
        let mut t = Instant::now();
        let ms = Duration::from_millis;
        for i in 0..100 {
            let frame = if i % 2 == 0 { 20 } else { 32 };
            p.start(i * 2, t, t + ms(frame / 2));
            p.observe(i * 2, t);
            if i == 30 {
                assert_eq!(p.split, 0.1);
            }
            p.injected(i * 2 + 1);
            let delay = if i < 30 { frame * 3 / 4 } else { frame / 4 };
            p.observe(i * 2 + 1, t + ms(delay));
            t += ms(frame);
        }
        assert_eq!(p.split, 0.9);
    }

    #[test]
    fn ignore_coalesced_fences_timer_claims_and_hitches() {
        let mut p = Pacer::new();
        let t = Instant::now();
        let ms = Duration::from_millis;
        p.start(1, t, t + ms(10));
        p.injected(2);
        p.observe(2, t + ms(15));
        p.start(3, t + ms(20), t + ms(30));
        p.observe(3, t + ms(20));
        p.injected(4);
        p.observe(4, t + ms(25));
        p.start(5, t + ms(400), t + ms(410));
        p.observe(5, t + ms(400));
        p.interrupt(); // CPU timer or title claimed this pair
        p.start(6, t + ms(420), t + ms(430));
        p.observe(6, t + ms(420));
        assert_eq!(p.split, 0.5);
    }
}
