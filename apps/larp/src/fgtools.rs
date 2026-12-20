//! OptiScaler tool identification and INI routing, adapted from the GPL-3.0
//! LARP integration by gamingwithhomie (commit 2b07e5f93bf0af585d4f0e3b13f5239364b95411).
//! Community method credited upstream to maraciuca and ProcyonVan.
//! In VODKA this route requires a deliberate portable installation opt-in.
//! Identification matches self-reported version strings only, not a signature
//! or hash. It cannot authenticate a DLL. Use only trusted user-provided files.

use std::path::Path;


/// A frame generation tool, as its version resource names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    /// MFG Unlocker (`MFGUnlocker.dll`, usually installed as `winmm.dll`).
    MfgUnlocker,
    /// OptiScaler (`OptiScaler.dll`, installed under a proxy name).
    OptiScaler,
}

/// No version resource is looked for past this much of a `.rsrc` section
/// (MFG Unlocker 1.7.3's is 9 MiB: it carries its program data there).
const RSRC_LIMIT: u64 = 48 << 20;

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    let b = bytes.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes([b[0], b[1]]))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let b = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// Where the `.rsrc` section of a PE image is in its file (offset, size),
/// from the image's first bytes (`headers`).
fn rsrc_range(headers: &[u8]) -> Option<(u64, u64)> {
    if u16_at(headers, 0)? != 0x5A4D {
        return None;
    }
    let nt = u32_at(headers, 0x3C)? as usize;
    if u32_at(headers, nt)? != 0x0000_4550 {
        return None;
    }
    let sections = usize::from(u16_at(headers, nt.checked_add(6)?)?);
    let optional = usize::from(u16_at(headers, nt.checked_add(20)?)?);
    let table = nt.checked_add(24)?.checked_add(optional)?;
    (0..sections).find_map(|n| {
        let at = table.checked_add(n.checked_mul(40)?)?;
        let name = headers.get(at..at.checked_add(8)?)?;
        if name != b".rsrc\0\0\0" {
            return None;
        }
        let size = u32_at(headers, at + 16)?;
        let offset = u32_at(headers, at + 20)?;
        (size != 0 && offset != 0).then_some((u64::from(offset), u64::from(size)))
    })
}

/// The value of `key` in the version resource's string table, looked for in
/// the bytes of the `.rsrc` section: the key as UTF-16 with its NUL, the
/// padding to a 32-bit boundary, then the value up to its NUL. Only `.rsrc`
/// is given here: elsewhere in an image the same key is program data
/// (MFG Unlocker itself holds `ProductName` followed by `OptiScaler`, to
/// know OptiScaler by). The last one found stands.
fn version_string(rsrc: &[u8], key: &str) -> Option<String> {
    let needle: Vec<u8> = key
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut found = None;
    let mut from = 0;
    while let Some(at) = rsrc
        .get(from..)
        .and_then(|rest| rest.windows(needle.len()).position(|w| w == needle))
    {
        let mut start = from + at + needle.len();
        from = start;
        // Padding: at most one NUL word.
        if u16_at(rsrc, start) == Some(0) {
            start += 2;
        }
        let value: Vec<u16> = (0..128)
            .map_while(|n| u16_at(rsrc, start + n * 2).filter(|&c| c != 0))
            .collect();
        if !value.is_empty() {
            found = Some(String::from_utf16_lossy(&value));
        }
    }
    found
}

/// The tool a version resource names, by `ProductName` and
/// `OriginalFilename`.
fn classify(product: Option<&str>, original: Option<&str>) -> Option<Tool> {
    let is = |value: Option<&str>, name: &str| {
        value.is_some_and(|v| v.trim().eq_ignore_ascii_case(name))
    };
    if is(product, "MFG Unlocker") || is(original, "MFGUnlocker.dll") {
        Some(Tool::MfgUnlocker)
    } else if is(product, "OptiScaler") || is(original, "OptiScaler.dll") {
        Some(Tool::OptiScaler)
    } else {
        None
    }
}

/// The tool the `.rsrc` section `rsrc` names.
fn identify_rsrc(rsrc: &[u8]) -> Option<Tool> {
    classify(
        version_string(rsrc, "ProductName").as_deref(),
        version_string(rsrc, "OriginalFilename").as_deref(),
    )
}

/// The tool the file at `path` names in its version resource; `None` if
/// no supported name is found or the file cannot be read. Reads the headers
/// and `.rsrc` only; does not load, run or authenticate the file.
pub fn identify(path: &Path) -> Option<Tool> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let mut headers = Vec::new();
    file.by_ref().take(8192).read_to_end(&mut headers).ok()?;
    let (offset, size) = rsrc_range(&headers)?;
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut rsrc = Vec::new();
    file.take(size.min(RSRC_LIMIT))
        .read_to_end(&mut rsrc)
        .ok()?;
    identify_rsrc(&rsrc)
}

/// What `OptiScaler.ini` says of frame generation; `None` where a key is
/// not there or left at `auto`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OptiScaler {
    /// `[FrameGen] Enabled`.
    pub enabled: Option<bool>,
    /// `[FrameGen] FGInput`, lowercase (`dlssg`, `nukems`, `fsrfg`, `upscaler`, `nofg`, ...).
    pub input: Option<String>,
    /// `[FrameGen] FGOutput`, lowercase (`xefg`, `fsrfg`, `nukems`, `nofg`).
    pub output: Option<String>,
    /// `[XeFG] InterpolationCount`: the frames XeFG generates to each.
    pub interpolation: Option<u32>,
    /// `[DLSS] RenderPresetForAll` where `RenderPresetOverride=true` and the
    /// preset is not the default (0): OptiScaler then picks DLSS's preset,
    /// not larp.
    pub dlss_preset: Option<u32>,
}

/// Reads `OptiScaler.ini` ([`OptiScaler`]). Sections and keys without regard
/// to case; `;` starts a comment line; `auto` and an empty value are "not
/// set".
pub fn parse_ini(text: &str) -> OptiScaler {
    let mut found = OptiScaler::default();
    let mut section = String::new();
    let mut preset_override = false;
    let mut preset = None;
    for line in text.lines() {
        let line = line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.split(']').next()) {
            section = name.trim().to_ascii_lowercase();
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim().to_ascii_lowercase();
        if value.is_empty() || value == "auto" {
            continue;
        }
        let truth = match value.as_str() {
            "true" | "1" => Some(true),
            "false" | "0" => Some(false),
            _ => None,
        };
        match (section.as_str(), key.as_str()) {
            ("framegen", "enabled") => found.enabled = truth,
            ("framegen", "fginput") => found.input = Some(value),
            ("framegen", "fgoutput") => found.output = Some(value),
            ("xefg", "interpolationcount") => {
                found.interpolation = Some(value.parse().unwrap_or(0))
            }
            ("dlss", "renderpresetoverride") => preset_override = truth == Some(true),
            ("dlss", "renderpresetforall") => {
                preset = value.parse::<u32>().ok().filter(|&n| n != 0)
            }
            _ => {}
        }
    }
    found.dlss_preset = preset.filter(|_| preset_override);
    found
}

/// What OptiScaler does with frame generation, as its file says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// None: off, or no input or output named.
    Off,
    /// It answers for DLSS-G behind Streamline (`FGInput=dlssg` or
    /// `nukems`) and makes the frames with its output: larp's DLSS frame
    /// generation through the Streamline backend is what feeds it.
    ThroughStreamline,
    /// It takes its inputs from the upscaler or from FSR frame generation
    /// and presents the frames itself: larp's own frame generation is not
    /// part of it.
    ItsOwn,
}

impl OptiScaler {
    pub fn route(&self) -> Route {
        let named = |v: &Option<String>| v.as_deref().filter(|v| *v != "nofg").map(str::to_owned);
        let (Some(input), Some(_)) = (named(&self.input), named(&self.output)) else {
            return Route::Off;
        };
        if self.enabled != Some(true) {
            return Route::Off;
        }
        match input.as_str() {
            "dlssg" | "nukems" => Route::ThroughStreamline,
            _ => Route::ItsOwn,
        }
    }


}


/// Only the user-enabled portable experiment triggers this integration.
/// Do not search another installation, fetch DLLs, or edit the INI.
pub fn start(load: impl Fn(&Path) -> Result<(), u32>) -> anyhow::Result<()> {
    let exe = std::env::current_exe()?;
    let Some(dir) = exe.parent() else { return Ok(()) };
    let dll = dir.join("dxgi.dll");
    if !dir.join("vodka-optiscaler.txt").is_file() {
        // A proxy can be imported before main. Removing the marker alone
        // does not disable it: refuse to use potentially spoofed DXGI IDs.
        anyhow::ensure!(identify(&dll) != Some(Tool::OptiScaler),
            "dxgi.dll names OptiScaler in its version resource, but vodka-optiscaler.txt is absent; use a clean runtime folder or explicitly enable the experiment");
        return Ok(());
    }
    anyhow::ensure!(!std::env::var("LARP_NO_MODS").is_ok_and(|v| v.trim() == "1"),
        "OptiScaler experiment is enabled but native mods are disabled; remove the marker or enable mods");
    anyhow::ensure!(identify(&dll) == Some(Tool::OptiScaler),
        "OptiScaler experiment requires a user-installed dxgi.dll naming OptiScaler in its version resource; DLL authenticity is not verified");
    let ini = std::fs::read_to_string(dir.join("OptiScaler.ini"))?;
    let config = parse_ini(&ini);
    anyhow::ensure!(config.route() == Route::ThroughStreamline
        && config.input.as_deref() == Some("dlssg") && config.output.as_deref() == Some("xefg"),
        "OptiScaler experiment needs [FrameGen] Enabled=true, FGInput=dlssg, FGOutput=xefg");
    let each = config.interpolation.unwrap_or(1);
    anyhow::ensure!((1..=3).contains(&each), "This experiment accepts XeFG InterpolationCount 1, 2 or 3");
    // Match the upstream pack or the current plugin method, never both.
    let plugin = dir.join("OptiScaler").join("plugins").join("MFGUnlocker.asi");
    let proxy = dir.join("winmm.dll");
    let plugin_found = identify(&plugin) == Some(Tool::MfgUnlocker);
    let proxy_found = identify(&proxy) == Some(Tool::MfgUnlocker);
    anyhow::ensure!(!(plugin_found && proxy_found),
        "Remove the duplicate MFG Unlocker: use the OptiScaler ASI plugin OR winmm.dll, not both");
    if each > 1 {
        anyhow::ensure!(plugin_found || proxy_found, "XeMFG needs a user-installed DLL or ASI plugin naming MFG Unlocker in its version resource; file authenticity is not verified");
        anyhow::ensure!(!plugin_found || ini_true(&ini, "plugins", "loadasiplugins"),
            "Set [Plugins] LoadAsiPlugins=true in OptiScaler.ini for the ASI installation");
    }
    // Check-to-load is not atomic; the user must control the installation
    // folder and its contents. A matching version string is not authentication.
    tracing::warn!("OptiScaler: external files are selected by self-reported version names, not authenticated; use only trusted files in a private installation folder");
    // Before VODKA creates a device, explicitly load the named proxy.
    // LoadLibrary on its full path is idempotent if Windows already loaded it.
    load(&dll).map_err(|code| anyhow::anyhow!("OptiScaler dxgi.dll load failed (Windows error {code})"))?;
    if proxy_found {
        load(&proxy).map_err(|code| anyhow::anyhow!("MFG Unlocker winmm.dll load failed (Windows error {code})"))?;
    }
    larp_gpu::streamline::enable_optiscaler(each + 1);
    tracing::info!(path = %dll.display(), requested_output_multiplier = each + 1,
        plugin_found, proxy_found, "OptiScaler: experimental DLSSG input / XeFG output selected; output count is owned by OptiScaler, not VODKA");
    Ok(())
}

fn ini_true(text: &str, want_section: &str, want_key: &str) -> bool {
    let mut section = "";
    let mut result = false;
    for line in text.lines() {
        let line = line.trim().trim_start_matches('\u{feff}');
        if line.starts_with(';') || line.starts_with('#') { continue; }
        if let Some(name) = line.strip_prefix('[').and_then(|v| v.split(']').next()) {
            section = name.trim();
        } else if let Some((key, value)) = line.split_once('=') {
            if section.eq_ignore_ascii_case(want_section) && key.trim().eq_ignore_ascii_case(want_key) {
                result = matches!(value.trim().to_ascii_lowercase().as_str(), "true" | "1");
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn config_routes_only_explicitly_enabled_streamline_input() {
        let good = parse_ini("[FrameGen]\nEnabled=true\nFGInput=DLSSG\nFGOutput=XeFG\n[XeFG]\nInterpolationCount=3");
        assert_eq!(good.route(), Route::ThroughStreamline);
        assert_eq!(good.interpolation, Some(3));
        assert_eq!(parse_ini("[FrameGen]\nEnabled=false\nFGInput=dlssg\nFGOutput=xefg").route(), Route::Off);
        assert_eq!(parse_ini("[FrameGen]\nEnabled=true\nFGInput=fsrfg\nFGOutput=xefg").route(), Route::ItsOwn);
    }
    #[test]
    fn version_resource_names_are_advisory() {
        // A synthetic byte string is enough to claim a supported product.
        // This is intentional classification, not a trusted signature.
        let resource: Vec<u8> = "ProductName\0OptiScaler\0"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(identify_rsrc(&resource), Some(Tool::OptiScaler));
        assert_eq!(identify_rsrc(&resource[..4]), None);
        assert_eq!(rsrc_range(&[0x4d, 0x5a]), None);
    }
    #[test]
    fn version_names_are_not_filenames_and_plugin_opt_in_is_explicit() {
        assert_eq!(classify(Some("OptiScaler"), None), Some(Tool::OptiScaler));
        assert_eq!(classify(None, Some("dxgi.dll")), None);
        assert_eq!(classify(None, Some("MFGUnlocker.dll")), Some(Tool::MfgUnlocker));
        assert!(ini_true("[Plugins]\nLoadAsiPlugins=true", "plugins", "loadasiplugins"));
        assert!(!ini_true("[Other]\nLoadAsiPlugins=true", "plugins", "loadasiplugins"));
        assert!(!ini_true("[Plugins]\nLoadAsiPlugins=true\nLoadAsiPlugins=false", "plugins", "loadasiplugins"));
    }
}
