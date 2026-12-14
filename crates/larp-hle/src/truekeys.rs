//! TrueKeys built into VODKA's runtime (third-party/truekeys, GPL-3.0).
//!
//! TrueKeys brings its own keyboard & mouse controls, keycap prompts and
//! bindings. VODKA starts it on the mapped title image before the title runs
//! and tells it which device is in use, so the pad keeps its own controls and
//! prompts while the keyboard is TrueKeys'.

use std::path::Path;
use std::sync::OnceLock;

use larp_game::truekeys::Offsets;

/// TrueKeys' default bindings, as it ships them.
const DEFAULT_INI: &str = include_str!("../../../third-party/truekeys/config/truekeys.ini");
/// TrueKeys' keycap icon library, built from its assets
/// (`third-party/truekeys/tools/build_icon_library.py`).
const ICON_LIBRARY: &[u8] =
    include_bytes!("../../../third-party/truekeys/assets/built/input_icons_truekeys.gfx");

/// Writes the files TrueKeys needs when they are missing, keeping the user's.
fn provision(dir: &Path) {
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let ini = dir.join("truekeys.ini");
    if !ini.is_file() {
        let _ = std::fs::write(ini, DEFAULT_INI);
    }
    let icons = dir.join("input_icons_truekeys.gfx");
    if !icons.is_file() {
        let _ = std::fs::write(icons, ICON_LIBRARY);
    }
}

static OFFSETS: OnceLock<Option<Offsets>> = OnceLock::new();

/// Sets this build's TrueKeys addresses, before the title starts.
pub fn configure(offsets: Option<Offsets>) {
    let _ = OFFSETS.set(offsets);
}

/// Whether the launcher asked TrueKeys to drive keyboard & mouse.
pub fn active() -> bool {
    static ACTIVE: OnceLock<bool> = OnceLock::new();
    *ACTIVE.get_or_init(|| {
        std::env::var("LARP_TRUEKEYS").is_ok_and(|value| {
            matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "1" | "on" | "true" | "yes"
            )
        })
    })
}

/// Starts TrueKeys on the mapped title image, before the title runs.
pub fn start(image_base: usize) {
    if !active() {
        return;
    }
    let Some(offsets) = OFFSETS.get().and_then(|offsets| *offsets) else {
        return;
    };
    // TrueKeys keeps its ini, icon library and logs in `truekeys\` beside
    // vodka.exe; it finds that folder through this variable. The files are
    // written from this build when missing, so no installer is needed.
    let configured = std::env::var_os("LARP_TRUEKEYS_DIR").map(std::path::PathBuf::from);
    let dir = configured.or_else(|| {
        std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("truekeys")))
    });
    if let Some(dir) = dir {
        provision(&dir);
        if std::env::var_os("LARP_TRUEKEYS_DIR").is_none() {
            // SAFETY: called on the title's main thread before the title starts.
            unsafe { std::env::set_var("LARP_TRUEKEYS_DIR", dir) };
        }
    }
    truekeys_runtime::set_import_dir(offsets.import_dir);
    truekeys_runtime::truekeys_start(image_base);
}

/// Follows the device used last: a pad keeps the game's own controls and
/// prompts, the keyboard goes to TrueKeys.
pub fn set_pad_in_use(on: bool) {
    truekeys_runtime::set_pad_in_use(on);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provisions_missing_files_and_keeps_the_users() {
        let dir = std::env::temp_dir().join(format!("vodka-truekeys-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        provision(&dir);
        let ini = std::fs::read_to_string(dir.join("truekeys.ini")).unwrap();
        assert!(ini.contains("[options]"));
        assert!(dir.join("input_icons_truekeys.gfx").is_file());

        std::fs::write(dir.join("truekeys.ini"), "mine").unwrap();
        std::fs::write(dir.join("input_icons_truekeys.gfx"), b"mine").unwrap();
        provision(&dir);
        assert_eq!(std::fs::read_to_string(dir.join("truekeys.ini")).unwrap(), "mine");
        assert_eq!(std::fs::read(dir.join("input_icons_truekeys.gfx")).unwrap(), b"mine");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
