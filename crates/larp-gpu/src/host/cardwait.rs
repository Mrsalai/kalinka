use std::sync::OnceLock;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::System::Threading::{INFINITE, WaitForSingleObject};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Off,
    Report,
    Watchdog,
}

pub(super) fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(
        || match std::env::var("LARP_CARD_WAIT").as_deref().map(str::trim) {
            Ok("0" | "off") => Mode::Off,
            Ok("report") => Mode::Report,
            _ => Mode::Watchdog,
        },
    )
}

fn bound() -> Option<Duration> {
    static SECONDS: OnceLock<u64> = OnceLock::new();
    let seconds = *SECONDS.get_or_init(|| {
        std::env::var("LARP_CARD_WAIT_BOUND_S")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(30)
    });
    (seconds != 0).then(|| Duration::from_secs(seconds))
}

/// The bound a card wait keeps: [`bound`], and with Aftermath on at least
/// [`aftermath_hang`], so that a card that hangs without a fault is reset by
/// its driver (Windows' `TdrDelay`) while the process lives, and the
/// driver's hang dump is written (`crate::aftermath::wait_dump`).
fn kept_bound(bound: Option<Duration>, aftermath: Option<Duration>) -> Option<Duration> {
    match (bound, aftermath) {
        (Some(b), Some(a)) => Some(b.max(a)),
        (b, _) => b,
    }
}

/// With Aftermath on: how long a card wait lasts at least
/// (`LARP_AFTERMATH_HANG_S`, default 120 s; 0 leaves [`bound`] alone).
fn aftermath_hang() -> Option<Duration> {
    #[cfg(feature = "aftermath")]
    if crate::aftermath::wanted() {
        static SECONDS: OnceLock<u64> = OnceLock::new();
        let seconds = *SECONDS.get_or_init(|| {
            std::env::var("LARP_AFTERMATH_HANG_S").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(120)
        });
        return (seconds != 0).then(|| Duration::from_secs(seconds));
    }
    None
}

/// Past this a card wait meant to outlast the title's 30 s watchdog feeds
/// it (`crate::pipeline::feed_during_hang`).
const FEED_AFTER: Duration = Duration::from_secs(20);
const TITLE_WATCHDOG: Duration = Duration::from_secs(30);

/// Waits in one-second slices so removal and a stuck GPU are recognized
/// before the title's own watchdog times out.
pub(super) fn wait(event: HANDLE, what: &str, on_slow: impl FnOnce()) {
    let mode = mode();
    let start = Instant::now();
    let bound = kept_bound(bound(), aftermath_hang());
    let mut on_slow = Some(on_slow);
    let mut feeding = false;
    loop {
        let slice = if mode == Mode::Watchdog {
            1000
        } else {
            INFINITE
        };
        // SAFETY: the caller owns this event for the duration of the wait.
        let result = unsafe { WaitForSingleObject(event, slice) };
        if result == WAIT_OBJECT_0 {
            let elapsed = start.elapsed();
            if elapsed >= Duration::from_secs(1) {
                tracing::warn!(what, ms = elapsed.as_millis() as u64, "card wait ended");
            }
            if feeding {
                crate::pipeline::feed_during_hang(false);
            }
            return;
        }
        if result != WAIT_TIMEOUT {
            super::fail(format_args!(
                "card wait for {what} failed ({:#x})",
                result.0
            ));
        }
        // SAFETY: a plain query on the live device.
        if let Some(host) = super::host()
            && unsafe { host.device.GetDeviceRemovedReason() }.is_err()
        {
            super::fail(format_args!(
                "host GPU device removed while waiting for {what}"
            ));
        }
        let elapsed = start.elapsed();
        if !feeding && elapsed >= FEED_AFTER && bound.is_none_or(|bound| bound > TITLE_WATCHDOG) {
            feeding = true;
            crate::pipeline::feed_during_hang(true);
        }
        if bound.is_some_and(|bound| elapsed >= bound) {
            let context = format!(
                "card wait for {what} exceeded LARP_CARD_WAIT_BOUND_S after {} s, submissions started {}, finished {}{}",
                elapsed.as_secs(),
                super::started(),
                super::finished(),
                // A hang the device was not removed for writes no removal
                // report: what eviction holds goes here instead.
                crate::resource::eviction_at_removal(""),
            );
            crate::stall::say(&context);
            crate::residency::log_pending("card wait past its bound", true);
            super::fail(format_args!("{context}"));
        }
        if elapsed >= Duration::from_secs(5)
            && let Some(on_slow) = on_slow.take()
        {
            on_slow();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Duration, kept_bound};

    #[test]
    fn with_aftermath_a_card_wait_outlasts_the_drivers_reset() {
        let s = Duration::from_secs;
        // The 30 s default grows to the Aftermath wait, so the driver's
        // reset (TdrDelay 60 s) comes while the process lives.
        assert_eq!(kept_bound(Some(s(30)), Some(s(120))), Some(s(120)));
        // A longer bound asked for stays.
        assert_eq!(kept_bound(Some(s(150)), Some(s(120))), Some(s(150)));
        // Without Aftermath, the bound is as asked.
        assert_eq!(kept_bound(Some(s(30)), None), Some(s(30)));
        // No bound (0) stays none.
        assert_eq!(kept_bound(None, Some(s(120))), None);
    }
}
