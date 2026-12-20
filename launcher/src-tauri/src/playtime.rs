use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, BufRead, BufReader},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

static IMPORT: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Stats {
    total_ms: u64,
    active_ms: u64,
    last_ms: u64,
    last_active_ms: u64,
}

pub(crate) fn read(base: &Path) -> anyhow::Result<Stats> {
    let _import = IMPORT.lock().unwrap_or_else(|error| error.into_inner());
    let file = base.join("playtime.json");
    match fs::read(&file) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let stats = Stats {
                total_ms: logged_playtime(&base.join("logs"))?,
                ..Stats::default()
            };
            crate::settings::atomic_write(&file, &serde_json::to_vec(&stats)?)?;
            Ok(stats)
        }
        Err(error) => Err(error.into()),
    }
}

fn logged_playtime(logs: &Path) -> io::Result<u64> {
    let mut sessions = Vec::new();
    for name in ["launcher.log.1", "launcher.previous.log", "launcher.log"] {
        let file = match fs::File::open(logs.join(name)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        let mut playing = false;
        let mut first = None;
        let mut last = None;
        let mut reader = BufReader::new(file);
        let mut bytes = Vec::new();
        loop {
            bytes.clear();
            if reader.read_until(b'\n', &mut bytes)? == 0 {
                break;
            }
            let line = String::from_utf8_lossy(&bytes);
            let line = line.trim_end();
            if let Some(message) = line.strip_prefix("[launcher] ") {
                if message.starts_with("Play • ") {
                    playing = true;
                    first = None;
                    last = None;
                } else if playing && matches!(message, "Play finished" | "Game stopped") {
                    if let (Some(start), Some(end)) = (first, last)
                        && end > start
                    {
                        sessions.push((start, end));
                    }
                    playing = false;
                } else if message.contains(" • ") {
                    playing = false;
                }
            } else if playing
                && let Some(timestamp) = line
                    .strip_prefix("[stderr] ")
                    .and_then(|text| text.split_whitespace().next())
                && timestamp.ends_with('Z')
                && let Ok(time) = OffsetDateTime::parse(timestamp, &Rfc3339)
            {
                let millis = (time.unix_timestamp_nanos() / 1_000_000) as i64;
                first.get_or_insert(millis);
                last = Some(millis);
            }
        }
    }
    // Old installations can have duplicate archives or copies of part of a log.
    // Merge overlapping intervals so one period is credited only once.
    sessions.sort_unstable();
    let mut total = 0u64;
    let mut covered_until = i64::MIN;
    for (start, end) in sessions {
        total = total.saturating_add(end.saturating_sub(start.max(covered_until)).max(0) as u64);
        covered_until = covered_until.max(end);
    }
    Ok(total)
}

#[tauri::command]
pub(crate) fn playtime_stats(state: tauri::State<'_, crate::Launcher>) -> crate::Reply<Stats> {
    crate::reply(read(&state.base))
}

pub(crate) struct Session {
    file: PathBuf,
    baseline: Stats,
    start: Instant,
    previous_tick: Instant,
    previous_save: Instant,
    active_ms: u64,
}

impl Session {
    pub(crate) fn start(base: &Path) -> anyhow::Result<Self> {
        let start = Instant::now();
        Ok(Self {
            file: base.join("playtime.json"),
            baseline: read(base)?,
            start,
            previous_tick: start,
            previous_save: start,
            active_ms: 0,
        })
    }

    pub(crate) fn observe(&mut self, line: &str) -> bool {
        let Some(sample) = line.strip_prefix("VODKA_PLAYTIME_MS ") else {
            return false;
        };
        if let Ok(value) = sample.parse::<u64>()
            && (self.active_ms..=self.start.elapsed().as_millis() as u64).contains(&value)
        {
            self.active_ms = value;
        }
        true
    }

    fn stats(&self, now: Instant) -> Stats {
        let last_ms = now.duration_since(self.start).as_millis() as u64;
        let last_active_ms = self.active_ms.min(last_ms);
        Stats {
            total_ms: self.baseline.total_ms.saturating_add(last_ms),
            active_ms: self.baseline.active_ms.saturating_add(last_active_ms),
            last_ms,
            last_active_ms,
        }
    }

    pub(crate) fn tick(
        &mut self,
        now: Instant,
        final_tick: bool,
    ) -> (Option<Stats>, anyhow::Result<()>) {
        let stats = self.stats(now);
        let emit = final_tick || now.duration_since(self.previous_tick) >= Duration::from_secs(1);
        if emit {
            self.previous_tick = now;
        }
        let saved =
            if final_tick || now.duration_since(self.previous_save) >= Duration::from_secs(10) {
                self.previous_save = now;
                serde_json::to_vec(&stats)
                    .map_err(anyhow::Error::from)
                    .and_then(|bytes| crate::settings::atomic_write(&self.file, &bytes))
            } else {
                Ok(())
            };
        (emit.then_some(stats), saved)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partially_overlapping_archives_import_once_across_restarts() {
        let tmp = tempfile::tempdir().unwrap();
        let logs = tmp.path().join("logs");
        fs::create_dir(&logs).unwrap();
        for (name, start, end) in [
            ("launcher.log.1", 0, 20),
            ("launcher.previous.log", 5, 10),
            ("launcher.log", 15, 30),
        ] {
            let log = format!(
                "[launcher] Play • test\n[stderr] 2026-01-01T00:00:{start:02}Z start\n\
                 [stderr] 2026-01-01T00:00:{end:02}Z end\n[launcher] Game stopped\n"
            );
            fs::write(logs.join(name), log).unwrap();
        }
        assert_eq!(read(tmp.path()).unwrap().total_ms, 30_000);
        fs::write(logs.join("launcher.log"), "").unwrap();
        let reopened = read(tmp.path()).unwrap();
        assert_eq!((reopened.total_ms, reopened.active_ms), (30_000, 0));
    }

    #[test]
    fn interrupted_stats_file_is_preserved_for_recovery() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("playtime.json");
        let truncated = br#"{"totalMs":100,"activeMs":"#;
        fs::write(&path, truncated).unwrap();
        assert!(Session::start(tmp.path()).is_err());
        assert_eq!(fs::read(path).unwrap(), truncated);
    }

    #[test]
    fn legacy_import_counts_completed_play_once_and_leaves_active_time_zero() {
        let tmp = tempfile::tempdir().unwrap();
        let logs = tmp.path().join("logs");
        fs::create_dir(&logs).unwrap();
        let completed = concat!(
            "[launcher] Play • vodka.exe\n",
            "[stderr] 2026-12-17T23:59:59.500Z start\n",
            "[stderr] 2026-12-18T00:00:01.000Z exit\n",
            "[launcher] Play finished\n",
        );
        fs::write(logs.join("launcher.log.1"), completed).unwrap();
        fs::write(
            logs.join("launcher.log"),
            format!(
                "{completed}{}",
                concat!(
                    "[launcher] Prepare Shaders • vodka.exe\n",
                    "[stderr] 2026-12-18T01:00:00Z start\n",
                    "[stderr] 2026-12-18T01:10:00Z exit\n",
                    "[launcher] Prepare Shaders finished\n",
                    "[launcher] Play • vodka.exe\n",
                    "[stderr] 2026-12-18T02:00:00Z start\n",
                    "[stderr] 2026-12-18T02:10:00Z still running\n",
                )
            ),
        )
        .unwrap();
        let imported = read(tmp.path()).unwrap();
        assert_eq!(
            (imported.total_ms, imported.active_ms, imported.last_ms),
            (1500, 0, 0)
        );
        let existing = Stats {
            total_ms: 2000,
            active_ms: 400,
            ..Stats::default()
        };
        fs::write(
            tmp.path().join("playtime.json"),
            serde_json::to_vec(&existing).unwrap(),
        )
        .unwrap();
        let reopened = read(tmp.path()).unwrap();
        assert_eq!((reopened.total_ms, reopened.active_ms), (2000, 400));
    }

    #[test]
    fn checkpoints_replace_the_running_session_and_preserve_separate_totals() {
        let tmp = tempfile::tempdir().unwrap();
        let mut first = Session::start(tmp.path()).unwrap();
        first.active_ms = 2500;
        first
            .tick(first.start + Duration::from_secs(3), true)
            .1
            .unwrap();
        first
            .tick(first.start + Duration::from_secs(4), true)
            .1
            .unwrap();
        let mut second = Session::start(tmp.path()).unwrap();
        second.active_ms = 1000;
        let (stats, saved) = second.tick(second.start + Duration::from_secs(2), true);
        saved.unwrap();
        let stats = stats.unwrap();
        assert_eq!(
            (
                stats.total_ms,
                stats.active_ms,
                stats.last_ms,
                stats.last_active_ms
            ),
            (6000, 3500, 2000, 1000)
        );
        assert_eq!(read(tmp.path()).unwrap().total_ms, 6000);
    }

    #[test]
    fn rejects_unrelated_lines_and_never_counts_more_activity_than_elapsed() {
        let tmp = tempfile::tempdir().unwrap();
        let mut session = Session::start(tmp.path()).unwrap();
        assert!(!session.observe("normal output"));
        assert!(session.observe("VODKA_PLAYTIME_MS malformed"));
        assert_eq!(session.active_ms, 0);
        assert!(session.observe("VODKA_PLAYTIME_MS 99999999"));
        assert_eq!(session.active_ms, 0);
        session.start -= Duration::from_secs(2);
        assert!(session.observe("VODKA_PLAYTIME_MS 1000"));
        assert!(session.observe("VODKA_PLAYTIME_MS 500"));
        assert_eq!(session.active_ms, 1000);
    }
}
