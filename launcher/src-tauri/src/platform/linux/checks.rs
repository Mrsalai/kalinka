use crate::{
    config::Config,
    pcsetup::{
        Check, Facts, Status, check_game_files, check_preset, check_shader_replace, shaders,
    },
};
use anyhow::{Result, ensure};
use std::path::Path;

const MIN_MAX_MAP_COUNT: u64 = 1_048_576;
const MIN_NOFILE_LIMIT: u64 = 65_536;

fn parse_meminfo_gib(text: &str, name: &str) -> Option<f64> {
    text.lines()
        .find_map(|l| {
            l.strip_prefix(name)?
                .split_whitespace()
                .next()?
                .parse::<f64>()
                .ok()
        })
        .map(|n| n / 1_048_576.0)
}

fn memory_check(meminfo: &str, free: Option<f64>) -> Check {
    let ram = parse_meminfo_gib(meminfo, "MemTotal:");
    let swap = parse_meminfo_gib(meminfo, "SwapTotal:");
    let fmt = |n: Option<f64>| {
        n.map(|v| format!("{v:.1} GiB"))
            .unwrap_or_else(|| "unknown".into())
    };
    let low_ram = ram.is_some_and(|n| n < 15.);
    let low_disk = free.is_some_and(|n| n < 20.);
    // 16 GiB hosts with minimal swap frequently exhaust commit space under Wine/DirectStorage.
    let low_swap = ram.is_some_and(|r| r < 24.) && swap.is_some_and(|s| s < 4.);
    let status = if low_ram || low_disk || low_swap {
        Status::Warn
    } else {
        Status::Info
    };
    let mut detail = format!(
        "RAM {}, swap {}, free cache space {}",
        fmt(ram),
        fmt(swap),
        fmt(free)
    );
    if low_swap {
        detail.push_str(". At least 4 GiB of swap is recommended on systems under 24 GiB RAM.");
    }
    Check::new("memory", "Memory and disk", status, detail)
}

fn memory(cache: &Path) -> Check {
    let text = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let free = cache
        .ancestors()
        .find(|p| p.is_absolute() && p.is_dir())
        .and_then(|p| rustix::fs::statvfs(p).ok())
        .map(|s| s.f_bavail as f64 * s.f_frsize as f64 / 1_073_741_824.0);
    memory_check(&text, free)
}

fn read_max_map_count() -> Option<u64> {
    std::fs::read_to_string("/proc/sys/vm/max_map_count")
        .ok()?
        .trim()
        .parse()
        .ok()
}

fn nofile_limits() -> (Option<u64>, Option<u64>) {
    let r = rustix::process::getrlimit(rustix::process::Resource::Nofile);
    (r.current, r.maximum)
}

fn limits_check(
    max_map_count: Option<u64>,
    nofile_soft: Option<u64>,
    nofile_hard: Option<u64>,
) -> Check {
    let low_maps = max_map_count.is_some_and(|v| v < MIN_MAX_MAP_COUNT);
    // run.sh raises soft nofile up to the hard limit before exec; None means RLIM_INFINITY.
    let low_nofile = nofile_hard.is_some_and(|v| v < MIN_NOFILE_LIMIT);

    let map_text = max_map_count
        .map(|v| v.to_string())
        .unwrap_or_else(|| "unknown".into());
    let nofile_text = match (nofile_soft, nofile_hard) {
        (Some(s), Some(h)) => format!("{s}/{h}"),
        (Some(s), None) => format!("{s}/unlimited"),
        (None, Some(h)) => format!("unlimited/{h}"),
        (None, None) => "unlimited".into(),
    };

    let status = if low_maps || low_nofile {
        Status::Warn
    } else if max_map_count.is_some() {
        Status::Ok
    } else {
        Status::Info
    };

    let mut detail = format!("vm.max_map_count {map_text}, open files limit {nofile_text}");
    if low_maps {
        detail.push_str(&format!(
            ". Raise vm.max_map_count to at least {MIN_MAX_MAP_COUNT} (e.g. sysctl -w vm.max_map_count=1048576) to avoid memory mapping crashes."
        ));
    }
    if low_nofile {
        detail.push_str(&format!(
            ". Raise open file descriptor hard limit (ulimit -Hn) to at least {MIN_NOFILE_LIMIT}."
        ));
    }
    Check::new("limits", "System limits", status, detail)
}

fn system_limits() -> Check {
    let (soft, hard) = nofile_limits();
    limits_check(read_max_map_count(), soft, hard)
}

pub(crate) fn run_checks(config: &Config, root: &Path, console: &str, texture: &str) -> Vec<Check> {
    let (hw, inventory) = super::hardware::cached();
    let detail = format!(
        "{} adapter(s): {}. Guest selection unverified.",
        inventory.count,
        hw.gpu.as_deref().unwrap_or("unknown")
    );
    let mut checks = vec![Check::new("gpu", "Graphics card", Status::Info, detail)];
    checks.extend(inventory.bus_check());
    if let Some(bytes) = hw.vram_bytes {
        checks.extend(check_preset(
            &Facts {
                vram_gb: bytes as f64 / 1073741824.0,
            },
            console,
            texture,
        ));
    }
    checks.push(memory(&config.paths.cache_dir));
    checks.push(system_limits());
    checks.push(match super::Environment::capture().selected_game(config) {
        Ok(exe) => crate::pcsetup::check_game_executable(&exe),
        Err(_) => check_game_files(&config.paths.game_dir),
    });
    match super::Install::resolve(&super::Environment::capture(), &config.paths.shader_replace) {
        Ok(i) if i.core.parent() == Some(root) && i.validate(&config.paths.larp_exe).is_ok() => {
            let mut resolved = config.clone();
            if !config.paths.shader_replace.as_os_str().is_empty()
                || i.shaders != root.join("shader-replace")
            {
                resolved.paths.shader_replace = i.shaders;
            }
            checks.push(check_shader_replace(&resolved, root));
        }
        _ => checks.push(Check::new(
            "shaders",
            "Shader replacements",
            Status::Bad,
            "Check the selected installation.",
        )),
    }
    checks.push(match super::dry_check(config.clone()) {
        Ok(_) => Check::new(
            "setup",
            "Linux setup",
            Status::Ok,
            "Files and runner found. Vulkan and gameplay are unverified.",
        ),
        Err(e) => Check::new("setup", "Linux setup", Status::Bad, format!("{e:#}")),
    });
    checks
}
pub(crate) fn apply(id: &str, config: &Config, root: &Path) -> Result<String> {
    ensure!(id == "shaders", "Unsupported system fix: {id}");
    let i = super::Install::resolve(&super::Environment::capture(), &config.paths.shader_replace)?;
    i.validate(&config.paths.larp_exe)?;
    ensure!(i.core.parent() == Some(root), "Invalid runtime folder");
    let mut resolved = config.clone();
    resolved.paths.shader_replace = i.shaders;
    let _installation = crate::instance::lock_setup(id, root, &resolved)?;
    shaders::clean_shaders(&resolved, root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_warns_when_swap_is_low_on_16_gib_host() {
        let info = "MemTotal:       16777216 kB\nSwapTotal:             0 kB\n";
        let check = memory_check(info, Some(50.0));
        assert_eq!(check.status, Status::Warn);
        assert!(check.detail.contains("swap"));

        let plenty_swap = "MemTotal:       16777216 kB\nSwapTotal:       8388608 kB\n";
        assert_eq!(memory_check(plenty_swap, Some(50.0)).status, Status::Info);

        let plenty_ram = "MemTotal:       33554432 kB\nSwapTotal:             0 kB\n";
        assert_eq!(memory_check(plenty_ram, Some(50.0)).status, Status::Info);
    }

    #[test]
    fn limits_warn_when_max_map_count_or_nofile_ceiling_is_too_low() {
        let low_map = limits_check(Some(65_530), Some(1024), Some(1_048_576));
        assert_eq!(low_map.status, Status::Warn);
        assert!(low_map.detail.contains("vm.max_map_count"));

        let low_fd = limits_check(Some(1_048_576), Some(1024), Some(4096));
        assert_eq!(low_fd.status, Status::Warn);
        assert!(low_fd.detail.contains("ulimit -Hn"));

        // Soft limit of 1024 is fine when hard limit allows run.sh to raise it.
        let ok = limits_check(Some(2_147_483_642), Some(1024), Some(524_288));
        assert_eq!(ok.status, Status::Ok);

        // Unlimited hard limit (None) should also pass when max_map_count is sufficient.
        let unlimited_fd = limits_check(Some(1_048_576), Some(1024), None);
        assert_eq!(unlimited_fd.status, Status::Ok);
    }
}
