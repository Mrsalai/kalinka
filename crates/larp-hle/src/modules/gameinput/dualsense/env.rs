//! Small readers for the DualSense effect environment switches.

use std::sync::atomic::{AtomicU32, Ordering};

/// A boolean environment switch: `1`, `on`, `true`, `yes` (case-insensitive).
pub(super) fn flag(name: &str) -> bool {
    std::env::var(name).ok().is_some_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "on" | "true" | "yes"
        )
    })
}

/// An explicit `off`/`none`/`false`/`0` reads as off.
pub(super) fn off(raw: &str) -> bool {
    let t = raw.trim();
    t == "0"
        || t.eq_ignore_ascii_case("off")
        || t.eq_ignore_ascii_case("none")
        || t.eq_ignore_ascii_case("false")
        || t.eq_ignore_ascii_case("no")
}

/// Parses a finite float from `raw` when present.
pub(super) fn parse_f32(raw: Option<&str>) -> Option<f32> {
    raw.and_then(|s| s.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
}

/// Parses an integer from `raw` when present.
pub(super) fn parse_u64(raw: &str) -> Option<u64> {
    raw.trim().parse::<u64>().ok()
}

/// Shared milliseconds clock from process start (the DualSense module's).
pub(super) fn now_ms() -> u64 {
    static START: std::sync::LazyLock<std::time::Instant> =
        std::sync::LazyLock::new(std::time::Instant::now);
    START.elapsed().as_millis() as u64
}

/// Loads an `f32` bit pattern atomically.
pub(super) fn load_f32(bits: &AtomicU32) -> f32 {
    f32::from_bits(bits.load(Ordering::Relaxed))
}

/// Stores an `f32` as bits.
pub(super) fn store_f32(bits: &AtomicU32, value: f32) {
    bits.store(value.to_bits(), Ordering::Relaxed);
}
