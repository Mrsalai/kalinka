use serde::{Deserialize, Serialize};

pub(crate) use crate::platform::detect;
pub(crate) use detect as for_diagnostics;

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AdditionalAdapter {
    pub gpu: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor_id: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<u32>,
    pub vram_bytes: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver_version: Option<String>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hardware {
    pub gpu: Option<String>,
    pub arch: String,
    pub vendor_id: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<u32>,
    pub vram_bytes: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_height: Option<u32>,
    pub logical_cores: usize,
    pub os: String,
    pub driver: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver_version: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) additional_adapters: Vec<AdditionalAdapter>,
}

/// The display size that Ultrawide fills when Resolution is Auto. Without a
/// requested size the game reads the primary display itself, accepting the
/// range of `auto_res` in larp-ultrawide's options.rs.
pub(crate) fn ultrawide_display(ultrawide: bool, display: Option<(u32, u32)>) -> Option<(u32, u32)> {
    display.filter(|(width, height)| {
        ultrawide && (640..=7680).contains(width) && (360..=4320).contains(height)
    })
}

/// The output size of an Auto resolution, matching outputSize in controls.ts.
pub(crate) fn auto_output(console: &str, ultrawide: bool, display: Option<(u32, u32)>) -> String {
    match ultrawide_display(ultrawide, display) {
        Some((width, height)) => format!("{width}x{height}"),
        None => default_resolution(console, display).into(),
    }
}

// Keep the ordering policy in sync with outputSize in controls.ts.
pub(crate) fn default_resolution(console: &str, display: Option<(u32, u32)>) -> &'static str {
    let x = console == "series-x";
    let Some((width, height)) = display else {
        return if x { "3840x2160" } else { "1920x1080" };
    };
    let cap = if x { 3840 * 2400 } else { 2560 * 1440 };
    crate::settings::SETTINGS
        .iter()
        .find(|def| def.key == "resolution")
        .unwrap()
        .choices
        .iter()
        .filter_map(|choice| {
            let (w, h) = choice.text.split_once('x')?;
            let (w, h) = (w.parse::<u32>().ok()?, h.parse::<u32>().ok()?);
            let same_aspect = u64::from(w) * u64::from(height) == u64::from(h) * u64::from(width);
            (w <= width && h <= height && w * h <= cap).then_some(((same_aspect, w * h), choice.text))
        })
        .max_by_key(|&(rank, _)| rank)
        .map_or("1280x720", |(_, size)| size)
}

#[test]
fn auto_resolution_respects_display_aspect_and_console_budget() {
    for (display, s, x) in [
        (None, "1920x1080", "3840x2160"),
        (Some((3840, 2400)), "1920x1200", "3840x2400"),
        (Some((3840, 2160)), "2560x1440", "3840x2160"),
        (Some((3440, 1440)), "2560x1440", "3440x1440"),
        (Some((2880, 1800)), "1920x1200", "2560x1600"),
        (Some((1366, 768)), "1280x720", "1280x720"),
        (Some((1024, 600)), "1280x720", "1280x720"),
    ] {
        assert_eq!(default_resolution("series-s", display), s);
        assert_eq!(default_resolution("series-x", display), x);
        assert_eq!(auto_output("series-s", false, display), s);
        assert_eq!(auto_output("series-x", false, display), x);
    }
}

#[test]
fn auto_ultrawide_output_is_the_display_size() {
    for console in ["series-s", "series-x"] {
        for (w, h) in [(3840, 1600), (5120, 2160), (5120, 1440), (3440, 1440), (2560, 1080), (1920, 1080)] {
            assert_eq!(auto_output(console, true, Some((w, h))), format!("{w}x{h}"));
        }
        // The game leaves these to the standard choice as well.
        for display in [None, Some((7681, 2160)), Some((5120, 4321)), Some((639, 360)), Some((640, 359))] {
            assert_eq!(auto_output(console, true, display), default_resolution(console, display));
        }
    }
    for (display, s, x) in [
        ((3840, 1600), "2560x1440", "3440x1440"),
        ((5120, 2160), "2560x1440", "3840x2160"),
        ((2560, 1080), "1920x1080", "1920x1080"),
    ] {
        assert_eq!(auto_output("series-s", false, Some(display)), s);
        assert_eq!(auto_output("series-x", false, Some(display)), x);
    }
}

/// Known NVIDIA client/workstation microarchitectures from PCI device ID
/// (`0x10de`), checked against `pciutils/pciids` revision `7ee17872`
/// (spot-checked IDs: `1e04` RTX 2080 Ti, `21c4` GTX 1660 SUPER, `2204` RTX 3090,
/// `2484` RTX 3070, `2520` RTX 3060 Laptop, `2582` RTX 3050, `2684` RTX 4090,
/// `2882` RTX 4060, `2b85` RTX 5090, `2c02` RTX 5080, `2d04` RTX 5060 Ti,
/// `2d83` RTX 5050, `2e03` GB20B, `2f04` RTX 5070). Unrecognized IDs return
/// `None` so callers fall back to adapter-name parsing for future SKUs and
/// synthetic test fixtures. Keep in sync with `crates/larp-gpu/src/vendor.rs`
/// (enforced by unit tests in both crates).
fn nvidia_arch_from_device_id(device_id: u32) -> Option<&'static str> {
    // nvidia-pci-arch-table:start
    match device_id {
        // TU102/TU104/TU106/TU117 and TU116
        0x1e00..=0x1fff | 0x2180..=0x21ff => Some("turing"),
        // GA102 and GA103/GA104/GA106/GA107
        0x2200..=0x227f | 0x2400..=0x25ff => Some("ampere"),
        // AD102/AD103/AD104/AD106/AD107
        0x2680..=0x28ff => Some("ada"),
        // GB202/GB203, GB206/GB207/GB20B, and GB205
        0x2b80..=0x2c7f | 0x2d00..=0x2e7f | 0x2f00..=0x2f7f => Some("blackwell"),
        _ => None,
    }
    // nvidia-pci-arch-table:end
}

pub(crate) fn architecture_for(
    vendor_id: Option<u32>,
    device_id: Option<u32>,
    name: Option<&str>,
) -> String {
    if vendor_id == Some(0x10de)
        && let Some(arch) = device_id.and_then(nvidia_arch_from_device_id)
    {
        return arch.into();
    }
    adapter_family(name.unwrap_or_default()).into()
}

pub(crate) fn architecture(name: Option<&str>) -> String {
    architecture_for(None, None, name)
}

// Keep this classifier in sync with larp-gpu's overlay/advisor.rs.
fn adapter_family(adapter: &str) -> &'static str {
    let lower = adapter.trim_end_matches('\0').to_ascii_lowercase();
    // Workstation model numbers overlap multiple GeForce generations.
    if lower.contains("rtx") {
        for word in lower.split_ascii_whitespace() {
            match word {
                "blackwell" => return "blackwell",
                "ada" => return "ada",
                "quadro" => return "turing",
                _ => {}
            }
        }
    }
    if let Some((_, suffix)) = lower.split_once("rx") {
        let model = suffix.trim_start().as_bytes();
        if model.iter().take_while(|b| b.is_ascii_digit()).count() == 4 {
            return match model[0] {
                b'6' => "rdna2",
                b'7' => "rdna3",
                b'9' => "rdna4",
                _ => "unknown",
            };
        }
    }
    let name = lower.replace(' ', "");
    for (model, arch) in [
        ("titanrtx", "turing"),
        ("rtxa", "ampere"),
        ("rtx2050", "ampere"),
        ("rtx20", "turing"),
        ("gtx16", "turing"),
        ("rtx30", "ampere"),
        ("rtx40", "ada"),
        ("rtx50", "blackwell"),
        ("intel(r)arc", "arc"),
        ("intelarc", "arc"),
    ] {
        if name.contains(model) {
            return arch;
        }
    }
    "unknown"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hardware_json_round_trips_with_and_without_driver_version() {
        let mut json = serde_json::json!({
            "gpu": "RTX 3070", "arch": "ampere", "vendorId": 0x10de,
            "vramBytes": 8589934592u64, "logicalCores": 8, "os": "Windows",
            "driver": "572.42",
        });
        let old: Hardware = serde_json::from_value(json.clone()).unwrap();
        assert!(old.driver_version.is_none());
        assert_eq!(serde_json::to_value(old).unwrap(), json);

        json["driverVersion"] = "32.0.15.7242 (NVIDIA 572.42)".into();
        json["additionalAdapters"] = serde_json::json!([
            {"gpu": "Intel Arc", "vramBytes": 0, "driverVersion": "32.0.101.6559"},
            {"gpu": "Other", "vramBytes": 1024},
        ]);
        let current: Hardware = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(serde_json::to_value(current).unwrap(), json);
    }

    #[test]
    fn adapter_names_identify_only_known_families() {
        for (name, arch) in [
            ("GeForce RTX 2080 Ti", "turing"),
            ("card0 NVIDIA GeForce RTX 3070 Laptop GPU", "ampere"),
            ("rtx4060ti", "ada"),
            ("NVIDIA GeForce RTX 5090 D", "blackwell"),
            ("AMD Radeon RX 6700 XT", "rdna2"),
            ("Radeon RX 7900XTX", "rdna3"),
            ("RX 9070 XT", "rdna4"),
            ("Intel(R) Arc(TM) A770 Graphics", "arc"),
            ("Intel Arc B580", "arc"),
            ("Intel UHD Graphics", "unknown"),
            ("GeForce GTX 1660 SUPER", "turing"),
            ("NVIDIA TITAN RTX", "turing"),
            ("Quadro RTX 5000", "turing"),
            ("RTX 2050", "ampere"),
            ("RTX A4000", "ampere"),
            ("RTX A5000", "ampere"),
            ("RTX A6000", "ampere"),
            ("RTX 2000 Ada", "ada"),
            ("NVIDIA RTX 5000 Ada Generation", "ada"),
            (
                "NVIDIA RTX PRO 6000 Blackwell Workstation Edition",
                "blackwell",
            ),
            ("AMD Radeon RX 640", "unknown"),
            ("Radeon RX 640 4GB", "unknown"),
            ("Radeon RX 790", "unknown"),
            ("Radeon RX7900XTX", "rdna3"),
            ("AMD Radeon RX 67000", "unknown"),
            ("AMD Radeon RX 580", "unknown"),
            ("Microsoft Basic Display Adapter", "unknown"),
        ] {
            assert_eq!(architecture(Some(name)), arch, "{name}");
        }
        assert_eq!(architecture(None), "unknown");
    }

    #[test]
    fn nvidia_pci_device_id_takes_precedence_over_renamed_adapter_strings() {
        for (vendor, device, name, expected) in [
            // #4324: RTX 3060 Laptop (10DE:2520) renamed to an RTX 5060 Laptop string
            (Some(0x10de), Some(0x2520), Some("NVIDIA GeForce RTX 5060 Laptop GPU"), "ampere"),
            // Boundary pairs pinning every block's exact lower/upper bounds and outside neighbors
            (Some(0x10de), Some(0x1dff), Some("NVIDIA GeForce RTX 5080"), "blackwell"),
            (Some(0x10de), Some(0x1e00), Some("NVIDIA GeForce RTX 5090"), "turing"),
            (Some(0x10de), Some(0x1fff), Some("NVIDIA GeForce RTX 5090"), "turing"),
            (Some(0x10de), Some(0x2000), Some("NVIDIA GeForce RTX 5080"), "blackwell"),
            (Some(0x10de), Some(0x217f), Some("NVIDIA GeForce RTX 5080"), "blackwell"),
            (Some(0x10de), Some(0x2180), Some("NVIDIA GeForce RTX 5060"), "turing"),
            (Some(0x10de), Some(0x21ff), Some("NVIDIA GeForce RTX 5060"), "turing"),
            (Some(0x10de), Some(0x2200), Some("NVIDIA GeForce RTX 5090"), "ampere"),
            (Some(0x10de), Some(0x227f), Some("NVIDIA GeForce RTX 5090"), "ampere"),
            (Some(0x10de), Some(0x2280), Some("NVIDIA GeForce RTX 5080"), "blackwell"),
            (Some(0x10de), Some(0x23ff), Some("NVIDIA GeForce RTX 5080"), "blackwell"),
            (Some(0x10de), Some(0x2400), Some("NVIDIA GeForce RTX 5070"), "ampere"),
            (Some(0x10de), Some(0x25ff), Some("NVIDIA GeForce RTX 5070"), "ampere"),
            (Some(0x10de), Some(0x2600), Some("NVIDIA GeForce RTX 5080"), "blackwell"),
            (Some(0x10de), Some(0x267f), Some("NVIDIA GeForce RTX 5080"), "blackwell"),
            (Some(0x10de), Some(0x2680), Some("NVIDIA GeForce RTX 5090"), "ada"),
            (Some(0x10de), Some(0x28ff), Some("NVIDIA GeForce RTX 5090"), "ada"),
            (Some(0x10de), Some(0x2900), Some("NVIDIA GeForce RTX 5080"), "blackwell"),
            (Some(0x10de), Some(0x2b7f), Some("Custom GPU"), "unknown"),
            (Some(0x10de), Some(0x2b80), Some("Custom GPU"), "blackwell"),
            (Some(0x10de), Some(0x2c7f), Some("Custom GPU"), "blackwell"),
            (Some(0x10de), Some(0x2c80), Some("Custom GPU"), "unknown"),
            (Some(0x10de), Some(0x2cff), Some("Custom GPU"), "unknown"),
            (Some(0x10de), Some(0x2d00), Some("Custom GPU"), "blackwell"),
            (Some(0x10de), Some(0x2e7f), Some("Custom GPU"), "blackwell"),
            (Some(0x10de), Some(0x2e80), Some("Custom GPU"), "unknown"),
            (Some(0x10de), Some(0x2eff), Some("Custom GPU"), "unknown"),
            (Some(0x10de), Some(0x2f00), Some("Custom GPU"), "blackwell"),
            (Some(0x10de), Some(0x2f7f), Some("Custom GPU"), "blackwell"),
            (Some(0x10de), Some(0x2f80), Some("Custom GPU"), "unknown"),
            // Unrecognized or absent IDs fall back to adapter-name parsing.
            (Some(0x10de), Some(0x0000), Some("NVIDIA GeForce RTX 5080"), "blackwell"),
            (Some(0x10de), Some(0x2330), Some("NVIDIA GeForce RTX 5080"), "blackwell"),
            (Some(0x10de), None, Some("NVIDIA GeForce RTX 3070"), "ampere"),
            // Non-NVIDIA vendors ignore NVIDIA PCI ID ranges.
            (Some(0x1002), Some(0x2520), Some("AMD Radeon RX 7900 XTX"), "rdna3"),
            (Some(0x1002), Some(0x73bf), Some("card1 PCI 1002:73BF"), "unknown"),
        ] {
            assert_eq!(
                architecture_for(vendor, device, name),
                expected,
                "{vendor:?}:{device:?} {name:?}"
            );
        }
    }

    #[test]
    fn nvidia_pci_arch_table_matches_runtime_vendor() {
        use std::{fs, path::Path};
        let extract = |source: &str| -> Vec<String> {
            let start = source.find("// nvidia-pci-arch-table:start").expect("start marker");
            let end = source.find("// nvidia-pci-arch-table:end").expect("end marker");
            source[start..end].lines().map(|l| l.trim().to_owned()).collect()
        };
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let launcher_src = fs::read_to_string(root.join("src/hardware.rs")).unwrap();
        let vendor_src =
            fs::read_to_string(root.join("../../crates/larp-gpu/src/vendor.rs")).unwrap();
        assert_eq!(extract(&launcher_src), extract(&vendor_src));
    }

    #[test]
    fn neural_rendering_receives_the_adapter_name_and_pci_vendor_even_without_a_driver_version() {
        for (name, vendor) in [
            (Some("NVIDIA GeForce RTX 2060"), Some(0x10de)),
            (Some("NVIDIA GeForce RTX 3070 Laptop GPU"), Some(0x10de)),
            (Some("NVIDIA GeForce RTX 4090 D"), Some(0x10de)),
            (Some("NVIDIA GeForce RTX 5070 Ti"), Some(0x10de)),
            (Some("NVIDIA GeForce GTX 1660"), Some(0x10de)),
            (Some("AMD Radeon RX 7900 XTX"), Some(0x1002)),
            (None, None),
        ] {
            let hardware = Hardware {
                arch: architecture(name),
                gpu: name.map(str::to_owned),
                vendor_id: vendor,
                device_id: None,
                vram_bytes: None,
                display_width: None,
                display_height: None,
                logical_cores: 8,
                os: "Windows".into(),
                driver: None,
                driver_version: None,
                additional_adapters: vec![],
            };
            let json = serde_json::to_value(hardware).unwrap();
            assert_eq!(json["gpu"].as_str(), name);
            assert_eq!(json["arch"], architecture(name));
            assert_eq!(json["vendorId"].as_u64(), vendor.map(u64::from));
        }
    }
}
