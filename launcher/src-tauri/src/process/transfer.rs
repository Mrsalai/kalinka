//! ZIP transfers run in the selected VODKA core, which knows the binary
//! record format and holds the same on-disk lock as the game and warmer.
use std::{path::Path, process::Command};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use super::{Kind, Runner, prepare_command, runtime_dir};
use crate::config::{self, Config};

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Export,
    Import,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Report {
    shaders: u64,
    pipelines: u64,
    quads: u64,
    bytes: u64,
}

fn transfer_command(config: &Config, action: Action, path: &Path) -> Result<Command> {
    ensure!(
        path.is_absolute()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
            && !path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().contains(':')),
        "Choose a ZIP file."
    );
    let verb = match action {
        Action::Export => {
            // Early feedback only. The core also publishes without overwriting
            // a file created since the save dialog was dismissed.
            ensure!(
                !path.try_exists()?,
                "This ZIP already exists. Choose a new file name."
            );
            "export"
        }
        Action::Import => {
            ensure!(path.is_file(), "The selected ZIP file does not exist.");
            "import"
        }
    };
    config::validate_path("gameDir", &config.paths.game_dir)?;
    let root = runtime_dir(&config.paths.larp_exe)?;
    let mut child = prepare_command(config, &root, Kind::CacheCheck)?;
    child
        .env("LARP_GAME_DIR", &config.paths.game_dir)
        .env_remove("LARP_TRACY_WAIT")
        .env("LARP_LOG", "error")
        .args(["cache", verb])
        .arg(path)
        .arg("--json");
    Ok(child)
}

fn failure(stderr: &[u8]) -> String {
    let stderr = String::from_utf8_lossy(stderr);
    if stderr.contains("unrecognized subcommand") || stderr.contains("unexpected argument '--json'")
    {
        return "This version of vodka.exe does not support cache transfers.".to_owned();
    }
    // Prefer the core's error over unrelated tracing and stack traces.
    let summary = stderr
        .lines()
        .find_map(|line| line.trim().strip_prefix("Error: "))
        .or_else(|| stderr.lines().rev().find(|s| !s.trim().is_empty()))
        .unwrap_or("Cache transfer failed.");
    summary.chars().take(512).collect()
}

pub fn run(runner: &Runner, config: &Config, action: Action, path: &Path) -> Result<Report> {
    ensure!(
        !runner.busy(),
        "Stop the game or current task before transferring the cache."
    );
    let output = transfer_command(config, action, path)?
        .output()
        .context("Running the VODKA cache transfer")?;
    ensure!(output.status.success(), "{}", failure(&output.stderr));
    serde_json::from_slice(&output.stdout).context("Invalid cache transfer report from vodka.exe.")
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, ffi::OsStr, fs};

    use super::*;

    fn fixture(root: &Path) -> Config {
        let mut config = Config::default();
        config.paths.game_dir = root.join("game");
        config.paths.data_dir = root.join("saved data");
        config.paths.cache_dir = root.join("cache");
        config.paths.larp_exe = root.join("vodka.exe");
        fs::create_dir(&config.paths.game_dir).unwrap();
        fs::write(config.paths.game_dir.join(config::GAME_EXE), b"stub").unwrap();
        fs::write(&config.paths.larp_exe, b"stub").unwrap();
        config
    }

    #[test]
    fn transfer_uses_the_selected_cache_and_keeps_the_zip_path_one_argument() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let config = fixture(root);
        let path = root.join("Літо & summer.ZIP");
        for (action, verb) in [(Action::Export, "export"), (Action::Import, "import")] {
            if matches!(action, Action::Import) {
                fs::write(&path, b"sample").unwrap();
            }
            let cmd = transfer_command(&config, action, &path).unwrap();
            assert_eq!(cmd.get_current_dir(), Some(root));
            assert_eq!(cmd.get_program(), config.paths.larp_exe.as_os_str());
            assert_eq!(
                cmd.get_args().collect::<Vec<_>>(),
                [
                    OsStr::new("cache"),
                    OsStr::new(verb),
                    path.as_os_str(),
                    OsStr::new("--json")
                ]
            );
            let vars: HashMap<_, _> = cmd.get_envs().collect();
            for (key, dir) in [
                ("LARP_GAME_DIR", &config.paths.game_dir),
                ("LARP_DATA_DIR", &config.paths.data_dir),
                ("LARP_CACHE_DIR", &config.paths.cache_dir),
            ] {
                assert_eq!(vars[OsStr::new(key)], Some(dir.as_os_str()));
            }
            assert_eq!(vars[OsStr::new("LARP_TRACY_WAIT")], None);
        }
        assert!(!config.paths.cache_dir.exists() && !config.paths.data_dir.exists());
        assert!(!config.paths.game_dir.join("bindings.ini").exists());
    }

    #[test]
    fn rejects_wrong_paths_overwrites_and_missing_game_before_launch() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let mut config = fixture(root);
        for bad in [
            root.join("file.png"),
            root.join("file.txt:alt.zip"),
            "relative.zip".into(),
        ] {
            assert!(transfer_command(&config, Action::Export, &bad).is_err());
        }
        let path = root.join("name.zip");
        assert!(transfer_command(&config, Action::Import, &path).is_err());
        fs::write(&path, b"unchanged").unwrap();
        assert!(transfer_command(&config, Action::Export, &path).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"unchanged");
        config.paths.game_dir.clear();
        assert!(transfer_command(&config, Action::Import, &path).is_err());
    }

    #[test]
    fn active_job_blocks_transfers_before_examining_paths() {
        let runner = Runner::default();
        for kind in [Kind::Play, Kind::Warm, Kind::Shaders, Kind::CacheCheck] {
            runner.active.lock().unwrap().kind = Some(kind);
            let error = run(
                &runner,
                &Config::default(),
                Action::Import,
                Path::new("no.zip"),
            )
            .unwrap_err();
            assert!(error.to_string().contains("Stop the game"));
        }
    }

    #[test]
    fn transfer_reports_require_counts_and_errors_are_concise() {
        let raw = r#"{"shaders":3,"pipelines":4,"quads":0,"bytes":123}"#;
        let report: Report = serde_json::from_str(raw).unwrap();
        assert_eq!(serde_json::to_string(&report).unwrap(), raw);
        assert!(serde_json::from_str::<Report>(r#"{"ready":12}"#).is_err());
        assert_eq!(
            failure(b"trace\nError: Invalid ZIP\n\nCaused by:\nstack"),
            "Invalid ZIP"
        );
        assert!(failure(b"error: unrecognized subcommand 'export'").contains("version"));
        assert!(failure(&[b'x'; 9999]).len() <= 512);
    }

    /// VODKA_TRANSFER_TEST_CORE points at a runnable vodka.exe, and
    /// VODKA_TRANSFER_TEST_LISTS at two matching recorded .bin files.
    /// The installed game and source lists are read-only inputs.
    #[test]
    #[ignore = "requires a VODKA build, LARP_GAME_DIR and private shader records"]
    fn round_trip_against_core() -> Result<()> {
        let path = |key: &str| {
            std::env::var_os(key)
                .map(std::path::PathBuf::from)
                .with_context(|| format!("Set {key}"))
        };
        let lists = path("VODKA_TRANSFER_TEST_LISTS")?;
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let runner = Runner::default();
        let mut config = Config::default();
        config.paths.larp_exe = path("VODKA_TRANSFER_TEST_CORE")?;
        config.paths.game_dir = path("LARP_GAME_DIR")?;
        config.paths.data_dir = root.join("data");
        config.paths.cache_dir = root.join("sender");
        let dir = config.paths.cache_dir.join("pipelines");
        fs::create_dir_all(&dir)?;
        for name in ["created-shaders.bin", "created-pipelines.bin"] {
            fs::copy(lists.join(name), dir.join(name))?;
        }
        fs::write(dir.join("quad-pipelines.txt"), b"")?;
        let zip = root.join("Мій cache & shaders.zip");
        let exported = run(&runner, &config, Action::Export, &zip)?;
        assert!(exported.shaders > 0 && exported.pipelines > 0);
        assert_eq!(exported.bytes, fs::metadata(&zip)?.len());
        config.paths.cache_dir = root.join("receiver");
        let imported = run(&runner, &config, Action::Import, &zip)?;
        assert_eq!(
            serde_json::to_value(&exported)?,
            serde_json::to_value(&imported)?
        );
        let repeated = run(&runner, &config, Action::Import, &zip)?;
        assert_eq!(
            (repeated.shaders, repeated.pipelines, repeated.quads),
            (0, 0, 0)
        );
        assert_eq!(repeated.bytes, exported.bytes);
        assert!(!config.paths.data_dir.exists());
        Ok(())
    }
}
