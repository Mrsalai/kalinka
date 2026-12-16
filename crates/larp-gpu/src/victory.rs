//! Opt-in scheduling adapted from VIctory Bogdy v2.4.0 (d38b4ba), GPL-3.0.
//! See docs/victory-performance.md for the source and differences.
use std::sync::OnceLock;

pub(crate) fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        let on = std::env::var_os("LARP_VICTORY_PERF").is_some_and(|v| v == "1");
        if on {
            tracing::info!("VIctory profile: enabled, draw history follows lazy compilation, Radeon scheduling on AMD only");
        }
        on
    })
}

pub(crate) fn radeon() -> bool {
    // The adapter may be identified after storage workers have started.
    enabled() && larp_shader::emit::host_is_amd()
}

/// Explicit replay overrides take precedence over the profile default.
pub(crate) fn replay_drawn(profile: bool, value: Option<&std::ffi::OsStr>) -> bool {
    value.map_or(profile, |v| v == "1")
}

// Keep the existing above-normal default. Never request time-critical.
pub(crate) fn writer_level(radeon_profile: bool) -> i32 {
    if radeon_profile { 2 } else { 1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_respects_explicit_opt_out_and_existing_opt_in() {
        assert!(replay_drawn(true, None));
        assert!(!replay_drawn(false, None));
        assert!(!replay_drawn(true, Some("0".as_ref())));
        assert!(replay_drawn(false, Some("1".as_ref())));
    }

    #[test]
    fn only_the_radeon_profile_uses_highest() {
        assert_eq!(writer_level(false), 1);
        assert_eq!(writer_level(true), 2);
    }
}
