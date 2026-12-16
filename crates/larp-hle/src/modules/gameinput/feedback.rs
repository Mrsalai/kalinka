//! The title scales its own effects. At zero it can still submit nonzero
//! GameInput levels, trigger effects and PadHaptics audio. Mute all three,
//! without applying a second gain curve at any other slider position.
use std::sync::atomic::{AtomicU32, Ordering};

use super::{haptics, playstation};

// Even generations are audible. Invalidate requests on each edge so even
// a mute/unmute between worker ticks cannot replay a held effect.
static GENERATION: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct Feedback(u32);

impl Feedback {
    pub(super) fn current() -> Self {
        Self(GENERATION.load(Ordering::Acquire))
    }

    pub(super) fn enabled(self) -> bool {
        self.0 & 1 == 0
    }

    pub(super) fn allows(self) -> bool {
        self.enabled() && self == Self::current()
    }

    fn with_strength(self, strength: u32) -> Self {
        if strength <= 10 && (strength != 0) != self.enabled() {
            Self(self.0.wrapping_add(1))
        } else {
            self
        }
    }

    #[cfg(test)]
    pub(super) fn motors(self, low: u16, high: u16) -> Motors {
        self.motors_with_triggers(low, high, 0, 0)
    }

    pub(super) fn motors_with_triggers(
        self,
        low: u16,
        high: u16,
        left_trigger: u16,
        right_trigger: u16,
    ) -> Motors {
        if !self.enabled() {
            return Motors::default();
        }
        // Even generation leaves bit 32 available as a pending flag.
        let generation = u64::from(self.0 | 1) << 32;
        Motors {
            main: generation | (u64::from(low) << 16) | u64::from(high),
            triggers: generation | (u64::from(left_trigger) << 16) | u64::from(right_trigger),
        }
    }
}

/// Only the title's settings manager publishes this value. Hardware I/O
/// stays on the output threads, even when the title stops issuing requests.
pub(crate) fn set_feedback_strength(strength: u32) {
    let previous = Feedback::current();
    let next = previous.with_strength(strength);
    if previous != next {
        GENERATION.store(next.0, Ordering::Release);
        if !next.enabled() {
            playstation::clear_triggers();
            haptics::clear_pending();
        }
        tracing::info!(
            strength,
            muted = !next.enabled(),
            "controller feedback: applied in-game Vibration & Haptics Strength"
        );
    }
}

/// Latest motor request. Zero is an empty mailbox, distinct from an
/// explicit stop. A stale request resolves to a stop at the output device.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct Motors {
    pub(super) main: u64,
    pub(super) triggers: u64,
}

impl Motors {
    pub(super) fn speeds(self) -> (u16, u16) {
        self.at(Feedback::current())
    }

    pub(super) fn trigger_speeds(self) -> (u16, u16) {
        self.triggers_at(Feedback::current())
    }

    fn decode(packed: u64, now: Feedback) -> (u16, u16) {
        if now.enabled() && (packed >> 32) as u32 == (now.0 | 1) {
            ((packed >> 16) as u16, packed as u16)
        } else {
            (0, 0)
        }
    }

    fn at(self, now: Feedback) -> (u16, u16) {
        Self::decode(self.main, now)
    }

    fn triggers_at(self, now: Feedback) -> (u16, u16) {
        Self::decode(self.triggers, now)
    }

    pub(super) fn needs_send(self, previous: &mut Feedback, now: Feedback) -> bool {
        let changed = *previous != now;
        *previous = now;
        changed || self.main != 0 || self.triggers != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nonzero_strength_preserves_title_levels_and_invalid_values_do_nothing() {
        let initial = Feedback::default();
        let request = initial.motors(0x9876, 0xabcd);
        for strength in 1..=10 {
            assert_eq!(
                request.at(initial.with_strength(strength)),
                (0x9876, 0xabcd)
            );
        }
        let muted = initial.with_strength(0);
        assert_eq!(muted.with_strength(0), muted);
        assert_eq!(muted.with_strength(11), muted);
        assert_eq!(initial.with_strength(u32::MAX), initial);
    }

    #[test]
    fn queued_and_held_requests_cannot_replay_after_mute() {
        let initial = Feedback::default();
        let request = initial.motors(1, u16::MAX);
        let muted = initial.with_strength(0);
        let resumed = muted.with_strength(1);
        assert_eq!(request.at(muted), (0, 0));
        assert_eq!(request.at(resumed), (0, 0));
        assert_eq!(muted.motors(1, 1).at(resumed), (0, 0));
        assert_eq!(resumed.motors(1, 2).at(resumed), (1, 2));
    }

    #[test]
    fn worker_sends_one_stop_even_without_another_title_request() {
        let mut seen = Feedback::default();
        let muted = seen.with_strength(0);
        let empty = Motors::default();
        assert!(empty.needs_send(&mut seen, muted));
        assert_eq!(empty.at(muted), (0, 0));
        assert!(!empty.needs_send(&mut seen, muted));
        let resumed = muted.with_strength(10);
        assert!(empty.needs_send(&mut seen, resumed));
        assert!(resumed.motors(0, 0).needs_send(&mut seen, resumed));
    }

    #[test]
    fn trigger_motor_speeds_preserve_levels_and_mute_cleanly() {
        let initial = Feedback::default();
        let request = initial.motors_with_triggers(0x1111, 0x2222, 0x3333, 0x4444);
        assert_eq!(request.at(initial), (0x1111, 0x2222));
        assert_eq!(request.triggers_at(initial), (0x3333, 0x4444));
        let muted = initial.with_strength(0);
        let resumed = muted.with_strength(5);
        assert_eq!(request.triggers_at(muted), (0, 0));
        assert_eq!(request.triggers_at(resumed), (0, 0));
    }
}
