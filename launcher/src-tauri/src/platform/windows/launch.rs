use std::process::Command;
pub fn command(path: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command
}

use crate::{
    config::{Config, GAME_EXE},
    process::Kind,
};
use anyhow::Result;
use std::{
    ffi::OsStr,
    path::Path,
    time::{Duration, Instant},
};
pub(crate) struct LaunchContext;
impl LaunchContext {
    pub(crate) fn new(_: &mut Config, _: Kind) -> Result<Self> {
        Ok(Self)
    }
    pub(crate) fn child(&self, c: &Config, root: &Path, _: Kind) -> Command {
        let mut cmd = command(&c.paths.larp_exe);
        cmd.current_dir(root);
        for (key, _) in std::env::vars_os() {
            if crate::process::is_managed_larp_env(&key.to_string_lossy().to_ascii_uppercase()) {
                cmd.env_remove(key);
            }
        }
        cmd
    }
    pub(crate) fn inherited(&self, _: &str) -> Option<&OsStr> {
        None
    }
    pub(crate) fn play(&self, cmd: &mut Command, c: &Config) {
        cmd.arg("run")
            .arg(c.paths.game_dir.join(GAME_EXE))
            .arg("--execute");
    }
    pub(crate) fn preflight(&self, _: &Command, _: bool) -> Result<String> {
        Ok(String::new())
    }
}
pub(crate) fn prepare(cmd: &mut Command, c: &Config, translate: bool) {
    cmd.arg(if translate {
        "translate"
    } else {
        "prepare-shaders"
    })
    .arg(&c.paths.game_dir);
}
pub(crate) fn validate_runtime(_: &Path) -> Result<()> {
    Ok(())
}

pub(crate) struct RunningChild {
    pub(crate) child: std::process::Child,
    stop_deadline: Option<Instant>,
}
impl RunningChild {
    pub(crate) fn spawn(
        cmd: Command,
        installation: &mut crate::instance::Installation,
    ) -> Result<Self> {
        use anyhow::Context;
        Ok(Self {
            child: installation.spawn(cmd).context("Starting vodka.exe")?,
            stop_deadline: None,
        })
    }
    pub(crate) fn poll(&mut self, cancel: bool) -> Result<Option<std::process::ExitStatus>> {
        let exit = self.child.try_wait()?;
        if !cancel || exit.is_some() {
            return Ok(exit);
        }
        let pid = self.child.id();
        if force_stop(&mut self.stop_deadline, Instant::now(), || {
            request_close(pid)
        }) {
            self.child.kill()?;
            return Ok(self.child.try_wait()?);
        }
        Ok(None)
    }
}

// The title has a one-second suspend deadline, then drains saves, flushes the
// pipeline cache and disarms the NR session marker. Keep draining child output
// while it does so. A hung window must not extend the deadline on each poll.
const CLOSE_GRACE: Duration = Duration::from_secs(5);

fn force_stop(deadline: &mut Option<Instant>, now: Instant, close: impl FnOnce() -> bool) -> bool {
    let until = deadline.get_or_insert_with(|| if close() { now + CLOSE_GRACE } else { now });
    now >= *until
}

fn request_close(pid: u32) -> bool {
    use ::windows::{
        Win32::{
            Foundation::{HWND, LPARAM, WPARAM},
            UI::WindowsAndMessaging::{
                EnumWindows, GA_ROOTOWNER, GetAncestor, GetClassNameW, GetPropW,
                GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
            },
        },
        core::{BOOL, w},
    };
    struct Target {
        pid: u32,
        posted: bool,
    }
    extern "system" fn visit(hwnd: HWND, param: LPARAM) -> BOOL {
        // SAFETY: EnumWindows supplies hwnd and synchronously passes back the
        // live Target below. Only query the property, never dereference it.
        unsafe {
            let target = &mut *(param.0 as *mut Target);
            let mut owner = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut owner));
            if owner != target.pid
                || !IsWindowVisible(hwnd).as_bool()
                || GetAncestor(hwnd, GA_ROOTOWNER) != hwnd
            {
                return true.into();
            }
            // Match the HLE's hooked title window or the GPU's own fallback
            // window. Never close arbitrary mod windows or the backdrop.
            if GetPropW(hwnd, w!("larp.wndproc")).0.is_null() {
                let mut class = [0; 32];
                let len = GetClassNameW(hwnd, &mut class) as usize;
                if !class[..len].iter().copied().eq("larp".encode_utf16()) {
                    return true.into();
                }
            }
            target.posted = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)).is_ok();
            false.into()
        }
    }
    let mut target = Target { pid, posted: false };
    // SAFETY: the callback borrows target only during this enumeration.
    let _ = unsafe { EnumWindows(Some(visit), LPARAM(&raw mut target as isize)) };
    target.posted
}

impl LaunchContext {
    pub(crate) fn settings_changes(
        &self,
        _: &Config,
        changes: crate::settings::Values,
    ) -> crate::settings::Values {
        changes
    }
    pub(crate) fn warp(&self) -> Option<std::ffi::OsString> {
        std::env::var_os("LARP_WARP")
    }
    pub(crate) fn mouse_override(&self) -> Option<std::ffi::OsString> {
        std::env::var_os("LARP_MOUSE_RAW_THREAD")
    }
}

#[cfg(test)]
mod stop_tests {
    use super::*;

    #[test]
    fn stop_posts_once_and_waits_only_until_the_original_deadline() {
        let now = Instant::now();
        let mut deadline = None;
        assert!(!force_stop(&mut deadline, now, || true));
        let end = now + CLOSE_GRACE;
        let before = end - Duration::from_millis(1);
        assert!(!force_stop(&mut deadline, before, || unreachable!()));
        assert!(force_stop(&mut deadline, end, || unreachable!()));
    }

    #[test]
    fn no_window_or_failed_post_keeps_immediate_stop() {
        assert!(force_stop(&mut None, Instant::now(), || false));
    }
}
