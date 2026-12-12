//! Discord Rich Presence: what is played, shown in the player's Discord
//! profile through the Discord app on this PC ([`ipc`]).
//!
//! The settings (`discord_*` in the settings file, the menu's Discord page,
//! `crate::settings`) reach [`set_enabled`], [`set_line`], [`set_timer`]
//! and [`set_texts`]; the game's presence fields reach [`presence_changed`]
//! from the hook at the title's presence handler (`apps/larp` `hooks.rs`,
//! `larp_game::hooks::Presence`). One thread of ours ([`start`]) connects,
//! sends the presence when it changes (at most once in 4 seconds, Discord's
//! rate), notices a Discord that went away and tries again every 15
//! seconds. Nothing here waits on the game's threads.

mod ipc;
mod learn;
mod names;
mod payload;

pub use learn::{on as learning, set as set_learn, status as learn_status, text as ui_text};

/// Times the title's presence handler ran, for the log.
static PRESENCE_CALLS: AtomicU64 = AtomicU64::new(0);

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use larp_game::hooks::{PRESENCE_ACTIVITY, PRESENCE_CHAPTER, PRESENCE_CHARACTER, PRESENCE_GAME_TYPE, PRESENCE_REGION};
pub use payload::Line;

/// The Discord application this layer shows as: Grand Theft Auto VI
/// itself (Discord's detectable games), so the presence is the game's own:
/// its name, picture and game profile.
pub const CLIENT_ID: &str = "1445160676522856458";
/// Between tries to reach Discord.
const RETRY: Duration = Duration::from_secs(15);
/// Between two presences sent: Discord takes 5 in 20 seconds.
const LEAST_BETWEEN: Duration = Duration::from_secs(4);
const TICK: Duration = Duration::from_millis(500);

static CONFIG: Mutex<Option<payload::Config>> = Mutex::new(None);
/// Bumped at every change of the settings or of a field.
static VERSION: AtomicU64 = AtomicU64::new(1);
static STATUS: Mutex<String> = Mutex::new(String::new());
static STARTED: AtomicBool = AtomicBool::new(false);
/// The layer's start, in seconds since 1970: the timer's start.
static START: OnceLock<i64> = OnceLock::new();
/// The game's fields, by number: bit 32 set when reported, the hash below.
static FIELDS: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
/// The names of the fields as last resolved, for the menu's status.
static SHOWN: Mutex<payload::Info> =
    Mutex::new(payload::Info { district: None, mission: None, chapter: None, character: None, status: None });
/// The game's status as last seen (`payload::status`), for the menu.
static GAME_STATUS: Mutex<Option<String>> = Mutex::new(None);

fn config() -> std::sync::MutexGuard<'static, Option<payload::Config>> {
    CONFIG.lock().unwrap_or_else(|e| e.into_inner())
}

fn change(f: impl FnOnce(&mut payload::Config)) {
    let mut c = config();
    let mut new = c.clone().unwrap_or_default();
    f(&mut new);
    if c.as_ref() != Some(&new) {
        *c = Some(new);
        VERSION.fetch_add(1, Ordering::Release);
    }
}

pub fn set_enabled(on: bool) {
    change(|c| c.enabled = on);
}

/// What the first line (`second` false) or the second shows.
pub fn set_line(second: bool, line: Line) {
    change(|c| if second { c.state = line } else { c.details = line });
}

pub fn set_timer(on: bool) {
    change(|c| c.timer = on);
}

/// Whether the presence carries the GitHub button.
pub fn set_buttons(on: bool) {
    // The button was taken out of the presence: only the title shows.
    let _ = on;
}

/// Whether the game's status goes after the second line.
pub fn set_status_shown(on: bool) {
    change(|c| c.status = on);
}

/// The game's status as the layer sees it, a line for the menu.
pub fn game_status() -> String {
    match GAME_STATUS.lock().unwrap_or_else(|e| e.into_inner()).as_deref() {
        Some(s) => format!("Now: {s}"),
        None => "Now: playing (nothing shown)".to_owned(),
    }
}

/// What the layer sees of the game now.
fn seen() -> payload::Seen {
    let now = larp_gpu::activity::now();
    let ms = |d: Option<Duration>| d.map(|d| d.as_millis() as u64);
    payload::Seen {
        shaders: now.shaders,
        since_present: ms(now.since_present),
        since_world: ms(now.since_world),
        in_front: in_front(),
    }
}

/// Whether the window in front is one of this process's.
fn in_front() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    // SAFETY: plain queries; a null window gives process 0.
    unsafe {
        let window = GetForegroundWindow();
        if window.is_null() {
            return false;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(window, &mut pid);
        pid == std::process::id()
    }
}

/// The free texts: the custom first and second line and the large
/// picture's key (`None`: the default picture).
pub fn set_texts(details: &str, state: &str, image: Option<&str>) {
    change(|c| {
        c.details_text = details.to_owned();
        c.state_text = state.to_owned();
        c.image = image.unwrap_or(payload::DEFAULT_IMAGE).to_owned();
    });
}

/// At the entry of the title's presence handler: the fields it is given.
///
/// # Safety
/// `data` is null or the handler's field block, 0x100 bytes readable
/// (`larp_game::hooks::Presence::changed`).
pub unsafe fn presence_changed(data: *const u8) {
    if PRESENCE_CALLS.fetch_add(1, Ordering::Relaxed) == 0 {
        VERSION.fetch_add(1, Ordering::Release);
    }
    if data.is_null() {
        return;
    }
    let mut block = [0u8; 0x100];
    // SAFETY: the caller's block.
    unsafe { std::ptr::copy_nonoverlapping(data, block.as_mut_ptr(), block.len()) };
    let mut changed = false;
    for (field, hash) in fields(&block) {
        let v = (1u64 << 32) | u64::from(hash);
        changed |= FIELDS[field as usize].swap(v, Ordering::AcqRel) != v;
    }
    if changed {
        VERSION.fetch_add(1, Ordering::Release);
    }
}

/// The five presence fields set in a field block, with their hashes.
fn fields(block: &[u8; 0x100]) -> impl Iterator<Item = (u32, u32)> + '_ {
    let rd32 = |at: usize| u32::from_le_bytes(block[at..at + 4].try_into().unwrap());
    let count = rd32(0) as i32;
    let mask = u64::from_le_bytes(block[4..12].try_into().unwrap());
    let mut at = 0xC;
    let mut i = 0;
    std::iter::from_fn(move || {
        while i < count.clamp(0, 64) {
            let index = i;
            i += 1;
            if at + 4 > block.len() {
                return None;
            }
            let header = rd32(at);
            let size = match header >> 28 {
                0 | 1 | 5 => 4,
                2 | 3 | 7 => 8,
                _ => return None,
            };
            let value_at = at + 4;
            at = value_at + size;
            if at > block.len() {
                return None;
            }
            if header < 5 && size == 4 && mask & (1 << index) != 0 {
                return Some((header, rd32(value_at)));
            }
        }
        None
    })
}

fn set_status(text: String) {
    *STATUS.lock().unwrap_or_else(|e| e.into_inner()) = text;
}

/// How the presence stands, a line for the menu.
pub fn status() -> String {
    let s = STATUS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if s.is_empty() { "Discord: not started".to_owned() } else { s }
}

/// What a line shows now, a line for the menu.
pub fn line_status(second: bool) -> String {
    let Some(c) = config().clone() else { return String::new() };
    let (line, custom) = if second { (c.state, c.state_text) } else { (c.details, c.details_text) };
    let info = SHOWN.lock().unwrap_or_else(|e| e.into_inner()).clone();
    match payload::line_text(line, &custom, &info) {
        Some(t) => format!("Shows now: {t}"),
        None => match line {
            Line::Off => "Shows nothing.".to_owned(),
            Line::Custom => format!(
                "Empty: set discord_{}_text in settings.ini.",
                if second { "state" } else { "details" }
            ),
            l => format!("Nothing yet: no {} name known (discord-names.ini).", l.name()),
        },
    }
}

fn now_unix() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Starts the presence's thread, once: `settings` is the settings file,
/// whose free texts it reads again when the file changes; the names file
/// lies beside it.
pub fn start(settings: PathBuf) {
    START.get_or_init(now_unix);
    if STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    let names = settings.with_file_name("discord-names.ini");
    learn::file(settings.with_file_name("discord-ui.log"));
    let spawned = std::thread::Builder::new().name("larp discord".into()).spawn(move || run(settings, names));
    if let Err(e) = spawned {
        tracing::warn!("discord: thread not started ({e}); no presence");
    }
}

/// What the presence's thread keeps.
struct Worker {
    names: names::Names,
    conn: Option<ipc::Conn>,
    next_try: Instant,
    /// The presence last sent (`None`: cleared), and when.
    sent: Option<Option<String>>,
    sent_at: Instant,
    /// Hashes already written to the log, by field.
    logged: [Option<u32>; 5],
    handler_logged: bool,
    failure: String,
}

fn run(settings: PathBuf, names: PathBuf) {
    let mut w = Worker {
        names: names::Names::new(names),
        conn: None,
        next_try: Instant::now(),
        sent: None,
        sent_at: Instant::now() - LEAST_BETWEEN,
        logged: [None; 5],
        handler_logged: false,
        failure: String::new(),
    };
    let mut settings_stamp = std::fs::metadata(&settings).and_then(|m| m.modified()).ok();
    let mut seen = 0;
    loop {
        // The free texts, edited in the file while the game runs.
        let stamp = std::fs::metadata(&settings).and_then(|m| m.modified()).ok();
        if stamp != settings_stamp {
            settings_stamp = stamp;
            crate::settings::discord_texts_changed();
        }
        let renamed = w.names.refresh();
        let version = VERSION.load(Ordering::Acquire);
        if version != seen || renamed {
            seen = version;
            resolve(&mut w);
        }
        w.step();
        std::thread::sleep(TICK);
    }
}

/// The fields' names, into [`SHOWN`]; a field newly reported goes to the
/// log once.
fn resolve(w: &mut Worker) {
    if !w.handler_logged && PRESENCE_CALLS.load(Ordering::Relaxed) > 0 {
        w.handler_logged = true;
        println!("discord        the game's presence handler ran: the game reports its presence");
    }
    let mut info = payload::Info::default();
    for field in [PRESENCE_GAME_TYPE, PRESENCE_ACTIVITY, PRESENCE_REGION, PRESENCE_CHARACTER, PRESENCE_CHAPTER] {
        let v = FIELDS[field as usize].load(Ordering::Acquire);
        if v >> 32 == 0 {
            continue;
        }
        let hash = v as u32;
        let name = w.names.name(hash).map(str::to_owned);
        if w.logged[field as usize] != Some(hash) {
            w.logged[field as usize] = Some(hash);
            let what = ["game type", "activity", "region", "character", "chapter"][field as usize];
            match &name {
                Some(n) => println!("discord        the game reports its {what} 0x{hash:08x}: {n}"),
                None => println!(
                    "discord        the game reports its {what} 0x{hash:08x}: no name known (give it one in {})",
                    w.names.path().display()
                ),
            }
        }
        let slot = match field {
            PRESENCE_REGION => &mut info.district,
            PRESENCE_ACTIVITY => &mut info.mission,
            PRESENCE_CHAPTER => &mut info.chapter,
            PRESENCE_CHARACTER => &mut info.character,
            _ => continue,
        };
        *slot = name;
    }
    *SHOWN.lock().unwrap_or_else(|e| e.into_inner()) = info;
}

impl Worker {
    fn step(&mut self) {
        let Some(c) = config().clone() else { return };
        let mut info = SHOWN.lock().unwrap_or_else(|e| e.into_inner()).clone();
        info.status = payload::status(&seen());
        {
            let mut shown = GAME_STATUS.lock().unwrap_or_else(|e| e.into_inner());
            if *shown != info.status {
                let text = info.status.as_deref().unwrap_or("playing");
                if c.status && c.enabled {
                    println!("discord        status: {text}");
                }
                learn::mark(&format!("status: {text}"));
                shown.clone_from(&info.status);
            }
        }
        let start = *START.get().unwrap_or(&0);
        let want = payload::activity(&c, &info, start);
        if want.is_none() {
            // Off: cleared and let go.
            if let Some(mut conn) = self.conn.take() {
                let _ = conn.set_activity(None);
                conn.close();
                println!("discord        presence off: cleared");
            }
            self.sent = None;
            set_status("Discord: off".to_owned());
            return;
        }
        if let Some(conn) = &mut self.conn
            && let Err(e) = conn.poll()
        {
            self.lost(e);
        }
        if self.conn.is_none() {
            if Instant::now() < self.next_try {
                return;
            }
            match ipc::Conn::connect(CLIENT_ID) {
                Ok(conn) => {
                    println!("discord        connected to the Discord app (pipe discord-ipc-{})", conn.index);
                    set_status(format!("Discord: connected (pipe {})", conn.index));
                    self.failure.clear();
                    self.conn = Some(conn);
                    self.sent = None;
                }
                Err(e) => {
                    self.next_try = Instant::now() + RETRY;
                    let text = e.to_string();
                    if text != self.failure {
                        println!("discord        not connected: {text}; trying again every {} s", RETRY.as_secs());
                        self.failure = text;
                    }
                    set_status(if e.kind() == std::io::ErrorKind::NotFound {
                        format!("Discord is not running; trying again every {} s", RETRY.as_secs())
                    } else {
                        format!("Discord: not connected ({e})")
                    });
                    return;
                }
            }
        }
        if self.sent.as_ref() == Some(&want) || self.sent_at.elapsed() < LEAST_BETWEEN {
            return;
        }
        let Some(conn) = &mut self.conn else { return };
        self.sent_at = Instant::now();
        match conn.set_activity(want.as_deref()) {
            Ok(()) => {
                if let Some(a) = &want {
                    println!("discord        presence: {a}");
                }
                set_status(format!("Discord: connected (pipe {}), presence shown", conn.index));
                self.sent = Some(want);
            }
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
                // Refused, the connection stands: not sent again until it changes.
                println!("discord        {e}");
                set_status(format!("Discord: {e}"));
                self.sent = Some(want);
            }
            Err(e) => self.lost(e),
        }
    }

    fn lost(&mut self, e: std::io::Error) {
        self.conn = None;
        self.sent = None;
        self.next_try = Instant::now() + Duration::from_secs(2);
        println!("discord        connection lost: {e}; trying again");
        set_status(format!("Discord: connection lost ({e})"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(fields: &[(u32, u32)], mask: u64) -> [u8; 0x100] {
        let mut b = [0u8; 0x100];
        b[..4].copy_from_slice(&(fields.len() as u32).to_le_bytes());
        b[4..12].copy_from_slice(&mask.to_le_bytes());
        let mut at = 0xC;
        for &(h, v) in fields {
            b[at..at + 4].copy_from_slice(&h.to_le_bytes());
            b[at + 4..at + 8].copy_from_slice(&v.to_le_bytes());
            at += 8;
        }
        b
    }

    #[test]
    fn the_field_block_gives_the_five_fields_set() {
        let b = block(&[(PRESENCE_REGION, 0xDEAD_BEEF), (PRESENCE_CHAPTER, 7), (9, 1), (PRESENCE_ACTIVITY, 5)], 0b1011);
        let got: Vec<_> = fields(&b).collect();
        assert_eq!(got, [(PRESENCE_REGION, 0xDEAD_BEEF), (PRESENCE_CHAPTER, 7), (PRESENCE_ACTIVITY, 5)]);
        // A field whose bit is clear is unset.
        let b = block(&[(PRESENCE_REGION, 1)], 0);
        assert_eq!(fields(&b).count(), 0);
    }

    #[test]
    fn an_eight_byte_field_is_stepped_over_and_a_bad_block_ends_the_read() {
        let mut b = [0u8; 0x100];
        b[..4].copy_from_slice(&2u32.to_le_bytes());
        b[4..12].copy_from_slice(&u64::MAX.to_le_bytes());
        b[0xC..0x10].copy_from_slice(&(0x2000_0000u32 | 3).to_le_bytes()); // 8-byte value
        b[0x18..0x1C].copy_from_slice(&PRESENCE_CHARACTER.to_le_bytes());
        b[0x1C..0x20].copy_from_slice(&42u32.to_le_bytes());
        assert_eq!(fields(&b).collect::<Vec<_>>(), [(PRESENCE_CHARACTER, 42)]);
        // A header of an unknown size, or a count past the block, stops.
        b[0xC..0x10].copy_from_slice(&0x4000_0000u32.to_le_bytes());
        assert_eq!(fields(&b).count(), 0);
        let mut big = [0xFFu8; 0x100];
        big[..4].copy_from_slice(&1000u32.to_le_bytes());
        big[0xC..0x10].copy_from_slice(&0u32.to_le_bytes());
        assert!(fields(&big).count() <= 1);
    }

    #[test]
    fn settings_changes_bump_the_version_only_when_they_change() {
        set_enabled(true);
        let v = VERSION.load(Ordering::Acquire);
        set_enabled(true);
        assert_eq!(VERSION.load(Ordering::Acquire), v);
        set_line(true, Line::Chapter);
        assert!(VERSION.load(Ordering::Acquire) > v);
        assert_eq!(config().as_ref().unwrap().state, Line::Chapter);
        set_line(true, Line::StoryMode);
    }
}
