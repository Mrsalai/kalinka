//! How long the engine's save waits for its memory (`LARP_SAVE_WAIT`).
//!
//! An autosave writes the game into a buffer of about 2 MB first, which it
//! asks of the streaming allocator (`0289B5C0`) and then asks after in every
//! frame (`0289B630`). The request is given up after 100 frames of the game
//! (`025967D0`), and "autosave failed" fills the screen. That is 3.3 s at the
//! console's 30 frames a second and half of it at 60, whatever the streaming
//! has to do meanwhile.
//!
//! So the wait is the console's here, in time: the engine's request gets no
//! last frame, and is given one gone by when the time is up, upon which the
//! engine gives it up as it always did. Only time in which the engine asks
//! counts: a paused game does not use the wait up.
//!
//! `LARP_SAVE_WAIT=<frames>` sets a wait in frames in its place; `1` brings
//! the failure about, to look at its screen. `0` leaves all to the engine.

use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering::{Acquire, Relaxed}};
use std::time::{Duration, Instant};

/// `ask(request, size, by_streaming) -> whether it was asked for`:
/// `push rsi; sub rsp, 30h`.
const ASK: (usize, &[u8]) = (0x289_B5C0, &[0x56, 0x48, 0x83, 0xEC, 0x30]);
/// `look(request) -> 0: there, 1: not yet, 2: given up`: three pushes, then
/// `sub rsp, 20h`.
const LOOK: (usize, &[u8]) = (0x289_B630, &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20]);
/// The game's frame, which stands while the game is paused.
const FRAME: usize = 0xABB_EF44;

/// 100 frames at 30 a second.
const WAIT: Duration = Duration::from_millis(3333);
/// The most that counts between two looks of the engine's.
const LOOKS: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    Engine,
    Time,
    Frames(u32),
}

fn way(value: Option<&str>) -> Way {
    match value.map(str::trim) {
        None | Some("") => Way::Time,
        Some(n) => match n.parse() {
            Ok(0) => Way::Engine,
            Ok(n) => Way::Frames(n),
            Err(_) => Way::Time,
        },
    }
}

/// The request, as far as it is used here.
#[repr(C)]
struct Request {
    kind: u32,
    handle: u32,
    /// The last frame to wait in; 0: no end.
    last: u32,
}
/// A frame of the game's that has gone by.
const GONE_BY: u32 = 1;

static IMAGE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static FRAMES: OnceLock<Option<u32>> = OnceLock::new();

/// The last frame of a wait of `wait` from `frame` on, where `asked` is the
/// engine's own; a request without an end stays so.
fn last(asked: u32, frame: u32, wait: u32) -> u32 {
    if asked == 0 { 0 } else { frame.wrapping_add(wait).max(1) }
}

/// A request under way.
struct Waiting {
    request: usize,
    looked: Instant,
    waited: Duration,
}

impl Waiting {
    fn new(request: usize, now: Instant) -> Waiting {
        Waiting { request, looked: now, waited: Duration::ZERO }
    }

    /// The engine looks at `now`: whether the wait is over.
    fn look(&mut self, now: Instant) -> bool {
        self.waited += now.saturating_duration_since(self.looked).min(LOOKS);
        self.looked = now;
        self.waited >= WAIT
    }
}

static WAITING: Mutex<Vec<Waiting>> = Mutex::new(Vec::new());

extern "system" fn ask(request: *mut Request, size: u32, by_streaming: bool) -> bool {
    // SAFETY: the function as it was.
    let original: extern "system" fn(*mut Request, u32, bool) -> bool = unsafe { std::mem::transmute(ORIGINAL[0].load(Acquire)) };
    let asked = original(request, size, by_streaming);
    if asked && by_streaming {
        // SAFETY: the engine's request, which it has just filled in and
        // looks at again on this thread only; the frame is a word of the image.
        unsafe {
            (*request).last = match FRAMES.get().copied().flatten() {
                Some(wait) => last((*request).last, ((IMAGE.load(Relaxed) + FRAME) as *const u32).read_volatile(), wait),
                None => 0,
            };
        }
        let mut all = WAITING.lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|w| w.request != request as usize);
        all.push(Waiting::new(request as usize, Instant::now()));
    }
    asked
}

extern "system" fn look(request: *mut Request) -> u32 {
    let mut all = WAITING.lock().unwrap_or_else(|e| e.into_inner());
    let at = all.iter().position(|w| w.request == request as usize);
    if let Some(at) = at
        && all[at].look(Instant::now())
        && FRAMES.get().copied().flatten().is_none()
    {
        // SAFETY: the engine's request, on the thread that looks after it.
        unsafe { (*request).last = GONE_BY };
    }
    // SAFETY: the function as it was.
    let original: extern "system" fn(*mut Request) -> u32 = unsafe { std::mem::transmute(ORIGINAL[1].load(Acquire)) };
    let answer = original(request);
    if let Some(at) = at.filter(|_| answer != 1) {
        let ms = all.swap_remove(at).waited.as_millis() as u64;
        if answer == 0 {
            tracing::info!(ms, "the engine's save has its memory");
        } else {
            tracing::warn!(ms, "the engine's save got no memory in time: it says the save failed");
        }
    }
    answer
}

/// Sets the wait in the image at `base`. Call before the title runs.
pub fn install(hash: &str, base: usize) {
    let way = way(std::env::var("LARP_SAVE_WAIT").ok().as_deref());
    if way == Way::Engine || !hash.eq_ignore_ascii_case(crate::flush::BUILD) {
        return;
    }
    IMAGE.store(base, Relaxed);
    let _ = FRAMES.set(if let Way::Frames(n) = way { Some(n) } else { None });
    // (The look first: a request without an end needs it.)
    for ((at, entry, ours), original) in [(LOOK.0, LOOK.1, look as *const () as usize), (ASK.0, ASK.1, ask as *const () as usize)]
        .into_iter()
        .zip([&ORIGINAL[1], &ORIGINAL[0]])
    {
        // SAFETY: offsets of this exact image, whose bytes are compared first;
        // whole instructions without a branch; no title code runs yet.
        if let Err(e) = unsafe { larp_loader::detour(base + at, entry, &[], ours, original) } {
            tracing::error!("the engine's save: title+{at:#x} not hooked, its wait stays: {e}");
            return;
        }
    }
    tracing::info!("the engine's save waits for its memory: {way:?}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wait_is_in_time_unless_frames_are_named() {
        assert_eq!([way(None), way(Some("")), way(Some("x"))], [Way::Time; 3]);
        assert_eq!([way(Some("0")), way(Some(" 1 ")), way(Some("1000"))], [Way::Engine, Way::Frames(1), Way::Frames(1000)]);
    }

    #[test]
    fn a_wait_in_frames_counts_from_the_frame_of_the_request() {
        assert_eq!(last(200, 100, 1000), 1100);
        assert_eq!(last(0, 100, 1000), 0, "no end stays no end");
        assert_eq!(last(5, u32::MAX, 1), 1, "never the word for no end");
        assert_eq!(std::mem::offset_of!(Request, last), 8);
    }

    #[test]
    fn the_wait_is_as_long_at_any_frame_rate() {
        for rate in [24u32, 30, 60, 120] {
            let begin = Instant::now();
            let mut w = Waiting::new(1, begin);
            let frame = Duration::from_secs(1) / rate;
            let frames = (1..).find(|&i| w.look(begin + frame * i)).unwrap();
            let took = frame * frames;
            assert!(took >= WAIT && took < WAIT + frame * 2, "{rate}: {took:?}");
        }
    }

    #[test]
    fn a_pause_does_not_use_the_wait_up() {
        let begin = Instant::now();
        let mut w = Waiting::new(1, begin);
        assert!(!w.look(begin + Duration::from_secs(600)));
        assert_eq!(w.waited, LOOKS);
        assert!(!w.look(begin), "a clock that went back counts nothing");
        assert_eq!(w.waited, LOOKS);
    }
}
