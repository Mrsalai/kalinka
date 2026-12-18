//! "Close launcher after game starts": hand the game off to vodka.exe and exit
//! the launcher, so its WebView2 processes release their GPU memory during play.
//!
//! The child already outlives the launcher on Windows: no Job Object is used,
//! dropping `Child` only closes its handle, and the installation/session lock
//! handles are inherited (see `platform::lease::spawn`), so a second launcher
//! still sees the installation as busy. The only parent-bound resource is the
//! stdout/stderr pipe pair, which this mode replaces with a log file.
use super::*;

/// Longest wait for the game window before handing off anyway.
const WINDOW_TIMEOUT: Duration = Duration::from_secs(120);
/// Keep watching briefly after the window appears so an immediate crash is
/// still reported in the launcher.
const SETTLE: Duration = Duration::from_secs(3);
const POLL: Duration = Duration::from_millis(200);

pub(super) fn enabled(config: &Config, kind: Kind) -> bool {
    kind == Kind::Play && config.launch.close_after_start && !crate::platform::WRAPPED
}

pub(super) fn log_path(base: &Path) -> PathBuf {
    base.join("logs").join("game.log")
}

impl Runner {
    /// Returns only if the game exits (or fails) before the hand-off, so the
    /// caller can report it as usual. Otherwise the launcher exits.
    pub(super) fn hand_off(
        &self,
        mut command: Command,
        output: &mut Output,
        log_path: &Path,
    ) -> Result<RunReport> {
        self.check_cancelled()?;
        let log = File::create(log_path)
            .with_context(|| format!("Creating the game log {}", log_path.display()))?;
        command.stdout(log.try_clone()?).stderr(log);
        let started = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let mut running = crate::platform::RunningChild::spawn(command, &mut output.installation)?;
        let pid = running.child.id();
        output.note(format!("Game output is written to {}", log_path.display()));
        output.message("Starting game");

        let deadline = Instant::now() + WINDOW_TIMEOUT;
        let mut shown_at: Option<Instant> = None;
        loop {
            let cancelled = self.active.lock().unwrap().cancelled;
            match running.poll(cancelled) {
                Ok(Some(exit)) => {
                    output.installation.reaped();
                    return Ok(early_exit_report(exit, pid, started, log_path, output));
                }
                Ok(None) => {}
                Err(error) => {
                    thread::spawn(move || {
                        let _ = running.child.wait();
                    });
                    return Err(error);
                }
            }
            if shown_at.is_none() && has_window(pid) {
                shown_at = Some(Instant::now());
            }
            if shown_at.is_some_and(|t| t.elapsed() >= SETTLE) || Instant::now() >= deadline {
                break;
            }
            thread::sleep(POLL);
        }

        output.note(if shown_at.is_some() {
            "Game window is up. Closing the launcher (Close Launcher After Game Starts)."
        } else {
            "Game is still starting without a window. Closing the launcher anyway (Close Launcher After Game Starts)."
        });
        output.message("Game running");
        let _ = output.log.flush();
        // Dropping the handle does not stop the game; it keeps its own log file.
        drop(running);
        output.app.exit(0);
        // Tauri exits from its event loop. Never fall back to the normal
        // "finished" reporting, and never leave a stuck launcher behind.
        thread::sleep(Duration::from_secs(10));
        std::process::exit(0);
    }
}

/// Replays the log of a game that quit during the hand-off window so crash
/// diagnosis and the Logs page work as in the normal mode.
fn early_exit_report(
    exit: ExitStatus,
    pid: u32,
    started: u64,
    log_path: &Path,
    output: &mut Output,
) -> RunReport {
    let mut diagnostics = Diagnostics::default();
    let text = fs::read(log_path).unwrap_or_default();
    let lines: Vec<Line> = String::from_utf8_lossy(&text)
        .lines()
        .map(|text| Line {
            source: "stdout",
            text: text.to_owned(),
        })
        .collect();
    for line in &lines {
        diagnostics.observe(Kind::Play, line, &line.text.to_ascii_lowercase());
    }
    if !lines.is_empty() {
        output.lines(&lines);
    }
    RunReport {
        exit,
        pid,
        started,
        unknown_prepare: false,
        compatibility_mode: false,
        diagnostics,
    }
}

#[cfg(windows)]
fn has_window(pid: u32) -> bool {
    use windows::Win32::{
        Foundation::{HWND, LPARAM},
        UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible},
    };
    use windows::core::BOOL;

    struct Search {
        pid: u32,
        found: bool,
    }
    unsafe extern "system" fn visit(hwnd: HWND, param: LPARAM) -> BOOL {
        // SAFETY: `param` points at the `Search` borrowed for the whole
        // EnumWindows call below; `hwnd` is supplied by the system.
        unsafe {
            let search = &mut *(param.0 as *mut Search);
            let mut owner = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut owner));
            if owner == search.pid && IsWindowVisible(hwnd).as_bool() {
                search.found = true;
                return false.into();
            }
        }
        true.into()
    }
    let mut search = Search { pid, found: false };
    // SAFETY: the callback only dereferences `search`, which outlives the call.
    // Stopping early makes EnumWindows report failure; only `found` matters.
    let _ = unsafe { EnumWindows(Some(visit), LPARAM(&mut search as *mut Search as isize)) };
    search.found
}

#[cfg(not(windows))]
fn has_window(_: u32) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_after_start_is_off_by_default_and_play_only() {
        let mut config = Config::default();
        assert!(!config.launch.close_after_start);
        assert!(!enabled(&config, Kind::Play));
        config.launch.close_after_start = true;
        assert_eq!(enabled(&config, Kind::Play), !crate::platform::WRAPPED);
        assert!(!enabled(&config, Kind::Shaders));
        assert!(!enabled(&config, Kind::Profile));
    }
}
