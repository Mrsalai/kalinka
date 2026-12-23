//! Read-only mirror of the title's Cutscene Prestream and `>300m` camera-cut
//! state (`game_scarlett_master.exe` `1.0.2.1`), used to align host D3D12
//! cache eviction (`mips`, `shadow`/`host`, `sparse`) with the console's
//! instant shot-cut eviction.
//!
//! On the console, entering a cutscene Prestream (`0x142282b20`, flags
//! `0x14AB44324 & 0x1C0`) replaces entity scoring with `0x142282d20`
//! (`score = -(virtual_bytes + physical_bytes)` → unconditional Queue 1
//! eviction, largest assets first) and unloads every completed shot across
//! six Prestream subsystems (`0x14227c000` → `0x14227f0b0` × 6). Separately,
//! any single-frame camera jump exceeding `300.0m` (`0x140CA346B`) sets
//! `g_camera_cut_until_frame` (`0x147455B30 = frame + 3`).
//!
//! On PC, host-side caches (`mips::Store::kept`, `shadow::LOOSE`, `sparse`
//! idle tiles) otherwise keep previous-location VRAM/RAM alive for seconds
//! after the title itself has already evicted the shot. Observing these three
//! read-only globals (no detours, no code patches) lets host caches tighten
//! eviction strictly during cutscenes and hard camera cuts while leaving
//! normal gameplay behavior completely unchanged.

use std::sync::atomic::{
    AtomicBool, AtomicU64,
    Ordering::{Acquire, Relaxed, Release},
};
use std::sync::{Mutex, OnceLock};

/// Exact bits `6 | 7 | 8` (`0x1C0`) tested in `0x142282b27` (`test al, 0xc0; bt eax, 8`)
/// to detect when the cutscene Prestream engine has taken over streaming.
const PRESTREAM_ACTIVE_MASK: u32 = 0x1C0;
/// How long after a `>300m` camera cut host caches stay in fast-reclaim mode.
const CAMERA_CUT_WINDOW_MS: u64 = 3_000;
/// How long after a cutscene Prestream shot transition host caches stay in fast-reclaim mode.
const SHOT_CUT_WINDOW_MS: u64 = 2_000;
/// Maximum consecutive failed frame reads before stale `PRESTREAM_ACTIVE` state
/// is cleared and the next successful sample re-baselines without emitting
/// spurious cut or load-complete events.
const MAX_STALE_READ_FAILURES: u32 = 8;

/// Live mapped addresses of the title's read-only cutscene/cut/load globals.
#[derive(Clone, Copy, Debug)]
pub struct Title {
    /// `g_prestream_flags` (`u32`, `0x14AB44324`).
    pub prestream_flags: usize,
    /// `g_prestream_active_shot` (`u64` pointer, `0x14AB44328`).
    pub active_shot: usize,
    /// `g_camera_cut_until_frame` (`i32`, `0x147455B30`, initialized to `i32::MIN`).
    pub camera_cut_until: usize,
    /// `g_loading_all_requested` (`u8`, `0x14AB731E0`): `1` while
    /// `CStreaming::LoadAllRequestedObjects` (`0x141C82B20`) pumps a blocking
    /// scene/mission/respawn/teleport load, `0` once complete.
    pub loading_all_requested: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Events {
    active: bool,
    prestream_entered: bool,
    prestream_exited: bool,
    shot_cut: bool,
    camera_cut: bool,
    scene_load_done: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PollStep {
    Observed(Events),
    StaleCleared,
    Skipped,
}

#[derive(Debug)]
struct Tracker {
    last_frame: Option<u64>,
    prestream_active: bool,
    last_shot: u64,
    last_camera_cut_until: i32,
    loading_all: bool,
    consecutive_read_failures: u32,
    needs_resync: bool,
}

impl Tracker {
    const fn new() -> Self {
        Self {
            last_frame: None,
            prestream_active: false,
            last_shot: 0,
            last_camera_cut_until: i32::MIN,
            loading_all: false,
            consecutive_read_failures: 0,
            needs_resync: false,
        }
    }

    fn advance_frame(&mut self, frame: u64) -> bool {
        if self.last_frame.is_some_and(|prev| frame <= prev) {
            return false;
        }
        self.last_frame = Some(frame);
        true
    }

    fn step_sample(&mut self, sample: Option<(u32, u64, i32, u8)>) -> PollStep {
        let Some((flags, shot, cut_until, loading_all)) = sample else {
            self.consecutive_read_failures = self.consecutive_read_failures.saturating_add(1);
            if self.consecutive_read_failures >= MAX_STALE_READ_FAILURES
                && (self.prestream_active || !self.needs_resync)
            {
                self.prestream_active = false;
                self.last_shot = 0;
                self.loading_all = false;
                self.needs_resync = true;
                return PollStep::StaleCleared;
            }
            return PollStep::Skipped;
        };
        self.consecutive_read_failures = 0;
        if self.needs_resync {
            self.needs_resync = false;
            let active = (flags & PRESTREAM_ACTIVE_MASK) != 0;
            self.prestream_active = active;
            self.last_shot = shot;
            self.last_camera_cut_until = cut_until;
            self.loading_all = loading_all != 0;
            return PollStep::Observed(Events {
                active,
                prestream_entered: active,
                ..Events::default()
            });
        }
        PollStep::Observed(self.observe(flags, shot, cut_until, loading_all))
    }

    fn observe(&mut self, flags: u32, shot: u64, cut_until: i32, loading_all: u8) -> Events {
        let active = (flags & PRESTREAM_ACTIVE_MASK) != 0;
        // `0x141F69530` writes `current_frame + 3` (>= 3); require `> 0` so
        // zero-initialized `.bss` before title startup never fires a false cut.
        let camera_cut = cut_until > 0 && cut_until != self.last_camera_cut_until;
        if cut_until != self.last_camera_cut_until {
            self.last_camera_cut_until = cut_until;
        }
        let shot_cut = (active || self.prestream_active) && shot != self.last_shot && self.last_shot != 0;
        self.last_shot = shot;
        let prestream_entered = active && !self.prestream_active;
        let prestream_exited = !active && self.prestream_active;
        self.prestream_active = active;
        let now_loading = loading_all != 0;
        let scene_load_done = self.loading_all && !now_loading;
        self.loading_all = now_loading;
        Events {
            active,
            prestream_entered,
            prestream_exited,
            shot_cut,
            camera_cut,
            scene_load_done,
        }
    }
}

static TITLE: OnceLock<Title> = OnceLock::new();
static TRACKER: Mutex<Tracker> = Mutex::new(Tracker::new());
/// Highest frame number already polled (0 = none polled yet; frames start at 1
/// on the first origin event, and frame 0 is still polled once via `Tracker::last_frame`).
static LAST_FRAME: AtomicU64 = AtomicU64::new(0);
static PRESTREAM_ACTIVE: AtomicBool = AtomicBool::new(false);
static LAST_CAMERA_CUT_MS: AtomicU64 = AtomicU64::new(0);
static LAST_SHOT_CUT_MS: AtomicU64 = AtomicU64::new(0);
static CAMERA_CUT_EPOCH: AtomicU64 = AtomicU64::new(0);

fn parse_enabled(val: Option<&str>) -> bool {
    matches!(
        val.map(str::trim),
        Some(v) if v == "1"
            || v.eq_ignore_ascii_case("on")
            || v.eq_ignore_ascii_case("true")
            || v.eq_ignore_ascii_case("yes")
    )
}

/// Opt-in switch: `LARP_CUTSCENE_MEM=1` (or `on`/`true`/`yes`) enables
/// cutscene/camera-cut host-eviction alignment and upscaler/FG camera-cut
/// resets (default off).
pub(crate) fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| parse_enabled(std::env::var("LARP_CUTSCENE_MEM").ok().as_deref()))
}

fn publish_camera_cut(stamp: u64) {
    LAST_CAMERA_CUT_MS.fetch_max(stamp, Relaxed);
    // Release pairs with Acquire in `camera_cut_epoch()` so any reader observing
    // the incremented epoch is guaranteed to see the updated `LAST_CAMERA_CUT_MS`.
    CAMERA_CUT_EPOCH.fetch_add(1, Release);
}

/// Registers the verified mapped addresses of the title's cutscene/cut globals.
/// Call once after the build hash is confirmed and before the title runs.
pub fn install(title: Title) {
    if !enabled() {
        tracing::debug!("cutscene: host eviction alignment disabled (set LARP_CUTSCENE_MEM=1 to enable)");
        return;
    }
    if title.prestream_flags == 0
        || title.active_shot == 0
        || title.camera_cut_until == 0
        || title.loading_all_requested == 0
    {
        return;
    }
    if !title.prestream_flags.is_multiple_of(4)
        || !title.active_shot.is_multiple_of(8)
        || !title.camera_cut_until.is_multiple_of(4)
    {
        tracing::warn!("cutscene: misaligned title globals, ignoring");
        return;
    }
    let _ = TITLE.set(title);
    tracing::debug!(
        flags = format_args!("{:#x}", title.prestream_flags),
        shot = format_args!("{:#x}", title.active_shot),
        cut = format_args!("{:#x}", title.camera_cut_until),
        load_all = format_args!("{:#x}", title.loading_all_requested),
        "cutscene: observing title Prestream, >300m camera-cut, and LoadAllRequestedObjects globals"
    );
}

/// Samples the title's cutscene/camera-cut globals at most once per frame.
pub(crate) fn poll(now_ms: u64) {
    let Some(t) = TITLE.get() else {
        return;
    };
    let frame = crate::frame::current();
    if frame != 0 && frame <= LAST_FRAME.load(Relaxed) {
        return;
    }
    let Ok(mut tracker) = TRACKER.try_lock() else {
        return;
    };
    if !tracker.advance_frame(frame) {
        return;
    }
    LAST_FRAME.fetch_max(frame, Relaxed);
    let sample = {
        let mut flags_b = [0u8; 4];
        let mut shot_b = [0u8; 8];
        let mut cut_b = [0u8; 4];
        let mut load_b = [0u8; 1];
        if !crate::host::read_title(t.prestream_flags as *const u8, &mut flags_b)
            || !crate::host::read_title(t.active_shot as *const u8, &mut shot_b)
            || !crate::host::read_title(t.camera_cut_until as *const u8, &mut cut_b)
            || !crate::host::read_title(t.loading_all_requested as *const u8, &mut load_b)
        {
            None
        } else {
            Some((
                u32::from_le_bytes(flags_b),
                u64::from_le_bytes(shot_b),
                i32::from_le_bytes(cut_b),
                load_b[0],
            ))
        }
    };
    let ev = match tracker.step_sample(sample) {
        PollStep::Observed(ev) => ev,
        PollStep::StaleCleared => {
            PRESTREAM_ACTIVE.store(false, Relaxed);
            drop(tracker);
            tracing::debug!(
                failures = MAX_STALE_READ_FAILURES,
                "cutscene: cleared stale prestream state after repeated failed reads"
            );
            return;
        }
        PollStep::Skipped => return,
    };
    let (flags, shot, cut_until, _) = sample.expect("PollStep::Observed requires Some(sample)");
    // Publish atomics under `TRACKER` so concurrent `host::tick()` callers
    // (frame origin, submission sweep, stall watchdog) can never overwrite a
    // newer frame's state with an older frame's observation.
    let stamp = now_ms.max(crate::host::now_ms()).max(1);
    PRESTREAM_ACTIVE.store(ev.active, Relaxed);
    if ev.camera_cut || ev.scene_load_done {
        publish_camera_cut(stamp);
    }
    if ev.shot_cut {
        LAST_SHOT_CUT_MS.fetch_max(stamp, Relaxed);
    }
    drop(tracker);
    log_events(ev, flags, shot, cut_until);
}

fn log_events(ev: Events, flags: u32, shot: u64, cut_until: i32) {
    if ev.camera_cut {
        tracing::info!(cut_until, "cutscene: >300m camera cut detected");
    }
    if ev.scene_load_done {
        tracing::info!("cutscene: LoadAllRequestedObjects completed");
    }
    if ev.shot_cut {
        tracing::debug!(shot = format_args!("{shot:#x}"), "cutscene: prestream shot transition");
    }
    if ev.prestream_entered {
        tracing::info!(flags = format_args!("{flags:#x}"), "cutscene: prestream entered");
    } else if ev.prestream_exited {
        tracing::info!("cutscene: prestream exited");
    }
}

fn within_window(last_ms: u64, now_ms: u64, window_ms: u64) -> bool {
    last_ms != 0 && now_ms.saturating_sub(last_ms) < window_ms
}

/// True while the title's Cutscene Prestream engine (`0x142282b20`) is active.
pub(crate) fn prestream_active() -> bool {
    PRESTREAM_ACTIVE.load(Relaxed)
}

/// True for [`CAMERA_CUT_WINDOW_MS`] after a `>300m` single-frame camera jump.
pub(crate) fn recent_camera_cut(now_ms: u64) -> bool {
    within_window(LAST_CAMERA_CUT_MS.load(Acquire), now_ms, CAMERA_CUT_WINDOW_MS)
}

/// True for [`SHOT_CUT_WINDOW_MS`] after a cutscene Prestream shot transition.
pub(crate) fn recent_shot_cut(now_ms: u64) -> bool {
    within_window(LAST_SHOT_CUT_MS.load(Relaxed), now_ms, SHOT_CUT_WINDOW_MS)
}

/// True shortly after either a `>300m` camera cut or a cutscene shot transition.
pub(crate) fn recent_cut(now_ms: u64) -> bool {
    recent_camera_cut(now_ms) || recent_shot_cut(now_ms)
}

/// True while cutscene Prestream is active or shortly after a camera/shot cut.
pub(crate) fn active_or_recent_cut(now_ms: u64) -> bool {
    prestream_active() || recent_cut(now_ms)
}

/// Monotonic count of observed `>300m` camera cuts.
pub(crate) fn camera_cut_epoch() -> u64 {
    CAMERA_CUT_EPOCH.load(Acquire)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracker_detects_prestream_shot_transitions_and_300m_camera_cuts() {
        let mut t = Tracker::new();

        // Idle gameplay with zero-initialized `.bss` or uninitialized i32::MIN: no events.
        assert_eq!(t.observe(0, 0, 0, 0), Events::default());
        let ev = t.observe(0, 0, i32::MIN, 0);
        assert_eq!(ev, Events::default());

        // Enter cutscene Prestream (bit 6 = 0x40) with first shot pointer: no shot cut yet.
        let ev = t.observe(0x40, 0x1000, i32::MIN, 0);
        assert!(ev.active && ev.prestream_entered && !ev.prestream_exited);
        assert!(!ev.shot_cut && !ev.camera_cut && !ev.scene_load_done);

        // Same shot stays active: no transition.
        let ev = t.observe(0x80, 0x1000, i32::MIN, 0);
        assert!(ev.active && !ev.prestream_entered && !ev.shot_cut && !ev.camera_cut);

        // Cut to next shot (0x1000 -> 0x2000) AND >300m camera jump (frame + 3 = 123).
        let ev = t.observe(0x100, 0x2000, 123, 0);
        assert!(ev.active && ev.shot_cut && ev.camera_cut);

        // Next frame still holds cut_until == 123: must NOT re-trigger camera_cut.
        let ev = t.observe(0x100, 0x2000, 123, 0);
        assert!(ev.active && !ev.shot_cut && !ev.camera_cut);

        // Shot ends (0x2000 -> 0) and Prestream exits: triggers both shot_cut and prestream_exited.
        let ev = t.observe(0, 0, 123, 0);
        assert!(!ev.active && ev.prestream_exited && ev.shot_cut && !ev.camera_cut);

        // Gameplay camera cut (teleport >300m, frame + 3 = 500) outside Prestream.
        let ev = t.observe(0, 0, 500, 0);
        assert!(!ev.active && !ev.shot_cut && ev.camera_cut);

        // Blocking LoadAllRequestedObjects (0 -> 1 -> 1 -> 0): fires scene_load_done once on 1 -> 0.
        assert_eq!(t.observe(0, 0, 500, 1), Events::default());
        assert_eq!(t.observe(0, 0, 500, 1), Events::default());
        let ev = t.observe(0, 0, 500, 0);
        assert!(ev.scene_load_done && !ev.camera_cut && !ev.active);
        assert_eq!(t.observe(0, 0, 500, 0), Events::default());
    }

    #[test]
    fn cut_windows_expire_cleanly_and_handle_zero_timestamp() {
        assert!(!within_window(0, 0, CAMERA_CUT_WINDOW_MS));
        assert!(!within_window(0, 100, CAMERA_CUT_WINDOW_MS));
        assert!(within_window(1_000, 1_000, CAMERA_CUT_WINDOW_MS));
        assert!(within_window(1_000, 3_999, CAMERA_CUT_WINDOW_MS));
        assert!(!within_window(1_000, 4_000, CAMERA_CUT_WINDOW_MS));
        assert!(within_window(1_000, 2_999, SHOT_CUT_WINDOW_MS));
        assert!(!within_window(1_000, 3_000, SHOT_CUT_WINDOW_MS));
    }

    #[test]
    fn tracker_frame_gate_is_strictly_monotonic() {
        let mut t = Tracker::new();
        assert!(t.advance_frame(0));
        assert!(!t.advance_frame(0));
        assert!(t.advance_frame(1));
        assert!(!t.advance_frame(1));
        assert!(t.advance_frame(5));
        assert!(!t.advance_frame(4));
        assert!(!t.advance_frame(5));
        assert!(t.advance_frame(6));
    }

    #[test]
    fn enabled_switch_defaults_off_and_honors_opt_in_values() {
        assert!(!parse_enabled(None));
        assert!(!parse_enabled(Some("")));
        assert!(!parse_enabled(Some("0")));
        assert!(!parse_enabled(Some(" 0 ")));
        assert!(!parse_enabled(Some("off")));
        assert!(!parse_enabled(Some("false")));
        assert!(parse_enabled(Some("1")));
        assert!(parse_enabled(Some(" 1 ")));
        assert!(parse_enabled(Some("on")));
        assert!(parse_enabled(Some("ON")));
        assert!(parse_enabled(Some("true")));
        assert!(parse_enabled(Some("yes")));
    }

    #[test]
    fn publish_camera_cut_makes_timestamp_visible_before_epoch() {
        let before = camera_cut_epoch();
        publish_camera_cut(10_000);
        let after = camera_cut_epoch();
        assert!(after > before);
        assert!(recent_camera_cut(10_500));
        assert!(!recent_camera_cut(10_000 + CAMERA_CUT_WINDOW_MS));
    }

    #[test]
    fn bounded_stale_state_clears_after_repeated_read_failures_and_recovers_cleanly() {
        let mut t = Tracker::new();

        // Entry into prestream with active shot, camera cut, and blocking load.
        assert_eq!(
            t.step_sample(Some((0x40, 0x1000, 123, 1))),
            PollStep::Observed(Events {
                active: true,
                prestream_entered: true,
                camera_cut: true,
                ..Events::default()
            })
        );
        assert!(t.prestream_active);

        // Transient failed reads below the bound keep state intact and recover with zero spurious events.
        for _ in 0..MAX_STALE_READ_FAILURES - 1 {
            assert_eq!(t.step_sample(None), PollStep::Skipped);
            assert!(t.prestream_active);
        }
        assert_eq!(
            t.step_sample(Some((0x40, 0x1000, 123, 1))),
            PollStep::Observed(Events { active: true, ..Events::default() })
        );
        assert_eq!(t.consecutive_read_failures, 0);

        // Repeated failed reads reaching the bound clear stale prestream state once.
        for _ in 0..MAX_STALE_READ_FAILURES - 1 {
            assert_eq!(t.step_sample(None), PollStep::Skipped);
            assert!(t.prestream_active);
        }
        assert_eq!(t.step_sample(None), PollStep::StaleCleared);
        assert!(!t.prestream_active);
        assert_eq!(t.step_sample(None), PollStep::Skipped);
        assert!(!t.prestream_active);

        // Recovery into gameplay with changed `cut_until` and cleared `loading_all`
        // re-baselines with zero spurious cut, shot-cut, or load-complete events.
        assert_eq!(t.step_sample(Some((0, 0, 500, 0))), PollStep::Observed(Events::default()));

        // Normal detection resumes immediately on subsequent frames.
        assert_eq!(
            t.step_sample(Some((0, 0, 600, 1))),
            PollStep::Observed(Events { camera_cut: true, ..Events::default() })
        );
        assert_eq!(
            t.step_sample(Some((0, 0, 600, 0))),
            PollStep::Observed(Events { scene_load_done: true, ..Events::default() })
        );

        // Stale clear followed by recovery into active prestream only reports `prestream_entered`.
        for _ in 0..MAX_STALE_READ_FAILURES - 1 {
            assert_eq!(t.step_sample(None), PollStep::Skipped);
        }
        assert_eq!(t.step_sample(None), PollStep::StaleCleared);
        assert_eq!(
            t.step_sample(Some((0x40, 0x2000, 700, 0))),
            PollStep::Observed(Events {
                active: true,
                prestream_entered: true,
                ..Events::default()
            })
        );
    }
}
