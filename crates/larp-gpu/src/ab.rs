//! Two ways of doing the same compared in one run
//! (`LARP_AB=<what>[,<what>...]`, `LARP_AB_SECONDS`, 5 unless asked otherwise).
//!
//! A notebook that gets hot is 10% slower at the end of an hour than at its
//! start, so runs made one after the other cannot tell a few percent apart.
//! Here the ways change every few seconds, in the order old, new, new, old,
//! which a steady drift cancels out of. What was in flight at a change is not
//! measured ([`SETTLE`]). Each stretch is a line in the log: its way, frames,
//! seconds, and the processor's time of the translation threads and of the
//! whole program. `ab.py` adds them up.
//!
//! Only what asks [`new`] takes part. It has to give the same picture both
//! ways at any time, also for a list begun one way and ended the other.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle, FILETIME};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetCurrentThread, GetProcessTimes, GetThreadTimes};

/// Not measured after a change.
const SETTLE: Duration = Duration::from_millis(500);

/// What can be compared.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(usize)]
pub(crate) enum What {
    /// Tables bound from the twin of slot numbers (`crate::slotwords`).
    Bind,
    /// Long lists in parts (`crate::list::thin`).
    Split,
    /// Submissions prepared and sent by a thread of ours (`crate::submitahead`).
    Ahead,
    /// Host lists recorded by the title's own threads (`crate::list::thin`).
    Direct,
}
const KINDS: usize = 4;
const NAMES: [&str; KINDS] = ["bind", "split", "ahead", "direct"];

fn asked() -> &'static [bool; KINDS] {
    static ASKED: OnceLock<[bool; KINDS]> = OnceLock::new();
    ASKED.get_or_init(|| {
        let raw = std::env::var("LARP_AB").unwrap_or_default();
        let asked = parse(&raw);
        if asked.contains(&true) {
            tracing::info!(what = raw, seconds = length().as_secs_f32(), "ab: old and new in turn in this run");
        }
        asked
    })
}

fn parse(raw: &str) -> [bool; KINDS] {
    let words: Vec<_> = raw.split(',').map(|w| w.trim().to_ascii_lowercase()).collect();
    NAMES.map(|n| words.iter().any(|w| w == n))
}

fn length() -> Duration {
    static LENGTH: OnceLock<Duration> = OnceLock::new();
    *LENGTH.get_or_init(|| {
        let s = std::env::var("LARP_AB_SECONDS").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(5.0);
        Duration::from_secs_f32(s.clamp(1.0, 600.0))
    })
}

static NEW: AtomicBool = AtomicBool::new(false);

/// Whether `what` is compared in this run: its preparations are then made
/// whichever way it is.
#[inline]
pub(crate) fn compared(what: What) -> bool {
    asked()[what as usize]
}

/// Whether `what` is done the new way now: in turn if it is compared, else as
/// its own switch says (`set`).
#[inline]
pub(crate) fn new(what: What, set: bool) -> bool {
    if compared(what) { NEW.load(Relaxed) } else { set }
}

/// Handles of the translation threads.
static THREADS: Mutex<Vec<usize>> = Mutex::new(Vec::new());

/// This thread translates lists.
pub(crate) fn translates() {
    if !asked().contains(&true) {
        return;
    }
    let mut handle = std::ptr::null_mut();
    // SAFETY: the thread's own pseudo-handle made into one others may use.
    let ok = unsafe {
        let me = GetCurrentProcess();
        DuplicateHandle(me, GetCurrentThread(), me, &mut handle, 0, 0, DUPLICATE_SAME_ACCESS)
    };
    if ok != 0 {
        THREADS.lock().unwrap_or_else(|e| e.into_inner()).push(handle as usize);
    }
}

/// Milliseconds of the processor: the translation threads', the program's.
fn spent() -> [f64; 2] {
    let ms = |t: [FILETIME; 2]| {
        t.iter().map(|t| (u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime)) as f64 / 1e4).sum::<f64>()
    };
    // SAFETY: room for the four times; handles of threads that run for good.
    let ask = |f: &dyn Fn(*mut FILETIME, *mut FILETIME, *mut FILETIME, *mut FILETIME) -> i32| {
        let mut t: [FILETIME; 4] = unsafe { std::mem::zeroed() };
        let [a, b, c, d] = &mut t;
        if f(a, b, c, d) == 0 { 0.0 } else { ms([t[2], t[3]]) }
    };
    let lists = THREADS.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: as above.
    let of = |h: usize| ask(&|a, b, c, d| unsafe { GetThreadTimes(h as _, a, b, c, d) });
    // SAFETY: as above.
    [lists.iter().map(|&h| of(h)).sum(), ask(&|a, b, c, d| unsafe { GetProcessTimes(GetCurrentProcess(), a, b, c, d) })]
}

struct Stretch {
    began: Instant,
    /// Set once the settling is over: when, the frame and the time spent.
    from: Option<(Instant, u64, [f64; 2])>,
    n: u64,
}
static NOW: Mutex<Option<Stretch>> = Mutex::new(None);
static DRAWS: AtomicU64 = AtomicU64::new(0);

/// Draws a frame as last reported, to tell the scene by.
pub(crate) fn draws(a_frame: f64) {
    DRAWS.store(a_frame as u64, Relaxed);
}

pub(crate) fn drawn() -> u64 {
    DRAWS.load(Relaxed)
}

/// The way of stretch `n`: old, new, new, old.
fn way(n: u64) -> bool {
    matches!(n % 4, 1 | 2)
}

/// Frame `frame` begins.
pub(crate) fn frame(frame: u64) {
    if !asked().contains(&true) {
        return;
    }
    let now = Instant::now();
    let mut held = NOW.lock().unwrap_or_else(|e| e.into_inner());
    let s = held.get_or_insert_with(|| Stretch { began: now, from: None, n: 0 });
    match &s.from {
        None if now - s.began >= SETTLE => s.from = Some((now, frame, spent())),
        Some((at, first, before)) if now - s.began >= length() => {
            let after = spent();
            tracing::info!(
                "ab: way {} frames {} seconds {:.3} lists_ms {:.1} program_ms {:.1} draws {}",
                u8::from(way(s.n)),
                frame - first,
                (now - *at).as_secs_f64(),
                after[0] - before[0],
                after[1] - before[1],
                DRAWS.load(Relaxed)
            );
            *s = Stretch { began: now, from: None, n: s.n + 1 };
            NEW.store(way(s.n), Relaxed);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_found_and_the_ways_cancel_a_drift() {
        assert_eq!(parse(" Split,x"), [false, true, false, false]);
        assert_eq!(parse(""), [false; KINDS]);
        let at = |new: bool| (0..8).filter(|&n| way(n) == new).sum::<u64>();
        assert_eq!(at(true), at(false));
    }
}
