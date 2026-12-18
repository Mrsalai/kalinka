//! The overlay's language pack: the English text the menu and the panels
//! carry in, the player's language out.
//!
//! A pack is a UTF-8 text file beside the program, `locales\<code>.txt`,
//! one `English text = translation` a line, `#` for a comment. The code
//! comes from `LARP_LOCALE` (`zh-CN`, or `auto` for the system's UI
//! language), the folder from `LARP_LOCALE_DIR` or `locales\` beside the
//! executable.
//!
//! Text a pack does not name stays English, so a pack may be partial and a
//! missing or broken file changes nothing. Every line is read once, at the
//! first lookup, and the strings are kept for the process's life: the
//! panels ask for them once a frame.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;

/// The pack's entries, read at the first lookup.
static TABLE: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();

/// The code of the pack in use (`zh-CN`), or none when the text stays
/// English.
static CODE: OnceLock<Option<String>> = OnceLock::new();

/// The translation of `english` in the pack, or `english` itself when the
/// pack has none or there is no pack.
pub fn tr(english: &'static str) -> &'static str {
    TABLE.get_or_init(load).get(english).copied().unwrap_or(english)
}

/// The translation of `english` when the pack has it, for text whose
/// reference is not `'static` (a row's label handed in by the caller).
pub fn tr_any(english: &str) -> Option<&'static str> {
    TABLE.get_or_init(load).get(english).copied()
}

/// The translation of a template with `{}` in it, the hole filled: a pack
/// line's right side may move the hole (`{} deg` = `{} 度`), and a
/// translation with no hole leaves `arg` out.
pub fn tf(template: &'static str, arg: impl std::fmt::Display) -> String {
    tr(template).replacen("{}", &arg.to_string(), 1)
}

/// A template with two `{}` holes, filled left to right; a translation may
/// move them, or drop one.
pub fn tf2(template: &'static str, a: impl std::fmt::Display, b: impl std::fmt::Display) -> String {
    tf(template, a).replacen("{}", &b.to_string(), 1)
}

/// A template with three `{}` holes, filled left to right.
pub fn tf3(
    template: &'static str,
    a: impl std::fmt::Display,
    b: impl std::fmt::Display,
    c: impl std::fmt::Display,
) -> String {
    tf2(template, a, b).replacen("{}", &c.to_string(), 1)
}

/// The code of the pack in use, for the log; `None` when the text is
/// English.
pub fn active() -> Option<&'static str> {
    CODE.get_or_init(code).as_deref()
}

/// The file a pack's code is read from. A code names a file and nothing
/// more, so `..`, a separator or a drive never reach the join: `zh-CN` and
/// `pt_BR` pass, `../../secrets` is no pack.
pub fn path(coded: &str) -> Option<PathBuf> {
    if !is_code(coded) {
        return None;
    }
    let dir = std::env::var_os("LARP_LOCALE_DIR").map(PathBuf::from).or_else(|| {
        let exe = std::env::current_exe().ok()?;
        Some(exe.parent()?.join("locales"))
    })?;
    Some(dir.join(format!("{coded}.txt")))
}

/// Whether `coded` may be used as a pack's file stem: letters, digits,
/// `-` and `_`, of a length a language tag fits in.
fn is_code(coded: &str) -> bool {
    (1..=16).contains(&coded.len())
        && coded.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A pack may not be larger than this. A language pack is a few tens of
/// kilobytes; the file is read whole at the first lookup, so a file
/// pointing at something else is passed over rather than read.
const MAX_PACK: u64 = 1 << 20;

/// The code `LARP_LOCALE` names; `auto` or nothing takes the system's UI
/// language, and a code with no file behind it is no pack.
fn code() -> Option<String> {
    let named = std::env::var("LARP_LOCALE").ok();
    let chosen = match named.as_deref().map(str::trim) {
        Some("auto") | None | Some("") => system(),
        Some(other) => Some(other.to_owned()),
    }?;
    let chosen = chosen.trim().to_owned();
    if chosen.is_empty() {
        return None;
    }
    path(&chosen).filter(|p| p.is_file()).map(|_| chosen)
}

/// The UI language named by the environment; `LANG` (`zh_CN.UTF-8`) is the
/// only hint a process gets without asking the system.
fn system() -> Option<String> {
    std::env::var("LANG")
        .ok()
        .and_then(|v| v.split('.').next().map(|v| v.replace('_', "-")))
}

fn load() -> HashMap<&'static str, &'static str> {
    let Some(coded) = CODE.get_or_init(code).clone() else {
        return HashMap::new();
    };
    let Some(file) = path(&coded) else {
        return HashMap::new();
    };
    let Ok(meta) = std::fs::metadata(&file) else {
        return HashMap::new();
    };
    if meta.len() > MAX_PACK {
        return HashMap::new();
    }
    let Ok(text) = std::fs::read_to_string(&file) else {
        return HashMap::new();
    };
    // One leak for the whole file, not one a line: every key and value in
    // the map points into this string, which lives as long as the
    // process does.
    let text: &'static str = Box::leak(text.into_boxed_str());
    parse(text)
}

/// `English text = translation` a line, both sides trimmed; `#`, blank
/// lines, and a line without `=` or with an empty side are passed over, so
/// one bad line never costs the rest.
///
/// The split is at the first ` = `, or at the first `=` when a line has no
/// spaced one, which keeps an English side's own `=` (`KeyboardDriving=1`)
/// in the key. A key that itself carries ` = ` therefore has to be written
/// with the bare `=`, as the packs in `locales/` are.
fn parse<'a>(text: &'a str) -> HashMap<&'a str, &'a str> {
    let mut map = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((from, to)) = line.split_once(" = ").or_else(|| line.split_once('=')) else {
            continue;
        };
        let (from, to) = (from.trim(), to.trim());
        if from.is_empty() || to.is_empty() {
            continue;
        }
        map.insert(from, to);
    }
    map
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn a_line_is_a_pair_and_the_rest_is_passed_over() {
        let text = "# comment\n\nWindow mode = 窗口模式\nbad line\n= empty\ntoo = \nBorderless = 无边框\n";
        let map = parse(text);
        assert_eq!(map.get("Window mode"), Some(&"窗口模式"));
        assert_eq!(map.get("Borderless"), Some(&"无边框"));
        assert_eq!(map.len(), 2);
    }

    #[test]
    fn a_code_names_a_file_and_nothing_else() {
        let name = super::path("zh-CN").and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
        assert_eq!(name.as_deref(), Some("zh-CN.txt"));
        for bad in ["", "..", "../..", "../x", "a/b", "a\\b", "C:zh", "zh CN", "zh-CN-and-then-some-more"] {
            assert!(super::path(bad).is_none(), "{bad} was taken as a code");
        }
    }

    #[test]
    fn a_key_and_its_value_point_into_the_file_once() {
        let text = String::from("Window mode = 窗口模式\nBorderless = 无边框\n");
        let map = parse(&text);
        // The map borrows the text it was parsed from: no copy is kept, so
        // the two sides are slices of that one string.
        assert!(map.keys().all(|k| text.contains(*k)));
        assert!(map.values().all(|v| text.contains(*v)));
    }
}
