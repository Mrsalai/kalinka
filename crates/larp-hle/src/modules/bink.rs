//! Skipping the title's Bink movies. The title's own Bink DLL stays loaded
//! and opens every movie as before, but a movie that is skipped is put on
//! its last frame, so the title's own end-of-movie check ends it at once.
//! Off unless asked for, and then every import is bound as before:
//!
//! - `LARP_SKIP_BINK=1` skips the movies that do not loop (logos, intros),
//!   `LARP_SKIP_BINK=all` those that loop too (menu backgrounds, which then
//!   stay dark). Either wins over the option below.
//! - The `skip_intro_movie` option (`settings.ini`, F10; off by default)
//!   skips only the intro, straight on to loading. `LARP_SKIP_INTRO` (`1`/`on`
//!   or `0`/`off`) wins over the file's value (`crate::settings`, which
//!   gives it here through [`ask_skip_intro`] before the imports are bound).
//!   The title opens its movies from memory, so no name reaches the DLL,
//!   and the intro is the first movie, skipped only when its size and
//!   length are the intro's ([`INTRO`]); no later movie is skipped. Its
//!   first frame is decoded before it is skipped, and its sound is muted
//!   and paused.
//!
//! A change of the option takes effect at the next start: the mode is
//! fixed when the first import is bound.
//!
//! Only the exports a player loop calls on an open movie are wrapped; they
//! all take the movie first and at most three integer or pointer arguments,
//! so a wrapper passes all four argument registers on unchanged. Opening,
//! frame buffers, sound and the decoding threads go straight to the DLL.
//! Each movie is looked at once, on the first of these calls for it, when
//! its looping flag is final (`BinkSetWillLoop` may change it after opening).
//!
//! Imports bound by the loader are wrapped ([`SkipMovies`]): those of the
//! executable and its DLLs at startup (beneath the FidelityFX interposer,
//! which only looks at its own DLL), and those of DLLs the title loads
//! later; a Bink export looked up with `GetProcAddress` is not.
//!
//! Written by C-GDev (fork PR 613, 75fe122c; the idea from XCL PR #1053,
//! code written anew for VIctory's loader), as carried in
//! CuteBooty/victory-8gb and lobomfz/VIctory-xmem (0a4aadf, 25b1a09);
//! the `VICTORY_` switches renamed `LARP_` for this tree.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use larp_loader::{ImportResolver, Provenance, Resolution};
use larp_pe::ImportSymbol;

/// Which movies are skipped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Mode {
    Off,
    /// Movies that play once.
    NotLooping,
    All,
    /// Only the intro.
    Intro,
}

/// The intro's width, height and frame count; the title's other movies are
/// 1920x1080.
const INTRO: (u32, u32, u32) = (3840, 2160, 450);
/// Whether the first movie has been looked at ([`Mode::Intro`]).
static FIRST_SEEN: AtomicBool = AtomicBool::new(false);

/// Whether the settings ask for the intro to be skipped ([`ask_skip_intro`]).
static SKIP_INTRO: AtomicBool = AtomicBool::new(false);

/// The `skip_intro_movie` option's value for this run, `LARP_SKIP_INTRO`
/// already applied (`crate::settings`). Read when the first import is bound;
/// a later call changes nothing for this run.
pub fn ask_skip_intro(on: bool) {
    SKIP_INTRO.store(on, Ordering::Relaxed);
}

/// The mode of a run: `LARP_SKIP_BINK`'s `1` or `all` wins; else the intro
/// alone if the settings ask for it; else off.
fn mode_of(skip_bink: Mode, skip_intro: bool) -> Mode {
    match skip_bink {
        Mode::Off if skip_intro => Mode::Intro,
        mode => mode,
    }
}

/// `LARP_SKIP_BINK` (`0`, `1` or `all`), as [`larp_core::switch::word`]
/// reads it.
fn parse_mode(value: Option<&OsStr>) -> Mode {
    match larp_core::switch::word_in("LARP_SKIP_BINK", value, &["0", "1", "all"]) {
        Some("1") => Mode::NotLooping,
        Some("all") => Mode::All,
        _ => Mode::Off,
    }
}

/// The start of the player's movie structure (`HBINK` points at it).
#[repr(C)]
#[allow(dead_code)] // the layout; not every field is read
struct Movie {
    width: u32,
    height: u32,
    frames: u32,
    /// The frame shown now, from 1.
    frame_num: u32,
    last_frame_num: u32,
    frame_rate: u32,
    frame_rate_div: u32,
    read_error: u32,
    open_flags: u32,
}
const _: () = assert!(std::mem::offset_of!(Movie, open_flags) == 0x20);

/// `open_flags`: the movie starts over after its last frame.
const WILL_LOOP: u32 = 0x80;

/// The wrapped exports, in the order of [`WRAPPERS`].
const NAMES: [&str; 11] = [
    "BinkClose",
    "BinkWait",
    "BinkShouldSkip",
    "BinkDoFrame",
    "BinkDoFrameAsync",
    "BinkDoFrameAsyncMulti",
    "BinkDoFrameAsyncWait",
    "BinkNextFrame",
    "BinkGoto",
    "BinkPause",
    "BinkSetVolume",
];
const CLOSE: usize = 0;
/// `BinkPause(movie, pause)`.
const PAUSE: usize = 9;
/// `BinkSetVolume(movie, track, volume)`.
const SET_VOLUME: usize = 10;

type Export = extern "system" fn(*mut Movie, usize, usize, usize) -> usize;

const WRAPPERS: [Export; 11] = [
    close,
    wait,
    should_skip,
    do_frame,
    do_frame_async,
    do_frame_async_multi,
    do_frame_async_wait,
    next_frame,
    goto,
    pause,
    set_volume,
];

/// The DLL's own address of each wrapped export (0 until bound).
static ORIGINALS: [AtomicUsize; 11] = [const { AtomicUsize::new(0) }; 11];
/// The sound tracks whose volume the title set on a movie not yet looked at:
/// muted if the movie turns out to be skipped.
static VOLUMES: Mutex<Option<HashMap<usize, Vec<usize>>>> = Mutex::new(None);
/// The [`Mode`] the wrappers were bound with.
static MODE: AtomicU8 = AtomicU8::new(Mode::Off as u8);
/// Open movies seen so far, and whether each is skipped ([`PLAY`], [`FIRST`], [`SKIP`]).
static MOVIES: Mutex<Option<HashMap<usize, u8>>> = Mutex::new(None);
/// A movie that plays.
const PLAY: u8 = 0;
/// The intro, skipped once its first frame is decoded: a movie put on its last frame before
/// any frame is decoded leaves its frame buffers as allocated, which the title shows once as a
/// full-screen green flash (zeroed YUV); its decoded first frame is dark instead.
const FIRST: u8 = 1;
/// A skipped movie, kept on its last frame.
const SKIP: u8 = 2;

/// The address an import of `dll!name` found at `address` is bound to:
/// a wrapper when movies are skipped and it is a wrapped Bink export.
pub fn wrap(dll: &str, name: &str, address: usize) -> usize {
    static CHOSEN: OnceLock<Mode> = OnceLock::new();
    let mode = *CHOSEN.get_or_init(|| {
        let mode = mode_of(
            parse_mode(std::env::var_os("LARP_SKIP_BINK").as_deref()),
            SKIP_INTRO.load(Ordering::Relaxed),
        );
        if mode != Mode::Off {
            tracing::info!(?mode, "Bink movies are skipped");
        }
        mode
    });
    wrap_with(mode, dll, name, address)
}

fn wrap_with(mode: Mode, dll: &str, name: &str, address: usize) -> usize {
    let is_bink = dll
        .get(..4)
        .is_some_and(|start| start.eq_ignore_ascii_case("bink"));
    if mode == Mode::Off || !is_bink || address == 0 {
        return address;
    }
    let Some(i) = NAMES.iter().position(|&n| n == name) else {
        return address;
    };
    // One Bink DLL: the wrappers call the first one's exports.
    let first = ORIGINALS[i].compare_exchange(0, address, Ordering::AcqRel, Ordering::Acquire);
    if first.is_err_and(|bound| bound != address) {
        tracing::warn!(dll, name, "a second Bink DLL: its movies are not skipped");
        return address;
    }
    MODE.store(mode as u8, Ordering::Relaxed);
    WRAPPERS[i] as usize
}

/// Calls the DLL's own export `i`.
fn forward(i: usize, movie: *mut Movie, a: usize, b: usize, c: usize) -> usize {
    let address = ORIGINALS[i].load(Ordering::Acquire);
    // SAFETY: only a wrapper calls this, and a wrapper is only bound once
    // its original is stored; every wrapped export has this shape (see the
    // module comment).
    let original: Export = unsafe { std::mem::transmute::<usize, Export>(address) };
    original(movie, a, b, c)
}

/// Calls the DLL's own export `i` if the title imports it (bound), else nothing.
fn forward_if_bound(i: usize, movie: *mut Movie, a: usize, b: usize, c: usize) {
    if ORIGINALS[i].load(Ordering::Acquire) != 0 {
        forward(i, movie, a, b, c);
    }
}

fn movies() -> std::sync::MutexGuard<'static, Option<HashMap<usize, u8>>> {
    MOVIES.lock().unwrap_or_else(|e| e.into_inner())
}

fn volumes() -> std::sync::MutexGuard<'static, Option<HashMap<usize, Vec<usize>>>> {
    VOLUMES.lock().unwrap_or_else(|e| e.into_inner())
}

/// The state of a movie already looked at.
fn state_of(movie: *mut Movie) -> Option<u8> {
    movies().as_ref().and_then(|m| m.get(&(movie as usize)).copied())
}

/// Silences a skipped movie: the intro's first decoded frame starts
/// its sound, which would otherwise go on under the menu. Track 0 and every
/// track the title set a volume on.
fn mute(movie: *mut Movie) {
    let mut tracks = volumes()
        .as_mut()
        .and_then(|v| v.remove(&(movie as usize)))
        .unwrap_or_default();
    if !tracks.contains(&0) {
        tracks.push(0);
    }
    for track in tracks {
        forward_if_bound(SET_VOLUME, movie, track, 0, 0);
    }
}

/// Whether `movie` is skipped, deciding it the first time; a skipped movie
/// is (kept) on its last frame.
fn skipped(movie: *mut Movie) -> bool {
    if movie.is_null() {
        return false;
    }
    let mut decided = false;
    let mut guard = movies();
    let movies = guard.get_or_insert_with(HashMap::new);
    let skip = *movies.entry(movie as usize).or_insert_with(|| {
        decided = true;
        // SAFETY: the title passes the handle the DLL opened; it points at
        // the movie structure, which starts with `Movie`.
        let m = unsafe { &*movie };
        let looping = m.open_flags & WILL_LOOP != 0;
        let mode = MODE.load(Ordering::Relaxed);
        let wanted = if mode == Mode::Intro as u8 {
            let first = !FIRST_SEEN.swap(true, Ordering::Relaxed);
            first && (m.width, m.height, m.frames) == INTRO
        } else {
            !looping || mode == Mode::All as u8
        };
        let skip = m.frames > 0 && wanted;
        let state = match (skip, mode == Mode::Intro as u8) {
            (false, _) => PLAY,
            (true, true) => FIRST,
            (true, false) => SKIP,
        };
        tracing::info!(
            width = m.width,
            height = m.height,
            frames = m.frames,
            looping,
            skip,
            "Bink movie"
        );
        state
    });
    drop(guard);
    if decided && skip != PLAY {
        mute(movie);
    } else if decided {
        if let Some(v) = volumes().as_mut() {
            v.remove(&(movie as usize));
        }
    }
    let skip = skip == SKIP;
    if skip {
        // SAFETY: as above; the title reads these fields, the DLL does not
        // run for this movie any more (except to close it).
        unsafe {
            let frames = (*movie).frames;
            (*movie).frame_num = frames;
            (*movie).last_frame_num = frames;
        }
    }
    skip
}

/// The intro's first frame is decoded: from now on it is skipped.
fn decoded(movie: *mut Movie) {
    let mut ended = false;
    {
        let mut movies = movies();
        if let Some(state) = movies.as_mut().and_then(|m| m.get_mut(&(movie as usize))) {
            if *state == FIRST {
                *state = SKIP;
                ended = true;
            }
        }
    }
    if ended {
        // Its sound stops with it: paused and kept muted.
        forward_if_bound(PAUSE, movie, 1, 0, 0);
        mute(movie);
    }
}

extern "system" fn close(movie: *mut Movie, a: usize, b: usize, c: usize) -> usize {
    if let Some(movies) = movies().as_mut() {
        movies.remove(&(movie as usize));
    }
    if let Some(v) = volumes().as_mut() {
        v.remove(&(movie as usize));
    }
    forward(CLOSE, movie, a, b, c)
}

/// The title's volume for a skipped movie is 0; for one not yet
/// looked at, the track is remembered so it can be muted then.
extern "system" fn set_volume(movie: *mut Movie, track: usize, volume: usize, c: usize) -> usize {
    match state_of(movie) {
        Some(PLAY) => forward(SET_VOLUME, movie, track, volume, c),
        Some(_) => forward(SET_VOLUME, movie, track, 0, c),
        None => {
            if !movie.is_null() {
                let mut v = volumes();
                let tracks = v.get_or_insert_with(HashMap::new).entry(movie as usize).or_default();
                if !tracks.contains(&track) {
                    tracks.push(track);
                }
            }
            forward(SET_VOLUME, movie, track, volume, c)
        }
    }
}

/// Generates the wrapper of export `$i` (in [`NAMES`]): it answers
/// `$skipped` for a skipped movie and calls the DLL for any other.
macro_rules! wrapper {
    ($name:ident, $i:literal, $skipped:expr) => {
        extern "system" fn $name(movie: *mut Movie, a: usize, b: usize, c: usize) -> usize {
            if skipped(movie) {
                return $skipped;
            }
            forward($i, movie, a, b, c)
        }
    };
}

// No waiting for the frame's time; nothing to skip; decoding done at once
// (a started asynchronous decode is reported started and finished); no
// advancing or seeking off the last frame.
wrapper!(wait, 1, 0);
wrapper!(should_skip, 2, 0);
wrapper!(do_frame_async, 4, 1);
wrapper!(do_frame_async_multi, 5, 1);
wrapper!(next_frame, 7, 0);

// The decodes also end the intro's first frame ([`FIRST`]).
extern "system" fn do_frame(movie: *mut Movie, a: usize, b: usize, c: usize) -> usize {
    if skipped(movie) {
        return 0;
    }
    let r = forward(3, movie, a, b, c);
    decoded(movie);
    r
}

extern "system" fn do_frame_async_wait(movie: *mut Movie, a: usize, b: usize, c: usize) -> usize {
    if skipped(movie) {
        return 1;
    }
    let r = forward(6, movie, a, b, c);
    if r != 0 {
        decoded(movie);
    }
    r
}
wrapper!(goto, 8, 0);
// A skipped movie stays paused: reported paused, not unpaused.
wrapper!(pause, 9, 1);

/// Resolves through `inner`, binding the title's Bink exports to the
/// wrappers above when `LARP_SKIP_BINK` or the `skip_intro_movie` option
/// asks for it.
pub struct SkipMovies<'a> {
    pub inner: &'a dyn ImportResolver,
}

impl ImportResolver for SkipMovies<'_> {
    fn resolve(&self, dll: &str, symbol: &ImportSymbol) -> Resolution {
        match (self.inner.resolve(dll, symbol), symbol) {
            (
                Resolution::Found {
                    address,
                    provenance: Provenance::Title,
                },
                ImportSymbol::Name { name, .. },
            ) => Resolution::Found {
                address: wrap(dll, name, address),
                provenance: Provenance::Title,
            },
            (found, _) => found,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_values() {
        let mode = |v: &str| parse_mode(Some(OsStr::new(v)));
        assert_eq!(parse_mode(None), Mode::Off);
        assert_eq!(mode(""), Mode::Off);
        assert_eq!(mode("0"), Mode::Off);
        assert_eq!(mode("1"), Mode::NotLooping);
        assert_eq!(mode("all"), Mode::All);
        assert_eq!(mode(" ALL "), Mode::All);
        assert_eq!(mode("yes"), Mode::Off);
    }

    #[test]
    fn skip_bink_wins_over_the_intro_option() {
        // Default: nothing skipped, imports bound as they are.
        assert_eq!(mode_of(Mode::Off, false), Mode::Off);
        // The option (or LARP_SKIP_INTRO) alone: the intro only.
        assert_eq!(mode_of(Mode::Off, true), Mode::Intro);
        // LARP_SKIP_BINK=1 / all keep their meaning with or without it.
        for intro in [false, true] {
            assert_eq!(mode_of(Mode::NotLooping, intro), Mode::NotLooping);
            assert_eq!(mode_of(Mode::All, intro), Mode::All);
        }
    }

    static CALLS: AtomicUsize = AtomicUsize::new(0);
    static CLOSED: AtomicUsize = AtomicUsize::new(0);

    extern "system" fn dll_wait(_: *mut Movie, _: usize, _: usize, _: usize) -> usize {
        CALLS.fetch_add(1, Ordering::Relaxed);
        7
    }
    extern "system" fn dll_next(movie: *mut Movie, _: usize, _: usize, _: usize) -> usize {
        CALLS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: the test's own movie.
        unsafe { (*movie).frame_num += 1 };
        0
    }
    static VOLUME: AtomicUsize = AtomicUsize::new(usize::MAX);
    static MUTED: AtomicUsize = AtomicUsize::new(0);
    static PAUSED: AtomicUsize = AtomicUsize::new(0);
    extern "system" fn dll_volume(_: *mut Movie, track: usize, volume: usize, _: usize) -> usize {
        VOLUME.store(volume, Ordering::Relaxed);
        if track == 5 && volume == 0 {
            MUTED.fetch_add(1, Ordering::Relaxed);
        }
        0
    }
    extern "system" fn dll_pause(_: *mut Movie, pause: usize, _: usize, _: usize) -> usize {
        PAUSED.store(pause, Ordering::Relaxed);
        pause
    }
    extern "system" fn dll_close(_: *mut Movie, _: usize, _: usize, _: usize) -> usize {
        CLOSED.fetch_add(1, Ordering::Relaxed);
        0
    }

    fn movie(frames: u32, open_flags: u32) -> Box<Movie> {
        Box::new(Movie {
            width: 1920,
            height: 1080,
            frames,
            frame_num: 1,
            last_frame_num: 0,
            frame_rate: 30,
            frame_rate_div: 1,
            read_error: 0,
            open_flags,
        })
    }

    // The wrappers' state is global, so all of it in one test.
    #[test]
    fn skips_movies_and_passes_the_rest_through() {
        let bind = |mode, dll: &str, name: &str, f: Export| -> Export {
            let address = wrap_with(mode, dll, name, f as usize);
            // SAFETY: either `f` or a wrapper of the same type.
            unsafe { std::mem::transmute::<usize, Export>(address) }
        };
        let dll = "Bink2Scarlett.dll";
        // Off, other DLLs and exports that are not wrapped stay as they are.
        assert_eq!(wrap_with(Mode::Off, dll, "BinkWait", 0x1000), 0x1000);
        assert_eq!(wrap_with(Mode::All, "game.dll", "BinkWait", 0x1000), 0x1000);
        assert_eq!(wrap_with(Mode::All, dll, "BinkGetRects", 0x1000), 0x1000);

        let wait = bind(Mode::NotLooping, dll, "BinkWait", dll_wait);
        let next = bind(Mode::NotLooping, dll, "BinkNextFrame", dll_next);
        let close = bind(Mode::NotLooping, dll, "BinkClose", dll_close);
        let do_async = bind(Mode::NotLooping, dll, "BinkDoFrameAsyncMulti", dll_wait);
        assert_ne!(wait as usize, dll_wait as *const () as usize);
        // A second Bink DLL keeps its own exports.
        assert_eq!(
            wrap_with(Mode::NotLooping, "bink2other.dll", "BinkWait", 0x2000),
            0x2000
        );

        // A movie that plays once is on its last frame at its first wait,
        // and stays there; the DLL is not called until it is closed.
        let mut intro = movie(300, 0);
        let intro_ptr: *mut Movie = &mut *intro;
        assert_eq!(wait(intro_ptr, 0, 0, 0), 0);
        assert_eq!((intro.frame_num, intro.last_frame_num), (300, 300));
        assert_eq!(do_async(intro_ptr, 0, 0, 0), 1);
        assert_eq!(next(intro_ptr, 0, 0, 0), 0);
        assert_eq!(intro.frame_num, 300);
        assert_eq!(CALLS.load(Ordering::Relaxed), 0);

        // A looping one plays.
        let mut menu = movie(120, WILL_LOOP);
        let menu_ptr: *mut Movie = &mut *menu;
        assert_eq!(wait(menu_ptr, 0, 0, 0), 7);
        next(menu_ptr, 0, 0, 0);
        assert_eq!(menu.frame_num, 2);
        assert_eq!(CALLS.load(Ordering::Relaxed), 2);

        close(intro_ptr, 0, 0, 0);
        close(menu_ptr, 0, 0, 0);
        assert_eq!(CLOSED.load(Ordering::Relaxed), 2);
        assert!(movies().as_ref().unwrap().is_empty());

        // With `all`, looping movies are skipped too (decided per movie,
        // when it is first seen).
        bind(Mode::All, dll, "BinkWait", dll_wait);
        let mut menu = movie(120, WILL_LOOP);
        let menu_ptr: *mut Movie = &mut *menu;
        assert_eq!(wait(menu_ptr, 0, 0, 0), 0);
        assert_eq!(menu.frame_num, 120);
        close(menu_ptr, 0, 0, 0);
        // A null handle (a failed open) goes to the DLL.
        assert_eq!(wait(std::ptr::null_mut(), 0, 0, 0), 7);

        // The intro only: the first movie, when it is the 4K one of 450
        // frames; not another movie, nor a later one like the intro.
        bind(Mode::Intro, dll, "BinkWait", dll_wait);
        let frame = bind(Mode::Intro, dll, "BinkDoFrame", dll_wait);
        let volume = bind(Mode::Intro, dll, "BinkSetVolume", dll_volume);
        let pause = bind(Mode::Intro, dll, "BinkPause", dll_pause);
        let intro = || {
            let mut m = movie(450, 0);
            (m.width, m.height) = (3840, 2160);
            m
        };
        let mut first = intro();
        let first_ptr: *mut Movie = &mut *first;
        let mut again = intro();
        let again_ptr: *mut Movie = &mut *again;
        let mut logo = movie(450, 0);
        let logo_ptr: *mut Movie = &mut *logo;
        // A volume set before it is looked at goes through as it is.
        volume(first_ptr, 5, 32768, 0);
        assert_eq!(VOLUME.load(Ordering::Relaxed), 32768);
        // Its first frame is decoded (no green flash), then it is skipped;
        // its sound is muted from the start and paused when it ends.
        assert_eq!(wait(first_ptr, 0, 0, 0), 7);
        assert_eq!(first.frame_num, 1);
        assert_eq!(MUTED.load(Ordering::Relaxed), 1);
        assert_eq!(PAUSED.load(Ordering::Relaxed), 0);
        assert_eq!(frame(first_ptr, 0, 0, 0), 7);
        assert_eq!(PAUSED.load(Ordering::Relaxed), 1);
        assert_eq!(wait(first_ptr, 0, 0, 0), 0);
        assert_eq!(first.frame_num, 450);
        // The title's own volume and unpausing do not bring it back.
        volume(first_ptr, 5, 32768, 0);
        assert_eq!(VOLUME.load(Ordering::Relaxed), 0);
        assert_eq!(pause(first_ptr, 0, 0, 0), 1);
        assert_eq!(PAUSED.load(Ordering::Relaxed), 1);
        assert_eq!(wait(again_ptr, 0, 0, 0), 7);
        assert_eq!(wait(logo_ptr, 0, 0, 0), 7);
        for m in [first_ptr, again_ptr, logo_ptr] {
            close(m, 0, 0, 0);
        }
        // A first movie that is not the intro: nothing is skipped.
        FIRST_SEEN.store(false, Ordering::Relaxed);
        let mut logo = movie(450, 0);
        let logo_ptr: *mut Movie = &mut *logo;
        let mut late = intro();
        let late_ptr: *mut Movie = &mut *late;
        assert_eq!(wait(logo_ptr, 0, 0, 0), 7);
        assert_eq!(wait(late_ptr, 0, 0, 0), 7);
        close(logo_ptr, 0, 0, 0);
        close(late_ptr, 0, 0, 0);
    }
}
