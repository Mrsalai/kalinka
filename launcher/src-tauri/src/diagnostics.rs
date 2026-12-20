//! A local, opt-in report. Never send logs, paths or settings in the issue URL.
mod redact;
#[cfg(test)]
mod tests;

use crate::{
    Config, Launcher, Reply, budget, hardware,
    process::{self, Kind, Line, crash::Crash},
    runtimes, settings, updater,
};
use redact::Redactor;
use serde::Serialize;
use std::{
    collections::VecDeque,
    fmt::Write,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};
use tauri::{State, async_runtime};

// The repository disables blank issues. Use the bug form's actual field IDs.
pub(crate) const ISSUE_URL: &str = concat!(
    "https://github.com/skuza-oss/vodka/issues/new?template=bug_report.yml",
    "&title=The%20game%20closed%20unexpectedly",
    "&what=The%20game%20closed%20unexpectedly.%20See%20diagnostics%20below.",
    "&logs=Review%20and%20paste%20the%20copied%20diagnostics%20here."
);

const MAX_LINES: usize = 100;
const MAX_LINE_BYTES: usize = 4096;
const SOURCE_BYTES: usize = 12 * 1024;
const FILE_TAIL_BYTES: u64 = 32 * 1024;
const REPORT_BYTES: usize = 48 * 1024;
const UNKNOWN: &str = "unknown";

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Category {
    Launcher,
    Game,
    Shaders,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Level {
    Info,
    Warn,
    Error,
}

// Keep stdout/stderr for older clients. Category identifies the product source.
#[derive(Clone, Serialize)]
pub(crate) struct LogEvent<'a> {
    #[serde(flatten)]
    line: &'a Line,
    category: Category,
    level: Level,
}

impl<'a> LogEvent<'a> {
    pub(crate) fn new(line: &'a Line, kind: Kind, failed: bool) -> Self {
        let text = line.text.trim_start();
        let trace = text
            .split_once(' ')
            .filter(|(stamp, _)| {
                stamp.ends_with('Z') && stamp.starts_with(|c: char| c.is_ascii_digit())
            })
            .map_or(text, |(_, rest)| rest.trim_start());
        let mut fields = trace.split_whitespace();
        let first = fields.next().unwrap_or("").trim_matches(['[', ']', ':']);
        let target = fields.next().unwrap_or("");
        let category = if line.source == "launcher" || kind == Kind::Profile {
            Category::Launcher
        } else if kind == Kind::Shaders
            || matches!(
                first,
                "PROGRESS" | "programs" | "containers" | "DXIL" | "replaced"
            )
            || target.starts_with("larp_shader")
            || target.starts_with("larp_gpu::shader")
            || target.starts_with("larp_gpu::pipeline")
        {
            Category::Shaders
        } else {
            Category::Game
        };
        // Tracing sends informational messages to stderr as well.
        let level = if failed
            || first.eq_ignore_ascii_case("error")
            || first.eq_ignore_ascii_case("fatal")
            || text.contains("panicked at ")
            || text.starts_with("Reading process output:")
            || text.starts_with("LLVM ERROR:")
            || text.starts_with("larp: unhandled exception ")
            || text.starts_with("larp: host GPU failure:")
            || text.starts_with("larp: windows commit limit reached")
            || text.starts_with("larp: unimplemented import ")
        {
            Level::Error
        } else if first.eq_ignore_ascii_case("warn")
            || first.eq_ignore_ascii_case("warning")
            || text.starts_with("larp: first-chance exception ")
            || (line.source == "launcher"
                && (text.starts_with("Skipped ") || text.contains(" is missing.")))
        {
            Level::Warn
        } else {
            Level::Info
        };
        Self {
            line,
            category,
            level,
        }
    }
}

// launcher.log combines sessions and loses the operation kind. Retain bounded
// tails at the event producer so a busy source cannot evict another's errors.
#[derive(Clone, Default)]
pub(crate) struct History {
    lines: [VecDeque<String>; 3],
    crash: Option<Crash>,
}

fn append_bounded_lines<'a>(
    report: &mut String,
    heading: &str,
    lines: impl DoubleEndedIterator<Item = &'a str>,
    scrub: &Redactor,
    count: usize,
) {
    let _ = writeln!(report, "\n{heading}");
    let mut remaining = SOURCE_BYTES;
    let mut tail = Vec::new();
    for text in lines.rev().take(count.min(MAX_LINES)) {
        let line = scrub.line(text);
        if line.len() + 1 > remaining {
            break;
        }
        remaining -= line.len() + 1;
        tail.push(line);
    }
    for line in tail.iter().rev() {
        let _ = writeln!(report, "{line}");
    }
}

fn open_regular_tail_source(path: &Path) -> Option<(File, u64)> {
    #[cfg(unix)]
    let (file, meta) = {
        use rustix::fs::{Mode, OFlags, open};
        let fd = open(
            path,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK,
            Mode::empty(),
        )
        .ok()?;
        let file = File::from(fd);
        let meta = file.metadata().ok()?;
        (file, meta)
    };
    #[cfg(not(unix))]
    let (file, meta) = {
        let meta = std::fs::symlink_metadata(path).ok()?;
        if !meta.file_type().is_file() {
            return None;
        }
        (File::open(path).ok()?, meta)
    };
    meta.file_type().is_file().then_some((file, meta.len()))
}

fn read_plain_tail_lines(path: &Path) -> Vec<String> {
    let Some((mut file, len)) = open_regular_tail_source(path) else {
        return Vec::new();
    };
    let start = len.saturating_sub(FILE_TAIL_BYTES);
    if start > 0 && file.seek(SeekFrom::Start(start)).is_err() {
        return Vec::new();
    }
    let mut bytes = Vec::new();
    if file.take(FILE_TAIL_BYTES).read_to_end(&mut bytes).is_err() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut lines = text.lines();
    if start > 0 {
        // Seek can land mid-line; discard the partial leading fragment.
        lines.next();
    }
    lines
        .map(|line| {
            let line = line.trim_end_matches('\r');
            if line.len() > MAX_LINE_BYTES {
                "[oversized line omitted]".to_owned()
            } else {
                line.to_owned()
            }
        })
        .collect()
}

impl History {
    pub(crate) fn last_crash(&self) -> Option<&Crash> {
        self.crash.as_ref()
    }

    pub(crate) fn record(&mut self, events: &[LogEvent<'_>], crash: Option<&Crash>) {
        if let Some(crash) = crash {
            self.crash = Some(crash.clone());
        }
        for event in events {
            let lines = &mut self.lines[event.category as usize];
            if lines.len() == MAX_LINES {
                lines.pop_front();
            }
            let line = event.line;
            let text = if line.text.len() > MAX_LINE_BYTES {
                "[oversized line omitted]"
            } else {
                &line.text
            };
            lines.push_back(format!("[{}] {text}", line.source));
        }
    }

    fn append_logs(&self, report: &mut String, scrub: &Redactor, count: usize) {
        for (name, lines) in ["Launcher", "Game", "Shaders"].into_iter().zip(&self.lines) {
            append_bounded_lines(
                report,
                &format!("{name} (current session)"),
                lines.iter().map(String::as_str),
                scrub,
                count,
            );
        }
    }
}

#[tauri::command]
pub(crate) async fn build_diagnostics(
    state: State<'_, Launcher>,
    config: Config,
    lines_per_source: Option<usize>,
) -> Reply<String> {
    let base = state.base.clone();
    let history = state.runner.history.lock().unwrap().clone();
    async_runtime::spawn_blocking(move || {
        report(
            &config,
            &base,
            &history,
            lines_per_source.unwrap_or(40),
            &hardware::for_diagnostics(),
        )
    })
    .await
    .map_err(|_| "Could not build diagnostics.".to_owned())
}

fn runtime_version<'a>(build: Option<&str>, launcher_build: &str, version: &'a str) -> &'a str {
    // Only a paired release stamp identifies the runtime's release version.
    if build == Some(launcher_build) && launcher_build != "dev" {
        version
    } else {
        UNKNOWN
    }
}

pub(crate) fn startup_gpu_lines(hw: &hardware::Hardware) -> Vec<String> {
    gpu_lines(hw, None)
}

fn gpu_lines(hw: &hardware::Hardware, scrub: Option<&Redactor>) -> Vec<String> {
    let stamp =
        |label: &str, name: &str, arch: &str, vram: Option<usize>, version: Option<&str>| {
            let name = scrub.map_or_else(|| name.replace(['\r', '\n'], " "), |s| s.line(name));
            let memory = vram.map_or_else(|| UNKNOWN.to_owned(), |v| (v >> 20).to_string());
            let driver = version.unwrap_or(UNKNOWN);
            let sep = if scrub.is_some() { "\n" } else { " | " };
            format!(
                "{label}: {name}{sep}Arch: {arch}{sep}VRAM (MiB): {memory}{sep}Driver: {driver}"
            )
        };
    let mut lines = vec![stamp(
        "GPU",
        hw.gpu.as_deref().unwrap_or(UNKNOWN),
        &hw.arch,
        hw.vram_bytes,
        hw.driver_version.as_deref().or(hw.driver.as_deref()),
    )];
    for card in &hw.additional_adapters {
        lines.push(stamp(
            "Additional GPU",
            &card.gpu,
            &hardware::architecture(Some(&card.gpu)),
            Some(card.vram_bytes),
            card.driver_version.as_deref(),
        ));
    }
    lines
}

fn report(
    config: &Config,
    base: &Path,
    history: &History,
    count: usize,
    hw: &hardware::Hardware,
) -> String {
    let scrub = Redactor::new(&config.paths, base);
    let exe = &config.paths.larp_exe;
    let root = process::runtime_dir(exe).ok();
    let build = root.as_ref().and_then(|_| updater::installed_build_id(exe));
    let launcher_build = env!("VODKA_BUILD_ID");
    let version = updater::CURRENT_VERSION;
    let runtime = runtime_version(build.as_deref(), launcher_build, version);
    let mut text = format!(
        "VODKA diagnostics\nLauncher {version} (build {launcher_build})\nRuntime {runtime} (build {})\n\
         OS: {}\n{}\nLogical cores: {}\n",
        build.as_deref().unwrap_or(UNKNOWN),
        scrub.line(&hw.os),
        gpu_lines(hw, Some(&scrub)).join("\n"),
        hw.logical_cores,
    );
    // Never serialize Config or free-form paths. Launch choice strings must
    // pass the same allow-lists as Play. settings::load returns known choices.
    let data = &config.paths.data_dir;
    let saved = data
        .is_absolute()
        .then(|| settings::load(data).ok())
        .flatten();
    if config.validate().is_ok() {
        let opt = &config.launch;
        let fit = budget::evaluate_config_fit(
            hw,
            config,
            saved.as_ref().unwrap_or(&settings::Values::new()),
        );
        if fit.verdict != "fits" {
            let mut active = Vec::new();
            for segment in &fit.segments {
                let key = segment.id;
                let value = match key {
                    "console" => Some(&opt.console),
                    "resolution" => Some(&opt.resolution),
                    _ => saved.as_ref().and_then(|s| s.get(key)),
                };
                #[cfg(target_os = "linux")]
                let value = config.linux.pins.get(key).or(value);
                active.push(match value.map_or("default", String::as_str) {
                    "on" => key.to_owned(),
                    value => format!("{key}={value}"),
                });
            }
            if fit.flagged_controls.contains(&"dlssPreset") {
                active.push(format!("dlss_preset={}", opt.dlss_preset));
            }
            if fit.flagged_controls.contains(&"dlssInt8") {
                active.push(format!("dlss_int8={}", opt.dlss_int8));
            }
            let memory = format!(
                "est. {:.1} / {:.1} GB usable on {:.1} GB",
                fit.estimated_gb, fit.budget_gb, fit.total_vram_gb
            );
            let _ = writeln!(
                text,
                "Config fit: {} ({memory} {}; active: {})",
                fit.verdict,
                fit.arch,
                active.join(", ")
            );
        }
        let launch = serde_json::json!({
            "configFit": fit,
            "console": opt.console, "resolution": opt.resolution, "rt": opt.rt,
            "dlssPreset": opt.dlss_preset, "dlssInt8": opt.dlss_int8,
            "useMfgUnlocker": opt.use_mfg_unlocker, "asyncCompute": opt.async_compute,
            "disableNativeMods": opt.disable_native_mods, "prepareMode": opt.prepare_mode,
            "lazyPipelines": opt.lazy_pipelines, "gpuCrashDiagnostics": opt.gpu_crash_diagnostics,
            "vsync": opt.vsync, "allowTearing": opt.allow_tearing, "ultrawide": opt.ultrawide,
            "mipBias": opt.mip_bias, "streamBudget": opt.stream_budget, "cardBudget": opt.card_budget,
            "keptMipsMb": opt.kept_mips_mb, "subrenderWorkers": opt.subrender_workers,
        });
        let _ = writeln!(text, "Current launch settings: {launch}");
    } else {
        text.push_str("Current launch settings: unavailable\n");
    }
    let saved = saved.and_then(|values| serde_json::to_string(&values).ok());
    let _ = writeln!(
        text,
        "Saved game overrides: {}",
        saved.as_deref().unwrap_or(UNKNOWN)
    );
    text.push_str("Runtime verification:\n");
    if let Some(root) = root {
        for status in runtimes::list(Some(&root)) {
            let _ = writeln!(text, "{}", status.verification());
        }
    } else {
        text.push_str("unavailable\n");
    }
    let crash = history
        .last_crash()
        .and_then(|c| serde_json::to_string(c).ok());
    let _ = writeln!(
        text,
        "Last Play failure (current session): {}",
        crash.map(|c| scrub.line(&c)).as_deref().unwrap_or("none")
    );
    history.append_logs(&mut text, &scrub, count);
    if count > 0 {
        if cfg!(target_os = "linux")
            && history.lines[Category::Game as usize].is_empty()
            && config.paths.cache_dir.is_absolute()
        {
            let lines = read_plain_tail_lines(&config.paths.cache_dir.join("last-run.log"));
            if !lines.is_empty() {
                append_bounded_lines(
                    &mut text,
                    "Runtime log (last-run.log; may be from an earlier session)",
                    lines.iter().map(String::as_str),
                    &scrub,
                    count,
                );
            }
        }
        if config.paths.data_dir.is_absolute() {
            let lines = read_plain_tail_lines(&config.paths.data_dir.join("stalls.log"));
            if !lines.is_empty() {
                append_bounded_lines(
                    &mut text,
                    "Stall log tail (stalls.log; append-only across sessions)",
                    lines.iter().map(String::as_str),
                    &scrub,
                    count.min(10),
                );
            }
        }
    }
    text.truncate(text.floor_char_boundary(REPORT_BYTES));
    text
}
