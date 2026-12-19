//! How long the engine's save waits for its memory (`LARP_SAVE_WAIT`).
//!
//! An autosave writes the game into a buffer of about 2 MB first, which it
//! asks of the streaming allocator (`0289B5C0`). The request is given up
//! after 100 frames of the game (`025967D0`), and "autosave failed" fills
//! the screen. That is 3.3 s at the console's 30 frames a second and half of
//! it at 60, whatever the streaming has to do meanwhile.
//!
//! `LARP_SAVE_WAIT=<frames>` sets the wait. A long one is to let a save
//! through that comes while much streams in; `1` is to bring the failure
//! about, to look at its screen.

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::{Acquire, Relaxed}};

/// `ask(request, size, by_streaming) -> whether it was asked for`:
/// `push rsi; sub rsp, 30h`.
const ASK: (usize, &[u8]) = (0x289_B5C0, &[0x56, 0x48, 0x83, 0xEC, 0x30]);
/// The game's frame, which stands while the game is paused.
const FRAME: usize = 0xABB_EF44;

/// The request, as far as it is used here.
#[repr(C)]
struct Request {
    kind: u32,
    handle: u32,
    /// The last frame to wait in; 0: no end.
    last: u32,
}

static IMAGE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static WAIT: AtomicU32 = AtomicU32::new(0);

/// The last frame of a wait of `wait` from `frame` on, where `asked` is the
/// engine's own; a request without an end stays so.
fn last(asked: u32, frame: u32, wait: u32) -> u32 {
    if asked == 0 { 0 } else { frame.wrapping_add(wait).max(1) }
}

extern "system" fn ask(request: *mut Request, size: u32, by_streaming: bool) -> bool {
    // SAFETY: the function as it was.
    let original: extern "system" fn(*mut Request, u32, bool) -> bool = unsafe { std::mem::transmute(ORIGINAL.load(Acquire)) };
    let asked = original(request, size, by_streaming);
    if asked && by_streaming {
        let wait = WAIT.load(Relaxed);
        // SAFETY: the engine's request, which it has just filled in and
        // looks at again on this thread only; the frame is a word of the image.
        unsafe {
            let frame = ((IMAGE.load(Relaxed) + FRAME) as *const u32).read_volatile();
            (*request).last = last((*request).last, frame, wait);
        }
        tracing::info!(bytes = size, frames = wait, "the engine's save asks for memory");
    }
    asked
}

/// Sets the wait in the image at `base`. Call before the title runs.
pub fn install(hash: &str, base: usize) {
    let Ok(value) = std::env::var("LARP_SAVE_WAIT") else { return };
    let Some(wait) = value.trim().parse().ok().filter(|&w: &u32| w != 0) else { return };
    if !hash.eq_ignore_ascii_case(crate::flush::BUILD) {
        return;
    }
    IMAGE.store(base, Relaxed);
    WAIT.store(wait, Relaxed);
    // SAFETY: an offset of this exact image, whose bytes are compared first;
    // whole instructions without a branch; no title code runs yet.
    match unsafe { larp_loader::detour(base + ASK.0, ASK.1, &[], ask as *const () as usize, &ORIGINAL) } {
        Ok(()) => tracing::info!("the engine's save waits {wait} frames for its memory (title+{:#x})", ASK.0),
        Err(e) => tracing::error!("the engine's save: title+{:#x} not hooked: {e}", ASK.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wait_counts_from_the_frame_of_the_request() {
        assert_eq!(last(200, 100, 1000), 1100);
        assert_eq!(last(0, 100, 1000), 0, "no end stays no end");
        assert_eq!(last(5, u32::MAX, 1), 1, "never the word for no end");
        assert_eq!(std::mem::offset_of!(Request, last), 8);
    }
}
