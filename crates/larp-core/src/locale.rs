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

/// The file a pack's code is read from.
pub fn path(coded: &str) -> Option<PathBuf> {
    let dir = std::env::var_os("LARP_LOCALE_DIR").map(PathBuf::from).or_else(|| {
        let exe = std::env::current_exe().ok()?;
        Some(exe.parent()?.join("locales"))
    })?;
    Some(dir.join(format!("{coded}.txt")))
}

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
    let Ok(text) = std::fs::read_to_string(&file) else {
        return HashMap::new();
    };
    parse(&text)
}

/// `English text = translation` a line, both sides trimmed; `#`, blank
/// lines, and a line without `=` or with an empty side are passed over, so
/// one bad line never costs the rest.
fn parse(text: &str) -> HashMap<&'static str, &'static str> {
    let mut map = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // ` = ` first, so an English line's own `=` (`KeyboardDriving=1`)
        // stays in the key; a line without the spaces still splits.
        let Some((from, to)) = line.split_once(" = ").or_else(|| line.split_once('=')) else {
            continue;
        };
        let (from, to) = (from.trim(), to.trim());
        if from.is_empty() || to.is_empty() {
            continue;
        }
        let from: &'static str = Box::leak(from.to_owned().into_boxed_str());
        let to: &'static str = Box::leak(to.to_owned().into_boxed_str());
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
}
