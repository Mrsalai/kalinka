//! Named save profiles stored under `<data_dir>/7952987A/save-profiles/<name>`.
//! The default profile (`""`) stays at `<data_dir>/7952987A/saves` so existing
//! saves and settings work unchanged without moving or copying files on switch.

use super::*;

pub(crate) const PROFILES_DIR: &str = "save-profiles";

/// Validates a single-segment save profile folder name. Empty or `"default"`
/// (case-insensitive) denotes the built-in default `saves` directory (`None`).
pub(crate) fn valid_profile_name(raw: &str) -> Option<&str> {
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

/// Validates a user-supplied profile name for creation or lookup (rejecting empty/Default).
pub(crate) fn require_profile_name(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    ensure!(!trimmed.is_empty(), "Enter a profile name.");
    ensure!(
        !trimmed.eq_ignore_ascii_case("default"),
        "\"Default\" is reserved for the main save folder."
    );
    valid_profile_name(trimmed)
        .map(str::to_owned)
        .context("Profile name cannot contain path separators, special characters, or reserved Windows names.")
}

/// Resolves the save directory for an optional profile name under `<data_dir>/7952987A`.
pub(crate) fn saves_root(title_dir: &Path, profile: Option<&str>) -> Result<PathBuf> {
    let Some(raw) = profile.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(title_dir.join("saves"));
    };
    if raw.eq_ignore_ascii_case("default") {
        return Ok(title_dir.join("saves"));
    }
    let name = valid_profile_name(raw).context("Invalid save profile name.")?;
    Ok(title_dir.join(PROFILES_DIR).join(name))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveProfile {
    /// Empty string for the built-in Default profile; otherwise the folder name.
    pub name: String,
    pub is_default: bool,
    pub path: PathBuf,
    pub slots: usize,
    pub newest: Option<u64>,
    pub label: Option<String>,
}

fn describe_profile(name: String, is_default: bool, path: PathBuf) -> SaveProfile {
    let found = inventory(&path);
    SaveProfile {
        name,
        is_default,
        path,
        slots: found.slots.len(),
        newest: found.newest,
        label: found.label,
    }
}

/// Lists the Default profile first, followed by all valid named profiles sorted alphabetically.
pub(crate) fn list(data_dir: &Path) -> Result<Vec<SaveProfile>> {
    let data_dir = crate::config::data_dir(data_dir)?;
    let title_dir = data_dir.join(TITLE);
    let mut out = vec![describe_profile(
        String::new(),
        true,
        title_dir.join("saves"),
    )];
    let root = title_dir.join(PROFILES_DIR);
    if regular_directory(&root)? {
        let mut named = Vec::new();
        for entry in fs::read_dir(&root).with_context(|| format!("Reading {}", root.display()))? {
            let entry = entry?;
            let path = entry.path();
            let meta = fs::symlink_metadata(&path)?;
            if !meta.is_dir() || linked(&meta) {
                continue;
            }
            let Some(name) = entry
                .file_name()
                .to_str()
                .and_then(valid_profile_name)
                .map(str::to_owned)
            else {
                continue;
            };
            named.push(describe_profile(name, false, path));
        }
        named.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
        out.extend(named);
    }
    Ok(out)
}

/// Creates a new empty save profile folder under `<data_dir>/7952987A/save-profiles/<name>`.
pub(crate) fn create(data_dir: &Path, raw_name: &str) -> Result<SaveProfile> {
    let name = require_profile_name(raw_name)?;
    let data_dir = crate::config::data_dir(data_dir)?;
    let root = data_dir.join(TITLE).join(PROFILES_DIR);
    if root.try_exists()? {
        ensure!(regular_directory(&root)?, "Invalid save-profiles directory.");
        for entry in fs::read_dir(&root).with_context(|| format!("Reading {}", root.display()))? {
            let entry = entry?;
            if entry
                .file_name()
                .to_str()
                .is_some_and(|existing| existing.eq_ignore_ascii_case(&name))
            {
                bail!("A save profile named \"{name}\" already exists.");
            }
        }
    } else {
        fs::create_dir_all(&root).with_context(|| format!("Creating {}", root.display()))?;
    }
    let dir = root.join(&name);
    fs::create_dir(&dir).with_context(|| format!("Creating {}", dir.display()))?;
    Ok(describe_profile(name, false, dir))
}

/// Deletes a named save profile directory (refusing Default and symlinks).
pub(crate) fn delete(data_dir: &Path, raw_name: &str) -> Result<()> {
    let name = require_profile_name(raw_name)?;
    let data_dir = crate::config::data_dir(data_dir)?;
    let root = data_dir.join(TITLE).join(PROFILES_DIR);
    ensure!(regular_directory(&root)?, "Save profile \"{name}\" does not exist.");
    let dir = root.join(&name);
    ensure!(
        regular_directory(&dir)?,
        "Save profile \"{name}\" does not exist."
    );
    fs::remove_dir_all(&dir).with_context(|| format!("Removing {}", dir.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_lifecycle_and_validation() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path();

        let initial = list(data).unwrap();
        assert_eq!(initial.len(), 1);
        assert!(initial[0].is_default);
        assert_eq!(initial[0].name, "");

        // Reject invalid / reserved names
        for bad in ["", "Default", "default", "../evil", "a/b", r"a\b", "CON", "foo."] {
            assert!(create(data, bad).is_err(), "expected error for {bad:?}");
        }

        let p = create(data, "Hailie").unwrap();
        assert_eq!(p.name, "Hailie");
        assert!(!p.is_default);
        assert!(p.path.is_dir());

        // Case-insensitive duplicate rejection
        assert!(create(data, "hailie").is_err());

        let after = list(data).unwrap();
        assert_eq!(after.len(), 2);
        assert_eq!(after[1].name, "Hailie");

        // Cannot delete Default
        assert!(delete(data, "").is_err());
        assert!(delete(data, "Default").is_err());

        delete(data, "Hailie").unwrap();
        assert_eq!(list(data).unwrap().len(), 1);
    }
}
