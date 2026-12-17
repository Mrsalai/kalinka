//! Discord Rich Presence for `vodka run --execute`: what the player is doing
//! (on foot, driving, flying, in a cutscene, in a menu) and the frame rate,
//! with the generated rate while frame generation runs.
//!
//! Discord's local IPC is spoken directly (no extra crates): a named pipe
//! `\\.\pipe\discord-ipc-N`, frames of a little-endian `u32` opcode, a
//! little-endian `u32` length and a JSON body. Discord clears the activity
//! when the pipe closes. One worker thread; a missing Discord never touches
//! the title. Discord accepts one activity update per 15 s, so a changed
//! status waits for that.
//!
//! - `LARP_DISCORD=0` turns it off.
//! - `LARP_DISCORD_CLIENT_ID` is the Discord application id (the name Discord
//!   shows after "Playing" is the application's name). Unset: presence is off.
//! - `LARP_DISCORD_IMAGE` is the Rich Presence art asset key (default `gta6`).

use std::io::{self, Read, Write};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const RETRY: Duration = Duration::from_secs(15);
const MIN_UPDATE: Duration = Duration::from_secs(15);
const SAMPLE: Duration = Duration::from_secs(5);
const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;
const OP_CLOSE: u32 = 2;
const OP_PING: u32 = 3;
const OP_PONG: u32 = 4;
const MAX_FRAME: u32 = 1 << 20;

/// What the player is doing, as far as VODKA can tell from the title's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Activity {
    Menu,
    Paused,
    OnFoot,
    Driving,
    Boating,
    Flying,
    Passenger,
    Cutscene,
}

impl Activity {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Menu => "In the menu",
            Self::Paused => "In the menu",
            Self::OnFoot => "Exploring Leonida on foot",
            Self::Driving => "Cruising Leonida",
            Self::Boating => "Out on the water",
            Self::Flying => "Flying over Leonida",
            Self::Passenger => "Riding shotgun",
            Self::Cutscene => "In a cutscene",
        }
    }
}

/// The playable character (see `larp_hle::vehicle::player_character`).
pub(crate) fn character() -> Option<(&'static str, &'static str)> {
    use larp_hle::vehicle::Character;
    match larp_hle::vehicle::player_character()? {
        Character::Jason => Some(("jason", "Playing as Jason")),
        Character::Lucia => Some(("lucia", "Playing as Lucia")),
    }
}

/// The in-game name of a vehicle, by the joaat hash of its model name.
/// Only models listed in `CAR_NAMES` are known; anything else gets `None` and
/// the status falls back to a generic line.
pub(crate) fn car_name(model_hash: u32) -> Option<&'static str> {
    use std::collections::HashMap;
    use std::sync::OnceLock;
    static MAP: OnceLock<HashMap<u32, String>> = OnceLock::new();
    MAP.get_or_init(|| {
        // The model name is the in-game name: "sultan" -> "Sultan".
        let mut m: HashMap<u32, String> =
            CAR_NAMES.iter().map(|name| (joaat(name), name[..1].to_uppercase() + &name[1..])).collect();
        // The game's own "Make Model" names win over the capitalised guesses.
        for full in GAME_NAMES {
            if let Some((_, model)) = full.split_once(' ') {
                m.insert(joaat(&model.replace(' ', "")), (*full).to_owned());
            }
        }
        m
    })
    .get(&model_hash)
    .map(String::as_str)
}

/// The engine's name hash: Jenkins one-at-a-time over the lower-cased name.
/// "sultan" is 0x39da2754 and "elegy" 0x0bba2261, as read from the game.
pub(crate) fn joaat(name: &str) -> u32 {
    let mut h: u32 = 0;
    for b in name.bytes() {
        h = h.wrapping_add(u32::from(b.to_ascii_lowercase()));
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

/// Vehicle names as the game lists them in memory ("Make Model", read live on
/// build 1.0.2.1); the model part hashes to the model's hash, which was
/// checked for six of them. Mission and one-off variants are not in the list.
const GAME_NAMES: &[&str] = &[
    "Albany Manana", "Albany Hermes", "Vapid Slamvan", "Albany Emperor", "Albany Primo",
    "Albany Vstr", "Annis Elegy", "Annis Hellion", "BF Arcturus", "BF Bandito", "BF Injection",
    "BF Greta", "BF Allander", "Bravado Bison", "Bravado Bogan", "Bravado Dorado",
    "Bravado Youga", "Canis Mesa", "Canis Crawler", "Canis Kamacho", "Declasse Akane",
    "Declasse Tulip", "Declasse Vamos", "Dinka Blista", "Dinka Sugoi", "Emperor Vectre",
    "Emperor Sultan", "Karin Futo", "Karin Rebel", "Karin Asterope", "Karin Feroci",
    "Karin Intruder", "Karin Vivante", "Obey Animus", "Obey Drafter", "Obey Tailgater",
    "Pfister Neon", "Pfister Comet", "Pfister Astron", "Vapid Hustler", "Vapid Marshall",
    "Vapid Caracara", "Vapid Ganado", "Vapid Montagne", "Vapid Riata", "Vapid Lowline",
    "Vapid Stanier", "Vapid Aleutian", "Vapid Rumpo", "Vapid Shifter", "Vapid Speedo",
    "Willard Grouse", "Willard Lasso",
];

/// Model names (as the game stores them) of the vehicles we can name. Only
/// "sultan" and "elegy" were read from the running game; the rest are model
/// names of the older games, a guess. A model not listed falls back to
/// "an unknown vehicle", and its hash is logged so its name can be added.
const CAR_NAMES: &[&str] = &[
    "sultan", "elegy", "asterope", "emperor", "intruder", "primo", "stanier", "tailgater",
    "banshee", "carbonizzare", "cheetah", "comet", "coquette", "cypher", "futo", "infernus",
    "italigto", "jugular", "schafter", "furia", "tempesta", "zorrusso", "creado", "sabre",
    "buccaneer", "dominator", "gauntlet", "phoenix", "ruiner", "tulip", "vigero", "astron",
    "baller", "dorado", "dubsta", "granger", "jubilee", "landstalker", "riata", "toros",
    "contender", "rebel", "sandking", "yosemite", "caracara", "sadler", "sanchez", "double",
    "pcj", "zombieb", "faggio", "enduro", "buzzard", "maverick", "swift", "seasparrow",
    "supervolito", "dodo", "duster", "mammatus", "shamal", "seashark", "tropic", "speeder",
    "marquis",
];

/// "a Ford Mustang", "an Audi A4".
fn with_article(car: &str) -> String {
    let an = car.chars().next().is_some_and(|c| "AEIOaeio".contains(c));
    format!("{} {car}", if an { "an" } else { "a" })
}

/// The first line: the activity, with the vehicle named when it is known.
pub(crate) fn details_line(act: Activity, model_hash: Option<u32>) -> String {
    // A vehicle we cannot name is usually a mission, police or one-off model.
    let car = model_hash.map(|h| car_name(h).map_or("an unknown vehicle".to_owned(), with_article));
    match (act, car) {
        (Activity::Driving, Some(c)) => format!("Driving {c}"),
        (Activity::Passenger, Some(c)) => format!("Riding in {c}"),
        (Activity::Boating, Some(c)) => format!("Out on the water in {c}"),
        (Activity::Flying, Some(c)) => format!("Flying {c}"),
        _ => act.label().to_owned(),
    }
}

/// The activity the title shows now.
fn activity() -> Activity {
    use larp_hle::vehicle::{self, Seat};
    if !vehicle::in_world() {
        return if vehicle::paused_in_world() { Activity::Paused } else { Activity::Menu };
    }
    if vehicle::is_true_cinematic_camera_active() {
        return Activity::Cutscene;
    }
    match vehicle::seat() {
        Seat::None => Activity::OnFoot,
        Seat::Driver => Activity::Driving,
        Seat::BoatDriver => Activity::Boating,
        Seat::AircraftPilot => Activity::Flying,
        Seat::Passenger => Activity::Passenger,
    }
}

/// "30 (60) FPS" (rate, then the generated rate) while frame generation runs, else "30 FPS".
pub(crate) fn rate_line(title_fps: f64, generated_each: u32) -> String {
    let base = (title_fps / 5.0).round() as u32 * 5;
    if generated_each == 0 {
        format!("{base} FPS")
    } else {
        let times = 1 + generated_each;
        format!("{base} ({}) FPS", base * times)
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Status {
    pub(crate) details: String,
    pub(crate) state: String,
    /// The small picture's asset key and its hover text.
    pub(crate) small: Option<(String, String)>,
}

pub(crate) fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn clip(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

pub(crate) fn activity_json(pid: u32, status: &Status, start: u64, image: &str, nonce: u64) -> String {
    let mut a = String::from(r#"{"type":0"#);
    for (key, value) in [("details", &status.details), ("state", &status.state)] {
        let v = clip(value.trim(), 128);
        if v.chars().count() >= 2 {
            a.push_str(&format!(r#","{key}":"{}""#, escape(&v)));
        }
    }
    let small = status.small.as_ref().map_or(String::new(), |(key, text)| {
        format!(r#","small_image":"{}","small_text":"{}""#, escape(key), escape(text))
    });
    a.push_str(&format!(
        r#","timestamps":{{"start":{start}}},"assets":{{"large_image":"{}","large_text":"Grand Theft Auto VI on VODKA {}"{small}}}}}"#,
        escape(image),
        env!("CARGO_PKG_VERSION"),
    ));
    format!(r#"{{"cmd":"SET_ACTIVITY","args":{{"pid":{pid},"activity":{a}}},"nonce":"vodka-{nonce}"}}"#)
}

pub(crate) fn encode_frame(op: u32, body: &str) -> Vec<u8> {
    let mut f = Vec::with_capacity(8 + body.len());
    f.extend_from_slice(&op.to_le_bytes());
    f.extend_from_slice(&(body.len() as u32).to_le_bytes());
    f.extend_from_slice(body.as_bytes());
    f
}

pub(crate) fn read_frame(pipe: &mut impl Read) -> io::Result<(u32, String)> {
    let mut h = [0u8; 8];
    pipe.read_exact(&mut h)?;
    let op = u32::from_le_bytes(h[..4].try_into().unwrap());
    let len = u32::from_le_bytes(h[4..].try_into().unwrap());
    if len > MAX_FRAME {
        return Err(io::Error::other("oversized frame"));
    }
    let mut body = vec![0u8; len as usize];
    pipe.read_exact(&mut body)?;
    Ok((op, String::from_utf8_lossy(&body).into_owned()))
}

fn write_frame(pipe: &mut impl Write, op: u32, body: &str) -> io::Result<()> {
    pipe.write_all(&encode_frame(op, body))?;
    pipe.flush()
}

#[cfg(windows)]
fn connect() -> Option<std::fs::File> {
    (0..10).find_map(|i| {
        std::fs::OpenOptions::new().read(true).write(true).open(format!(r"\\.\pipe\discord-ipc-{i}")).ok()
    })
}
#[cfg(not(windows))]
fn connect() -> Option<std::fs::File> {
    None
}

pub(crate) fn start() {
    if std::env::var("LARP_DISCORD").is_ok_and(|v| v.trim() == "0") {
        return;
    }
    let id = std::env::var("LARP_DISCORD_CLIENT_ID").unwrap_or_default().trim().to_owned();
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        tracing::info!("discord: no LARP_DISCORD_CLIENT_ID set; rich presence off");
        return;
    }
    let image = std::env::var("LARP_DISCORD_IMAGE").unwrap_or_else(|_| "gta6".into());
    tracing::info!(app_id = %id, "discord: rich presence on");
    if let Err(e) = std::thread::Builder::new().name("vodka-discord".into()).spawn(move || run(&id, &image)) {
        tracing::warn!("discord: could not start the presence thread: {e}");
    }
}

fn run(id: &str, image: &str) -> ! {
    let start = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let mut logged = false;
    loop {
        match connect() {
            Some(pipe) => {
                logged = false;
                match session(pipe, id, image, start) {
                    Ok(()) => tracing::info!("discord: connection closed"),
                    Err(e) => tracing::warn!("discord: connection lost: {e}"),
                }
            }
            None if !logged => {
                tracing::warn!("discord: no Discord pipe found; will keep trying");
                logged = true;
            }
            None => {}
        }
        std::thread::sleep(RETRY);
    }
}

/// Bytes waiting to be read from the pipe, without blocking. A synchronous
/// pipe handle serialises I/O, so a thread blocked in a read would stop every
/// write on it; the whole session therefore runs on one thread that only
/// reads what is already there.
#[cfg(windows)]
fn available(pipe: &std::fs::File) -> io::Result<u32> {
    use std::os::windows::io::AsRawHandle;
    unsafe extern "system" {
        fn PeekNamedPipe(
            pipe: *mut core::ffi::c_void,
            buffer: *mut core::ffi::c_void,
            size: u32,
            read: *mut u32,
            available: *mut u32,
            left: *mut u32,
        ) -> i32;
    }
    let mut n = 0u32;
    // SAFETY: a valid pipe handle and out-pointers that live through the call.
    let ok = unsafe {
        PeekNamedPipe(pipe.as_raw_handle().cast(), core::ptr::null_mut(), 0, core::ptr::null_mut(), &mut n, core::ptr::null_mut())
    };
    if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(n) }
}
#[cfg(not(windows))]
fn available(_pipe: &std::fs::File) -> io::Result<u32> {
    Ok(0)
}

/// Handles what Discord has sent: answers pings, notes errors, ends on close.
fn drain(pipe: &mut std::fs::File, accepted: &mut bool) -> io::Result<()> {
    while available(pipe)? >= 8 {
        let (op, body) = read_frame(pipe)?;
        match op {
            OP_PING => write_frame(pipe, OP_PONG, &body)?,
            OP_CLOSE => return Err(io::Error::other("Discord closed the connection")),
            _ if body.contains(r#""evt":"ERROR""#) => tracing::warn!("discord: {}", clip(&body, 300)),
            _ if !*accepted => {
                *accepted = true;
                tracing::info!("discord: status accepted: {}", clip(&body, 200));
            }
            _ => {}
        }
    }
    Ok(())
}

fn session(mut pipe: std::fs::File, id: &str, image: &str, start: u64) -> io::Result<()> {
    write_frame(&mut pipe, OP_HANDSHAKE, &format!(r#"{{"v":1,"client_id":"{}"}}"#, escape(id)))?;
    let (op, body) = read_frame(&mut pipe)?;
    if op == OP_CLOSE {
        return Err(io::Error::other(format!("handshake refused: {body}")));
    }
    tracing::info!("discord: connected");
    let pid = std::process::id();
    let mut accepted = false;
    let (mut last_frame, mut last_at) = (larp_gpu::frame::current(), Instant::now());
    let (mut shown, mut sent_at, mut nonce): (Option<Status>, Option<Instant>, u64) = (None, None, 0);
    // The last character seen, kept while in menus where no player is loaded.
    let mut last_character: Option<(&'static str, &'static str)> = None;
    let mut unknown_logged: Vec<u32> = Vec::new();
    loop {
        // Wait one sample, looking at the pipe often so pings are answered.
        let until = Instant::now() + SAMPLE;
        while Instant::now() < until {
            drain(&mut pipe, &mut accepted)?;
            std::thread::sleep(Duration::from_millis(250));
        }
        let (now_frame, now_at) = (larp_gpu::frame::current(), Instant::now());
        let fps = (now_frame - last_frame) as f64 / now_at.duration_since(last_at).as_secs_f64();
        (last_frame, last_at) = (now_frame, now_at);
        let act = activity();
        let state = if matches!(act, Activity::Menu | Activity::Paused) || fps < 1.0 {
            "Running on VODKA".to_owned()
        } else {
            rate_line(fps, larp_gpu::dlssfg::generated_each())
        };
        if let Some(c) = character() {
            last_character = Some(c);
        }
        let small = last_character.map(|(k, t)| (k.to_owned(), t.to_owned()));
        let model = matches!(
            act,
            Activity::Driving | Activity::Passenger | Activity::Boating | Activity::Flying
        )
        .then(larp_hle::vehicle::player_vehicle_model)
        .flatten();
        // A vehicle that is not in the list: say so once, so its name can be added.
        if let Some(m) = model
            && car_name(m).is_none()
            && !unknown_logged.contains(&m)
        {
            unknown_logged.push(m);
            tracing::info!(model_hash = format_args!("{m:#010x}"), "discord: vehicle not in the car list");
        }
        let status = Status { details: details_line(act, model), state, small };
        let due = sent_at.is_none_or(|t| t.elapsed() >= MIN_UPDATE);
        if due && shown.as_ref() != Some(&status) {
            nonce += 1;
            write_frame(&mut pipe, OP_FRAME, &activity_json(pid, &status, start, image, nonce))?;
            tracing::info!(details = %status.details, state = %status.state, small = ?status.small, character = ?larp_hle::vehicle::player_character(), "discord: status sent");
            shown = Some(status);
            sent_at = Some(Instant::now());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_cars_are_named_by_their_game_name() {
        assert_eq!(joaat("sultan"), 0x39da_2754);
        assert_eq!(joaat("elegy"), 0x0bba_2261);
        assert_eq!(details_line(Activity::Driving, Some(0x39da_2754)), "Driving an Emperor Sultan");
        assert_eq!(details_line(Activity::Driving, Some(joaat("TAILGATER"))), "Driving an Obey Tailgater");
        assert_eq!(details_line(Activity::Flying, Some(joaat("buzzard"))), "Flying a Buzzard");
        assert_eq!(details_line(Activity::Boating, Some(joaat("tropic"))), "Out on the water in a Tropic");
        assert_eq!(details_line(Activity::Passenger, Some(0x0bba_2261)), "Riding in an Annis Elegy");
        assert_eq!(details_line(Activity::Driving, Some(1)), "Driving an unknown vehicle");
        // No car, or not in a car: the plain activity line.
        assert_eq!(details_line(Activity::Driving, None), "Cruising Leonida");
        assert_eq!(details_line(Activity::OnFoot, Some(0x39da_2754)), "Exploring Leonida on foot");
    }

    #[test]
    fn the_rate_line_shows_the_generated_rate() {
        assert_eq!(rate_line(30.2, 1), "30 (60) FPS");
        assert_eq!(rate_line(29.4, 0), "30 FPS");
        assert_eq!(rate_line(25.0, 2), "25 (75) FPS");
    }

    #[test]
    fn escape_handles_quotes_and_controls() {
        assert_eq!(escape("a\"b\\c\n"), "a\\\"b\\\\c\\n");
    }

    #[test]
    fn activity_json_is_one_set_activity_with_a_timer() {
        let s = Status { details: "Driving".into(), state: "30 fps".into(), small: Some(("jason".into(), "Playing as Jason".into())) };
        let j = activity_json(7, &s, 100, "gta6", 3);
        assert!(j.contains(r#""cmd":"SET_ACTIVITY""#) && j.contains(r#""pid":7"#));
        assert!(j.contains(r#""details":"Driving""#) && j.contains(r#""start":100"#));
        assert!(j.contains(r#""nonce":"vodka-3""#));
        assert!(j.contains(r#""small_image":"jason""#) && j.contains("Playing as Jason"));
    }

    #[test]
    fn a_frame_round_trips() {
        let f = encode_frame(1, r#"{"a":1}"#);
        let (op, body) = read_frame(&mut &f[..]).unwrap();
        assert_eq!((op, body.as_str()), (1, r#"{"a":1}"#));
    }

    #[test]
    fn an_oversized_frame_is_refused() {
        let mut f = Vec::new();
        f.extend_from_slice(&1u32.to_le_bytes());
        f.extend_from_slice(&(MAX_FRAME + 1).to_le_bytes());
        assert!(read_frame(&mut &f[..]).is_err());
    }
}
