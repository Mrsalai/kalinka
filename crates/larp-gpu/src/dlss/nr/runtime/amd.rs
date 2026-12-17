//! DLSSNR-AMD (mochizuki0323, MIT, gitlab.com/mochizuki0323/DLSSNR-AMD):
//! an NGX-shaped D3D12 core, `dlssnr_core.dll`, that runs Feature 18 as
//! Vulkan compute on the device underneath vkd3d-proton. It takes the same
//! `DLSSNR.*` keys and resource states as NVIDIA's, and records into our
//! own list through vkd3d-proton's interop, so our fence covers its work.
//!
//! Opt-in with `neural_rendering = amd`, Proton on a Radeon RX 9000 only.
//! It never loads NVIDIA's DLL: the user's `nvngx_dlssnr.dll` is turned
//! into the model's `.bin` weights by upstream's extractor beforehand.
//!
//! Layout beside vodka.exe. The core and models are SHA-256 pinned on
//! locked handles; the shader folder is checked against a digest when
//! discovered (the core reads it again by name later):
//!
//! ```text
//! dlss-nr-amd/dlssnr_core.dll
//! dlss-nr-amd/dlssnr-amd/CC_SMALL_FP8.bin          (the user's, extracted)
//! dlss-nr-amd/dlssnr-amd/CC_SILVER_AARDWOLD.bin    (optional, the user's)
//! dlss-nr-amd/dlssnr-amd/shaders/                  (from the core's commit)
//! ```
use crate::vendor::Vendor;
use super::{Calls, LocalCopy, Parameters, UNVERIFIED, digest, local_copy_named, succeeded};
use crate::dlss::{DestroyParams, GetParams, Layout, Map, NGX_VERSION_API, Params, export, probe};
use std::ffi::{OsString, c_void};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use windows::Win32::Graphics::Direct3D12::ID3D12Device;
use windows::Win32::Graphics::Dxgi::DXGI_ADAPTER_DESC1;
use windows::core::{GUID, IUnknown, Interface};
use windows_sys::Win32::Foundation::FreeLibrary;
use windows_sys::Win32::System::LibraryLoader::{
    GetModuleFileNameW, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};

const FOLDER: &str = "dlss-nr-amd";
const DATA: &str = "dlssnr-amd";
const CORE: &str = "dlssnr_core.dll";

const MISSING: &str = "AMD NR runtime missing. See install-dlss-nr-amd.sh";
const BAD_CORE: &str = "Unknown AMD NR core. Rerun install-dlss-nr-amd.sh";
const NO_MODEL: &str = "AMD NR model missing. Import nvngx_dlssnr.dll";
const BAD_MODEL: &str = "AMD NR model does not match 310.9.16. Re-import";
const NO_SHADERS: &str = "AMD NR shaders missing. Rerun install-dlss-nr-amd.sh";
const BAD_SHADERS: &str = "AMD NR shaders changed. Rerun install-dlss-nr-amd.sh";
const NO_PROTON: &str = "AMD NR needs Proton (vkd3d-proton)";
const NO_CARD: &str = "AMD NR requires a Radeon RX 9000 GPU";
const NO_LAYOUT: &str = "AMD NR parameter maps have no known layout";
/// `neural_rendering = on` on a card this route serves: say which value works.
const CHOOSE_AMD: &str = "This AMD GPU needs Neural Rendering set to AMD";

/// `dlssnr_core.dll`: `artifacts/optiscaler/nr/_nvngx.dll` as DLSSNR-AMD's own
/// `linux/build/build_optiscaler_nr.sh` builds it at commit 9419050 of
/// gitlab.com/mochizuki0323/DLSSNR-AMD (that repository, not this one).
/// Vodka's launcher does not provide it: `linux/install-dlss-nr-amd.sh`
/// installs a build. Bump with [`SHADERS`]: the core refuses a shader
/// folder built with other defines.
const CORES: &[&str] = &["041DF668980DF142C1B20BFCBCA6367850F9DC29B3AE6DAB9C338A0A73D80F24"];

/// [`shaders_digest`] of `dlssnr-amd/shaders` as DLSSNR-AMD's
/// `linux/build/assemble_product_data.sh` lays it out at the same commit.
const SHADERS: &[&str] = &["A4AA697181FCFFC1E331F2D5EA443B51B5A824C128C58E1A9475628341EE1B2E"];

/// The weights upstream's extractor makes from NVIDIA's 310.9.16.0 DLL
/// (SHA-256 2BC19BC0…E28789F, the launcher's `dlss-nr` member).
const MODELS: &[(&str, &str, bool)] = &[
    (
        "CC_SMALL_FP8.bin",
        "7E966E2639DBEC6596AA0BAC3B8761137D2C40CA8CB4ACA30DF7CA10043C6E33",
        true,
    ),
    (
        "CC_SILVER_AARDWOLD.bin",
        "2B41C888CF4155B8958C665BA64018AB0BD25C85FC71A2B6DB86D0D04D1F7FBD",
        false,
    ),
];

/// vkd3d-proton's `ID3D12DXVKInteropDevice1` (`vkd3d_device_vkd3d_ext.idl`),
/// which the core records through.
const INTEROP_DEVICE1: GUID = GUID::from_u128(0x902d8115_59eb_4406_9518_fe00f991ee65);

/// Radeon RX 9000 (RDNA4): the only shaders the Linux core has. Under
/// vkd3d-proton the name is RADV's, for example
/// "AMD Radeon RX 9070 XT (RADV GFX1201)".
pub(super) fn amd_card(vendor: Vendor, wine: bool, name: &str) -> bool {
    if vendor != Vendor::Amd || !wine {
        return false;
    }
    let name = name.trim_end_matches('\0').to_ascii_uppercase();
    let words: Vec<&str> = name
        .split(|c: char| c.is_ascii_whitespace() || c == '(' || c == ')')
        .filter(|w| !w.is_empty())
        .collect();
    let rx9000 = words.windows(2).any(|w| {
        w[0] == "RX"
            && w[1].len() == 4
            && w[1].starts_with('9')
            && w[1].bytes().all(|b| b.is_ascii_digit())
    });
    rx9000 || words.iter().any(|w| w.starts_with("GFX12"))
}

/// The pinned files, held open until the process ends.
pub(in crate::dlss::nr) struct Install {
    core: LocalCopy,
    path: PathBuf,
    _models: Vec<LocalCopy>,
}

/// Whether the process runs under Wine, and whether this adapter is one the
/// AMD route serves.
fn served(desc: &DXGI_ADAPTER_DESC1) -> (bool, bool) {
    let wine = crate::host::on_wine();
    let card = amd_card(
        Vendor::from(desc.VendorId),
        wine,
        &String::from_utf16_lossy(&desc.Description),
    );
    (wine, card)
}

/// The NGX routes' refusal. On a card the AMD route serves, `on` was asked
/// where `amd` was meant, so say so instead of naming NVIDIA.
pub(super) fn refusal(desc: &DXGI_ADAPTER_DESC1, nvidia: &'static str) -> &'static str {
    if served(desc).1 { CHOOSE_AMD } else { nvidia }
}

pub(super) fn discover(
    host: &crate::host::Host,
    desc: &DXGI_ADAPTER_DESC1,
) -> Result<Install, &'static str> {
    let (wine, card) = served(desc);
    if !wine {
        return Err(NO_PROTON);
    }
    if !card {
        return Err(NO_CARD);
    }
    if !interop(&host.device) {
        return Err(NO_PROTON);
    }
    let exe = std::env::current_exe().map_err(|_| "Cannot locate the program folder")?;
    let program = exe.parent().ok_or("Cannot locate the program folder")?;
    install(&program.join(FOLDER))
}

/// The pinned, hash-checked files of one `dlss-nr-amd` folder.
fn install(folder: &std::path::Path) -> Result<Install, &'static str> {
    let core = local_copy_named(folder, CORE, true)?.ok_or(MISSING)?;
    // Hash the pinned file itself. Never reopen by name to read the bytes.
    let hash = digest::sha256(&core.model).ok_or(UNVERIFIED)?;
    if !CORES.contains(&hash.as_str()) {
        return Err(BAD_CORE);
    }
    let path = folder.join(CORE);
    core.recheck(&path)?;

    let data = folder.join(DATA);
    let mut models = Vec::new();
    for (name, pinned, required) in MODELS {
        let Some(model) = local_copy_named(&data, name, true)? else {
            if *required {
                return Err(NO_MODEL);
            }
            continue;
        };
        if digest::sha256(&model.model).as_deref() != Some(*pinned) {
            return Err(BAD_MODEL);
        }
        model.recheck(&data.join(name))?;
        models.push(model);
    }
    let shaders = data.join("shaders");
    if !shaders.join("shader-constants.txt").is_file() {
        return Err(NO_SHADERS);
    }
    // Read once here; the core reads them again by name when it builds its
    // network, so this is a check of the installed folder, not a pin.
    let digest = shaders_digest(&shaders).ok_or(BAD_SHADERS)?;
    if !SHADERS.contains(&digest.as_str()) {
        return Err(BAD_SHADERS);
    }
    tracing::info!(
        core = &hash[..12],
        models = models.len(),
        "DLSS neural rendering: DLSSNR-AMD selected"
    );
    Ok(Install {
        core,
        path,
        _models: models,
    })
}

fn interop(device: &ID3D12Device) -> bool {
    let mut out = std::ptr::null_mut();
    // SAFETY: a live device and a writable out pointer. On success we own
    // one reference, released by the IUnknown below.
    let ok = unsafe { device.query(&INTEROP_DEVICE1, &mut out) }.is_ok() && !out.is_null();
    if ok {
        // SAFETY: the reference QueryInterface just gave us.
        drop(unsafe { IUnknown::from_raw(out) });
    }
    ok
}

type Init = unsafe extern "C" fn(u64, *const u16, *mut c_void, u32, *const c_void) -> u32;
type Shutdown = unsafe extern "C" fn(*mut c_void) -> u32;
const APP_ID: u64 = 0x2448_0451;

struct Library(usize);
impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: our one reference from LoadLibraryExW.
        unsafe { FreeLibrary(self.0 as _) };
    }
}

pub(in crate::dlss::nr) struct Session {
    shutdown: Shutdown,
    device: ID3D12Device,
    capability: GetParams,
    destroy: DestroyParams,
    layout: Layout,
    // Drops after Shutdown1 and after every map, held by features that
    // keep this session alive.
    _library: Library,
}

// SAFETY: function pointers into the core and a device; every call into
// the core goes under the NGX lock.
unsafe impl Send for Session {}
// SAFETY: as above.
unsafe impl Sync for Session {}

impl Drop for Session {
    fn drop(&mut self) {
        let _held = crate::dlss::lock();
        // SAFETY: Init_Ext succeeded on this device, and the last feature
        // and every in-flight reference to this session are retired.
        let result = unsafe { (self.shutdown)(self.device.as_raw()) };
        if !succeeded(result) {
            tracing::warn!(result, "DLSS neural rendering: DLSSNR-AMD shutdown failed");
        }
    }
}

unsafe extern "C" {
    // UCRT: updates the CRT's copy too, which the core's getenv reads.
    fn _putenv_s(name: *const u8, value: *const u8) -> i32;
}

/// SHA-256 over every file under `dir`, in byte order of their `/`-separated
/// relative paths: one `path NUL sha256 LF` line each. None for a link or
/// reparse point anywhere inside.
fn shaders_digest(dir: &std::path::Path) -> Option<String> {
    fn walk(dir: &std::path::Path, prefix: &str, out: &mut Vec<(String, String)>) -> Option<()> {
        use std::os::windows::fs::MetadataExt;
        for entry in std::fs::read_dir(dir).ok()? {
            let entry = entry.ok()?;
            let meta = std::fs::symlink_metadata(entry.path()).ok()?;
            if meta.file_attributes() & 0x400 != 0 || meta.file_type().is_symlink() {
                return None;
            }
            let name = entry.file_name().into_string().ok()?;
            let relative = format!("{prefix}{name}");
            if meta.is_dir() {
                walk(&entry.path(), &format!("{relative}/"), out)?;
            } else {
                let hash = digest::sha256(std::fs::File::open(entry.path()).ok()?)?;
                out.push((relative, hash));
            }
        }
        Some(())
    }
    let mut files = Vec::new();
    walk(dir, "", &mut files)?;
    files.sort();
    let listing: String = files.iter().map(|(path, hash)| format!("{path}\0{hash}\n")).collect();
    digest::sha256(listing.as_bytes())
}

/// `[Network] Model` of the core's `dlssnr-amd.ini`, the one key Vodka
/// owns there; the core fills in every other key it misses.
fn choose_network(folder: &std::path::Path, large: bool) {
    let large = large && folder.join(DATA).join(LARGE).is_file();
    if crate::dlss::nr::large_network_asked() && !large {
        tracing::warn!("DLSS neural rendering: the large network needs {LARGE}; using the small one");
    }
    let name = if large { "CC_SILVER_AARDWOLD" } else { "CC_SMALL_FP8" };
    let ini = folder.join("dlssnr-amd.ini");
    let text = std::fs::read_to_string(&ini).unwrap_or_default();
    let chosen = with_network(&text, name);
    if chosen != text
        && let Err(error) = write_local(&ini, chosen.as_bytes())
    {
        tracing::warn!(%error, "DLSS neural rendering: could not choose the DLSSNR-AMD network");
    }
}

const LARGE: &str = "CC_SILVER_AARDWOLD.bin";

/// Write `path` through a handle that does not follow a reparse point, and
/// only if what it opened is a plain file (as the pinned files are checked).
/// The folder itself passed [`discover`]'s walk.
fn write_local(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .share_mode(0)
        .custom_flags(OPEN_REPARSE_POINT)
        .open(path)?;
    let meta = file.metadata()?;
    if meta.file_attributes() & 0x400 != 0 || meta.is_dir() {
        return Err(std::io::Error::other("not a plain local file"));
    }
    file.set_len(0)?;
    file.write_all(bytes)
}

fn with_network(text: &str, name: &str) -> String {
    let model = format!("Model = {name}");
    let mut out = Vec::new();
    let (mut inside, mut found, mut set) = (false, false, false);
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            if inside && !set {
                out.push(model.clone());
                set = true;
            }
            inside = trimmed.eq_ignore_ascii_case("[Network]");
            found |= inside;
        } else if inside
            && trimmed
                .split_once('=')
                .is_some_and(|(key, _)| key.trim().eq_ignore_ascii_case("Model"))
        {
            if !set {
                out.push(model.clone());
                set = true;
            }
            continue;
        }
        out.push(line.to_string());
    }
    if inside && !set {
        out.push(model.clone());
    }
    if !found {
        if !out.is_empty() {
            out.push(String::new());
        }
        out.push("[Network]".into());
        out.push(model);
    }
    let mut joined = out.join("\n");
    joined.push('\n');
    joined
}

/// The core's status block (`nr_control_shared.hpp`, version 19), which it
/// keeps in `dlssnr-amd\control.bin` beside itself.
static STATUS: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
const STATUS_MAGIC: u32 = 0x4C4F_5243;
const STATUS_VERSION: u32 = 19;
const STATUS_BYTES: usize = 3468;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Status {
    pub running: bool,
    pub building: bool,
    pub progress: f32,
    pub gpu_ms: f32,
    pub network: &'static str,
}

/// What the core last wrote, for the F9 panel; None before it loads or for
/// a core of another status layout.
pub(crate) fn status() -> Option<Status> {
    use std::os::windows::fs::FileExt;
    let file = std::fs::File::open(STATUS.get()?).ok()?;
    let mut block = vec![0u8; STATUS_BYTES];
    file.seek_read(&mut block, 0).ok().filter(|&n| n == STATUS_BYTES)?;
    parse_status(&block)
}

fn parse_status(b: &[u8]) -> Option<Status> {
    let word = |at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?));
    let real = |at: usize| word(at).map(f32::from_bits);
    if word(0)? != STATUS_MAGIC || word(4)? != STATUS_VERSION {
        return None;
    }
    let net = |n: u32| match n {
        0 => "small",
        1 => "large",
        2..=8 => "optimized",
        _ => "-",
    };
    let building = word(72)? != 0;
    Some(Status {
        running: word(20)? != 0 && !building,
        building,
        progress: real(1496)?.clamp(0.0, 1.0),
        gpu_ms: real(24)?,
        network: net(if building { word(1492)? } else { word(64)? }),
    })
}

impl Session {
    pub(super) fn open(install: &Install, device: &ID3D12Device) -> Result<(Calls, Self), String> {
        // Its attach scans loaded modules for OptiScaler-NR builds to patch.
        // There are none in this process; skip the scan. The core reads it
        // from the process environment, so it is set for the process; no
        // other module of Vodka reads NR_OPTISCALER_FIX.
        // SAFETY: terminated ASCII strings.
        unsafe { _putenv_s(c"NR_OPTISCALER_FIX".as_ptr().cast(), c"0".as_ptr().cast()) };
        if let Some(folder) = install.path.parent() {
            choose_network(folder, crate::dlss::nr::large_network_asked());
            let _ = STATUS.set(folder.join(DATA).join("control.bin"));
        }
        let path: Vec<_> = install
            .path
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect();
        install.core.recheck(&install.path)?;
        // SAFETY: absolute path to the still-pinned, hash-verified DLL. Its
        // imports are system libraries (UCRT, kernel32, user32, ole32) and
        // it resolves Vulkan from the loaded winevulkan at run time.
        let module = unsafe {
            LoadLibraryExW(
                path.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
        if module.is_null() {
            tracing::warn!(error = %std::io::Error::last_os_error(), "DLSS neural rendering: DLSSNR-AMD load failed");
            return Err("Cannot load the AMD NR core. See vodka's log".into());
        }
        let library = Library(module as usize);
        let mut loaded = vec![0u16; 32768];
        // SAFETY: the returned module is live and the buffer is writable.
        let n = unsafe { GetModuleFileNameW(module, loaded.as_mut_ptr(), loaded.len() as u32) }
            as usize;
        if n == 0 || n >= loaded.len() {
            return Err(UNVERIFIED.into());
        }
        let actual = PathBuf::from(OsString::from_wide(&loaded[..n]));
        if !super::same_location_on(&install.path, &actual, true) {
            return Err(UNVERIFIED.into());
        }
        install.core.recheck(&actual)?;

        let init = export(library.0, c"NVSDK_NGX_D3D12_Init_Ext")?;
        let allocate = export(library.0, c"NVSDK_NGX_D3D12_AllocateParameters")?;
        let capability = export(library.0, c"NVSDK_NGX_D3D12_GetCapabilityParameters")?;
        let destroy = export(library.0, c"NVSDK_NGX_D3D12_DestroyParameters")?;
        let create = export(library.0, c"NVSDK_NGX_D3D12_CreateFeature")?;
        let evaluate = export(library.0, c"NVSDK_NGX_D3D12_EvaluateFeature")?;
        let release = export(library.0, c"NVSDK_NGX_D3D12_ReleaseFeature")?;
        let shutdown = export(library.0, c"NVSDK_NGX_D3D12_Shutdown1")?;
        // SAFETY: the D3D12 exports of the pinned x64 build.
        let (init, allocate, capability, destroy, calls, shutdown) = unsafe {
            (
                std::mem::transmute::<usize, Init>(init),
                std::mem::transmute::<usize, GetParams>(allocate),
                std::mem::transmute::<usize, GetParams>(capability),
                std::mem::transmute::<usize, DestroyParams>(destroy),
                Calls {
                    create: std::mem::transmute::<usize, crate::dlss::CreateFeature>(create),
                    evaluate: std::mem::transmute::<usize, crate::dlss::EvaluateFeature>(evaluate),
                    release: std::mem::transmute::<usize, crate::dlss::ReleaseFeature>(release),
                },
                std::mem::transmute::<usize, Shutdown>(shutdown),
            )
        };
        let layout = {
            let _held = crate::dlss::lock();
            probe(allocate, destroy).ok_or(NO_LAYOUT)?
        };
        let data: Vec<_> = std::env::temp_dir()
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect();
        let result = {
            let _held = crate::dlss::lock();
            // SAFETY: live D3D12 device and terminated data path. The core
            // reads no feature info.
            unsafe {
                init(
                    APP_ID,
                    data.as_ptr(),
                    device.as_raw(),
                    NGX_VERSION_API,
                    std::ptr::null(),
                )
            }
        };
        if !succeeded(result) {
            return Err(format!("AMD NR init failed ({result:#x})"));
        }
        tracing::info!(
            layout = layout.name,
            "DLSS neural rendering: DLSSNR-AMD ready"
        );
        Ok((
            calls,
            Self {
                shutdown,
                device: device.clone(),
                capability,
                destroy,
                layout,
                _library: library,
            },
        ))
    }

    /// A fresh map of the core's own, destroyed by the core.
    pub(super) fn parameters(&self) -> Result<Parameters, &'static str> {
        let _held = crate::dlss::lock();
        let mut params: *mut Params = std::ptr::null_mut();
        // SAFETY: the core writes a private map.
        let result = unsafe { (self.capability)(&mut params) };
        if !succeeded(result) || params.is_null() {
            return Err("AMD NR parameter map failed");
        }
        Ok(Parameters {
            map: Map {
                params,
                layout: self.layout,
            },
            destroy: self.destroy,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_radeon_rx_9000_under_proton() {
        for name in [
            "AMD Radeon RX 9070 XT (RADV GFX1201)",
            "AMD Radeon RX 9070 XT",
            "AMD Radeon RX 9060 XT (RADV GFX1200)",
            "AMD Radeon Graphics (RADV GFX1201)",
            "amd radeon rx 9070\0",
        ] {
            assert!(amd_card(crate::vendor::Vendor::Amd, true, name), "{name}");
            assert!(!amd_card(crate::vendor::Vendor::Amd, false, name), "native Windows: {name}");
            assert!(!amd_card(crate::vendor::Vendor::Nvidia, true, name), "vendor: {name}");
        }
        for name in [
            "AMD Radeon RX 7900 XTX (RADV GFX1100)",
            "AMD Radeon RX 6800 XT (RADV NAVI21)",
            "AMD Radeon RX 590",
            "AMD Radeon RX 90700",
            "AMD Radeon Graphics (RADV GFX1103_R1)",
        ] {
            assert!(!amd_card(crate::vendor::Vendor::Amd, true, name), "{name}");
        }
    }

    #[test]
    fn pins_are_upper_case_sha256() {
        for hash in CORES.iter().chain(MODELS.iter().map(|(_, h, _)| h)) {
            assert_eq!(hash.len(), 64);
            assert!(hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'A'..=b'F')));
        }
        assert!(MODELS.iter().any(|(_, _, required)| *required));
    }

    /// `LARP_TEST_AMD_DIR=Z:\\...\\dlss-nr-amd`, run under the prefix VODKA uses.
    #[test]
    #[ignore = "needs an installed dlss-nr-amd folder"]
    fn an_installed_folder_passes_every_check() {
        let dir = std::env::var("LARP_TEST_AMD_DIR").expect("LARP_TEST_AMD_DIR");
        let install = install(std::path::Path::new(&dir)).expect("dlss-nr-amd");
        assert_eq!(install._models.len(), 2);
    }

    #[test]
    fn network_choice_rewrites_only_its_key() {
        let ini = "[Network]\n\nModel = CC_SMALL_FP8\n\nHotkey = Ctrl+F11\n[Preprocess]\nModel = x\n";
        let large = with_network(ini, "CC_SILVER_AARDWOLD");
        assert_eq!(
            large,
            "[Network]\n\nModel = CC_SILVER_AARDWOLD\n\nHotkey = Ctrl+F11\n[Preprocess]\nModel = x\n"
        );
        assert_eq!(with_network(&large, "CC_SILVER_AARDWOLD"), large);
        assert_eq!(with_network("", "CC_SMALL_FP8"), "[Network]\nModel = CC_SMALL_FP8\n");
        assert_eq!(
            with_network("[Network]\nHotkey = F11\n[X]\n", "CC_SMALL_FP8"),
            "[Network]\nHotkey = F11\nModel = CC_SMALL_FP8\n[X]\n"
        );
    }

    #[test]
    fn status_block_reads_the_cores_fields() {
        let mut b = vec![0u8; STATUS_BYTES];
        let put = |b: &mut Vec<u8>, at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        put(&mut b, 0, STATUS_MAGIC);
        put(&mut b, 4, STATUS_VERSION);
        put(&mut b, 20, 1);
        put(&mut b, 24, 6.5f32.to_bits());
        let s = parse_status(&b).unwrap();
        assert!(s.running && !s.building);
        assert_eq!((s.gpu_ms, s.network), (6.5, "small"));
        put(&mut b, 72, 1);
        put(&mut b, 1492, 1);
        put(&mut b, 1496, 0.4f32.to_bits());
        let s = parse_status(&b).unwrap();
        assert!(s.building && !s.running);
        assert_eq!((s.progress, s.network), (0.4, "large"));
        put(&mut b, 4, 18);
        assert_eq!(parse_status(&b), None);
    }

    #[test]
    fn errors_fit_one_f10_row() {
        for why in [
            MISSING,
            BAD_CORE,
            NO_MODEL,
            BAD_MODEL,
            NO_SHADERS,
            BAD_SHADERS,
            NO_PROTON,
            NO_CARD,
            NO_LAYOUT,
            CHOOSE_AMD,
        ] {
            assert!(
                format!("{why}. Restart to retry.").chars().count() <= 74,
                "{why}"
            );
        }
    }
}
