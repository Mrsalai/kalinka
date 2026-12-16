//! When the pictures of frame generation go to the screen
//! ([`crate::dlssfg`], with [`crate::showqueue`]): plain arithmetic over
//! times, no card in it.
//!
//! The card's clock, as AMD's own swap chain keeps: a frame's generated
//! picture is due once the card has finished it, its others at even steps
//! of the time between such finishes behind it. The title's present is no
//! such clock: on a card a frame behind, its calls run ahead by as much.

use std::time::{Duration, Instant};

/// A time between two finishes longer than this is a stop (a loading, a
/// menu), not a frame time.
const STOP: Duration = Duration::from_millis(200);

pub(crate) struct Pace {
    /// The last frame's finish and the mean time between finishes.
    finished: Option<Instant>,
    frame: Duration,
    /// When the last picture was shown.
    shown: Option<Instant>,
}

impl Pace {
    pub(crate) fn new(frame: Duration) -> Pace {
        Pace { finished: None, frame, shown: None }
    }

    /// The card finished a frame's generated pictures at `now`.
    pub(crate) fn finished(&mut self, now: Instant) {
        if let Some(last) = self.finished.replace(now) {
            let frame = now.saturating_duration_since(last);
            if frame < STOP {
                self.frame = (self.frame * 5 + frame) / 6;
            }
        }
    }

    pub(crate) fn shown(&mut self, now: Instant) {
        self.shown = Some(now);
    }

    /// When the next picture is due, of frames of `pictures` each, with
    /// `behind` later frames finished already: a step behind the picture
    /// before it, a shorter one to make up for one frame behind, at once
    /// with more. (What is due in the past is due now.)
    pub(crate) fn due(&self, pictures: u32, behind: usize) -> Option<Instant> {
        let step = self.frame / pictures.max(1);
        let step = match behind {
            // A little under the even step: the next frame's finish, not a
            // queue of pictures that grows, sets the time.
            0 => step * 31 / 32,
            1 => step * 3 / 4,
            _ => Duration::ZERO,
        };
        self.shown.map(|shown| shown + step)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shows frames finished at `finishes` (ms), two pictures each, as the
    /// pacer does; the times of the pictures.
    fn show(finishes: &[f64]) -> Vec<f64> {
        let zero = Instant::now();
        let at = |ms: f64| zero + Duration::from_secs_f64(ms / 1e3);
        let mut pace = Pace::new(Duration::from_millis(33));
        let mut now = 0.0f64;
        let mut times = Vec::new();
        for (i, &finish) in finishes.iter().enumerate() {
            now = now.max(finish);
            pace.finished(at(now));
            for _ in 0..2 {
                let behind = finishes[i + 1..].iter().filter(|f| **f <= now).count();
                if let Some(due) = pace.due(2, behind) {
                    now = now.max(due.saturating_duration_since(zero).as_secs_f64() * 1e3);
                }
                pace.shown(at(now));
                times.push(now);
            }
        }
        times
    }

    fn steps(times: &[f64]) -> Vec<f64> {
        times.windows(2).map(|w| w[1] - w[0]).collect()
    }

    #[test]
    fn pictures_stand_at_even_steps() {
        let times = show(&(1..80).map(|i| i as f64 * 48.0).collect::<Vec<_>>());
        for step in &steps(&times)[40..] {
            assert!((22.0..26.0).contains(step), "{step}");
        }
    }

    #[test]
    fn uneven_frames_grow_no_queue() {
        let mut at = 0.0;
        let finishes: Vec<f64> = (0..300)
            .map(|i| {
                at += if i % 3 == 0 { 60.0 } else { 42.0 };
                at
            })
            .collect();
        let times = show(&finishes);
        for (i, finish) in finishes.iter().enumerate().skip(50) {
            assert!(times[2 * i] - finish < 24.0, "frame {i} shown {} ms late", times[2 * i] - finish);
        }
        for step in &steps(&times)[100..] {
            assert!((12.0..39.0).contains(step), "{step}");
        }
    }

    #[test]
    fn a_stop_and_a_faster_scene_are_caught_up_with() {
        let mut finishes: Vec<f64> = (1..40).map(|i| i as f64 * 60.0).collect();
        let last = *finishes.last().unwrap() + 3_000.0;
        finishes.extend((0..60).map(|i| last + i as f64 * 25.0));
        let times = show(&finishes);
        // A second later nothing is behind any more.
        for i in 39 + 40..finishes.len() {
            assert!(times[2 * i] - finishes[i] < 13.0, "frame {i}: {}", times[2 * i] - finishes[i]);
        }
    }
}
