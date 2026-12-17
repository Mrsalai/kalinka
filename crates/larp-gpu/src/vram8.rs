//! Optional work only. Never relax a tighter existing limit or change the
//! reported budget, required draws or the lifetime of in-flight buffers.
#[cfg(not(test))]
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Tier {
    #[default]
    Normal,
    TwoArenas,
    OneArena,
    NoPrewarm,
    NoWarmReserve,
}

// Use the effective budget, including a lower launcher cap on a larger card.
// Tests opt in on their own thread without changing the environment or OnceLock.
#[cfg(test)]
thread_local! {
    static TEST_ENABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(crate) fn with_mode(enabled: bool, test: impl FnOnce()) {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_ENABLED.set(self.0);
        }
    }
    let _reset = Restore(TEST_ENABLED.replace(enabled));
    test();
}

pub(crate) fn tier(used: u64, budget: u64) -> Tier {
    #[cfg(test)]
    let enabled = TEST_ENABLED.get();
    #[cfg(not(test))]
    static ENABLED: OnceLock<bool> = OnceLock::new();
    #[cfg(not(test))]
    let enabled = *ENABLED.get_or_init(|| std::env::var_os("LARP_VRAM_8GB").is_some_and(|v| v == "1"));
    select(enabled, used, budget)
}

fn select(enabled: bool, used: u64, budget: u64) -> Tier {
    if !enabled || budget == 0 || budget > 8 << 30 {
        return Tier::Normal;
    }
    // Budget is bounded above. Clamp usage too before multiplying.
    let load = used.min(budget) * 100;
    if load >= budget * 97 {
        Tier::NoWarmReserve
    } else if load >= budget * 93 {
        Tier::NoPrewarm
    } else if load >= budget * 88 {
        Tier::OneArena
    } else if load >= budget * 80 {
        Tier::TwoArenas
    } else {
        Tier::Normal
    }
}

impl Tier {
    pub(crate) fn limit(self, existing: usize) -> usize {
        match self {
            Self::Normal => existing,
            Self::TwoArenas => existing.min(2),
            Self::OneArena | Self::NoPrewarm | Self::NoWarmReserve => existing.min(1),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Tier::*, *};

    #[test]
    fn disabled_unknown_and_larger_budgets_are_unchanged() {
        assert_eq!(select(false, u64::MAX, 7 << 30), Normal);
        assert_eq!(select(true, u64::MAX, 0), Normal);
        assert_eq!(select(true, u64::MAX, (8 << 30) + 1), Normal);
        assert_eq!(select(true, u64::MAX, 8 << 30), NoWarmReserve);
    }

    #[test]
    fn exact_boundaries_and_recovery() {
        let budget = 6981_u64 << 20;
        for (percent, before, after) in [
            (80, Normal, TwoArenas),
            (88, TwoArenas, OneArena),
            (93, OneArena, NoPrewarm),
            (97, NoPrewarm, NoWarmReserve),
        ] {
            let at = (budget * percent).div_ceil(100);
            assert_eq!(select(true, at, budget), after);
            assert_eq!(select(true, at - 1, budget), before);
            assert_eq!(after.limit(1), 1);
        }
        assert_eq!(TwoArenas.limit(3), 2);
        assert_eq!(OneArena.limit(3), 1);
        assert_eq!(select(true, 8973 << 20, budget).limit(3), 1);
        assert_eq!(select(true, 0, budget).limit(3), 3);
    }
}
