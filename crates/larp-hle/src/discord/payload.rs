//! The Discord presence as text: what each line shows, and the JSON of the
//! RPC messages (the handshake and `SET_ACTIVITY`). Pure, for the tests.

use std::fmt::Write;

/// What a line of the presence shows (`larp_game::settings::LINE`, by its
/// value).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Line {
    Off,
    StoryMode,
    District,
    Mission,
    Chapter,
    Character,
    Custom,
    /// The game's title, a link to the game's page ([`GAME_URL`]).
    Title,
}

impl Line {
    /// The line of a choice's value; `None`, the option's default, is
    /// `default`.
    pub fn from_value(value: Option<f64>, default: Line) -> Line {
        match value {
            None => default,
            Some(v) => match v as i64 {
                0 => Line::Off,
                1 => Line::StoryMode,
                2 => Line::District,
                3 => Line::Mission,
                4 => Line::Chapter,
                5 => Line::Character,
                6 => Line::Custom,
                7 => Line::Title,
                _ => default,
            },
        }
    }

    /// What the line is called in the menu's status.
    pub fn name(self) -> &'static str {
        match self {
            Line::Off => "off",
            Line::StoryMode => "story mode",
            Line::District => "district",
            Line::Mission => "mission",
            Line::Chapter => "chapter",
            Line::Character => "character",
            Line::Custom => "custom",
            Line::Title => "title",
        }
    }
}

/// The settings of the presence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub enabled: bool,
    pub details: Line,
    pub state: Line,
    pub timer: bool,
    /// The game's status ([`Info::status`]) after the second line.
    pub status: bool,
    /// The custom texts of the first and second line.
    pub details_text: String,
    pub state_text: String,
    /// The large picture: an asset key of the Discord application, or an
    /// https URL; empty for none.
    pub image: String,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            enabled: true,
            details: Line::Title,
            state: Line::Off,
            timer: true,
            status: false,
            details_text: String::new(),
            state_text: String::new(),
            image: DEFAULT_IMAGE.to_owned(),
        }
    }
}

/// The large picture's default asset key.
pub const DEFAULT_IMAGE: &str = "logo";
/// The game's title, for the `title` line.
pub const GAME_TITLE: &str = "Grand Theft Auto VI";
/// The text of the story-mode line.
pub const STORY_MODE: &str = "Story Mode";

/// What the game reports, by name; `None` while it has not reported a
/// field or no name is known for it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Info {
    pub district: Option<String>,
    pub mission: Option<String>,
    pub chapter: Option<String>,
    pub character: Option<String>,
    /// What the layer sees the game doing ([`status`]); `None` while it is
    /// played.
    pub status: Option<String>,
}

/// What the layer sees of the game, for [`status`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Seen {
    /// Pipelines made and to make, while their progress shows.
    pub shaders: Option<(u64, u64)>,
    /// Since the last present / the last frame of the world, in ms.
    pub since_present: Option<u64>,
    pub since_world: Option<u64>,
    /// The game's window is the one in front.
    pub in_front: bool,
}

/// No present for this long: loading (the title stands while it loads).
const STALLED_MS: u64 = 2_000;
/// No frame of the world for this long, after one: in menus.
const OUT_OF_WORLD_MS: u64 = 3_000;

/// The status line for what is seen: `None` while the game is played.
pub fn status(seen: &Seen) -> Option<String> {
    if let Some((made, of)) = seen.shaders {
        let pct = (made.min(of) * 100).checked_div(of).unwrap_or(0);
        return Some(format!("Compiling shaders {pct}%"));
    }
    if !seen.in_front {
        return Some("Away".to_owned());
    }
    match (seen.since_present, seen.since_world) {
        (None, _) | (_, None) => Some("Loading".to_owned()),
        (Some(p), _) if p > STALLED_MS => Some("Loading".to_owned()),
        (_, Some(w)) if w > OUT_OF_WORLD_MS => Some("In menus".to_owned()),
        _ => None,
    }
}

/// The text of `line`, if it shows something now: `custom` is the
/// line's custom text.
pub fn line_text(line: Line, custom: &str, info: &Info) -> Option<String> {
    let text = match line {
        Line::Off => return None,
        Line::StoryMode => STORY_MODE.to_owned(),
        Line::District => info.district.clone()?,
        Line::Mission => info.mission.clone()?,
        Line::Chapter => info.chapter.clone()?,
        Line::Character => info.character.clone()?,
        Line::Custom => custom.to_owned(),
        Line::Title => GAME_TITLE.to_owned(),
    };
    fit(&text)
}

/// A line as Discord takes it: 2 to 128 bytes. Trimmed; empty is none; one
/// character gets a blank (U+2800) after it; longer ones are cut at a
/// character's boundary.
fn fit(text: &str) -> Option<String> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(t.len().min(128));
    for ch in t.chars() {
        if out.len() + ch.len_utf8() > 128 {
            break;
        }
        out.push(ch);
    }
    if out.len() < 2 {
        out.push('\u{2800}');
    }
    Some(out)
}

/// `s` as the inside of a JSON string.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

/// The activity object for `SET_ACTIVITY`, or `None` when the presence is
/// off. `start` is the timer's start, in seconds since 1970. Only the timer:
/// Discord shows the game by the application ([`super::CLIENT_ID`], the
/// game's own one), with its name, its picture and its game profile on a
/// click.
pub fn activity(config: &Config, _info: &Info, start: i64) -> Option<String> {
    if !config.enabled {
        return None;
    }
    Some(format!("{{\"timestamps\":{{\"start\":{start}}},\"instance\":false}}"))
}
/// The handshake's JSON.
pub fn handshake(client_id: &str) -> String {
    format!("{{\"v\":1,\"client_id\":\"{}\"}}", escape(client_id))
}

/// The `SET_ACTIVITY` command's JSON: `activity` (an object's JSON) or
/// none, which clears the presence.
pub fn set_activity(pid: u32, activity: Option<&str>, nonce: u64) -> String {
    format!(
        "{{\"cmd\":\"SET_ACTIVITY\",\"args\":{{\"pid\":{pid},\"activity\":{}}},\"nonce\":\"{nonce}\"}}",
        activity.unwrap_or("null")
    )
}

/// A message's value of `"key"` when it is a JSON string (the first one;
/// enough for the replies' `evt`, `cmd` and `message`).
pub fn string_field<'a>(json: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!("\"{key}\"");
    let rest = &json[json.find(&pat)? + pat.len()..];
    let rest = rest.trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    let mut escaped = false;
    for (i, b) in rest.bytes().enumerate() {
        match b {
            b'\\' if !escaped => escaped = true,
            b'"' if !escaped => return Some(&rest[..i]),
            _ => escaped = false,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_activity_is_the_timer_alone_and_off_is_none() {
        let a = activity(&Config::default(), &Info::default(), 1_700_000_000).unwrap();
        assert_eq!(a, "{\"timestamps\":{\"start\":1700000000},\"instance\":false}");
        assert_eq!(activity(&Config { enabled: false, ..Config::default() }, &Info::default(), 0), None);
    }

    fn info() -> Info {
        Info {
            district: Some("Vice Beach".into()),
            mission: Some("Hit and Run".into()),
            chapter: None,
            character: Some("Lucia".into()),
            status: None,
        }
    }

    #[test]
    fn the_status_follows_what_the_layer_sees() {
        let playing = Seen { shaders: None, since_present: Some(16), since_world: Some(16), in_front: true };
        assert_eq!(status(&playing), None);
        assert_eq!(status(&Seen { shaders: Some((45, 100)), ..playing }).as_deref(), Some("Compiling shaders 45%"));
        assert_eq!(status(&Seen { shaders: Some((0, 0)), ..playing }).as_deref(), Some("Compiling shaders 0%"));
        assert_eq!(status(&Seen { in_front: false, ..playing }).as_deref(), Some("Away"));
        assert_eq!(status(&Seen { since_world: None, ..playing }).as_deref(), Some("Loading"));
        assert_eq!(status(&Seen { since_present: Some(5_000), ..playing }).as_deref(), Some("Loading"));
        assert_eq!(status(&Seen { since_world: Some(10_000), ..playing }).as_deref(), Some("In menus"));
    }

    #[test]
    fn lines_show_the_reported_field_or_nothing() {
        let i = info();
        assert_eq!(line_text(Line::District, "", &i).as_deref(), Some("Vice Beach"));
        assert_eq!(line_text(Line::Mission, "", &i).as_deref(), Some("Hit and Run"));
        assert_eq!(line_text(Line::Chapter, "", &i), None);
        assert_eq!(line_text(Line::StoryMode, "", &i).as_deref(), Some("Story Mode"));
        assert_eq!(line_text(Line::Custom, "  Cruising  ", &i).as_deref(), Some("Cruising"));
        assert_eq!(line_text(Line::Custom, "   ", &i), None);
        assert_eq!(line_text(Line::Off, "x", &i), None);
    }

    #[test]
    fn lines_fit_discords_limits() {
        assert_eq!(fit("A").as_deref(), Some("A\u{2800}"));
        let long = "ж".repeat(100); // 200 bytes
        let cut = fit(&long).unwrap();
        assert!(cut.len() <= 128 && cut.len() >= 126);
        assert!(cut.chars().all(|c| c == 'ж'));
    }

    #[test]
    fn commands_are_framed_as_discord_expects() {
        assert_eq!(handshake("1579875792903606335"), "{\"v\":1,\"client_id\":\"1579875792903606335\"}");
        assert_eq!(
            set_activity(42, Some("{\"state\":\"x\"}"), 7),
            "{\"cmd\":\"SET_ACTIVITY\",\"args\":{\"pid\":42,\"activity\":{\"state\":\"x\"}},\"nonce\":\"7\"}"
        );
        assert_eq!(
            set_activity(42, None, 8),
            "{\"cmd\":\"SET_ACTIVITY\",\"args\":{\"pid\":42,\"activity\":null},\"nonce\":\"8\"}"
        );
    }

    #[test]
    fn values_map_to_lines_and_the_default_stands_for_none() {
        assert_eq!(Line::from_value(None, Line::District), Line::District);
        assert_eq!(Line::from_value(Some(0.0), Line::District), Line::Off);
        assert_eq!(Line::from_value(Some(4.0), Line::District), Line::Chapter);
        assert_eq!(Line::from_value(Some(6.0), Line::District), Line::Custom);
        // Every choice of the settings maps to the line of its name.
        for c in larp_game::settings::LINE {
            assert_eq!(Line::from_value(Some(c.value), Line::Off).name(), c.text);
        }
    }

    #[test]
    fn reply_fields_are_read() {
        let r = r#"{"cmd":"DISPATCH","data":{"v":1},"evt":"READY","nonce":null}"#;
        assert_eq!(string_field(r, "evt"), Some("READY"));
        assert_eq!(string_field(r, "cmd"), Some("DISPATCH"));
        let e = r#"{"cmd":"SET_ACTIVITY","data":{"code":4000,"message":"child \"activity\" fails"},"evt":"ERROR"}"#;
        assert_eq!(string_field(e, "message"), Some(r#"child \"activity\" fails"#));
        assert_eq!(string_field(e, "nonce"), None);
    }
}
