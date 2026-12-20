//! Translate presentation strings only. Keep option IDs, driver replies and paths intact.
use larp_core::i18n::{format as tf, text as tr};

fn field(s: &str) -> &str {
    let key = match s {
        "AimSensitivity" => "vmenu.controls.aim_sensitivity",
        "Sensitivity" => "vmenu.controls.stick_sensitivity",
        "InvertY" => "vmenu.controls.invert_y",
        "SprintMode" => "vmenu.controls.sprint_mode",
        "KeyboardDriving" => "vmenu.controls.keyboard_driving",
        "VehicleAutoCenter" => "vmenu.controls.vehicle_auto_center",
        "NativeActions" => "vmenu.controls.native_actions",
        "WheelWeaponSwitch" => "vmenu.controls.wheel_weapon_switch",
        "AutoPadLayout" => "vmenu.controls.auto_pad_layout",
        "Prompts" => "vmenu.controls.prompt_style",
        "on" => "menu.choice.on",
        "off" => "menu.choice.off",
        "auto" => "menu.choice.auto",
        "tap" => "vmenu.choice.tap",
        "hold" => "vmenu.choice.hold",
        "holda" => "vmenu.choice.holda",
        "click" => "vmenu.choice.click",
        "always" => "vmenu.choice.always",
        "keys" => "vmenu.choice.keys",
        "xbox" => "vmenu.choice.xbox",
        "playstation" => "vmenu.choice.playstation",
        "not readied" => "status.not_readied",
        "linear HDR" => "status.sharpen_mode_hdr",
        _ => return s,
    };
    tr(key)
}

pub(super) fn display(s: String) -> String {
    if s.is_empty() || larp_core::i18n::language() == "en" {
        return s;
    }
    if larp_core::i18n::language() == "ru" {
        let local = super::ru::display(s.clone());
        if local != s {
            return local;
        }
    }
    if let Some(t) = status(&s) {
        return t;
    }
    s
}

fn status(s: &str) -> Option<String> {
    let t = tr;
    let on = t("menu.choice.on");
    let off = t("menu.choice.off");
    let wait = t("live.pending");
    let pause = t("live.paused");
    let need = t("live.needs");
    let unavailable = t("live.missing");
    let error = t("live.error");
    let disabled = t("live.disabled");
    let ready = t("live.ready");
    let active = t("live.active");
    if let Some(head) = s.strip_suffix(" is active.") {
        let (prefix, backend) = head.rsplit_once(". ").unwrap_or(("", head));
        if matches!(backend.split_whitespace().next(), Some("DLSS" | "FSR" | "XeSS")) {
            let state = format!("{backend}: {active}");
            return Some(if prefix.is_empty() {
                state
            } else {
                format!("{} {state}", display(format!("{prefix}.")))
            });
        }
    }
    let log = t("live.log");
    let or = t("live.or");
    let retry = t("live.retry");
    let startup = t("live.start");
    let exact = match s {
        "Now: borderless fullscreen." | "now: borderless fullscreen" => {
            return Some(tf("vmenu.this_run", &[&t("vmenu.choice.borderless")]));
        }
        "Now: windowed." | "now: windowed" => return Some(tf("vmenu.this_run", &[&t("vmenu.choice.windowed")])),
        "Rebind cancelled." => "controls.note.rebind_cancelled",
        "No effect while HDR10 is inactive." => "live.hdr_inactive",
        "Requested, but Windows HDR is off on this display (running SDR)." => "live.sdr",
        "Paused for GPU memory. Waiting for 300 stable frames." => "live.steady",
        "Fell back to DLSS SR after driver refusals." => "live.fallback",
        "Paused while XeSS frame generation uses Intel XeLL." => {
            return Some(format!("{pause}: XeSS FG + Intel XeLL"));
        }
        "nvngx_latewarp.dll missing (Launcher -> Get Runtimes or copy to dlss/)" => {
            return Some(format!("{need}: dlss/nvngx_latewarp.dll"));
        }
        "NVIDIA Reflex 2 unavailable: NGX feature 15 failed (see log)" => {
            return Some(format!("Reflex 2: {error} NGX 15. {log}."));
        }
        "Paused: frame generation is on and LARP_FRAME_WARP_WITH_FG=0" => {
            return Some(format!("{pause}: FG + LARP_FRAME_WARP_WITH_FG=0"));
        }
        "Paused: FSR/XeSS frame generation (use DLSS or turn it off)" => {
            return Some(format!("{pause}: FSR/XeSS FG. DLSS {or} FG: {off}"));
        }
        "Paused: DLSS-G refused the distortion field (until resize)" => {
            return Some(format!(
                "DLSS-G: {}. {}",
                t("live.refused"),
                t("live.until")
            ));
        }
        "Paused: picture stretched to the window" => {
            return Some(format!("{pause}: {}", t("live.stretch")));
        }
        "NVIDIA Reflex 2 (calibrating mouse...)" => {
            return Some(format!("NVIDIA Reflex 2: {}…", t("live.mouse")));
        }
        "NVIDIA Reflex 2 ready (warps while the camera turns)" => {
            return Some(format!("NVIDIA Reflex 2 Frame Warp: {ready}"));
        }
        "XeSS frame generation is unavailable. Enable it at startup with libxess_fg.dll and libxell.dll installed." => {
            return Some(format!(
                "XeSS FG: {need} libxess_fg.dll + libxell.dll ({startup})"
            ));
        }
        "Needs the layer's upscaler (DLSS or FSR) on." => {
            return Some(format!("{}: DLSS {or} FSR", t("live.enable")));
        }
        "Series S native mode unavailable. Using Quality." => {
            return Some(format!(
                "Series S: {} — {unavailable}. → {}",
                t("menu.choice.native"),
                t("menu.choice.quality")
            ));
        }
        "XeSS answers." => return Some(format!("XeSS: {ready}")),
        "Unavailable. See local log for details. Restart to retry." => {
            return Some(format!("{unavailable}. {log}. {retry}."));
        }
        "Paused: openNR conflicts with DLSS FG and MFG Unlocker." => {
            return Some(format!(
                "{pause}: {} openNR + DLSS FG + MFG Unlocker",
                t("live.conflict")
            ));
        }
        "Enable DLSS, FSR or XeSS upscaling to use Neural Rendering." => {
            return Some(format!("NR: {} DLSS, FSR {or} XeSS", t("live.enable")));
        }
        "Waiting for depth and motion vectors from DLSS, FSR or XeSS." => {
            return Some(format!("{} (DLSS/FSR/XeSS)", t("live.depth")));
        }
        "Unavailable (NGX SuperSamplingDenoising missing; check bin/dlss/nvngx_dlssd.dll)." => {
            return Some(format!("NGX: {need} bin/dlss/nvngx_dlssd.dll"));
        }
        "Off (DLSS Super Resolution active)." => {
            return Some(format!("{off} (DLSS Super Resolution: {on})"));
        }
        "On (waiting for G-buffer pass)." => return Some(format!("{on} ({wait}: G-buffer)")),
        "Crowd density hooks are unavailable for this build."
        | "Traffic density hooks are unavailable for this build." => "live.disabled",
        "Rain Fix unavailable. Requires the weather hook for build 1.0.2.1." => {
            return Some(format!("{disabled}. {need}: 1.0.2.1"));
        }
        "Stick response inactive on this build. Your choices are saved." => {
            return Some(format!("{disabled}. {}.", t("live.saved")));
        }
        _ => "",
    };
    if !exact.is_empty() {
        return Some(t(exact).into());
    }
    if let Some((head, tail)) = s.split_once(" Its most is ") {
        return Some(format!("{}. {}: {}", status(head)?, t("live.max"), tail));
    }
    if let Some((head, tail)) = s
        .split_once(". ")
        .filter(|(_, r)| r.ends_with('.') && r.contains(" requested, cap "))
    {
        let (a, b) = tail.strip_suffix('.')?.split_once(" requested, cap ")?;
        return Some(format!(
            "{} {}",
            status(&format!("{head}."))?,
            tf("live.cap", &[&a, &b])
        ));
    }
    if let Some((mode, tail)) = s
        .strip_prefix("DLSS ")
        .and_then(|v| v.split_once(" configured, "))
    {
        let detail = if tail == "waiting for samples." {
            t("notice.dlss").to_owned()
        } else {
            format!(
                "{}: {}",
                t("live.avg"),
                tail.strip_prefix("recent average ")?
            )
        };
        return Some(format!("DLSS {mode}: {detail}"));
    }
    if let Some((mode, tail)) = s
        .strip_prefix("Intel XeSS ")
        .and_then(|v| v.split_once(" (chosen at startup)"))
    {
        let detail = if mode == "frame generation is on" {
            t("notice.dlss")
        } else {
            mode.strip_suffix(" generates")?
        };
        let cap = if let Some((req, v)) = tail
            .strip_prefix(" (")
            .and_then(|r| r.split_once(" requested; Intel caps XeSS FG at "))
        {
            tf("live.cap", &[&req, &v.split_once(" on non-Intel")?.0])
        } else {
            String::new()
        };
        return Some(
            format!("XeSS FG ({startup}): {detail} {cap}")
                .trim_end()
                .to_owned(),
        );
    }
    if let Some((key, v)) = s.split_once(" -> ").filter(|(k, _)| field(k) != *k) {
        let (value, file) = v.split_once(" (")?;
        let timing = if file.starts_with("next start, ") {
            t("vmenu.when.start")
        } else {
            ""
        };
        return Some(format!(
            "{} → {} {} ({}",
            field(key),
            field(value),
            timing,
            file.trim_start_matches("next start, ")
        ));
    }
    if let Some(n) = s
        .strip_prefix("Active at ")
        .and_then(|v| v.strip_suffix("% resolution."))
    {
        return Some(
            if let Some((a, b)) = n.split_once("% resolution. Pending ") {
                format!("{active}: {a}%. {wait}: {b}%")
            } else {
                format!("{active}: {n}%")
            },
        );
    }
    if let Some(v) = s.strip_prefix("NVIDIA Reflex 2 (NGX) | ") {
        let (gpu, rest) = v.split_once(" us GPU | input age ")?;
        let (age, deg) = rest.split_once(" ms | ")?;
        return Some(format!(
            "Reflex 2 | GPU {gpu} µs | {} {age} ms | {}°",
            t("live.input"),
            deg.strip_suffix(" deg")?
        ));
    }
    if let Some(filter) = s
        .strip_prefix("Off (DLSS filter: ")
        .and_then(|v| v.strip_suffix(")."))
    {
        return Some(format!("{off} ({} DLSS: {filter})", t("live.filter")));
    }
    if let Some(v) = s.strip_prefix("DLSS error ") {
        return Some(format!("DLSS: {error} {v}"));
    }
    if let Some(v) = s
        .strip_prefix("XeSS ")
        .and_then(|v| v.strip_suffix(" answers."))
    {
        return Some(format!("XeSS {v}: {ready}"));
    }
    if let Some((a, b)) = s.split_once(" failed: ") {
        return Some(format!("{a}: {error} — {b}"));
    }
    if let Some((a, b)) = s.split_once(" on DLSS's picture") {
        return Some(format!(
            "{a} (DLSS){}",
            b.replace("linear HDR", t("status.sharpen_mode_hdr"))
        ));
    }
    if let Some(v) = s
        .strip_prefix("Alerts dismissed with ")
        .and_then(|v| v.strip_suffix(" for this session."))
    {
        return Some(format!("{} ({v})", t("live.alerts")));
    }
    // Match complete messages only, preserving dynamic values including punctuation.
    for &(pattern, key) in PATTERNS {
        if let Some(args) = capture(pattern, s) {
            let refs: Vec<&dyn std::fmt::Display> =
                args.iter().map(|a| a as &dyn std::fmt::Display).collect();
            return Some(tf(key, &refs));
        }
    }
    None
}

fn capture<'a>(pattern: &str, s: &'a str) -> Option<Vec<&'a str>> {
    let mut parts = pattern.split("{}");
    let mut rest = s.strip_prefix(parts.next()?)?;
    let mut args = Vec::new();
    let mut chunks = parts.peekable();
    while let Some(delimiter) = chunks.next() {
        if chunks.peek().is_none() {
            args.push(field(rest.strip_suffix(delimiter)?));
            rest = "";
        } else {
            let (value, tail) = rest.split_once(delimiter)?;
            args.push(field(value));
            rest = tail;
        }
    }
    rest.is_empty().then_some(args)
}

const PATTERNS: &[(&str, &str)] = &[
    ("Active: HDR10 (paper white {} nits).", "live.hdr"),
    ("Active ({} upscalings, {} SR fallbacks).", "live.rr"),
    (
        "Limiter bar hidden with {}; press it again to show.",
        "live.bar",
    ),
    (
        "Given to the driver at the title's next frame.",
        "status.reflex_next_frame",
    ),
    ("The driver refused the mode.", "status.reflex_refused"),
    (
        "Waits for the title's frame reset.",
        "status.waits_frame_reset",
    ),
    ("Taken at the next start.", "status.taken_next_start"),
    ("DLSS answers.", "status.dlss_answers"),
    ("FSR answers.", "status.fsr_answers"),
    ("FSR {} answers.", "status.fsr_version_answers"),
    ("FSR's own sharpening (RCAS).", "status.sharpen_fsr"),
    (
        "The title's own upscaler is not sharpened.",
        "status.sharpen_title_unsupported",
    ),
    (
        "not in effect: the title's band choice is not the layer's on this build",
        "status.texture_drop_inactive",
    ),
    (
        "{}: taken at the title's next present.",
        "status.fg_next_present",
    ),
    (
        "FSR generates {} to each frame ({}x), by {}.",
        "status.fg_fsr_active",
    ),
    ("Not there: {}.", "status.not_there"),
    ("{} not there: {}.", "status.upscaler_missing"),
    ("Cleared {} (saved {}).", "vmenu.note.cleared"),
    (
        "Cleared {}, could not save ({}).",
        "vmenu.note.cleared_failed",
    ),
    ("Bound {} -> {} ({}).", "vmenu.note.bound"),
    ("Could not bind {} -> {} ({}).", "vmenu.note.bind_failed"),
    (
        "Could not save bindings.ini ({}).",
        "vmenu.note.save_bindings_failed",
    ),
    ("Reset controls to defaults ({}).", "vmenu.note.reset_done"),
    (
        "Could not reset bindings.ini ({}).",
        "vmenu.note.reset_failed",
    ),
    (
        "Fixed by {} in the environment: not changed here.",
        "vmenu.note.fixed_env",
    ),
    (
        "Could not save settings.ini. Check file access and try again.",
        "vmenu.note.save_failed",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn feedback_matches_only_whole_patterns() {
        assert_eq!(
            capture("FSR {} answers.", "FSR 3.1 answers.").unwrap(),
            ["3.1"]
        );
        assert!(capture("DLSS answers.", "DLSS answers. Extra").is_none());
        assert_eq!(
            capture("Bound {} -> {} ({}).", "Bound A -> B (D:/test (1).ini).").unwrap(),
            ["A", "B", "D:/test (1).ini"]
        );
    }
}
