//! Switches and counters for picture faults that come after minutes of play:
//! noise on textures, black flashes. Each stands for one suspected cause, is
//! off by default, and is there to prove that cause or strike it out.
//!
//! A switch set to `count` changes nothing and counts how often the suspected
//! thing happens; set to `1` it also closes the hole (or, for a fill, shows
//! it). Every thirty seconds, with any of them set:
//! `picture faults [switches]: <what>: since the last line (since the start)`.

mod fill;
pub(crate) mod late;
pub(crate) mod rest;

pub(crate) use fill::fresh;

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// How far a switch goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Off,
    Count,
    On,
}

impl Mode {
    fn of(value: Option<&str>) -> Mode {
        match value.map(str::trim) {
            None | Some("" | "0") => Mode::Off,
            Some("count" | "check") => Mode::Count,
            Some(_) => Mode::On,
        }
    }

    pub fn counts(self) -> bool {
        self != Mode::Off
    }
}

/// The switches, in [`SWITCHES`]' order.
#[derive(Clone, Copy)]
pub enum Switch {
    /// Cached views of a list that a later part of it, or a draw behind a
    /// write, would take again unread.
    CutCaches,
    /// The host slot of a view slot the title freed, which waits for the
    /// lists that may read it (`crate::vendor`, `radeon_descriptor_holds`).
    /// `0` and `count` make it null at once, but on AMD.
    DescriptorHolds,
    /// What a new texture in a heap holds before its first upload: the
    /// texture that lay there before. `1` fills it with one colour
    /// ([`fill`]).
    TextureFill,
    /// Pieces of the texture heaps taken again right after they came back
    /// ([`rest`]).
    PieceRest,
    /// Title memory that changed between a list's recording and its
    /// submission ([`late`]).
    LateReads,
    /// Blocks of the engine's material constants taken again early. `engine`
    /// (that is, on) leaves their placing to the engine.
    MaterialPool,
    /// Pointers the engine frees that are no addresses.
    FreeCheck,
}

const SWITCHES: [&str; 7] = [
    "LARP_CUT_CACHES",
    "LARP_DESCRIPTOR_HOLDS",
    "LARP_TEXTURE_FILL",
    "LARP_PIECE_REST",
    "LARP_LATE_READS",
    "LARP_MATERIAL_POOL",
    "LARP_FREE_CHECK",
];

/// What `switch` is set to.
#[inline]
pub fn mode(switch: Switch) -> Mode {
    static MODES: OnceLock<[Mode; SWITCHES.len()]> = OnceLock::new();
    MODES.get_or_init(|| SWITCHES.map(|name| Mode::of(std::env::var(name).ok().as_deref())))[switch as usize]
}

/// What is counted, in [`NAMES`]' order.
#[derive(Clone, Copy)]
pub enum N {
    ViewOfOtherPart,
    ViewBehindWrite,
    BufferNulledEarly,
    OtherNulledEarly,
    NullHeldBack,
    Filled,
    NotFilled,
    ViewWhileLoading,
    UploadWhileLoading,
    LetGoWhileLoading,
    PieceTakenEarly,
    PieceRoused,
    MaterialTaken,
    MaterialTakenEarly,
    OddFree,
}

const NAMES: [&str; 15] = [
    "cached views taken again by a later part of a cut list",
    "cached views taken again behind a write",
    "slots of buffers made null while a list may read them",
    "slots of other views made null while a list may read them",
    "nulls held back (asked again while held)",
    "new textures filled with the colour",
    "new textures of a kind that is not filled",
    "views made of a texture DirectStorage still writes",
    "uploads queued into a texture DirectStorage still writes",
    "textures let go by all but their load",
    "pieces taken again while submissions from before their return run",
    "pieces that could not rest, for room",
    "material blocks taken that were freed before",
    "material blocks taken while submissions from before their return run",
    "pointers freed by the engine that are no addresses",
];

static COUNTS: [[AtomicU64; 2]; NAMES.len()] = [const { [const { AtomicU64::new(0) }; 2] }; NAMES.len()];

pub fn add(n: N, by: u64) {
    COUNTS[n as usize][0].fetch_add(by, Relaxed);
}

/// Where the calls that led here return to, the nearest first.
pub fn calls() -> Vec<usize> {
    let mut frames = [std::ptr::null_mut(); 24];
    // SAFETY: room for as many frames of this thread's own stack.
    let n = unsafe {
        windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace(
            1,
            frames.len() as u32,
            frames.as_mut_ptr(),
            std::ptr::null_mut(),
        )
    };
    frames[..usize::from(n)].iter().map(|&f| f as usize).collect()
}

/// The last submission begun, and the last the card has finished.
pub fn submissions() -> (u64, u64) {
    (crate::host::started(), crate::host::finished())
}

/// Called with the frame line, says it every thirty seconds.
pub(crate) fn report() {
    static LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    static SET: OnceLock<String> = OnceLock::new();
    let set = SET.get_or_init(|| {
        let set: Vec<_> = SWITCHES
            .iter()
            .filter_map(|name| std::env::var(name).ok().map(|v| (name, v)))
            .filter(|(_, v)| Mode::of(Some(v)).counts())
            .map(|(name, v)| format!("{name}={v}"))
            .collect();
        set.join(" ")
    });
    if set.is_empty() {
        return;
    }
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.is_some_and(|l| l.elapsed().as_secs() < 30) {
        return;
    }
    *last = Some(std::time::Instant::now());
    let counts: Vec<_> = COUNTS
        .iter()
        .map(|[now, all]| {
            let now = now.swap(0, Relaxed);
            (now, all.fetch_add(now, Relaxed) + now)
        })
        .collect();
    tracing::info!("picture faults [{set}]:{}", said(&counts));
    late::report();
}

/// The counts that were ever other than 0.
fn said(counts: &[(u64, u64)]) -> String {
    let line: Vec<_> = NAMES
        .iter()
        .zip(counts)
        .filter(|(_, (_, all))| *all != 0)
        .map(|(name, (now, all))| format!(" {name}: {now} ({all})"))
        .collect();
    if line.is_empty() { " nothing counted".into() } else { line.join(";") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_switch_is_off_until_it_is_set() {
        for off in [None, Some(""), Some("0"), Some(" 0 ")] {
            assert_eq!(Mode::of(off), Mode::Off);
        }
        assert_eq!(Mode::of(Some("count")), Mode::Count);
        assert_eq!(Mode::of(Some("check")), Mode::Count);
        assert_eq!(Mode::of(Some("1")), Mode::On);
    }

    #[test]
    fn only_what_was_counted_is_said() {
        let mut counts = [(0, 0); NAMES.len()];
        assert_eq!(said(&counts), " nothing counted");
        counts[1] = (0, 3);
        assert_eq!(said(&counts), format!(" {}: 0 (3)", NAMES[1]));
    }
}
