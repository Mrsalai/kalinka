//! Learning where the game names its districts and missions: while the
//! `discord_learn` option is on, each text the game's interface makes
//! (`apps/larp` `hooks.rs` `ui_texts`, `larp_game::hooks::UiTexts`) is
//! written to `discord-ui.log` beside the settings file, once for each
//! place in the game's code that makes it, with that place. A district's
//! name shown on the screen then names the place that makes it, for a hook
//! of its own.

use std::collections::HashSet;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

static ON: AtomicBool = AtomicBool::new(false);
/// Texts written, and texts seen at all.
static WRITTEN: AtomicU64 = AtomicU64::new(0);
static SEEN: AtomicU64 = AtomicU64::new(0);
/// The most lines written in one run.
const MOST: u64 = 50_000;

struct Log {
    seen: HashSet<u64>,
    out: Option<std::fs::File>,
    path: PathBuf,
}

static LOG: Mutex<Option<Log>> = Mutex::new(None);

pub fn set(on: bool) {
    ON.store(on, Ordering::Release);
}

pub fn on() -> bool {
    ON.load(Ordering::Acquire)
}

/// Where the log goes; called once the settings file is known.
pub fn file(path: PathBuf) {
    *LOG.lock().unwrap_or_else(|e| e.into_inner()) = Some(Log { seen: HashSet::new(), out: None, path });
}

pub fn status() -> String {
    if !on() {
        return String::new();
    }
    format!(
        "On: {} texts written to discord-ui.log ({} made).",
        WRITTEN.load(Ordering::Relaxed),
        SEEN.load(Ordering::Relaxed)
    )
}

/// A text worth writing: 2 to 200 bytes of UTF-8 with a letter in it and no
/// control characters but line breaks.
pub fn readable(bytes: &[u8]) -> Option<&str> {
    if !(2..=200).contains(&bytes.len()) {
        return None;
    }
    let t = std::str::from_utf8(bytes).ok()?;
    if !t.chars().any(char::is_alphabetic) || t.chars().any(|c| c.is_control() && c != '\n' && c != '\r' && c != '\t') {
        return None;
    }
    Some(t)
}

/// FNV-1a of the place and the text.
fn key(place: usize, text: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in place.to_le_bytes().iter().chain(text.as_bytes()) {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}

/// A text the game's interface makes at `place` (an offset in the image,
/// the return address of the call that makes it).
///
/// # Safety
/// `text` is null or `len` readable bytes.
pub unsafe fn text(place: usize, what: &str, text: *const u8, len: usize) {
    if !on() || text.is_null() || len < 2 || len > 200 {
        return;
    }
    SEEN.fetch_add(1, Ordering::Relaxed);
    // SAFETY: the caller's bytes.
    let bytes = unsafe { std::slice::from_raw_parts(text, len) };
    let Some(t) = readable(bytes) else { return };
    let mut guard = LOG.lock().unwrap_or_else(|e| e.into_inner());
    let Some(log) = guard.as_mut() else { return };
    if WRITTEN.load(Ordering::Relaxed) >= MOST || !log.seen.insert(key(place, t)) {
        return;
    }
    let line = t.replace(['\n', '\r'], " | ");
    write(log, &format!("title+{place:#09x}  {what}  {line}"));
    WRITTEN.fetch_add(1, Ordering::Relaxed);
}

/// A line of the layer's own in the log while it is on (the game's status
/// changing), to tell which texts came at which moment of the game.
pub fn mark(text: &str) {
    if !on() {
        return;
    }
    let mut guard = LOG.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(log) = guard.as_mut() {
        write(log, &format!("---------------  {text}"));
    }
}

/// `line` after the seconds since the start; the file made at the first.
fn write(log: &mut Log, line: &str) {
    if log.out.is_none() {
        log.out = std::fs::File::create(&log.path).ok();
        if let Some(o) = &mut log.out {
            let _ = writeln!(o, "; Each text the game's interface made, once per place: the place in the game's code, the kind, the text.");
        }
    }
    let Some(out) = &mut log.out else { return };
    let since = super::START.get().map_or(0, |s| super::now_unix() - s);
    let _ = writeln!(out, "{since:>6}s  {line}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_readable_texts_are_written() {
        assert_eq!(readable(b"Vice Beach"), Some("Vice Beach"));
        assert_eq!(readable("Вайс-Бич".as_bytes()), Some("Вайс-Бич"));
        assert_eq!(readable(b"12345"), None);
        assert_eq!(readable(b"a"), None);
        assert_eq!(readable(b"ab\x01c"), None);
        assert_eq!(readable(&[0xff, 0xfe, b'a']), None);
        assert_eq!(readable(&[b'a'; 201]), None);
    }

    #[test]
    fn a_text_is_written_once_per_place() {
        let dir = std::env::temp_dir().join(format!("larp-learn-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("discord-ui.log");
        file(path.clone());
        set(true);
        let t = b"Vice Beach";
        // SAFETY: the test's own bytes.
        unsafe {
            text(0x1234, "assign", t.as_ptr(), t.len());
            text(0x1234, "assign", t.as_ptr(), t.len());
            text(0x5678, "assign", t.as_ptr(), t.len());
            text(0x5678, "assign", b"\x01\x02".as_ptr(), 2);
        }
        set(false);
        drop(LOG.lock().unwrap().take());
        let written = std::fs::read_to_string(&path).unwrap();
        assert_eq!(written.lines().filter(|l| l.contains("Vice Beach")).count(), 2);
        assert!(written.contains("title+0x0001234"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
