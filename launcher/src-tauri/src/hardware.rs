use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hardware {
    pub gpu: Option<String>,
    pub vendor_id: Option<u32>,
    pub vram_bytes: Option<usize>,
    logical_cores: usize,
    os: String,
}

#[cfg(windows)]
pub fn detect() -> Hardware {
    use windows::{
        Wdk::System::SystemServices::RtlGetVersion,
        Win32::{
            Graphics::Dxgi::{
                CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
                DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, IDXGIAdapter1, IDXGIFactory1, IDXGIFactory6,
            },
            System::SystemInformation::OSVERSIONINFOW,
        },
        core::Interface,
    };

    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // DXGI fills the adapter descriptor and ntdll fills the sized version structure.
    let adapter = unsafe {
        CreateDXGIFactory1::<IDXGIFactory1>()
            .ok()
            .and_then(|factory| {
                let preferred = factory.cast::<IDXGIFactory6>().ok();
                (0..)
                    .map_while(|index| {
                        preferred
                            .as_ref()
                            .map_or_else(
                                || factory.EnumAdapters1(index),
                                |factory| {
                                    factory.EnumAdapterByGpuPreference::<IDXGIAdapter1>(
                                        index,
                                        DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
                                    )
                                },
                            )
                            .ok()
                    })
                    .filter_map(|adapter| adapter.GetDesc1().ok())
                    .find(|desc| desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0
                        && (desc.DedicatedVideoMemory > 0 || matches!(desc.VendorId, 0x10de | 0x1002 | 0x8086)))
            })
    };
    let os = if unsafe { RtlGetVersion(&mut version) }.is_ok() {
        let name = if version.dwBuildNumber >= 22000 {
            "Windows 11"
        } else {
            "Windows"
        };
        format!(
            "{name} · {}.{}.{}",
            version.dwMajorVersion, version.dwMinorVersion, version.dwBuildNumber
        )
    } else {
        "Windows".into()
    };
    Hardware {
        gpu: adapter.as_ref().map(|desc| {
            String::from_utf16_lossy(&desc.Description)
                .trim_end_matches('\0')
                .to_owned()
        }),
        vendor_id: adapter.as_ref().map(|desc| desc.VendorId),
        vram_bytes: adapter.map(|desc| desc.DedicatedVideoMemory),
        logical_cores: std::thread::available_parallelism().map_or(1, usize::from),
        os,
    }
}

#[cfg(target_os = "linux")]
fn detect_linux_os() -> String {
    let pretty = std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|text| {
            text.lines().find_map(|line| {
                line.strip_prefix("PRETTY_NAME=")
                    .map(|v| v.trim().trim_matches('"').to_owned())
            })
        })
        .unwrap_or_else(|| "Linux".into());
    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    match kernel {
        Some(k) => format!("{pretty} · {k}"),
        None => pretty,
    }
}

#[cfg(target_os = "linux")]
fn parse_hex_u32(path: &std::path::Path) -> Option<u32> {
    let raw = std::fs::read_to_string(path).ok()?;
    u32::from_str_radix(raw.trim().trim_start_matches("0x"), 16).ok()
}

#[cfg(target_os = "linux")]
fn lspci_gpu_name(vendor: u32, device: u32) -> Option<String> {
    let out = std::process::Command::new("lspci")
        .args(["-d", &format!("{vendor:04x}:{device:04x}")])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let line = String::from_utf8_lossy(&out.stdout).lines().next()?.to_owned();
    // Format: "03:00.0 VGA compatible controller: Advanced Micro Devices, Inc. [AMD/ATI] Navi 22 [Radeon RX 6700 XT] (rev c5)"
    let desc = line.split_once(": ")?.1.trim();
    Some(desc.to_owned())
}

#[cfg(target_os = "linux")]
fn nvidia_smi_vram_bytes() -> Option<usize> {
    let out = std::process::Command::new("nvidia-smi")
        .args(["--query-gpu=memory.total", "--format=csv,noheader,nounits"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let mib: usize = String::from_utf8_lossy(&out.stdout).lines().next()?.trim().parse().ok()?;
    mib.checked_mul(1024 * 1024)
}

#[cfg(target_os = "linux")]
pub fn detect() -> Hardware {
    let mut best: Option<(u8, u32, Option<u32>, Option<usize>)> = None;
    if let Ok(entries) = std::fs::read_dir("/sys/class/drm") {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if !name_str.starts_with("card") || name_str.contains('-') {
                continue;
            }
            let dev = entry.path().join("device");
            let Some(vendor) = parse_hex_u32(&dev.join("vendor")) else {
                continue;
            };
            let device = parse_hex_u32(&dev.join("device"));
            let vram = std::fs::read_to_string(dev.join("mem_info_vram_total"))
                .ok()
                .and_then(|s| s.trim().parse::<usize>().ok())
                .or_else(|| (vendor == 0x10de).then(nvidia_smi_vram_bytes).flatten());
            // Prefer discrete NVIDIA/AMD GPUs with dedicated VRAM over integrated graphics.
            let rank = match (vendor, vram.unwrap_or(0) > 0) {
                (0x10de | 0x1002, true) => 3,
                (0x10de | 0x1002, false) => 2,
                (0x8086, _) => 1,
                _ => 0,
            };
            if best.is_none_or(|(r, _, _, v)| rank > r || (rank == r && vram > v)) {
                best = Some((rank, vendor, device, vram));
            }
        }
    }
    let (gpu, vendor_id, vram_bytes) = match best {
        Some((_, vendor, device, vram)) => (
            device.and_then(|d| lspci_gpu_name(vendor, d)),
            Some(vendor),
            vram,
        ),
        None => (None, None, None),
    };
    Hardware {
        gpu,
        vendor_id,
        vram_bytes,
        logical_cores: std::thread::available_parallelism().map_or(1, usize::from),
        os: detect_linux_os(),
    }
}

#[cfg(all(not(windows), not(target_os = "linux")))]
pub fn detect() -> Hardware {
    Hardware {
        gpu: None,
        vendor_id: None,
        vram_bytes: None,
        logical_cores: std::thread::available_parallelism().map_or(1, usize::from),
        os: std::env::consts::OS.to_owned(),
    }
}
