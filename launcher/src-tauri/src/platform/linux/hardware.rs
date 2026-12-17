//! Read-only fallback for native Linux. A DRM index cannot tell us which card
//! Wine selected, so a card is reported as the GPU only when its dedicated memory
//! singles it out; otherwise every card is listed. Kernel versions are not Mesa
//! versions.
use crate::hardware::{AdditionalAdapter, Hardware, architecture};
use std::{fs, path::Path};

struct Card {
    label: String,
    driver: String,
    vendor: Option<u32>,
    vram: Option<usize>,
}

/// The card to report as the GPU; any others become additional adapters.
/// vkd3d-proton and DXVK prefer a discrete GPU, and an APU's
/// `mem_info_vram_total` is only its BIOS carve-out, so with several cards the
/// one with the most dedicated memory wins. Intel cards, and NVIDIA cards that
/// nvidia-smi did not describe, have no figure, and a discrete card without one
/// must not lose to an iGPU, so every card needs one and the largest must be unique.
fn primary(cards: &[Card]) -> Option<usize> {
    if let [_] = cards {
        return Some(0);
    }
    let sizes = cards
        .iter()
        .map(|card| card.vram)
        .collect::<Option<Vec<_>>>()?;
    let largest = *sizes.iter().max()?;
    let mut top = sizes
        .iter()
        .enumerate()
        .filter(|(_, size)| **size == largest);
    match (top.next(), top.next()) {
        (Some((index, _)), None) => Some(index),
        _ => None,
    }
}

fn describe(hardware: &mut Hardware, root: &Path, nvidia: &str) -> usize {
    if let Ok(os) = fs::read_to_string(root.join("etc/os-release"))
        && let Some(name) = os
            .lines()
            .find_map(|line| line.strip_prefix("PRETTY_NAME="))
    {
        hardware.os = name.trim_matches('"').to_owned();
    }
    let Ok(entries) = fs::read_dir(root.join("sys/class/drm")) else {
        return 0;
    };
    let mut cards = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name
            .strip_prefix("card")
            .is_some_and(|s| s.parse::<u32>().is_ok())
        {
            continue;
        }
        let device = entry.path().join("device");
        let Ok(info) = fs::read_to_string(device.join("uevent")) else {
            continue;
        };
        let field = |key: &str| info.lines().find_map(|line| line.strip_prefix(key));
        let Some(pci) = field("PCI_ID=") else {
            continue;
        };
        let Some((vendor, id)) = pci.split_once(':') else {
            continue;
        };
        if ![vendor, id]
            .iter()
            .all(|v| v.len() == 4 && v.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            continue;
        }
        let driver = field("DRIVER=").unwrap_or("unknown");
        let version = fs::read_to_string(device.join("driver/module/version")).unwrap_or_default();
        let slot = field("PCI_SLOT_NAME=").unwrap_or_default();
        let gpu = nvidia.lines().find_map(|line| {
            let mut fields = line.split(',').map(str::trim);
            let address = fields.next()?;
            if vendor != "10DE"
                || slot.is_empty()
                || !address
                    .trim_start_matches('0')
                    .eq_ignore_ascii_case(slot.trim_start_matches('0'))
            {
                return None;
            }
            Some((
                fields.next()?,
                fields
                    .next()?
                    .parse::<usize>()
                    .ok()?
                    .checked_mul(1024 * 1024)?,
            ))
        });
        let vram = gpu
            .map(|(_, v)| v)
            .or_else(|| {
                fs::read_to_string(device.join("mem_info_vram_total"))
                    .ok()?
                    .trim()
                    .parse()
                    .ok()
            })
            .filter(|v| *v > 0);
        // amdgpu names the board only where it has a FRU EEPROM, mostly workstation cards.
        let product = fs::read_to_string(device.join("product_name")).unwrap_or_default();
        let product = product.trim();
        let label = match gpu {
            Some((label, _)) => format!("{name} {label}"),
            None if !product.is_empty() && !product.contains(char::is_control) => {
                format!("{name} {product}")
            }
            None => format!("{name} PCI {pci}"),
        };
        cards.push(Card {
            label,
            driver: format!("{name} kernel {driver} {}", version.trim())
                .trim_end()
                .to_owned(),
            vendor: u32::from_str_radix(vendor, 16).ok(),
            vram,
        });
    }
    let count = cards.len();
    cards.sort_by(|a, b| a.label.cmp(&b.label));
    if let Some(index) = primary(&cards) {
        let card = cards.remove(index);
        hardware.arch = architecture(Some(&card.label));
        hardware.vendor_id = card.vendor;
        hardware.vram_bytes = card.vram;
        hardware.gpu = Some(card.label);
        hardware.driver = Some(card.driver);
        hardware.additional_adapters = cards
            .into_iter()
            .map(|card| AdditionalAdapter {
                gpu: card.label,
                vram_bytes: card.vram.unwrap_or_default(),
                driver_version: Some(card.driver),
            })
            .collect();
    } else if !cards.is_empty() {
        let (gpus, drivers): (Vec<_>, Vec<_>) = cards
            .into_iter()
            .map(|card| (card.label, card.driver))
            .unzip();
        hardware.gpu = Some(gpus.join(", "));
        hardware.driver = Some(drivers.join(", "));
    }
    count
}

#[test]
fn linux_facts_skip_connectors_and_exclude_unrelated_device_fields() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let mut hw = Hardware {
        arch: "unknown".into(),
        gpu: None,
        vendor_id: None,
        vram_bytes: None,
        logical_cores: 4,
        os: "linux".into(),
        driver: None,
        driver_version: None,
        additional_adapters: vec![],
    };
    describe(&mut hw, root, "");
    assert!(hw.gpu.is_none());
    fs::create_dir(root.join("etc")).unwrap();
    fs::write(root.join("etc/os-release"), "PRETTY_NAME=\"Test Linux\"\n").unwrap();
    for name in ["card0", "card1", "card0-HDMI-A-1"] {
        let device = root.join("sys/class/drm").join(name).join("device");
        fs::create_dir_all(device.join("driver/module")).unwrap();
        fs::write(
            device.join("uevent"),
            "DRIVER=test\nPCI_ID=1002:1234\nSERIAL=private\n",
        )
        .unwrap();
        fs::write(device.join("driver/module/version"), "1.2.3\n").unwrap();
    }
    describe(&mut hw, root, "");
    assert_eq!(hw.os, "Test Linux");
    assert_eq!(hw.gpu.unwrap(), "card0 PCI 1002:1234, card1 PCI 1002:1234");
    assert_eq!(
        hw.driver.unwrap(),
        "card0 kernel test 1.2.3, card1 kernel test 1.2.3"
    );
}

#[cfg(target_os = "linux")]
fn probe() -> (Hardware, usize) {
    let mut hardware = Hardware {
        arch: "unknown".into(),
        driver: None,
        driver_version: None,
        additional_adapters: vec![],
        gpu: None,
        vendor_id: None,
        vram_bytes: None,
        logical_cores: std::thread::available_parallelism().map_or(1, usize::from),
        os: std::env::consts::OS.to_owned(),
    };
    let root = Path::new("/");
    let mut count = describe(&mut hardware, root, "");
    if hardware.vendor_id == Some(0x10de) {
        let mut cmd = std::process::Command::new("/usr/bin/nvidia-smi");
        cmd.args([
            "--query-gpu=pci.bus_id,name,memory.total",
            "--format=csv,noheader,nounits",
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
        if let Ok(mut child) = cmd.spawn() {
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(750);
            while matches!(child.try_wait(), Ok(None)) && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
            if !matches!(child.try_wait(), Ok(Some(_))) {
                let _ = child.kill();
            }
            if let Ok(out) = child.wait_with_output()
                && out.status.success()
            {
                count = describe(&mut hardware, root, &String::from_utf8_lossy(&out.stdout));
            }
        }
    }
    if let Ok(kernel) = fs::read_to_string("/proc/sys/kernel/osrelease") {
        hardware
            .os
            .push_str(&format!(" (kernel {})", kernel.trim()));
    }
    (hardware, count)
}

#[cfg(target_os = "linux")]
pub(super) fn cached() -> &'static (Hardware, usize) {
    static CACHE: std::sync::OnceLock<(Hardware, usize)> = std::sync::OnceLock::new();
    CACHE.get_or_init(probe)
}
#[cfg(target_os = "linux")]
pub fn detect() -> Hardware {
    cached().0.clone()
}

#[test]
fn vram_is_correlated_by_pci_address() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path().join("sys/class/drm/card1/device");
    fs::create_dir_all(&d).unwrap();
    fs::write(
        d.join("uevent"),
        "PCI_ID=10DE:1234\nPCI_SLOT_NAME=0000:04:00.0\n",
    )
    .unwrap();
    let mut h = Hardware {
        arch: "unknown".into(),
        gpu: None,
        vendor_id: None,
        vram_bytes: None,
        logical_cores: 1,
        os: String::new(),
        driver: None,
        driver_version: None,
        additional_adapters: vec![],
    };
    assert_eq!(
        describe(
            &mut h,
            t.path(),
            "00000000:01:00.0, Other, 1024\n00000000:04:00.0, Card, 4096"
        ),
        1
    );
    assert_eq!(h.vram_bytes, Some(4096 * 1024 * 1024));
    assert!(h.gpu.unwrap().contains("Card"));
}

#[cfg(test)]
fn blank() -> Hardware {
    Hardware {
        arch: "unknown".into(),
        gpu: None,
        vendor_id: None,
        vram_bytes: None,
        logical_cores: 1,
        os: String::new(),
        driver: None,
        driver_version: None,
        additional_adapters: vec![],
    }
}

/// Writes `sys/class/drm/<card>/device` with a uevent and an optional memory figure.
#[cfg(test)]
fn fake_card(root: &Path, card: &str, uevent: &str, vram: Option<&str>) -> std::path::PathBuf {
    let device = root.join("sys/class/drm").join(card).join("device");
    fs::create_dir_all(&device).unwrap();
    fs::write(device.join("uevent"), uevent).unwrap();
    if let Some(vram) = vram {
        fs::write(device.join("mem_info_vram_total"), vram).unwrap();
    }
    device
}

#[test]
fn hybrid_amdgpu_reports_the_card_with_the_most_vram() {
    // #3637: the Ryzen 9000 iGPU is card0 and the RX 9070 XT is card1.
    let t = tempfile::tempdir().unwrap();
    fake_card(
        t.path(),
        "card0",
        "DRIVER=amdgpu\nPCI_ID=1002:13C0\nPCI_SLOT_NAME=0000:7c:00.0\n",
        Some("536870912\n"),
    );
    let dgpu = fake_card(
        t.path(),
        "card1",
        "DRIVER=amdgpu\nPCI_ID=1002:7550\nPCI_SLOT_NAME=0000:03:00.0\n",
        Some("17179869184\n"),
    );
    // Consumer boards have no FRU name; older kernels still create the file empty.
    fs::write(dgpu.join("product_name"), "\n").unwrap();
    for other in ["card1-DP-1", "renderD128"] {
        fs::create_dir_all(t.path().join("sys/class/drm").join(other)).unwrap();
    }
    let mut h = blank();
    assert_eq!(describe(&mut h, t.path(), ""), 2);
    assert_eq!(h.gpu.as_deref(), Some("card1 PCI 1002:7550"));
    assert_eq!(h.driver.as_deref(), Some("card1 kernel amdgpu"));
    assert_eq!((h.vendor_id, h.vram_bytes), (Some(0x1002), Some(16 << 30)));
    let [igpu] = h.additional_adapters.as_slice() else {
        panic!("expected the iGPU as the only additional adapter");
    };
    assert_eq!(igpu.gpu, "card0 PCI 1002:13C0");
    assert_eq!(igpu.vram_bytes, 512 << 20);
    assert_eq!(igpu.driver_version.as_deref(), Some("card0 kernel amdgpu"));
}

#[test]
fn single_amdgpu_card_reports_its_vram_and_board_name() {
    let t = tempfile::tempdir().unwrap();
    let device = fake_card(
        t.path(),
        "card1",
        "DRIVER=amdgpu\nPCI_ID=1002:7448\n",
        Some("51539607552\n"),
    );
    fs::write(device.join("product_name"), "AMD Radeon PRO W7900\n").unwrap();
    let mut h = blank();
    assert_eq!(describe(&mut h, t.path(), ""), 1);
    assert_eq!(h.gpu.as_deref(), Some("card1 AMD Radeon PRO W7900"));
    assert_eq!((h.vendor_id, h.vram_bytes), (Some(0x1002), Some(48 << 30)));
    assert!(h.additional_adapters.is_empty());
}

#[test]
fn several_cards_without_a_clear_memory_lead_are_all_listed() {
    // The NVIDIA driver publishes no mem_info_vram_total, so the iGPU must not win.
    let t = tempfile::tempdir().unwrap();
    fake_card(
        t.path(),
        "card0",
        "DRIVER=amdgpu\nPCI_ID=1002:13C0\n",
        Some("536870912\n"),
    );
    fake_card(t.path(), "card1", "DRIVER=nvidia\nPCI_ID=10DE:2C02\n", None);
    // A card without a uevent is skipped.
    fs::create_dir_all(t.path().join("sys/class/drm/card2/device")).unwrap();
    let mut h = blank();
    assert_eq!(describe(&mut h, t.path(), ""), 2);
    assert_eq!(
        h.gpu.as_deref(),
        Some("card0 PCI 1002:13C0, card1 PCI 10DE:2C02")
    );
    assert_eq!(
        h.driver.as_deref(),
        Some("card0 kernel amdgpu, card1 kernel nvidia")
    );
    assert_eq!((h.vendor_id, h.vram_bytes), (None, None));
    assert_eq!(h.arch, "unknown");
    assert!(h.additional_adapters.is_empty());

    // An unreadable or zero figure counts as missing, and equal figures tie.
    for (igpu, dgpu) in [
        ("n/a\n", "17179869184\n"),
        ("0\n", "17179869184\n"),
        ("8589934592\n", "8589934592\n"),
    ] {
        fake_card(
            t.path(),
            "card0",
            "DRIVER=amdgpu\nPCI_ID=1002:13C0\n",
            Some(igpu),
        );
        fake_card(
            t.path(),
            "card1",
            "DRIVER=amdgpu\nPCI_ID=1002:7550\n",
            Some(dgpu),
        );
        let mut h = blank();
        assert_eq!(describe(&mut h, t.path(), ""), 2);
        assert_eq!(
            h.gpu.as_deref(),
            Some("card0 PCI 1002:13C0, card1 PCI 1002:7550"),
            "{igpu:?} {dgpu:?}"
        );
        assert_eq!(h.vram_bytes, None);
    }
}
