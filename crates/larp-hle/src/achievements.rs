//! Achievements, kept on this PC: a notice in the top right corner with a
//! short chime when the title unlocks one, and a page of them on a key (F4
//! by default) with the count and percentage.
//!
//! Offline there is no service to take them, but before each progress
//! update for `achievements.xboxlive.com` the title asks for that request's
//! token (`XUserGetTokenAndSignatureAsync`, `modules::xuser`), which hands
//! the layer the request's method, URL and body. When the request is that
//! update, the numeric id and percentage of each achievement in the body are
//! kept, the highest per id. Nothing is sent anywhere, no account is used,
//! the token request still fails exactly as before, and the title's saves
//! are never opened: a save loaded with achievements already earned is
//! credited when the title reports them again.
//!
//! Reading the update body is from larpcity/larp #3313 (zorde23); the
//! notice, the page and the chime follow larpcity/larp #4686 (Lucy,
//! Amzi-01), drawn here with VODKA's own overlay panels.
//!
//! Files, all beside the title's `settings.ini` (`<data>/<TITLE ID>/`):
//! - `achievements.txt`: the progress, a line per achievement,
//!   `<id> <percent> <unlocked at>` (Unix seconds, 0 when not known), after
//!   a `#` comment. Rewritten whole (written beside, then renamed over) only
//!   when a percentage goes up. Files of #3313's two columns are read too.
//! - `achievements.ini`: the settings: how many achievements the title has
//!   (`total`, for the "12/55 (22%)" count; 0 shows the count alone), the
//!   language (`en` or `pl`), the notice, its sound, and the page's key.
//!   Written with its defaults when there is none.
//! - `achievements-names.txt`: names of the user's own, `<id>=<name>`, shown
//!   in place of the numbers. VODKA ships no names, descriptions or icons.
//! - `achievement.wav`: played in place of the built-in chime, if present.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

mod paint;

/// The progress file's name, beside `settings.ini`.
pub(crate) const FILE: &str = "achievements.txt";
/// The settings' file.
pub(crate) const CONFIG_FILE: &str = "achievements.ini";
/// The user's own names.
pub(crate) const NAMES_FILE: &str = "achievements-names.txt";
/// The user's own sound.
pub(crate) const SOUND_FILE: &str = "achievement.wav";
/// The user's own sound for the last achievement (all of them unlocked).
pub(crate) const PLATINUM_SOUND_FILE: &str = "achievement-platinum.wav";
/// The user's sound for a rare (or gold) one.
pub(crate) const RARE_SOUND_FILE: &str = "achievement-rare.wav";
/// The share of players who have each achievement (`<id> <share>%`).
pub(crate) const RARITY_FILE: &str = "achievements-rarity.txt";

/// The largest body read; the title's updates are under 200 bytes.
pub(crate) const MAX_BODY: usize = 64 << 10;

/// The most achievements kept; a title has tens of them.
const MAX_IDS: usize = 1024;

/// The deepest JSON nesting read; the update body has three levels.
const MAX_DEPTH: usize = 16;

const HEADER: &str = "# VODKA achievement progress, kept on this PC only: <id>\\t<percent>\\t<unlocked at, Unix seconds>\n";

// ------------------------------------------------------------ the request

/// Whether a URL is the achievements progress update,
/// `https://achievements.xboxlive.com/users/<user>/achievements/<scid>/update`:
/// the scheme and host in any case, an optional `:443`, the path exactly,
/// no query or fragment.
pub(crate) fn is_endpoint(url: &str) -> bool {
    let Some(rest) = url
        .get(..8)
        .filter(|s| s.eq_ignore_ascii_case("https://"))
        .and_then(|_| url.get(8..))
    else {
        return false;
    };
    let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let host = authority.strip_suffix(":443").unwrap_or(authority);
    if !host.eq_ignore_ascii_case("achievements.xboxlive.com") || path.contains(['?', '#']) {
        return false;
    }
    let parts: Vec<&str> = path.split('/').collect();
    matches!(
        parts.as_slice(),
        ["", "users", user, "achievements", scid, "update"] if !user.is_empty() && !scid.is_empty()
    )
}

/// Whether a token request is the achievements progress update: `POST` to
/// [`is_endpoint`].
pub(crate) fn is_update(method: &str, url: &str) -> bool {
    method == "POST" && is_endpoint(url)
}

/// A JSON value, as much of it as the update body needs.
#[derive(Debug)]
enum Json {
    Null,
    Bool,
    /// The value, and whether it was written as a whole number.
    Num(f64, bool),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    /// An object's first value for `key`.
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(fields) => fields.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
}

/// Strict JSON (RFC 8259) of a whole text; None for anything malformed,
/// trailing, or nested deeper than [`MAX_DEPTH`].
fn parse_json(text: &str) -> Option<Json> {
    let mut p = Parser {
        b: text.as_bytes(),
        i: 0,
    };
    let value = p.value(0)?;
    p.space();
    (p.i == p.b.len()).then_some(value)
}

struct Parser<'a> {
    b: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.i += 1;
        }
    }

    fn eat(&mut self, word: &[u8]) -> Option<()> {
        let end = self.i.checked_add(word.len())?;
        (self.b.get(self.i..end)? == word).then(|| self.i = end)
    }

    fn value(&mut self, depth: usize) -> Option<Json> {
        if depth > MAX_DEPTH {
            return None;
        }
        self.space();
        match self.peek()? {
            b'{' => self.object(depth),
            b'[' => self.array(depth),
            b'"' => self.string().map(Json::Str),
            b't' => self.eat(b"true").map(|()| Json::Bool),
            b'f' => self.eat(b"false").map(|()| Json::Bool),
            b'n' => self.eat(b"null").map(|()| Json::Null),
            b'-' | b'0'..=b'9' => self.number(),
            _ => None,
        }
    }

    fn object(&mut self, depth: usize) -> Option<Json> {
        self.i += 1;
        let mut fields = Vec::new();
        self.space();
        if self.peek()? == b'}' {
            self.i += 1;
            return Some(Json::Obj(fields));
        }
        loop {
            self.space();
            let key = self.string()?;
            self.space();
            self.eat(b":")?;
            fields.push((key, self.value(depth + 1)?));
            self.space();
            match self.peek()? {
                b',' => self.i += 1,
                b'}' => {
                    self.i += 1;
                    return Some(Json::Obj(fields));
                }
                _ => return None,
            }
        }
    }

    fn array(&mut self, depth: usize) -> Option<Json> {
        self.i += 1;
        let mut items = Vec::new();
        self.space();
        if self.peek()? == b']' {
            self.i += 1;
            return Some(Json::Arr(items));
        }
        loop {
            items.push(self.value(depth + 1)?);
            self.space();
            match self.peek()? {
                b',' => self.i += 1,
                b']' => {
                    self.i += 1;
                    return Some(Json::Arr(items));
                }
                _ => return None,
            }
        }
    }

    fn string(&mut self) -> Option<String> {
        if self.peek()? != b'"' {
            return None;
        }
        self.i += 1;
        let mut out = String::new();
        loop {
            let start = self.i;
            while !matches!(self.peek()?, b'"' | b'\\' | 0..0x20) {
                self.i += 1;
            }
            // The input is a `str` and the stop bytes are ASCII.
            out.push_str(std::str::from_utf8(&self.b[start..self.i]).ok()?);
            match self.peek()? {
                b'"' => {
                    self.i += 1;
                    return Some(out);
                }
                b'\\' => {
                    self.i += 1;
                    let c = match self.peek()? {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            self.i += 1;
                            let unit = self.hex4()?;
                            self.i -= 1;
                            char::from_u32(u32::from(unit)).unwrap_or('\u{FFFD}')
                        }
                        _ => return None,
                    };
                    self.i += 1;
                    out.push(c);
                }
                _ => return None,
            }
        }
    }

    /// Four hex digits; a lone surrogate half is kept as U+FFFD by the caller.
    fn hex4(&mut self) -> Option<u16> {
        let digits = std::str::from_utf8(self.b.get(self.i..self.i.checked_add(4)?)?).ok()?;
        if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        self.i += 4;
        u16::from_str_radix(digits, 16).ok()
    }

    fn number(&mut self) -> Option<Json> {
        let start = self.i;
        let digits = |p: &mut Self| {
            let from = p.i;
            while matches!(p.peek(), Some(b'0'..=b'9')) {
                p.i += 1;
            }
            p.i > from
        };
        if self.peek() == Some(b'-') {
            self.i += 1;
        }
        if self.peek() == Some(b'0') {
            self.i += 1;
        } else if !digits(self) {
            return None;
        }
        let mut whole = true;
        if self.peek() == Some(b'.') {
            self.i += 1;
            whole = false;
            if !digits(self) {
                return None;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.i += 1;
            whole = false;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if !digits(self) {
                return None;
            }
        }
        let text = std::str::from_utf8(&self.b[start..self.i]).ok()?;
        Some(Json::Num(text.parse().ok()?, whole))
    }
}

/// An achievement id: a whole number from 0 to `u32::MAX`, or a string of
/// only its digits (`"12"`).
fn id_of(value: &Json) -> Option<u32> {
    match value {
        Json::Str(s) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) => s.parse().ok(),
        Json::Num(n, true) if *n >= 0.0 && *n <= f64::from(u32::MAX) => Some(*n as u32),
        _ => None,
    }
}

/// A percentage, 0 to 100 (more is 100, a fraction is dropped): a number
/// that is not negative, or a string of only digits.
fn percent_of(value: &Json) -> Option<u8> {
    let n = match value {
        Json::Num(n, _) => *n,
        Json::Str(s) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) => s.parse().ok()?,
        _ => return None,
    };
    (n.is_finite() && n >= 0.0).then(|| n.min(100.0) as u8)
}

/// What one update reports: the percentage by id.
pub(crate) type Update = BTreeMap<u32, u8>;

/// The progress in an update body,
/// `{"action":"progressUpdate",...,"achievements":[{"id":"3","percentComplete":100}]}`.
/// None for a body that is too large, not UTF-8, not strict JSON, or has no
/// top-level `achievements` array. An item without a valid id and
/// percentage is skipped; the same id twice keeps the higher percentage.
pub(crate) fn parse_update(body: &[u8]) -> Option<Update> {
    if body.len() > MAX_BODY {
        return None;
    }
    // A C string's terminator, when the size counts it.
    let body = body.strip_suffix(b"\0").unwrap_or(body);
    let json = parse_json(std::str::from_utf8(body).ok()?)?;
    let Json::Arr(items) = json.get("achievements")? else {
        return None;
    };
    let mut out = Update::new();
    for item in items {
        let (Some(id), Some(percent)) = (
            item.get("id").and_then(id_of),
            item.get("percentComplete").and_then(percent_of),
        ) else {
            continue;
        };
        if out.len() >= MAX_IDS && !out.contains_key(&id) {
            continue;
        }
        let at = out.entry(id).or_insert(percent);
        *at = (*at).max(percent);
    }
    Some(out)
}

// ------------------------------------------------------------ the progress

/// One achievement's progress.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Got {
    /// 0 to 100; 100 is unlocked.
    pub(crate) percent: u8,
    /// When it was unlocked here (Unix seconds); 0 when not unlocked or not
    /// known.
    pub(crate) when: u64,
}

impl Got {
    fn unlocked(self) -> bool {
        self.percent >= 100
    }
}

/// Progress by id.
pub(crate) type Progress = BTreeMap<u32, Got>;

/// What a raise did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Raised {
    /// It went up, below 100: to, and from.
    Progress(u32, u8, u8),
    /// It reached 100.
    Unlocked(u32),
}

/// Keeps the higher percentage for `id`, its unlock time `now` when it
/// reaches 100; what changed. A new id past [`MAX_IDS`] is not kept.
fn raise(kept: &mut Progress, id: u32, percent: u8, now: u64) -> Option<Raised> {
    let percent = percent.min(100);
    let before = kept.get(&id).map_or(0, |g| g.percent);
    if percent <= before {
        return None;
    }
    if !kept.contains_key(&id) && kept.len() >= MAX_IDS {
        return None;
    }
    let at = kept.entry(id).or_default();
    at.percent = percent;
    if percent >= 100 {
        at.when = now;
        Some(Raised::Unlocked(id))
    } else {
        Some(Raised::Progress(id, percent, before))
    }
}

/// Merges `update` into `kept`; what went up, in id order.
pub(crate) fn merge(kept: &mut Progress, update: &Update, now: u64) -> Vec<Raised> {
    update
        .iter()
        .filter_map(|(&id, &percent)| raise(kept, id, percent, now))
        .collect()
}

/// A progress file's text and how many lines were not understood: lines of
/// `<id> <percent> [<unlocked at>]` (any spaces or tabs), `#` comments and
/// blank lines skipped. None when it has lines and none of them is valid,
/// so that such a file is never written over.
pub(crate) fn parse_file(text: &str) -> Option<(Progress, usize)> {
    let mut out = Progress::new();
    let (mut lines, mut skipped) = (0, 0);
    for line in text.trim_start_matches('\u{FEFF}').lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        lines += 1;
        let mut f = line.split_whitespace();
        let (Some(id), Some(percent)) = (
            f.next().and_then(|t| t.parse::<u32>().ok()),
            f.next().and_then(|t| t.parse::<u32>().ok()),
        ) else {
            skipped += 1;
            continue;
        };
        let when = match f.next() {
            None => Some(0),
            Some(t) => t.parse::<u64>().ok(),
        };
        let (Some(when), None) = (when, f.next()) else {
            skipped += 1;
            continue;
        };
        if out.len() >= MAX_IDS && !out.contains_key(&id) {
            continue;
        }
        let percent = percent.min(100) as u8;
        let at = out.entry(id).or_default();
        if percent >= at.percent {
            *at = Got {
                percent,
                when: if percent >= 100 { when } else { 0 },
            };
        }
    }
    (lines == 0 || !out.is_empty()).then_some((out, skipped))
}

/// The file's text for `progress`.
pub(crate) fn format_file(progress: &Progress) -> String {
    let mut out = String::from(HEADER);
    for (id, got) in progress {
        out.push_str(&format!("{id}\t{}\t{}\n", got.percent, got.when));
    }
    out
}

/// A text file's text: UTF-16 by its byte order mark, else UTF-8 (a byte
/// order mark dropped, anything not UTF-8 replaced).
fn decode(bytes: &[u8]) -> String {
    let utf16 = |bytes: &[u8], le: bool| {
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|p| {
                if le {
                    u16::from_le_bytes([p[0], p[1]])
                } else {
                    u16::from_be_bytes([p[0], p[1]])
                }
            })
            .collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, true),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, false),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// Reads a progress file: missing is empty. An error for a file that
/// cannot be read or has no valid line.
pub(crate) fn read_file(path: &Path) -> std::io::Result<Progress> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Progress::new()),
        Err(e) => return Err(e),
    };
    let (progress, skipped) = parse_file(&decode(&bytes))
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "no valid line"))?;
    if skipped > 0 {
        tracing::warn!(path = %path.display(), skipped, "achievements: lines not understood, dropped at the next write");
    }
    Ok(progress)
}

/// Writes `text` to `path` whole: to a file beside it, then renamed over
/// it, so that a crash while writing leaves the old file.
fn write_whole(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent()
        && !dir.as_os_str().is_empty()
    {
        std::fs::create_dir_all(dir)?;
    }
    let mut new = path.as_os_str().to_owned();
    new.push(".new");
    let written = std::fs::write(&new, text).and_then(|()| std::fs::rename(&new, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    written
}

/// Writes `progress` to `path` whole.
pub(crate) fn write_file(path: &Path, progress: &Progress) -> std::io::Result<()> {
    write_whole(path, &format_file(progress))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The folder the files live in, as a file there named `name`; None while
/// the title's data folder is not known (an empty path would put the file
/// in the current directory).
fn path_of(name: &str) -> Option<PathBuf> {
    let title = crate::runtime::title();
    (!title.storage.as_os_str().is_empty()).then(|| title.achievements_file(name))
}

/// What this run knows.
struct State {
    /// The file's progress and what the title reported since; None until the
    /// file is read.
    kept: Option<Progress>,
    /// The file could not be read: it is never written this run.
    frozen: bool,
    /// A raise is not on disk yet (the last write failed).
    unsaved: bool,
}

static STATE: Mutex<State> = Mutex::new(State {
    kept: None,
    frozen: false,
    unsaved: false,
});

/// Reads the file into `state` the first time.
fn loaded(state: &mut State) -> &mut Progress {
    if state.kept.is_none() {
        let read = match path_of(FILE) {
            Some(path) => read_file(&path).unwrap_or_else(|e| {
                state.frozen = true;
                tracing::warn!(path = %path.display(), "achievements: could not read, progress kept for this run only: {e}");
                Progress::new()
            }),
            None => Progress::new(),
        };
        state.kept = Some(read);
    }
    state.kept.get_or_insert_with(Progress::new)
}

/// A copy of what is known.
fn progress() -> Progress {
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    loaded(&mut state).clone()
}

/// An achievements progress update's body ([`is_update`] already checked):
/// its progress is merged and, when something went up, written; an unlock
/// shows a notice.
pub(crate) fn noted_update(body: &[u8]) {
    let Some(update) = parse_update(body) else {
        tracing::debug!(
            body_size = body.len(),
            "achievements: update body not understood"
        );
        return;
    };
    if update.is_empty() {
        return;
    }
    tracing::info!(?update, "achievements: the title reported progress");
    let path = path_of(FILE);
    let raised = {
        let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
        let state = &mut *state;
        let raised = merge(loaded(state), &update, now());
        if let Some(path) = &path
            && !state.frozen
            && (state.unsaved || !raised.is_empty())
        {
            state.unsaved = false;
            if let Err(e) = write_file(path, state.kept.as_ref().unwrap_or(&Progress::new())) {
                state.unsaved = true;
                tracing::warn!(path = %path.display(), "achievements: could not write, will try again: {e}");
            }
        }
        raised
    };
    for r in raised {
        match r {
            Raised::Unlocked(id) => tracing::info!(id, "achievement unlocked"),
            Raised::Progress(id, percent, _) => tracing::info!(id, percent, "achievement progress"),
        }
        send(r);
    }
}

// ------------------------------------------------------------ the settings

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lang {
    En,
    Pl,
}

/// The game's language, as the game is told it: VODKA's language setting
/// (`LARP_GAME_LANGUAGE`) or else the Windows user's; Polish for `pl`,
/// English for anything else.
pub(crate) fn game_lang() -> Lang {
    let locale = crate::modules::kernel::game_language_override()
        .map(str::to_owned)
        .unwrap_or_else(|| {
            use windows_sys::Win32::Globalization::GetUserDefaultLocaleName;
            let mut buf = [0u16; 85];
            // SAFETY: a buffer of its stated length.
            let len = unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32) };
            String::from_utf16_lossy(&buf[..(len.max(1) as usize - 1)])
        });
    lang_of(&locale)
}

/// The language for a locale name ("pl-PL").
fn lang_of(locale: &str) -> Lang {
    if locale.to_ascii_lowercase().starts_with("pl") {
        Lang::Pl
    } else {
        Lang::En
    }
}

/// The settings (`achievements.ini`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Config {
    /// How many achievements the title has; 0: not known, the count shows
    /// alone.
    pub(crate) total: u32,
    pub(crate) lang: Lang,
    /// Whether an unlock shows a notice, and plays its sound.
    pub(crate) popup: bool,
    pub(crate) sound: bool,
    /// How long a notice stays.
    pub(crate) seconds: u32,
    /// Where notices show (`larp_gpu::overlay::set_toast_anchor`).
    pub(crate) position: u8,
    /// The notices' and the page's accent.
    pub(crate) accent: paint::Rgb,
    /// The page's key (a virtual key); None: no key.
    pub(crate) key: Option<u8>,
    /// Whether the pad's own button (Xbox, PS) shows the page.
    pub(crate) pad_button: bool,
    /// On the page, the key that shows the hidden achievements.
    pub(crate) reveal_key: Option<u8>,
    /// The notices' look.
    pub(crate) style: NoticeStyle,
    /// Under this share of players (hundredths of a percent) an achievement is
    /// rare: its own notice, sound and mark.
    pub(crate) rare_below: u16,
    /// Whether the share of players shows (when it is known).
    pub(crate) rarity: bool,
    /// How the page starts sorted: 0 by date, 1 the rarest first, 2 the
    /// most held first.
    pub(crate) sort: u8,
    /// Quiet short notices as one in progress passes a quarter, a half and
    /// three quarters.
    pub(crate) progress_popup: bool,
}

/// The rare threshold of the settings read last, for the page's filter.
static RARE_BELOW: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(1000);

fn rare_below() -> u16 {
    RARE_BELOW.load(Ordering::Relaxed)
}

/// How notices look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoticeStyle {
    /// A coloured bar by the achievement's kind, with a round badge.
    Badge,
    /// A dark card with a picture (as #501 first drew it).
    Card,
}

const VK_F4: u8 = 0x73;

impl Default for Config {
    fn default() -> Self {
        Config {
            total: 0,
            lang: game_lang(),
            popup: true,
            sound: true,
            seconds: 6,
            position: 1,
            accent: paint::rgb(0x6BBF3A),
            key: Some(VK_F4),
            pad_button: true,
            reveal_key: None,
            style: NoticeStyle::Badge,
            rare_below: 1000,
            rarity: true,
            sort: 0,
            progress_popup: false,
        }
    }
}

const CONFIG_TEXT: &str = "\
; VODKA achievements: kept on this PC only. Nothing is sent anywhere and no account is used.
; Progress is in achievements.txt; your own names for them go in achievements-names.txt.

; How many achievements the game has, for the \"12/55 (22%)\" count (0: as many as
; VODKA's built-in list for the game has, if it has one; else the count alone).
total = 0
; The notices' and the page's language: auto (the game's), en or pl.
language = auto
; A notice when one unlocks, with a sound
; (achievement.wav beside this file if there is one, else a short chime).
popup = on
sound = on
; Seconds a notice stays.
popup_seconds = 6
; Where notices show: top (the middle), top-right, bottom or bottom-right.
popup_position = top
; The notices' and the page's accent colour.
accent = #6BBF3A
; The key that shows the page (F1-F12, a letter or digit, ...; off: none).
key = F4
; The pad's own button (Xbox or PS) shows the page too: on or off. Windows opens
; the Game Bar on the Xbox button unless that is turned off in the Game Bar's settings.
pad_button = on
; On the page, a key that shows or hides the hidden achievements (off: none;
; a letter or digit types into the search instead).
reveal_key = off
; How notices look: badge (a bar coloured by the kind: common, rare, silver, gold,
; platinum, with a round badge) or card (a dark card with the picture).
popup_style = badge
; Under this share of players (in percent) an achievement is rare: its own notice,
; sound (achievement-rare.wav if present) and a diamond on the page. The shares
; come from achievements-rarity.txt beside this file (lines like \"13 0.2%\").
rare_below = 10
; Show the share of players who have each achievement: on or off.
rarity = on
; How the page lists each part: default (by date and progress), rarest (the rarest
; first) or common (the most held first). F3, the pad's right stick or a click on
; the switch go round them on the page.
sort = default
; A short quiet notice as an achievement in progress passes 25%, 50% and 75%: on or off.
progress_popup = off
";

fn switch(value: &str) -> Option<bool> {
    match value.to_ascii_lowercase().as_str() {
        "on" | "1" | "true" | "yes" => Some(true),
        "off" | "0" | "false" | "no" => Some(false),
        _ => None,
    }
}

/// A key setting: a key's name, or `off`.
fn key_setting(value: &str) -> Option<Option<u8>> {
    if value.eq_ignore_ascii_case("off") || value.eq_ignore_ascii_case("none") {
        return Some(None);
    }
    crate::modules::gameinput::mnk::key(value).map(Some)
}

/// The settings in `text`, defaults for what is missing; and the lines not
/// understood.
pub(crate) fn parse_config(text: &str) -> (Config, Vec<String>) {
    let mut c = Config::default();
    let mut bad = Vec::new();
    for line in text.trim_start_matches('\u{FEFF}').lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with([';', '#', '[']) {
            continue;
        }
        let Some((key, value)) = t.split_once('=') else {
            bad.push(t.to_owned());
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        // `#` starts a colour here, so only `;` starts a comment.
        let value = value.split(';').next().unwrap_or("").trim();
        let ok = match key.as_str() {
            "total" => value.parse().map(|v| c.total = v).is_ok(),
            "language" | "lang" => match value.to_ascii_lowercase().as_str() {
                "auto" => Some(game_lang()),
                "en" => Some(Lang::En),
                "pl" => Some(Lang::Pl),
                _ => None,
            }
            .map(|l| c.lang = l)
            .is_some(),
            "popup" => switch(value).map(|v| c.popup = v).is_some(),
            "sound" => switch(value).map(|v| c.sound = v).is_some(),
            "popup_seconds" => value
                .parse::<u32>()
                .ok()
                .filter(|v| (1..=60).contains(v))
                .map(|v| c.seconds = v)
                .is_some(),
            "popup_position" => match value.to_ascii_lowercase().as_str() {
                "top-right" => Some(0),
                "top" | "top-center" | "center" => Some(1),
                "bottom" => Some(2),
                "bottom-right" => Some(3),
                _ => None,
            }
            .map(|p| c.position = p)
            .is_some(),
            "accent" => {
                let hex = value.trim_start_matches('#');
                (hex.len() == 6)
                    .then(|| u32::from_str_radix(hex, 16).ok())
                    .flatten()
                    .map(|v| c.accent = paint::rgb(v))
                    .is_some()
            }
            "key" => key_setting(value).map(|k| c.key = k).is_some(),
            "pad_button" => switch(value).map(|v| c.pad_button = v).is_some(),
            "reveal_key" => key_setting(value).map(|k| c.reveal_key = k).is_some(),
            "popup_style" => match value.to_ascii_lowercase().as_str() {
                "badge" | "xbox" => Some(NoticeStyle::Badge),
                "card" | "playstation" => Some(NoticeStyle::Card),
                _ => None,
            }
            .map(|v| c.style = v)
            .is_some(),
            "rare_below" => rarity_of(&format!("{}%", value.trim_end_matches('%')))
                .map(|v| c.rare_below = v)
                .is_some(),
            "rarity" => switch(value).map(|v| c.rarity = v).is_some(),
            "sort" => match value.to_ascii_lowercase().as_str() {
                "default" | "date" => Some(0),
                "rarest" | "rarity" | "rare" => Some(1),
                "common" | "commonest" | "most" => Some(2),
                _ => None,
            }
            .map(|v| c.sort = v)
            .is_some(),
            "progress_popup" => switch(value).map(|v| c.progress_popup = v).is_some(),
            _ => false,
        };
        if !ok {
            bad.push(t.to_owned());
        }
    }
    (c, bad)
}

const NAMES_TEXT: &str = "\
# Your own names for the achievements, shown in place of their numbers.
# One per line: <number>=<name> | <description> | <points> | /<goal> | secret
# Only the name is needed. \"secret\" keeps one folded among the hidden
# achievements on the page until it unlocks; \"/100\" shows its progress as a
# count (59/100) worked out from the percentage the game reports. For example:
# 12=My first one | Do the first thing. | 10
# 13=Collector | Find 100 things. | 20 | /100
# achievements-names-en.txt or achievements-names-pl.txt, if there, is read in
# its place for that language. Pictures: achievements-icons\\<number>.png.
# For some games VODKA has the names built in (no pictures); a number named
# here replaces its built-in name. This file is yours and is only read.
";

/// The settings, read once (the file and the names' file are written with
/// their defaults when missing).
pub(crate) fn config() -> &'static Config {
    static CONFIG: OnceLock<Config> = OnceLock::new();
    CONFIG.get_or_init(|| {
        let Some(path) = path_of(CONFIG_FILE) else {
            return Config::default();
        };
        let text = match std::fs::read(&path) {
            Ok(bytes) => decode(&bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if let Err(e) = write_whole(&path, CONFIG_TEXT) {
                    tracing::warn!(path = %path.display(), "achievements: settings not written ({e}), the defaults are used");
                }
                if let Some(names) = path_of(NAMES_FILE)
                    && !names.exists()
                {
                    let _ = write_whole(&names, NAMES_TEXT);
                }
                CONFIG_TEXT.to_owned()
            }
            Err(e) => {
                tracing::warn!(path = %path.display(), "achievements: settings not read ({e}), the defaults are used");
                String::new()
            }
        };
        let (mut config, bad) = parse_config(&text);
        if config.total == 0 {
            config.total = built_in_names(crate::runtime::title().id, Lang::En)
                .map_or(0, |list| parse_names(list).len() as u32);
        }
        for line in bad {
            tracing::warn!(path = %path.display(), line, "achievements: setting not understood, ignored");
        }
        tracing::info!(?config, "achievements: settings");
        RARE_BELOW.store(config.rare_below, Ordering::Relaxed);
        SORT.store(config.sort, Ordering::Relaxed);
        larp_gpu::overlay::set_toast_anchor(config.position);
        config
    })
}

/// An achievement's grade, as a console's trophies have them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Grade {
    #[default]
    Bronze,
    Silver,
    Gold,
    Platinum,
}

/// One achievement as the user named it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) name: String,
    pub(crate) detail: String,
    pub(crate) points: Option<u32>,
    /// Folded among the hidden achievements until it unlocks.
    pub(crate) secret: bool,
    /// How many it takes, to show its progress as a count.
    pub(crate) goal: Option<u32>,
    /// Its grade, when the list gives one.
    pub(crate) grade: Option<Grade>,
    /// How many players have it, in hundredths of a percent (4300: 43 %),
    /// when known (`~43%` in the list or `achievements-rarity.txt`).
    pub(crate) rarity: Option<u16>,
    /// Marked rare by hand (`rare`), whatever its share.
    pub(crate) rare: bool,
    /// It can be missed for good (`missable`).
    pub(crate) missable: bool,
}

impl Entry {
    /// Whether it is rare: marked so, or held by fewer players than
    /// `threshold` hundredths of a percent.
    pub(crate) fn is_rare(&self, threshold: u16) -> bool {
        self.rare || self.rarity.is_some_and(|r| r < threshold)
    }
}

/// A share of players, `~43%`, `43%`, `0.25%` or `<1%`, in hundredths
/// of a percent.
fn rarity_of(field: &str) -> Option<u16> {
    let t = field.trim().trim_start_matches('~');
    let (under, t) = match t.strip_prefix('<') {
        Some(rest) => (true, rest.trim()),
        None => (false, t),
    };
    let pct: f32 = t.strip_suffix('%')?.trim().replace(',', ".").parse().ok()?;
    if !(0.0..=100.0).contains(&pct) {
        return None;
    }
    let hundredths = (pct * 100.0).round() as u16;
    Some(if under {
        hundredths.saturating_sub(1).max(1)
    } else {
        hundredths
    })
}

/// The user's names: `<id>=<name> | <description> | <points> | secret`
/// lines (`#` and `;` comments); only the name is needed. Further fields,
/// in any order: `/<goal>`, a grade (`bronze`, `silver`, `gold`,
/// `platinum`), a share of players (`~43%`), `rare` and `missable`.
pub(crate) fn parse_names(text: &str) -> BTreeMap<u32, Entry> {
    text.trim_start_matches('\u{FEFF}')
        .lines()
        .filter_map(|line| {
            let t = line.trim();
            if t.starts_with(['#', ';']) {
                return None;
            }
            let (id, rest) = t.split_once('=')?;
            let id = id.trim().parse().ok()?;
            let mut fields = rest.split('|').map(str::trim);
            let mut e = Entry {
                name: fields.next().unwrap_or("").to_owned(),
                detail: fields.next().unwrap_or("").to_owned(),
                ..Entry::default()
            };
            for f in fields {
                if let Some(goal) = f.strip_prefix('/').and_then(|g| g.trim().parse().ok()) {
                    e.goal = Some(goal).filter(|&g| g > 0);
                } else if let Ok(points) = f.parse() {
                    e.points = Some(points);
                } else if let Some(r) = rarity_of(f) {
                    e.rarity = Some(r);
                } else {
                    match f.to_lowercase().as_str() {
                        "secret" | "hidden" | "ukryte" | "ukryty" | "tajne" => e.secret = true,
                        "bronze" | "brąz" => e.grade = Some(Grade::Bronze),
                        "silver" | "srebro" => e.grade = Some(Grade::Silver),
                        "gold" | "złoto" => e.grade = Some(Grade::Gold),
                        "platinum" | "platyna" => e.grade = Some(Grade::Platinum),
                        "rare" | "rzadkie" => e.rare = true,
                        "missable" | "do przegapienia" => e.missable = true,
                        _ => {}
                    }
                }
            }
            (!e.name.is_empty() || !e.detail.is_empty()).then_some((id, e))
        })
        .collect()
}

/// The names' file for a language: `achievements-names-en.txt`.
fn names_file_for(lang: Lang) -> String {
    let code = match lang {
        Lang::En => "en",
        Lang::Pl => "pl",
    };
    NAMES_FILE.replace(".txt", &format!("-{code}.txt"))
}

/// VODKA's own lists of some titles' achievements (names, descriptions and
/// points as publicly listed; no pictures), by title id and language.
const BUILT_IN: &[(u32, Lang, &str)] = &[
    (
        0x7952_987A,
        Lang::En,
        include_str!("achievements/titles/7952987A-en.txt"),
    ),
    (
        0x7952_987A,
        Lang::Pl,
        include_str!("achievements/titles/7952987A-pl.txt"),
    ),
];

/// The built-in list of `title`'s achievements in `lang` (else in
/// English), if VODKA has one.
fn built_in_names(title: u32, lang: Lang) -> Option<&'static str> {
    let of = |l: Lang| {
        BUILT_IN
            .iter()
            .find(|(id, at, _)| *id == title && *at == l)
            .map(|(.., list)| *list)
    };
    of(lang).or_else(|| of(Lang::En))
}

/// The names, read each time (the file is small, and may be edited while
/// playing): the built-in list if there is one, each number the user named
/// in the language's own file (else `achievements-names.txt`) in place of
/// its built-in one.
fn names() -> BTreeMap<u32, Entry> {
    let lang = config().lang;
    let mut names = built_in_names(crate::runtime::title().id, lang)
        .map(parse_names)
        .unwrap_or_default();
    let own = [names_file_for(lang), NAMES_FILE.to_owned()]
        .iter()
        .filter_map(|name| path_of(name))
        .find_map(|p| std::fs::read(p).ok())
        .map(|b| parse_names(&decode(&b)))
        .unwrap_or_default();
    names.extend(own);
    // The built-in shares, where the lists gave none; then the user's own.
    if let Some(list) = built_in_rarity(crate::runtime::title().id) {
        for (id, r) in parse_rarity(list) {
            let e = names.entry(id).or_default();
            e.rarity = e.rarity.or(Some(r));
        }
    }
    if let Some(text) = path_of(RARITY_FILE).and_then(|p| std::fs::read(p).ok()) {
        for (id, r) in parse_rarity(&decode(&text)) {
            names.entry(id).or_default().rarity = Some(r);
        }
    }
    names
}

/// VODKA's own shares of players for some titles' achievements (public
/// figures, the sources in each file's head), by title id.
const BUILT_IN_RARITY: &[(u32, &str)] = &[(
    0x7952_987A,
    include_str!("achievements/titles/7952987A-rarity.txt"),
)];

fn built_in_rarity(title: u32) -> Option<&'static str> {
    BUILT_IN_RARITY
        .iter()
        .find(|(id, _)| *id == title)
        .map(|(_, list)| *list)
}

/// `achievements-rarity.txt`: `<id> <share>` lines (`12 3.5%`, `#`
/// comments), the share of players who have each, for the rarity shown.
pub(crate) fn parse_rarity(text: &str) -> BTreeMap<u32, u16> {
    text.trim_start_matches('\u{FEFF}')
        .lines()
        .filter_map(|line| {
            let t = line.trim();
            if t.starts_with(['#', ';']) {
                return None;
            }
            let mut parts = t.split(|c: char| c.is_whitespace() || c == '=' || c == '\t');
            let id = parts.next()?.trim().parse().ok()?;
            let share = parts.find(|p| !p.is_empty())?;
            let share = if share.ends_with('%') {
                share.to_owned()
            } else {
                format!("{share}%")
            };
            Some((id, rarity_of(&share)?))
        })
        .collect()
}

// ------------------------------------------------------------ the words

struct Words {
    unlocked: &'static str,
    page: &'static str,
    unlocked_on: &'static str,
    unlocked_section: &'static str,
    locked_section: &'static str,
    hidden_section: &'static str,
    hidden_count: &'static str,
    hidden_detail: &'static str,
    masked_name: &'static str,
    masked_detail: &'static str,
    expand: &'static str,
    show: &'static str,
    collapse: &'static str,
    conceal: &'static str,
    pad: &'static str,
    see_all: &'static str,
    choose: &'static str,
    page_jump: &'static str,
    close: &'static str,
    points: &'static str,
    kept: &'static str,
    nothing: &'static str,
    names_hint: &'static str,
    filters: [&'static str; 4],
    find: &'static str,
    type_key: &'static str,
    space: &'static str,
    done: &'static str,
    platinum: &'static str,
    search: &'static str,
    search_pad: &'static str,
    /// Beside the caret of a clicked, empty search box.
    type_hint: &'static str,
    cursor: &'static str,
    symbols: &'static str,
    accents: &'static str,
    caps: &'static str,
    backspace: &'static str,
    clear: &'static str,
    no_match: &'static str,
    months: [&'static str; 12],
    /// The badge notices' captions, by kind.
    kind_common: &'static str,
    kind_secret: &'static str,
    kind_rare: &'static str,
    kind_silver: &'static str,
    kind_gold: &'static str,
    kind_platinum: &'static str,
    /// After a share: "3% of players have it".
    of_players: &'static str,
    missable: &'static str,
    /// The page's header figures.
    stat_points: &'static str,
    stat_count: &'static str,
    stat_progress: &'static str,
    locked: &'static str,
    in_progress: &'static str,
    /// The sort switch's two states.
    sort_default: &'static str,
    sort_rarity: &'static str,
    sort_common: &'static str,
}

const EN: Words = Words {
    unlocked: "Achievement unlocked!",
    page: "Achievements",
    unlocked_on: "Unlocked",
    unlocked_section: "UNLOCKED ACHIEVEMENTS",
    locked_section: "LOCKED ACHIEVEMENTS",
    hidden_section: "HIDDEN ACHIEVEMENTS",
    hidden_count: "Hidden achievements:",
    hidden_detail: "Details for these achievements will be revealed once unlocked.",
    masked_name: "Hidden achievement",
    masked_detail: "Spoiler: choose it to reveal just this one.",
    expand: "expand",
    show: "reveal",
    collapse: "collapse",
    conceal: "hide",
    pad: "pad button",
    see_all: "see them all",
    choose: "select",
    page_jump: "scroll",
    close: "close",
    points: "pts",
    kept: "Kept on this PC only (achievements.txt). No account, no network.",
    nothing: "Nothing unlocked yet.",
    names_hint: "Names and descriptions: achievements-names.txt (12=Name | Description | 20)",
    filters: ["All", "Unlocked", "Locked", "Rare"],
    find: "search",
    type_key: "type",
    space: "Space",
    done: "Done",
    platinum: "Platinum! Every achievement unlocked",
    search: "Search: start typing",
    search_pad: "Search",
    type_hint: "type on your keyboard",
    cursor: "Cursor",
    symbols: "Symbols",
    accents: "Accents",
    caps: "Caps",
    backspace: "Backspace",
    clear: "clear",
    no_match: "Nothing matches",
    months: [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ],
    kind_common: "Achievement unlocked",
    kind_secret: "Secret achievement unlocked",
    kind_rare: "Rare achievement unlocked",
    kind_silver: "Silver achievement unlocked",
    kind_gold: "Gold achievement unlocked",
    kind_platinum: "Platinum achievement unlocked",
    of_players: "of players unlocked this",
    missable: "Missable",
    stat_points: "Points",
    stat_count: "Achievements",
    stat_progress: "Overall progress",
    locked: "Locked",
    in_progress: "In progress",
    sort_default: "By date",
    sort_rarity: "Rarest first",
    sort_common: "Most earned first",
};

const PL: Words = Words {
    unlocked: "Osiągnięcie odblokowane!",
    page: "Osiągnięcia",
    unlocked_on: "Odblokowano:",
    unlocked_section: "ODBLOKOWANE OSIĄGNIĘCIA",
    locked_section: "NIEODBLOKOWANE OSIĄGNIĘCIA",
    hidden_section: "UKRYTE OSIĄGNIĘCIA",
    hidden_count: "Ukryte osiągnięcia:",
    hidden_detail: "Szczegóły tych osiągnięć zostaną podane po ich odblokowaniu.",
    masked_name: "Ukryte osiągnięcie",
    masked_detail: "Spoiler: wybierz, aby odkryć tylko to jedno.",
    expand: "rozwiń",
    show: "odkryj",
    collapse: "zwiń",
    conceal: "ukryj",
    pad: "przycisk pada",
    see_all: "lista osiągnięć",
    choose: "wybór",
    page_jump: "przewiń",
    close: "zamknij",
    points: "pkt",
    kept: "Zapisane tylko na tym PC (achievements.txt). Bez konta i sieci.",
    nothing: "Nic jeszcze nie odblokowano.",
    names_hint: "Nazwy i opisy: achievements-names.txt (12=Nazwa | Opis | 20)",
    filters: ["Wszystkie", "Zdobyte", "Niezdobyte", "Rzadkie"],
    find: "szukaj",
    type_key: "wpisz",
    space: "Spacja",
    done: "Gotowe",
    platinum: "Platyna! Wszystkie osiągnięcia zdobyte",
    search: "Szukaj: zacznij pisać",
    search_pad: "Szukaj",
    type_hint: "pisz na klawiaturze",
    cursor: "Kursor",
    symbols: "Symbole",
    accents: "Akcenty",
    caps: "Caps",
    backspace: "Usuń",
    clear: "wyczyść",
    no_match: "Nic nie pasuje do",
    months: [
        "sty", "lut", "mar", "kwi", "maj", "cze", "lip", "sie", "wrz", "paź", "lis", "gru",
    ],
    kind_common: "Osiągnięcie odblokowane",
    kind_secret: "Ukryte osiągnięcie odblokowane",
    kind_rare: "Rzadkie osiągnięcie odblokowane",
    kind_silver: "Srebrne osiągnięcie odblokowane",
    kind_gold: "Złote osiągnięcie odblokowane",
    kind_platinum: "Platynowe osiągnięcie odblokowane",
    of_players: "graczy ma to osiągnięcie",
    missable: "Do przegapienia",
    stat_points: "Punkty",
    stat_count: "Osiągnięcia",
    stat_progress: "Postęp",
    locked: "Zablokowane",
    in_progress: "W toku",
    sort_default: "Wg daty",
    sort_rarity: "Najrzadsze",
    sort_common: "Najczęstsze",
};

fn words(lang: Lang) -> &'static Words {
    match lang {
        Lang::En => &EN,
        Lang::Pl => &PL,
    }
}

/// The Polish word for `n` achievements.
fn achievements_pl(n: usize) -> &'static str {
    if n == 1 {
        "osiągnięcie"
    } else if (2..=4).contains(&(n % 10)) && !(12..=14).contains(&(n % 100)) {
        "osiągnięcia"
    } else {
        "osiągnięć"
    }
}

/// "N achievements credited!", a notice's heading.
fn credited(lang: Lang, n: usize) -> String {
    match lang {
        Lang::En => format!("{n} achievements credited!"),
        Lang::Pl => format!("Zaliczono {n} {}!", achievements_pl(n)),
    }
}

/// "N more without a name", the card for those the user has not named.
fn unnamed_rest(lang: Lang, n: usize) -> String {
    match lang {
        Lang::En => format!("{n} more locked, not named"),
        Lang::Pl => format!("Pozostałe zablokowane bez nazwy: {n}"),
    }
}

/// The count: "12/55 (22%)", or "12" with no total. The percentage is
/// rounded, but never 100 before all are unlocked.
pub(crate) fn count_text(done: usize, total: u32) -> String {
    if total == 0 {
        return format!("{done}");
    }
    format!("{done}/{total} ({}%)", percent_of_total(done, total))
}

fn percent_of_total(done: usize, total: u32) -> usize {
    let (done, total) = (done.min(total as usize), (total as usize).max(1));
    let percent = (done * 200 + total) / (2 * total);
    if done < total {
        percent.min(99)
    } else {
        percent
    }
}

/// The days since 1970-01-01 of a civil date (Howard Hinnant's
/// `days_from_civil`).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The civil date of a day since 1970-01-01 (Hinnant's `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// The local time's offset from UTC now, in seconds.
fn local_offset() -> i64 {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};
    let secs = |t: &SYSTEMTIME| {
        days_from_civil(i64::from(t.wYear), i64::from(t.wMonth), i64::from(t.wDay)) * 86_400
            + i64::from(t.wHour) * 3600
            + i64::from(t.wMinute) * 60
            + i64::from(t.wSecond)
    };
    // SAFETY: plain out-parameters.
    let (local, utc) = unsafe {
        let mut local = std::mem::zeroed::<SYSTEMTIME>();
        let mut utc = std::mem::zeroed::<SYSTEMTIME>();
        GetLocalTime(&mut local);
        GetSystemTime(&mut utc);
        (local, utc)
    };
    // To the quarter hour, so that a second ticking between the calls is lost.
    ((secs(&local) - secs(&utc)) as f64 / 900.0).round() as i64 * 900
}

/// A Unix time as a date and time at `offset` seconds from UTC, as Steam
/// writes it: "11 gru 2026, 10:51".
fn when_text(secs: u64, offset: i64, lang: Lang) -> String {
    let local = secs as i64 + offset;
    let (y, m, d) = civil_from_days(local.div_euclid(86_400));
    let minutes = local.rem_euclid(86_400) / 60;
    let month = words(lang).months[(m - 1) as usize];
    format!("{d} {month} {y}, {:02}:{:02}", minutes / 60, minutes % 60)
}

/// Progress as a count of `goal` worked out from the percentage
/// ("59/100"; "~148/250" where a percent is more than one), or the
/// percentage.
fn progress_text(percent: u8, goal: Option<u32>) -> String {
    match goal {
        Some(goal) => {
            let count = (u32::from(percent) * goal + 50) / 100;
            if goal > 100 {
                format!("~{count}/{goal}")
            } else {
                format!("{count}/{goal}")
            }
        }
        None => format!("{percent}%"),
    }
}

/// What opens the page, for the hints: "F4 / pad button".
fn opener(config: &Config) -> String {
    let w = words(config.lang);
    let key = config.key.map(crate::modules::gameinput::mnk::vk_name);
    match (key, config.pad_button) {
        (Some(k), true) => format!("{k} / {}", w.pad),
        (Some(k), false) => k,
        (None, true) => w.pad.to_owned(),
        (None, false) => String::new(),
    }
}

// ------------------------------------------------------------ the look

const PILL: paint::Rgb = [0x24, 0x24, 0x28];
const PILL_EDGE: paint::Rgb = [0x3c, 0x3c, 0x42];
const BADGE: paint::Rgb = [0x32, 0x32, 0x37];
const WHITE: paint::Rgb = [0xf4, 0xf4, 0xf6];
const MUTED: paint::Rgb = [0xa8, 0xa8, 0xb0];
const SUBTLE: paint::Rgb = [0x72, 0x72, 0x7a];
const PAGE: paint::Rgb = [0x15, 0x15, 0x18];
const CARD: paint::Rgb = [0x20, 0x20, 0x24];
const CARD_DONE: paint::Rgb = [0x27, 0x29, 0x2c];
const TILE: paint::Rgb = [0x2e, 0x2e, 0x33];
const TRACK: paint::Rgb = [0x38, 0x38, 0x3e];
const NAME_LOCKED: paint::Rgb = [0xdc, 0xdc, 0xe0];

/// The scale of a picture for an output `h` high: 1 at 1080 rows.
fn scale(h: u32) -> f32 {
    (h as f32 / 1080.0).max(0.6)
}

/// The mask of a rectangle with corners rounded by `r`, `w` x `h`.
fn rounded_mask(w: u32, h: u32, r: f32) -> Vec<bool> {
    let (fw, fh) = (w as f32, h as f32);
    (0..h)
        .flat_map(|y| {
            (0..w).map(move |x| {
                paint::rounded_distance(0.0, 0.0, fw, fh, r, x as f32 + 0.5, y as f32 + 0.5) <= 0.0
            })
        })
        .collect()
}

// ------------------------------------------------------------ the notice

/// What a notice is for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Notice {
    One(u32),
    Many(usize),
    /// One in progress passed a quarter: its id and percentage.
    Progress(u32, u8),
}

/// What a notice shows, gathered when it is made.
#[derive(Clone)]
struct NoticeData {
    notice: Notice,
    config: Config,
    done: usize,
    entry: Option<Entry>,
    /// The achievement's picture, from the icons' folder.
    icon: Option<Arc<paint::Icon>>,
    /// The last one: every achievement is unlocked now.
    platinum: bool,
}

impl NoticeData {
    fn kind(&self) -> Kind {
        match self.notice {
            Notice::One(_) => Kind::of(self.entry.as_ref(), self.platinum, self.config.rare_below),
            Notice::Many(_) => Kind::Common,
            Notice::Progress(..) => Kind::Progress,
        }
    }
}

/// The platinum notice's colour.
const PLATINUM: paint::Rgb = [0xc6, 0xd8, 0xee];

/// The notice, as a console's: a dark card with the achievement's picture
/// (or a trophy), a caption with the count, the achievement's name, and
/// its points beside a bar of how many are unlocked.
/// How round the notice's corners are, at 1080 rows.
const NOTICE_RADIUS: f32 = 24.0;

fn paint_notice(n: &NoticeData, _w: u32, h: u32) -> Option<larp_gpu::overlay::Image> {
    let k = scale(h);
    let w = words(n.config.lang);
    let height = (100.0 * k).round();
    let pad = 12.0 * k;
    let tile = height - 2.0 * pad;
    let radius = NOTICE_RADIUS * k;
    let caption_f = paint::font(16.0 * k, 400);
    let name_f = paint::font(23.0 * k, 600);
    let small_f = paint::font(15.0 * k, 600);
    let accent = if n.platinum {
        PLATINUM
    } else {
        n.config.accent
    };
    let (caption, name, points) = match &n.notice {
        Notice::One(id) => {
            let entry = n.entry.clone().unwrap_or_default();
            let name = if entry.name.is_empty() {
                format!("#{id}")
            } else {
                entry.name
            };
            (w.unlocked.to_owned(), name, entry.points)
        }
        Notice::Many(count) => (
            credited(n.config.lang, *count),
            format!("{}: {}", opener(&n.config), w.see_all),
            None,
        ),
        Notice::Progress(id, pct) => {
            let entry = n.entry.clone().unwrap_or_default();
            let name = if entry.name.is_empty() {
                format!("#{id}")
            } else {
                entry.name
            };
            (
                format!("{}: {}", w.in_progress, progress_text(*pct, entry.goal)),
                name,
                None,
            )
        }
    };
    let caption = if n.platinum {
        w.platinum.to_owned()
    } else {
        caption
    };
    let count = count_text(n.done, n.config.total);
    let points_text = points.map(|p| format!("{p} {}", w.points));
    // Measured on a scratch canvas: the card is as wide as its text.
    let text_x = pad + tile + 16.0 * k;
    let width = {
        let mut m = paint::Canvas::new(8, 8)?;
        let head = 24.0 * k + m.width(&caption, caption_f) + 30.0 * k + m.width(&count, small_f);
        let body = m.width(&name, name_f);
        (text_x + head.max(body) + 22.0 * k)
            .clamp(460.0 * k, 820.0 * k)
            .round()
    };
    let (cw, ch) = (width as u32, height as u32);
    let mut c = paint::Canvas::new(cw, ch)?;
    c.fill(PILL_EDGE);
    c.rounded(
        1.5 * k,
        1.5 * k,
        width - 1.5 * k,
        height - 1.5 * k,
        radius - 1.5 * k,
        PILL,
    );
    match &n.icon {
        Some(icon) => c.icon(pad, pad, tile, 14.0 * k, icon, false),
        None => {
            c.rounded(pad, pad, pad + tile, pad + tile, 14.0 * k, BADGE);
            c.trophy(
                pad + tile / 2.0,
                pad + tile / 2.0,
                tile * 0.6,
                accent,
                BADGE,
            );
        }
    }
    let right = width - 20.0 * k;
    // The caption, after a small trophy in the accent colour.
    c.trophy(text_x + 9.0 * k, pad + 11.0 * k, 19.0 * k, accent, PILL);
    c.text(text_x + 24.0 * k, pad, &caption, caption_f, MUTED);
    c.text_right(right, pad + 1.0 * k, &count, small_f, MUTED);
    let name = c.fitted(&name, name_f, right - text_x);
    c.text(text_x, pad + 22.0 * k, &name, name_f, WHITE);
    // The points, then how many are unlocked as a bar.
    let line_y = pad + tile - 10.0 * k;
    let mut x = text_x;
    if let Some(t) = &points_text {
        c.disc(x + 8.0 * k, line_y, 8.0 * k, accent);
        c.star(x + 8.0 * k, line_y, 5.0 * k, PILL);
        x += 22.0 * k;
        c.text(x, line_y - 10.0 * k, t, small_f, WHITE);
        x += c.width(t, small_f) + 16.0 * k;
    }
    if n.config.total > 0 && right - x > 60.0 * k {
        let t = 5.0 * k;
        c.rounded(x, line_y - t / 2.0, right, line_y + t / 2.0, t / 2.0, TRACK);
        let part = n.done.min(n.config.total as usize) as f32 / n.config.total as f32;
        let fill = ((right - x) * part).max(t);
        c.rounded(
            x,
            line_y - t / 2.0,
            x + fill,
            line_y + t / 2.0,
            t / 2.0,
            accent,
        );
    }
    Some(larp_gpu::overlay::Image {
        width: cw,
        height: ch,
        pixels: c.finish(),
        mask: Some(rounded_mask(cw, ch, radius)),
    })
}

/// What a notice is for, which picks its colours, caption and sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Common,
    Secret,
    Rare,
    Silver,
    Gold,
    Platinum,
    /// Not an unlock: one in progress passed a quarter (quiet, short).
    Progress,
}

impl Kind {
    /// The kind of an unlock of `entry`: platinum (the set's last, or so
    /// graded), gold, rare (by its share), silver, secret, else common.
    fn of(entry: Option<&Entry>, platinum: bool, rare_below: u16) -> Kind {
        let e = entry.cloned().unwrap_or_default();
        if platinum || e.grade == Some(Grade::Platinum) {
            Kind::Platinum
        } else if e.grade == Some(Grade::Gold) {
            Kind::Gold
        } else if e.is_rare(rare_below) {
            Kind::Rare
        } else if e.grade == Some(Grade::Silver) {
            Kind::Silver
        } else if e.secret {
            Kind::Secret
        } else {
            Kind::Common
        }
    }

    /// The bar's colours, top and bottom.
    fn bar(self) -> (paint::Rgb, paint::Rgb) {
        match self {
            Kind::Common => ([0x22, 0x84, 0x30], [0x10, 0x4e, 0x1a]),
            Kind::Secret => ([0x62, 0x44, 0x96], [0x35, 0x22, 0x5c]),
            Kind::Rare => ([0x13, 0x78, 0x96], [0x08, 0x44, 0x58]),
            Kind::Silver => ([0x5e, 0x6b, 0x7c], [0x34, 0x3c, 0x48]),
            Kind::Gold => ([0xa4, 0x74, 0x14], [0x5a, 0x3c, 0x06]),
            Kind::Platinum => ([0x1c, 0x74, 0x52], [0x0b, 0x3e, 0x2a]),
            Kind::Progress => ([0x33, 0x4a, 0x40], [0x1c, 0x2a, 0x24]),
        }
    }

    /// The sound's kind: 0 the chime, 1 the rare one, 2 the platinum one.
    fn sound(self) -> usize {
        match self {
            Kind::Platinum => 2,
            Kind::Rare | Kind::Gold => 1,
            _ => 0,
        }
    }

    /// How much longer than the set time its notice stays.
    fn longer(self) -> u32 {
        match self {
            Kind::Platinum => 2,
            Kind::Rare | Kind::Gold => 1,
            _ => 0,
        }
    }

    fn caption(self, w: &Words) -> &'static str {
        match self {
            Kind::Common => w.kind_common,
            Kind::Secret => w.kind_secret,
            Kind::Rare => w.kind_rare,
            Kind::Silver => w.kind_silver,
            Kind::Gold => w.kind_gold,
            Kind::Platinum => w.kind_platinum,
            Kind::Progress => w.in_progress,
        }
    }
}

/// A grade's metal, light and dark, for a badge's rim.
fn metal(grade: Grade) -> (paint::Rgb, paint::Rgb) {
    match grade {
        Grade::Bronze => ([0xf0, 0xbc, 0x90], [0x8c, 0x52, 0x2a]),
        Grade::Silver => ([0xf4, 0xf6, 0xfa], [0x86, 0x90, 0xa0]),
        Grade::Gold => ([0xff, 0xe6, 0x96], [0xae, 0x78, 0x12]),
        Grade::Platinum => ([0xfa, 0xfc, 0xff], [0x9c, 0xb6, 0xcc]),
    }
}

/// A share of players as text, to a hundredth: `43%`, `3.5%`, `0.61%`.
fn share_text(hundredths: u16) -> String {
    let whole = hundredths / 100;
    match hundredths % 100 {
        0 => format!("{whole}%"),
        part if part % 10 == 0 => format!("{whole}.{}%", part / 10),
        part => format!("{whole}.{part:02}%"),
    }
}

/// A round badge of radius `r` at `(cx, cy)`: a metal rim for `grade`, an
/// inside shaded from `inside`, and the achievement's picture, or an
/// emblem for its kind (a trophy, a gem when rare, a star in a wreath for
/// the platinum).
#[allow(clippy::too_many_arguments)]
fn paint_badge(
    c: &mut paint::Canvas,
    cx: f32,
    cy: f32,
    r: f32,
    kind: Kind,
    grade: Grade,
    inside: (paint::Rgb, paint::Rgb),
    icon: Option<&paint::Icon>,
) {
    let (light, dark) = metal(grade);
    c.disc_shaded(cx, cy, r, light, dark);
    let rim = (r * 0.11).max(2.0);
    let ri = r - rim;
    let (top, bottom) = inside;
    c.disc_shaded(
        cx,
        cy,
        ri,
        paint::mix(top, [0, 0, 0], 0.25),
        paint::mix(bottom, [0, 0, 0], 0.45),
    );
    if let Some(icon) = icon {
        c.icon(cx - ri, cy - ri, 2.0 * ri, ri, icon, false);
        return;
    }
    match kind {
        Kind::Platinum => {
            c.laurel(cx, cy, ri * 0.74, [0x7c, 0xd0, 0x7c]);
            c.compass(
                cx,
                cy - ri * 0.08,
                ri * 0.56,
                light,
                paint::mix(dark, top, 0.4),
            );
        }
        Kind::Rare => {
            c.diamond(cx, cy, ri * 0.5, [0x8c, 0xea, 0xff], [0xe6, 0xfb, 0xff]);
        }
        _ => {
            let under = paint::mix(top, [0, 0, 0], 0.35);
            c.trophy(cx, cy, ri * 1.0, light, under);
        }
    }
}

/// The badge notice: a bar coloured by the kind, a round badge over its
/// left end, the caption, the name and a line of figures (points, the
/// count, the share of players); and where its bar's edge is, for the
/// light to run along.
/// A badge notice as painted, and where its parts are.
struct BadgeArt {
    image: larp_gpu::overlay::Image,
    /// Where the bar's edge is, for the light to run along.
    edge: Vec<(usize, f32, f32)>,
    /// The badge's middle and radius.
    cx: f32,
    cy: f32,
    r: f32,
    /// The bar, and how round its ends are.
    bar: (f32, f32, f32, f32),
    bar_r: f32,
}

/// `text`: 0 no words (the bar alone), 1 the caption, the name and the
/// figures, 2 the description and the share of players.
fn paint_badge_notice(n: &NoticeData, h: u32, text: u8) -> Option<BadgeArt> {
    let k = scale(h);
    let w = words(n.config.lang);
    let entry = n.entry.clone().unwrap_or_default();
    let kind = n.kind();
    let grade = if kind == Kind::Platinum {
        Grade::Platinum
    } else {
        entry.grade.unwrap_or(match kind {
            Kind::Gold => Grade::Gold,
            Kind::Silver => Grade::Silver,
            _ => Grade::Bronze,
        })
    };
    let (caption, name) = match &n.notice {
        Notice::One(id) => (
            kind.caption(w).to_owned(),
            if entry.name.is_empty() {
                format!("#{id}")
            } else {
                entry.name.clone()
            },
        ),
        Notice::Many(count) => (
            credited(n.config.lang, *count),
            format!("{}: {}", opener(&n.config), w.see_all),
        ),
        Notice::Progress(id, pct) => (
            format!("{}: {}", w.in_progress, progress_text(*pct, entry.goal)),
            if entry.name.is_empty() {
                format!("#{id}")
            } else {
                entry.name.clone()
            },
        ),
    };
    let caption_f = paint::font(19.0 * k, 400);
    let name_f = paint::font(27.0 * k, 700);
    let meta_f = paint::font(15.0 * k, 600);
    // The figures under the name.
    let mut meta: Vec<String> = Vec::new();
    if let (Notice::One(_), Some(p)) = (&n.notice, entry.points) {
        meta.push(format!("{p}"));
    }
    meta.push(count_text(n.done, n.config.total));
    let share = match n.notice {
        Notice::One(_) if n.config.rarity => entry
            .rarity
            .map(|r| format!("{} {}", share_text(r), w.of_players)),
        _ => None,
    };
    let height = (112.0 * k).round();
    let r = 54.0 * k;
    let (cx, cy) = (r + 2.0 * k, height / 2.0);
    let (bar_y0, bar_y1) = (cy - 42.0 * k, cy + 42.0 * k);
    let bar_r = (bar_y1 - bar_y0) / 2.0;
    let text_x = cx + r + 20.0 * k;
    let coin = 9.0 * k;
    let width = {
        let mut m = paint::Canvas::new(8, 8)?;
        let mut meta_w = 0.0;
        for t in &meta {
            meta_w += m.width(t, meta_f) + 2.0 * coin + 18.0 * k;
        }
        if let Some(sh) = &share {
            meta_w += m.width(sh, meta_f) + 24.0 * k;
        }
        // The second page's description too: both pages share the bar.
        let detail_w = match n.notice {
            Notice::One(_) => m.width(&entry.detail, paint::font(21.0 * k, 600)),
            _ => 0.0,
        };
        let body = m
            .width(&caption, caption_f)
            .max(m.width(&name, name_f))
            .max(meta_w)
            .max(detail_w);
        (text_x + body + bar_r + 8.0 * k)
            .clamp(560.0 * k, 960.0 * k)
            .round()
    };
    let (cw, ch) = (width as u32, height as u32);
    let mut c = paint::Canvas::new(cw, ch)?;
    // Under the mask's cut only: the page behind shows elsewhere.
    c.fill([0, 0, 0]);
    let (top, bottom) = kind.bar();
    let bar = (cx, bar_y0, width - 1.0, bar_y1);
    c.rounded_shaded(bar, bar_r, top, bottom);
    // A sheen across the bar, and a soft light from the badge.
    let (bx0, by0, bx1, by1) = bar;
    c.shape_alpha(bar, [255, 255, 255], 0.07, |x, y| {
        let band = ((x - 0.45 * (y - by0)) - (text_x + 170.0 * k)).abs() - 70.0 * k;
        paint::rounded_distance(bx0, by0, bx1, by1, bar_r, x, y).max(band)
    });
    c.shape_alpha(
        (bx0, by0, cx + 3.0 * r, by1),
        paint::mix(top, [255, 255, 255], 0.5),
        0.18,
        |x, y| {
            let d = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt() - 2.2 * r;
            paint::rounded_distance(bx0, by0, bx1, by1, bar_r, x, y).max(d)
        },
    );
    paint_badge(
        &mut c,
        cx,
        cy,
        r,
        kind,
        grade,
        (top, bottom),
        n.icon.as_deref(),
    );
    let dim = [0xd8, 0xe4, 0xdc];
    let meta_y = bar_y1 - 25.0 * k;
    if text == 2 {
        // The second page: what it is for, and how many have it.
        let detail_f = paint::font(21.0 * k, 600);
        let room = width - bar_r - 6.0 * k - text_x;
        let detail = c.fitted(&entry.detail, detail_f, room);
        c.text(text_x, bar_y0 + 14.0 * k, &detail, detail_f, WHITE);
        let mut x = text_x;
        let line = share
            .clone()
            .unwrap_or_else(|| count_text(n.done, n.config.total));
        if share.is_some() && entry.is_rare(n.config.rare_below) {
            c.diamond(
                x + 8.0 * k,
                meta_y + 10.0 * k,
                8.0 * k,
                [0x9c, 0xee, 0xff],
                top,
            );
            x += 22.0 * k;
        }
        let line = c.fitted(&line, meta_f, width - bar_r - x);
        c.text(x, meta_y - 4.0 * k, &line, meta_f, dim);
    }
    // The words.
    if text == 1 {
        c.text(
            text_x,
            bar_y0 + 7.0 * k,
            &caption,
            caption_f,
            [0xe4, 0xf0, 0xe8],
        );
        let room = width - bar_r - 6.0 * k - text_x;
        let name = c.fitted(&name, name_f, room);
        c.text(text_x, bar_y0 + 28.0 * k, &name, name_f, WHITE);
        let mut x = text_x;
        for (i, t) in meta.iter().enumerate() {
            if i == 0 && matches!(n.notice, Notice::One(_)) && entry.points.is_some() {
                // The points, after a coin.
                c.disc(x + coin, meta_y + 10.0 * k, coin, WHITE);
                let g = paint::font(12.0 * k, 800);
                let gw = c.width("G", g);
                c.text(x + coin - gw / 2.0, meta_y + 2.5 * k, "G", g, bottom);
                x += 2.0 * coin + 5.0 * k;
            } else {
                // The count, after a small trophy.
                c.trophy(x + coin, meta_y + 10.0 * k, 2.0 * coin, dim, top);
                x += 2.0 * coin + 5.0 * k;
            }
            c.text(x, meta_y, t, meta_f, dim);
            x += c.width(t, meta_f) + 18.0 * k;
        }
        if let Some(sh) = &share {
            if entry.is_rare(n.config.rare_below) {
                c.diamond(
                    x + 8.0 * k,
                    meta_y + 10.0 * k,
                    8.0 * k,
                    [0x9c, 0xee, 0xff],
                    top,
                );
                x += 22.0 * k;
            }
            let sh = c.fitted(sh, meta_f, width - bar_r - x);
            c.text(x, meta_y, &sh, meta_f, dim);
        }
    }
    // What shows: the bar and the badge.
    let mask: Vec<bool> = (0..ch)
        .flat_map(|y| (0..cw).map(move |x| (x as f32 + 0.5, y as f32 + 0.5)))
        .map(|(x, y)| {
            paint::rounded_distance(bx0, by0, bx1, by1, bar_r, x, y) < 0.5
                || ((x - cx).powi(2) + (y - cy).powi(2)).sqrt() < r + 0.5
        })
        .collect();
    let (ox, oy) = (bx0.floor() as u32, by0.floor() as u32);
    let (ew, eh) = ((bx1 - bx0).floor() as u32, (by1 - by0).floor() as u32);
    let edge = edge_pixels(ew, eh, bar_r, 6.0 * k)
        .into_iter()
        .filter_map(|(i, along, near)| {
            let (x, y) = (i as u32 % ew + ox, i as u32 / ew + oy);
            // Not over the badge.
            let over = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt() < r;
            (x < cw && y < ch && !over).then_some(((y * cw + x) as usize, along, near))
        })
        .collect();
    Some(BadgeArt {
        image: larp_gpu::overlay::Image {
            width: cw,
            height: ch,
            pixels: c.finish(),
            mask: Some(mask),
        },
        edge,
        cx,
        cy,
        r,
        bar,
        bar_r,
    })
}

// ------------------------------------------------------------ the badge's motion

/// How the badge notice moves, by kind: how long the badge takes to form
/// (its sound swells over it, then strikes as the bar opens), and whether
/// it turns as it forms.
fn intro_of(kind: Kind) -> (f32, bool) {
    match kind {
        Kind::Platinum => (1.3, true),
        Kind::Gold => (0.9, true),
        Kind::Rare => (0.75, true),
        _ => (0.45, false),
    }
}

/// Where the badge notice is at one moment.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Frame {
    /// The dot it grows from, as a part of the badge's radius (0: none).
    dot: f32,
    /// The badge's size (0: none) and how far it has faded in over the dot.
    badge: f32,
    badge_shown: f32,
    /// How far it is turned, in radians.
    spin: f32,
    /// How far the bar is open (0 to 1), how much of the words show, and
    /// how far the second page has come in over the first.
    open: f32,
    words: f32,
    page: f32,
    /// The flash as the badge lands (1 at once, then fading).
    flash: f32,
    /// The light along the bar and the glints (once all is open).
    lit: bool,
}

fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

fn ease_in(t: f32) -> f32 {
    t.clamp(0.0, 1.0).powi(3)
}

/// Out past the end and back, as a thing set down with a bounce.
fn ease_back(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0) - 1.0;
    let s = 1.70158;
    1.0 + t * t * ((s + 1.0) * t + s)
}

/// How long the notice shows, all told.
fn badge_total(intro: f32, hold: f32) -> f32 {
    intro + 0.6 + hold + 1.15
}

/// The notice `t` seconds in, `intro` its badge's time (with `spin`),
/// `hold` how long it stays open, `two` whether it has a second page.
fn frame_at(t: f32, intro: f32, spin: bool, hold: f32, two: bool) -> Frame {
    let mut f = Frame::default();
    let grow = 0.45 * intro;
    // In: the dot, then the badge over it.
    f.dot = 0.55 * ease_out(t / grow);
    if t >= grow {
        let u = (t - grow) / (intro - grow);
        f.badge = 0.55 + 0.45 * ease_back(u);
        f.badge_shown = (u * 3.0).clamp(0.0, 1.0);
        if spin {
            f.spin = -2.4 * (1.0 - ease_out(u));
        }
    }
    if t >= intro {
        f.flash = (-(t - intro) * 5.0).exp();
    }
    f.open = ease_out((t - intro) / 0.5);
    f.words = ((t - intro - 0.3) / 0.3).clamp(0.0, 1.0);
    let open_at = intro + 0.6;
    if two {
        f.page = ((t - open_at - hold * 0.55) / 0.35).clamp(0.0, 1.0);
    }
    // Out: the words, the bar, then the badge back into the dot.
    let end = open_at + hold;
    if t >= end {
        f.words = 1.0 - ((t - end) / 0.25).clamp(0.0, 1.0);
        f.open = 1.0 - ease_in((t - end - 0.2) / 0.4);
        let u = ((t - end - 0.6) / 0.3).clamp(0.0, 1.0);
        f.badge *= 1.0 - u;
        f.badge_shown *= 1.0 - u;
        f.dot = 0.55 * (1.0 - ((t - end - 0.8) / 0.35).clamp(0.0, 1.0));
        f.flash = 0.0;
    }
    f.lit = f.open >= 1.0 && f.words > 0.0;
    f
}

/// A pixel of `image` at `(x, y)` (a fraction of a pixel too), clamped to
/// its edge.
fn sample(image: &larp_gpu::overlay::Image, x: f32, y: f32) -> [f32; 3] {
    let (w, h) = (image.width as i32, image.height as i32);
    let (x, y) = (x - 0.5, y - 0.5);
    let (x0, y0) = (x.floor(), y.floor());
    let (tx, ty) = (x - x0, y - y0);
    let at = |x: i32, y: i32| image.pixels[(y.clamp(0, h - 1) * w + x.clamp(0, w - 1)) as usize];
    let (x0, y0) = (x0 as i32, y0 as i32);
    let mut out = [0f32; 3];
    for (p, wgt) in [
        (at(x0, y0), (1.0 - tx) * (1.0 - ty)),
        (at(x0 + 1, y0), tx * (1.0 - ty)),
        (at(x0, y0 + 1), (1.0 - tx) * ty),
        (at(x0 + 1, y0 + 1), tx * ty),
    ] {
        for c in 0..3 {
            out[c] += f32::from(p[c]) * wgt;
        }
    }
    out
}

/// The badge notice at frame `f`: the pages `a` (the first) and `b` (the
/// second, if any) over `bare` (the bar without words), the light at
/// `phase` with `heads` lights, glints by `clock` (seconds), all kept in
/// the middle of the picture as the bar opens.
#[allow(clippy::too_many_arguments)]
fn compose(
    a: &BadgeArt,
    b: Option<&BadgeArt>,
    bare: &BadgeArt,
    f: &Frame,
    dot: paint::Rgb,
    phase: f32,
    heads: u32,
    clock: f32,
    k: f32,
) -> larp_gpu::overlay::Image {
    let (w, h) = (a.image.width, a.image.height);
    let (cx, cy, r) = (a.cx, a.cy, a.r);
    let (bx0, by0, bx1, by1) = a.bar;
    let right = cx + 0.5 * r + (bx1 - cx - 0.5 * r) * f.open;
    let radius = a.bar_r.min((right - bx0) / 2.0).max(0.0);
    let round = f.badge.max(f.dot);
    let left_shown = cx - r * round;
    let right_shown = if f.open > 0.0 { right } else { cx + r * round };
    let shift = ((w as f32 - (left_shown + right_shown)) / 2.0)
        .round()
        .max(0.0);
    let (sin, cos) = f.spin.sin_cos();
    let mut pixels = vec![[0u8; 3]; (w * h) as usize];
    let mut mask = vec![false; (w * h) as usize];
    let page = |x: usize| -> [f32; 3] {
        let base = bare.image.pixels[x];
        let one = a.image.pixels[x];
        let two = b.map_or(one, |b| b.image.pixels[x]);
        let mut out = [0f32; 3];
        for c in 0..3 {
            let words = f32::from(one[c]) + (f32::from(two[c]) - f32::from(one[c])) * f.page;
            out[c] = f32::from(base[c]) + (words - f32::from(base[c])) * f.words;
        }
        out
    };
    for y in 0..h {
        for x in 0..w {
            let (px, py) = (x as f32 + 0.5 - shift, y as f32 + 0.5);
            let d = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
            let rgb: Option<[f32; 3]> = if f.badge > 0.0 && d < r * f.badge {
                let (dx, dy) = ((px - cx) / f.badge, (py - cy) / f.badge);
                let (ux, uy) = (dx * cos + dy * sin, -dx * sin + dy * cos);
                let mut c = sample(&a.image, cx + ux, cy + uy);
                for (n, v) in c.iter_mut().enumerate() {
                    let under = f32::from(dot[n]);
                    *v = under + (*v - under) * f.badge_shown;
                    *v += (255.0 - *v) * f.flash * 0.55;
                }
                Some(c)
            } else if f.dot > 0.0 && d < r * f.dot {
                let light = 0.3 * (1.0 - d / (r * f.dot));
                Some(dot.map(|v| f32::from(v) + (255.0 - f32::from(v)) * light))
            } else if f.open > 0.0
                && px >= 0.0
                && paint::rounded_distance(bx0, by0, right, by1, radius, px, py) < 0.0
            {
                Some(page((y * w) as usize + px as usize))
            } else {
                None
            };
            if let Some(c) = rgb {
                let i = (y * w + x) as usize;
                pixels[i] = c.map(|v| v.round().clamp(0.0, 255.0) as u8);
                mask[i] = true;
            }
        }
    }
    if f.lit && shift == 0.0 {
        with_light(&mut pixels, &a.edge, phase, heads);
        // Glints: a few small stars that come and go along the bar's edges.
        for n in 0..3u32 {
            let slot = (clock * 1.4 + n as f32 * 0.37).floor() as u32;
            let life = (clock * 1.4 + n as f32 * 0.37).fract();
            let mut seed = slot.wrapping_mul(2_654_435_761).wrapping_add(n * 97);
            let mut next = || {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                (seed % 10_000) as f32 / 10_000.0
            };
            let gx = cx + r + 20.0 * k + next() * (bx1 - a.bar_r - cx - r - 20.0 * k);
            let gy = if next() < 0.5 {
                by0 + 2.0 * k
            } else {
                by1 - 2.0 * k
            };
            let size = 7.0 * k * (std::f32::consts::PI * life).sin();
            let (x0, x1) = ((gx - size).max(0.0) as u32, ((gx + size) as u32).min(w - 1));
            let (y0, y1) = ((gy - size).max(0.0) as u32, ((gy + size) as u32).min(h - 1));
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let i = (y * w + x) as usize;
                    if !mask[i] {
                        continue;
                    }
                    let (dx, dy) = ((x as f32 + 0.5 - gx).abs(), (y as f32 + 0.5 - gy).abs());
                    // A cross that thins to its tips, and a round middle.
                    let arm = (1.0 - (dx.min(dy) / (1.2 * k)).min(1.0))
                        * (1.0 - dx.max(dy) / size.max(0.1)).max(0.0);
                    let core = (1.0 - (dx * dx + dy * dy).sqrt() / (size * 0.35).max(0.1)).max(0.0);
                    let a = arm.max(core).min(1.0);
                    for c in pixels[i].iter_mut() {
                        *c = (f32::from(*c) + (255.0 - f32::from(*c)) * a).round() as u8;
                    }
                }
            }
        }
    }
    larp_gpu::overlay::Image {
        width: w,
        height: h,
        pixels,
        mask: Some(mask),
    }
}

/// Shows a badge notice: the dot, the badge forming (and turning, for the
/// rarer kinds) as its sound swells, the bar opening as it strikes, the
/// words, a second page with the description, and all of it back into
/// the dot.
fn badge_notice(data: NoticeData, sound: bool, kind: Kind) {
    if sound && data.config.sound && kind != Kind::Progress {
        play_badge_sound(kind);
    }
    let (intro, spin) = intro_of(kind);
    let hold = if kind == Kind::Progress {
        3.0
    } else {
        (data.config.seconds + kind.longer()) as f32
    };
    let two = matches!(data.notice, Notice::One(_))
        && data.entry.as_ref().is_some_and(|e| !e.detail.is_empty());
    let heads = if kind == Kind::Platinum { 2 } else { 1 };
    let dot = paint::mix(kind.bar().0, [255, 255, 255], 0.1);
    let total = badge_total(intro, hold);
    type Arts = (u32, BadgeArt, Option<BadgeArt>, BadgeArt);
    let arts: Arc<Mutex<Option<Arts>>> = Arc::new(Mutex::new(None));
    let clock = Arc::new(AtomicU64::new(0));
    let painter: larp_gpu::overlay::Painter = {
        let clock = clock.clone();
        std::sync::Arc::new(move |_w, h| {
            let mut arts = arts.lock().unwrap_or_else(PoisonError::into_inner);
            if arts.as_ref().is_none_or(|(at, ..)| *at != h) {
                let a = paint_badge_notice(&data, h, 1)?;
                let b = if two {
                    paint_badge_notice(&data, h, 2)
                } else {
                    None
                };
                let bare = paint_badge_notice(&data, h, 0)?;
                *arts = Some((h, a, b, bare));
            }
            let (_, a, b, bare) = arts.as_ref()?;
            let t = f32::from_bits(clock.load(Ordering::Relaxed) as u32);
            let f = frame_at(t, intro, spin, hold, two);
            Some(compose(
                a,
                b.as_ref(),
                bare,
                &f,
                dot,
                (t / 1.8).rem_euclid(1.0),
                heads,
                t,
                scale(h),
            ))
        })
    };
    larp_gpu::overlay::slide_toast(0);
    let start = std::time::Instant::now();
    loop {
        let t = start.elapsed().as_secs_f32();
        if t >= total {
            break;
        }
        clock.store(u64::from(t.to_bits()), Ordering::Relaxed);
        larp_gpu::overlay::show_toast_painted(painter.clone());
        // Smoothly while it moves, less often while it holds.
        let still = t > intro + 0.7 && t < intro + 0.6 + hold - 0.1;
        std::thread::sleep(Duration::from_millis(if still { 33 } else { 16 }));
    }
    larp_gpu::overlay::hide_toast();
    larp_gpu::overlay::slide_toast(0);
}

/// The notice in its style, with where its light runs.
fn paint_any_notice(
    n: &NoticeData,
    w: u32,
    h: u32,
) -> Option<(larp_gpu::overlay::Image, Vec<(usize, f32, f32)>)> {
    match n.config.style {
        NoticeStyle::Badge => paint_badge_notice(n, h, 1).map(|a| (a.image, a.edge)),
        NoticeStyle::Card => {
            let image = paint_notice(n, w, h)?;
            let k = scale(h);
            let edge = edge_pixels(image.width, image.height, NOTICE_RADIUS * k, 7.0 * k);
            Some((image, edge))
        }
    }
}

/// The pixels near a card's edge (corners rounded by `r`), for a light to
/// run along: each one's index, its place along the edge (0 to 1,
/// clockwise from the top left corner's end) and how near the edge it is
/// (1 at it, 0 `glow` in).
fn edge_pixels(w: u32, h: u32, r: f32, glow: f32) -> Vec<(usize, f32, f32)> {
    use std::f32::consts::{FRAC_PI_2, PI};
    let (fw, fh) = (w as f32, h as f32);
    let (a, b, q) = (fw - 2.0 * r, fh - 2.0 * r, FRAC_PI_2 * r);
    let around = 2.0 * a + 2.0 * b + 4.0 * q;
    let mut out = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let inside = -paint::rounded_distance(0.0, 0.0, fw, fh, r, px, py);
            if !(0.0..glow).contains(&inside) {
                continue;
            }
            let along = if px < r || px > fw - r {
                if py < r || py > fh - r {
                    // A corner: by its angle.
                    let (cx, cy) = (px.clamp(r, fw - r), py.clamp(r, fh - r));
                    let t = (py - cy).atan2(px - cx);
                    match (px > cx, py > cy) {
                        (true, false) => a + (t + FRAC_PI_2) * r,
                        (true, true) => a + q + b + t * r,
                        (false, true) => 2.0 * a + 2.0 * q + b + (t - FRAC_PI_2) * r,
                        (false, false) => 2.0 * a + 3.0 * q + 2.0 * b + (t + PI) * r,
                    }
                } else if px > fw - r {
                    a + q + (py - r)
                } else {
                    2.0 * a + 3.0 * q + b + (fh - r - py)
                }
            } else {
                // The long edges (or, in the middle, the nearest of them).
                let edges = [(py, 0), (fh - py, 1), (px, 2), (fw - px, 3)];
                match edges
                    .iter()
                    .min_by(|x, y| x.0.total_cmp(&y.0))
                    .map_or(0, |e| e.1)
                {
                    0 => px - r,
                    1 => a + 2.0 * q + b + (fw - r - px),
                    2 => 2.0 * a + 3.0 * q + b + (fh - r - py),
                    _ => a + q + (py - r),
                }
            };
            out.push((
                (y * w + x) as usize,
                (along / around).rem_euclid(1.0),
                1.0 - inside / glow,
            ));
        }
    }
    out
}

/// `pixels` with lights running along the edge (as an LED strip): `heads`
/// of them, evenly spaced, the first at `phase` (0 to 1), each with a
/// fading tail behind it.
fn with_light(pixels: &mut [paint::Rgb], edge: &[(usize, f32, f32)], phase: f32, heads: u32) {
    const TAIL: f32 = 0.3;
    for &(i, along, near) in edge {
        let mut light = 0f32;
        for n in 0..heads {
            let head = phase + n as f32 / heads as f32;
            let behind = (head - along).rem_euclid(1.0);
            if behind < TAIL {
                light = light.max((1.0 - behind / TAIL).powi(2));
            }
        }
        let a = light * near.powf(1.6) * 0.95;
        if a > 0.0 {
            let p = &mut pixels[i];
            for c in p.iter_mut() {
                *c = (f32::from(*c) + (255.0 - f32::from(*c)) * a).round() as u8;
            }
        }
    }
}

// ------------------------------------------------------------ the page

/// The page's parts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Unlocked,
    Locked,
    Hidden,
}

/// How the hidden achievements show: folded into one card, or listed under
/// it, each masked until it is revealed on its own (its spoiler).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Hidden {
    Folded,
    /// Listed, with the ids of those revealed.
    Listed(BTreeSet<u32>),
}

/// What choosing a card does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    /// The folded card lists the hidden ones, masked.
    Expand,
    /// The card over the listed ones folds them again.
    Collapse,
    /// A masked one shows its name and description.
    Reveal(u32),
    /// A revealed one is masked again.
    Conceal(u32),
}

/// One line of the page.
#[derive(Debug, Clone, PartialEq)]
enum Item {
    /// A part's heading, with how many are in it.
    Heading(Section, usize),
    /// An achievement: its id, progress and the user's entry.
    One {
        id: u32,
        got: Got,
        entry: Option<Entry>,
    },
    /// The hidden ones' card: how many, and whether they are listed under it.
    Fold(usize, bool),
    /// A hidden one, masked (its progress kept for its bar).
    Masked { id: u32, got: Got },
    /// Those not named and not started.
    Unnamed(usize),
    /// Nothing unlocked yet.
    Nothing,
    /// Nothing matches the search.
    NoMatch,
}

/// The gap under a card, at 1080 rows.
const GAP: f32 = 6.0;

impl Item {
    /// How tall its line is at 1080 rows, the gap under it included.
    fn height(&self) -> f32 {
        match self {
            Item::Heading(..) => 46.0,
            Item::One { .. } => 124.0,
            _ => 90.0,
        }
    }

    fn selectable(&self) -> bool {
        !matches!(self, Item::Heading(..))
    }

    /// What choosing it does.
    fn action(&self) -> Option<Action> {
        match self {
            Item::Fold(_, false) => Some(Action::Expand),
            Item::Fold(_, true) => Some(Action::Collapse),
            Item::Masked { id, .. } => Some(Action::Reveal(*id)),
            Item::One { id, entry, got }
                if !got.unlocked() && entry.as_ref().is_some_and(|e| e.secret) =>
            {
                Some(Action::Conceal(*id))
            }
            _ => None,
        }
    }
}

/// How the page orders each part: 0 by date and progress, 1 the rarest
/// first, 2 the most held first (`sort`; F3, the right stick or a click
/// go round them).
static SORT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// The next way to sort, round the three.
fn next_sort() {
    let _ = SORT.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |s| Some((s + 1) % 3));
}

/// The key `id` sorts by, by rarity (those of no known share last either
/// way), or `None` when the page is by date.
fn rarity_key(id: u32, names: &BTreeMap<u32, Entry>, sort: u8) -> Option<(u32, u32)> {
    let share = names.get(&id).and_then(|e| e.rarity);
    match sort {
        1 => Some((u32::from(share.unwrap_or(u16::MAX)), id)),
        2 => Some((share.map_or(u32::MAX, |s| 10_000 - u32::from(s)), id)),
        _ => None,
    }
}

/// `list` by rarity when the page is so sorted.
fn by_rarity(list: &mut [(u32, Got)], names: &BTreeMap<u32, Entry>) {
    by_rarity_as(list, names, SORT.load(Ordering::Relaxed));
}

fn by_rarity_as(list: &mut [(u32, Got)], names: &BTreeMap<u32, Entry>, sort: u8) {
    if sort != 0 {
        list.sort_by_key(|&(id, _)| rarity_key(id, names, sort));
    }
}

/// The page's lines, as on Steam: the unlocked ones (newest first), the
/// locked ones (those in progress first, the furthest first; then the
/// named ones; then how many more), and the hidden ones (`secret` in the
/// names' file), folded, masked or shown.
fn items(
    got: &Progress,
    config: &Config,
    names: &BTreeMap<u32, Entry>,
    hidden_as: &Hidden,
) -> Vec<Item> {
    let secret = |id: u32| names.get(&id).is_some_and(|e| e.secret);
    let one = |id: u32, got: Got| Item::One {
        id,
        got,
        entry: names.get(&id).cloned(),
    };
    let mut done: Vec<(u32, Got)> = got
        .iter()
        .filter(|(_, g)| g.unlocked())
        .map(|(&id, &g)| (id, g))
        .collect();
    done.sort_by_key(|&(id, g)| (std::cmp::Reverse(g.when), id));
    let mut going: Vec<(u32, Got)> = got
        .iter()
        .filter(|&(&id, g)| g.percent > 0 && !g.unlocked() && !secret(id))
        .map(|(&id, &g)| (id, g))
        .collect();
    going.sort_by_key(|&(id, g)| (std::cmp::Reverse(g.percent), id));
    let mut untouched: Vec<u32> = names
        .keys()
        .copied()
        .filter(|&id| !secret(id) && got.get(&id).is_none_or(|g| g.percent == 0))
        .collect();
    by_rarity(&mut done, names);
    by_rarity(&mut going, names);
    let sort = SORT.load(Ordering::Relaxed);
    if sort != 0 {
        untouched.sort_by_key(|&id| rarity_key(id, names, sort));
    }
    let hidden: Vec<u32> = names
        .keys()
        .copied()
        .filter(|&id| secret(id) && got.get(&id).is_none_or(|g| !g.unlocked()))
        .collect();
    let known = got
        .iter()
        .filter(|(_, g)| g.percent > 0)
        .map(|(id, _)| id)
        .chain(names.keys())
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    let rest = (config.total as usize).saturating_sub(known);

    let mut out = vec![Item::Heading(Section::Unlocked, done.len())];
    if done.is_empty() {
        out.push(Item::Nothing);
    }
    out.extend(done.iter().map(|&(id, g)| one(id, g)));
    let locked = going.len() + untouched.len() + rest;
    if locked > 0 {
        out.push(Item::Heading(Section::Locked, locked));
        out.extend(going.iter().map(|&(id, g)| one(id, g)));
        out.extend(untouched.iter().map(|&id| one(id, Got::default())));
        if rest > 0 {
            out.push(Item::Unnamed(rest));
        }
    }
    if !hidden.is_empty() {
        out.push(Item::Heading(Section::Hidden, hidden.len()));
        let got_of = |id: &u32| got.get(id).copied().unwrap_or_default();
        match hidden_as {
            Hidden::Folded => out.push(Item::Fold(hidden.len(), false)),
            Hidden::Listed(shown) => {
                out.push(Item::Fold(hidden.len(), true));
                out.extend(hidden.iter().map(|&id| {
                    if shown.contains(&id) {
                        one(id, got_of(&id))
                    } else {
                        Item::Masked {
                            id,
                            got: got_of(&id),
                        }
                    }
                }));
            }
        }
    }
    out
}

/// Which achievements the page lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Filter {
    All,
    Unlocked,
    Locked,
    /// Only the rare ones (by their share of players), of every part.
    Rare,
}

impl Filter {
    const ALL: [Filter; 4] = [Filter::All, Filter::Unlocked, Filter::Locked, Filter::Rare];

    fn next(self) -> Filter {
        match self {
            Filter::All => Filter::Unlocked,
            Filter::Unlocked => Filter::Locked,
            Filter::Locked => Filter::Rare,
            Filter::Rare => Filter::All,
        }
    }

    fn prev(self) -> Filter {
        self.next().next().next()
    }

    fn keeps(self, section: Section) -> bool {
        match self {
            Filter::All | Filter::Rare => true,
            Filter::Unlocked => section == Section::Unlocked,
            Filter::Locked => section != Section::Unlocked,
        }
    }
}

/// Text as it is matched: lower case, Polish letters without their marks.
fn folded(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'ą' => 'a',
            'ć' => 'c',
            'ę' => 'e',
            'ł' => 'l',
            'ń' => 'n',
            'ó' => 'o',
            'ś' => 's',
            'ź' | 'ż' => 'z',
            c => c,
        })
        .collect()
}

/// `items` narrowed to the parts `filter` keeps and, with a `query`, to the
/// achievements whose name or description has it (a hidden one not shown
/// has neither); each heading counts what is left under it.
fn narrowed(items: Vec<Item>, filter: Filter, query: &str) -> Vec<Item> {
    let query = folded(query.trim());
    if filter == Filter::All && query.is_empty() {
        return items;
    }
    let rare_only = filter == Filter::Rare;
    let all_of_part = query.is_empty() && !rare_only;
    let mut out: Vec<Item> = Vec::new();
    let mut keep = true;
    for item in items {
        match item {
            Item::Heading(section, n) => {
                keep = filter.keeps(section);
                if keep {
                    out.push(Item::Heading(section, if all_of_part { n } else { 0 }));
                }
            }
            _ if !keep => {}
            _ if all_of_part => out.push(item),
            Item::One { ref entry, .. } => {
                let hit = entry.as_ref().is_some_and(|e| {
                    (query.is_empty()
                        || folded(&e.name).contains(&query)
                        || folded(&e.detail).contains(&query))
                        && (!rare_only || e.is_rare(rare_below()))
                });
                if hit {
                    if let Some(Item::Heading(_, n)) = out
                        .iter_mut()
                        .rev()
                        .find(|i| matches!(i, Item::Heading(..)))
                    {
                        *n += 1;
                    }
                    out.push(item);
                }
            }
            // Folds, masks and counts have no text to match.
            _ => {}
        }
    }
    // A heading with nothing under it goes.
    let mut kept: Vec<Item> = Vec::with_capacity(out.len());
    for (i, item) in out.iter().enumerate() {
        let empty = matches!(item, Item::Heading(..))
            && out
                .get(i + 1)
                .is_none_or(|next| matches!(next, Item::Heading(..)));
        if !empty {
            kept.push(item.clone());
        }
    }
    if kept.is_empty() {
        kept.push(Item::NoMatch);
    }
    kept
}

/// The page's room around its list.
const PAD: f32 = 32.0;

/// Where the page's parts are, at 1080 rows (see [`scale`]).
struct Layout {
    bw: f32,
    bh: f32,
    /// The list's top and height, and each line's top in the list.
    top: f32,
    view: f32,
    ys: Vec<f32>,
    total: f32,
}

/// The layout for an output `size` (at 1080 rows).
fn layout(items: &[Item], (wk, hk): (f32, f32)) -> Layout {
    let bw = 1240f32.min(wk - 40.0).max(600.0);
    let bh = 1010f32.min(hk - 70.0).max(400.0);
    let top = 196.0;
    let mut ys = Vec::with_capacity(items.len());
    let mut y = 0.0;
    for item in items {
        ys.push(y);
        y += item.height();
    }
    Layout {
        bw,
        bh,
        top,
        view: bh - 62.0 - top,
        ys,
        total: y,
    }
}

impl Layout {
    fn max_scroll(&self) -> f32 {
        (self.total - GAP - self.view).max(0.0)
    }

    /// The selectable line at `y` in the (scrolled) list.
    fn hit(&self, items: &[Item], y: f32) -> Option<usize> {
        self.ys
            .iter()
            .zip(items)
            .position(|(&top, item)| item.selectable() && y >= top && y < top + item.height() - GAP)
    }
}

/// The page's state: shown or not, its lines, the one chosen, how far it
/// is scrolled, how the hidden ones show, and what was last used.
struct Board {
    open: bool,
    items: Vec<Item>,
    selected: usize,
    scroll: f32,
    hidden: Hidden,
    filter: Filter,
    /// What was typed to look for.
    search: String,
    /// The search box was clicked: it shows a caret and takes the keys.
    focus: bool,
    /// All of the search is selected (Ctrl+A): a backspace or a delete
    /// clears it, a character replaces it.
    all: bool,
    /// The on-screen keyboard, when it shows.
    keyboard: Option<Osk>,
    /// Where the on-screen keyboard types in the search, in characters
    /// (past the end: at the end).
    cursor: usize,
    /// What was pressed last, and when.
    pressed: Option<(Press, std::time::Instant)>,
    device: Device,
    /// The actions held at the last poll, and when a held move repeats.
    held: u32,
    repeat_at: Option<std::time::Instant>,
    /// The output's size at 1080 rows, as last painted.
    size: (f32, f32),
}

static BOARD: Mutex<Board> = Mutex::new(Board {
    open: false,
    items: Vec::new(),
    selected: 0,
    scroll: 0.0,
    hidden: Hidden::Folded,
    filter: Filter::All,
    search: String::new(),
    focus: false,
    all: false,
    keyboard: None,
    cursor: 0,
    pressed: None,
    device: Device::Keys,
    held: 0,
    repeat_at: None,
    size: (1920.0, 1080.0),
});

fn board() -> std::sync::MutexGuard<'static, Board> {
    BOARD.lock().unwrap_or_else(|e| e.into_inner())
}

impl Board {
    /// The lines again, from the progress and the names as they are now.
    fn refresh(&mut self) {
        self.items = narrowed(
            items(&progress(), config(), &names(), &self.hidden),
            self.filter,
            &self.search,
        );
    }

    /// Keeps the choice on a card and in the list, and, with `follow`,
    /// scrolls to it.
    fn settle(&mut self, follow: bool) {
        let items = &self.items;
        if !items.get(self.selected).is_some_and(Item::selectable) {
            let from = self.selected.min(items.len().saturating_sub(1));
            self.selected = (from..items.len())
                .find(|&i| items[i].selectable())
                .or_else(|| (0..items.len()).rev().find(|&i| items[i].selectable()))
                .unwrap_or(0);
        }
        let l = layout(items, self.size);
        if follow && let Some(&y) = l.ys.get(self.selected) {
            // A part's first card brings its heading along.
            let first = match self.selected.checked_sub(1) {
                Some(above) if !items[above].selectable() => l.ys[above],
                _ => y,
            };
            let bottom = y + items[self.selected].height() - GAP;
            if first < self.scroll {
                self.scroll = first;
            }
            if bottom > self.scroll + l.view {
                self.scroll = bottom - l.view;
            }
        }
        self.scroll = self.scroll.clamp(0.0, l.max_scroll());
    }

    /// Chooses the next card down or up; false at the end.
    fn step(&mut self, down: bool) -> bool {
        let items = &self.items;
        let next = if down {
            (self.selected + 1..items.len()).find(|&i| items[i].selectable())
        } else {
            (0..self.selected).rev().find(|&i| items[i].selectable())
        };
        next.map(|i| self.selected = i).is_some()
    }

    /// Chooses the card about a list's height down or up.
    fn page(&mut self, down: bool) {
        let l = layout(&self.items, self.size);
        let start = l.ys.get(self.selected).copied().unwrap_or(0.0);
        // A whole page: as far as the list shows, less one card.
        let card = self.items.get(self.selected).map_or(0.0, Item::height);
        while self.step(down) {
            if (l.ys[self.selected] - start).abs() >= l.view - card {
                break;
            }
        }
    }

    /// Shows the hidden ones as `hidden`; the choice goes to them.
    fn hide_as(&mut self, hidden: Hidden) {
        let listed = hidden != Hidden::Folded;
        self.hidden = hidden;
        self.refresh();
        if let Some(h) = self
            .items
            .iter()
            .position(|i| matches!(i, Item::Heading(Section::Hidden, _)))
        {
            self.selected = h + 1;
            // Listed: their heading goes to the top, so that they show.
            if listed {
                self.scroll = layout(&self.items, self.size).ys[h];
            }
        }
        self.settle(true);
    }

    /// Does what choosing the chosen card does, if anything.
    fn choose(&mut self) -> bool {
        match self.items.get(self.selected).and_then(Item::action) {
            Some(Action::Expand) => self.hide_as(Hidden::Listed(BTreeSet::new())),
            Some(Action::Collapse) => self.hide_as(Hidden::Folded),
            Some(Action::Reveal(id) | Action::Conceal(id)) => {
                if let Hidden::Listed(shown) = &mut self.hidden
                    && !shown.insert(id)
                {
                    shown.remove(&id);
                }
                // The card stays where it was, and chosen.
                self.refresh();
                self.settle(true);
            }
            None => return false,
        }
        true
    }

    /// Lists what `filter` keeps, or the search as it is now, from the top.
    fn narrow(&mut self, filter: Filter) {
        self.filter = filter;
        self.refresh();
        self.selected = 0;
        self.scroll = 0.0;
        self.settle(true);
    }

    fn close(&mut self) {
        self.open = false;
        larp_gpu::overlay::hide_board();
    }
}

/// What the page shows, gathered when it changes.
#[derive(Clone)]
struct BoardData {
    items: Vec<Item>,
    got: Progress,
    config: Config,
    names: BTreeMap<u32, Entry>,
    selected: usize,
    scroll: f32,
    filter: Filter,
    search: String,
    /// The search box was clicked (see `Board::focus`).
    focus: bool,
    /// All of the search is selected (see `Board::all`).
    all: bool,
    keyboard: Option<Osk>,
    cursor: usize,
    /// What shows pressed.
    pressed: Option<Press>,
    device: Device,
    icons: BTreeMap<u32, std::sync::Arc<paint::Icon>>,
    offset: i64,
}

/// What was last used, for the button prompts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Device {
    Keys,
    Xbox,
    PlayStation,
}

fn device_now() -> Device {
    use crate::modules::gameinput::{LastInput, last_input};
    match last_input() {
        Some(LastInput::Pad) => Device::Xbox,
        Some(LastInput::PlayStationPad) => Device::PlayStation,
        _ => Device::Keys,
    }
}

/// A button prompt (drawn here, in no pad maker's own artwork).
#[derive(Debug, Clone, PartialEq)]
enum Glyph {
    /// A face button with its letter in its colour (Xbox's A, B).
    Face(char, paint::Rgb),
    /// PlayStation's cross, circle, triangle and square.
    Cross,
    Circle,
    Triangle,
    Square,
    /// A shoulder button (LB, R1, ...).
    Shoulder(&'static str),
    /// The d-pad (PlayStation's with `true`).
    Dpad(bool),
    /// A key.
    Key(String),
    /// The mouse.
    Mouse,
}

const GLYPH_DARK: paint::Rgb = [0x3a, 0x3a, 0x40];

/// The game's own pictures of its buttons, as read so far.
static PICTURES: Mutex<Vec<((bool, u32), Arc<larp_formats::gfx::Picture>)>> =
    Mutex::new(Vec::new());

/// The game's own picture for `g` (the one its prompts show, as VODKA draws
/// them for a PlayStation pad), once the game has loaded its button
/// pictures; `None` for keys and the mouse, which it has none of.
fn game_picture(g: &Glyph) -> Option<Arc<larp_formats::gfx::Picture>> {
    let (playstation, number) = match g {
        Glyph::Face('A', _) => (false, 30),
        Glyph::Face('B', _) => (false, 31),
        Glyph::Cross => (true, 30),
        Glyph::Circle => (true, 31),
        Glyph::Face('X', _) => (false, 32),
        Glyph::Face('Y', _) => (false, 33),
        Glyph::Square => (true, 32),
        Glyph::Triangle => (true, 33),
        Glyph::Shoulder("LT") => (false, 35),
        Glyph::Shoulder("RT") => (false, 37),
        Glyph::Shoulder("L2") => (true, 35),
        Glyph::Shoulder("R2") => (true, 37),
        Glyph::Shoulder("LB") => (false, 34),
        Glyph::Shoulder("RB") => (false, 36),
        Glyph::Shoulder("L1") => (true, 34),
        Glyph::Shoulder("R1") => (true, 36),
        Glyph::Dpad(playstation) => (*playstation, 10),
        Glyph::Shoulder("LS") => (false, 16),
        Glyph::Shoulder("L3") => (true, 16),
        Glyph::Shoulder("MENU") => (false, 38),
        // (PlayStation's Options is drawn here: the redrawn picture has the
        // button under its three lines.)
        _ => return None,
    };
    let mut known = PICTURES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, picture)) = known.iter().find(|(key, _)| *key == (playstation, number)) {
        return Some(picture.clone());
    }
    let look = playstation.then_some(larp_game::prompts::Style::PlayStation);
    let picture = Arc::new(larp_game::prompts::hook::icon_picture(look, number)?);
    known.push(((playstation, number), picture.clone()));
    Some(picture)
}

/// Draws `glyph` with its middle at height `cy` from `x`; its width.
fn glyph(c: &mut paint::Canvas, g: &Glyph, x: f32, cy: f32, k: f32) -> f32 {
    let r = 13.0 * k;
    if let Some(picture) = game_picture(g) {
        let w = c.picture(&picture, x, cy, 2.0 * r);
        if w > 0.0 {
            return w;
        }
    }
    match g {
        // PlayStation's Options: three lines, as its prompts show it.
        Glyph::Shoulder("OPTIONS") => {
            c.disc(x + r, cy, r, GLYPH_DARK);
            let (half, t) = (6.5 * k, 2.2 * k);
            for dy in [-5.0, 0.0, 5.0] {
                let y = cy + dy * k;
                c.rounded(
                    x + r - half,
                    y - t / 2.0,
                    x + r + half,
                    y + t / 2.0,
                    t / 2.0,
                    WHITE,
                );
            }
            2.0 * r
        }
        Glyph::Face(letter, rgb) => {
            c.disc(x + r, cy, r, GLYPH_DARK);
            let f = paint::font(17.0 * k, 700);
            let s = letter.to_string();
            let w = c.width(&s, f);
            c.text(x + r - w / 2.0, cy - 11.5 * k, &s, f, *rgb);
            2.0 * r
        }
        Glyph::Cross => {
            c.disc(x + r, cy, r, GLYPH_DARK);
            let (d, t) = (5.5 * k, 2.6 * k);
            let blue = [0x7c, 0xb2, 0xe8];
            c.line((x + r - d, cy - d), (x + r + d, cy + d), t, blue);
            c.line((x + r - d, cy + d), (x + r + d, cy - d), t, blue);
            2.0 * r
        }
        Glyph::Circle => {
            c.disc(x + r, cy, r, GLYPH_DARK);
            c.ring(x + r, cy, 6.0 * k, 2.6 * k, [0xff, 0x6b, 0x6b]);
            2.0 * r
        }
        Glyph::Square => {
            c.disc(x + r, cy, r, GLYPH_DARK);
            let pink = [0xe8, 0x8c, 0xd0];
            let d = 5.5 * k;
            let corners = [
                (x + r - d, cy - d),
                (x + r + d, cy - d),
                (x + r + d, cy + d),
                (x + r - d, cy + d),
            ];
            for i in 0..4 {
                c.line(corners[i], corners[(i + 1) % 4], 2.4 * k, pink);
            }
            2.0 * r
        }
        Glyph::Triangle => {
            c.disc(x + r, cy, r, GLYPH_DARK);
            let green = [0x4f, 0xd1, 0xa5];
            let (top, left, right) = (
                (x + r, cy - 6.5 * k),
                (x + r - 6.5 * k, cy + 5.0 * k),
                (x + r + 6.5 * k, cy + 5.0 * k),
            );
            c.line(top, left, 2.4 * k, green);
            c.line(left, right, 2.4 * k, green);
            c.line(right, top, 2.4 * k, green);
            2.0 * r
        }
        Glyph::Shoulder(name) => {
            let f = paint::font(13.0 * k, 700);
            let w = c.width(name, f) + 16.0 * k;
            c.rounded(x, cy - 11.0 * k, x + w, cy + 11.0 * k, 6.0 * k, GLYPH_DARK);
            c.text(x + 8.0 * k, cy - 9.0 * k, name, f, WHITE);
            w
        }
        Glyph::Dpad(_) => {
            let (a, t) = (12.0 * k, 4.2 * k);
            c.disc(x + r, cy, r, GLYPH_DARK);
            let light = [0xd0, 0xd0, 0xd6];
            c.rounded(
                x + r - t,
                cy - a + 3.0 * k,
                x + r + t,
                cy + a - 3.0 * k,
                1.5 * k,
                light,
            );
            c.rounded(
                x + r - a + 3.0 * k,
                cy - t,
                x + r + a - 3.0 * k,
                cy + t,
                1.5 * k,
                light,
            );
            2.0 * r
        }
        Glyph::Key(name) => {
            // As VODKA draws key caps into the game's prompts: a white cap,
            // black lettering.
            let f = paint::font(13.0 * k, 700);
            let w = (c.width(name, f) + 14.0 * k).max(26.0 * k);
            c.rounded(x, cy - 13.0 * k, x + w, cy + 13.0 * k, 4.5 * k, WHITE);
            let tw = c.width(name, f);
            c.text(x + (w - tw) / 2.0, cy - 9.5 * k, name, f, [0, 0, 0]);
            w
        }
        Glyph::Mouse => {
            let (w, h) = (17.0 * k, 25.0 * k);
            c.rounded(x, cy - h / 2.0, x + w, cy + h / 2.0, w / 2.0, WHITE);
            c.line(
                (x + w / 2.0, cy - h / 2.0 + 3.5 * k),
                (x + w / 2.0, cy - 3.0 * k),
                1.8 * k,
                [0, 0, 0],
            );
            c.line(
                (x + 1.0 * k, cy - 3.0 * k),
                (x + w - 1.0 * k, cy - 3.0 * k),
                1.4 * k,
                [0, 0, 0],
            );
            w
        }
    }
}

/// Glyphs, then `label`, from `x`; where the next starts.
fn prompt(
    c: &mut paint::Canvas,
    glyphs: &[Glyph],
    label: &str,
    x: f32,
    cy: f32,
    k: f32,
    rgb: paint::Rgb,
) -> f32 {
    pressed_prompt(c, glyphs, label, x, cy, k, rgb, &[])
}

/// A prompt whose glyphs at `pressed` (indices) are shown pressed: smaller,
/// on a light, with the label lit.
#[allow(clippy::too_many_arguments)]
fn pressed_prompt(
    c: &mut paint::Canvas,
    glyphs: &[Glyph],
    label: &str,
    x: f32,
    cy: f32,
    k: f32,
    rgb: paint::Rgb,
    pressed: &[usize],
) -> f32 {
    let mut x = x;
    for (i, g) in glyphs.iter().enumerate() {
        x += pressed_glyph(c, g, x, cy, k, pressed.contains(&i)) + 5.0 * k;
    }
    let f = paint::font(17.0 * k, 400);
    let rgb = if pressed.is_empty() { rgb } else { WHITE };
    c.text(x + 3.0 * k, cy - 12.0 * k, label, f, rgb);
    x + 3.0 * k + c.width(label, f)
}

/// `glyph`, or pressed: the same room, a light behind it and the glyph
/// pushed in (smaller).
fn pressed_glyph(c: &mut paint::Canvas, g: &Glyph, x: f32, cy: f32, k: f32, pressed: bool) -> f32 {
    if !pressed {
        return glyph(c, g, x, cy, k);
    }
    let w = match paint::Canvas::new(1, 1) {
        Some(mut scratch) => glyph(&mut scratch, g, -1000.0, -1000.0, k),
        None => 26.0 * k,
    };
    let r = 13.0 * k;
    let halo = 4.0 * k;
    c.rounded(
        x - halo,
        cy - r - halo,
        x + w + halo,
        cy + r + halo,
        r + halo,
        PRESS_LIGHT,
    );
    let small = 0.82;
    let inner = match paint::Canvas::new(1, 1) {
        Some(mut scratch) => glyph(&mut scratch, g, -1000.0, -1000.0, k * small),
        None => w * small,
    };
    glyph(c, g, x + (w - inner) / 2.0, cy, k * small);
    w
}

/// How wide `prompt` would draw.
fn prompt_width(c: &mut paint::Canvas, glyphs: &[Glyph], label: &str, k: f32) -> f32 {
    let mut scratch = match paint::Canvas::new(1, 1) {
        Some(s) => s,
        None => return 0.0,
    };
    let mut x = 0.0;
    for g in glyphs {
        x += glyph(&mut scratch, g, -1000.0, -1000.0, k) + 5.0 * k;
    }
    x + 3.0 * k + c.width(label, paint::font(17.0 * k, 400))
}

/// The light behind a pressed prompt.
const PRESS_LIGHT: paint::Rgb = [0x5c, 0x5c, 0x66];

/// What was just pressed on the page, shown pressed for a moment (as the
/// game's own prompts do).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Press {
    Confirm,
    Back,
    Search,
    PageUp,
    PageDown,
    FilterBack,
    Filter,
    /// A key of the on-screen keyboard: its first cell's row and column.
    Key(usize, usize),
}

/// How long a press shows.
const PRESS_SHOWN: Duration = Duration::from_millis(170);

/// Shows `press` pressed, and the page again once it is let go.
fn press(b: &mut Board, press: Press) {
    let at = std::time::Instant::now();
    b.pressed = Some((press, at));
    std::thread::spawn(move || {
        std::thread::sleep(PRESS_SHOWN + Duration::from_millis(15));
        let still = {
            let b = board();
            b.open && b.pressed.is_some_and(|(_, when)| when == at)
        };
        if still {
            show_board();
        }
    });
}

/// The glyphs of the page's prompts, for what was last used.
struct Prompts {
    choose: Vec<Glyph>,
    confirm: Vec<Glyph>,
    page: Vec<Glyph>,
    back: Vec<Glyph>,
    /// The filters before and after (or the next one).
    filter: Vec<Glyph>,
    /// The search's on-screen keyboard (a pad's only), and on it: the
    /// space (the same button), erasing, the cursor left and right, the
    /// symbols, the accents, capitals and done.
    search: Vec<Glyph>,
    erase: Vec<Glyph>,
    cursor: [Vec<Glyph>; 2],
    symbols: Vec<Glyph>,
    accents: Vec<Glyph>,
    caps: Vec<Glyph>,
    done: Vec<Glyph>,
}

fn glyphs(device: Device, config: &Config) -> Prompts {
    match device {
        Device::Xbox => Prompts {
            choose: vec![Glyph::Dpad(false)],
            confirm: vec![Glyph::Face('A', [0x6c, 0xc2, 0x3a])],
            page: vec![Glyph::Shoulder("LT"), Glyph::Shoulder("RT")],
            back: vec![Glyph::Face('B', [0xf0, 0x4c, 0x3e])],
            filter: vec![Glyph::Shoulder("LB"), Glyph::Shoulder("RB")],
            search: vec![Glyph::Face('Y', [0xf5, 0xc5, 0x18])],
            erase: vec![Glyph::Face('X', [0x3c, 0x8c, 0xf0])],
            cursor: [vec![Glyph::Shoulder("LB")], vec![Glyph::Shoulder("RB")]],
            symbols: vec![Glyph::Shoulder("LT")],
            accents: vec![Glyph::Shoulder("RT")],
            caps: vec![Glyph::Shoulder("LS")],
            done: vec![Glyph::Shoulder("MENU")],
        },
        Device::PlayStation => Prompts {
            choose: vec![Glyph::Dpad(true)],
            confirm: vec![Glyph::Cross],
            page: vec![Glyph::Shoulder("L2"), Glyph::Shoulder("R2")],
            back: vec![Glyph::Circle],
            filter: vec![Glyph::Shoulder("L1"), Glyph::Shoulder("R1")],
            search: vec![Glyph::Triangle],
            erase: vec![Glyph::Square],
            cursor: [vec![Glyph::Shoulder("L1")], vec![Glyph::Shoulder("R1")]],
            symbols: vec![Glyph::Shoulder("L2")],
            accents: vec![Glyph::Shoulder("R2")],
            caps: vec![Glyph::Shoulder("L3")],
            done: vec![Glyph::Shoulder("OPTIONS")],
        },
        Device::Keys => {
            let mut back = vec![Glyph::Key("Esc".into())];
            if let Some(key) = config.key {
                back.push(Glyph::Key(crate::modules::gameinput::mnk::vk_name(key)));
            }
            Prompts {
                choose: vec![Glyph::Key("↑".into()), Glyph::Key("↓".into()), Glyph::Mouse],
                confirm: vec![Glyph::Key("Enter".into()), Glyph::Mouse],
                page: vec![Glyph::Key("PgUp".into()), Glyph::Key("PgDn".into())],
                back,
                filter: vec![Glyph::Key("Tab".into())],
                search: Vec::new(),
                erase: vec![Glyph::Key("⌫".into())],
                cursor: [vec![Glyph::Key("←".into())], vec![Glyph::Key("→".into())]],
                symbols: Vec::new(),
                accents: Vec::new(),
                caps: Vec::new(),
                done: vec![Glyph::Key("Enter".into())],
            }
        }
    }
}

/// What an action is called in the prompts.
fn action_word(words: &Words, action: Action) -> &'static str {
    match action {
        Action::Expand => words.expand,
        Action::Collapse => words.collapse,
        Action::Reveal(_) => words.show,
        Action::Conceal(_) => words.conceal,
    }
}

/// A magnifying glass `size` across, its middle at `(cx, cy)`.
fn magnifier(c: &mut paint::Canvas, cx: f32, cy: f32, size: f32, rgb: paint::Rgb) {
    let r = size * 0.32;
    let (gx, gy) = (cx - size * 0.1, cy - size * 0.1);
    c.ring(gx, gy, r, size * 0.11, rgb);
    let d = r * 0.72;
    c.line(
        (gx + d, gy + d),
        (cx + size * 0.42, cy + size * 0.42),
        size * 0.13,
        rgb,
    );
}

/// Where the filters' tabs were last painted, left and right on the page
/// at 1080 rows, for a click.
/// Where the search shows, left to right in 1080 units.
static SEARCH_SPOT: Mutex<(f32, f32)> = Mutex::new((0.0, 0.0));

static TAB_SPOTS: Mutex<Vec<(f32, f32, Filter)>> = Mutex::new(Vec::new());
/// Where the sort switch is, across (at 1080 rows).
static SORT_SPOT: Mutex<(f32, f32)> = Mutex::new((0.0, 0.0));

/// A "?" in a tile, for what is not to be seen yet.
fn question(c: &mut paint::Canvas, cx: f32, cy: f32, k: f32) {
    let q_f = paint::font(38.0 * k, 600);
    let qw = c.width("?", q_f);
    c.text(cx - qw / 2.0, cy - 26.0 * k, "?", q_f, MUTED);
}

/// One card (or heading) of the list, its top at `y` on `c`, `w` wide.
#[allow(clippy::too_many_arguments)]
fn paint_item(
    c: &mut paint::Canvas,
    item: &Item,
    y: f32,
    w: f32,
    k: f32,
    d: &BoardData,
    chosen: bool,
) {
    let words = words(d.config.lang);
    let accent = d.config.accent;
    if let Item::Heading(section, n) = item {
        let title = match section {
            Section::Unlocked => words.unlocked_section,
            Section::Locked => words.locked_section,
            Section::Hidden => words.hidden_section,
        };
        c.text(
            4.0 * k,
            y + 16.0 * k,
            &format!("{title} ({n})"),
            paint::font(15.0 * k, 600),
            MUTED,
        );
        return;
    }
    let open = matches!(item, Item::One { got, .. } if got.unlocked());
    let ch = (item.height() - GAP) * k;
    let mut bg = if open { CARD_DONE } else { CARD };
    if chosen {
        bg = paint::mix(bg, WHITE, 0.07);
        c.rounded(0.0, y, w, y + ch, 9.0 * k, accent);
        c.rounded(
            3.0 * k,
            y + 3.0 * k,
            w - 3.0 * k,
            y + ch - 3.0 * k,
            7.0 * k,
            bg,
        );
    } else {
        c.rounded(0.0, y, w, y + ch, 9.0 * k, bg);
    }
    let tile = 64.0 * k;
    let (tx, ty) = (12.0 * k, y + (ch - tile) / 2.0);
    let (cx, cy) = (tx + tile / 2.0, ty + tile / 2.0);
    let text_x = tx + tile + 18.0 * k;
    let mut right = w - 18.0 * k;
    let name_f = paint::font(20.0 * k, 600);
    let detail_f = paint::font(16.0 * k, 400);
    let status_f = paint::font(15.0 * k, 400);
    let tile_rgb = if open {
        paint::mix(TILE, accent, 0.35)
    } else {
        TILE
    };
    // The chosen card's own action, at its right.
    if chosen && let Some(action) = item.action() {
        let confirm = glyphs(d.device, &d.config).confirm;
        let label = action_word(words, action);
        let pw = prompt_width(c, &confirm, label, k);
        prompt(c, &confirm, label, right - pw, y + ch / 2.0, k, WHITE);
        right -= pw + 24.0 * k;
    }
    match item {
        Item::One { id, got, entry } => {
            let e = entry.clone().unwrap_or_default();
            // The picture: the user's, else a tile in the kind's colours
            // with its badge; greyed while locked.
            let big = ch - 16.0 * k;
            let (px0, py0) = (8.0 * k, y + 8.0 * k);
            let kind = Kind::of(Some(&e), false, d.config.rare_below);
            match d.icons.get(id) {
                Some(icon) => c.icon(px0, py0, big, 8.0 * k, icon, !open),
                None => {
                    let (top, bottom) = if open {
                        kind.bar()
                    } else {
                        ([0x3a, 0x3c, 0x42], [0x24, 0x25, 0x2a])
                    };
                    c.rounded_shaded((px0, py0, px0 + big, py0 + big), 8.0 * k, top, bottom);
                    let grade = e.grade.unwrap_or(Grade::Bronze);
                    let grade = if open { grade } else { Grade::Silver };
                    paint_badge(
                        c,
                        px0 + big / 2.0,
                        py0 + big / 2.0,
                        big * 0.36,
                        kind,
                        grade,
                        (top, bottom),
                        None,
                    );
                }
            }
            if !open {
                let (bx, by) = (px0 + big - 14.0 * k, py0 + big - 14.0 * k);
                c.disc(bx, by, 12.0 * k, GLYPH_DARK);
                c.lock(bx, by, 14.0 * k, NAME_LOCKED, GLYPH_DARK);
            }
            let text_x = px0 + big + 18.0 * k;
            let name = if e.name.is_empty() {
                format!("#{id}")
            } else {
                e.name.clone()
            };
            // The points at the top right, after a coin and a gem if rare.
            let mut name_room = right - text_x;
            let points_f = paint::font(18.0 * k, 700);
            if let Some(p) = e.points {
                let t = format!("{p}");
                let tw = c.width(&t, points_f);
                let top_y = y + 10.0 * k;
                c.text_right(right, top_y, &t, points_f, WHITE);
                let mut x = right - tw - 6.0 * k;
                c.disc(x - 9.0 * k, top_y + 12.0 * k, 9.0 * k, WHITE);
                let g = paint::font(12.0 * k, 800);
                let gw = c.width("G", g);
                c.text(x - 9.0 * k - gw / 2.0, top_y + 4.5 * k, "G", g, CARD);
                x -= 24.0 * k;
                if e.is_rare(d.config.rare_below) {
                    c.diamond(
                        x - 9.0 * k,
                        top_y + 12.0 * k,
                        9.0 * k,
                        [0x9c, 0xee, 0xff],
                        bg,
                    );
                    x -= 24.0 * k;
                }
                name_room = x - text_x - 12.0 * k;
            }
            let name = c.fitted(&name, name_f, name_room);
            c.text(
                text_x,
                y + 9.0 * k,
                &name,
                name_f,
                if open { WHITE } else { NAME_LOCKED },
            );
            let detail = c.fitted(&e.detail, detail_f, right - text_x);
            c.text(
                text_x,
                y + 35.0 * k,
                &detail,
                detail_f,
                if open { [0xd6, 0xd6, 0xdc] } else { MUTED },
            );
            if d.config.rarity
                && let Some(r) = e.rarity
            {
                let t = format!("{} {}", share_text(r), words.of_players);
                c.text(text_x, y + 57.0 * k, &t, status_f, SUBTLE);
            }
            // What it is at: unlocked when, how far, or locked; and a
            // warning when it can be missed.
            let status = if open {
                if got.when > 0 {
                    format!(
                        "{} {}",
                        words.unlocked_on,
                        when_text(got.when, d.offset, d.config.lang)
                    )
                } else {
                    words.unlocked_on.trim_end_matches(':').to_owned()
                }
            } else if got.percent > 0 {
                format!(
                    "{}: {}",
                    words.in_progress,
                    progress_text(got.percent, e.goal)
                )
            } else {
                words.locked.to_owned()
            };
            let sy = y + 79.0 * k;
            c.text(
                text_x,
                sy,
                &status,
                status_f,
                if open { WHITE } else { MUTED },
            );
            if e.missable && !open {
                let mf = paint::font(13.0 * k, 700);
                let mx = text_x + c.width(&status, status_f) + 14.0 * k;
                let mw = c.width(words.missable, mf) + 18.0 * k;
                c.rounded(
                    mx,
                    sy + 1.0 * k,
                    mx + mw,
                    sy + 21.0 * k,
                    10.0 * k,
                    [0xc2, 0x6a, 0x10],
                );
                c.text(mx + 9.0 * k, sy + 3.0 * k, words.missable, mf, WHITE);
            }
            // The bar under it all: whole when unlocked, the share done when
            // in progress.
            let (by, bt) = (y + ch - 13.0 * k, 4.0 * k);
            let part = if open {
                1.0
            } else {
                f32::from(got.percent) / 100.0
            };
            if part > 0.0 {
                c.rounded(text_x, by, right, by + bt, bt / 2.0, TRACK);
                let fill = ((right - text_x) * part).max(bt);
                c.rounded(text_x, by, text_x + fill, by + bt, bt / 2.0, accent);
            }
        }
        Item::Fold(n, _) => {
            c.rounded(tx, ty, tx + tile, ty + tile, 8.0 * k, tile_rgb);
            question(c, cx, cy, k);
            c.text(
                text_x,
                y + 16.0 * k,
                &format!("{} {n}", words.hidden_count),
                name_f,
                WHITE,
            );
            let detail = c.fitted(words.hidden_detail, detail_f, right - text_x);
            c.text(text_x, y + 45.0 * k, &detail, detail_f, MUTED);
        }
        Item::Masked { got, .. } => {
            c.rounded(tx, ty, tx + tile, ty + tile, 8.0 * k, tile_rgb);
            question(c, cx, cy, k);
            let bar = got.percent > 0;
            let (name_y, detail_y) = if bar {
                (y + 9.0 * k, y + 36.0 * k)
            } else {
                (y + 16.0 * k, y + 45.0 * k)
            };
            c.text(text_x, name_y, words.masked_name, name_f, NAME_LOCKED);
            let detail = c.fitted(words.masked_detail, detail_f, right - text_x);
            c.text(text_x, detail_y, &detail, detail_f, MUTED);
            if bar {
                let pct = format!("{}%", got.percent);
                let pct_w = c.width("100%", status_f);
                let bar_w = (right - text_x - pct_w - 14.0 * k).max(40.0 * k);
                let (by, bt) = (y + 67.0 * k, 6.0 * k);
                c.rounded(text_x, by, text_x + bar_w, by + bt, bt / 2.0, TRACK);
                let fill = (bar_w * f32::from(got.percent) / 100.0).max(bt);
                c.rounded(text_x, by, text_x + fill, by + bt, bt / 2.0, accent);
                c.text_right(right, by - 7.0 * k, &pct, status_f, WHITE);
            }
        }
        Item::Unnamed(n) => {
            c.rounded(tx, ty, tx + tile, ty + tile, 8.0 * k, tile_rgb);
            c.lock(cx, cy, tile * 0.62, SUBTLE, tile_rgb);
            c.text(
                text_x,
                y + 16.0 * k,
                &unnamed_rest(d.config.lang, *n),
                name_f,
                NAME_LOCKED,
            );
            let hint = c.fitted(words.names_hint, detail_f, right - text_x);
            c.text(text_x, y + 45.0 * k, &hint, detail_f, SUBTLE);
        }
        Item::Nothing => {
            c.rounded(tx, ty, tx + tile, ty + tile, 8.0 * k, tile_rgb);
            c.trophy(cx, cy, tile * 0.62, SUBTLE, tile_rgb);
            c.text(text_x, y + 30.0 * k, words.nothing, name_f, MUTED);
        }
        Item::NoMatch => {
            c.rounded(tx, ty, tx + tile, ty + tile, 8.0 * k, tile_rgb);
            magnifier(c, cx, cy, tile * 0.42, SUBTLE);
            let text = match d.config.lang {
                Lang::Pl => format!("{} „{}”", words.no_match, d.search.trim()),
                Lang::En => format!("{} “{}”", words.no_match, d.search.trim()),
            };
            c.text(text_x, y + 30.0 * k, &text, name_f, MUTED);
        }
        Item::Heading(..) => {}
    }
}

/// The page: a header with the count, the percentage, the points and a bar;
/// the list of cards, scrolled to the chosen one; and a footer of button
/// prompts for what was last used.
fn paint_board(d: &BoardData, w: u32, h: u32) -> Option<larp_gpu::overlay::Image> {
    let k = scale(h);
    let size = (w as f32 / k, h as f32 / k);
    board().size = size;
    let l = layout(&d.items, size);
    let words = words(d.config.lang);
    let accent = d.config.accent;
    let (bw, bh) = ((l.bw * k).round(), (l.bh * k).round());
    if bw as u32 > w || bh as u32 > h {
        return None;
    }
    let mut c = paint::Canvas::new(bw as u32, bh as u32)?;
    c.fill(PAGE);
    let pad = PAD * k;

    // The header: shaded into the accent at its foot; the set's last one
    // (the platinum) on a card at the left, the figures at the right.
    let done = d.got.values().filter(|g| g.unlocked()).count();
    let head_h = 124.0 * k;
    c.rounded_shaded(
        (0.0, 0.0, bw, head_h),
        0.0,
        PAGE,
        paint::mix(PAGE, accent, 0.3),
    );
    c.rect(
        0.0,
        head_h - 1.0 * k,
        bw,
        head_h,
        paint::mix(PAGE, accent, 0.55),
    );
    let (have, all): (u32, u32) = d.names.iter().fold((0, 0), |(have, all), (id, e)| {
        let p = e.points.unwrap_or(0);
        let open = d.got.get(id).is_some_and(|g| g.unlocked());
        (have + if open { p } else { 0 }, all + p)
    });
    let top_one = d
        .names
        .iter()
        .find(|(_, e)| e.grade == Some(Grade::Platinum))
        .map(|(id, e)| (*id, e.clone()));
    let (hx0, hy0, hx1, hy1) = (pad, 16.0 * k, pad + 470.0 * k, head_h - 16.0 * k);
    c.rounded(hx0, hy0, hx1, hy1, 10.0 * k, paint::mix(accent, PAGE, 0.25));
    c.rounded_shaded(
        (hx0 + 2.0 * k, hy0 + 2.0 * k, hx1 - 2.0 * k, hy1 - 2.0 * k),
        8.0 * k,
        paint::mix(PAGE, accent, 0.18),
        PAGE,
    );
    let br = (hy1 - hy0) / 2.0 - 8.0 * k;
    let (bcx, bcy) = (hx0 + 14.0 * k + br, (hy0 + hy1) / 2.0);
    let head_f = paint::font(21.0 * k, 700);
    let line_f = paint::font(17.0 * k, 400);
    let tx = bcx + br + 18.0 * k;
    match &top_one {
        Some((id, e)) => {
            let open = d.got.get(id).is_some_and(|g| g.unlocked());
            let (top, bottom) = if open {
                Kind::Platinum.bar()
            } else {
                ([0x3a, 0x3c, 0x42], [0x24, 0x25, 0x2a])
            };
            paint_badge(
                &mut c,
                bcx,
                bcy,
                br,
                Kind::Platinum,
                if open { Grade::Platinum } else { Grade::Silver },
                (top, bottom),
                d.icons.get(id).map(|i| &**i),
            );
            let name = c.fitted(&e.name, head_f, hx1 - tx - 12.0 * k);
            c.text(tx, bcy - 28.0 * k, &name, head_f, WHITE);
            let line = match d.got.get(id).filter(|g| g.unlocked()) {
                Some(g) if g.when > 0 => format!(
                    "{} {}",
                    words.unlocked_on,
                    when_text(g.when, d.offset, d.config.lang)
                ),
                Some(_) => words.unlocked_on.trim_end_matches(':').to_owned(),
                None => format!("{} · {}", words.locked, count_text(done, d.config.total)),
            };
            let line = c.fitted(&line, line_f, hx1 - tx - 12.0 * k);
            c.text(tx, bcy + 4.0 * k, &line, line_f, MUTED);
        }
        None => {
            paint_badge(
                &mut c,
                bcx,
                bcy,
                br,
                Kind::Common,
                Grade::Bronze,
                Kind::Common.bar(),
                None,
            );
            c.text(tx, bcy - 28.0 * k, words.page, head_f, WHITE);
            let kept = c.fitted(words.kept, line_f, hx1 - tx - 12.0 * k);
            c.text(tx, bcy + 4.0 * k, &kept, line_f, MUTED);
        }
    }
    let small_f = paint::font(17.0 * k, 400);
    // The figures: points, how many, and the share of the set.
    let label_f = paint::font(18.0 * k, 700);
    let value_f = paint::font(30.0 * k, 400);
    let count = if d.config.total > 0 {
        format!("{done}/{}", d.config.total)
    } else {
        format!("{done}")
    };
    let mut figures: Vec<(&str, String, u8)> = Vec::new();
    if all > 0 {
        figures.push((words.stat_points, format!("{have}/{all}"), 1));
    }
    figures.push((words.stat_count, count, 2));
    if d.config.total > 0 {
        figures.push((
            words.stat_progress,
            format!("{}%", percent_of_total(done, d.config.total)),
            0,
        ));
    }
    let col = 230.0 * k;
    let mut x = (bw - pad - col * figures.len() as f32).max(hx1 + 40.0 * k);
    for (label, value, mark) in &figures {
        c.text(x, hy0 + 8.0 * k, label, label_f, WHITE);
        let vy = hy0 + 38.0 * k;
        let mut vx = x;
        match mark {
            1 => {
                c.disc(vx + 12.0 * k, vy + 20.0 * k, 12.0 * k, WHITE);
                let g = paint::font(16.0 * k, 800);
                let gw = c.width("G", g);
                c.text(vx + 12.0 * k - gw / 2.0, vy + 9.5 * k, "G", g, PAGE);
                vx += 32.0 * k;
            }
            2 => {
                c.trophy(vx + 12.0 * k, vy + 20.0 * k, 26.0 * k, WHITE, PAGE);
                vx += 32.0 * k;
            }
            _ => {}
        }
        c.text(vx, vy, value, value_f, WHITE);
        x += col;
    }

    // The filters, then the search, over the list.
    let tabs_y = 136.0 * k;
    let tab_h = 40.0 * k;
    let filter_glyphs = glyphs(d.device, &d.config).filter;
    let mut x = pad;
    for (i, g) in filter_glyphs.iter().enumerate() {
        // The one before is first when there are two.
        let on = match d.pressed {
            Some(Press::FilterBack) => i == 0 && filter_glyphs.len() > 1,
            Some(Press::Filter) => i + 1 == filter_glyphs.len(),
            _ => false,
        };
        x += pressed_glyph(&mut c, g, x, tabs_y + tab_h / 2.0, k, on) + 5.0 * k;
    }
    x += 6.0 * k;
    let total = (d.config.total as usize).max(done);
    let rare = d
        .names
        .values()
        .filter(|e| e.is_rare(d.config.rare_below))
        .count();
    let counts = [total, done, total - done, rare];
    let tab_f = paint::font(16.0 * k, 600);
    let mut spots = Vec::new();
    for (i, filter) in Filter::ALL.into_iter().enumerate() {
        let label = if total > 0 {
            format!("{} ({})", words.filters[i], counts[i])
        } else {
            words.filters[i].to_string()
        };
        let tw = c.width(&label, tab_f) + 32.0 * k;
        let on = filter == d.filter;
        let (back, front) = if on {
            (accent, [0x10, 0x10, 0x12])
        } else {
            (TRACK, MUTED)
        };
        c.rounded(x, tabs_y, x + tw, tabs_y + tab_h, tab_h / 2.0, back);
        c.text(x + 16.0 * k, tabs_y + 9.0 * k, &label, tab_f, front);
        spots.push((x / k, (x + tw) / k, filter));
        x += tw + 10.0 * k;
    }
    *TAB_SPOTS.lock().unwrap_or_else(PoisonError::into_inner) = spots;
    // The sort switch: its state, after two arrows.
    {
        let sort = SORT.load(Ordering::Relaxed);
        let by_rarity = sort != 0;
        let label = match sort {
            1 => words.sort_rarity,
            2 => words.sort_common,
            _ => words.sort_default,
        };
        let tw = c.width(label, tab_f) + 52.0 * k;
        let x0 = x + 6.0 * k;
        c.rounded(
            x0,
            tabs_y,
            x0 + tw,
            tabs_y + tab_h,
            tab_h / 2.0,
            if by_rarity {
                paint::mix(TRACK, accent, 0.35)
            } else {
                TRACK
            },
        );
        let (ax, ay) = (x0 + 20.0 * k, tabs_y + tab_h / 2.0);
        let t = 2.0 * k;
        c.line(
            (ax - 4.0 * k, ay - 8.0 * k),
            (ax - 4.0 * k, ay + 8.0 * k),
            t,
            MUTED,
        );
        c.line(
            (ax - 4.0 * k, ay - 8.0 * k),
            (ax - 8.0 * k, ay - 3.0 * k),
            t,
            MUTED,
        );
        c.line(
            (ax + 4.0 * k, ay - 8.0 * k),
            (ax + 4.0 * k, ay + 8.0 * k),
            t,
            MUTED,
        );
        c.line(
            (ax + 4.0 * k, ay + 8.0 * k),
            (ax + 8.0 * k, ay + 3.0 * k),
            t,
            MUTED,
        );
        c.text(
            x0 + 36.0 * k,
            tabs_y + 9.0 * k,
            label,
            tab_f,
            if by_rarity { WHITE } else { MUTED },
        );
        *SORT_SPOT.lock().unwrap_or_else(PoisonError::into_inner) = (x0 / k, (x0 + tw) / k);
        x = x0 + tw + 10.0 * k;
    }
    // A pad's button for the keyboard, beside the search.
    let opener = glyphs(d.device, &d.config).search;
    let opener_w = if opener.is_empty() { 0.0 } else { 40.0 * k };
    let search_w = (bw - pad - x - 10.0 * k - opener_w).min(420.0 * k);
    if search_w > 160.0 * k {
        let sx = bw - pad - search_w;
        *SEARCH_SPOT.lock().unwrap_or_else(PoisonError::into_inner) = (sx / k, (bw - pad) / k);
        if let Some(g) = opener.first() {
            let mut scratch = paint::Canvas::new(1, 1)?;
            let gw = glyph(&mut scratch, g, -1000.0, -1000.0, k);
            pressed_glyph(
                &mut c,
                g,
                sx - 12.0 * k - gw,
                tabs_y + tab_h / 2.0,
                k,
                d.pressed == Some(Press::Search) && d.keyboard.is_none(),
            );
        }
        let searching = !d.search.is_empty() || d.keyboard.is_some() || d.focus;
        c.rounded(sx, tabs_y, bw - pad, tabs_y + tab_h, tab_h / 2.0, CARD);
        if searching {
            c.rounded(sx, tabs_y, bw - pad, tabs_y + tab_h, tab_h / 2.0, accent);
            c.rounded(
                sx + 2.0 * k,
                tabs_y + 2.0 * k,
                bw - pad - 2.0 * k,
                tabs_y + tab_h - 2.0 * k,
                tab_h / 2.0 - 2.0 * k,
                CARD,
            );
        }
        magnifier(&mut c, sx + 22.0 * k, tabs_y + tab_h / 2.0, 16.0 * k, MUTED);
        let room = search_w - 56.0 * k;
        if searching {
            // The caret where the keyboard types (else at the end).
            let at = if d.keyboard.is_some() {
                d.cursor.min(d.search.chars().count())
            } else {
                d.search.chars().count()
            };
            let (before, after): (String, String) = (
                d.search.chars().take(at).collect(),
                d.search.chars().skip(at).collect(),
            );
            if d.all && !d.search.is_empty() {
                // Selected (Ctrl+A): the text on the accent, no caret.
                let shown = c.fitted(&d.search, tab_f, room);
                let tw = c.width(&shown, tab_f);
                c.rounded(
                    sx + 38.0 * k,
                    tabs_y + 7.0 * k,
                    sx + 46.0 * k + tw,
                    tabs_y + tab_h - 7.0 * k,
                    4.0 * k,
                    accent,
                );
                c.text(sx + 42.0 * k, tabs_y + 9.0 * k, &shown, tab_f, PAGE);
            } else {
                let shown = c.fitted(&format!("{before}|{after}"), tab_f, room);
                c.text(sx + 42.0 * k, tabs_y + 9.0 * k, &shown, tab_f, WHITE);
            }
            if d.search.is_empty() && d.keyboard.is_none() {
                // Clicked, nothing typed yet: where to type.
                let left = sx + 42.0 * k + c.width("|", tab_f) + 6.0 * k;
                let hint = c.fitted(words.type_hint, small_f, room - (left - sx - 42.0 * k));
                c.text(left, tabs_y + 9.5 * k, &hint, small_f, SUBTLE);
            }
        } else if !opener.is_empty() {
            c.text(
                sx + 42.0 * k,
                tabs_y + 9.5 * k,
                words.search_pad,
                small_f,
                SUBTLE,
            );
        } else {
            let shown = c.fitted(words.search, small_f, room);
            c.text(sx + 42.0 * k, tabs_y + 9.5 * k, &shown, small_f, SUBTLE);
        }
    }

    // The list, on its own picture so that cards cut at its edges.
    let (lw, lh) = ((bw - 2.0 * pad).round(), (l.view * k).round());
    let mut list = paint::Canvas::new(lw as u32, lh as u32)?;
    list.fill(PAGE);
    let scroll = d.scroll.clamp(0.0, l.max_scroll());
    for (i, item) in d.items.iter().enumerate() {
        let y = (l.ys[i] - scroll) * k;
        if y + item.height() * k < 0.0 || y > lh {
            continue;
        }
        paint_item(&mut list, item, y, lw, k, d, i == d.selected);
    }
    let list_top = (l.top * k).round();
    c.paste(pad, list_top, &mut list);
    drop(list);
    // The scroll bar, in the room at the right.
    if l.max_scroll() > 0.0 {
        let x = bw - pad + 12.0 * k;
        let t = 5.0 * k;
        c.rounded(x, list_top, x + t, list_top + lh, t / 2.0, TRACK);
        let thumb = (lh * l.view / (l.total - GAP)).max(30.0 * k);
        let at = list_top + (lh - thumb) * scroll / l.max_scroll();
        c.rounded(x, at, x + t, at + thumb, t / 2.0, MUTED);
    }

    // The footer: the prompts.
    let foot_y = bh - 31.0 * k;
    let Prompts {
        choose,
        confirm,
        page,
        back,
        search,
        ..
    } = glyphs(d.device, &d.config);
    // The glyphs to show pressed, of a prompt for `what`.
    let on = |what: Press, glyphs: &[Glyph]| -> Vec<usize> {
        if d.pressed == Some(what) {
            (0..glyphs.len()).collect()
        } else {
            Vec::new()
        }
    };
    let mut x = pad;
    x = prompt(&mut c, &choose, words.choose, x, foot_y, k, MUTED) + 34.0 * k;
    if d.keyboard.is_some() {
        // The on-screen keyboard's own (the rest are on its keys).
        let typed = if matches!(d.pressed, Some(Press::Key(..))) {
            (0..confirm.len()).collect()
        } else {
            Vec::new()
        };
        x = pressed_prompt(
            &mut c,
            &confirm,
            words.type_key,
            x,
            foot_y,
            k,
            MUTED,
            &typed,
        ) + 34.0 * k;
        prompt(&mut c, &back[..1], words.close, x, foot_y, k, MUTED);
        paint_keyboard(&mut c, d, pad, list_top, bw - 2.0 * pad, lh, k);
        let (iw, ih) = (bw as u32, bh as u32);
        return Some(larp_gpu::overlay::Image {
            width: iw,
            height: ih,
            pixels: c.finish(),
            mask: Some(rounded_mask(iw, ih, 18.0 * k)),
        });
    }
    if l.max_scroll() > 0.0 {
        x = pressed_prompt(
            &mut c,
            &page,
            words.page_jump,
            x,
            foot_y,
            k,
            MUTED,
            &match d.pressed {
                // The one pressed (of the two).
                Some(Press::PageUp) => vec![0],
                Some(Press::PageDown) => vec![page.len().saturating_sub(1)],
                _ => Vec::new(),
            },
        ) + 34.0 * k;
    }
    if let Some(action) = d.items.get(d.selected).and_then(Item::action) {
        x = pressed_prompt(
            &mut c,
            &confirm,
            action_word(words, action),
            x,
            foot_y,
            k,
            MUTED,
            &on(Press::Confirm, &confirm),
        ) + 34.0 * k;
    }
    if !search.is_empty() {
        x = pressed_prompt(
            &mut c,
            &search,
            words.find,
            x,
            foot_y,
            k,
            MUTED,
            &on(Press::Search, &search),
        ) + 34.0 * k;
    }
    // While something is typed, going back clears it (F4 still closes).
    let (back, back_word) = if d.search.is_empty() {
        (&back[..], words.close)
    } else {
        (&back[..1], words.clear)
    };
    let back_on = on(Press::Back, back);
    pressed_prompt(&mut c, back, back_word, x, foot_y, k, MUTED, &back_on);
    let (iw, ih) = (bw as u32, bh as u32);
    Some(larp_gpu::overlay::Image {
        width: iw,
        height: ih,
        pixels: c.finish(),
        mask: Some(rounded_mask(iw, ih, 18.0 * k)),
    })
}

/// The on-screen keyboard's keys in the middle, by layout: four rows of
/// ten.
const LETTERS: [&str; 4] = ["1234567890", "qwertyuiop", "asdfghjkl-", "zxcvbnm_@."];
const SYMBOLS: [&str; 4] = ["!?\"'#%&*()", ",.:;/\\+=<>", "[]{}|~^$€£", "§°«»¿¡…_@-"];
const ACCENTS: [&str; 4] = ["ąćęłńóśźżé", "áàâäãåæçèê", "ëíìîïñòôöõ", "øœúùûüýÿß-"];

/// The on-screen keyboard's cells: five rows of twelve (the sides' keys and
/// the bottom's span several).
const OSK_ROWS: usize = 5;
const OSK_COLS: usize = 12;

/// The on-screen keyboard (as a console's): its chosen cell, its layout and
/// whether it types capitals.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
struct Osk {
    row: usize,
    col: usize,
    layout: OskLayout,
    caps: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum OskLayout {
    #[default]
    Letters,
    Symbols,
    Accents,
}

/// A key of the on-screen keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OskKey {
    Char(char),
    CursorLeft,
    CursorRight,
    Symbols,
    Accents,
    Caps,
    Backspace,
    Space,
    Done,
}

impl Osk {
    /// The keyboard as it opens: on Q.
    fn new() -> Osk {
        Osk {
            row: 1,
            col: 1,
            ..Osk::default()
        }
    }

    /// The key at a cell, and its first cell (the same for every cell it
    /// spans).
    fn key_at(&self, row: usize, col: usize) -> (OskKey, (usize, usize)) {
        // The sides: two rows, two rows, and the bottom one.
        let side = |row: usize| match row {
            0 | 1 => 0,
            2 | 3 => 1,
            _ => 2,
        };
        let first = [0, 2, 4];
        match col {
            0 => {
                let g = side(row);
                let key = [OskKey::CursorLeft, OskKey::Symbols, OskKey::Caps][g];
                (key, (first[g], 0))
            }
            c if c == OSK_COLS - 1 => {
                let g = side(row);
                let key = [OskKey::CursorRight, OskKey::Accents, OskKey::Done][g];
                (key, (first[g], c))
            }
            1..=5 if row == OSK_ROWS - 1 => (OskKey::Backspace, (row, 1)),
            _ if row == OSK_ROWS - 1 => (OskKey::Space, (row, 6)),
            c => {
                let rows = match self.layout {
                    OskLayout::Letters => LETTERS,
                    OskLayout::Symbols => SYMBOLS,
                    OskLayout::Accents => ACCENTS,
                };
                let ch = rows[row].chars().nth(c - 1).unwrap_or(' ');
                let ch = if self.caps {
                    ch.to_uppercase().next().unwrap_or(ch)
                } else {
                    ch
                };
                (OskKey::Char(ch), (row, c))
            }
        }
    }

    fn key(&self) -> (OskKey, (usize, usize)) {
        self.key_at(self.row, self.col)
    }

    /// Moves to the next key `dr` rows and `dc` columns over (round at the
    /// edges), past the cells of the key it is on.
    fn step(&mut self, dr: isize, dc: isize) {
        let (_, from) = self.key();
        for _ in 0..OSK_COLS {
            self.row = (self.row as isize + dr).rem_euclid(OSK_ROWS as isize) as usize;
            self.col = (self.col as isize + dc).rem_euclid(OSK_COLS as isize) as usize;
            if self.key().1 != from {
                return;
            }
        }
    }

    /// The layout `to`, or back to the letters if it is the one shown.
    fn switch(&mut self, to: OskLayout) {
        self.layout = if self.layout == to {
            OskLayout::Letters
        } else {
            to
        };
    }

    /// The first cell of `key` (the chosen one for a letter).
    fn first_of(&self, key: OskKey) -> (usize, usize) {
        if matches!(key, OskKey::Char(_)) {
            return self.key().1;
        }
        (0..OSK_ROWS)
            .flat_map(|r| (0..OSK_COLS).map(move |c| (r, c)))
            .map(|(r, c)| self.key_at(r, c))
            .find(|(k, _)| *k == key)
            .map_or((self.row, self.col), |(_, first)| first)
    }
}

/// The on-screen keyboard (a pad's search), over the bottom of the list,
/// laid out as a console's: the cursor, the symbols and capitals at the
/// left, the cursor, the accents and done at the right, erasing and the
/// space at the bottom, each with its button.
fn paint_keyboard(
    c: &mut paint::Canvas,
    d: &BoardData,
    x0: f32,
    list_top: f32,
    list_w: f32,
    list_h: f32,
    k: f32,
) {
    let Some(osk) = d.keyboard else {
        return;
    };
    let Some(mut scratch) = paint::Canvas::new(1, 1) else {
        return;
    };
    let words = words(d.config.lang);
    let prompts = glyphs(d.device, &d.config);
    let (key_w, side_w, key_h, gap) = (58.0 * k, 136.0 * k, 50.0 * k, 8.0 * k);
    let inner = 2.0 * side_w + 10.0 * key_w + 11.0 * gap;
    let (pad_x, pad_y) = (18.0 * k, 16.0 * k);
    let (pw, ph) = (
        inner + 2.0 * pad_x,
        OSK_ROWS as f32 * key_h + (OSK_ROWS - 1) as f32 * gap + 2.0 * pad_y,
    );
    let px = x0 + (list_w - pw) / 2.0;
    let py = list_top + list_h - ph;
    c.rounded(
        px - 1.5 * k,
        py - 1.5 * k,
        px + pw + 1.5 * k,
        py + ph + 1.5 * k,
        16.0 * k,
        TRACK,
    );
    c.rounded(px, py, px + pw, py + ph, 15.0 * k, PAGE);
    let key_f = paint::font(21.0 * k, 600);
    let label_f = paint::font(16.0 * k, 500);
    let accent = d.config.accent;
    // A cell's left edge and right edge, and a row's top.
    let col_x = |col: usize| -> f32 {
        let x = px + pad_x;
        if col == 0 {
            x
        } else {
            x + side_w + gap + (col - 1) as f32 * (key_w + gap)
        }
    };
    let col_right = |col: usize| -> f32 {
        if col == 0 || col == OSK_COLS - 1 {
            col_x(col) + side_w
        } else {
            col_x(col) + key_w
        }
    };
    let row_y = |row: usize| py + pad_y + row as f32 * (key_h + gap);
    let (_, chosen) = osk.key();
    let mut drawn = BTreeSet::new();
    for row in 0..OSK_ROWS {
        for col in 0..OSK_COLS {
            let (key, first) = osk.key_at(row, col);
            if !drawn.insert(first) {
                continue;
            }
            // How many cells it spans each way.
            let (mut rows, mut cols) = (1, 1);
            while first.0 + rows < OSK_ROWS && osk.key_at(first.0 + rows, first.1).1 == first {
                rows += 1;
            }
            while first.1 + cols < OSK_COLS && osk.key_at(first.0, first.1 + cols).1 == first {
                cols += 1;
            }
            let (x, right) = (col_x(first.1), col_right(first.1 + cols - 1));
            let (y, bottom) = (row_y(first.0), row_y(first.0 + rows - 1) + key_h);
            let on = first == chosen;
            let lit = match key {
                OskKey::Symbols => osk.layout == OskLayout::Symbols,
                OskKey::Accents => osk.layout == OskLayout::Accents,
                OskKey::Caps => osk.caps,
                _ => false,
            };
            let dark = [0x10, 0x10, 0x12];
            let (back, front) = if on {
                (accent, dark)
            } else if lit {
                (PRESS_LIGHT, WHITE)
            } else {
                (CARD, WHITE)
            };
            // Pressed: pushed in, and lit.
            let pushed = d.pressed == Some(Press::Key(first.0, first.1));
            let (inset, back, front) = if pushed {
                (3.0 * k, WHITE, dark)
            } else {
                (0.0, back, front)
            };
            c.rounded(
                x + inset,
                y + inset,
                right - inset,
                bottom - inset,
                8.0 * k,
                back,
            );
            let (w, h) = (right - x, bottom - y);
            let (label, button): (String, &[Glyph]) = match key {
                OskKey::Char(ch) => {
                    let s = ch.to_string();
                    let tw = c.width(&s, key_f);
                    c.text(
                        x + (w - tw) / 2.0,
                        y + (h - 28.0 * k) / 2.0,
                        &s,
                        key_f,
                        front,
                    );
                    continue;
                }
                OskKey::CursorLeft => (format!("← {}", words.cursor), &prompts.cursor[0]),
                OskKey::CursorRight => (format!("{} →", words.cursor), &prompts.cursor[1]),
                OskKey::Symbols => (words.symbols.into(), &prompts.symbols),
                OskKey::Accents => (words.accents.into(), &prompts.accents),
                OskKey::Caps => (words.caps.into(), &prompts.caps),
                OskKey::Backspace => (words.backspace.into(), &prompts.erase),
                OskKey::Space => (words.space.into(), &prompts.search),
                OskKey::Done => (words.done.into(), &prompts.done),
            };
            let lw = c.width(&label, label_f);
            let mut gk = k * 0.9;
            let mut width_at = |gk: f32| -> f32 {
                button
                    .iter()
                    .map(|g| glyph(&mut scratch, g, -1000.0, -1000.0, gk) + 4.0 * k)
                    .sum()
            };
            let mut gw = width_at(gk);
            // Beside the name, it keeps within the key (a long button, such
            // as OPTIONS, smaller).
            let room = w - 20.0 * k - if rows > 1 { 0.0 } else { lw + 6.0 * k };
            if gw > room && gw > 0.0 {
                gk *= (room / gw).max(0.5);
                gw = width_at(gk);
            }
            if rows > 1 {
                // Tall: the button over the name.
                let mut gx = x + (w - gw) / 2.0;
                for g in button {
                    gx += glyph(c, g, gx, y + h * 0.34, gk) + 4.0 * k;
                }
                c.text(x + (w - lw) / 2.0, y + h * 0.56, &label, label_f, front);
            } else {
                // Wide: the button beside the name.
                let mut gx = x + (w - gw - lw - 6.0 * k) / 2.0;
                for g in button {
                    gx += glyph(c, g, gx, y + h / 2.0, gk) + 4.0 * k;
                }
                c.text(
                    gx + 6.0 * k,
                    y + (h - 22.0 * k) / 2.0,
                    &label,
                    label_f,
                    front,
                );
            }
        }
    }
}

/// The folder of the user's pictures for the achievements: `<id>.png` (or
/// .jpg, .bmp, .gif).
pub(crate) const ICONS_DIR: &str = "achievements-icons";

/// The pictures read so far, by folder and id (emptied as the page opens,
/// so that new ones are seen).
type IconCache = BTreeMap<(PathBuf, u32), Option<std::sync::Arc<paint::Icon>>>;
static ICON_CACHE: Mutex<IconCache> = Mutex::new(BTreeMap::new());

/// The pictures for `ids` in `dir`, as read; each file is read once.
fn icons_in(
    dir: &Path,
    ids: impl Iterator<Item = u32>,
) -> BTreeMap<u32, std::sync::Arc<paint::Icon>> {
    let mut cache = ICON_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    ids.filter_map(|id| {
        cache
            .entry((dir.to_owned(), id))
            .or_insert_with(|| {
                ["png", "jpg", "jpeg", "bmp", "gif"]
                    .iter()
                    .map(|ext| dir.join(format!("{id}.{ext}")))
                    .find(|p| p.is_file())
                    .and_then(|p| paint::load_icon(&p))
                    .map(std::sync::Arc::new)
            })
            .clone()
            .map(|icon| (id, icon))
    })
    .collect()
}

fn ids_of(items: &[Item]) -> impl Iterator<Item = u32> + '_ {
    items.iter().filter_map(|i| match i {
        Item::One { id, .. } => Some(*id),
        _ => None,
    })
}

fn show_board() {
    let (items, selected, scroll, filter, search, focus, all, keyboard, cursor, pressed, device) = {
        let b = board();
        (
            b.items.clone(),
            b.selected,
            b.scroll,
            b.filter,
            b.search.clone(),
            b.focus,
            b.all,
            b.keyboard,
            b.cursor,
            b.pressed
                .filter(|(_, at)| at.elapsed() < PRESS_SHOWN)
                .map(|(p, _)| p),
            b.device,
        )
    };
    let icons = path_of(ICONS_DIR)
        .map(|dir| icons_in(&dir, ids_of(&items)))
        .unwrap_or_default();
    let data = BoardData {
        items,
        got: progress(),
        config: config().clone(),
        names: names(),
        selected,
        scroll,
        filter,
        search,
        focus,
        all,
        keyboard,
        cursor,
        pressed,
        device,
        icons,
        offset: local_offset(),
    };
    larp_gpu::overlay::show_board_painted(std::sync::Arc::new(move |w, h| {
        paint_board(&data, w, h)
    }));
}

/// Shows the page again with the progress as it is now (the worker, after
/// the title reported some).
fn refresh_board() {
    {
        let mut b = board();
        if !b.open {
            return;
        }
        b.refresh();
        b.settle(false);
    }
    show_board();
}

/// Whether the page shows (and takes the input).
pub(crate) fn board_open() -> bool {
    board().open
}

/// The page's key, as a virtual key; None when it is off.
pub(crate) fn page_key() -> Option<u8> {
    config().key
}

/// The key that shows the hidden achievements while the page shows.
pub(crate) fn reveal_key() -> Option<u8> {
    config().reveal_key.filter(|_| board_open())
}

/// The page's key (or the pad's own button) went down: shows the page, or
/// hides it.
pub(crate) fn page_key_pressed() {
    {
        let mut b = board();
        if b.open {
            b.close();
            return;
        }
        b.open = true;
        b.hidden = Hidden::Folded;
        b.search.clear();
        b.focus = false;
        b.all = false;
        b.keyboard = None;
        b.cursor = 0;
        b.device = device_now();
        b.selected = 0;
        b.scroll = 0.0;
        // What is held as it opens does nothing until let go.
        b.held = u32::MAX;
        b.repeat_at = None;
        b.refresh();
        b.settle(true);
    }
    ICON_CACHE.lock().unwrap_or_else(|e| e.into_inner()).clear();
    show_board();
}

/// The reveal key went down while the page shows: the hidden ones are
/// listed masked, then all revealed, then folded again.
pub(crate) fn reveal_key_pressed() {
    {
        let mut b = board();
        if !b.open {
            return;
        }
        // Listed masked, then all revealed, then folded again.
        let masked: BTreeSet<u32> = b
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Masked { id, .. } => Some(*id),
                _ => None,
            })
            .collect();
        let next = match &b.hidden {
            Hidden::Folded => Hidden::Listed(BTreeSet::new()),
            Hidden::Listed(shown) if !masked.is_empty() => {
                Hidden::Listed(shown.union(&masked).copied().collect())
            }
            Hidden::Listed(_) => Hidden::Folded,
        };
        b.hide_as(next);
    }
    show_board();
}

/// The page's actions, as `board_input` takes them.
pub(crate) const NAV_UP: u32 = 1;
pub(crate) const NAV_DOWN: u32 = 2;
pub(crate) const NAV_PAGE_UP: u32 = 4;
pub(crate) const NAV_PAGE_DOWN: u32 = 8;
pub(crate) const NAV_CONFIRM: u32 = 16;
pub(crate) const NAV_BACK: u32 = 32;
/// The next filter, and the one before.
pub(crate) const NAV_FILTER: u32 = 64;
pub(crate) const NAV_FILTER_BACK: u32 = 128;
pub(crate) const NAV_LEFT: u32 = 256;
pub(crate) const NAV_RIGHT: u32 = 512;
/// The search's on-screen keyboard, and its erasing.
pub(crate) const NAV_SEARCH: u32 = 1024;
pub(crate) const NAV_ERASE: u32 = 2048;
/// The on-screen keyboard's capitals, and done.
pub(crate) const NAV_CAPS: u32 = 4096;
pub(crate) const NAV_MENU: u32 = 8192;
/// Sorts the page by rarity, or back.
pub(crate) const NAV_SORT: u32 = 16384;

/// The actions held now (a poll's, from the pads and the keyboard), while
/// the page shows: up and down choose a card (repeating while held), the
/// shoulders a list's height, confirm shows or folds the hidden ones, back
/// hides the page.
pub(crate) fn board_input(held: u32) {
    use std::time::Instant;
    const MOVES: u32 = NAV_UP | NAV_DOWN | NAV_PAGE_UP | NAV_PAGE_DOWN | NAV_LEFT | NAV_RIGHT;
    {
        let mut b = board();
        if !b.open {
            return;
        }
        let now = Instant::now();
        let pressed = held & !b.held;
        let mut acts = pressed;
        if pressed & MOVES != 0 {
            b.repeat_at = Some(now + Duration::from_millis(380));
        } else if held & MOVES == 0 {
            b.repeat_at = None;
        } else if b.repeat_at.is_some_and(|at| now >= at) {
            acts |= held & MOVES;
            b.repeat_at = Some(now + Duration::from_millis(85));
        }
        b.held = held;
        let device = device_now();
        if acts == 0 && device == b.device {
            return;
        }
        b.device = device;
        if let Some(osk) = b.keyboard {
            keyboard_input(&mut b, osk, acts, pressed);
            drop(b);
            show_board();
            return;
        }
        for (bit, what) in [
            (NAV_CONFIRM, Press::Confirm),
            (NAV_BACK, Press::Back),
            (NAV_SEARCH, Press::Search),
            (NAV_PAGE_UP, Press::PageUp),
            (NAV_PAGE_DOWN, Press::PageDown),
            (NAV_FILTER_BACK, Press::FilterBack),
            (NAV_FILTER, Press::Filter),
        ] {
            if pressed & bit != 0 {
                press(&mut b, what);
            }
        }
        if acts & NAV_SEARCH != 0 {
            b.all = false;
            b.keyboard = Some(Osk::new());
            b.cursor = b.search.chars().count();
        }
        if acts & NAV_BACK != 0 {
            b.all = false;
            if b.search.is_empty() {
                // A clicked search box lets go first.
                if !b.focus {
                    b.close();
                    return;
                }
                b.focus = false;
            }
            b.search.clear();
            let filter = b.filter;
            b.narrow(filter);
        }
        if acts & NAV_SORT != 0 {
            next_sort();
            let filter = b.filter;
            b.narrow(filter);
        }
        if acts & NAV_FILTER != 0 {
            let next = b.filter.next();
            b.narrow(next);
        }
        if acts & NAV_FILTER_BACK != 0 {
            let before = b.filter.prev();
            b.narrow(before);
        }
        if acts & NAV_UP != 0 {
            b.step(false);
        }
        if acts & NAV_DOWN != 0 {
            b.step(true);
        }
        if acts & NAV_PAGE_UP != 0 {
            b.page(false);
        }
        if acts & NAV_PAGE_DOWN != 0 {
            b.page(true);
        }
        if acts & NAV_CONFIRM == 0 || !b.choose() {
            b.settle(true);
        }
    }
    show_board();
}

/// The on-screen keyboard's input, as a console's: the d-pad or stick
/// chooses a key and confirming presses it; the buttons on its keys press
/// them too; going back puts it away.
fn keyboard_input(b: &mut Board, mut osk: Osk, acts: u32, pressed: u32) {
    if acts & NAV_BACK != 0 {
        b.keyboard = None;
        return;
    }
    for (bit, dr, dc) in [
        (NAV_UP, -1, 0),
        (NAV_DOWN, 1, 0),
        (NAV_LEFT, 0, -1),
        (NAV_RIGHT, 0, 1),
    ] {
        if acts & bit != 0 {
            osk.step(dr, dc);
        }
    }
    b.keyboard = Some(osk);
    // The keys pressed: the chosen one, and those with their own button.
    let mut keys = Vec::new();
    if pressed & NAV_CONFIRM != 0 {
        keys.push(osk.key().0);
    }
    for (bit, key) in [
        (NAV_ERASE, OskKey::Backspace),
        (NAV_SEARCH, OskKey::Space),
        (NAV_FILTER_BACK, OskKey::CursorLeft),
        (NAV_FILTER, OskKey::CursorRight),
        (NAV_PAGE_UP, OskKey::Symbols),
        (NAV_PAGE_DOWN, OskKey::Accents),
        (NAV_CAPS, OskKey::Caps),
        (NAV_MENU, OskKey::Done),
    ] {
        if pressed & bit != 0 {
            keys.push(key);
        }
    }
    for key in keys {
        // Shown pressed where it is (as the keyboard was then).
        let first = b.keyboard.unwrap_or(osk).first_of(key);
        press(b, Press::Key(first.0, first.1));
        osk_press(b, key);
    }
}

/// What a key of the on-screen keyboard does.
fn osk_press(b: &mut Board, key: OskKey) {
    let len = b.search.chars().count();
    match key {
        OskKey::Char(ch) => {
            type_into(b, Some(ch));
        }
        OskKey::Space => {
            type_into(b, Some(' '));
        }
        OskKey::Backspace => {
            type_into(b, None);
        }
        OskKey::CursorLeft => b.cursor = b.cursor.min(len).saturating_sub(1),
        OskKey::CursorRight => b.cursor = (b.cursor + 1).min(len),
        OskKey::Symbols | OskKey::Accents | OskKey::Caps => {
            if let Some(osk) = b.keyboard.as_mut() {
                match key {
                    OskKey::Symbols => osk.switch(OskLayout::Symbols),
                    OskKey::Accents => osk.switch(OskLayout::Accents),
                    _ => osk.caps = !osk.caps,
                }
            }
        }
        OskKey::Done => b.keyboard = None,
    }
}

/// Puts `ch` into the search where the cursor is (`None`: takes the one
/// before it out), and lists what matches; false when nothing changed.
fn type_into(b: &mut Board, ch: Option<char>) -> bool {
    let mut chars: Vec<char> = b.search.chars().collect();
    let at = b.cursor.min(chars.len());
    match ch {
        None => {
            if at == 0 {
                return false;
            }
            chars.remove(at - 1);
            b.cursor = at - 1;
        }
        // A space starts nothing.
        Some(' ') if chars.is_empty() => return false,
        Some(ch) if !ch.is_control() && chars.len() < SEARCH_CHARS => {
            chars.insert(at, ch);
            b.cursor = at + 1;
        }
        Some(_) => return false,
    }
    b.search = chars.into_iter().collect();
    let filter = b.filter;
    b.narrow(filter);
    true
}

/// The cursor over the client area (0..1 each way) moved or clicked while
/// the page shows: the card under it is chosen; a click on the hidden ones
/// shows or folds them.
fn board_pointer(nx: f32, ny: f32, click: bool) {
    {
        let mut b = board();
        if !b.open {
            return;
        }
        // The on-screen keyboard is a pad's: a click puts it away.
        if b.keyboard.is_some() {
            if click {
                b.keyboard = None;
                drop(b);
                show_board();
            }
            return;
        }
        let l = layout(&b.items, b.size);
        let (wk, hk) = b.size;
        let x = nx * wk - (wk - l.bw) / 2.0;
        let y = ny * hk - (hk - l.bh) / 2.0;
        if click && (136.0..176.0).contains(&y) {
            let (left, right) = *SEARCH_SPOT.lock().unwrap_or_else(PoisonError::into_inner);
            if (left..right).contains(&x) {
                // A mouse's: typing searches; no on-screen keyboard. It
                // shows a caret, to say so.
                b.device = Device::Keys;
                b.focus = true;
                b.all = false;
                drop(b);
                crate::modules::gameinput::note_input(
                    crate::modules::gameinput::LastInput::KeyboardMouse,
                );
                show_board();
                return;
            }
            b.focus = false;
            b.all = false;
            let (sl, sr) = *SORT_SPOT.lock().unwrap_or_else(PoisonError::into_inner);
            if (sl..sr).contains(&x) {
                next_sort();
                let filter = b.filter;
                b.narrow(filter);
                drop(b);
                show_board();
                return;
            }
            let tab = TAB_SPOTS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .find(|(left, right, _)| (*left..*right).contains(&x))
                .map(|&(_, _, filter)| filter);
            if let Some(filter) = tab.filter(|&f| f != b.filter) {
                b.narrow(filter);
                drop(b);
                show_board();
            }
            return;
        }
        let inside = x >= PAD && x <= l.bw - PAD && y >= l.top && y < l.top + l.view;
        let Some(i) = inside
            .then(|| l.hit(&b.items, y - l.top + b.scroll))
            .flatten()
        else {
            return;
        };
        let moved = b.selected != i;
        b.selected = i;
        if !(click && b.choose()) && !moved {
            return;
        }
    }
    show_board();
}

/// The longest search.
const SEARCH_CHARS: usize = 40;

/// A character typed while the page shows: it goes into the search (a
/// backspace takes the last one out), which lists what matches.
fn board_char(code: u32) {
    let Some(ch) = char::from_u32(code) else {
        return;
    };
    {
        let mut b = board();
        if !b.open {
            return;
        }
        // Ctrl+A: all of it selected.
        if ch == '\u{1}' {
            if b.search.is_empty() || b.all {
                return;
            }
            b.all = true;
            b.focus = true;
            drop(b);
            show_board();
            return;
        }
        // Typed on a keyboard: at the end.
        b.cursor = usize::MAX;
        b.focus = true;
        // A backspace, a delete (or Ctrl+Backspace) on all of it clears
        // it; a character replaces it.
        let replaced = std::mem::take(&mut b.all);
        if replaced {
            b.search.clear();
            if matches!(ch, '\u{8}' | '\u{7f}') {
                let filter = b.filter;
                b.narrow(filter);
                drop(b);
                show_board();
                return;
            }
        }
        if ch == '\u{7f}' && !replaced {
            return;
        }
        let ch = if ch == '\u{8}' { None } else { Some(ch) };
        // (A space starts nothing: it chooses, as Enter does.)
        if !type_into(&mut b, ch) {
            if !replaced {
                return;
            }
            // Replaced by nothing typeable: what was there is gone.
            let filter = b.filter;
            b.narrow(filter);
            drop(b);
            show_board();
            return;
        }
    }
    crate::modules::gameinput::note_input(crate::modules::gameinput::LastInput::KeyboardMouse);
    board().device = Device::Keys;
    show_board();
}

/// Whether something is typed into the page's search (a space types then).
pub(crate) fn board_searching() -> bool {
    let b = board();
    b.open && (!b.search.is_empty() || b.focus)
}

/// The wheel turned by `delta` (120 a notch) while the page shows.
fn board_wheel(delta: i16) {
    {
        let mut b = board();
        if !b.open {
            return;
        }
        b.scroll -= f32::from(delta) / 120.0 * 90.0;
        b.settle(false);
    }
    show_board();
}

/// The game window's messages while the page shows: the cursor shows as an
/// arrow, and the mouse is the page's (the title gets none of it).
pub(crate) fn window_message(
    hwnd: *mut std::ffi::c_void,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> Option<isize> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging as wm;
    if !board_open() {
        return None;
    }
    match message {
        wm::WM_SETCURSOR if (lparam & 0xFFFF) as u32 == wm::HTCLIENT => {
            // SAFETY: plain Win32 calls on the window's thread; a system cursor.
            unsafe { wm::SetCursor(wm::LoadCursorW(std::ptr::null_mut(), wm::IDC_ARROW)) };
            Some(1)
        }
        wm::WM_MOUSEMOVE | wm::WM_LBUTTONDOWN => {
            if message == wm::WM_LBUTTONDOWN {
                note_mouse();
            }
            let mut r = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            // SAFETY: the window this message is for.
            unsafe { wm::GetClientRect(hwnd, &mut r) };
            let (x, y) = (lparam as u16 as i16, (lparam >> 16) as u16 as i16);
            let nx = f32::from(x) / (r.right - r.left).max(1) as f32;
            let ny = f32::from(y) / (r.bottom - r.top).max(1) as f32;
            board_pointer(nx, ny, message == wm::WM_LBUTTONDOWN);
            Some(0)
        }
        wm::WM_CHAR => {
            board_char(wparam as u32);
            Some(0)
        }
        // Delete types nothing: as DEL, it clears a selected search.
        wm::WM_KEYDOWN if wparam == 0x2E => {
            board_char(0x7F);
            Some(0)
        }
        wm::WM_MOUSEWHEEL => {
            note_mouse();
            board_wheel((wparam >> 16) as u16 as i16);
            Some(0)
        }
        wm::WM_RBUTTONDOWN => {
            board().close();
            Some(0)
        }
        wm::WM_LBUTTONUP
        | wm::WM_LBUTTONDBLCLK
        | wm::WM_RBUTTONUP
        | wm::WM_MBUTTONDOWN
        | wm::WM_MBUTTONUP
        | wm::WM_XBUTTONDOWN
        | wm::WM_XBUTTONUP => Some(0),
        _ => None,
    }
}

/// The mouse was used on the page: its prompts become the keyboard's.
fn note_mouse() {
    crate::modules::gameinput::note_input(crate::modules::gameinput::LastInput::KeyboardMouse);
    let changed = {
        let mut b = board();
        let changed = b.device != Device::Keys;
        b.device = Device::Keys;
        changed
    };
    if changed {
        show_board();
    }
}

/// When the pad's own button (Xbox, PS) was last seen held, in
/// milliseconds since [`clock`]'s start; 0: never.
static PAD_BUTTON_AT: AtomicU64 = AtomicU64::new(0);

fn clock() -> u64 {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_millis() as u64
        + 1
}

/// A pad reader saw the pad's own button held (any pad, any reader).
pub fn pad_button_held() {
    PAD_BUTTON_AT.store(clock(), Ordering::Relaxed);
}

/// Whether the pad's own button is held now (seen within the last few
/// reads), when it is to show the page.
pub(crate) fn pad_button_down() -> bool {
    let at = PAD_BUTTON_AT.load(Ordering::Relaxed);
    config().pad_button && at != 0 && clock().saturating_sub(at) < 60
}

// ------------------------------------------------------------ the worker

/// Hands a raise to the worker, which shows the notices (started at the
/// first).
fn send(r: Raised) {
    static EVENTS: OnceLock<Option<Mutex<Sender<Raised>>>> = OnceLock::new();
    let events = EVENTS.get_or_init(|| {
        let (send, receive) = channel();
        std::thread::Builder::new()
            .name("vodka-achievements".into())
            .spawn(move || worker(receive))
            .map_err(|e| tracing::warn!("achievements: no notices, the worker did not start: {e}"))
            .ok()
            .map(|_| Mutex::new(send))
    });
    if let Some(events) = events {
        let _ = events.lock().unwrap_or_else(|e| e.into_inner()).send(r);
    }
}

/// How many unlocks at once still show one notice each, one after
/// another; past it the rest share one more.
const ONE_BY_ONE: usize = 8;

fn worker(events: Receiver<Raised>) {
    while let Ok(first) = events.recv() {
        // A raise, and any that follow it closely (a loaded save's at once).
        let mut batch = vec![first];
        while let Ok(more) = events.recv_timeout(Duration::from_millis(800)) {
            batch.push(more);
        }
        refresh_board();
        let unlocked: Vec<u32> = batch
            .iter()
            .filter_map(|r| match r {
                Raised::Unlocked(id) => Some(*id),
                Raised::Progress(..) => None,
            })
            .collect();
        let config = config();
        // A quarter passed by one or two in progress (not a save's many).
        let quarters: Vec<(u32, u8)> = batch
            .iter()
            .filter_map(|r| match *r {
                Raised::Progress(id, to, from) if to / 25 > from / 25 && from > 0 => Some((id, to)),
                _ => None,
            })
            .collect();
        if config.popup
            && config.progress_popup
            && unlocked.is_empty()
            && (1..=2).contains(&quarters.len())
        {
            let names = names();
            let done = progress().values().filter(|g| g.unlocked()).count();
            for (id, to) in quarters {
                notice(
                    NoticeData {
                        notice: Notice::Progress(id, to),
                        config: config.clone(),
                        done,
                        entry: names.get(&id).cloned(),
                        icon: None,
                        platinum: false,
                    },
                    false,
                );
            }
            continue;
        }
        if unlocked.is_empty() || !config.popup {
            continue;
        }
        let names = names();
        let all_done = progress().values().filter(|g| g.unlocked()).count();
        let total = config.total as usize;
        // Counted as each came, so the count goes up notice by notice.
        let before = all_done.saturating_sub(unlocked.len());
        let one_by_one = if unlocked.len() > ONE_BY_ONE {
            ONE_BY_ONE - 1
        } else {
            unlocked.len()
        };
        let mut shown = Vec::new();
        for (n, &id) in unlocked[..one_by_one].iter().enumerate() {
            shown.push(NoticeData {
                notice: Notice::One(id),
                config: config.clone(),
                done: before + n + 1,
                entry: names.get(&id).cloned(),
                icon: path_of(ICONS_DIR)
                    .and_then(|dir| icons_in(&dir, std::iter::once(id)).remove(&id)),
                platinum: total > 0 && before + n + 1 == total,
            });
        }
        if one_by_one < unlocked.len() {
            shown.push(NoticeData {
                notice: Notice::Many(unlocked.len() - one_by_one),
                config: config.clone(),
                done: all_done,
                entry: None,
                icon: None,
                platinum: total > 0 && all_done >= total,
            });
        }
        // The sound once, as the first shows (and the platinum one's own).
        for (n, data) in shown.into_iter().enumerate() {
            let sound = n == 0 || data.platinum;
            notice(data, sound);
        }
    }
}

/// Shows a notice for its time, with its sound if `sound`: it slides in
/// from the right, holds, and slides out.
fn notice(data: NoticeData, sound: bool) {
    let kind = data.kind();
    if data.config.style == NoticeStyle::Badge {
        return badge_notice(data, sound, kind);
    }
    if sound && data.config.sound {
        play_sound(if data.platinum { 2 } else { kind.sound() });
    }
    let seconds = data.config.seconds
        + if data.config.style == NoticeStyle::Badge {
            kind.longer()
        } else {
            0
        };
    let heads = if data.platinum { 2 } else { 1 };
    let start = std::time::Instant::now();
    // The card is painted once for the output's height; each frame only
    // puts the light where it is then.
    type Card = (u32, larp_gpu::overlay::Image, Vec<(usize, f32, f32)>);
    let card: Arc<Mutex<Option<Card>>> = Arc::new(Mutex::new(None));
    let phase = Arc::new(AtomicU64::new(0));
    let painter: larp_gpu::overlay::Painter = {
        let phase = phase.clone();
        std::sync::Arc::new(move |w, h| {
            let mut card = card.lock().unwrap_or_else(PoisonError::into_inner);
            if card.as_ref().is_none_or(|(at, ..)| *at != h) {
                let (image, edge) = paint_any_notice(&data, w, h)?;
                *card = Some((h, image, edge));
            }
            let (_, image, edge) = card.as_ref()?;
            let mut pixels = image.pixels.clone();
            let at = f32::from_bits(phase.load(Ordering::Relaxed) as u32);
            with_light(&mut pixels, edge, at, heads);
            Some(larp_gpu::overlay::Image {
                width: image.width,
                height: image.height,
                pixels,
                mask: image.mask.clone(),
            })
        })
    };
    // A loop of the light takes this long.
    const LOOP: f32 = 1.8;
    let frame = |painter: &larp_gpu::overlay::Painter| {
        let t = start.elapsed().as_secs_f32() / LOOP;
        phase.store(u64::from(t.rem_euclid(1.0).to_bits()), Ordering::Relaxed);
        larp_gpu::overlay::show_toast_painted(painter.clone());
    };
    let travel = 140u32;
    let ease = |t: f32| 1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3);
    larp_gpu::overlay::slide_toast(travel * 8);
    frame(&painter);
    // In and out over a quarter of a second, in steps of 16 ms.
    for i in 1..=16 {
        larp_gpu::overlay::slide_toast(
            ((1.0 - ease(i as f32 / 16.0)) * (travel * 8) as f32) as u32,
        );
        frame(&painter);
        std::thread::sleep(Duration::from_millis(16));
    }
    larp_gpu::overlay::slide_toast(0);
    let hold = Duration::from_secs(u64::from(seconds));
    let held = std::time::Instant::now();
    while held.elapsed() < hold {
        frame(&painter);
        std::thread::sleep(Duration::from_millis(33));
    }
    for i in 1..=16 {
        larp_gpu::overlay::slide_toast((ease(i as f32 / 16.0) * (travel * 8) as f32) as u32);
        frame(&painter);
        std::thread::sleep(Duration::from_millis(16));
    }
    larp_gpu::overlay::hide_toast();
    larp_gpu::overlay::slide_toast(0);
}

// ------------------------------------------------------------ the sound

/// The packets of an Ogg stream (of one logical stream), in order.
fn ogg_packets(bytes: &[u8]) -> Option<Vec<Vec<u8>>> {
    let mut packets = Vec::new();
    let mut packet = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let head = bytes.get(at..at + 27)?;
        if &head[..4] != b"OggS" {
            return None;
        }
        let count = usize::from(head[26]);
        let lacing = bytes.get(at + 27..at + 27 + count)?;
        let mut body = at + 27 + count;
        for &len in lacing {
            let len = usize::from(len);
            packet.extend_from_slice(bytes.get(body..body + len)?);
            body += len;
            // A packet ends with a segment shorter than 255 bytes.
            if len < 255 {
                packets.push(std::mem::take(&mut packet));
            }
        }
        at = body;
    }
    Some(packets)
}

/// A 16-bit WAV of `samples` (interleaved, -1 to 1).
fn wav(rate: u32, channels: u16, samples: &[f32]) -> Vec<u8> {
    let data: Vec<u8> = samples
        .iter()
        .flat_map(|v| ((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes())
        .collect();
    let mut wav = Vec::with_capacity(44 + data.len());
    wav.extend(b"RIFF");
    wav.extend((36 + data.len() as u32).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(channels.to_le_bytes());
    wav.extend(rate.to_le_bytes());
    wav.extend((rate * u32::from(channels) * 2).to_le_bytes());
    wav.extend((channels * 2).to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend((data.len() as u32).to_le_bytes());
    wav.extend(data);
    wav
}

/// An Ogg Opus file decoded into a 48 kHz WAV, for `PlaySoundW`; empty
/// when it cannot be read.
fn opus_wav(ogg: &[u8]) -> Vec<u8> {
    let decoded = || -> Option<Vec<u8>> {
        let packets = ogg_packets(ogg)?;
        let head = packets.first().filter(|p| p.starts_with(b"OpusHead"))?;
        let channels = usize::from(*head.get(9)?);
        let skip = usize::from(u16::from_le_bytes([*head.get(10)?, *head.get(11)?]));
        if !(1..=2).contains(&channels) {
            return None;
        }
        let mut decoder = larp_opus::Decoder::new(48_000, channels).ok()?;
        let mut pcm = Vec::new();
        let mut frame = vec![0f32; 5760 * channels];
        // After the head and the tags.
        for packet in packets.iter().skip(2) {
            let n = decoder.decode(packet, 5760, &mut frame).ok()?;
            pcm.extend_from_slice(&frame[..n * channels]);
        }
        Some(wav(48_000, channels as u16, pcm.get(skip * channels..)?))
    };
    decoded().unwrap_or_default()
}

/// The notice's sound: a short chime of two bell notes, synthesised from
/// sine partials for VODKA (Ogg Opus, 1.3 s).
fn chime() -> &'static [u8] {
    static WAV: OnceLock<Vec<u8>> = OnceLock::new();
    WAV.get_or_init(|| opus_wav(include_bytes!("achievements/chime.opus")))
}

/// The last achievement's sound (every one unlocked): a rising arpeggio
/// that rings into a chord, made the same way (Ogg Opus, 3.2 s, as loud as
/// the chime).
fn platinum_chime() -> &'static [u8] {
    static WAV: OnceLock<Vec<u8>> = OnceLock::new();
    WAV.get_or_init(|| opus_wav(include_bytes!("achievements/platinum.opus")))
}

// SAFETY (declaration): `PlaySoundW`'s signature as in Windows' `mmsystem.h`.
#[link(name = "winmm")]
unsafe extern "system" {
    fn PlaySoundW(sound: *const u16, module: isize, flags: u32) -> i32;
}

/// Whether `bytes` look like a WAV file small enough to keep in memory.
fn is_wav(bytes: &[u8]) -> bool {
    bytes.len() > 44 && bytes.len() <= 8 << 20 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WAVE"
}

/// A rare (or gold) one's sound: three bell notes rising quickly, with a
/// shimmer over the last, synthesised here from sine partials (1.9 s).
fn rare_chime() -> &'static [u8] {
    static WAV: OnceLock<Vec<u8>> = OnceLock::new();
    WAV.get_or_init(|| {
        const RATE: f32 = 48_000.0;
        let len = (RATE * 1.9) as usize;
        let mut out = vec![0f32; len];
        // E6, G#6, B6, then E7 softly.
        for (n, (freq, at, gain)) in [
            (1318.5f32, 0.0f32, 0.8f32),
            (1661.2, 0.11, 0.8),
            (1975.5, 0.22, 0.9),
            (2637.0, 0.34, 0.35),
        ]
        .into_iter()
        .enumerate()
        {
            let start = (at * RATE) as usize;
            for (i, v) in out[start..].iter_mut().enumerate() {
                let t = i as f32 / RATE;
                let attack = (t / 0.004).min(1.0);
                let decay = (-t * if n == 3 { 2.2 } else { 3.2 }).exp();
                let mut s = 0.0;
                for (m, g) in [(1.0f32, 1.0f32), (2.0, 0.32), (2.76, 0.18), (5.4, 0.06)] {
                    s += g
                        * (std::f32::consts::TAU * freq * m * t).sin()
                        * (-t * m * 1.4).exp().max(0.0);
                }
                *v += s * attack * decay * gain;
            }
        }
        let peak = out.iter().fold(0f32, |m, v| m.max(v.abs())).max(1e-3);
        let samples: Vec<f32> = out.iter().map(|v| v / peak * 0.5).collect();
        wav(48_000, 1, &samples)
    })
}

/// The badge notices' sounds, made here for each kind: a swell over the
/// badge's forming (`intro_of`), then a strike as the bar opens: a low
/// thump and a chord of bells that rings out in a little room. Nothing is
/// taken from elsewhere.
fn synth(kind: Kind) -> Vec<u8> {
    const RATE: f32 = 48_000.0;
    let (intro, _) = intro_of(kind);
    // The chord (Hz), how fast it rings out, how far apart its notes come,
    // the thump's strength and the swell's.
    let (notes, decay, stagger, thump, swell, length): (&[f32], f32, f32, f32, f32, f32) =
        match kind {
            Kind::Platinum => (
                &[293.7, 440.0, 587.3, 740.0, 880.0, 1174.7, 1480.0],
                0.9,
                0.0,
                1.0,
                1.0,
                6.0,
            ),
            Kind::Gold => (
                &[329.6, 493.9, 659.3, 830.6, 987.8, 1318.5],
                1.2,
                0.0,
                0.75,
                0.75,
                4.5,
            ),
            Kind::Rare => (
                &[987.8, 1244.5, 1480.0, 1975.5, 2489.0],
                1.7,
                0.07,
                0.45,
                0.5,
                3.6,
            ),
            Kind::Silver => (&[784.0, 1046.5, 1568.0], 2.2, 0.0, 0.3, 0.25, 2.8),
            Kind::Secret => (&[880.0, 1046.5, 1318.5], 2.0, 0.12, 0.25, 0.35, 2.9),
            Kind::Common | Kind::Progress => (&[880.0, 1318.5], 2.6, 0.09, 0.2, 0.0, 2.2),
        };
    let len = (RATE * length) as usize;
    let mut left = vec![0f32; len];
    let mut right = vec![0f32; len];
    let mut seed = 0x2545_F491u32;
    let mut noise = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed as f32 / u32::MAX as f32) * 2.0 - 1.0
    };
    let strike = (intro * RATE) as usize;
    // The swell: noise through a filter that opens as it rises.
    if swell > 0.0 {
        let (mut l, mut l2) = (0f32, 0f32);
        for i in 0..strike.min(len) {
            let t = i as f32 / strike as f32;
            let cut = 250.0 * (40.0f32).powf(t);
            let a = 1.0 - (-std::f32::consts::TAU * cut / RATE).exp();
            let n = noise();
            l += a * (n - l);
            l2 += a * (l - l2);
            let v = l2 * t.powi(2) * 0.9 * swell;
            // A rising tone under it.
            let tone = (std::f32::consts::TAU * (220.0 + 440.0 * t * t) * i as f32 / RATE).sin()
                * 0.08
                * swell
                * t.powi(3);
            left[i] += v + tone;
            right[i] += -v * 0.6 + l * 0.2 * t * t * swell + tone;
        }
    }
    // The strike: a low thump falling in pitch, with a click.
    if thump > 0.0 {
        let mut phase = 0f32;
        for i in strike..len {
            let t = (i - strike) as f32 / RATE;
            let f = 42.0 + 50.0 * (-t * 12.0).exp();
            phase += std::f32::consts::TAU * f / RATE;
            let v = phase.sin() * (-t * 3.5).exp() * 0.9 * thump
                + noise() * (-t * 90.0).exp() * 0.25 * thump;
            left[i] += v;
            right[i] += v;
        }
    }
    // The bells, each a little apart in time and in the two ears.
    for (n, &freq) in notes.iter().enumerate() {
        let at = strike + (n as f32 * stagger * RATE) as usize;
        let gain =
            0.32 / (notes.len() as f32).sqrt() * if n == 0 && notes.len() > 4 { 1.4 } else { 1.0 };
        let pan = if notes.len() > 1 {
            n as f32 / (notes.len() - 1) as f32 - 0.5
        } else {
            0.0
        };
        for i in at..len {
            let t = (i - at) as f32 / RATE;
            let attack = (t / 0.006).min(1.0);
            let mut v = 0.0;
            for (m, g) in [(1.0f32, 1.0f32), (2.0, 0.28), (3.01, 0.12), (4.2, 0.05)] {
                v += g
                    * (std::f32::consts::TAU * freq * m * t).sin()
                    * (-t * decay * m.sqrt()).exp();
            }
            // A slow shimmer on the high ones.
            v *= 1.0 + 0.12 * (std::f32::consts::TAU * 5.5 * t).sin() * (freq / 1500.0).min(1.0);
            let v = v * attack * gain;
            left[i] += v * (0.5 - pan * 0.6);
            right[i] += v * (0.5 + pan * 0.6);
        }
    }
    // A small room: four combs and an all-pass per side, set apart.
    let room = |dry: &[f32], delays: [usize; 4]| -> Vec<f32> {
        let mut out = dry.to_vec();
        let mut wet = vec![0f32; dry.len()];
        for d in delays {
            let mut buf = vec![0f32; dry.len()];
            for i in 0..dry.len() {
                let back = if i >= d { buf[i - d] } else { 0.0 };
                buf[i] = dry[i] + back * 0.78;
                wet[i] += buf[i] * 0.06;
            }
        }
        let ap = 556;
        let mut y = vec![0f32; dry.len()];
        for i in 0..dry.len() {
            let x_d = if i >= ap { wet[i - ap] } else { 0.0 };
            let y_d = if i >= ap { y[i - ap] } else { 0.0 };
            y[i] = -0.5 * wet[i] + x_d + 0.5 * y_d;
        }
        for (o, w) in out.iter_mut().zip(y) {
            *o += w;
        }
        out
    };
    let left = room(&left, [1557, 1617, 1491, 1422]);
    let right = room(&right, [1277, 1356, 1188, 1116]);
    let peak = left
        .iter()
        .chain(&right)
        .fold(0f32, |m, v| m.max(v.abs()))
        .max(1e-3);
    // A short fade at the end.
    let fade = (RATE * 0.3) as usize;
    let samples: Vec<f32> = (0..len)
        .flat_map(|i| {
            let end = ((len - i) as f32 / fade as f32).min(1.0);
            [left[i] / peak * 0.6 * end, right[i] / peak * 0.6 * end]
        })
        .collect();
    wav(48_000, 2, &samples)
}

/// A badge notice's sound: the user's own file for its kind
/// (`achievement.wav`, `achievement-rare.wav` for rare and gold,
/// `achievement-platinum.wav`) if there is one, else the one made here.
fn badge_sound(kind: Kind) -> &'static [u8] {
    static SOUNDS: [OnceLock<Vec<u8>>; 6] = [const { OnceLock::new() }; 6];
    let (slot, file) = match kind {
        Kind::Common => (0, SOUND_FILE),
        Kind::Secret => (1, SOUND_FILE),
        Kind::Rare => (2, RARE_SOUND_FILE),
        Kind::Silver => (3, SOUND_FILE),
        Kind::Gold => (4, RARE_SOUND_FILE),
        Kind::Platinum | Kind::Progress => (5, PLATINUM_SOUND_FILE),
    };
    SOUNDS[slot].get_or_init(|| {
        path_of(file)
            .and_then(|p| std::fs::read(p).ok())
            .filter(|b| is_wav(b))
            .unwrap_or_else(|| synth(kind))
    })
}

fn play_badge_sound(kind: Kind) {
    const SND_ASYNC: u32 = 0x0001;
    const SND_NODEFAULT: u32 = 0x0002;
    const SND_MEMORY: u32 = 0x0004;
    let sound = badge_sound(kind);
    if !is_wav(sound) {
        return;
    }
    // SAFETY: a WAV in memory that lives as long as the process.
    unsafe {
        PlaySoundW(
            sound.as_ptr().cast(),
            0,
            SND_ASYNC | SND_NODEFAULT | SND_MEMORY,
        )
    };
}

/// The notice's sound (0: an unlock, 1: a rare or gold one, 2: the
/// platinum one): the user's own `achievement.wav`,
/// `achievement-rare.wav` or `achievement-platinum.wav` if there is one,
/// else the built-in one.
fn sound(which: usize) -> &'static [u8] {
    static SOUNDS: [OnceLock<Option<Vec<u8>>>; 3] =
        [OnceLock::new(), OnceLock::new(), OnceLock::new()];
    let which = which.min(2);
    let (file, built_in): (_, fn() -> &'static [u8]) = match which {
        2 => (PLATINUM_SOUND_FILE, platinum_chime),
        1 => (RARE_SOUND_FILE, rare_chime),
        _ => (SOUND_FILE, chime),
    };
    SOUNDS[which]
        .get_or_init(|| {
            let path = path_of(file)?;
            let bytes = std::fs::read(&path).ok()?;
            if is_wav(&bytes) {
                tracing::info!(path = %path.display(), "achievements: the user's sound is used");
                Some(bytes)
            } else {
                tracing::warn!(path = %path.display(), "achievements: not a WAV file; the chime is used");
                None
            }
        })
        .as_deref()
        .unwrap_or_else(built_in)
}

fn play_sound(which: usize) {
    const SND_ASYNC: u32 = 0x0001;
    const SND_NODEFAULT: u32 = 0x0002;
    const SND_MEMORY: u32 = 0x0004;
    let sound = sound(which);
    if !is_wav(sound) {
        return;
    }
    // SAFETY: a WAV in memory that lives as long as the process.
    unsafe {
        PlaySoundW(
            sound.as_ptr().cast(),
            0,
            SND_ASYNC | SND_NODEFAULT | SND_MEMORY,
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As the title sends it (the user and service ids changed).
    const URL: &str = "https://achievements.xboxlive.com/users/xuid(1234)/achievements/00000000-0000-0000-0000-000000000000/update";

    fn u(pairs: &[(u32, u8)]) -> Update {
        pairs.iter().copied().collect()
    }

    #[test]
    fn only_post_to_the_update_endpoint() {
        assert!(is_update("POST", URL));
        assert!(is_update(
            "POST",
            &URL.replace(
                "https://achievements.xboxlive.com",
                "HTTPS://Achievements.XboxLive.com"
            )
        ));
        assert!(is_update("POST", &URL.replace(".com/", ".com:443/")));
        assert!(!is_update("GET", URL));
        assert!(!is_update("post", URL));
        assert!(!is_update("POST", &format!("{URL}?x=1")));
        assert!(!is_update("POST", &URL.replace("/update", "/UPDATE")));
        assert!(!is_update("POST", &URL.replace("https", "http")));
        assert!(!is_update("POST", &URL.replace(".com/", ".com:8443/")));
        assert!(!is_update(
            "POST",
            &URL.replace(
                "achievements.xboxlive.com",
                "achievements.xboxlive.com.evil.example"
            )
        ));
        assert!(!is_update(
            "POST",
            "https://evil.example/achievements.xboxlive.com/users/x/achievements/y/update"
        ));
        assert!(!is_update(
            "POST",
            "https://achievements.xboxlive.com/users//achievements/y/update"
        ));
        assert!(!is_update("POST", ""));
        assert!(!is_update("POST", "https://é"));
    }

    #[test]
    fn the_title_body() {
        let body = br#"{"action":"progressUpdate","serviceConfigId":"00000000-0000-0000-0000-000000000000","titleId":1,"userId":"1234","achievements":[{"id":"3","percentComplete":100}]}"#;
        assert_eq!(parse_update(body), Some(u(&[(3, 100)])));
        assert_eq!(
            parse_update(b"{\"achievements\":[{\"id\":\"3\",\"percentComplete\":100}]}\0"),
            Some(u(&[(3, 100)]))
        );
    }

    #[test]
    fn bad_items_are_skipped_and_percent_clamped() {
        let body = br#"{"achievements":[
            {"id":"x","percentComplete":100},{"id":"-1","percentComplete":100},{"id":"4"},
            {"id":"10","percentComplete":-5},{"id":"5","percentComplete":250},{"id":"6","percentComplete":99.9},
            {"id": 9 ,"percentComplete":1e2},{"id":"8","percentComplete":100},{"id":"8","percentComplete":30},[1],null
        ]}"#;
        assert_eq!(
            parse_update(body),
            Some(u(&[(5, 100), (6, 99), (8, 100), (9, 100)]))
        );
    }

    #[test]
    fn malformed_bodies_are_refused() {
        for body in [
            &br#"{"achievements":[{"id":"1","percentComplete":100}"#[..],
            br#"{"achievements":[{"id":"1","percentComplete":100}]} x"#,
            br#"{"achievements":[{"id":"1","percentComplete":01}]}"#,
            br#"{"other":[{"id":"1","percentComplete":100}]}"#,
            b"{\"achievements\":[\xff]}",
            b"",
        ] {
            assert_eq!(
                parse_update(body),
                None,
                "{}",
                String::from_utf8_lossy(body)
            );
        }
        let deep = format!(
            r#"{{"achievements":[],"x":{}{}}}"#,
            "[".repeat(100),
            "]".repeat(100)
        );
        assert_eq!(parse_update(deep.as_bytes()), None);
    }

    #[test]
    fn merge_keeps_the_maximum_and_the_first_unlock_time() {
        let mut kept = Progress::new();
        assert_eq!(
            merge(&mut kept, &u(&[(1, 40), (2, 100)]), 1000),
            vec![Raised::Progress(1, 40, 0), Raised::Unlocked(2)]
        );
        // A loaded save reports them again: nothing changes, nothing unlocks twice.
        assert_eq!(merge(&mut kept, &u(&[(1, 30), (2, 100)]), 2000), vec![]);
        assert_eq!(
            kept[&2],
            Got {
                percent: 100,
                when: 1000
            }
        );
        assert_eq!(
            merge(&mut kept, &u(&[(1, 100)]), 3000),
            vec![Raised::Unlocked(1)]
        );
        assert_eq!(
            kept[&1],
            Got {
                percent: 100,
                when: 3000
            }
        );
        // 0% is not worth a line.
        assert_eq!(merge(&mut kept, &u(&[(7, 0)]), 4000), vec![]);
    }

    #[test]
    fn file_round_trip_and_hand_edits() {
        let mut kept = Progress::new();
        kept.insert(
            3,
            Got {
                percent: 100,
                when: 1_796_774_400,
            },
        );
        kept.insert(
            12,
            Got {
                percent: 40,
                when: 0,
            },
        );
        let text = format_file(&kept);
        assert!(text.starts_with('#'));
        assert!(text.ends_with("3\t100\t1796774400\n12\t40\t0\n"));
        assert_eq!(parse_file(&text), Some((kept, 0)));
        // #3313's two columns, hand edits, junk.
        let edited = "\u{FEFF}# x\r\n3 50\r\n\njunk\n3\t100\n4\n5  300 7\n6\t-1\n7 1 2 3\n";
        let (got, skipped) = parse_file(edited).unwrap();
        assert_eq!(skipped, 4);
        assert_eq!(
            got[&3],
            Got {
                percent: 100,
                when: 0
            }
        );
        assert_eq!(
            got[&5],
            Got {
                percent: 100,
                when: 7
            }
        );
        assert_eq!(parse_file("junk\nmore junk\n"), None);
        assert_eq!(parse_file(""), Some((Progress::new(), 0)));
    }

    #[test]
    fn file_write_and_read() {
        let dir = std::env::temp_dir().join(format!("vodka-achievements-{}", std::process::id()));
        let path = dir.join("sub").join(FILE);
        assert_eq!(read_file(&path).unwrap(), Progress::new());
        let mut kept = Progress::new();
        kept.insert(
            1,
            Got {
                percent: 100,
                when: 5,
            },
        );
        write_file(&path, &kept).unwrap();
        assert_eq!(read_file(&path).unwrap(), kept);
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            1
        );
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend("3\t100\r\n".encode_utf16().flat_map(u16::to_le_bytes));
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(read_file(&path).unwrap()[&3].percent, 100);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_and_names() {
        let (c, bad) = parse_config(CONFIG_TEXT);
        assert_eq!(c, Config::default());
        assert!(bad.is_empty(), "{bad:?}");
        let (c, bad) = parse_config(
            "total = 55\nlanguage = PL\npopup = off\nsound=0 ; quiet\npopup_seconds = 99\nkey = F3\n\
             popup_position = bottom\naccent = #ff8800\npad_button = off\nreveal_key = off\nwhat = 1\n",
        );
        assert_eq!(c.total, 55);
        assert_eq!(c.lang, Lang::Pl);
        assert!(!c.popup && !c.sound && !c.pad_button);
        assert_eq!(c.seconds, 6);
        assert_eq!(c.key, Some(0x72));
        assert_eq!(c.position, 2);
        assert_eq!(c.accent, [0xff, 0x88, 0x00]);
        assert_eq!(c.reveal_key, None);
        assert_eq!(bad, vec!["popup_seconds = 99", "what = 1"]);
        assert_eq!(parse_config("key = off").0.key, None);
        assert_eq!(parse_config("language = auto").0.lang, game_lang());
        assert_eq!(lang_of("pl-PL"), Lang::Pl);
        assert_eq!(lang_of("en-US"), Lang::En);
        assert_eq!(lang_of("de-DE"), Lang::En);

        let names = parse_names(
            "# x\n12=Pierwsza\n 3 = Trzecia | Zrób trzecią rzecz. | 20 \n7=Tajna|Opis|ukryte|5|/100\nbad\n5=\n9= | Sam opis\n",
        );
        assert_eq!(names.len(), 4);
        assert_eq!(
            names[&12],
            Entry {
                name: "Pierwsza".into(),
                ..Entry::default()
            }
        );
        assert_eq!(
            names[&3],
            Entry {
                name: "Trzecia".into(),
                detail: "Zrób trzecią rzecz.".into(),
                points: Some(20),
                secret: false,
                goal: None,
                ..Entry::default()
            }
        );
        assert_eq!(
            names[&7],
            Entry {
                name: "Tajna".into(),
                detail: "Opis".into(),
                points: Some(5),
                secret: true,
                goal: Some(100),
                ..Entry::default()
            }
        );
        assert_eq!(names[&9].detail, "Sam opis");
        assert_eq!(progress_text(59, Some(100)), "59/100");
        let tagged = parse_names(
            "27=Calm | Meditate. | 10 | bronze | ~5% | missable\n\
             13=Long | All. | 100 | gold | <1% \n55=Top | | 0 | platinum | rare\n2=Easy | | 20 | 86%\n",
        );
        assert_eq!(tagged[&27].grade, Some(Grade::Bronze));
        assert_eq!(tagged[&27].rarity, Some(500));
        assert!(tagged[&27].missable && tagged[&27].is_rare(1000));
        assert_eq!(tagged[&13].rarity, Some(99));
        assert_eq!(tagged[&13].grade, Some(Grade::Gold));
        assert!(tagged[&55].is_rare(1000) && tagged[&55].rarity.is_none());
        assert!(!tagged[&2].is_rare(1000));
        assert_eq!(tagged[&2].points, Some(20));
        assert_eq!(
            parse_rarity("# share\n1 100%\n13\t0.2\n15 = 3.5%  # note\n55 0.61%\nbad\n"),
            BTreeMap::from([(1, 10000), (13, 20), (15, 350), (55, 61)])
        );
        assert_eq!(share_text(4300), "43%");
        assert_eq!(share_text(350), "3.5%");
        assert_eq!(share_text(61), "0.61%");
        assert_eq!(share_text(5), "0.05%");
        // The built-in table covers GTA VI's 55, each a share.
        let built_in = parse_rarity(built_in_rarity(0x7952_987A).unwrap());
        assert_eq!(built_in.len(), 55);
        assert!(built_in.keys().copied().eq(1..=55));
        assert!(built_in.values().all(|&r| r > 0 && r <= 10_000));
        let shares = BTreeMap::from([
            (
                1,
                Entry {
                    rarity: Some(9952),
                    ..Entry::default()
                },
            ),
            (
                13,
                Entry {
                    rarity: Some(63),
                    ..Entry::default()
                },
            ),
            (7, Entry::default()),
        ]);
        let order = |sort: u8| {
            let mut ids = vec![
                (1, Got::default()),
                (13, Got::default()),
                (7, Got::default()),
            ];
            by_rarity_as(&mut ids, &shares, sort);
            ids.iter().map(|(id, _)| *id).collect::<Vec<_>>()
        };
        assert_eq!(order(1), vec![13, 1, 7]);
        assert_eq!(order(2), vec![1, 13, 7]);
        assert_eq!(order(0), vec![1, 13, 7]);
        assert_eq!(progress_text(12, Some(8)), "1/8");
        assert_eq!(progress_text(59, Some(250)), "~148/250");
        assert_eq!(progress_text(59, None), "59%");
    }

    #[test]
    fn counts_dates_and_words() {
        assert_eq!(count_text(12, 55), "12/55 (22%)");
        assert_eq!(count_text(199, 200), "199/200 (99%)");
        assert_eq!(count_text(55, 55), "55/55 (100%)");
        assert_eq!(count_text(0, 55), "0/55 (0%)");
        assert_eq!(count_text(3, 0), "3");
        assert_eq!(when_text(1_796_774_400, 0, Lang::Pl), "9 gru 2026, 00:00");
        assert_eq!(
            when_text(1_796_774_400 + 3 * 3600 + 7 * 60, 3600, Lang::Pl),
            "9 gru 2026, 04:07"
        );
        assert_eq!(
            when_text(1_796_774_400, -3600, Lang::En),
            "8 Dec 2026, 23:00"
        );
        assert_eq!(civil_from_days(days_from_civil(2024, 2, 29)), (2024, 2, 29));
        assert_eq!(credited(Lang::Pl, 1), "Zaliczono 1 osiągnięcie!");
        assert_eq!(credited(Lang::Pl, 3), "Zaliczono 3 osiągnięcia!");
        assert_eq!(credited(Lang::Pl, 12), "Zaliczono 12 osiągnięć!");
        assert_eq!(credited(Lang::Pl, 22), "Zaliczono 22 osiągnięcia!");
    }

    fn sample() -> (Progress, BTreeMap<u32, Entry>, Config) {
        let mut got = Progress::new();
        got.insert(
            1,
            Got {
                percent: 100,
                when: 100,
            },
        );
        got.insert(
            19,
            Got {
                percent: 100,
                when: 200,
            },
        );
        got.insert(
            34,
            Got {
                percent: 59,
                when: 0,
            },
        );
        got.insert(
            8,
            Got {
                percent: 20,
                when: 0,
            },
        );
        let names = parse_names(
            "1=Raj | Opis | 5\n8=Tajne w toku | x | secret\n40=Zwykła\n41=Tajna | y | secret\n42=Druga tajna | z | secret\n",
        );
        let config = Config {
            total: 55,
            lang: Lang::Pl,
            ..Config::default()
        };
        (got, names, config)
    }

    fn names_of(items: &[Item]) -> Vec<String> {
        items
            .iter()
            .map(|i| match i {
                Item::Heading(s, n) => format!("{s:?} {n}"),
                Item::One { id, .. } => format!("{id}"),
                Item::Fold(n, false) => format!("fold {n}"),
                Item::Fold(n, true) => format!("unfold {n}"),
                Item::Masked { .. } => "?".into(),
                Item::Unnamed(n) => format!("rest {n}"),
                Item::Nothing => "nothing".into(),
                Item::NoMatch => "no match".into(),
            })
            .collect()
    }

    #[test]
    fn items_are_in_order_and_hidden_ones_folded() {
        let (got, names, config) = sample();
        let start = [
            "Unlocked 2",
            "19",
            "1",
            "Locked 50",
            "34",
            "40",
            "rest 48",
            "Hidden 3",
        ];
        let with = |more: &[&str]| -> Vec<String> {
            start.iter().chain(more).map(|s| s.to_string()).collect()
        };
        // Newest unlock first; locked: in progress, then named, then the rest;
        // the secret ones (8 in progress too) folded, masked or shown.
        assert_eq!(
            names_of(&items(&got, &config, &names, &Hidden::Folded)),
            with(&["fold 3"])
        );
        assert_eq!(
            names_of(&items(&got, &config, &names, &masked())),
            with(&["unfold 3", "?", "?", "?"])
        );
        assert_eq!(
            names_of(&items(&got, &config, &names, &all_shown(&names))),
            with(&["unfold 3", "8", "41", "42"])
        );
        assert_eq!(
            names_of(&items(
                &Progress::new(),
                &Config::default(),
                &BTreeMap::new(),
                &Hidden::Folded
            )),
            ["Unlocked 0", "nothing"]
        );
    }

    #[test]
    fn filters_and_the_search_narrow_the_list() {
        let (got, names, config) = sample();
        let all = |hidden: Hidden| items(&got, &config, &names, &hidden);
        let unlocked = narrowed(all(Hidden::Folded), Filter::Unlocked, "");
        assert_eq!(names_of(&unlocked), ["Unlocked 2", "19", "1"]);
        let locked = names_of(&narrowed(all(Hidden::Folded), Filter::Locked, ""));
        assert_eq!(locked[0], "Locked 50");
        assert!(locked.iter().any(|l| l.starts_with("Hidden")));
        assert!(!locked.iter().any(|l| l.starts_with("Unlocked")));
        // Without the marks, in any case; the headings count what is left.
        assert_eq!(
            names_of(&narrowed(all(Hidden::Folded), Filter::All, " ZWYKLA ")),
            ["Locked 1", "40"]
        );
        assert_eq!(
            names_of(&narrowed(all(Hidden::Folded), Filter::All, "opis")),
            ["Unlocked 1", "1"]
        );
        assert_eq!(
            names_of(&narrowed(all(Hidden::Folded), Filter::Unlocked, "zwykła")),
            ["no match"]
        );
        // Hidden ones match only once shown.
        assert_eq!(
            names_of(&narrowed(all(masked()), Filter::All, "tajn")),
            ["no match"]
        );
        let shown = names_of(&narrowed(all(all_shown(&names)), Filter::All, "tajn"));
        assert_eq!(shown, ["Hidden 3", "8", "41", "42"]);
        assert_eq!(Filter::Locked.next(), Filter::Rare);
        assert_eq!(Filter::Rare.next(), Filter::All);
        assert_eq!(Filter::All.prev(), Filter::Rare);
    }

    fn board_of(items: Vec<Item>, hidden: Hidden, selected: usize, size: (f32, f32)) -> Board {
        Board {
            open: true,
            items,
            selected,
            scroll: 0.0,
            hidden,
            filter: Filter::All,
            search: String::new(),
            focus: false,
            all: false,
            keyboard: None,
            cursor: 0,
            pressed: None,
            device: Device::Keys,
            held: 0,
            repeat_at: None,
            size,
        }
    }

    #[test]
    fn the_choice_moves_and_the_list_follows() {
        let (got, names, config) = sample();
        let mut many = names.clone();
        for id in 100..130 {
            many.insert(
                id,
                Entry {
                    name: format!("A{id}"),
                    ..Entry::default()
                },
            );
        }
        let mut b = board_of(
            items(&got, &config, &many, &Hidden::Folded),
            Hidden::Folded,
            0,
            (1920.0, 1080.0),
        );
        b.settle(true);
        // Headings are passed over.
        assert_eq!(b.selected, 1);
        assert!(!b.step(false));
        assert!(b.step(true) && b.step(true));
        assert_eq!(b.selected, 4);
        b.page(true);
        b.settle(true);
        let l = layout(&b.items, b.size);
        let y = l.ys[b.selected];
        assert!(b.scroll > 0.0 && y >= b.scroll && y + 84.0 <= b.scroll + l.view);
        // The card under a point.
        assert_eq!(l.hit(&b.items, l.ys[1] + 10.0), Some(1));
        assert_eq!(l.hit(&b.items, 10.0), None);
    }

    #[test]
    fn hidden_ones_unfold_then_show() {
        let (got, names, config) = sample();
        // (`hide_as` reads the files, which tests have not: the steps by hand.)
        let mut b = board_of(
            items(&got, &config, &names, &Hidden::Folded),
            Hidden::Folded,
            0,
            (1920.0, 1080.0),
        );
        while b.step(true) {}
        assert_eq!(b.items[b.selected].action(), Some(Action::Expand));
        // Listed: the card over them folds them again; each masked one
        // reveals itself alone.
        b.items = items(&got, &config, &names, &masked());
        b.selected = b
            .items
            .iter()
            .position(|i| matches!(i, Item::Fold(_, true)))
            .unwrap();
        assert_eq!(b.items[b.selected].action(), Some(Action::Collapse));
        assert!(b.step(true));
        assert_eq!(b.items[b.selected].action(), Some(Action::Reveal(8)));
        let one = Hidden::Listed([41].into());
        let listed = names_of(&items(&got, &config, &names, &one));
        assert_eq!(listed[listed.len() - 4..], ["unfold 3", "?", "41", "?"]);
        let i = items(&got, &config, &names, &one)
            .iter()
            .position(|i| matches!(i, Item::One { id: 41, .. }))
            .unwrap();
        assert_eq!(
            items(&got, &config, &names, &one)[i].action(),
            Some(Action::Conceal(41))
        );
        // An unlocked secret one is not among them, and folds nothing.
        let unlocked_secret = Item::One {
            id: 1,
            got: Got {
                percent: 100,
                when: 1,
            },
            entry: Some(Entry {
                secret: true,
                ..Entry::default()
            }),
        };
        assert_eq!(unlocked_secret.action(), None);
    }

    fn masked() -> Hidden {
        Hidden::Listed(BTreeSet::new())
    }

    fn all_shown(names: &BTreeMap<u32, Entry>) -> Hidden {
        Hidden::Listed(
            names
                .iter()
                .filter(|(_, e)| e.secret)
                .map(|(id, _)| *id)
                .collect(),
        )
    }

    fn data_for(
        got: &Progress,
        config: &Config,
        names: &BTreeMap<u32, Entry>,
        hidden: Hidden,
        selected: usize,
        device: Device,
        icons: BTreeMap<u32, std::sync::Arc<paint::Icon>>,
    ) -> BoardData {
        let mut b = board_of(
            items(got, config, names, &hidden),
            hidden,
            selected,
            (2560.0 * 1080.0 / 1440.0, 1080.0),
        );
        b.settle(true);
        BoardData {
            items: b.items,
            got: got.clone(),
            config: config.clone(),
            names: names.clone(),
            selected: b.selected,
            scroll: b.scroll,
            filter: Filter::All,
            search: String::new(),
            focus: false,
            all: false,
            keyboard: None,
            cursor: 0,
            pressed: None,
            device,
            icons,
            offset: 3600,
        }
    }

    #[test]
    fn vector_pictures_are_filled_and_lined() {
        use larp_formats::gfx::{Layer, Paint, Picture, Piece};
        let square = |a: f64, b: f64| {
            vec![
                Piece::Line([a, a], [b, a]),
                Piece::Curve([b, a], [b, (a + b) / 2.0], [b, b]),
                Piece::Line([b, b], [a, b]),
                Piece::Line([a, b], [a, a]),
            ]
        };
        let picture = Picture {
            layers: vec![
                Layer {
                    paint: Paint::Solid([255, 0, 0, 255]),
                    width: None,
                    pieces: square(0.0, 1000.0),
                },
                Layer {
                    paint: Paint::Solid([0, 0, 255, 255]),
                    width: Some(100.0),
                    pieces: vec![Piece::Line([0.0, 500.0], [1000.0, 500.0])],
                },
            ],
        };
        let mut c = paint::Canvas::new(40, 40).unwrap();
        c.fill([0, 0, 0]);
        // The line's ends reach 50 twips past the square: 22 pixels wide.
        let w = c.picture(&picture, 10.0, 20.0, 20.0);
        assert!((w - 22.0).abs() < 0.01, "{w}");
        let px = c.finish();
        let at = |x: usize, y: usize| px[y * 40 + x];
        assert_eq!(at(14, 13), [255, 0, 0]);
        assert_eq!(at(25, 27), [255, 0, 0]);
        assert_eq!(at(20, 20), [0, 0, 255]);
        assert_eq!(at(5, 20), [0, 0, 0]);
        assert_eq!(at(35, 13), [0, 0, 0]);
        assert_eq!(at(20, 5), [0, 0, 0]);
    }

    #[test]
    fn pictures_are_painted() {
        let (got, names, config) = sample();
        for h in [720, 1080, 1440, 2160] {
            let w = h * 16 / 9;
            for data in [
                NoticeData {
                    notice: Notice::One(1),
                    config: config.clone(),
                    done: 2,
                    entry: names.get(&1).cloned(),
                    icon: None,
                    platinum: false,
                },
                NoticeData {
                    notice: Notice::One(19),
                    config: config.clone(),
                    done: 2,
                    entry: None,
                    icon: None,
                    platinum: false,
                },
                NoticeData {
                    notice: Notice::Many(12),
                    config: config.clone(),
                    done: 12,
                    entry: None,
                    icon: None,
                    platinum: false,
                },
            ] {
                let image = paint_notice(&data, w, h).expect("a notice");
                assert_eq!(image.pixels.len(), (image.width * image.height) as usize);
                let mask = image.mask.as_ref().unwrap();
                // Round ends: the corners are not drawn, the middle is.
                assert!(
                    !mask[0] && mask[(image.height / 2 * image.width + image.width / 2) as usize]
                );
                assert!(image.width < w / 2);
            }
            for (hidden, device) in [
                (Hidden::Folded, Device::Keys),
                (masked(), Device::Xbox),
                (all_shown(&names), Device::PlayStation),
            ] {
                let icon = std::sync::Arc::new(paint::Icon {
                    w: 2,
                    h: 2,
                    bgra: vec![200; 16],
                });
                let icons = [(1, icon.clone()), (40, icon)].into_iter().collect();
                let data = data_for(&got, &config, &names, hidden, 3, device, icons);
                let image = paint_board(&data, w, h).expect("a page");
                assert!(image.width <= w && image.height <= h);
            }
        }
    }

    #[test]
    fn the_built_in_lists_are_whole() {
        for lang in [Lang::En, Lang::Pl] {
            let list = parse_names(built_in_names(0x7952_987A, lang).unwrap());
            assert_eq!(list.len(), 55, "{lang:?}");
            assert!(list.keys().copied().eq(1..=55));
            assert!(
                list.values()
                    .all(|e| !e.name.is_empty() && e.points.is_some())
            );
            let points: u32 = list.values().filter_map(|e| e.points).sum();
            assert_eq!(points, 1000, "{lang:?}");
        }
        assert_eq!(built_in_names(1, Lang::En), None);
    }

    #[test]
    fn the_chime_is_a_wav() {
        // 48 kHz stereo, 16 bits: 192 000 bytes a second.
        let seconds = |wav: &[u8]| (wav.len() - 44) as f32 / 192_000.0;
        assert!(is_wav(chime()));
        assert!(
            (1.1..1.4).contains(&seconds(chime())),
            "{}",
            seconds(chime())
        );
        assert!(is_wav(platinum_chime()));
        assert!((3.0..3.4).contains(&seconds(platinum_chime())));
        assert!(!is_wav(b"RIFF"));
        assert!(opus_wav(b"OggS").is_empty());
    }

    /// Ctrl+A selects the whole search; a backspace clears it, a
    /// character replaces it.
    #[test]
    fn ctrl_a_selects_the_search() {
        let typed = |text: &str| text.chars().for_each(|c| board_char(c as u32));
        board().open = true;
        typed("napad");
        assert_eq!(board().search, "napad");
        board_char(1);
        assert!(board().all);
        board_char(8);
        assert_eq!(board().search, "");
        assert!(!board().all);
        typed("raj");
        board_char(1);
        typed("x");
        assert_eq!(board().search, "x");
        board_char(1);
        board_char(0x7F);
        assert_eq!(board().search, "");
        // Nothing to select in an empty search.
        board_char(1);
        assert!(!board().all);
        board().open = false;
    }

    #[test]
    fn the_on_screen_keyboard_types() {
        let mut b = board_of(Vec::new(), Hidden::Folded, 0, (1920.0, 1080.0));
        let osk = |b: &Board| b.keyboard.unwrap();
        // A button (`bit`) pressed on the keyboard as it is.
        let on = |b: &mut Board, bit: u32| {
            let o = b.keyboard.unwrap();
            keyboard_input(b, o, bit, bit);
        };
        b.keyboard = Some(Osk::new());
        assert_eq!(osk(&b).key().0, OskKey::Char('q'));
        // Q, then right to W, and down to the row under it (S).
        on(&mut b, NAV_CONFIRM);
        on(&mut b, NAV_RIGHT);
        on(&mut b, NAV_DOWN);
        on(&mut b, NAV_CONFIRM);
        assert_eq!(b.search, "qs");
        // The cursor back one, capitals, and A typed before the S.
        on(&mut b, NAV_FILTER_BACK);
        on(&mut b, NAV_CAPS);
        on(&mut b, NAV_LEFT);
        assert_eq!(osk(&b).key().0, OskKey::Char('A'));
        on(&mut b, NAV_CONFIRM);
        assert_eq!((b.search.as_str(), b.cursor), ("qAs", 2));
        // Erasing takes out the one before the cursor; the space types.
        on(&mut b, NAV_ERASE);
        on(&mut b, NAV_SEARCH);
        assert_eq!(b.search, "q s");
        // Left from the first letter is the side's tall key (the
        // symbols), and the accents type Polish letters.
        on(&mut b, NAV_LEFT);
        assert_eq!(osk(&b).key().0, OskKey::Symbols);
        on(&mut b, NAV_PAGE_DOWN);
        on(&mut b, NAV_CAPS);
        assert_eq!(osk(&b).key_at(0, 1).0, OskKey::Char('ą'));
        // Down from the letters to the wide bottom keys, across them.
        let mut o = osk(&b);
        o.row = 3;
        o.col = 2;
        o.step(1, 0);
        assert_eq!(o.key().0, OskKey::Backspace);
        o.step(0, 1);
        assert_eq!(o.key().0, OskKey::Space);
        o.step(0, 1);
        assert_eq!(o.key().0, OskKey::Done);
        // Done, and going back, put it away.
        on(&mut b, NAV_MENU);
        assert_eq!(b.keyboard, None);
        b.keyboard = Some(Osk::new());
        on(&mut b, NAV_BACK);
        assert_eq!((b.keyboard, b.search.as_str()), (None, "q s"));
    }

    #[test]
    fn the_light_runs_around_the_edge() {
        let (w, h) = (300u32, 60u32);
        let edge = edge_pixels(w, h, 12.0, 4.0);
        // Only near the edge, and once around: the top's middle comes
        // before the right side's, and the left side's last.
        let at = |x: u32, y: u32| {
            edge.iter()
                .find(|e| e.0 == (y * w + x) as usize)
                .map(|e| e.1)
        };
        assert!(at(150, 30).is_none());
        let (top, right, bottom, left) = (
            at(150, 0).unwrap(),
            at(299, 30).unwrap(),
            at(150, 59).unwrap(),
            at(0, 30).unwrap(),
        );
        assert!(
            top < right && right < bottom && bottom < left,
            "{top} {right} {bottom} {left}"
        );
        let mut pixels = vec![[0u8; 3]; (w * h) as usize];
        with_light(&mut pixels, &edge, top, 1);
        assert!(pixels[150][0] > 150);
        assert_eq!(pixels[(30 * w + 299) as usize], [0, 0, 0]);
    }

    /// Writes the pictures as PNG files into `VODKA_ACHIEVEMENTS_PREVIEW`
    /// (a folder), over a grey ground where they are not drawn, to look at.
    #[test]
    #[ignore]
    fn preview() {
        let Some(dir) = std::env::var_os("VODKA_ACHIEVEMENTS_PREVIEW") else {
            return;
        };
        // The game's button pictures, if given: its icon movie (xbox.gfx)
        // and VODKA's PlayStation redraw of it (playstation.gfx).
        if let Some(from) = std::env::var_os("VODKA_ACHIEVEMENTS_PREVIEW_PROMPTS") {
            let from = std::path::PathBuf::from(from);
            let mut known = PICTURES.lock().unwrap();
            for (name, playstation) in [("xbox.gfx", false), ("playstation.gfx", true)] {
                let Ok(movie) = std::fs::read(from.join(name)) else {
                    continue;
                };
                let movie = larp_formats::gfx::Movie::parse(&movie).expect(name);
                for number in [10, 30, 31, 34, 36] {
                    let class = format!("platform_xbsx.input_icons.Main_Button_{number}");
                    match movie.picture(class.as_bytes()) {
                        Some(p) => known.push(((playstation, number), Arc::new(p))),
                        None => eprintln!("{name}: icon {number} not read"),
                    }
                }
            }
        }
        let dir = std::path::PathBuf::from(dir);
        std::fs::write(dir.join("chime.wav"), chime()).unwrap();
        fn png(path: &std::path::Path, w: u32, h: u32, rgb: &[[u8; 3]]) {
            fn crc(data: &[u8]) -> u32 {
                let mut c = 0xFFFF_FFFFu32;
                for &b in data {
                    c ^= u32::from(b);
                    for _ in 0..8 {
                        c = if c & 1 != 0 {
                            0xEDB8_8320 ^ (c >> 1)
                        } else {
                            c >> 1
                        };
                    }
                }
                !c
            }
            let mut raw = Vec::new();
            for y in 0..h as usize {
                raw.push(0u8);
                for p in &rgb[y * w as usize..(y + 1) * w as usize] {
                    raw.extend_from_slice(p);
                }
            }
            let mut z = vec![0x78, 0x01];
            for (i, block) in raw.chunks(65_535).enumerate() {
                let last = (i + 1) * 65_535 >= raw.len();
                z.push(u8::from(last));
                z.extend((block.len() as u16).to_le_bytes());
                z.extend((!(block.len() as u16)).to_le_bytes());
                z.extend_from_slice(block);
            }
            let (mut a, mut b) = (1u32, 0u32);
            for &x in &raw {
                a = (a + u32::from(x)) % 65_521;
                b = (b + a) % 65_521;
            }
            z.extend(((b << 16) | a).to_be_bytes());
            let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
            let mut chunk = |kind: &[u8], data: &[u8]| {
                out.extend((data.len() as u32).to_be_bytes());
                let mut c = kind.to_vec();
                c.extend_from_slice(data);
                out.extend_from_slice(&c);
                out.extend(crc(&c).to_be_bytes());
            };
            let mut ihdr = Vec::new();
            ihdr.extend(w.to_be_bytes());
            ihdr.extend(h.to_be_bytes());
            ihdr.extend([8, 2, 0, 0, 0]);
            chunk(b"IHDR", &ihdr);
            chunk(b"IDAT", &z);
            chunk(b"IEND", &[]);
            std::fs::write(path, out).unwrap();
        }
        let shown = |image: &larp_gpu::overlay::Image| -> Vec<[u8; 3]> {
            image
                .pixels
                .iter()
                .enumerate()
                .map(|(i, &p)| {
                    if image.mask.as_ref().is_none_or(|m| m[i]) {
                        p
                    } else {
                        [96, 120, 140]
                    }
                })
                .collect()
        };
        let (got, names, config) = sample();
        // The notices too from VODKA_ACHIEVEMENTS_PREVIEW_FROM's names and
        // settings, if given.
        let (names, config) = match std::env::var_os("VODKA_ACHIEVEMENTS_PREVIEW_FROM") {
            Some(from) => {
                let from = std::path::PathBuf::from(from);
                let read = |n: &str| decode(&std::fs::read(from.join(n)).unwrap());
                let mut c = parse_config(&read(CONFIG_FILE)).0;
                c.total = c.total.max(config.total);
                (parse_names(&read(NAMES_FILE)), c)
            }
            None => (names, config),
        };
        let (w, h) = (2560, 1440);
        for (name, data) in [
            (
                "notice-one",
                NoticeData {
                    notice: Notice::One(1),
                    config: config.clone(),
                    done: 2,
                    entry: names.get(&1).cloned(),
                    icon: std::env::var_os("VODKA_ACHIEVEMENTS_PREVIEW_FROM").and_then(|from| {
                        icons_in(
                            &std::path::PathBuf::from(from).join(ICONS_DIR),
                            std::iter::once(1),
                        )
                        .remove(&1)
                    }),
                    platinum: false,
                },
            ),
            (
                "notice-number",
                NoticeData {
                    notice: Notice::One(19),
                    config: config.clone(),
                    done: 2,
                    entry: None,
                    icon: None,
                    platinum: false,
                },
            ),
            (
                "notice-many",
                NoticeData {
                    notice: Notice::Many(12),
                    config: config.clone(),
                    done: 12,
                    entry: None,
                    icon: None,
                    platinum: false,
                },
            ),
            (
                "notice-platinum",
                NoticeData {
                    notice: Notice::One(55),
                    config: config.clone(),
                    done: 55,
                    entry: names.get(&55).cloned().or(Some(Entry {
                        name: "Vice ma swoją cenę!".into(),
                        points: Some(0),
                        ..Entry::default()
                    })),
                    icon: std::env::var_os("VODKA_ACHIEVEMENTS_PREVIEW_FROM").and_then(|from| {
                        icons_in(
                            &std::path::PathBuf::from(from).join(ICONS_DIR),
                            std::iter::once(55),
                        )
                        .remove(&55)
                    }),
                    platinum: true,
                },
            ),
        ] {
            let mut image = paint_notice(&data, w, h).unwrap();
            // As a frame of its light shows it.
            let k = scale(h);
            let edge = edge_pixels(image.width, image.height, NOTICE_RADIUS * k, 7.0 * k);
            with_light(
                &mut image.pixels,
                &edge,
                0.12,
                if data.platinum { 2 } else { 1 },
            );
            png(
                &dir.join(format!("{name}.png")),
                image.width,
                image.height,
                &shown(&image),
            );
        }
        // The badge notices, one of each kind, in English.
        {
            let en = parse_names(built_in_names(0x7952_987A, Lang::En).unwrap());
            let config = Config {
                lang: Lang::En,
                total: 55,
                style: NoticeStyle::Badge,
                ..config.clone()
            };
            let with = |id: u32, share: u16| {
                let mut e = en.get(&id).cloned().unwrap_or_default();
                e.rarity = Some(share);
                Some(e)
            };
            for (name, id, share, done, platinum) in [
                ("badge-common", 19, 4300, 2, false),
                ("badge-secret", 1, 9952, 1, false),
                ("badge-rare", 27, 872, 14, false),
                ("badge-silver", 39, 1200, 20, false),
                ("badge-gold", 13, 63, 54, false),
                ("badge-platinum", 55, 61, 55, true),
            ] {
                let data = NoticeData {
                    notice: Notice::One(id),
                    config: config.clone(),
                    done,
                    entry: with(id, share),
                    icon: None,
                    platinum,
                };
                let BadgeArt {
                    mut image, edge, ..
                } = paint_badge_notice(&data, h, 1).unwrap();
                with_light(&mut image.pixels, &edge, 0.12, if platinum { 2 } else { 1 });
                png(
                    &dir.join(format!("{name}.png")),
                    image.width,
                    image.height,
                    &shown(&image),
                );
                let page2 = paint_badge_notice(&data, h, 2).unwrap().image;
                png(
                    &dir.join(format!("{name}-2.png")),
                    page2.width,
                    page2.height,
                    &shown(&page2),
                );
            }
        }
        // With VODKA_ACHIEVEMENTS_PREVIEW_MOTION set, each kind's notice as
        // raw frames (RGB, 30 a second, `<kind>.rgb` with its size in
        // `<kind>.txt`) and its sound (`<kind>.wav`), for a video.
        if std::env::var_os("VODKA_ACHIEVEMENTS_PREVIEW_MOTION").is_some() {
            let en = parse_names(built_in_names(0x7952_987A, Lang::En).unwrap());
            let config = Config {
                lang: Lang::En,
                total: 55,
                style: NoticeStyle::Badge,
                seconds: 5,
                ..config.clone()
            };
            let h = 1080;
            for (name, kind, id, share, done, platinum) in [
                ("common", Kind::Common, 19, 4300, 2, false),
                ("secret", Kind::Secret, 1, 9952, 1, false),
                ("rare", Kind::Rare, 27, 872, 14, false),
                ("silver", Kind::Silver, 39, 1200, 20, false),
                ("gold", Kind::Gold, 13, 63, 54, false),
                ("platinum", Kind::Platinum, 55, 61, 55, true),
            ] {
                let mut e = en.get(&id).cloned().unwrap_or_default();
                e.rarity = Some(share);
                let data = NoticeData {
                    notice: Notice::One(id),
                    config: config.clone(),
                    done,
                    entry: Some(e),
                    icon: None,
                    platinum,
                };
                assert_eq!(
                    Kind::of(data.entry.as_ref(), platinum, config.rare_below),
                    kind
                );
                let a = paint_badge_notice(&data, h, 1).unwrap();
                let b = paint_badge_notice(&data, h, 2);
                let bare = paint_badge_notice(&data, h, 0).unwrap();
                let (intro, spin) = intro_of(kind);
                let hold = (config.seconds + kind.longer()) as f32;
                let total = badge_total(intro, hold) + 0.4;
                let dot = paint::mix(kind.bar().0, [255, 255, 255], 0.1);
                let mut raw = Vec::new();
                let frames = (total * 30.0) as u32;
                for i in 0..frames {
                    let t = i as f32 / 30.0;
                    let f = frame_at(t, intro, spin, hold, b.is_some());
                    let image = compose(
                        &a,
                        b.as_ref(),
                        &bare,
                        &f,
                        dot,
                        (t / 1.8).rem_euclid(1.0),
                        if platinum { 2 } else { 1 },
                        t,
                        1.0,
                    );
                    for (j, p) in image.pixels.iter().enumerate() {
                        let shown = image.mask.as_ref().is_none_or(|m| m[j]);
                        raw.extend_from_slice(if shown { p } else { &[18, 20, 26] });
                    }
                }
                std::fs::write(dir.join(format!("{name}.rgb")), raw).unwrap();
                std::fs::write(
                    dir.join(format!("{name}.txt")),
                    format!("{}x{} {frames}", a.image.width, a.image.height),
                )
                .unwrap();
                std::fs::write(dir.join(format!("{name}.wav")), synth(kind)).unwrap();
            }
        }
        // The page from the files in VODKA_ACHIEVEMENTS_PREVIEW_FROM (a title's
        // data folder), if given; else the sample.
        let (got, names, config) = match std::env::var_os("VODKA_ACHIEVEMENTS_PREVIEW_FROM") {
            Some(from) => {
                let from = std::path::PathBuf::from(from);
                let read = |n: &str| decode(&std::fs::read(from.join(n)).unwrap());
                let got = parse_file(&read(FILE)).unwrap().0;
                let names = parse_names(&read(NAMES_FILE));
                let config = parse_config(&read(CONFIG_FILE)).0;
                (got, names, config)
            }
            None => (got, names, config),
        };
        let icons = std::env::var_os("VODKA_ACHIEVEMENTS_PREVIEW_FROM")
            .map(|from| icons_in(&std::path::PathBuf::from(from).join(ICONS_DIR), 1..=200))
            .unwrap_or_default();
        let fold = items(&got, &config, &names, &Hidden::Folded).len() - 1;
        let first_masked = items(&got, &config, &names, &masked())
            .iter()
            .position(|i| matches!(i, Item::Masked { .. }))
            .unwrap_or(0);
        // English, from the English names' file if there is one.
        let english = std::env::var_os("VODKA_ACHIEVEMENTS_PREVIEW_FROM")
            .and_then(|from| {
                std::fs::read(std::path::PathBuf::from(from).join(names_file_for(Lang::En))).ok()
            })
            .map(|b| parse_names(&decode(&b)));
        if let Some(en) = &english {
            let config = Config {
                lang: Lang::En,
                ..config.clone()
            };
            let data = data_for(
                &got,
                &config,
                en,
                Hidden::Folded,
                1,
                Device::Xbox,
                icons.clone(),
            );
            let image = paint_board(&data, w, h).unwrap();
            png(
                &dir.join("page-en.png"),
                image.width,
                image.height,
                &shown(&image),
            );
        }
        for (name, hidden, selected, device) in [
            ("page", Hidden::Folded, 1, Device::Keys),
            ("page-fold", Hidden::Folded, fold, Device::Xbox),
            ("page-masked", masked(), first_masked, Device::PlayStation),
            ("page-shown", all_shown(&names), first_masked, Device::Xbox),
        ] {
            let data = data_for(
                &got,
                &config,
                &names,
                hidden,
                selected,
                device,
                icons.clone(),
            );
            let image = paint_board(&data, w, h).unwrap();
            png(
                &dir.join(format!("{name}.png")),
                image.width,
                image.height,
                &shown(&image),
            );
        }
        for (name, filter, search, device) in [
            ("page-filter", Filter::Locked, "", Device::PlayStation),
            ("page-search", Filter::All, "napad", Device::Keys),
            ("page-search-clicked", Filter::All, "", Device::Keys),
            ("page-search-all", Filter::All, "napad", Device::Keys),
            ("page-nothing", Filter::All, "qqq", Device::Xbox),
            ("page-keyboard", Filter::All, "raj", Device::PlayStation),
            ("page-keyboard-xbox", Filter::All, "raj", Device::Xbox),
        ] {
            // English words for an English page.
            let search = match (config.lang, search) {
                (Lang::En, "napad") => "rob",
                (Lang::En, "raj") => "par",
                _ => search,
            };
            let mut data = data_for(
                &got,
                &config,
                &names,
                Hidden::Folded,
                0,
                device,
                icons.clone(),
            );
            data.items = narrowed(data.items, filter, search);
            data.filter = filter;
            data.search = search.to_string();
            if name.starts_with("page-keyboard") {
                data.keyboard = Some(Osk {
                    row: 2,
                    col: 4,
                    ..Osk::new()
                });
                data.cursor = 2;
                data.pressed = Some(Press::Key(0, 0));
            }
            data.focus = name.starts_with("page-search-");
            data.all = name == "page-search-all";
            if name == "page-filter" {
                data.pressed = Some(Press::Filter);
            }
            data.selected = data.items.iter().position(Item::selectable).unwrap_or(0);
            data.scroll = 0.0;
            let image = paint_board(&data, w, h).unwrap();
            png(
                &dir.join(format!("{name}.png")),
                image.width,
                image.height,
                &shown(&image),
            );
        }
    }
}
