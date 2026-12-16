//! Tauri backend commands for reading and managing VODKA's local achievements
//! store (`<data_dir>/<TITLE_ID>/achievements.json`).

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde::Serialize;
use tauri::{State, async_runtime};

use crate::{Launcher, Reply, begin_operation, reply, save_import::TITLE};

// Share the runtime's zero-dependency JSON store directly.
#[allow(dead_code)]
#[path = "../../../crates/larp-hle/src/achievements/store.rs"]
mod store;

const RESET_BUSY: &str = "Stop the current operation before resetting achievements.";

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AchievementItem {
    pub index: u32,
    pub xbox_id: u32,
    pub id: String,
    pub name_hash: u32,
    pub title: String,
    pub description: String,
    pub gamerscore: Option<u32>,
    pub progress: u32,
    pub max_progress: u32,
    pub percent: u32,
    pub unlocked: bool,
    pub platinum: bool,
    pub unlocked_at: Option<u64>,
    pub updated_at: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AchievementsOverview {
    pub title_id: String,
    pub file_path: PathBuf,
    pub catalog_path: PathBuf,
    pub file_exists: bool,
    pub has_catalog: bool,
    pub total: usize,
    pub unlocked: usize,
    pub in_progress: usize,
    pub completion_percent: u32,
    pub earned_gamerscore: u32,
    pub total_gamerscore: u32,
    pub updated_at: u64,
    pub achievements: Vec<AchievementItem>,
}

fn title_dir(data_dir: &Path) -> Result<PathBuf> {
    let root = crate::config::data_dir(data_dir)?;
    let default_dir = root.join(TITLE);
    if default_dir.join(store::FILE_NAME).is_file() {
        return Ok(default_dir);
    }
    // Fall back to any title folder under `data_dir` that already has an achievements file.
    if let Ok(entries) = fs::read_dir(&root) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() && p.join(store::FILE_NAME).is_file() {
                return Ok(p);
            }
        }
    }
    Ok(default_dir)
}

fn read_overview(data_dir: &Path) -> Result<AchievementsOverview> {
    let dir = title_dir(data_dir)?;
    let default_title_id = dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(TITLE)
        .to_owned();
    let file_path = dir.join(store::FILE_NAME);
    let catalog_path = dir.join(store::CATALOG_FILE_NAME);
    let file_exists = file_path.is_file();
    let has_catalog = catalog_path.is_file();
    let loaded = store::load_from_path(&file_path, &default_title_id)
        .with_context(|| format!("reading {}", file_path.display()))?;

    let total = loaded.total_count();
    let unlocked = loaded.unlocked_count();
    let in_progress = loaded
        .achievements
        .iter()
        .filter(|a| !a.unlocked && (a.percent > 0 || a.progress > 0))
        .count();
    let completion_percent = if total > 0 {
        ((unlocked * 100) / total) as u32
    } else {
        0
    };
    let earned_gamerscore = loaded.earned_gamerscore();
    let total_gamerscore = loaded.total_gamerscore();

    let achievements = loaded
        .achievements
        .iter()
        .map(|a| AchievementItem {
            index: a.index,
            xbox_id: a.xbox_id,
            id: a.id.clone(),
            name_hash: a.name_hash,
            title: a.display_title(),
            description: a.display_subtitle(),
            gamerscore: a.gamerscore,
            progress: a.progress,
            max_progress: a.max_progress,
            percent: a.percent,
            unlocked: a.unlocked,
            platinum: a.is_platinum(),
            unlocked_at: a.unlocked_at,
            updated_at: a.updated_at,
        })
        .collect();

    Ok(AchievementsOverview {
        title_id: loaded.title_id,
        file_path,
        catalog_path,
        file_exists,
        has_catalog,
        total,
        unlocked,
        in_progress,
        completion_percent,
        earned_gamerscore,
        total_gamerscore,
        updated_at: loaded.updated_at,
        achievements,
    })
}

fn reset_store(data_dir: &Path) -> Result<AchievementsOverview> {
    let dir = title_dir(data_dir)?;
    let default_title_id = dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(TITLE)
        .to_owned();
    let file_path = dir.join(store::FILE_NAME);
    if file_path.is_file() {
        let mut loaded = store::load_from_path(&file_path, &default_title_id)
            .with_context(|| format!("reading {}", file_path.display()))?;
        let now = store::now_unix_secs();
        for rec in &mut loaded.achievements {
            rec.progress = 0;
            rec.percent = 0;
            rec.unlocked = false;
            rec.unlocked_at = None;
            rec.updated_at = 0;
        }
        loaded.updated_at = now;
        store::save_to_path(&file_path, &loaded)
            .with_context(|| format!("saving {}", file_path.display()))?;
    }
    read_overview(data_dir)
}

#[tauri::command]
pub(crate) async fn get_achievements(data_dir: PathBuf) -> Reply<AchievementsOverview> {
    async_runtime::spawn_blocking(move || reply(read_overview(&data_dir)))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn open_achievements_folder(data_dir: PathBuf) -> Reply<()> {
    async_runtime::spawn_blocking(move || {
        reply((|| {
            let dir = title_dir(&data_dir)?;
            fs::create_dir_all(&dir)
                .with_context(|| format!("creating {}", dir.display()))?;
            crate::open_directory(&dir)
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn reset_achievements(
    state: State<'_, Launcher>,
    data_dir: PathBuf,
) -> Reply<AchievementsOverview> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply((|| {
            let (_operation, _settings) =
                begin_operation(&state, "Another launcher operation is in progress")
                    .map_err(anyhow::Error::msg)?;
            ensure!(!state.runner.busy(), RESET_BUSY);
            reset_store(&data_dir)
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overview_reads_and_resets_persisted_achievements() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join(TITLE);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join(store::FILE_NAME);
        let initial = store::AchievementStore {
            version: store::STORE_VERSION,
            title_id: TITLE.into(),
            updated_at: 100,
            achievements: vec![store::AchievementRecord {
                index: 1,
                xbox_id: 1,
                id: "1".into(),
                name_hash: 42,
                title: Some("First Score".into()),
                description: Some("Complete the opening job".into()),
                gamerscore: Some(25),
                progress: 1,
                max_progress: 1,
                percent: 100,
                unlocked: true,
                unlocked_at: Some(100),
                updated_at: 100,
            }],
        };
        store::save_to_path(&file, &initial).unwrap();

        let ov = read_overview(temp.path()).unwrap();
        assert!(ov.file_exists);
        assert_eq!(ov.total, 1);
        assert_eq!(ov.unlocked, 1);
        assert_eq!(ov.completion_percent, 100);
        assert_eq!(ov.earned_gamerscore, 25);
        assert_eq!(ov.achievements[0].title, "First Score");

        let after = reset_store(temp.path()).unwrap();
        assert_eq!(after.total, 1);
        assert_eq!(after.unlocked, 0);
        assert_eq!(after.completion_percent, 0);
        assert_eq!(after.earned_gamerscore, 0);
    }
}
