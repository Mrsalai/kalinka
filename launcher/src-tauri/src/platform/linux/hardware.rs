//! Read-only fallback for native Linux. A DRM card index cannot tell us which
//! adapter Wine selected, so a card is reported as the GPU only when it can be
//! singled out (the discrete card, or the only candidate with the most
//! dedicated memory); otherwise every card is listed. Integrated cards are
//! recognised the way fastfetch does: AMD APUs expose a northbridge voltage
//! (`hwmon/*/in1_input`), Intel integrated graphics sits at PCI 00:02.0, and
//! NVIDIA DRM cards are discrete. Kernel versions are not Mesa versions.
use crate::hardware::{AdditionalAdapter, Hardware};
use std::{fs, path::Path};

#[cfg(target_os = "linux")]
use super::bus;
// Windows includes this file directly for the DRM fixture tests.
#[cfg(all(windows, test))]
#[path = "bus.rs"]
mod bus;

#[derive(Default)]
pub(super) struct Inventory {
    pub(super) count: usize,
    has_nvidia: bool,
    buses: Vec<bus::Adapter>,
}

impl Inventory {
    pub(super) fn bus_check(&self) -> Option<crate::pcsetup::Check> {
        bus::check(&self.buses)
    }
}

// Generic amdgpu PCI IDs can cover several products. Match the PCI revision
// against the host's libdrm table when sysfs has no marketing name.
fn amd_model(root: &Path, device: &Path, id: &str) -> Option<String> {
    if let Ok(name) = fs::read_to_string(device.join("product_name"))
        && name.contains("RX")
    {
        return Some(name.trim().to_owned());
    }
    let hex = |s: &str| u16::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok();
    let revision = hex(&fs::read_to_string(device.join("revision")).ok()?)?;
    let ids = fs::read_to_string(root.join("usr/share/libdrm/amdgpu.ids")).ok()?;
    ids.lines().find_map(|line| {
        let mut fields = line.splitn(3, ',').map(str::trim);
        if fields.next()?.eq_ignore_ascii_case(id) && hex(fields.next()?)? == revision {
            return Some(fields.next()?.to_owned());
        }
        None
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Discrete,
    Integrated,
    Unknown,
}

struct Card {
    label: String,
    driver: String,
    vendor: Option<u32>,
    vram: Option<usize>,
    kind: Kind,
    pci: String,
    slot: String,
}

fn card_kind(device: &Path, vendor: Option<u32>, slot: &str) -> Kind {
    match vendor {
        Some(0x10de) => Kind::Discrete,
        Some(0x1002) => {
            // An APU exposes the northbridge voltage node (`in1_input`). A
            // card whose hwmon exists without it is only a *likely* discrete
            // card: some APU firmwares/kernels omit the node, so calling it
            // Discrete would let an APU win the memory-leader fallback on a
            // hybrid box. Leave it Unknown unless hwmon has a discrete-only
            // signal (a fan or power cap node); an Unknown card is still
            // picked when it is the only non-integrated candidate.
            let Ok(entries) = fs::read_dir(device.join("hwmon")) else {
                return Kind::Unknown;
            };
            let mut discrete = false;
            for entry in entries.flatten() {
                let hwmon = entry.path();
                if hwmon.join("in1_input").is_file() {
                    return Kind::Integrated;
                }
                if ["fan1_input", "power1_cap", "pwm1"].iter().any(|f| hwmon.join(f).is_file()) {
                    discrete = true;
                }
            }
            if discrete { Kind::Discrete } else { Kind::Unknown }
        }
        Some(0x8086) if !slot.is_empty() => {
            if slot.eq_ignore_ascii_case("0000:00:02.0") {
                Kind::Integrated
            } else {
                Kind::Discrete
            }
        }
        _ => Kind::Unknown,
    }
}

/// Index of the card a single-adapter report should stand for, or `None` when
/// listing every card is the honest answer.
fn primary(cards: &[Card]) -> Option<usize> {
    if cards.len() == 1 {
        return Some(0);
    }
    let discrete: Vec<usize> = (0..cards.len())
        .filter(|&i| cards[i].kind == Kind::Discrete)
        .collect();
    if let [only] = discrete[..] {
        // The discrete card wins even when an integrated GPU's BIOS carve-out
        // reports more memory.
        return Some(only);
    }
    let candidates: Vec<usize> = if discrete.is_empty() {
        let non_integrated: Vec<usize> = (0..cards.len())
            .filter(|&i| cards[i].kind != Kind::Integrated)
            .collect();
        match non_integrated[..] {
            [only] => return Some(only),
            _ => return None,
        }
    } else {
        discrete
    };
    // Several candidates: only a unique memory leader is unambiguous. A card
    // that reports no memory (Intel Arc, or NVIDIA without nvidia-smi) must not
    // lose to a larger carve-out, so require every candidate to report one.
    let vrams: Vec<usize> = candidates
        .iter()
        .map(|&i| cards[i].vram)
        .collect::<Option<_>>()?;
    let (index, &max) = vrams.iter().enumerate().max_by_key(|&(_, v)| *v)?;
    (vrams.iter().filter(|&&v| v == max).count() == 1).then_some(candidates[index])
}

/// What the launcher picked when several cards are present, in the forms the
/// Mesa environment uses to steer a process to it.
pub(super) struct Selector {
    /// The PCI slot, `0000:03:00.0`, for `DRI_PRIME=pci-…`.
    pub(super) slot: String,
    /// `vendor:device` in lower case, for `MESA_VK_DEVICE_SELECT`.
    pub(super) vendor_device: String,
}

#[cfg(test)]
fn describe(hardware: &mut Hardware, root: &Path, nvidia: &str) -> Inventory {
    describe_cards(hardware, root, nvidia).0
}

fn describe_cards(hardware: &mut Hardware, root: &Path, nvidia: &str) -> (Inventory, Option<Selector>) {
    let mut inventory = Inventory::default();
    if let Ok(os) = fs::read_to_string(root.join("etc/os-release"))
        && let Some(name) = os
            .lines()
            .find_map(|line| line.strip_prefix("PRETTY_NAME="))
    {
        hardware.os = name.trim_matches('"').to_owned();
    }
    let Ok(entries) = fs::read_dir(root.join("sys/class/drm")) else {
        return (inventory, None);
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
        let Ok(vendor) = u32::from_str_radix(vendor, 16) else {
            continue;
        };
        inventory.has_nvidia |= vendor == 0x10de;
        let driver = field("DRIVER=").unwrap_or("unknown");
        let version = fs::read_to_string(device.join("driver/module/version")).unwrap_or_default();
        let slot = field("PCI_SLOT_NAME=").unwrap_or_default();
        let gpu = nvidia.lines().find_map(|line| {
            let mut fields = line.split(',').map(str::trim);
            let address = fields.next()?;
            if vendor != 0x10de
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
        let amd = if vendor == 0x1002 {
            amd_model(root, &device, id)
        } else {
            None
        };
        let model = gpu.map(|(name, _)| name).or(amd.as_deref());
        inventory
            .buses
            .extend(bus::adapter(&device, vendor, model, vram, &name));
        // Keep the additional model lookup local to Health. The shared GPU
        // label also drives architecture-dependent launch settings.
        let label = gpu.map_or_else(
            || format!("{name} PCI {pci}"),
            |(label, _)| format!("{name} {label}"),
        );
        let vendor_id = Some(vendor);
        cards.push(Card {
            kind: card_kind(&device, vendor_id, slot),
            driver: format!("{name} kernel {driver} {}", version.trim())
                .trim_end()
                .to_owned(),
            label,
            vendor: vendor_id,
            vram,
            pci: pci.to_ascii_lowercase(),
            slot: slot.to_owned(),
        });
    }
    let count = cards.len();
    inventory.count = count;
    let pick = primary(&cards);
    let mut selector = None;
    match pick {
        Some(index) => {
            let card = &cards[index];
            if count > 1 && !card.slot.is_empty() {
                selector = Some(Selector {
                    slot: card.slot.clone(),
                    vendor_device: card.pci.clone(),
                });
            }
            hardware.arch = crate::hardware::architecture(Some(&card.label));
            hardware.vendor_id = card.vendor;
            hardware.vram_bytes = card.vram;
            hardware.gpu = Some(card.label.clone());
            hardware.driver = Some(card.driver.clone());
            hardware.additional_adapters = cards
                .iter()
                .enumerate()
                .filter(|&(i, _)| i != index)
                .map(|(_, card)| AdditionalAdapter {
                    gpu: card.label.clone(),
                    vram_bytes: card.vram.unwrap_or_default(),
                    driver_version: Some(card.driver.clone()),
                })
                .collect();
        }
        None => {
            hardware.additional_adapters.clear();
            hardware.arch = "unknown".into();
            hardware.vendor_id = None;
            hardware.vram_bytes = None;
            hardware.gpu = None;
            hardware.driver = None;
            if !cards.is_empty() {
                cards.sort_by(|a, b| a.label.cmp(&b.label));
                let (gpus, drivers): (Vec<_>, Vec<_>) =
                    cards.into_iter().map(|c| (c.label, c.driver)).unzip();
                hardware.gpu = Some(gpus.join(", "));
                hardware.driver = Some(drivers.join(", "));
            }
        }
    }
    (inventory, selector)
}

fn empty_hardware() -> Hardware {
    Hardware {
        arch: "unknown".into(),
        gpu: None,
        vendor_id: None,
        vram_bytes: None,
        display_width: None,
        display_height: None,
        logical_cores: std::thread::available_parallelism().map_or(1, usize::from),
        os: std::env::consts::OS.to_owned(),
        driver: None,
        driver_version: None,
        additional_adapters: vec![],
    }
}

#[cfg(test)]
fn empty() -> Hardware {
    Hardware {
        arch: "unknown".into(),
        gpu: None,
        vendor_id: None,
        vram_bytes: None,
        logical_cores: 4,
        display_width: None,
        display_height: None,
        os: "linux".into(),
        driver: None,
        driver_version: None,
        additional_adapters: vec![],
    }
}

#[cfg(test)]
fn amdgpu(root: &Path, name: &str, id: &str, slot: &str, vram: Option<usize>, apu: bool) {
    let device = root.join("sys/class/drm").join(name).join("device");
    fs::create_dir_all(device.join("driver/module")).unwrap();
    fs::write(
        device.join("uevent"),
        format!("DRIVER=amdgpu\nPCI_ID=1002:{id}\nPCI_SLOT_NAME={slot}\n"),
    )
    .unwrap();
    fs::write(device.join("driver/module/version"), "6.12.0\n").unwrap();
    let hwmon = device.join("hwmon/hwmon0");
    fs::create_dir_all(&hwmon).unwrap();
    if apu {
        fs::write(hwmon.join("in1_input"), "2500\n").unwrap();
    }
    if let Some(bytes) = vram {
        fs::write(device.join("mem_info_vram_total"), format!("{bytes}\n")).unwrap();
    }
}

#[test]
fn linux_facts_skip_connectors_and_exclude_unrelated_device_fields() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let mut hw = empty_hardware();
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

#[test]
fn hybrid_amdgpu_prefers_the_discrete_card_even_with_a_larger_apu_carve_out() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    const GIB: usize = 1024 * 1024 * 1024;
    amdgpu(root, "card0", "13C0", "0000:7c:00.0", Some(24 * GIB), true);
    amdgpu(root, "card1", "7550", "0000:03:00.0", Some(16 * GIB), false);
    let mut hw = empty();
    assert_eq!(describe(&mut hw, root, "").count, 2);
    assert_eq!(hw.gpu.unwrap(), "card1 PCI 1002:7550");
    assert_eq!(hw.vendor_id, Some(0x1002));
    assert_eq!(hw.vram_bytes, Some(16 * GIB));
    assert_eq!(hw.additional_adapters.len(), 1);
    assert_eq!(hw.additional_adapters[0].gpu, "card0 PCI 1002:13C0");
    assert_eq!(hw.additional_adapters[0].vram_bytes, 24 * GIB);
    assert_eq!(
        hw.additional_adapters[0].driver_version.as_deref(),
        Some("card0 kernel amdgpu 6.12.0")
    );
}

#[test]
fn a_picked_card_among_several_yields_a_device_selector() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    const GIB: usize = 1024 * 1024 * 1024;
    amdgpu(root, "card0", "13C0", "0000:7c:00.0", Some(24 * GIB), true);
    amdgpu(root, "card1", "7550", "0000:03:00.0", Some(16 * GIB), false);
    let fan = root.join("sys/class/drm/card1/device/hwmon/hwmon0/fan1_input");
    fs::write(fan, "1200\n").unwrap();
    let mut hw = empty();
    let (inventory, selector) = describe_cards(&mut hw, root, "");
    assert_eq!(inventory.count, 2);
    let selector = selector.expect("a unique discrete card is steered to");
    assert_eq!(selector.slot, "0000:03:00.0");
    assert_eq!(selector.vendor_device, "1002:7550");
}

#[test]
fn hybrid_amd_without_the_apu_voltage_node_still_prefers_the_discrete_card() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    const GIB: usize = 1024 * 1024 * 1024;
    // APU whose hwmon lacks in1_input, and a dGPU whose hwmon has a fan node.
    amdgpu(root, "card0", "13C0", "0000:7c:00.0", Some(24 * GIB), false);
    amdgpu(root, "card1", "7550", "0000:03:00.0", Some(16 * GIB), false);
    let fan = root.join("sys/class/drm/card1/device/hwmon/hwmon0/fan1_input");
    fs::write(fan, "1200\n").unwrap();
    let mut hw = empty();
    assert_eq!(describe(&mut hw, root, "").count, 2);
    assert_eq!(hw.gpu.unwrap(), "card1 PCI 1002:7550");
    assert_eq!(hw.vram_bytes, Some(16 * GIB));
    assert_eq!(hw.additional_adapters.len(), 1);
    assert_eq!(hw.additional_adapters[0].gpu, "card0 PCI 1002:13C0");
}

#[test]
fn hybrid_intel_integrated_graphics_gives_way_to_a_discrete_card() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    for (name, pci, slot) in [
        ("card0", "8086:7D55", "0000:00:02.0"),
        ("card1", "8086:E20B", "0000:03:00.0"),
    ] {
        let device = root.join("sys/class/drm").join(name).join("device");
        fs::create_dir_all(&device).unwrap();
        fs::write(
            device.join("uevent"),
            format!("DRIVER=xe\nPCI_ID={pci}\nPCI_SLOT_NAME={slot}\n"),
        )
        .unwrap();
    }
    let mut hw = empty();
    describe(&mut hw, root, "");
    assert_eq!(hw.gpu.unwrap(), "card1 PCI 8086:E20B");
    assert_eq!(hw.vendor_id, Some(0x8086));
    assert_eq!(hw.additional_adapters.len(), 1);
    assert_eq!(hw.additional_adapters[0].gpu, "card0 PCI 8086:7D55");
}

#[test]
fn hybrid_nvidia_is_reported_with_and_without_nvidia_smi() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    const GIB: usize = 1024 * 1024 * 1024;
    amdgpu(root, "card0", "13C0", "0000:7c:00.0", Some(2 * GIB), true);
    let device = root.join("sys/class/drm/card1/device");
    fs::create_dir_all(device.join("driver/module")).unwrap();
    fs::write(
        device.join("uevent"),
        "DRIVER=nvidia\nPCI_ID=10DE:2C02\nPCI_SLOT_NAME=0000:01:00.0\n",
    )
    .unwrap();
    fs::write(device.join("driver/module/version"), "570.0\n").unwrap();
    let rows = "00000000:01:00.0, NVIDIA GeForce RTX 5080, 16384";

    let mut hw = empty();
    describe(&mut hw, root, rows);
    assert_eq!(hw.gpu.unwrap(), "card1 NVIDIA GeForce RTX 5080");
    assert_eq!(hw.arch, "blackwell");
    assert_eq!(hw.vendor_id, Some(0x10de));
    assert_eq!(hw.vram_bytes, Some(16 * GIB));
    assert_eq!(hw.additional_adapters.len(), 1);
    assert_eq!(hw.additional_adapters[0].gpu, "card0 PCI 1002:13C0");
    assert_eq!(hw.additional_adapters[0].vram_bytes, 2 * GIB);

    // Without nvidia-smi the NVIDIA card still wins; only its name is missing.
    let mut hw = empty();
    describe(&mut hw, root, "");
    assert_eq!(hw.gpu.unwrap(), "card1 PCI 10DE:2C02");
    assert_eq!(hw.vendor_id, Some(0x10de));
    assert_eq!(hw.vram_bytes, None);
    assert_eq!(hw.additional_adapters.len(), 1);
    assert_eq!(hw.additional_adapters[0].gpu, "card0 PCI 1002:13C0");
}

#[test]
fn several_discrete_cards_without_a_unique_memory_leader_are_all_listed() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    amdgpu(root, "card0", "7550", "0000:03:00.0", Some(16 << 30), false);
    amdgpu(root, "card1", "7550", "0000:04:00.0", Some(16 << 30), false);
    let mut hw = empty();
    describe(&mut hw, root, "");
    assert_eq!(hw.vendor_id, None);
    assert_eq!(hw.vram_bytes, None);
    assert!(hw.additional_adapters.is_empty());
    assert_eq!(hw.gpu.as_deref().unwrap().split(", ").count(), 2);
}

#[cfg(target_os = "linux")]
pub(super) struct Probe {
    pub(super) hardware: Hardware,
    pub(super) count: usize,
    pub(super) selector: Option<Selector>,
    inventory: Inventory,
}

#[cfg(target_os = "linux")]
impl Probe {
    pub(super) fn bus_check(&self) -> Option<crate::pcsetup::Check> {
        self.inventory.bus_check()
    }
}

#[cfg(target_os = "linux")]
fn probe() -> Probe {
    let mut hardware = empty_hardware();
    let root = Path::new("/");
    // With several DRM cards `vendor_id` is only filled after one is singled
    // out, so an NVIDIA card next to another vendor is only known from the
    // loaded driver.
    let mut nvidia = String::new();
    if Path::new("/proc/driver/nvidia/version").exists() {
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
                nvidia = String::from_utf8_lossy(&out.stdout).into_owned();
            }
        }
    }
    let (inventory, selector) = describe_cards(&mut hardware, root, &nvidia);
    if let Ok(kernel) = fs::read_to_string("/proc/sys/kernel/osrelease") {
        hardware
            .os
            .push_str(&format!(" (kernel {})", kernel.trim()));
    }
    let count = inventory.count;
    Probe {
        hardware,
        count,
        selector,
        inventory,
    }
}

#[cfg(target_os = "linux")]
pub(super) fn cached() -> &'static Probe {
    static CACHE: std::sync::OnceLock<Probe> = std::sync::OnceLock::new();
    CACHE.get_or_init(probe)
}
#[cfg(target_os = "linux")]
pub fn detect() -> Hardware {
    cached().hardware.clone()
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
    let mut h = empty_hardware();
    assert_eq!(
        describe(
            &mut h,
            t.path(),
            "00000000:01:00.0, Other, 1024\n00000000:04:00.0, Card, 4096"
        )
        .count,
        1
    );
    assert_eq!(h.vram_bytes, Some(4096 * 1024 * 1024));
    assert!(h.gpu.unwrap().contains("Card"));
}

#[test]
fn mixed_cards_keep_bus_reports_separate_and_guest_unselected() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    let amd = root.join("sys/class/drm/card1/device");
    let nv = root.join("sys/class/drm/card0/device");
    let drm = root.join("usr/share/libdrm");
    for d in [&amd, &nv, &drm] {
        fs::create_dir_all(d).unwrap();
    }
    fs::write(amd.join("uevent"), "PCI_ID=1002:73BF\n").unwrap();
    fs::write(amd.join("revision"), "0xc3\n").unwrap();
    fs::write(
        drm.join("amdgpu.ids"),
        "# test\n73BF, C2, Other\n73BF,\tC3,\tAMD Radeon RX 6800\n",
    )
    .unwrap();
    fs::write(amd.join("mem_info_vram_total"), "17179869184").unwrap();
    fs::write(amd.join("resource"), "0x100000000 0x10fffffff 0x14220c\n").unwrap();
    let mut single = empty_hardware();
    assert!(describe(&mut single, root, "").bus_check().is_some());
    assert_eq!(single.gpu.as_deref(), Some("card1 PCI 1002:73BF"));
    assert_eq!(single.arch, "unknown");
    fs::write(
        nv.join("uevent"),
        "PCI_ID=10DE:1234\nPCI_SLOT_NAME=0000:04:00.0\n",
    )
    .unwrap();
    fs::write(nv.join("current_link_width"), "8").unwrap();
    fs::write(nv.join("max_link_width"), "8").unwrap();
    let mut hw = empty_hardware();
    assert!(describe(&mut hw, root, "").has_nvidia);
    let inventory = describe(
        &mut hw,
        root,
        "00000000:04:00.0, NVIDIA GeForce RTX 3070, 8192",
    );
    let check = inventory.bus_check().unwrap();
    assert_eq!(inventory.count, 2);
    assert_eq!(check.status, crate::pcsetup::Status::Warn);
    assert!(
        check.detail.contains(
            "card0 NVIDIA GeForce RTX 3070: PCIe x8 (max x8), CPU-visible VRAM BAR unknown"
        )
    );
    assert!(check.detail.contains(
        "card1 AMD Radeon RX 6800: PCIe unknown (max unknown), CPU-visible VRAM BAR 256 MiB"
    ));
    assert!(check.detail.contains("Guest selection unverified"));
    assert_eq!(hw.vendor_id, Some(0x10de));
    assert_eq!(hw.vram_bytes, Some(8192 * 1024 * 1024));
    assert_eq!(hw.arch, "ampere");
}
