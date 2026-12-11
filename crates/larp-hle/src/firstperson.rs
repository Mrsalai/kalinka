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

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

const FIRST_PERSON: u32 = 2;

static ON: AtomicBool = AtomicBool::new(false);
/// The mode is ours, and what the title's was.
static HELD: AtomicBool = AtomicBool::new(false);
static SAVED: AtomicU32 = AtomicU32::new(0);
/// The third-person view the key left for first person.
static THIRD: AtomicU32 = AtomicU32::new(0);

/// A view change asked for: 0 none, 1 the key's, 2 out of first person.
static STEP: AtomicU32 = AtomicU32::new(0);

/// The camera view key: between first person and the third-person view it was
/// left from. With the first-person option on, it switches that off.
pub fn next_view() {
    if on() {
        crate::settings::first_person_off();
        STEP.store(2, Ordering::Release);
    } else {
        STEP.store(1, Ordering::Release);
    }
}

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
        if now != FIRST_PERSON {
            if !HELD.swap(true, Ordering::Relaxed) {
                SAVED.store(now, Ordering::Relaxed);
            }
            // SAFETY: as above.
            unsafe { mode.write_unaligned(FIRST_PERSON) };
        }
    } else if HELD.swap(false, Ordering::Relaxed) {
        // SAFETY: as above.
        unsafe { mode.write_unaligned(SAVED.load(Ordering::Relaxed)) };
    }
    if on() {
        return;
    }
    let step = STEP.swap(0, Ordering::AcqRel);
    // Leaving first person, by the key or the option (native input): the
    // camera keeps facing the way the player looked.
    // SAFETY: as above.
    let after = unsafe { mode.read_unaligned() };
    if crate::native::enabled() && now == FIRST_PERSON && (after != FIRST_PERSON || step != 0) {
        crate::mouselook::keep_heading();
    }
    if step != 0 {
        // SAFETY: as above.
        let was = unsafe { mode.read_unaligned() };
        let next = match was < FIRST_PERSON {
            true if step == 1 => {
                THIRD.store(was, Ordering::Relaxed);
                FIRST_PERSON
            }
            // The option's switching off gave the view back already.
            true => was,
            false => THIRD.load(Ordering::Relaxed),
        };
        // SAFETY: as above.
        unsafe { mode.write_unaligned(next) };
        tracing::info!(was, now = next, "camera view changed by key");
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
        set(true);
        assert_eq!(select(), FIRST_PERSON);
        // Held: a second look does not take 2 for the title's mode.
        assert_eq!(select(), FIRST_PERSON);
        set(false);
        assert_eq!(select(), 1);
        assert_eq!(select(), 1);
        // The view key: first person and back to the view left.
        for view in [FIRST_PERSON, 1, FIRST_PERSON, 1] {
            next_view();
            assert_eq!(select(), view);
            assert_eq!(select(), view);
        }
    }
}
