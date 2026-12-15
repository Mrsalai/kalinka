//! The title's first-person view, which no control of its reaches
//! (`larp_game::hooks::FirstPerson`): the settings' `first_person`, its
//! row of the menu, or F7.
//!
//! The title's own test for that view is true when its view mode is 2; its
//! camera selector then picks the first-person camera. While the option is
//! on, the mode is kept at 2 from the selector's entry ([`selecting`]),
//! which runs on the title's camera thread; switched off, the value found
//! there is put back. A short black cut, as when the title changes view.
//! The hook: `apps/larp` `hooks.rs` `first_person`.

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};

const FIRST_PERSON: u32 = 2;

/// The active view (also used by FOV and Frame Warp) can differ from
/// the saved option. Only the camera thread samples occupancy.
static ON: AtomicBool = AtomicBool::new(false);
static REQUESTED: AtomicU8 = AtomicU8::new(0);
static WAS_ON_FOOT: AtomicBool = AtomicBool::new(false);
static INVERTED: AtomicBool = AtomicBool::new(false);
/// The mode is ours, and what the title's was.
static HELD: AtomicBool = AtomicBool::new(false);
static SAVED: AtomicU32 = AtomicU32::new(0);

/// Settings choices: 0 off, 1 on, 2 on foot only.
pub(crate) fn configure(choice: u8) {
    INVERTED.store(false, Ordering::Relaxed);
    REQUESTED.store(choice, Ordering::Release);
}

/// F7 in automatic mode never writes the temporary view to settings.ini.
pub(crate) fn toggle_override() {
    INVERTED.fetch_xor(true, Ordering::Relaxed);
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
    unsafe { select_with(mode, crate::vehicle::camera_on_foot) };
}

unsafe fn select_with(mode: *mut u32, occupancy: impl FnOnce() -> Option<bool>) {
    let first = match REQUESTED.load(Ordering::Acquire) {
        1 => true,
        2 => {
            // Don't treat a pause, map or cinematic as a vehicle exit.
            let Some(on_foot) = occupancy() else { return };
            if WAS_ON_FOOT.load(Ordering::Relaxed) != on_foot {
                WAS_ON_FOOT.store(on_foot, Ordering::Relaxed);
                INVERTED.store(false, Ordering::Relaxed);
            }
            on_foot ^ INVERTED.load(Ordering::Relaxed)
        }
        _ => false,
    };
    if first != on() {
        ON.store(first, Ordering::Release);
        larp_gpu::framewarp::set_first_person(first);
    }
    // SAFETY: the caller's view mode.
    let now = unsafe { mode.read_unaligned() };
    if first {
        if now != FIRST_PERSON {
            if !HELD.swap(true, Ordering::Relaxed) {
                SAVED.store(now, Ordering::Relaxed);
            }
            // SAFETY: as above.
            unsafe { mode.write_unaligned(FIRST_PERSON) };
        }
    } else if HELD.swap(false, Ordering::Relaxed) && now == FIRST_PERSON {
        // Keep a new view the game has already selected on entry.
        // SAFETY: as above.
        unsafe { mode.write_unaligned(SAVED.load(Ordering::Relaxed)) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holds_first_person_and_gives_the_titles_mode_back() {
        let mut mode = 1u32;
        // SAFETY: a u32 of the test's own.
        let mut select = || unsafe {
            selecting(&mut mode);
            mode
        };
        assert_eq!(select(), 1);
        configure(1);
        assert_eq!(select(), FIRST_PERSON);
        // Held: a second look does not take 2 for the title's mode.
        assert_eq!(select(), FIRST_PERSON);
        configure(0);
        assert_eq!(select(), 1);
        assert_eq!(select(), 1);

        configure(2);
        let mut frame = |foot| {
            // SAFETY: the test owns this view mode.
            unsafe { select_with(&mut mode, || foot) };
            mode
        };
        assert_eq!(frame(Some(false)), 1); // loaded in a vehicle
        assert_eq!(frame(Some(true)), FIRST_PERSON);
        assert!(on());
        assert_eq!(frame(Some(true)), FIRST_PERSON);
        assert_eq!(frame(Some(false)), 1);
        assert!(!on());
        assert_eq!(frame(None), 1); // pause in a vehicle
        toggle_override();
        assert_eq!(frame(Some(false)), FIRST_PERSON);
        assert_eq!(frame(None), FIRST_PERSON);
        assert_eq!(frame(Some(true)), FIRST_PERSON); // override ends on exit
        toggle_override();
        assert_eq!(frame(Some(true)), 1);
        assert_eq!(frame(Some(false)), 1);
        assert_eq!(frame(Some(true)), FIRST_PERSON);
        // The game may already have chosen a new third-person distance.
        mode = 0;
        unsafe { select_with(&mut mode, || Some(false)) };
        assert_eq!(mode, 0);
        configure(0);
    }
}
