use crate::{
    config::{Config, GAME_EXE},
    dual_detect,
    process::Kind,
};
use anyhow::Result;
use std::{ffi::OsStr, path::Path, process::Command};

pub fn command(path: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command
}

#[derive(Default)]
pub(crate) struct LaunchContext {
    dual_gpu_pci: Option<String>,
    int8_fg: bool,
    pub(crate) gpu_warning: Option<String>,
}

impl LaunchContext {
    pub(crate) fn new(config: &mut Config, kind: Kind) -> Result<Self> {
        Self::with_selector(config, kind, |manual| {
            let cards = dual_detect::enumerate()?;
            let (render, display) = dual_detect::select(&cards, manual)?;
            Ok(format!("{},{}", cards[render].pci, cards[display].pci))
        })
    }

    pub(crate) fn with_selector(
        config: &mut Config,
        kind: Kind,
        select: impl FnOnce(Option<(&str, &str)>) -> Result<String, String>,
    ) -> Result<Self> {
        let launch = &mut config.launch;
        if kind == Kind::Profile || launch.dual_gpu_mode == "off" {
            return Ok(Self::default());
        }
        let manual = match launch.dual_gpu_mode.as_str() {
            "auto" => None,
            "manual" => Some((
                launch.render_gpu_pci.as_str(),
                launch.display_gpu_pci.as_str(),
            )),
            mode => anyhow::bail!("Unknown dual GPU mode: {mode}"),
        };
        match select(manual) {
            Ok(pci) => {
                launch.use_mfg_unlocker = false;
                // The primary adapter used by vendor detection may not be the FG adapter.
                Ok(Self {
                    dual_gpu_pci: Some(pci),
                    int8_fg: kind == Kind::Play && launch.dlss_int8 != "off",
                    gpu_warning: None,
                })
            }
            Err(reason) if manual.is_some() => {
                anyhow::bail!("Invalid manual dual GPU selection: {reason}")
            }
            Err(reason) => Ok(Self {
                gpu_warning: Some(format!(
                    "Warning: automatic dual GPU selection failed: {reason}. Using a single GPU."
                )),
                ..Self::default()
            }),
        }
    }
    pub(crate) fn uses_dual_gpu(&self) -> bool {
        self.dual_gpu_pci.is_some()
    }

    pub(crate) fn child(&self, c: &Config, root: &Path, kind: Kind) -> Command {
        let mut cmd = command(&c.paths.larp_exe);
        cmd.current_dir(root);
        for (key, _) in std::env::vars_os() {
            let upper = key.to_string_lossy().to_ascii_uppercase();
            if crate::process::is_managed_larp_env(&upper)
                || (kind != Kind::Profile
                    && matches!(
                        upper.as_str(),
                        "VODKA_DUAL_GPU" | "VODKA_GPU_SUBSYSTEMS" | "VODKA_GPU_PCI"
                    ))
            {
                cmd.env_remove(key);
            }
        }
        if let Some(pci) = &self.dual_gpu_pci {
            cmd.env("VODKA_DUAL_GPU", "1")
                .env("VODKA_GPU_PCI", pci)
                .env("LARP_DLSS_INT8_FG", if self.int8_fg { "1" } else { "0" });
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
}
impl RunningChild {
    pub(crate) fn spawn(
        cmd: Command,
        installation: &mut crate::instance::Installation,
    ) -> Result<Self> {
        use anyhow::Context;
        Ok(Self {
            child: installation.spawn(cmd).context("Starting vodka.exe")?,
        })
    }
    pub(crate) fn poll(&mut self, cancel: bool) -> Result<Option<std::process::ExitStatus>> {
        if cancel && self.child.try_wait()?.is_none() {
            self.child.kill()?;
        }
        Ok(self.child.try_wait()?)
    }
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
