//! Pure-Rust JSON persistence for VODKA's local achievements store
//! (`<data_dir>/<TITLE_ID>/achievements.json`) and optional user-supplied
//! display metadata (`achievements_catalog.json`).
//!
//! Kept free of external crates so `launcher/src-tauri` can include this file
//! directly via `#[path = ...]` without pulling in `larp-hle`.

use std::fs;
use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

pub const STORE_VERSION: u32 = 1;
pub const FILE_NAME: &str = "achievements.json";
pub const CATALOG_FILE_NAME: &str = "achievements_catalog.json";
pub const PLATINUM_XBOX_ID: u32 = 1000;

/// One tracked achievement entry persisted to `achievements.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AchievementRecord {
    /// Zero-based index in the title's achievement table (0..54 for retail 1.0.2.1).
    pub index: u32,
    /// Xbox achievement numeric ID (1000 for Platinum, 1..=54 for standard entries).
    pub xbox_id: u32,
    /// Canonical string ID as sent over XSAPI (e.g. `"1"`, `"1000"`).
    pub id: String,
    /// Title-internal hash identifier (0 when absent or for Platinum).
    pub name_hash: u32,
    /// Optional human-readable title (from user catalog or title metadata).
    pub title: Option<String>,
    /// Optional human-readable description.
    pub description: Option<String>,
    /// Optional Gamerscore value.
    pub gamerscore: Option<u32>,
    /// Current discrete progress value (`0..=max_progress`).
    pub progress: u32,
    /// Target discrete progress value (`1` for one-shot achievements).
    pub max_progress: u32,
    /// Completion percentage (`0..=100`).
    pub percent: u32,
    /// Whether the achievement has been unlocked.
    pub unlocked: bool,
    /// Unix epoch timestamp (seconds) when first unlocked.
    pub unlocked_at: Option<u64>,
    /// Unix epoch timestamp (seconds) of the last update.
    pub updated_at: u64,
}

impl AchievementRecord {
    pub fn is_platinum(&self) -> bool {
        self.xbox_id == PLATINUM_XBOX_ID
    }

    /// Best available display title, falling back to a clean ID label when no
    /// catalog entry exists.
    pub fn display_title(&self) -> String {
        if let Some(title) = self.title.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            return title.to_owned();
        }
        if self.is_platinum() {
            "Platinum Trophy".to_owned()
        } else {
            format!("Achievement #{}", self.id)
        }
    }

    /// Best available description/subtitle for in-game display.
    pub fn display_subtitle(&self) -> String {
        if let Some(desc) = self.description.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            return desc.to_owned();
        }
        if self.is_platinum() {
            "Unlock every other achievement".to_owned()
        } else if self.max_progress > 1 {
            format!("ID {} · {}/{}", self.id, self.progress, self.max_progress)
        } else {
            format!("ID {}", self.id)
        }
    }
}

/// Top-level document stored in `<data_dir>/<TITLE_ID>/achievements.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AchievementStore {
    pub version: u32,
    pub title_id: String,
    pub updated_at: u64,
    pub achievements: Vec<AchievementRecord>,
}

impl AchievementStore {
    pub fn empty(title_id: impl Into<String>) -> Self {
        Self {
            version: STORE_VERSION,
            title_id: title_id.into(),
            updated_at: 0,
            achievements: Vec::new(),
        }
    }

    pub fn unlocked_count(&self) -> usize {
        self.achievements.iter().filter(|a| a.unlocked).count()
    }

    pub fn total_count(&self) -> usize {
        self.achievements.len()
    }

    pub fn earned_gamerscore(&self) -> u32 {
        self.achievements
            .iter()
            .filter(|a| a.unlocked)
            .filter_map(|a| a.gamerscore)
            .sum()
    }

    pub fn total_gamerscore(&self) -> u32 {
        self.achievements.iter().filter_map(|a| a.gamerscore).sum()
    }

    /// Applies optional metadata from an `achievements_catalog.json` beside `achievements.json`.
    pub fn apply_catalog(&mut self, catalog: &[CatalogEntry]) {
        for entry in catalog {
            let target = self.achievements.iter_mut().find(|a| {
                entry.id.as_deref().is_some_and(|id| a.id == id)
                    || entry.xbox_id.is_some_and(|xid| a.xbox_id == xid)
                    || entry.index.is_some_and(|idx| a.index == idx)
                    || entry.name_hash.is_some_and(|h| h != 0 && a.name_hash == h)
            });
            if let Some(rec) = target {
                if let Some(t) = entry.title.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    rec.title = Some(t.to_owned());
                }
                if let Some(d) = entry.description.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    rec.description = Some(d.to_owned());
                }
                if let Some(g) = entry.gamerscore {
                    rec.gamerscore = Some(g);
                }
            }
        }
    }
}

/// Optional display metadata entry loaded from `achievements_catalog.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CatalogEntry {
    pub id: Option<String>,
    pub index: Option<u32>,
    pub xbox_id: Option<u32>,
    pub name_hash: Option<u32>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub gamerscore: Option<u32>,
}

pub fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Formats a Unix UTC timestamp as `YYYY-MM-DD HH:MM` without external crates.
pub fn format_utc_datetime(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    // Howard Hinnant's civil-from-days algorithm.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02} UTC")
}

/// Loads `achievements.json` from `path` (returning an empty store if missing)
/// and overlays any `achievements_catalog.json` in the same directory.
pub fn load_from_path(path: &Path, default_title_id: &str) -> io::Result<AchievementStore> {
    let mut store = match fs::read_to_string(path) {
        Ok(text) => parse_store(&text, default_title_id)
            .unwrap_or_else(|| AchievementStore::empty(default_title_id)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => AchievementStore::empty(default_title_id),
        Err(e) => return Err(e),
    };
    if let Some(dir) = path.parent() {
        let catalog_path = dir.join(CATALOG_FILE_NAME);
        if let Ok(text) = fs::read_to_string(&catalog_path) {
            if let Some(entries) = parse_catalog(&text) {
                store.apply_catalog(&entries);
            }
        }
    }
    Ok(store)
}

/// Writes `store` atomically to `path` via a sibling temporary file + rename.
pub fn save_to_path(path: &Path, store: &AchievementStore) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let json = serialize_store(store);
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json.as_bytes())?;
    if fs::rename(&tmp, path).is_err() {
        // On Windows `rename` can fail if the target is briefly locked by another reader;
        // fall back to overwriting directly and clean up the temporary file.
        let res = fs::write(path, json.as_bytes());
        let _ = fs::remove_file(&tmp);
        return res;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// JSON serialization
// ---------------------------------------------------------------------------

fn write_json_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

pub fn serialize_store(store: &AchievementStore) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(store.achievements.len() * 220 + 128);
    out.push_str("{\n  \"version\": ");
    let _ = write!(out, "{},\n  \"titleId\": ", store.version);
    write_json_str(&mut out, &store.title_id);
    let _ = write!(out, ",\n  \"updatedAt\": {},\n  \"achievements\": [", store.updated_at);
    for (i, a) in store.achievements.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str("\n    {\n      \"index\": ");
        let _ = write!(out, "{},\n      \"xboxId\": {},\n      \"id\": ", a.index, a.xbox_id);
        write_json_str(&mut out, &a.id);
        let _ = write!(out, ",\n      \"nameHash\": {},\n      \"title\": ", a.name_hash);
        match &a.title {
            Some(t) => write_json_str(&mut out, t),
            None => out.push_str("null"),
        }
        out.push_str(",\n      \"description\": ");
        match &a.description {
            Some(d) => write_json_str(&mut out, d),
            None => out.push_str("null"),
        }
        out.push_str(",\n      \"gamerscore\": ");
        match a.gamerscore {
            Some(g) => {
                let _ = write!(out, "{g}");
            }
            None => out.push_str("null"),
        }
        let _ = write!(
            out,
            ",\n      \"progress\": {},\n      \"maxProgress\": {},\n      \"percent\": {},\n      \"unlocked\": {},\n      \"unlockedAt\": ",
            a.progress, a.max_progress, a.percent, a.unlocked
        );
        match a.unlocked_at {
            Some(ts) => {
                let _ = write!(out, "{ts}");
            }
            None => out.push_str("null"),
        }
        let _ = write!(out, ",\n      \"updatedAt\": {}\n    }}", a.updated_at);
    }
    if !store.achievements.is_empty() {
        out.push_str("\n  ");
    }
    out.push_str("]\n}\n");
    out
}

// ---------------------------------------------------------------------------
// Minimal standards-compliant JSON parser
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum Json {
    Null,
    Bool(bool),
    Num(i64),
    Str(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    fn as_object(&self) -> Option<&[(String, Json)]> {
        match self {
            Json::Object(map) => Some(map),
            _ => None,
        }
    }

    fn field(&self, key: &str) -> Option<&Json> {
        self.as_object()?
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }

    fn as_u64(&self) -> Option<u64> {
        match self {
            Json::Num(n) if *n >= 0 => Some(*n as u64),
            _ => None,
        }
    }

    fn as_u32(&self) -> Option<u32> {
        self.as_u64().and_then(|n| u32::try_from(n).ok())
    }

    fn as_bool(&self) -> Option<bool> {
        match self {
            Json::Bool(b) => Some(*b),
            _ => None,
        }
    }

    fn as_array(&self) -> Option<&[Json]> {
        match self {
            Json::Array(a) => Some(a),
            _ => None,
        }
    }
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(input: &'a str) -> Self {
        let bytes = input.strip_prefix('\u{feff}').unwrap_or(input).as_bytes();
        Self { bytes, pos: 0 }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len()
            && matches!(self.bytes[self.pos], b' ' | b'\t' | b'\n' | b'\r')
        {
            self.pos += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.bytes.get(self.pos).copied()
    }

    fn parse_value(&mut self) -> Option<Json> {
        match self.peek()? {
            b'{' => self.parse_object(),
            b'[' => self.parse_array(),
            b'"' => self.parse_string().map(Json::Str),
            b't' => self.eat(b"true").then_some(Json::Bool(true)),
            b'f' => self.eat(b"false").then_some(Json::Bool(false)),
            b'n' => self.eat(b"null").then_some(Json::Null),
            b'-' | b'0'..=b'9' => self.parse_number(),
            _ => None,
        }
    }

    fn eat(&mut self, literal: &[u8]) -> bool {
        if self.bytes[self.pos..].starts_with(literal) {
            self.pos += literal.len();
            true
        } else {
            false
        }
    }

    fn parse_number(&mut self) -> Option<Json> {
        let start = self.pos;
        if self.bytes.get(self.pos) == Some(&b'-') {
            self.pos += 1;
        }
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
            self.pos += 1;
        }
        let int_end = self.pos;
        if self.bytes.get(self.pos) == Some(&b'.') {
            self.pos += 1;
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
        }
        if matches!(self.bytes.get(self.pos), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.bytes.get(self.pos), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
        }
        let s = std::str::from_utf8(&self.bytes[start..int_end]).ok()?;
        let n = s.parse::<i64>().ok()?;
        Some(Json::Num(n))
    }

    fn parse_string(&mut self) -> Option<String> {
        if self.bytes.get(self.pos) != Some(&b'"') {
            return None;
        }
        self.pos += 1;
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            self.pos += 1;
            if b == b'"' {
                return Some(out);
            }
            if b == b'\\' {
                let esc = *self.bytes.get(self.pos)?;
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\x08'),
                    b'f' => out.push('\x0c'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let hex = std::str::from_utf8(self.bytes.get(self.pos..self.pos + 4)?).ok()?;
                        self.pos += 4;
                        let code = u16::from_str_radix(hex, 16).ok()?;
                        if (0xD800..=0xDBFF).contains(&code)
                            && self.bytes.get(self.pos..self.pos + 2) == Some(b"\\u")
                        {
                            let low_hex = std::str::from_utf8(
                                self.bytes.get(self.pos + 2..self.pos + 6)?,
                            )
                            .ok()?;
                            let low = u16::from_str_radix(low_hex, 16).ok()?;
                            self.pos += 6;
                            let cp = 0x10000
                                + (((u32::from(code) - 0xD800) << 10) | (u32::from(low) - 0xDC00));
                            out.push(char::from_u32(cp).unwrap_or('\u{FFFD}'));
                        } else {
                            out.push(char::from_u32(u32::from(code)).unwrap_or('\u{FFFD}'));
                        }
                    }
                    _ => return None,
                }
            } else if b < 0x80 {
                out.push(b as char);
            } else {
                // Multi-byte UTF-8 sequence starting at `self.pos - 1`.
                let start = self.pos - 1;
                let rest = std::str::from_utf8(&self.bytes[start..]).ok()?;
                let ch = rest.chars().next()?;
                out.push(ch);
                self.pos = start + ch.len_utf8();
            }
        }
        None
    }

    fn parse_array(&mut self) -> Option<Json> {
        self.pos += 1; // '['
        let mut items = Vec::new();
        if self.peek()? == b']' {
            self.pos += 1;
            return Some(Json::Array(items));
        }
        loop {
            items.push(self.parse_value()?);
            match self.peek()? {
                b',' => self.pos += 1,
                b']' => {
                    self.pos += 1;
                    return Some(Json::Array(items));
                }
                _ => return None,
            }
        }
    }

    fn parse_object(&mut self) -> Option<Json> {
        self.pos += 1; // '{'
        let mut fields = Vec::new();
        if self.peek()? == b'}' {
            self.pos += 1;
            return Some(Json::Object(fields));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            if self.peek()? != b':' {
                return None;
            }
            self.pos += 1;
            let value = self.parse_value()?;
            fields.push((key, value));
            match self.peek()? {
                b',' => self.pos += 1,
                b'}' => {
                    self.pos += 1;
                    return Some(Json::Object(fields));
                }
                _ => return None,
            }
        }
    }
}

pub fn parse_store(text: &str, default_title_id: &str) -> Option<AchievementStore> {
    let root = Parser::new(text).parse_value()?;
    let version = root.field("version").and_then(Json::as_u32).unwrap_or(STORE_VERSION);
    let title_id = root
        .field("titleId")
        .and_then(Json::as_str)
        .unwrap_or(default_title_id)
        .to_owned();
    let updated_at = root.field("updatedAt").and_then(Json::as_u64).unwrap_or(0);
    let mut achievements = Vec::new();
    if let Some(items) = root.field("achievements").and_then(Json::as_array) {
        for item in items {
            let id = match item.field("id").and_then(Json::as_str) {
                Some(s) => s.to_owned(),
                None => continue,
            };
            let xbox_id = item
                .field("xboxId")
                .and_then(Json::as_u32)
                .unwrap_or_else(|| id.parse::<u32>().unwrap_or(0));
            let index = item
                .field("index")
                .and_then(Json::as_u32)
                .unwrap_or(achievements.len() as u32);
            let max_progress = item
                .field("maxProgress")
                .and_then(Json::as_u32)
                .unwrap_or(1)
                .max(1);
            let unlocked = item.field("unlocked").and_then(Json::as_bool).unwrap_or(false);
            let percent = item
                .field("percent")
                .and_then(Json::as_u32)
                .unwrap_or(if unlocked { 100 } else { 0 })
                .min(100);
            let progress = item
                .field("progress")
                .and_then(Json::as_u32)
                .unwrap_or(if unlocked { max_progress } else { 0 })
                .min(max_progress);
            achievements.push(AchievementRecord {
                index,
                xbox_id,
                id,
                name_hash: item.field("nameHash").and_then(Json::as_u32).unwrap_or(0),
                title: item.field("title").and_then(Json::as_str).map(str::to_owned),
                description: item.field("description").and_then(Json::as_str).map(str::to_owned),
                gamerscore: item.field("gamerscore").and_then(Json::as_u32),
                progress,
                max_progress,
                percent,
                unlocked: unlocked || percent >= 100,
                unlocked_at: item.field("unlockedAt").and_then(Json::as_u64),
                updated_at: item.field("updatedAt").and_then(Json::as_u64).unwrap_or(0),
            });
        }
    }
    Some(AchievementStore { version, title_id, updated_at, achievements })
}

pub fn parse_catalog(text: &str) -> Option<Vec<CatalogEntry>> {
    let root = Parser::new(text).parse_value()?;
    let items = root
        .as_array()
        .or_else(|| root.field("achievements").and_then(Json::as_array))?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        out.push(CatalogEntry {
            id: item
                .field("id")
                .and_then(|v| v.as_str().map(str::to_owned).or_else(|| v.as_u64().map(|n| n.to_string()))),
            index: item.field("index").and_then(Json::as_u32),
            xbox_id: item.field("xboxId").and_then(Json::as_u32),
            name_hash: item.field("nameHash").and_then(Json::as_u32),
            title: item.field("title").and_then(Json::as_str).map(str::to_owned),
            description: item.field("description").and_then(Json::as_str).map(str::to_owned),
            gamerscore: item.field("gamerscore").and_then(Json::as_u32),
        });
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_round_trip_preserves_unicode_escapes_and_optional_fields() {
        let store = AchievementStore {
            version: STORE_VERSION,
            title_id: "7952987A".into(),
            updated_at: 1_765_845_200,
            achievements: vec![
                AchievementRecord {
                    index: 0,
                    xbox_id: 1000,
                    id: "1000".into(),
                    name_hash: 0,
                    title: Some("Vice \"Legend\" — 100%".into()),
                    description: Some("Line 1\nLine 2 \\ ok".into()),
                    gamerscore: Some(100),
                    progress: 1,
                    max_progress: 1,
                    percent: 100,
                    unlocked: true,
                    unlocked_at: Some(1_765_845_100),
                    updated_at: 1_765_845_200,
                },
                AchievementRecord {
                    index: 13,
                    xbox_id: 13,
                    id: "13".into(),
                    name_hash: 0x8B8F_6D07,
                    title: None,
                    description: None,
                    gamerscore: None,
                    progress: 42,
                    max_progress: 100,
                    percent: 42,
                    unlocked: false,
                    unlocked_at: None,
                    updated_at: 1_765_845_150,
                },
            ],
        };
        let encoded = serialize_store(&store);
        let decoded = parse_store(&encoded, "00000000").expect("valid json");
        assert_eq!(decoded, store);
    }

    #[test]
    fn catalog_merges_titles_and_gamerscore_by_id_or_index() {
        let mut store = AchievementStore::empty("7952987A");
        store.achievements.push(AchievementRecord {
            index: 1,
            xbox_id: 1,
            id: "1".into(),
            name_hash: 123,
            title: None,
            description: None,
            gamerscore: None,
            progress: 1,
            max_progress: 1,
            percent: 100,
            unlocked: true,
            unlocked_at: Some(10),
            updated_at: 10,
        });
        let catalog = parse_catalog(
            r#"{"achievements":[{"id":"1","title":"Welcome Back","description":"Start the story","gamerscore":15}]}"#,
        )
        .unwrap();
        store.apply_catalog(&catalog);
        assert_eq!(store.achievements[0].display_title(), "Welcome Back");
        assert_eq!(store.achievements[0].display_subtitle(), "Start the story");
        assert_eq!(store.earned_gamerscore(), 15);
    }

    #[test]
    fn utc_datetime_formats_epoch_and_modern_timestamps() {
        assert_eq!(format_utc_datetime(0), "1970-01-01 00:00 UTC");
        assert_eq!(format_utc_datetime(1_765_845_200), "2025-12-16 00:33 UTC");
    }
}
