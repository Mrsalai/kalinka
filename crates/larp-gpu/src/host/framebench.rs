use crate::overlay::perf::frame_lows;

#[derive(Default)]
pub(super) struct Window {
    target_fps: u32,
    warmup_us: u64,
    elapsed_us: u64,
    token: u64,
    repeated_us: u64,
    repeats: u64,
    reported: u64,
    samples: u64,
    single: u64,
    missing: u64,
    track_output: bool,
    times: Vec<u32>,
    sizes: [u32; 4],
    resizes: u64,
    rr_start: (u64, u64),
}

impl Window {
    pub(super) fn start(token: u64, track_output: bool) -> Self {
        let target_fps = std::env::var("LARP_FRAME_RATE")
            .ok()
            .and_then(|v| v.trim().parse::<u32>().ok())
            .filter(|&fps| fps > 0)
            .unwrap_or(90);
        Self {
            target_fps,
            track_output,
            warmup_us: 15_000_000,
            token,
            times: Vec::with_capacity(120 * target_fps.min(240) as usize),
            ..Self::default()
        }
    }

    #[cfg(test)]
    fn frame(&mut self, token: u64, us: u32) {
        self.measured_frame(token, us, None, [0; 4], (0, 0));
    }

    pub(super) fn measured_frame(
        &mut self,
        token: u64,
        us: u32,
        output: Option<u32>,
        sizes: [u32; 4],
        rr: (u64, u64),
    ) {
        if self.warmup_us > 0 {
            self.token = token;
            self.warmup_us = self.warmup_us.saturating_sub(u64::from(us));
            if self.warmup_us == 0 {
                self.rr_start = rr;
                self.sizes = sizes;
                tracing::info!(
                    target_fps = self.target_fps,
                    "frame budget: starting 120 second windows"
                );
            }
            return;
        }
        if self.sizes != sizes {
            self.sizes = sizes;
            self.resizes += 1;
        }
        // A replay has no new origin event. Charge its time to the next
        // distinct title frame so replaying a stalled picture cannot raise FPS.
        self.samples += 1;
        self.reported += u64::from(output.unwrap_or(0));
        self.single += u64::from(output == Some(1));
        self.missing += u64::from(output.is_none());
        self.elapsed_us += u64::from(us);
        if token == self.token {
            self.repeated_us += u64::from(us);
            self.repeats += 1;
        } else {
            self.token = token;
            let interval = u64::from(us) + std::mem::take(&mut self.repeated_us);
            self.times.push(interval.min(u64::from(u32::MAX)) as u32);
        }
        if self.elapsed_us < 120_000_000 {
            return;
        }
        let frames = self.times.len();
        let elapsed_us = std::mem::take(&mut self.elapsed_us);
        let repeats = std::mem::take(&mut self.repeats);
        let fps = frames as f64 * 1e6 / elapsed_us as f64;
        let reported = std::mem::take(&mut self.reported);
        let samples = std::mem::take(&mut self.samples);
        let single = std::mem::take(&mut self.single);
        let missing = std::mem::take(&mut self.missing);
        let (used, sr) = std::mem::replace(&mut self.rr_start, rr);
        let size_changes = std::mem::take(&mut self.resizes);
        tracing::info!(
            render_and_output = ?self.sizes,
            size_changes,
            rr_successes = rr.0.saturating_sub(used),
            sr_successes = rr.1.saturating_sub(sr),
            "frame budget: upscaler activity over this window"
        );
        if missing < samples || self.track_output {
            tracing::info!(
                reported,
                samples,
                single,
                missing,
                reported_fps = ?(missing == 0).then_some(reported as f64 * 1e6 / elapsed_us as f64),
                "frame budget: Streamline frames reported over this window"
            );
        }
        let pending_us = self.repeated_us;
        let longest_us = u64::from(self.times.iter().copied().max().unwrap_or(0)).max(pending_us);
        if let Some(stats) = stats(&mut self.times, self.target_fps) {
            tracing::info!(
                frames,
                repeats,
                pending_us,
                seconds = elapsed_us as f64 / 1e6,
                fps,
                low_1_fps = stats.low_1,
                low_01_fps = stats.low_01,
                p99_ms = stats.p99_ms,
                longest_ms = longest_us as f64 / 1e3,
                target_fps = self.target_fps,
                over_target_budget = stats.over_target,
                over_two_target_ticks = stats.over_two_ticks,
                over_90hz_budget = stats.over_budget,
                over_12_5_ms = stats.slow,
                over_two_ticks_90hz = stats.hitches,
                "frame budget: title present intervals"
            );
        } else {
            tracing::warn!(
                frames,
                fps,
                repeats,
                longest_ms = longest_us as f64 / 1e3,
                elapsed_us,
                "frame budget: too few presents for 1% lows"
            );
        }
        self.times.clear();
    }
}

struct Stats {
    over_target: usize,
    over_two_ticks: usize,
    low_1: f32,
    low_01: f32,
    p99_ms: f64,
    over_budget: usize,
    slow: usize,
    hitches: usize,
}

fn stats(times: &mut [u32], target_fps: u32) -> Option<Stats> {
    let [one, tenth, _] = frame_lows(times.iter().map(|&us| us as f32 / 1000.0))?;
    let rank = (times.len() * 99).div_ceil(100);
    let p99 = *times.select_nth_unstable(rank - 1).1;
    let over = |ticks| {
        times
            .iter()
            .filter(|&&us| u64::from(us) * u64::from(target_fps) > ticks)
            .count()
    };
    Some(Stats {
        over_target: over(1_000_000),
        over_two_ticks: over(2_000_000),
        low_1: 1000.0 / one,
        low_01: 1000.0 / tenth,
        p99_ms: f64::from(p99) / 1000.0,
        over_budget: times.iter().filter(|&&us| us > 11_111).count(),
        slow: times.iter().filter(|&&us| us > 12_500).count(),
        hitches: times.iter().filter(|&&us| us > 22_222).count(),
    })
}

#[test]
fn report_only_measured_frames_and_flag_gaps() {
    let mut window = Window::start(1, true);
    let sizes = [2560, 1440, 3840, 2160];
    window.measured_frame(2, 15_000_000, Some(4), sizes, (80, 5));
    for (i, n) in [Some(2), Some(1), None, Some(0), Some(4)]
        .into_iter()
        .enumerate()
    {
        window.measured_frame(3 + i as u64, 11_111, n, sizes, (85, 6));
    }
    assert_eq!(
        (
            window.samples,
            window.reported,
            window.single,
            window.missing
        ),
        (5, 7, 1, 1)
    );
    assert_eq!(window.rr_start, (80, 5));
    assert_eq!(window.resizes, 0);
    let smaller = [1920, 1080, 3840, 2160];
    window.measured_frame(8, 10_000, None, smaller, (86, 6));
    assert_eq!(window.resizes, 1);
    window.measured_frame(9, 120_000_000, None, sizes, (88, 7));
    assert_eq!(window.rr_start, (88, 7));
    assert_eq!(window.resizes, 0);
}

#[test]
fn replays_count_toward_elapsed_time_but_do_not_create_frames() {
    let mut window = Window::start(1, false);
    window.frame(2, 15_000_000);
    window.frame(2, 90_000);
    window.frame(3, 10_000);
    assert_eq!(window.times, [100_000]);
    assert_eq!(window.repeats, 1);
    window.frame(3, 119_900_000);
    assert_eq!(window.elapsed_us, 0);
    window.frame(4, 30_000);
    assert_eq!(window.elapsed_us, 30_000);
    assert_eq!(window.times, [119_930_000]);
    window.frame(5, 10_000);
    assert_eq!(window.times, [119_930_000, 10_000]);
}

#[test]
fn a_single_hitch_changes_the_lows_even_when_p99_is_unchanged() {
    let mut times = [11_111; 1000];
    times[10] = 12_500;
    times[..10].fill(22_222);
    times[0] = 50_000;
    let s = stats(&mut times, 90).unwrap();
    assert_eq!(s.p99_ms, 12.5);
    assert_eq!(s.over_budget, 11);
    assert!((s.low_1 - 40.0).abs() < 0.001);
    assert_eq!(s.low_01, 20.0);
    assert_eq!((s.slow, s.hitches), (10, 1));
    assert_eq!((s.over_target, s.over_two_ticks), (11, 1));
}

#[test]
fn count_rendered_frames_against_the_fractional_120_hz_budget() {
    let mut times = [8_333; 1000];
    times[..3].copy_from_slice(&[8_334, 16_666, 16_667]);
    let s = stats(&mut times, 120).unwrap();
    assert_eq!((s.over_target, s.over_two_ticks), (3, 1));
    assert_eq!((s.over_budget, s.hitches), (2, 0));
}
