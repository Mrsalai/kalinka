//! Read-only fallback for native Linux. List every DRM card because its index
//! cannot tell us which one Wine selected. Kernel versions are not Mesa versions.
use crate::hardware::Hardware;
use std::{fs, path::Path};

const PCI_IDS_PATHS: &[&str] = &[
    "usr/share/hwdata/pci.ids",
    "usr/share/misc/pci.ids",
    "usr/share/pci.ids",
];

struct Scan {
    count: usize,
    has_nvidia: bool,
}

fn load_pci_ids(root: &Path) -> Option<String> {
    PCI_IDS_PATHS
        .iter()
        .find_map(|rel| fs::read(root.join(rel)).ok())
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

fn lookup_pci_name<'a>(table: &'a str, vendor: &str, device: &str) -> Option<&'a str> {
    let mut in_vendor = false;
    for line in table.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with("C ") {
            break;
        }
        if !line.starts_with('\t') {
            if in_vendor {
                return None;
            }
            let bytes = line.as_bytes();
            if bytes.len() >= 5
                && bytes[4].is_ascii_whitespace()
                && bytes[..4].eq_ignore_ascii_case(vendor.as_bytes())
            {
                in_vendor = true;
            }
            continue;
        }
        if !in_vendor || line.starts_with("\t\t") {
            continue;
        }
        let rest = &line[1..];
        let bytes = rest.as_bytes();
        if bytes.len() >= 5
            && bytes[4].is_ascii_whitespace()
            && bytes[..4].eq_ignore_ascii_case(device.as_bytes())
        {
            let name = rest[5..].trim();
            if !name.is_empty() {
                return Some(name);
            }
        }
    }
    None
}

fn describe(hardware: &mut Hardware, root: &Path, nvidia: &str) -> Scan {
    if let Ok(os) = fs::read_to_string(root.join("etc/os-release"))
        && let Some(name) = os
            .lines()
            .find_map(|line| line.strip_prefix("PRETTY_NAME="))
    {
        hardware.os = name.trim_matches('"').to_owned();
    }
    let Ok(entries) = fs::read_dir(root.join("sys/class/drm")) else {
        return Scan {
            count: 0,
            has_nvidia: false,
        };
    };
    let mut pci_ids: Option<Option<String>> = None;
    let mut cards = Vec::new();
    let mut has_nvidia = false;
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
        let vendor_id = u32::from_str_radix(vendor, 16).ok();
        if vendor_id == Some(0x10de) {
            has_nvidia = true;
        }
        let driver = field("DRIVER=").unwrap_or("unknown");
        let version = fs::read_to_string(device.join("driver/module/version")).unwrap_or_default();
        let slot = field("PCI_SLOT_NAME=").unwrap_or_default();
        let gpu = nvidia.lines().find_map(|line| {
            let mut fields = line.split(',').map(str::trim);
            let address = fields.next()?;
            if vendor_id != Some(0x10de)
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
        let label = if let Some((label, _)) = gpu {
            format!("{name} {label}")
        } else {
            let table = pci_ids.get_or_insert_with(|| load_pci_ids(root)).as_deref();
            match table.and_then(|t| lookup_pci_name(t, vendor, id)) {
                Some(device_name) => format!("{name} {device_name}"),
                None => format!("{name} PCI {pci}"),
            }
        };
        cards.push((
            label,
            format!("{name} kernel {driver} {}", version.trim())
                .trim_end()
                .to_owned(),
            vendor_id,
            vram,
        ));
    }
    let count = cards.len();
    if let [(name, _, vendor, vram)] = cards.as_slice() {
        hardware.arch = crate::hardware::architecture(Some(name));
        hardware.vendor_id = *vendor;
        hardware.vram_bytes = *vram;
    } else if let Some((_, _, first_vendor, _)) = cards.first()
        && first_vendor.is_some()
        && cards.iter().all(|(_, _, vendor, _)| vendor == first_vendor)
    {
        hardware.vendor_id = *first_vendor;
    }
    if !cards.is_empty() {
        cards.sort();
        let (gpus, drivers): (Vec<_>, Vec<_>) =
            cards.into_iter().map(|(g, d, _, _)| (g, d)).unzip();
        hardware.gpu = Some(gpus.join(", "));
        hardware.driver = Some(drivers.join(", "));
    }
    Scan { count, has_nvidia }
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
    let empty = describe(&mut hw, root, "");
    assert_eq!(empty.count, 0);
    assert!(!empty.has_nvidia);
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
    let scan = describe(&mut hw, root, "");
    assert_eq!(scan.count, 2);
    assert!(!scan.has_nvidia);
    assert_eq!(hw.os, "Test Linux");
    assert_eq!(hw.vendor_id, Some(0x1002));
    assert_eq!(hw.vram_bytes, None);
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
    let mut scan = describe(&mut hardware, root, "");
    if scan.has_nvidia {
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
                scan = describe(&mut hardware, root, &String::from_utf8_lossy(&out.stdout));
            }
        }
    }
    if let Ok(kernel) = fs::read_to_string("/proc/sys/kernel/osrelease") {
        hardware
            .os
            .push_str(&format!(" (kernel {})", kernel.trim()));
    }
    (hardware, scan.count)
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
    let scan = describe(
        &mut h,
        t.path(),
        "00000000:01:00.0, Other, 1024\n00000000:04:00.0, Card, 4096",
    );
    assert_eq!(scan.count, 1);
    assert!(scan.has_nvidia);
    assert_eq!(h.vram_bytes, Some(4096 * 1024 * 1024));
    assert!(h.gpu.unwrap().contains("Card"));
}

#[test]
fn pci_ids_resolves_names_and_single_card_architecture() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    fs::create_dir_all(root.join("usr/share/hwdata")).unwrap();
    fs::write(
        root.join("usr/share/hwdata/pci.ids"),
        concat!(
            "# comment\n",
            "1002  Advanced Micro Devices, Inc. [AMD/ATI]\n",
            "\t13c0  Granite Ridge [Radeon 610M]\n",
            "\t7550  Navi 48 [Radeon RX 9070/9070 XT/9070 GRE]\n",
            "\t\t1458 2423  Subsystem That Should Be Ignored\n",
            "8086  Intel Corporation\n",
            "\t7550  Unrelated Device With Same Id\n",
            "C 00  Unclassified device\n",
            "\t1002  Class Subclass Entry\n",
        ),
    )
    .unwrap();

    // Single AMD card resolves human-readable name and RDNA 4 architecture.
    let card0 = root.join("sys/class/drm/card0/device");
    fs::create_dir_all(&card0).unwrap();
    fs::write(card0.join("uevent"), "DRIVER=amdgpu\nPCI_ID=1002:7550\n").unwrap();
    fs::write(card0.join("mem_info_vram_total"), "17179869184\n").unwrap();
    let mut single = Hardware {
        arch: "unknown".into(),
        gpu: None,
        vendor_id: None,
        vram_bytes: None,
        logical_cores: 16,
        os: "linux".into(),
        driver: None,
    };
    let scan = describe(&mut single, root, "");
    assert_eq!(scan.count, 1);
    assert!(!scan.has_nvidia);
    assert_eq!(
        single.gpu.as_deref(),
        Some("card0 Navi 48 [Radeon RX 9070/9070 XT/9070 GRE]")
    );
    assert_eq!(single.arch, "rdna4");
    assert_eq!(single.vendor_id, Some(0x1002));
    assert_eq!(single.vram_bytes, Some(17_179_869_184));

    // Dual same-vendor AMD setup (#3637): names both cards, preserves shared vendor,
    // and keeps VRAM/arch unset because Wine's card choice is unknown.
    let card1 = root.join("sys/class/drm/card1/device");
    fs::create_dir_all(&card1).unwrap();
    fs::write(card1.join("uevent"), "DRIVER=amdgpu\nPCI_ID=1002:13C0\n").unwrap();
    fs::write(card1.join("mem_info_vram_total"), "536870912\n").unwrap();
    let mut dual = Hardware {
        arch: "unknown".into(),
        gpu: None,
        vendor_id: None,
        vram_bytes: None,
        logical_cores: 32,
        os: "linux".into(),
        driver: None,
    };
    let scan = describe(&mut dual, root, "");
    assert_eq!(scan.count, 2);
    assert!(!scan.has_nvidia);
    assert_eq!(
        dual.gpu.as_deref(),
        Some("card0 Navi 48 [Radeon RX 9070/9070 XT/9070 GRE], card1 Granite Ridge [Radeon 610M]")
    );
    assert_eq!(dual.vendor_id, Some(0x1002));
    assert_eq!(dual.arch, "unknown");
    assert_eq!(dual.vram_bytes, None);
}

#[test]
fn multi_gpu_hybrid_reports_nvidia_presence_and_prefers_nvidia_smi_name() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    fs::create_dir_all(root.join("usr/share/misc")).unwrap();
    fs::write(
        root.join("usr/share/misc/pci.ids"),
        concat!(
            "1002  Advanced Micro Devices, Inc. [AMD/ATI]\n",
            "\t13c0  Granite Ridge [Radeon 610M]\n",
            "10de  NVIDIA Corporation\n",
            "\t28e0  AD107M [GeForce RTX 4060 Max-Q / Mobile]\n",
        ),
    )
    .unwrap();
    let igpu = root.join("sys/class/drm/card0/device");
    let dgpu = root.join("sys/class/drm/card1/device");
    fs::create_dir_all(&igpu).unwrap();
    fs::create_dir_all(&dgpu).unwrap();
    fs::write(igpu.join("uevent"), "DRIVER=amdgpu\nPCI_ID=1002:13C0\n").unwrap();
    fs::write(
        dgpu.join("uevent"),
        "DRIVER=nvidia\nPCI_ID=10de:28e0\nPCI_SLOT_NAME=0000:01:00.0\n",
    )
    .unwrap();

    let mut first = Hardware {
        arch: "unknown".into(),
        gpu: None,
        vendor_id: None,
        vram_bytes: None,
        logical_cores: 16,
        os: "linux".into(),
        driver: None,
    };
    let scan = describe(&mut first, root, "");
    assert_eq!(scan.count, 2);
    assert!(scan.has_nvidia);
    assert_eq!(first.vendor_id, None);
    assert_eq!(
        first.gpu.as_deref(),
        Some("card0 Granite Ridge [Radeon 610M], card1 AD107M [GeForce RTX 4060 Max-Q / Mobile]")
    );

    let second_scan = describe(
        &mut first,
        root,
        "00000000:01:00.0, NVIDIA GeForce RTX 4060 Laptop GPU, 8192",
    );
    assert_eq!(second_scan.count, 2);
    assert!(second_scan.has_nvidia);
    assert_eq!(first.vendor_id, None);
    assert_eq!(
        first.gpu.as_deref(),
        Some("card0 Granite Ridge [Radeon 610M], card1 NVIDIA GeForce RTX 4060 Laptop GPU")
    );
}

#[test]
fn pci_ids_lookup_stops_at_next_vendor_and_handles_invalid_utf8() {
    let raw =
        b"1002  AMD\n\t7550  Navi 48\n\xff\xfe\xfd\xfc  Bad\n8086  Intel\n\t56a0  DG2 [Arc A770]\n";
    let text = String::from_utf8_lossy(raw);
    assert_eq!(lookup_pci_name(&text, "1002", "7550"), Some("Navi 48"));
    assert_eq!(lookup_pci_name(&text, "1002", "56a0"), None);
    assert_eq!(
        lookup_pci_name(&text, "8086", "56A0"),
        Some("DG2 [Arc A770]")
    );
}
