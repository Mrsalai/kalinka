//! What the layer sees of the game's state, for the Discord presence's
//! status (`larp_hle::discord`): the pipelines being made (with their
//! progress), the frames presented and how much they draw. A frame that runs
//! [`WORLD_DRAWS`] draws or more is taken as one of the world; menus and
//! loading screens draw far fewer.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// Draws of a frame from which it is taken as one of the world.
pub const WORLD_DRAWS: u64 = 500;

fn epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

/// Milliseconds since [`epoch`] plus one (0: never).
fn stamp() -> u64 {
    epoch().elapsed().as_millis() as u64 + 1
}

static PRESENTED: AtomicU64 = AtomicU64::new(0);
static WORLD: AtomicU64 = AtomicU64::new(0);
static FIRST_WORLD_FRAME: OnceLock<u64> = OnceLock::new();

/// Approximation of the first playable area. No save data is read.
pub(crate) fn first_world_frame() -> Option<u64> {
    FIRST_WORLD_FRAME.get().copied()
}
/// Pipelines made and to make while their progress shows: made in the low
/// half, all in the high; 0 when none shows.
static SHADERS: AtomicU64 = AtomicU64::new(0);

/// At a present: the draws run since the last one.
pub(crate) fn frame(draws: u64) {
    let now = stamp();
    PRESENTED.store(now, Relaxed);
    if draws >= WORLD_DRAWS {
        FIRST_WORLD_FRAME.get_or_init(crate::frame::current);
        WORLD.store(now, Relaxed);
    }
}

/// The pipelines' progress as shown (`None`: not shown).
pub(crate) fn shaders(progress: Option<(u64, u64)>) {
    SHADERS.store(progress.map_or(0, |(made, of)| (of.min(u32::MAX as u64) << 32) | made.min(u32::MAX as u64)), Relaxed);
}

/// The state as it stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Now {
    /// Pipelines made and to make, while the layer shows their progress.
    pub shaders: Option<(u64, u64)>,
    /// Since the last present; `None` before the first.
    pub since_present: Option<Duration>,
    /// Since the last frame of the world; `None` before the first.
    pub since_world: Option<Duration>,
}

pub fn now() -> Now {
    let at = stamp();
    let ago = |s: u64| (s != 0).then(|| Duration::from_millis(at.saturating_sub(s)));
    let s = SHADERS.load(Relaxed);
    Now {
        shaders: (s != 0).then_some((s & 0xFFFF_FFFF, s >> 32)),
        since_present: ago(PRESENTED.load(Relaxed)),
        since_world: ago(WORLD.load(Relaxed)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_and_frames_are_kept() {
        shaders(Some((45, 100)));
        assert_eq!(now().shaders, Some((45, 100)));
        shaders(None);
        assert_eq!(now().shaders, None);
        frame(10);
        let n = now();
        assert!(n.since_present.is_some());
        frame(WORLD_DRAWS);
        assert!(now().since_world.is_some());
    }
}
