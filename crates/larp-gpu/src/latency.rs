//! How old the input of a frame is when its picture is presented: from the
//! start of the game tick that read it (after the driver's wait, if any) to
//! the present of the title's own picture, not of one generated before it.
//!
//! The tick's time goes with its frame through the places
//! [`crate::reflex`] numbers frames at, only where [`crate::antilag`] can be:
//! no other card pays for it. What comes after the present (the queue to the
//! screen, the display) is not in it.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Instant;

/// Frames posted and not yet begun that are kept, and samples at most.
const POSTED: usize = 16;
const SAMPLES: usize = 4096;
/// Older than this is a pause or a loading screen, not a frame.
const OLDEST_US: u64 = 1_000_000;

/// A frame's way from its tick to its present, by the time (µs, 0: none).
#[derive(Default)]
struct Way {
    tick: u64,
    flipped: u64,
    built: u64,
    posted: VecDeque<u64>,
    current: u64,
}

impl Way {
    /// The tick has a frame for the render thread (its first flip only).
    fn built(&mut self) {
        if self.tick != 0 && self.flipped != self.tick {
            self.flipped = self.tick;
            self.built = self.tick;
        }
    }

    /// A frame is posted; with a `token` it is an old one shown again.
    fn posted(&mut self, token: u64) {
        let built = std::mem::take(&mut self.built);
        if token == 0 {
            self.posted.push_back(built);
            while self.posted.len() > POSTED {
                self.posted.pop_front();
            }
        }
    }

    fn begun(&mut self) {
        self.current = self.posted.pop_front().unwrap_or(0);
    }
}

static WAY: Mutex<Option<Way>> = Mutex::new(None);
static PRESENTING: AtomicU64 = AtomicU64::new(0);
static TAKEN: Mutex<Vec<u32>> = Mutex::new(Vec::new());

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn way<T: Default>(with: impl FnOnce(&mut Way) -> T) -> T {
    if !crate::antilag::here() {
        return T::default();
    }
    with(held(&WAY).get_or_insert_default())
}

fn now() -> u64 {
    static FIRST: OnceLock<Instant> = OnceLock::new();
    FIRST.get_or_init(Instant::now).elapsed().as_micros() as u64 + 1
}

pub(crate) fn tick_begin() {
    let now = now();
    way(|w| w.tick = now);
}

pub(crate) fn tick_end() {
    way(|w| w.tick = 0);
}

pub(crate) fn frame_built() {
    way(Way::built);
}

pub(crate) fn frame_posted(token: u64) {
    way(|w| w.posted(token));
}

pub(crate) fn submit_begin() {
    way(Way::begun);
}

pub(crate) fn present_begin() {
    PRESENTING.store(way(|w| std::mem::take(&mut w.current)), Relaxed);
}

/// The tick of the frame the title presents now (0: not known).
pub(crate) fn presenting() -> u64 {
    PRESENTING.load(Relaxed)
}

/// The title's own picture of the frame of `tick` is presented.
pub(crate) fn shown(tick: u64) {
    let age = now().saturating_sub(tick);
    if tick != 0 && age < OLDEST_US {
        let mut taken = held(&TAKEN);
        if taken.len() < SAMPLES {
            taken.push(age as u32);
        }
    }
}

/// The frames since the last call, their median and 95th percentile in ms.
pub(crate) fn take() -> Option<(usize, f64, f64)> {
    summary(std::mem::take(&mut *held(&TAKEN)))
}

fn summary(mut us: Vec<u32>) -> Option<(usize, f64, f64)> {
    us.sort_unstable();
    let at = |part: usize| us.get((us.len() * part / 100).min(us.len().saturating_sub(1))).map(|&v| f64::from(v) / 1e3);
    Some((us.len(), at(50)?, at(95)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_present_takes_the_time_of_its_own_frames_tick() {
        let mut w = Way::default();
        // The next tick begins, and builds, before the first frame is begun.
        w.tick = 100;
        w.built();
        w.posted(0);
        w.tick = 200;
        w.built();
        w.posted(0);
        w.begun();
        assert_eq!(w.current, 100);
        w.begun();
        assert_eq!(w.current, 200);
        w.begun();
        assert_eq!(w.current, 0, "a frame no tick built has no time");
    }

    #[test]
    fn a_second_flip_and_a_frame_shown_again_bring_no_time() {
        let mut w = Way { tick: 100, ..Way::default() };
        w.built();
        w.posted(0);
        w.built();
        w.posted(0);
        assert_eq!(w.posted, [100, 0]);
        w.tick = 200;
        w.built();
        w.posted(7);
        assert_eq!(w.posted.len(), 2);
    }

    #[test]
    fn the_summary_is_in_milliseconds() {
        assert_eq!(summary(Vec::new()), None);
        assert_eq!(summary((1..=100).rev().map(|v| v * 1000).collect()), Some((100, 51.0, 96.0)));
    }
}
