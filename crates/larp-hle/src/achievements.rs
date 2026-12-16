//! Process-wide local achievement tracker and persistence bridge.
//!
//! Tracks all achievements registered by the title at boot (from its static
//! 55-entry table or from XSAPI calls), persists progress and unlock state to
//! `<data_dir>/<TITLE_ID>/achievements.json`, hydrates the title's in-memory
//! achievement table on launch, feeds the in-game F10 Achievements tab and
//! XSAPI read responses, and pushes timed bottom-center toast notifications
//! through `larp_gpu::overlay::toast`.

pub mod store;

use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

use larp_gpu::overlay::toast::{self, AchievementToast};
use store::{
    AchievementRecord, AchievementStore, PLATINUM_XBOX_ID, load_from_path, now_unix_secs,
    save_to_path,
};

/// Metadata for one entry discovered from the title's achievement table at boot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TableEntryDef {
    pub index: u32,
    pub xbox_id: u32,
    pub max_progress: u32,
    pub name_hash: u32,
}

/// Persisted state hydrated back into the title's in-memory achievement table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HydratedEntry {
    pub index: u32,
    pub percent: u32,
    pub progress: u32,
    pub unlocked: bool,
}

/// Snapshot returned to the in-game F10 overlay and XSAPI readers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub title_id: String,
    pub unlocked: usize,
    pub total: usize,
    pub earned_gamerscore: u32,
    pub total_gamerscore: u32,
    pub records: Vec<AchievementRecord>,
}

struct Runtime {
    path: Option<PathBuf>,
    store: AchievementStore,
    /// Generation bumped whenever records change so UI can refresh lazily.
    generation: u64,
}

impl Runtime {
    fn new() -> Self {
        Self {
            path: None,
            store: AchievementStore::empty("00000000"),
            generation: 0,
        }
    }

    fn persist(&self) {
        let Some(path) = &self.path else { return };
        if let Err(error) = save_to_path(path, &self.store) {
            tracing::warn!(%error, path = %path.display(), "achievements: could not save");
        }
    }

    fn emit_toast(&self, rec: &AchievementRecord) {
        toast::push(AchievementToast {
            title: rec.display_title(),
            subtitle: rec.display_subtitle(),
            unlocked_count: self.store.unlocked_count(),
            total_count: self.store.total_count(),
            gamerscore: rec.gamerscore,
            platinum: rec.is_platinum(),
        });
    }

    /// If all non-platinum entries in a multi-achievement catalog are unlocked
    /// and a Platinum entry (`xbox_id == 1000`) exists and is still locked,
    /// unlocks Platinum automatically.
    fn check_platinum(&mut self, now: u64) -> Option<AchievementRecord> {
        let plat_idx = self.store.achievements.iter().position(|a| a.is_platinum())?;
        if self.store.achievements[plat_idx].unlocked {
            return None;
        }
        let non_plat = self.store.achievements.iter().filter(|a| !a.is_platinum());
        let mut count = 0usize;
        for a in non_plat {
            count += 1;
            if !a.unlocked {
                return None;
            }
        }
        if count == 0 {
            return None;
        }
        let plat = &mut self.store.achievements[plat_idx];
        plat.percent = 100;
        plat.progress = plat.max_progress.max(1);
        plat.unlocked = true;
        plat.unlocked_at.get_or_insert(now);
        plat.updated_at = now;
        Some(plat.clone())
    }
}

static STATE: LazyLock<Mutex<Runtime>> = LazyLock::new(|| Mutex::new(Runtime::new()));

/// Loads existing achievement state from `path` before the title starts.
pub fn load(path: PathBuf, title_id: u32) {
    let title_hex = format!("{title_id:08X}");
    let loaded = match load_from_path(&path, &title_hex) {
        Ok(s) => s,
        Err(error) => {
            tracing::warn!(%error, path = %path.display(), "achievements: could not load; starting fresh");
            AchievementStore::empty(&title_hex)
        }
    };
    let unlocked = loaded.unlocked_count();
    let total = loaded.total_count();
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    guard.path = Some(path.clone());
    guard.store = loaded;
    guard.generation = guard.generation.wrapping_add(1);
    tracing::info!(
        title = %title_hex,
        unlocked,
        total,
        path = %path.display(),
        "achievements: loaded store"
    );
}

/// Registers the full table of achievements discovered from the title at boot,
/// merges them with persisted progress (and any optional catalog), saves the
/// canonical table to disk so the launcher can show all 55 entries immediately,
/// and returns persisted progress to hydrate back into the title's memory.
pub fn register_table(defs: &[TableEntryDef]) -> Vec<HydratedEntry> {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let now = now_unix_secs();
    let mut changed = false;

    for def in defs {
        let id = def.xbox_id.to_string();
        let max_progress = def.max_progress.max(1);
        if let Some(existing) = guard
            .store
            .achievements
            .iter_mut()
            .find(|a| a.xbox_id == def.xbox_id || a.id == id)
        {
            if existing.index != def.index
                || existing.max_progress != max_progress
                || (def.name_hash != 0 && existing.name_hash != def.name_hash)
            {
                existing.index = def.index;
                existing.xbox_id = def.xbox_id;
                existing.max_progress = max_progress;
                if def.name_hash != 0 {
                    existing.name_hash = def.name_hash;
                }
                if existing.unlocked {
                    existing.progress = max_progress;
                    existing.percent = 100;
                } else {
                    existing.progress = existing.progress.min(max_progress);
                }
                changed = true;
            }
        } else {
            guard.store.achievements.push(AchievementRecord {
                index: def.index,
                xbox_id: def.xbox_id,
                id,
                name_hash: def.name_hash,
                title: None,
                description: None,
                gamerscore: None,
                progress: 0,
                max_progress,
                percent: 0,
                unlocked: false,
                unlocked_at: None,
                updated_at: 0,
            });
            changed = true;
        }
    }

    guard.store.achievements.sort_by_key(|a| a.index);

    // Re-apply optional user catalog in case new entries were just added.
    if let Some(dir) = guard.path.as_ref().and_then(|p| p.parent()) {
        let catalog_path = dir.join(store::CATALOG_FILE_NAME);
        if let Ok(text) = std::fs::read_to_string(&catalog_path) {
            if let Some(entries) = store::parse_catalog(&text) {
                guard.store.apply_catalog(&entries);
            }
        }
    }

    if changed || guard.path.as_ref().is_some_and(|p| !p.exists()) {
        guard.store.updated_at = now;
        guard.generation = guard.generation.wrapping_add(1);
        guard.persist();
    }

    guard
        .store
        .achievements
        .iter()
        .filter(|a| a.unlocked || a.percent > 0 || a.progress > 0)
        .map(|a| HydratedEntry {
            index: a.index,
            percent: a.percent,
            progress: a.progress,
            unlocked: a.unlocked,
        })
        .collect()
}

/// Records an update observed from the title's achievement manager
/// (`CPlayerAchievementMgr::QueueUpdate`). Returns `true` if this call newly
/// unlocked the achievement (or unlocked Platinum).
pub fn record_game_update(
    index: u32,
    xbox_id: u32,
    name_hash: u32,
    percent: u32,
    progress: u32,
    max_progress: u32,
) -> bool {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let now = now_unix_secs();
    let percent = percent.min(100);
    let max_progress = max_progress.max(1);
    let progress = if percent >= 100 {
        max_progress
    } else {
        progress.min(max_progress)
    };
    let id = xbox_id.to_string();

    let pos = guard
        .store
        .achievements
        .iter()
        .position(|a| a.xbox_id == xbox_id || a.id == id);

    let (newly_unlocked, changed, toast_rec) = if let Some(idx) = pos {
        let rec = &mut guard.store.achievements[idx];
        let was_unlocked = rec.unlocked;
        let old_pct = rec.percent;
        let old_prog = rec.progress;
        rec.index = index;
        rec.xbox_id = xbox_id;
        rec.max_progress = max_progress;
        if name_hash != 0 {
            rec.name_hash = name_hash;
        }
        rec.percent = rec.percent.max(percent);
        rec.progress = rec.progress.max(progress).min(max_progress);
        if rec.percent >= 100 {
            rec.unlocked = true;
            rec.progress = max_progress;
            rec.unlocked_at.get_or_insert(now);
        }
        let unlocked_now = !was_unlocked && rec.unlocked;
        let dirty = unlocked_now || rec.percent != old_pct || rec.progress != old_prog;
        if dirty {
            rec.updated_at = now;
        }
        (unlocked_now, dirty, unlocked_now.then(|| rec.clone()))
    } else {
        let unlocked_now = percent >= 100;
        let rec = AchievementRecord {
            index,
            xbox_id,
            id,
            name_hash,
            title: None,
            description: None,
            gamerscore: None,
            progress,
            max_progress,
            percent,
            unlocked: unlocked_now,
            unlocked_at: unlocked_now.then_some(now),
            updated_at: now,
        };
        guard.store.achievements.push(rec.clone());
        guard.store.achievements.sort_by_key(|a| a.index);
        (unlocked_now, true, unlocked_now.then_some(rec))
    };

    let plat = if newly_unlocked {
        guard.check_platinum(now)
    } else {
        None
    };

    if changed || plat.is_some() {
        guard.store.updated_at = now;
        guard.generation = guard.generation.wrapping_add(1);
        guard.persist();
    }

    if let Some(rec) = &toast_rec {
        tracing::info!(
            id = %rec.id,
            index = rec.index,
            title = %rec.display_title(),
            unlocked = guard.store.unlocked_count(),
            total = guard.store.total_count(),
            "achievements: unlocked"
        );
        guard.emit_toast(rec);
    }
    if let Some(plat_rec) = &plat {
        tracing::info!(
            id = %plat_rec.id,
            title = %plat_rec.display_title(),
            "achievements: platinum unlocked"
        );
        guard.emit_toast(plat_rec);
    }

    newly_unlocked || plat.is_some()
}

/// Records an update arriving via `XblAchievementsUpdateAchievementForTitleIdAsync`.
/// Deduplicated with [`record_game_update`] so an achievement unlocked through
/// both layers only triggers one toast.
pub fn record_xbl_update(achievement_id: &str, percent_complete: u32) -> bool {
    let id = achievement_id.trim();
    if id.is_empty() {
        return false;
    }
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let now = now_unix_secs();
    let percent = percent_complete.min(100);
    let parsed_xbox_id = id.parse::<u32>().unwrap_or(0);

    let pos = guard
        .store
        .achievements
        .iter()
        .position(|a| a.id == id || (parsed_xbox_id != 0 && a.xbox_id == parsed_xbox_id));

    let (newly_unlocked, changed, toast_rec) = if let Some(idx) = pos {
        let rec = &mut guard.store.achievements[idx];
        let was_unlocked = rec.unlocked;
        let old_pct = rec.percent;
        let old_prog = rec.progress;
        rec.percent = rec.percent.max(percent);
        let computed_prog = if rec.percent >= 100 {
            rec.max_progress
        } else {
            ((u64::from(rec.max_progress) * u64::from(rec.percent)) / 100) as u32
        };
        rec.progress = rec.progress.max(computed_prog).min(rec.max_progress);
        if rec.percent >= 100 {
            rec.unlocked = true;
            rec.progress = rec.max_progress;
            rec.unlocked_at.get_or_insert(now);
        }
        let unlocked_now = !was_unlocked && rec.unlocked;
        let dirty = unlocked_now || rec.percent != old_pct || rec.progress != old_prog;
        if dirty {
            rec.updated_at = now;
        }
        (unlocked_now, dirty, unlocked_now.then(|| rec.clone()))
    } else {
        let unlocked_now = percent >= 100;
        let next_index = guard
            .store
            .achievements
            .iter()
            .map(|a| a.index)
            .max()
            .map_or(0, |m| m + 1);
        let rec = AchievementRecord {
            index: if parsed_xbox_id == PLATINUM_XBOX_ID { 0 } else { next_index },
            xbox_id: parsed_xbox_id,
            id: id.to_owned(),
            name_hash: 0,
            title: None,
            description: None,
            gamerscore: None,
            progress: u32::from(unlocked_now),
            max_progress: 1,
            percent,
            unlocked: unlocked_now,
            unlocked_at: unlocked_now.then_some(now),
            updated_at: now,
        };
        guard.store.achievements.push(rec.clone());
        guard.store.achievements.sort_by_key(|a| a.index);
        (unlocked_now, true, unlocked_now.then_some(rec))
    };

    let plat = if newly_unlocked {
        guard.check_platinum(now)
    } else {
        None
    };

    if changed || plat.is_some() {
        guard.store.updated_at = now;
        guard.generation = guard.generation.wrapping_add(1);
        guard.persist();
    }

    if let Some(rec) = &toast_rec {
        tracing::info!(
            id = %rec.id,
            title = %rec.display_title(),
            unlocked = guard.store.unlocked_count(),
            total = guard.store.total_count(),
            "achievements: unlocked (XSAPI)"
        );
        guard.emit_toast(rec);
    }
    if let Some(plat_rec) = &plat {
        guard.emit_toast(plat_rec);
    }

    newly_unlocked || plat.is_some()
}

/// Returns a consistent snapshot for the in-game F10 overlay or XSAPI reads.
pub fn snapshot() -> Snapshot {
    let guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    Snapshot {
        title_id: guard.store.title_id.clone(),
        unlocked: guard.store.unlocked_count(),
        total: guard.store.total_count(),
        earned_gamerscore: guard.store.earned_gamerscore(),
        total_gamerscore: guard.store.total_gamerscore(),
        records: guard.store.achievements.clone(),
    }
}

/// Current monotonic revision number of the achievement store.
pub fn generation() -> u64 {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).generation
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn register_update_dedup_and_platinum_unlock_work_end_to_end() {
        let dir = std::env::temp_dir().join(format!(
            "vodka-ach-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("achievements.json");

        load(file.clone(), 0x7952_987A);
        let defs = [
            TableEntryDef { index: 0, xbox_id: 1000, max_progress: 1, name_hash: 0 },
            TableEntryDef { index: 1, xbox_id: 1, max_progress: 1, name_hash: 101 },
            TableEntryDef { index: 2, xbox_id: 2, max_progress: 10, name_hash: 202 },
        ];
        assert!(register_table(&defs).is_empty());
        assert!(file.exists());

        // Partial progress does not unlock.
        assert!(!record_game_update(2, 2, 202, 50, 5, 10));
        let snap = snapshot();
        assert_eq!(snap.unlocked, 0);
        assert_eq!(snap.total, 3);
        assert_eq!(snap.records[2].progress, 5);

        // Unlock #1; duplicate via XSAPI does not re-unlock.
        assert!(record_game_update(1, 1, 101, 100, 1, 1));
        assert!(!record_xbl_update("1", 100));

        // Unlock #2 -> triggers Platinum (#0 / xbox_id 1000) automatically!
        assert!(record_xbl_update("2", 100));
        let snap = snapshot();
        assert_eq!(snap.unlocked, 3);
        assert!(snap.records[0].unlocked);
        assert!(snap.records[1].unlocked);
        assert!(snap.records[2].unlocked);

        // Reloading from disk hydrates all 3 entries.
        load(file.clone(), 0x7952_987A);
        let hydrated = register_table(&defs);
        assert_eq!(hydrated.len(), 3);
        assert!(hydrated.iter().all(|h| h.unlocked && h.percent == 100));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
