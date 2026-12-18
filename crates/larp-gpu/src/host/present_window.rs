//! Use the same host present intervals as the logged percentiles. The
//! caption's one-second sample can cover only the tail of this window.

pub(super) struct Summary {
    pub(super) total_us: u64,
    pub(super) fps: f64,
    pub(super) over_33_3_ms: usize,
    pub(super) over_66_7_ms: usize,
}

pub(super) fn summarize(sorted_us: &[u32]) -> Summary {
    let total_us = sorted_us.iter().map(|&us| u64::from(us)).sum::<u64>();
    let count = sorted_us.len();
    let over = |limit| count - sorted_us.partition_point(|&us| us <= limit);
    Summary {
        total_us,
        fps: if total_us == 0 {
            0.0
        } else {
            count as f64 * 1_000_000.0 / total_us as f64
        },
        over_33_3_ms: over(33_300),
        over_66_7_ms: over(66_700),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_start_and_fast_tail_share_one_window() {
        let mut times = vec![40_000; 100];
        times.extend([20_000; 50]);
        times.sort_unstable();
        let s = summarize(&times);
        assert_eq!(s.total_us, 5_000_000);
        assert_eq!(s.fps, 30.0);
        assert_eq!((s.over_33_3_ms, s.over_66_7_ms), (100, 0));
    }

    #[test]
    fn count_only_intervals_strictly_over_each_threshold() {
        let s = summarize(&[33_300, 33_301, 66_700, 66_701]);
        assert_eq!((s.over_33_3_ms, s.over_66_7_ms), (3, 1));
    }

    #[test]
    fn zero_duration_is_finite_and_long_intervals_do_not_overflow() {
        assert_eq!(summarize(&[0, 0]).fps, 0.0);
        assert_eq!(summarize(&[u32::MAX; 2]).total_us, 2 * u64::from(u32::MAX));
    }
}
