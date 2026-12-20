//! Whiter sunlight (`larp_game::hooks::Sunlight`), made where the game sets its light.
//!
//! Each frame the game fills an array of floats, its timecycle variables, from the
//! weather, and its update applies the modifiers on top. The sun's colour there is
//! strongly yellow (0.89, 0.675, 0.392 by default), and a colour temperature then
//! warms the whole picture. Two hooks change them, each frame anew:
//!
//! - [`before_grade`], right before the update copies the colour temperature for the
//!   picture (zeroing it after the update is too late), takes it towards 0;
//! - [`after_update`], once every modifier is on, takes the sun's colour towards the white of a high sun, as
//!   bright as before. The game builds its sunlight from it later in the frame.
//!
//! The name table, the array and the update are from VISE by letilav0 (MIT,
//! github.com/letilav0/VISE, `core/src/timecycle_vars.cpp`), the colour temperature
//! variables from No Filter by keiranross (GPL-3.0, github.com/keiranross/nofilter).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

use larp_game::hooks::Sunlight;

/// 0 to 1, as bits: how much whiter.
static STRENGTH: AtomicU32 = AtomicU32::new(0);
static HOOKED: AtomicBool = AtomicBool::new(false);
/// The name table held something else than the variables looked for.
static UNKNOWN: AtomicBool = AtomicBool::new(false);
static FRAMES: AtomicU32 = AtomicU32::new(0);
/// The variables' places in the frame's array; [`UNSET`] until the game's table
/// has named them. Places, not addresses: each call adds them to its own image.
static VARIABLES: [AtomicUsize; 8] = [const { AtomicUsize::new(UNSET) }; 8];
const UNSET: usize = usize::MAX;

/// More names than this is no name table (the game has 1,407).
const MOST_NAMES: u16 = 8192;
/// Frames between two log lines with the game's own colours.
const LOG_EVERY: u32 = 1800;
/// A high sun against the picture's white: barely warm.
const HIGH_SUN: [f32; 3] = [1.0, 0.96, 0.90];

/// How much whiter, in percent; `None` keeps the game's light.
pub fn set(percent: Option<f64>) {
    let strength = (percent.unwrap_or(0.0) / 100.0).clamp(0.0, 1.0) as f32;
    STRENGTH.store(strength.to_bits(), Ordering::Relaxed);
}

pub fn strength() -> f32 {
    f32::from_bits(STRENGTH.load(Ordering::Relaxed))
}

/// Whether both hooks are in. With only one, the option leaves the light alone.
pub fn mark_hooked(hooked: bool) {
    HOOKED.store(hooked, Ordering::Relaxed);
}

/// What the F10 row says when the option can do nothing.
pub fn status() -> String {
    if !HOOKED.load(Ordering::Relaxed) || UNKNOWN.load(Ordering::Relaxed) {
        "Sunlight can't be changed in this game build.".to_owned()
    } else {
        String::new()
    }
}

fn luma([r, g, b]: [f32; 3]) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// `colour` taken towards [`HIGH_SUN`] at its own brightness. Light that is
/// no warmer than that (the moon, overcast) stays, and the deep orange of a
/// low sun keeps most of its colour.
fn whiter(colour: [f32; 3], strength: f32) -> [f32; 3] {
    let [r, _, b] = colour;
    let bright = luma(colour);
    if !colour.iter().all(|c| c.is_finite() && *c >= 0.0) || bright <= 0.0 || b >= r * HIGH_SUN[2] {
        return colour;
    }
    let amount = strength * ((b / r - 0.05) / 0.25).clamp(0.3, 1.0);
    let scale = bright / luma(HIGH_SUN);
    std::array::from_fn(|i| colour[i] + (HIGH_SUN[i] * scale - colour[i]) * amount)
}

/// The places in the frame's array of the variables with these name hashes,
/// when `names` has them all and they lie under `names.len()`.
fn places(names: &[[u32; 2]], wanted: [u32; 8]) -> Option<[usize; 8]> {
    let mut found = [0; 8];
    for (place, hash) in found.iter_mut().zip(wanted) {
        *place = names.iter().find(|n| n[0] == hash)?[1] as usize;
        if *place >= names.len() {
            return None;
        }
    }
    Some(found)
}

/// The variables of the image at `base`, their places looked up once in the
/// game's table.
///
/// # Safety
/// As [`after_update`].
unsafe fn variables(base: usize, at: &Sunlight) -> Option<[&'static AtomicU32; 8]> {
    if UNKNOWN.load(Ordering::Relaxed) {
        return None;
    }
    if VARIABLES[7].load(Ordering::Acquire) == UNSET {
        // SAFETY: by contract these are the game's table and its count, which
        // it fills before the update first runs.
        let found = unsafe {
            let names = *((base + at.names) as *const *const [u32; 2]);
            let count = *((base + at.name_count) as *const u16);
            if names.is_null() || count == 0 {
                return None; // not registered yet
            }
            if count > MOST_NAMES {
                None
            } else {
                places(std::slice::from_raw_parts(names, usize::from(count)), at.variables)
            }
        };
        let Some(found) = found else {
            UNKNOWN.store(true, Ordering::Relaxed);
            tracing::warn!("sunlight: the game does not name its light colours here; left as they are");
            return None;
        };
        for (slot, index) in VARIABLES.iter().zip(found) {
            slot.store(index, Ordering::Release);
        }
    }
    // SAFETY: aligned floats of the game's array, which lives as long as the
    // image and which other threads read a word at a time.
    Some(VARIABLES.each_ref().map(|slot| unsafe {
        AtomicU32::from_ptr((base + at.frame + slot.load(Ordering::Acquire) * 4) as *mut u32)
    }))
}

fn read(cell: &AtomicU32) -> f32 {
    f32::from_bits(cell.load(Ordering::Relaxed))
}

fn write(cell: &AtomicU32, value: f32) {
    cell.store(value.to_bits(), Ordering::Relaxed);
}

/// Takes the picture's colour temperature towards neutral. Call it before
/// the game copies it, on the same thread.
///
/// # Safety
/// As [`after_update`].
pub unsafe fn before_grade(base: usize, at: &Sunlight) {
    let strength = strength();
    if strength == 0.0 || !HOOKED.load(Ordering::Relaxed) {
        return;
    }
    // SAFETY: by contract.
    let Some(cells) = (unsafe { variables(base, at) }) else { return };
    let was = [read(cells[6]), read(cells[7])];
    for (cell, was) in cells[6..].iter().zip(was) {
        write(cell, was * (1.0 - strength));
    }
    if FRAMES.load(Ordering::Relaxed).is_multiple_of(LOG_EVERY) {
        tracing::info!(strength, temperature = was[0], tint = was[1], "sunlight: the game's colour temperature");
    }
}

/// Takes the sun's colour towards white once the update's last `pass` (1) is
/// over: before that, the game still puts modifiers on it. Call it after each
/// pass, on the thread that ran it.
///
/// # Safety
/// `base` is the mapped image `at` describes, and its timecycle update has
/// run at least once.
pub unsafe fn after_update(pass: u32, base: usize, at: &Sunlight) {
    let strength = strength();
    if pass != 1 || strength == 0.0 || !HOOKED.load(Ordering::Relaxed) {
        return;
    }
    // SAFETY: by contract.
    let Some(cells) = (unsafe { variables(base, at) }) else { return };
    let log = FRAMES.fetch_add(1, Ordering::Relaxed).is_multiple_of(LOG_EVERY);
    for (name, sun) in [("sun", &cells[..3]), ("second", &cells[3..6])] {
        let was = [read(sun[0]), read(sun[1]), read(sun[2])];
        let now = whiter(was, strength);
        for (cell, value) in sun.iter().zip(now) {
            write(cell, value);
        }
        if log {
            tracing::info!(light = name, ?was, ?now, "sunlight: colour");
        }
    }
}

/// Held by each test that changes the state above. Dropping it puts the state
/// back as at startup while the lock is still held, also when the test fails.
#[cfg(test)]
struct Alone(#[allow(dead_code)] std::sync::MutexGuard<'static, ()>);

#[cfg(test)]
fn alone() -> Alone {
    static IN_USE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    Alone(IN_USE.lock().unwrap_or_else(|e| e.into_inner()))
}

#[cfg(test)]
impl Drop for Alone {
    fn drop(&mut self) {
        set(None);
        mark_hooked(false);
        UNKNOWN.store(false, Ordering::Relaxed);
        FRAMES.store(0, Ordering::Relaxed);
        for slot in &VARIABLES {
            slot.store(UNSET, Ordering::Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOON: [f32; 3] = [0.89, 0.675, 0.392];

    #[test]
    fn the_sun_turns_white_at_its_own_brightness() {
        assert_eq!(whiter(NOON, 0.0), NOON);
        for strength in [0.25, 0.5, 1.0] {
            let now = whiter(NOON, strength);
            assert!((luma(now) - luma(NOON)).abs() < 1e-4);
            assert!(now[2] > NOON[2] && now[0] < NOON[0] && now[0] >= now[1] && now[1] >= now[2]);
        }
        let full = whiter(NOON, 1.0);
        assert!((full[2] / full[0] - 0.90).abs() < 1e-3);
    }

    #[test]
    fn cool_light_stays_and_a_low_sun_stays_orange() {
        for cool in [[0.5, 0.6, 0.9], [1.0, 1.0, 1.0], [0.0; 3], [f32::NAN, 0.5, 0.1]] {
            assert_eq!(whiter(cool, 1.0).map(f32::to_bits), cool.map(f32::to_bits));
        }
        let low = whiter([1.0, 0.35, 0.05], 1.0);
        assert!(low[2] / low[0] < 0.35 && low[1] / low[0] < 0.65, "{low:?}");
    }

    #[test]
    fn variables_are_found_by_name_and_only_inside_the_table() {
        let mut names: Vec<[u32; 2]> = (0..8).map(|i| [10 + i, 7 - i]).collect();
        let wanted = std::array::from_fn(|i| 10 + i as u32);
        assert_eq!(places(&names, wanted), Some([7, 6, 5, 4, 3, 2, 1, 0]));
        names[3][1] = 8;
        assert_eq!(places(&names, wanted), None);
        assert_eq!(places(&names[..7], wanted), None);
    }

    /// What the hooks read of the game's image.
    #[repr(C)]
    struct Image {
        names: *const [u32; 2],
        count: u16,
        frame: [f32; 8],
    }

    impl Image {
        fn new(names: &[[u32; 2]; 8]) -> Self {
            Image { names: names.as_ptr(), count: 8, frame: START }
        }
    }

    const START: [f32; 8] = [0.89, 0.675, 0.392, 0.2, 0.3, 0.6, 0.62, 0.5];

    /// Where [`Image`] has things; its variables are named 1 to 8.
    fn layout() -> Sunlight {
        let none = larp_game::hooks::Function { rva: 0, entry: &[], rip_relative: &[] };
        Sunlight {
            layers: none,
            grade: none,
            names: std::mem::offset_of!(Image, names),
            name_count: std::mem::offset_of!(Image, count),
            frame: std::mem::offset_of!(Image, frame),
            variables: std::array::from_fn(|i| i as u32 + 1),
        }
    }

    /// The array after one frame's update of `image`, filled with `start` before it.
    ///
    /// # Safety
    /// `image` is live, and so are its names.
    unsafe fn update(image: *mut Image, start: [f32; 8]) -> [f32; 8] {
        let at = layout();
        // SAFETY: by contract, laid out as `at` says.
        unsafe {
            (&raw mut (*image).frame).write_volatile(start);
            after_update(0, image as usize, &at);
            assert_eq!((&raw const (*image).frame).read_volatile(), start, "the first pass is not the last");
            before_grade(image as usize, &at);
            after_update(1, image as usize, &at);
            (&raw const (*image).frame).read_volatile()
        }
    }

    #[test]
    fn both_hooks_write_the_games_array() {
        let _alone = alone();
        let names: [[u32; 2]; 8] = std::array::from_fn(|i| [i as u32 + 1, i as u32]);
        let mut image = Image::new(&names);
        let image = &raw mut image;
        let run = |percent| {
            set(percent);
            // SAFETY: the image and the names above.
            unsafe { update(image, START) }
        };
        mark_hooked(false);
        assert_eq!(run(Some(100.0)), START, "one hook of the two changes nothing");
        mark_hooked(true);
        assert_eq!(run(None), START);
        let half = run(Some(50.0));
        assert_eq!(half[6..], [0.31, 0.25]);
        let full = run(Some(100.0));
        assert_eq!(full[..3], whiter(NOON, 1.0));
        assert_eq!(full[3..6], START[3..6]);
        assert_eq!(full[6..], [0.0, 0.0]);
    }

    /// Both images live throughout, so a write to the wrong one is seen.
    #[test]
    fn a_second_image_is_written_at_its_own_place() {
        let names: [[u32; 2]; 8] = std::array::from_fn(|i| [i as u32 + 1, i as u32]);
        let (mut first, mut second) = (Image::new(&names), Image::new(&names));
        let (first, second) = (&raw mut first, &raw mut second);
        let frame = |image: *mut Image| {
            // SAFETY: one of the two images above.
            unsafe { (&raw const (*image).frame).read_volatile() }
        };
        let _alone = alone();
        mark_hooked(true);
        set(Some(100.0));
        // SAFETY: the images and the names above.
        let changed = unsafe { update(first, START) };
        assert_ne!(changed, START);
        // SAFETY: as above.
        assert_eq!(unsafe { update(second, START) }, changed, "the second image is changed as the first was");
        assert_eq!(frame(first), changed, "and the first is left alone");
    }

    /// A test leaves nothing looked up behind for the next one's image.
    #[test]
    fn the_next_test_looks_its_variables_up_again() {
        let names: [[u32; 2]; 8] = std::array::from_fn(|i| [i as u32 + 1, i as u32]);
        let reversed: [[u32; 2]; 8] = std::array::from_fn(|i| [i as u32 + 1, 7 - i as u32]);
        let unnamed = [[0, 0]; 8];
        let full = |names: &[[u32; 2]; 8], start| {
            let _alone = alone();
            mark_hooked(true);
            set(Some(100.0));
            let mut image = Image::new(names);
            // SAFETY: the image above; the names outlive the call.
            let now = unsafe { update(&raw mut image, start) };
            (now, status().is_empty())
        };
        let (mut now, known) = full(&names, START);
        assert!(known);
        assert_eq!(full(&unnamed, START), (START, false), "no such names: nothing is written");
        let mut start = START;
        start.reverse();
        now.reverse();
        assert_eq!(full(&reversed, start), (now, true));
    }
}
