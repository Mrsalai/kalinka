//! The title's first-person view, which no control of its reaches
//! (`larp_game::hooks::FirstPerson`): the settings' `first_person`, its
//! row of the menu, or F7.
//!
//! The title's own test for that view is true when its view mode is 2; its
//! camera selector then picks the first-person camera. While the option is
//! on, the mode is kept at 2 from the selector's entry ([`selecting`]),
//! which runs on the title's camera thread; switched off, the value found
//! there is put back, and put back again while the title keeps returning
//! first person over the next few entries (#2782: one write is undone
//! within milliseconds when the title entered first person itself, e.g.
//! over a cutscene, while the hold was active). The retry window is
//! bounded and ends early if the title settles on a view of its own, so a
//! legitimate first-person entry after the window stands. A short black
//! cut, as when the title changes view.
//! The hook: `apps/larp` `hooks.rs` `first_person`.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

const FIRST_PERSON: u32 = 2;

static ON: AtomicBool = AtomicBool::new(false);
/// The mode is ours, and what the title's was.
static HELD: AtomicBool = AtomicBool::new(false);
static SAVED: AtomicU32 = AtomicU32::new(0);
/// Selector entries left in the restore window after switching off.
static RESTORE_LEFT: AtomicU32 = AtomicU32::new(0);
/// Long enough for the title's own threads to take first person back
/// (#2782 needs milliseconds), short enough that the title's own later
/// first-person entries are not fought.
const RESTORE_CALLS: u32 = 60;

/// The option's value (`crate::settings`).
pub fn set(on: bool) {
    ON.store(on, Ordering::Release);
    larp_gpu::framewarp::set_first_person(on);
}

pub fn on() -> bool {
    ON.load(Ordering::Acquire)
}

/// At the entry of the title's camera selector: the view mode at `mode`
/// is made first person while the option is on, and the title's own again
/// once it is off.
///
/// # Safety
/// `mode` is the title's view mode, readable and writable, on the thread
/// that selects the camera.
pub unsafe fn selecting(mode: *mut u32) {
    // SAFETY: the caller's view mode.
    let now = unsafe { mode.read_unaligned() };
    if on() {
        // A fresh hold supersedes a restore still in flight.
        RESTORE_LEFT.store(0, Ordering::Relaxed);
        if now != FIRST_PERSON {
            if !HELD.swap(true, Ordering::Relaxed) {
                SAVED.store(now, Ordering::Relaxed);
            }
            // SAFETY: as above.
            unsafe { mode.write_unaligned(FIRST_PERSON) };
        }
    } else if HELD.swap(false, Ordering::Relaxed) {
        let saved = SAVED.load(Ordering::Relaxed);
        // SAFETY: as above.
        unsafe { mode.write_unaligned(saved) };
        if saved != FIRST_PERSON {
            RESTORE_LEFT.store(RESTORE_CALLS, Ordering::Relaxed);
        }
    } else if RESTORE_LEFT.load(Ordering::Relaxed) > 0 {
        let saved = SAVED.load(Ordering::Relaxed);
        if now == saved {
            // Restored so far; keep watching the window for a flip back.
            let left = RESTORE_LEFT.load(Ordering::Relaxed);
            RESTORE_LEFT.store(left.saturating_sub(1), Ordering::Relaxed);
        } else if now == FIRST_PERSON && saved != FIRST_PERSON {
            let left = RESTORE_LEFT.load(Ordering::Relaxed);
            RESTORE_LEFT.store(left.saturating_sub(1), Ordering::Relaxed);
            // SAFETY: as above.
            unsafe { mode.write_unaligned(saved) };
        } else {
            // The title chose a view of its own; leave it.
            RESTORE_LEFT.store(0, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SAFETY: `mode` is a u32 of the test's own.
    fn select(mode: &mut u32) -> u32 {
        unsafe { selecting(mode) };
        *mode
    }

    #[test]
    fn holds_first_person_and_gives_the_titles_mode_back() {
        let mut mode = 1u32;
        assert_eq!(select(&mut mode), 1);
        set(true);
        assert_eq!(select(&mut mode), FIRST_PERSON);
        // Held: a second look does not take 2 for the title's mode.
        assert_eq!(select(&mut mode), FIRST_PERSON);
        set(false);
        assert_eq!(select(&mut mode), 1);
        assert_eq!(select(&mut mode), 1);
        // The title puts first person back after the restore write
        // (#2782): the saved mode is re-put until the window ends.
        mode = FIRST_PERSON;
        assert_eq!(select(&mut mode), 1);
        mode = FIRST_PERSON;
        assert_eq!(select(&mut mode), 1);
        for _ in 0..RESTORE_CALLS {
            mode = FIRST_PERSON;
            select(&mut mode);
        }
        mode = FIRST_PERSON;
        assert_eq!(select(&mut mode), FIRST_PERSON);
        // A view the title chose itself during the window is left alone,
        // and first person after it is not fought either.
        mode = 0;
        set(true);
        assert_eq!(select(&mut mode), FIRST_PERSON);
        set(false);
        assert_eq!(select(&mut mode), 0);
        mode = 1;
        assert_eq!(select(&mut mode), 1);
        mode = FIRST_PERSON;
        assert_eq!(select(&mut mode), FIRST_PERSON);
    }
}
