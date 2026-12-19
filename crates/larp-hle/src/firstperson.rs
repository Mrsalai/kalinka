//! The title's first-person view, which no control of its reaches
//! (`larp_game::hooks::FirstPerson`): the settings' `first_person`, its
//! row of the menu, or F7.
//!
//! The title's own test for that view is true when its view mode is 2; its
//! camera selector then picks the first-person camera. While the option is
//! on, first person is requested from the selector's entry ([`selecting`]),
//! which runs on the title's camera thread; switched off, the view found
//! there is restored through the title's own setters when they are known.
//! Going through the setters matters: writing the mode alone changes what
//! the selector picks, but not the rest of the title's view state (base
//! preference, previous view, forced marker), so transitions do not behave
//! like the title's own view change (e.g. underwater audio is not muffled
//! in first person). The setter shape is adapted from `lt_fp`
//! (pauliusmed/first-person-vi) for the same build. When the setters are
//! not in the table, the mode is written directly as before.
//!
//! One restore write is not always enough (#2782: when the title entered
//! first person itself, e.g. over a cutscene, while the hold was active,
//! its own threads put mode 2 back within milliseconds). After switching
//! off, the restore is therefore re-checked over a bounded window of
//! selector entries and re-applied while the title keeps returning first
//! person. The window ends early if the title settles on a view of its
//! own, so a legitimate first-person entry after the window stands.
//! A short black cut, as when the title changes view.
//! The hook: `apps/larp` `hooks.rs` `first_person`.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

const FIRST_PERSON: u32 = 2;
/// The base (preferred) view in the view-state object.
const BASE_AT: usize = 0xA8;
/// Set while the current view was forced; the title restores its previous
/// view from it, so a forced restore must clear it first.
const FORCED_AT: usize = 0xD7;

static ON: AtomicBool = AtomicBool::new(false);
/// First person was requested by us, and what the title's views were.
static HELD: AtomicBool = AtomicBool::new(false);
static SAVED: AtomicU32 = AtomicU32::new(0);
static SAVED_BASE: AtomicU32 = AtomicU32::new(0);
/// Selector entries left in the restore window after switching off.
static RESTORE_LEFT: AtomicU32 = AtomicU32::new(0);
/// Long enough for the title's own threads to take first person back
/// (#2782 needs milliseconds), short enough that the title's own later
/// first-person entries are not fought.
const RESTORE_CALLS: u32 = 60;

/// The title's own view setters on the view-state object, as absolute
/// addresses in the title image (0 = not in the table for this build).
#[derive(Clone, Copy, Default)]
pub struct ViewFns {
    pub request: usize,
    pub set_base: usize,
    pub set_current: usize,
}

/// The option's value (`crate::settings`).
pub fn set(on: bool) {
    ON.store(on, Ordering::Release);
    larp_gpu::framewarp::set_first_person(on);
}

pub fn on() -> bool {
    ON.load(Ordering::Acquire)
}

/// Call a title view setter at `addr` with the view-state object.
/// # Safety
/// `addr` is the title's setter for this exact build (from the hooks
/// table) and `state` is its live view-state object, on the camera thread.
unsafe fn call_view(addr: usize, state: *mut u8, view: u32) {
    if addr != 0 {
        // SAFETY: as above.
        let f: unsafe extern "system" fn(*mut u8, u32) = unsafe { std::mem::transmute(addr) };
        // SAFETY: as above.
        unsafe { f(state, view) };
    }
}

/// At the entry of the title's camera selector: first person is requested
/// while the option is on, and the title's own view is restored once it
/// is off.
///
/// # Safety
/// `state` is the title's live view-state object and `mode` its view mode
/// (`state` + its offset), readable and writable, on the thread that
/// selects the camera. `fns` are the title's setters for this build
/// (0 where unknown).
pub unsafe fn selecting(state: *mut u8, mode: *mut u32, fns: ViewFns) {
    // SAFETY: the caller's view mode.
    let now = unsafe { mode.read_unaligned() };
    // SAFETY: the caller's view-state object (see above); only read when
    // present, which the caller guarantees for a live one.
    let base_now = if state.is_null() {
        0
    } else {
        unsafe { (state.add(BASE_AT) as *const u32).read_unaligned() }
    };
    if on() {
        // A fresh hold supersedes a restore still in flight.
        RESTORE_LEFT.store(0, Ordering::Relaxed);
        if !HELD.swap(true, Ordering::Relaxed) {
            SAVED.store(now, Ordering::Relaxed);
            SAVED_BASE.store(
                if base_now <= FIRST_PERSON {
                    base_now
                } else {
                    0
                },
                Ordering::Relaxed,
            );
        }
        if fns.request != 0 {
            // SAFETY: the title's request setter on its own object.
            unsafe { call_view(fns.request, state, FIRST_PERSON) };
        } else if now != FIRST_PERSON {
            // SAFETY: as above.
            unsafe { mode.write_unaligned(FIRST_PERSON) };
        }
    } else if HELD.swap(false, Ordering::Relaxed) {
        let saved = SAVED.load(Ordering::Relaxed);
        if fns.set_base != 0 {
            let restore_base = SAVED_BASE.load(Ordering::Relaxed);
            let restore_base = if restore_base <= FIRST_PERSON {
                restore_base
            } else {
                0
            };
            // SAFETY: the title's base-view setter on its own object.
            unsafe { call_view(fns.set_base, state, restore_base) };
        } else {
            // SAFETY: as above.
            unsafe { mode.write_unaligned(saved) };
        }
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
            if fns.set_current != 0 && !state.is_null() {
                // SAFETY: the object's own forced marker (see FORCED_AT);
                // without clearing it the title restores first person
                // itself on a later tick.
                unsafe { (state.add(FORCED_AT) as *mut u8).write_volatile(0) };
                // SAFETY: the title's current-view setter on its own object.
                unsafe { call_view(fns.set_current, state, saved) };
            } else {
                // SAFETY: as above.
                unsafe { mode.write_unaligned(saved) };
            }
        } else {
            // The title chose a view of its own; leave it.
            RESTORE_LEFT.store(0, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    static REQUESTS: AtomicUsize = AtomicUsize::new(0);
    static SET_BASES: AtomicUsize = AtomicUsize::new(0);
    static SET_CURRENTS: AtomicUsize = AtomicUsize::new(0);
    static LAST_BASE: AtomicU32 = AtomicU32::new(0);
    static LAST_CURRENT: AtomicU32 = AtomicU32::new(0);

    /// SAFETY: `state` points into an object of at least 0x200 bytes.
    unsafe fn put(state: *mut u8, at: usize, view: u32) {
        unsafe { (state.add(at) as *mut u32).write_unaligned(view) };
    }

    /// SAFETY: `state` points into an object of at least 0x200 bytes.
    unsafe fn get(state: *const u8, at: usize) -> u32 {
        unsafe { (state.add(at) as *const u32).read_unaligned() }
    }

    // Fakes stand in for the title's setters: each applies the view the
    // way the title's own transition does, and records the call.
    unsafe extern "system" fn fake_request(state: *mut u8, view: u32) {
        REQUESTS.fetch_add(1, Ordering::Relaxed);
        unsafe { put(state, 0x98, view) };
    }

    unsafe extern "system" fn fake_set_base(state: *mut u8, view: u32) {
        SET_BASES.fetch_add(1, Ordering::Relaxed);
        LAST_BASE.store(view, Ordering::Relaxed);
        unsafe { put(state, BASE_AT, view) };
        unsafe { put(state, 0x98, view) };
    }

    unsafe extern "system" fn fake_set_current(state: *mut u8, view: u32) {
        SET_CURRENTS.fetch_add(1, Ordering::Relaxed);
        LAST_CURRENT.store(view, Ordering::Relaxed);
        unsafe { put(state, 0x98, view) };
    }

    fn fakes() -> ViewFns {
        ViewFns {
            request: fake_request as *const () as usize,
            set_base: fake_set_base as *const () as usize,
            set_current: fake_set_current as *const () as usize,
        }
    }

    fn reset_counts() {
        REQUESTS.store(0, Ordering::Relaxed);
        SET_BASES.store(0, Ordering::Relaxed);
        SET_CURRENTS.store(0, Ordering::Relaxed);
    }

    /// SAFETY: `obj` is at least 0x200 bytes; the offsets used are the
    /// view-state object's own (see the constants above).
    fn select(obj: &mut [u8], fns: ViewFns) -> u32 {
        let state = obj.as_mut_ptr();
        unsafe { selecting(state, state.add(0x98) as *mut u32, fns) };
        unsafe { get(state, 0x98) }
    }

    #[test]
    fn holds_first_person_and_gives_the_titles_mode_back() {
        let zero = ViewFns::default();
        let mut obj = vec![0u8; 0x200];

        // Fallback path (no setters in the table): the mode is written
        // directly, as before.
        reset_counts();
        unsafe { put(obj.as_mut_ptr(), 0x98, 1) };
        unsafe { put(obj.as_mut_ptr(), BASE_AT, 1) };
        assert_eq!(select(&mut obj, zero), 1);
        set(true);
        assert_eq!(select(&mut obj, zero), FIRST_PERSON);
        // Held: a second look does not take 2 for the title's mode.
        assert_eq!(select(&mut obj, zero), FIRST_PERSON);
        set(false);
        assert_eq!(select(&mut obj, zero), 1);
        assert_eq!(select(&mut obj, zero), 1);
        // The title puts first person back after the restore write
        // (#2782): the saved mode is re-put until the window ends.
        unsafe { put(obj.as_mut_ptr(), 0x98, FIRST_PERSON) };
        assert_eq!(select(&mut obj, zero), 1);
        unsafe { put(obj.as_mut_ptr(), 0x98, FIRST_PERSON) };
        assert_eq!(select(&mut obj, zero), 1);
        for _ in 0..RESTORE_CALLS {
            unsafe { put(obj.as_mut_ptr(), 0x98, FIRST_PERSON) };
            select(&mut obj, zero);
        }
        unsafe { put(obj.as_mut_ptr(), 0x98, FIRST_PERSON) };
        assert_eq!(select(&mut obj, zero), FIRST_PERSON);

        // Setter path: transitions go through the title's functions.
        reset_counts();
        unsafe { put(obj.as_mut_ptr(), 0x98, 1) };
        unsafe { put(obj.as_mut_ptr(), BASE_AT, 1) };
        set(true);
        assert_eq!(select(&mut obj, fakes()), FIRST_PERSON);
        assert_eq!(select(&mut obj, fakes()), FIRST_PERSON);
        assert_eq!(REQUESTS.load(Ordering::Relaxed), 2);
        set(false);
        assert_eq!(select(&mut obj, fakes()), 1);
        assert_eq!(SET_BASES.load(Ordering::Relaxed), 1);
        assert_eq!(LAST_BASE.load(Ordering::Relaxed), 1);
        // Flip back: the forced marker is cleared and the saved current
        // view is set through the title's setter.
        unsafe { put(obj.as_mut_ptr(), 0x98, FIRST_PERSON) };
        obj[FORCED_AT] = 1;
        assert_eq!(select(&mut obj, fakes()), 1);
        assert_eq!(SET_CURRENTS.load(Ordering::Relaxed), 1);
        assert_eq!(LAST_CURRENT.load(Ordering::Relaxed), 1);
        assert_eq!(obj[FORCED_AT], 0);
        // A view the title chose itself during the window is left alone,
        // and first person after it is not fought either.
        unsafe { put(obj.as_mut_ptr(), 0x98, 0) };
        assert_eq!(select(&mut obj, fakes()), 0);
        unsafe { put(obj.as_mut_ptr(), 0x98, FIRST_PERSON) };
        assert_eq!(select(&mut obj, fakes()), FIRST_PERSON);
        assert_eq!(SET_CURRENTS.load(Ordering::Relaxed), 1);

        // Already in first person when switched on (e.g. the title put it
        // there): the base preference found then is the one restored.
        reset_counts();
        unsafe { put(obj.as_mut_ptr(), 0x98, FIRST_PERSON) };
        unsafe { put(obj.as_mut_ptr(), BASE_AT, 1) };
        set(true);
        assert_eq!(select(&mut obj, fakes()), FIRST_PERSON);
        set(false);
        assert_eq!(select(&mut obj, fakes()), 1);
        assert_eq!(LAST_BASE.load(Ordering::Relaxed), 1);
    }
}
