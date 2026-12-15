//! Single source of truth for save-profile folder-name validation, shared
//! between the `larp-hle` runtime (`Title::saves`) and the Tauri launcher.

/// Validates a single-segment save profile folder name. Empty or `"default"`
/// (case-insensitive) denotes the built-in default `saves` directory (`None`).
pub fn valid_save_profile(raw: &str) -> Option<&str> {
    let name = raw.trim();
    if name.is_empty() || name.len() > 64 || name.eq_ignore_ascii_case("default") {
        return None;
    }
    if name.starts_with('.') || name.ends_with('.') || name.contains("..") {
        return None;
    }
    if name
        .chars()
        .any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
    {
        return None;
    }
    let stem = name.split('.').next().unwrap_or(name);
    let reserved = matches!(
        stem.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    );
    if reserved {
        return None;
    }
    Some(name)
}
