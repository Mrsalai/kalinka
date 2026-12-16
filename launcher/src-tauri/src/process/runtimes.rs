use super::*;

pub fn runtime_dir(exe: &Path) -> Result<PathBuf> {
    config::validate_path("larpExe", exe)?;
    Ok(exe
        .parent()
        .context("The LARP executable needs a parent directory")?
        .to_owned())
}

pub(super) fn resolve_runtime_dir(
    root: &Path,
    game_dir: &Path,
    subdir: &str,
    marker: &str,
) -> Option<PathBuf> {
    [root.join(subdir), game_dir.join("bin").join(subdir)]
        .into_iter()
        .find(|dir| dir.join(marker).is_file())
}

pub(super) fn resolve_mfg_unlocker(
    root: &Path,
    game_dir: &Path,
    launch: &config::LaunchOptions,
    streamline_present: bool,
) -> Result<Option<PathBuf>> {
    if !launch.use_mfg_unlocker || !streamline_present {
        return Ok(None);
    }
    if !launch.mfg_unlocker.as_os_str().is_empty() {
        config::validate_path("mfgUnlocker", &launch.mfg_unlocker)?;
        return Ok(Some(launch.mfg_unlocker.clone()));
    }
    Ok([
        root.join("mfg").join("MFGUnlocker.dll"),
        game_dir.join("bin").join("mfg").join("MFGUnlocker.dll"),
    ]
    .into_iter()
    .find(|file| file.is_file()))
}

/// The MFG Unlocker's overlay settings, beside the working directory.
pub(super) const MFG_UI_INI: &str = "RTX40MFG-UI.ini";

/// Default MFG Unlocker menu hotkey (`VK_INSERT`, 45), avoiding the upstream
/// Backspace default (`VK_BACK`, 8) that conflicts with VODKA's B/Cancel bind.
const MFG_DEFAULT_TOGGLE_KEY: &str = "45";

/// `text` (an `RTX40MFG-UI.ini`) with `[Overlay] FirstLaunchMenuShown=1` (so
/// the unlocker does not open its menu over the game on the first start) and a
/// default `ToggleKey=45` (`Insert`) when unset, or `None` when both are
/// already configured. Existing `ToggleKey` values are preserved.
pub(super) fn mfg_menu_marked_seen(text: &str) -> Option<String> {
    let eol = if text.contains("\r\n") || !text.contains('\n') {
        "\r\n"
    } else {
        "\n"
    };
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let mut section = String::new();
    let mut overlay_end = None;
    let mut has_seen = false;
    let mut has_toggle_key = false;
    let mut changed = false;

    for (i, line) in lines.iter_mut().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with(';') || trimmed.starts_with('#') {
            if section == "[overlay]" {
                overlay_end = Some(i + 1);
            }
            continue;
        }
        if trimmed.starts_with('[') {
            section = trimmed.to_ascii_lowercase();
            if section == "[overlay]" {
                overlay_end = Some(i + 1);
            }
            continue;
        }
        if section == "[overlay]" {
            if !trimmed.is_empty() {
                overlay_end = Some(i + 1);
            }
            if let Some((key, value)) = trimmed.split_once('=') {
                let key = key.trim();
                if !has_seen && key.eq_ignore_ascii_case("FirstLaunchMenuShown") {
                    has_seen = true;
                    if value.trim() != "1" {
                        *line = "FirstLaunchMenuShown=1".to_owned();
                        changed = true;
                    }
                } else if key.eq_ignore_ascii_case("ToggleKey") {
                    has_toggle_key = true;
                }
            }
        }
    }

    let mut to_insert = Vec::new();
    if !has_seen {
        to_insert.push("FirstLaunchMenuShown=1".to_owned());
    }
    if !has_toggle_key {
        to_insert.push(format!("ToggleKey={MFG_DEFAULT_TOGGLE_KEY}"));
    }
    if !to_insert.is_empty() {
        changed = true;
        match overlay_end {
            Some(mut at) => {
                for entry in to_insert {
                    lines.insert(at, entry);
                    at += 1;
                }
            }
            None => {
                if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                    lines.push(String::new());
                }
                lines.push("[Overlay]".to_owned());
                lines.extend(to_insert);
            }
        }
    }

    changed.then(|| lines.join(eol) + eol)
}

pub(super) fn mark_mfg_menu_seen(root: &Path) {
    // VODKA already configures the unlocker: keep its first-launch menu closed
    // and avoid its Backspace default hotkey.
    let ini = root.join(MFG_UI_INI);
    // Only a missing file is an empty one: a file that cannot be read as
    // text keeps the user's settings instead of being replaced.
    let text = match fs::read_to_string(&ini) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(String::new()),
        Err(error) => {
            eprintln!("could not read {}: {error}", ini.display());
            None
        }
    };
    if let Some(seen) = text.as_deref().and_then(mfg_menu_marked_seen)
        && let Err(error) = fs::write(&ini, seen)
    {
        eprintln!("could not write {}: {error}", ini.display());
    }
}
