//! Neural rendering on Radeon RX 7000 and RX 9000 cards (`dlss::nr::amd` in
//! the core): `nr\vodka_nr.dll` from the `amd-nr` runtime package, and the
//! model the player makes from an `nvngx_dlssnr.dll` of their own with
//! `dlssnr_extract_model.exe` from the same package. Neither NVIDIA's DLL
//! nor its weights are downloaded or shipped: the launcher only runs the
//! extractor on the file the player picks.
//!
//! Adapted from VGLALALA/vodka-rdna (c65553c, fc8ed76, f6ac979).

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use serde::Serialize;

pub const FOLDER: &str = "nr";
pub const LIBRARY: &str = "vodka_nr.dll";
pub const EXTRACTOR: &str = "dlssnr_extract_model.exe";
const MODEL_DIR: &str = "dlssnr-amd";
/// The model files the core looks for. One is enough.
const MODEL_FILES: &[&str] = &["CC_SMALL_FP8.bin", "CC_SILVER_AARDWOLD.bin"];
/// The `nvngx_dlssnr.dll` versions the extractor reads.
pub const SUPPORTED_DLLS: &[&str] = &["310.9.16", "310.8.0"];

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub library: bool,
    pub extractor: bool,
    pub model: bool,
    pub supported_dlls: &'static [&'static str],
}

/// The folder the core loads the library from: `nr` beside it. The core
/// also honours `LARP_NR_PATH` from the environment it is started with.
fn folder(root: &Path) -> PathBuf {
    root.join(FOLDER)
}

pub fn status(root: &Path) -> Status {
    let folder = folder(root);
    Status {
        library: folder.join(LIBRARY).is_file(),
        extractor: folder.join(EXTRACTOR).is_file(),
        model: has_model(&folder),
        supported_dlls: SUPPORTED_DLLS,
    }
}

fn has_model(folder: &Path) -> bool {
    let data = folder.join(MODEL_DIR);
    MODEL_FILES.iter().any(|model| data.join(model).is_file())
}

/// Runs `dlssnr_extract_model.exe <dll> <nr>\dlssnr-amd` (no shell) on the
/// player's own `nvngx_dlssnr.dll`, and returns what it printed.
pub fn extract_model(root: &Path, dll: &Path) -> Result<String> {
    let folder = folder(root);
    ensure!(
        dll.is_absolute() && dll.is_file(),
        "Choose your nvngx_dlssnr.dll"
    );
    ensure!(
        dll.file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("nvngx_dlssnr.dll")),
        "Choose a file named nvngx_dlssnr.dll"
    );
    let extractor = folder.join(EXTRACTOR);
    ensure!(
        extractor.is_file(),
        "{EXTRACTOR} is missing. Install Neural Rendering for AMD in System → Runtimes first."
    );
    let target = folder.join(MODEL_DIR);
    fs::create_dir_all(&target).with_context(|| format!("Creating {}", target.display()))?;
    let output = crate::platform::command(&extractor)
        .arg(dll)
        .arg(&target)
        .current_dir(&folder)
        .output()
        .with_context(|| format!("Starting {}", extractor.display()))?;
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    let errors = String::from_utf8_lossy(&output.stderr);
    if !errors.trim().is_empty() {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&errors);
    }
    let text = text.trim().to_owned();
    ensure!(
        output.status.success(),
        "The model could not be extracted (exit code {}). Use nvngx_dlssnr.dll {}.{}",
        output
            .status
            .code()
            .map_or_else(|| "none".into(), |code| code.to_string()),
        SUPPORTED_DLLS.join(" or "),
        if text.is_empty() {
            String::new()
        } else {
            format!("\n{text}")
        }
    );
    ensure!(
        has_model(&folder),
        "The extractor finished but made no model. Use nvngx_dlssnr.dll {}.",
        SUPPORTED_DLLS.join(" or ")
    );
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_names_the_library_extractor_and_model() {
        let temp = tempfile::tempdir().unwrap();
        let empty = Status {
            library: false,
            extractor: false,
            model: false,
            supported_dlls: SUPPORTED_DLLS,
        };
        assert_eq!(status(temp.path()), empty);
        let nr = temp.path().join(FOLDER);
        fs::create_dir_all(nr.join(MODEL_DIR)).unwrap();
        fs::write(nr.join(LIBRARY), b"").unwrap();
        fs::write(nr.join(EXTRACTOR), b"").unwrap();
        assert!(
            !status(temp.path()).model,
            "an empty model folder is no model"
        );
        fs::write(nr.join(MODEL_DIR).join("CC_SMALL_FP8.bin"), b"").unwrap();
        assert_eq!(
            status(temp.path()),
            Status {
                library: true,
                extractor: true,
                model: true,
                ..empty
            }
        );
    }

    #[test]
    fn extraction_only_takes_the_players_dlssnr_dll() {
        let temp = tempfile::tempdir().unwrap();
        let other = temp.path().join("other.dll");
        fs::write(&other, b"").unwrap();
        assert!(
            extract_model(temp.path(), &other)
                .unwrap_err()
                .to_string()
                .contains("named")
        );
        assert!(
            extract_model(temp.path(), Path::new("nvngx_dlssnr.dll")).is_err(),
            "relative"
        );
        let dll = temp.path().join("nvngx_dlssnr.dll");
        fs::write(&dll, b"").unwrap();
        let error = extract_model(temp.path(), &dll).unwrap_err().to_string();
        assert!(error.contains(EXTRACTOR), "{error}");
    }
}
