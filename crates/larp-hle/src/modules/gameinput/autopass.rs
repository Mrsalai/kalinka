//! Experimental startup confirmation. Low draw counts are a
//! heuristic, not proof of a particular game screen. Opt in with
//! `LARP_AUTO_PASS=1`; any manual input cancels it.
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

static FRAMES: AtomicU64 = AtomicU64::new(0);
static ENABLED: LazyLock<bool> =
    LazyLock::new(|| std::env::var("LARP_AUTO_PASS").is_ok_and(|v| v.trim() == "1"));
static STATE: LazyLock<Mutex<AutoPass>> =
    LazyLock::new(|| Mutex::new(AutoPass::new(true, Instant::now())));

pub(super) fn configured() -> bool {
    *ENABLED
}

pub(super) fn presented() {
    if configured() {
        FRAMES.fetch_add(1, Ordering::Relaxed);
    }
}

struct AutoPass {
    enabled: bool,
    start: Instant,
    sample: Instant,
    frames: u64,
    draws: u64,
    pressed_until: Option<Instant>,
    attempts: u8,
}

impl AutoPass {
    fn new(enabled: bool, now: Instant) -> Self {
        Self {
            enabled,
            start: now,
            sample: now,
            frames: 0,
            draws: 0,
            pressed_until: None,
            attempts: 0,
        }
    }

    fn poll(&mut self, now: Instant, frames: u64, draws: u64, manual: bool, blocked: bool) -> bool {
        if manual || blocked {
            // A menu or a pipeline hold invalidates a sample. A person's
            // input permanently takes precedence over the automatic press.
            if manual {
                self.enabled = false;
            }
            self.pressed_until = None;
            self.sample = now;
            self.frames = frames;
            self.draws = draws;
            return false;
        }
        if let Some(until) = self.pressed_until {
            if now < until {
                return true;
            }
            self.pressed_until = None;
        }
        if !self.enabled {
            return false;
        }
        if now.duration_since(self.start) >= Duration::from_secs(300) {
            self.enabled = false;
            return false;
        }
        if now.duration_since(self.sample) < Duration::from_secs(2) {
            return false;
        }
        let frame_delta = frames.saturating_sub(self.frames);
        let draw_delta = draws.saturating_sub(self.draws);
        self.sample = now;
        self.frames = frames;
        self.draws = draws;
        if frame_delta >= 30
            && (draw_delta > 200 * frame_delta
                || (self.attempts > 0 && draw_delta < 5 * frame_delta))
        {
            self.enabled = false;
        } else if frame_delta >= 30
            && draw_delta >= 5 * frame_delta
            && draw_delta <= 20 * frame_delta
        {
            self.attempts += 1;
            if self.attempts >= 10 {
                self.enabled = false;
            }
            self.pressed_until = Some(now + Duration::from_millis(250));
            tracing::info!(
                frame_delta,
                draw_delta,
                attempt = self.attempts,
                "auto pass: sent virtual confirm (low draw-count heuristic)"
            );
            return true;
        }
        false
    }
}

pub(super) fn confirm(manual: bool, menu: bool, holding: bool) -> bool {
    if !configured() {
        return false;
    }
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if !state.enabled && state.pressed_until.is_none() {
        return false;
    }
    state.poll(
        Instant::now(),
        FRAMES.load(Ordering::Relaxed),
        larp_gpu::total_draws(),
        manual,
        menu || holding,
    )
}

pub(super) fn mouse_pressed() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    // SAFETY: querying the state of the two ordinary mouse buttons.
    unsafe { GetAsyncKeyState(1) < 0 || GetAsyncKeyState(2) < 0 }
}

pub(super) fn game_focused() -> bool {
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId,
    };
    // SAFETY: the API writes one process id, and accepts a null window.
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(GetForegroundWindow(), &mut pid);
        pid != 0 && pid == GetCurrentProcessId()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retries_only_while_low_draw_screen_remains() {
        let t = Instant::now();
        let mut a = AutoPass::new(true, t);
        assert!(!a.poll(t + Duration::from_secs(1), 60, 660, false, false));
        assert!(a.poll(t + Duration::from_secs(2), 120, 1320, false, false));
        assert!(a.poll(t + Duration::from_millis(2100), 126, 1386, false, false));
        assert!(!a.poll(t + Duration::from_secs(3), 180, 1980, false, false));
        assert!(a.poll(t + Duration::from_secs(5), 300, 3300, false, false));
        assert!(!a.poll(t + Duration::from_secs(7), 420, 3420, false, false));
        assert!(!a.poll(t + Duration::from_secs(9), 540, 4740, false, false));
    }
    #[test]
    fn manual_input_and_world_cancel() {
        let t = Instant::now();
        let mut a = AutoPass::new(true, t);
        assert!(!a.poll(t, 0, 0, true, false));
        assert!(!a.poll(t + Duration::from_secs(2), 120, 1320, false, false));
        let mut a = AutoPass::new(true, t);
        assert!(!a.poll(t + Duration::from_secs(2), 120, 30000, false, false));
        assert!(!a.poll(t + Duration::from_secs(4), 240, 31320, false, false));
    }

    #[test]
    fn one_draw_loading_screen_does_not_consume_the_press() {
        let t = Instant::now();
        let mut a = AutoPass::new(true, t);
        assert!(!a.poll(t + Duration::from_secs(2), 120, 120, false, false));
        assert!(a.poll(t + Duration::from_secs(4), 240, 1440, false, false));
    }

    #[test]
    fn blocked_samples_reset_and_retry_count_is_bounded() {
        let t = Instant::now();
        let mut a = AutoPass::new(true, t);
        assert!(!a.poll(t + Duration::from_secs(2), 120, 1320, false, true));
        assert!(!a.poll(t + Duration::from_secs(3), 180, 1980, false, false));
        for i in 0..10 {
            let n = i + 1;
            assert!(a.poll(
                t + Duration::from_secs(2 + 2 * n),
                120 + 120 * n,
                1320 + 1320 * n,
                false,
                false
            ));
            assert!(!a.poll(
                t + Duration::from_millis(2250 + 2000 * n),
                121 + 120 * n,
                1331 + 1320 * n,
                false,
                false
            ));
        }
        assert!(!a.poll(t + Duration::from_secs(25), 1500, 16500, false, false));
    }

    #[test]
    fn no_frames_and_timeout_do_not_send_input() {
        let t = Instant::now();
        let mut a = AutoPass::new(true, t);
        assert!(!a.poll(t + Duration::from_secs(2), 0, 0, false, false));
        assert!(!a.poll(t + Duration::from_secs(300), 120, 1320, false, false));
    }
}
