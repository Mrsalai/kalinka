//! The coordinator is the only writer of totals. Periodic wakeups let
//! the speed fall to zero even if every worker is blocked in the driver.

use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

const WINDOW: Duration = Duration::from_secs(10);
const INTERVAL: Duration = Duration::from_secs(2);

#[derive(Clone, Copy)]
pub(super) enum Outcome {
    Skipped,
    Compiled,
    Failed,
}

#[derive(Default, Clone, Copy)]
pub(super) struct Counts {
    pub(super) skipped: usize,
    pub(super) compiled: usize,
    pub(super) errors: usize,
}

impl Counts {
    pub(super) fn done(self) -> usize {
        self.skipped + self.compiled + self.errors
    }

    fn add(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Skipped => self.skipped += 1,
            Outcome::Compiled => self.compiled += 1,
            Outcome::Failed => self.errors += 1,
        }
    }
}

#[derive(Default)]
struct Meter {
    total: Counts,
    expired: Counts,
    // At most 101 cumulative snapshots, independent of how many cached
    // entries the workers can process during a busy first second.
    history: VecDeque<(Duration, Counts)>,
}

impl Meter {
    fn expire(&mut self, now: Duration) {
        while let Some(&(end, counts)) = self.history.front() {
            if now.saturating_sub(end) < WINDOW {
                break;
            }
            self.expired = counts;
            self.history.pop_front();
        }
    }

    fn record(&mut self, now: Duration, outcome: Outcome) {
        self.expire(now);
        self.total.add(outcome);
        if let Some(last) = self.history.back_mut()
            && last.0.as_millis() / 100 == now.as_millis() / 100
        {
            *last = (now, self.total);
        } else {
            self.history.push_back((now, self.total));
        }
    }

    fn line(&mut self, now: Duration, target: usize) -> String {
        self.expire(now);
        let Counts { skipped, compiled, errors } = self.total;
        let done = self.total.done();
        let seconds = now.min(WINDOW).as_secs_f64().max(0.001);
        let rate = (done - self.expired.done()) as f64 / seconds;
        let builds = (compiled - self.expired.compiled) as f64 / seconds;
        let skips = (skipped - self.expired.skipped) as f64 / seconds;
        let eta = if done >= target {
            "0s".to_owned()
        } else if now < WINDOW || rate == 0.0 {
            "--".to_owned()
        } else {
            format!("{}s", ((target - done) as f64 / rate).ceil() as u64)
        };
        let elapsed = now.as_secs_f64();
        format!(
            "[{done}/{target} | skipped={skipped} | compiled={compiled} | err={errors} | \
             {rate:.1}/s | {elapsed:.1}s | compiled/s={builds:.1} | skipped/s={skips:.1} | ETA={eta}]"
        )
    }
}

pub(super) fn report(receiver: Receiver<Outcome>, started: Instant, target: usize, indexed: usize) -> Counts {
    let mut meter = Meter::default();
    // These entries were checked before starting the timer. They count
    // toward completion but cannot inflate the current compilation rate.
    meter.total.skipped = indexed;
    meter.expired = meter.total;
    let mut saved = Duration::ZERO;
    let mut last = Duration::ZERO;
    let mut last_done = indexed;
    loop {
        let wait = (last + INTERVAL).saturating_sub(started.elapsed());
        let event = receiver.recv_timeout(wait);
        let now = started.elapsed();
        match event {
            Ok(outcome) => meter.record(now, outcome),
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
        // The launcher can cancel by terminating the coordinator. Publish
        // checkpoints from this single writer, never from child workers.
        if now.saturating_sub(saved) >= Duration::from_secs(5) {
            larp_gpu::pipeline::warm::save_manifest();
            saved = now;
        }
        let done = meter.total.done();
        let since = now.saturating_sub(last);
        if since >= INTERVAL || (done - last_done >= 500 && since >= Duration::from_millis(200)) {
            println!("{}", meter.line(now, target));
            last_done = done;
            last = now;
        }
    }
    println!("{}", meter.line(started.elapsed(), target));
    meter.total
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_initial_burst_of_cache_hits_expires_without_resetting_totals() {
        let mut meter = Meter::default();
        for _ in 0..3_500 {
            meter.record(Duration::from_secs(1), Outcome::Skipped);
        }
        assert!(meter.line(Duration::from_secs(2), 4_000).ends_with("ETA=--]"));
        for _ in 0..100 {
            meter.record(Duration::from_secs(5), Outcome::Compiled);
        }
        for _ in 0..50 {
            meter.record(Duration::from_secs(6), Outcome::Skipped);
        }
        assert_eq!(
            meter.line(Duration::from_secs(11), 4_000),
            "[3650/4000 | skipped=3550 | compiled=100 | err=0 | 15.0/s | 11.0s | compiled/s=10.0 | skipped/s=5.0 | ETA=24s]"
        );
    }

    #[test]
    fn no_progress_clears_the_rate_and_eta_until_work_resumes() {
        let mut meter = Meter::default();
        meter.record(Duration::from_secs(1), Outcome::Failed);
        let stalled = meter.line(Duration::from_secs(11), 3);
        assert!(stalled.contains("err=1 | 0.0/s"));
        assert!(stalled.ends_with("ETA=--]"));
        meter.record(Duration::from_secs(12), Outcome::Compiled);
        assert!(meter.line(Duration::from_secs(12), 3).ends_with("ETA=10s]"));
        meter.record(Duration::from_secs(12), Outcome::Skipped);
        assert!(meter.line(Duration::from_secs(12), 3).ends_with("ETA=0s]"));
    }

    #[test]
    fn indexed_entries_count_toward_completion_without_inflating_speed() {
        let mut meter = Meter::default();
        meter.total.skipped = 10_000;
        meter.expired = meter.total;
        meter.record(Duration::from_secs(1), Outcome::Compiled);
        assert!(meter.line(Duration::from_secs(2), 10_002).contains("err=0 | 0.5/s"));
        assert_eq!(meter.total.done(), 10_001);
    }

    #[test]
    fn history_memory_stays_bounded_for_a_long_run() {
        let mut meter = Meter::default();
        for ms in 0..30_000 {
            meter.record(Duration::from_millis(ms), Outcome::Compiled);
        }
        assert!(meter.history.len() <= 101);
        assert!(meter.line(Duration::from_secs(30), 33_000).ends_with("ETA=3s]"));
    }
}
