//! Frame pacing: the title sets a frame interval and waits for each frame
//! to begin. Ours is a clock started by the first interval set, ticking
//! once per interval; the token is the frame number. Each event kind
//! (origin, vblank, flip) happens once per tick, so two waits for the same
//! kind never end on the same tick: the title polls the origin
//! with "token on time-out" (starting its next frame at once) and is paced
//! by a blocking wait for the flip before each present.
//!
//! shortcut: event offsets are ignored (every event is at the tick); tie
//! the clock to presentation if a title paces by them.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::object::{HRESULT, S_FALSE, S_OK, This};

/// What a wait returns when its time is up first.
const TIMEOUT: HRESULT = S_FALSE;
/// The frame-origin event: the one that starts frames and makes tokens.
const ORIGIN: u32 = 0;
/// Make the frame's token even if the wait times out (the title starts the
/// frame early).
const TOKEN_ON_TIMEOUT: u32 = 2;
const SIXTIETH: Duration = Duration::from_micros(16_667);
/// Final spin-wait margin before a frame-wait deadline (`1.5 ms`), absorbing
/// Windows `sleep()` timer overshoot (~0.5–1.5 ms) for smooth 30/40/60 FPS cap
/// frame pacing.
const SPIN_MARGIN: Duration = Duration::from_micros(1500);

/// Splits the time left into `(coarse_sleep, spin_tail)`: sleeps up to
/// [`SPIN_MARGIN`] before the deadline and spins the remaining tail.
fn sleep_spin_split(now: Instant, deadline: Instant) -> (Duration, Duration) {
    let wait = deadline.saturating_duration_since(now);
    if wait > SPIN_MARGIN {
        (wait - SPIN_MARGIN, SPIN_MARGIN)
    } else {
        (Duration::ZERO, wait)
    }
}

/// Measure the actual wait, including scheduler overshoot. Time spent
/// setting up the wait already counts against the tick's deadline.
fn sleep_then_spin(deadline: Option<Instant>) -> Duration {
    let Some(deadline) = deadline else { return Duration::ZERO };
    let start = Instant::now();
    let (coarse, tail) = sleep_spin_split(start, deadline);
    if tail.is_zero() {
        return Duration::ZERO;
    }
    if !coarse.is_zero() {
        std::thread::sleep(coarse);
    }
    loop {
        let now = Instant::now();
        if now >= deadline {
            return now.duration_since(start);
        }
        std::hint::spin_loop();
    }
}

struct Clock {
    start: Instant,
    interval: Duration,
    /// The tick number at `start` (ticks go on across interval changes).
    first: u64,
}

static CLOCK: Mutex<Option<Clock>> = Mutex::new(None);
static FRAME: AtomicU64 = AtomicU64::new(0);
/// Live `frame_rate` override from F10 (`larp_hle::settings::asking`, issue #219):
/// `(interval_us, until_frame)`. When the title commits a live `frame_rate` change,
/// its `frame_settings_apply_display_q` reads the previous value and calls
/// `SetFrameIntervalX` with the stale interval right before committing the new
/// block. Applying the new interval immediately and correcting any stale
/// `SetFrameIntervalX` during that commit window eliminates the 1-change lag.
static LIVE_OVERRIDE_US: AtomicU64 = AtomicU64::new(0);
static LIVE_OVERRIDE_UNTIL: AtomicU64 = AtomicU64::new(0);

// Series S requests 60 Hz for a configured 40 FPS both at boot and on later
// display commits (#1023). Keep this separate from the brief #219 override.
static FORTY_FPS: AtomicBool = AtomicBool::new(false);

/// Remember the configured cap without starting the clock before the title does.
pub fn configure_fps(fps: Option<u32>) {
    FORTY_FPS.store(fps == Some(40), Ordering::Relaxed);
}

/// Applies a live `frame_rate` cap from the layer's F10 settings menu immediately
/// and shields the clock against the title's stale `SetFrameIntervalX` calls
/// emitted during the same settings commit (#219).
pub fn apply_live_fps(fps: Option<u32>) {
    configure_fps(fps);
    let Some(fps) = fps.filter(|&f| f > 0) else {
        LIVE_OVERRIDE_US.store(0, Ordering::Relaxed);
        LIVE_OVERRIDE_UNTIL.store(0, Ordering::Relaxed);
        return;
    };
    let us = (1_000_000u64 + u64::from(fps) / 2) / u64::from(fps);
    let until = FRAME.load(Ordering::Relaxed).saturating_add(4);
    LIVE_OVERRIDE_US.store(us, Ordering::Relaxed);
    LIVE_OVERRIDE_UNTIL.store(until, Ordering::Release);
    let interval = Duration::from_micros(us);
    tracing::info!(fps, ?interval, "frame interval: applied live frame_rate setting");
    set_clock_interval(interval);
}

fn set_clock_interval(interval: Duration) {
    // A new interval starts from now, after the last tick handed out.
    let first = LAST
        .iter()
        .map(|t| t.load(Ordering::Relaxed))
        .max()
        .unwrap_or(0);
    *clock() = Some(Clock {
        start: Instant::now(),
        interval,
        first,
    });
}

fn effective_interval_us(asked_us: u32) -> Duration {
    let override_us = LIVE_OVERRIDE_US.load(Ordering::Relaxed);
    if override_us != 0 && FRAME.load(Ordering::Relaxed) <= LIVE_OVERRIDE_UNTIL.load(Ordering::Acquire) {
        return Duration::from_micros(override_us);
    }
    if override_us != 0 {
        LIVE_OVERRIDE_US.store(0, Ordering::Relaxed);
    }
    match asked_us {
        16_667 if FORTY_FPS.load(Ordering::Relaxed) => Duration::from_micros(25_000),
        0 => SIXTIETH,
        us => Duration::from_micros(u64::from(us)),
    }
}

fn clock() -> std::sync::MutexGuard<'static, Option<Clock>> {
    CLOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Device method: a frame every `length` microseconds. The period is how
/// many intervals a frame may take to reach the display (pipeline depth),
/// not part of the rate.
pub(crate) extern "system" fn set_interval(
    _: This,
    _output: This,
    length: u32,
    _period: u32,
    _flags: u32,
) -> HRESULT {
    let interval = effective_interval_us(length);
    tracing::info!(?interval, asked_us = length, "frame interval: asked by the title");
    set_clock_interval(interval);
    S_OK
}

/// Device method: events are scheduled at every tick.
pub(crate) extern "system" fn schedule(
    _: This,
    _kind: u32,
    _offset: u32,
    _list: *const u8,
    _flags: u32,
) -> HRESULT {
    S_OK
}

/// Frames begun so far (frame waits that ended).
pub fn current() -> u64 {
    FRAME.load(Ordering::Relaxed)
}

/// Per event kind (origin, vblank, flip and later kinds): the last tick a
/// wait for it ended on.
static LAST: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

fn last(kind: u32) -> &'static AtomicU64 {
    &LAST[(kind as usize).min(LAST.len() - 1)]
}

struct FrameWait {
    tick: u64,
    timeout: bool,
    deadline: Option<Instant>,
}

impl Clock {
    /// Choose a tick strictly after both now and the last tick of this kind.
    /// Anchor both the tick and a shorter timeout to the same clock reading.
    fn plan(&self, now: Instant, last: u64, limit: Duration) -> FrameWait {
        let elapsed = now.saturating_duration_since(self.start).as_nanos();
        let interval = self.interval.as_nanos().max(1);
        let passed = u64::try_from(elapsed / interval).unwrap_or(u64::MAX);
        let tick = self.first.saturating_add(passed).max(last).saturating_add(1);
        let at = u128::from(tick - self.first).saturating_mul(interval);
        let left = at.saturating_sub(elapsed);
        let timeout = left > limit.as_nanos();
        // The title specifies its timeout in u32 milliseconds, so the
        // shorter duration always fits in u64 nanoseconds.
        let delay = Duration::from_nanos(left.min(limit.as_nanos()) as u64);
        FrameWait { tick, timeout, deadline: if delay.is_zero() { None } else { now.checked_add(delay) } }
    }
}

impl FrameWait {
    /// A frame longer than a tick can take the most recent missed event
    /// immediately. A poll that timed out has no event to take. Recheck
    /// the last issued tick after wait setup, as another wait may have ended.
    fn catch_up(&mut self, last: u64) {
        if !self.timeout && self.tick > last.saturating_add(1) {
            self.tick -= 1;
            self.deadline = None;
        }
    }
}

/// Device method: blocks until the next tick (or the time-out); an origin
/// wait then hands out the new frame's token. Other events keep the token
/// the title passes. Ticks are absolute (start plus whole intervals), so
/// lateness never accumulates.
pub(crate) extern "system" fn wait(
    _: This,
    kind: u32,
    timeout_ms: u32,
    _list: *const u8,
    flags: u32,
    token: *mut u64,
) -> HRESULT {
    larp_tracy::title_thread_name("title: waits for frame events");
    let _zones = crate::submitzones::enter(crate::submitzones::Place::FrameWait);
    let origin = kind == ORIGIN;
    let limit = Duration::from_millis(u64::from(timeout_ms));
    let (mut plan, interval) = {
        let mut clock = clock();
        let now = Instant::now();
        let c = clock.get_or_insert(Clock { start: now, interval: SIXTIETH, first: 0 });
        (c.plan(now, last(kind).load(Ordering::Relaxed), limit), c.interval)
    };
    let _timed = crate::framewaits::call(if limit < interval {
        crate::framewaits::Call::EventPoll
    } else {
        crate::framewaits::Call::EventWait
    });
    plan.catch_up(last(kind).load(Ordering::Relaxed));
    let wait_us = sleep_then_spin(plan.deadline).as_micros() as u64;
    crate::framewaits::slept(wait_us);
    crate::host::note_hitch_us(crate::host::HITCH_FRAME_WAIT, wait_us);
    let hr = if plan.timeout {
        TIMEOUT
    } else {
        last(kind).fetch_max(plan.tick, Ordering::Relaxed);
        S_OK
    };
    #[cfg(feature = "diagnostics")]
    {
        use crate::copystat::{C, add};
        add(C::PaceWaits, 1);
        add(C::PaceUs, wait_us);
    }
    // A frame begun on a time-out takes no tick: its flip still does.
    if origin && (hr == S_OK || flags & TOKEN_ON_TIMEOUT != 0) {
        // Tokens count frames (consecutive), not ticks.
        let frame = FRAME.fetch_add(1, Ordering::Relaxed) + 1;
        // The title's frame as it begins one: the origin event's new token.
        larp_tracy::frame_mark_named!("title frame (origin event)");
        crate::host::tick();
        crate::cardmem::pressure_tick(frame);
        crate::stall::start();
        crate::reflex::submit_begin();
        if !token.is_null() {
            // SAFETY: checked non-null; the title passes its token.
            unsafe { token.write(frame) };
        }
    }
    #[cfg(feature = "diagnostics")]
    tracing::trace!(
        kind,
        timeout_ms,
        flags,
        hr,
        tick = plan.tick,
        wait_us,
        frame = current(),
        "frame wait: returned"
    );
    hr
}

/// Device method: no statistics are kept, so none are returned.
pub(crate) extern "system" fn statistics(
    _: This,
    _token: u64,
    _kinds: u32,
    count: *mut u32,
    _out: *mut u8,
) -> HRESULT {
    if !count.is_null() {
        // SAFETY: checked non-null.
        unsafe { count.write(0) };
    }
    S_OK
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sleep_spin_split_keeps_zero_overhead_and_caps_spin_tail_at_1500us() {
        let start = Instant::now();
        let split = |wait: Duration| sleep_spin_split(start, start + wait);
        assert_eq!(split(Duration::ZERO), (Duration::ZERO, Duration::ZERO));
        assert_eq!(
            split(Duration::from_micros(500)),
            (Duration::ZERO, Duration::from_micros(500))
        );
        assert_eq!(
            split(Duration::from_micros(1500)),
            (Duration::ZERO, Duration::from_micros(1500))
        );
        assert_eq!(
            split(Duration::from_micros(1501)),
            (Duration::from_micros(1), Duration::from_micros(1500))
        );
        assert_eq!(
            split(SIXTIETH),
            (Duration::from_micros(16_667 - 1500), Duration::from_micros(1500))
        );
        assert_eq!(sleep_then_spin(None), Duration::ZERO);
        assert_eq!(sleep_then_spin(Some(start)), Duration::ZERO);
    }

    #[test]
    fn setup_time_counts_towards_the_tick_even_after_an_interval_change() {
        let start = Instant::now();
        let ms = Duration::from_millis;
        let clock = Clock { start, interval: ms(25), first: 40 };
        let mut next = clock.plan(start + ms(3), 40, ms(30));
        next.catch_up(40);
        assert!(!next.timeout);
        assert_eq!(next.tick, 41);
        let deadline = next.deadline.unwrap();
        assert_eq!(deadline, start + ms(25));
        let (sleep, spin) = sleep_spin_split(start + ms(22), deadline);
        assert_eq!((sleep, spin), (SPIN_MARGIN, SPIN_MARGIN));
        assert_eq!(sleep_spin_split(start + ms(26), deadline), (Duration::ZERO, Duration::ZERO));

        // Even a slightly early return cannot reissue tick 41.
        let next = clock.plan(start + ms(24), 41, ms(30));
        assert_eq!(next.tick, 42);
        assert_eq!(next.deadline, Some(start + ms(50)));
    }

    #[test]
    fn timeout_precedes_catch_up_and_respects_the_original_poll_deadline() {
        let start = Instant::now();
        let ms = Duration::from_millis;
        let clock = Clock { start, interval: ms(10), first: 40 };
        let now = start + ms(25);
        let mut immediate = clock.plan(now, 40, Duration::ZERO);
        immediate.catch_up(40);
        assert!(immediate.timeout && immediate.deadline.is_none());
        let mut poll = clock.plan(now, 40, ms(4));
        poll.catch_up(40);
        assert!(poll.timeout);
        assert_eq!(poll.deadline, Some(start + ms(29)));
        assert_eq!(sleep_spin_split(now + ms(3), poll.deadline.unwrap()), (Duration::ZERO, ms(1)));

        // Exactly enough time until the next tick allows immediate catch-up.
        let mut missed = clock.plan(now, 40, ms(5));
        missed.catch_up(40);
        assert!(!missed.timeout && missed.deadline.is_none());
        assert_eq!(missed.tick, 42);
        // Another waiter already consumed the missed tick during setup.
        let mut concurrent = clock.plan(now, 40, ms(5));
        concurrent.catch_up(42);
        assert!(!concurrent.timeout);
        assert_eq!(concurrent.tick, 43);
        assert_eq!(concurrent.deadline, Some(start + ms(30)));
    }

    #[test]
    fn live_fps_override_absorbs_stale_title_set_interval_during_commit() {
        let saved_frame = FRAME.load(Ordering::Relaxed);
        FRAME.store(100, Ordering::Relaxed);

        configure_fps(Some(40));
        assert_eq!(effective_interval_us(16_667), Duration::from_micros(25_000));
        assert_eq!(effective_interval_us(0), SIXTIETH);

        // Live 30 -> 60 change: stale 33.333ms from the title during commit is overridden to 16.667ms.
        apply_live_fps(Some(60));
        assert_eq!(effective_interval_us(33_333), Duration::from_micros(16_667));
        // Live 60 -> 30 change: stale 16.667ms is overridden to 33.333ms.
        apply_live_fps(Some(30));
        assert_eq!(effective_interval_us(16_667), Duration::from_micros(33_333));
        // Once the commit window passes, the title's own SetFrameIntervalX takes effect normally.
        FRAME.store(105, Ordering::Relaxed);
        assert_eq!(effective_interval_us(25_000), Duration::from_micros(25_000));

        // Series S asks for 60 Hz again on a later unrelated settings commit (#1023).
        apply_live_fps(Some(40));
        FRAME.store(200, Ordering::Relaxed);
        assert_eq!(effective_interval_us(16_667), Duration::from_micros(25_000));
        assert_eq!(effective_interval_us(33_333), Duration::from_micros(33_333));
        assert_eq!(effective_interval_us(16_667), Duration::from_micros(25_000));
        apply_live_fps(Some(60));
        assert_eq!(effective_interval_us(16_667), Duration::from_micros(16_667));
        apply_live_fps(Some(40));
        apply_live_fps(None);
        assert_eq!(effective_interval_us(16_667), Duration::from_micros(16_667));
        FRAME.store(saved_frame, Ordering::Relaxed);
    }
}
