//! Names of the hashes the game reports in its presence fields
//! (`larp_game::hooks::Presence`). The game keeps the names of its regions,
//! activities and chapters for the console's online service, which holds
//! the texts: the game itself has only the hashes. A name is known when
//! the player's file (`discord-names.ini` beside the settings file) gives
//! it, or when it is the game's hash (Jenkins one-at-a-time, of the
//! lowercase text) of one of the labels made from the built-in names
//! below.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The game's hash of a name: Jenkins one-at-a-time over the text with
/// ASCII letters lowercased.
pub fn joaat(text: &str) -> u32 {
    let mut h: u32 = 0;
    for b in text.bytes() {
        h = h.wrapping_add(u32::from(b.to_ascii_lowercase()));
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

/// Places of the map and people, by the names shown; the labels tried for
/// each are made by [`labels`].
const KNOWN: &[&str] = &[
    "Leonida",
    "Vice City",
    "Vice Beach",
    "Vice Dale",
    "Vice Keys",
    "Downtown",
    "Little Havana",
    "Little Haiti",
    "Ocean Beach",
    "Washington Beach",
    "Starfish Island",
    "Prawn Island",
    "Leaf Links",
    "Port Gellhorn",
    "Ambrosia",
    "Grassrivers",
    "Mount Kalaga",
    "Kalaga National Park",
    "Leonida Keys",
    "Hamlet",
    "Jason",
    "Lucia",
    "Jason Duval",
    "Lucia Caminos",
];

/// The labels a name may be hashed from: its words joined by `_`, by
/// nothing or by a space, with the prefixes the game's labels use.
fn labels(name: &str) -> Vec<String> {
    let words: Vec<&str> = name.split_whitespace().collect();
    let joins = [words.join("_"), words.concat(), words.join(" ")];
    let prefixes = ["", "zone_", "region_", "district_", "area_", "pres_", "rp_", "presence_", "player_", "ig_", "char_"];
    let mut out = Vec::new();
    for j in &joins {
        for p in prefixes {
            out.push(format!("{p}{j}"));
        }
    }
    out
}

/// The built-in names by hash.
fn built_in() -> HashMap<u32, String> {
    let mut map = HashMap::new();
    for name in KNOWN {
        for label in labels(name) {
            map.entry(joaat(&label)).or_insert_with(|| (*name).to_owned());
        }
    }
    map
}

/// The names the player's file gives, by hash: lines `0x1a2b3c4d = Name`
/// (the hash as the game reports it), or `LABEL = Name` (the label's
/// hash). Sections and `;`/`#` comments are skipped.
pub fn parse(text: &str) -> HashMap<u32, String> {
    let mut map = HashMap::new();
    for line in text.trim_start_matches('\u{FEFF}').lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with([';', '#', '[']) {
            continue;
        }
        let Some((key, name)) = t.split_once('=') else { continue };
        let (key, name) = (key.trim(), name.trim());
        if key.is_empty() || name.is_empty() {
            continue;
        }
        let hash = match key.strip_prefix("0x").or_else(|| key.strip_prefix("0X")) {
            Some(hex) => match u32::from_str_radix(hex, 16) {
                Ok(h) => h,
                Err(_) => continue,
            },
            None => joaat(key),
        };
        map.insert(hash, name.to_owned());
    }
    map
}

/// What the player's file starts as.
pub const FILE_HEAD: &str = "\
; Names for what the game reports to Discord. The game reports its region (district), activity
; (mission), chapter and character as hashes; logs\\play.log lists each one it reports
; (`discord      the game reports ...`). Give a hash its name here, one a line:
;   0x1a2b3c4d = Vice Beach
; or a label whose hash it is:
;   VICE_BEACH = Vice Beach
; Read again while the game runs.
";

pub struct Names {
    built_in: HashMap<u32, String>,
    file: PathBuf,
    from_file: HashMap<u32, String>,
    stamp: Option<SystemTime>,
}

impl Names {
    pub fn new(file: PathBuf) -> Names {
        let mut n = Names { built_in: built_in(), file, from_file: HashMap::new(), stamp: None };
        if !n.file.exists() {
            let _ = std::fs::write(&n.file, FILE_HEAD);
        }
        n.refresh();
        n
    }

    pub fn path(&self) -> &Path {
        &self.file
    }

    /// Reads the player's file again if it changed; true if it did.
    pub fn refresh(&mut self) -> bool {
        let stamp = std::fs::metadata(&self.file).and_then(|m| m.modified()).ok();
        if stamp == self.stamp {
            return false;
        }
        self.stamp = stamp;
        self.from_file = std::fs::read_to_string(&self.file).map(|t| parse(&t)).unwrap_or_default();
        true
    }

    pub fn name(&self, hash: u32) -> Option<&str> {
        self.from_file.get(&hash).or_else(|| self.built_in.get(&hash)).map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joaat_matches_the_games_hash() {
        // Known values of the hash the RAGE titles use.
        assert_eq!(joaat("adder"), 0xB779A091);
        assert_eq!(joaat("ADDER"), 0xB779A091);
        assert_eq!(joaat(""), 0);
    }

    #[test]
    fn the_file_names_hashes_and_labels() {
        let m = parse("\u{FEFF}; comment\n[region]\n0x1A2B3C4D = Vice Beach\nGRASSRIVERS = Grassrivers ; not a comment\nbad line\n0xZZ = x\n = y\n");
        assert_eq!(m.get(&0x1A2B_3C4D).map(String::as_str), Some("Vice Beach"));
        assert_eq!(m.get(&joaat("grassrivers")).map(String::as_str), Some("Grassrivers ; not a comment"));
        assert_eq!(m.len(), 2);
    }

    #[test]
    fn built_in_names_cover_their_labels() {
        let b = built_in();
        assert_eq!(b.get(&joaat("VICE_BEACH")).map(String::as_str), Some("Vice Beach"));
        assert_eq!(b.get(&joaat("zone_vicebeach")).map(String::as_str), Some("Vice Beach"));
        assert_eq!(b.get(&joaat("player_lucia")).map(String::as_str), Some("Lucia"));
    }

    #[test]
    fn the_players_file_wins_and_is_read_again() {
        let dir = std::env::temp_dir().join(format!("larp-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("discord-names.ini");
        let _ = std::fs::remove_file(&file);
        let mut n = Names::new(file.clone());
        assert!(std::fs::read_to_string(&file).unwrap().starts_with("; Names"));
        let h = joaat("VICE_BEACH");
        assert_eq!(n.name(h), Some("Vice Beach"));
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&file, format!("0x{h:08x} = South Beach\n0x00000001 = One\n")).unwrap();
        // A file system's time stamp may be coarse: force the reread.
        n.stamp = None;
        assert!(n.refresh());
        assert_eq!(n.name(h), Some("South Beach"));
        assert_eq!(n.name(1), Some("One"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
