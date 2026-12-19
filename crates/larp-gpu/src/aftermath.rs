//! NVIDIA's Aftermath on Windows (`LARP_AFTERMATH=<folder>`): the card
//! driver's own record of a fault, taken by the program itself.
//!
//! For a device that asked, the driver keeps what the card was at when it
//! stopped: the kind of fault, the faulting address and the resource it
//! lay in (alive or destroyed, by the name the layer gave it,
//! `crate::host::names_on`), and the shaders that ran. NVIDIA's library
//! (`GFSDK_Aftermath_Lib.x64.dll` of the Aftermath SDK, whose headers are
//! the source of every declaration here: API version 2.27) asks for that
//! and is handed the record as a dump. Without the library the record goes
//! only to Nsight Graphics' crash-dump monitor, which must be installed and
//! running, with the driver's setting changed for the whole machine.
//!
//! The folder then holds, for a fault:
//! - `larp-<pid>-<date>_<time>.nv-gpudmp`: the dump, as Nsight Graphics
//!   opens it;
//! - the same name with `.json`: the dump decoded by the library, without
//!   the shaders' lines (that needs each shader's code by the driver's hash
//!   of it, which is not kept);
//! - `shader-<id>.nvdbg`: the driver's line tables of the shaders in the
//!   dump, which Nsight Graphics reads beside it.
//!
//! Built only with the `aftermath` feature. The library is looked for in
//! `LARP_AFTERMATH_PATH`, else beside the program. Nothing is loaded
//! without the switch. Not under Wine, where
//! D3D12 is vkd3d-proton and not NVIDIA's driver: the library loads there
//! and refuses to enable crash dumps (driver version not supported, in a
//! bare prefix of Proton's Wine).
//!
//! - `<dump name>.shaders.txt`: the shaders the card was running, each by
//!   the title's shader it was translated from ([`note_shaders`]), or said
//!   to be none of the title's (the driver's, DLSS's, the layer's own);
//! - `shaders-<pid>.tsv`: every pipeline shader's Aftermath hash and the
//!   title shader it came from, written as pipelines are made.
//!
//! The driver's features asked for: resource tracking, event markers (one
//! per host command list opened, [`mark_list`]: the frame and the list, no
//! copy of data, so a hang's dump says which list each queue was in), and
//! the shaders' debug information with `LARP_AFTERMATH_SHADER_DEBUG=1`. Not
//! its shader error reporting, with which the card stops at reads it
//! otherwise lets pass; not call stacks.

use std::ffi::{c_char, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::{D3D12_SHADER_BYTECODE, ID3D12Device, ID3D12GraphicsCommandList};
use windows::core::Interface;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

/// `GFSDK_Aftermath_Version_API`: the library refuses another.
const API: u32 = 0x21B;
const DLL: &str = "GFSDK_Aftermath_Lib.x64.dll";

/// `GFSDK_Aftermath_GpuCrashDumpWatchedApiFlags_DX`.
const WATCH_DX: u32 = 0x1;
/// `GFSDK_Aftermath_GpuCrashDumpFeatureFlags_DeferDebugInfoCallbacks`: the
/// library keeps the shaders' debug information and hands over, at a dump,
/// only that of the shaders in it (else one call for every shader the
/// driver compiles).
const DEFER_DEBUG_INFO: u32 = 0x1;
/// `GFSDK_Aftermath_FeatureFlags_EnableResourceTracking`: a fault's
/// address named by the resource it lies in.
const RESOURCE_TRACKING: u32 = 0x2;
/// `GFSDK_Aftermath_FeatureFlags_GenerateShaderDebugInfo`: every pipeline
/// compiles again with it (measured in the sister layer: minutes of loading
/// and a third of the frame rate), so asked for only with
/// `LARP_AFTERMATH_SHADER_DEBUG=1`.
const SHADER_DEBUG_INFO: u32 = 0x8;

/// `GFSDK_Aftermath_FeatureFlags_EnableMarkers`: the markers of
/// [`mark_list`] (`LARP_AFTERMATH_MARKERS=0` leaves them out).
const MARKERS: u32 = 0x1;
/// The features asked of the driver: resource tracking, event markers, and
/// the shaders' debug information with `LARP_AFTERMATH_SHADER_DEBUG=1`.
fn features() -> u32 {
    let debug = std::env::var("LARP_AFTERMATH_SHADER_DEBUG").is_ok_and(|v| v.trim() == "1");
    RESOURCE_TRACKING
        | if debug { SHADER_DEBUG_INFO } else { 0 }
        | if markers_on() { MARKERS } else { 0 }
}

fn markers_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_AFTERMATH_MARKERS").map_or(true, |v| v.trim() != "0"))
}
/// `GFSDK_Aftermath_GpuCrashDumpDecoderFlags_ALL_INFO`: with
/// `_SHADER_MAPPING_INFO`, for which the decoder asks for each running
/// shader's code by its hash ([`on_shader_lookup`]): the hashes are what
/// name the title's shaders, the code is not handed over.
const DECODE: u32 = 0x3FFF;
/// `GFSDK_Aftermath_GpuCrashDumpDescriptionKey_ApplicationName`.
const KEY_APPLICATION: u32 = 0x1;

/// `GFSDK_Aftermath_CrashDump_Status`.
const NOT_STARTED: u32 = 0;
const COLLECTING_FAILED: u32 = 2;
const FINISHED: u32 = 4;
const UNKNOWN: u32 = 5;

/// How long after a dump the run is ended if nothing else ended it.
const END_S: u64 = 15;

/// `GFSDK_Aftermath_GpuCrashDumpCb` and `_ShaderDebugInfoCb`: the data, its
/// size, the user pointer.
type DataCb = unsafe extern "C" fn(*const c_void, u32, *mut c_void);
/// `PFN_GFSDK_Aftermath_AddGpuCrashDumpDescription`.
type AddDescription = unsafe extern "C" fn(u32, *const c_char);
/// `GFSDK_Aftermath_GpuCrashDumpDescriptionCb`.
type DescriptionCb = unsafe extern "C" fn(AddDescription, *mut c_void);
/// `PFN_GFSDK_Aftermath_ResolveMarkerCb(marker data, size, user pointer,
/// out resolved data, out resolved size)`.
type ResolveCb = unsafe extern "C" fn(*const c_void, u32, *mut c_void, *mut *const c_void, *mut u32);
/// `PFN_GFSDK_Aftermath_SetData(data, size)`.
type SetData = unsafe extern "C" fn(*const c_void, u32);
/// `PFN_GFSDK_Aftermath_ShaderLookupCb(binary hash, set binary, user pointer)`.
type ShaderLookupCb = unsafe extern "C" fn(*const u64, SetData, *mut c_void);

/// The library with crash dumps enabled, and the dumps' folder.
struct Lib {
    folder: PathBuf,
    /// `GFSDK_Aftermath_DX12_Initialize(version, flags, device)`.
    initialize: unsafe extern "C" fn(u32, u32, *mut c_void) -> u32,
    /// `GFSDK_Aftermath_GetCrashDumpStatus(out status)`.
    status: unsafe extern "C" fn(*mut u32) -> u32,
    /// `GFSDK_Aftermath_GetShaderDebugInfoIdentifier(version, data, size, out id)`.
    identifier: unsafe extern "C" fn(u32, *const c_void, u32, *mut [u64; 2]) -> u32,
    /// `GFSDK_Aftermath_GpuCrashDump_CreateDecoder(version, dump, size, out decoder)`.
    create_decoder: unsafe extern "C" fn(u32, *const c_void, u32, *mut *mut c_void) -> u32,
    /// `GFSDK_Aftermath_GpuCrashDump_DestroyDecoder(decoder)`.
    destroy_decoder: unsafe extern "C" fn(*mut c_void) -> u32,
    /// `GFSDK_Aftermath_GpuCrashDump_GenerateJSON(decoder, decoder flags,
    /// format flags, three lookup callbacks, user pointer, out size)`.
    generate_json: unsafe extern "C" fn(
        *mut c_void,
        u32,
        u32,
        *const c_void,
        *const c_void,
        *const c_void,
        *mut c_void,
        *mut u32,
    ) -> u32,
    /// `GFSDK_Aftermath_GpuCrashDump_GetJSON(decoder, buffer size, buffer)`.
    get_json: unsafe extern "C" fn(*mut c_void, u32, *mut c_char) -> u32,
    /// `GFSDK_Aftermath_GetShaderHash(version, D3D12_SHADER_BYTECODE, out
    /// binary hash)`.
    shader_hash: unsafe extern "C" fn(u32, *const D3D12_SHADER_BYTECODE, *mut u64) -> u32,
    /// `GFSDK_Aftermath_DX12_CreateContextHandle(command list, out handle)`.
    context: unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> u32,
    /// `GFSDK_Aftermath_SetEventMarker(handle, marker data, size)`.
    marker: unsafe extern "C" fn(*mut c_void, *const c_void, u32) -> u32,
}

static LIB: OnceLock<Lib> = OnceLock::new();

/// The dumps' folder, if the switch is set and this is Windows itself.
fn folder() -> Option<&'static PathBuf> {
    static FOLDER: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOLDER
        .get_or_init(|| {
            let folder = std::env::var_os("LARP_AFTERMATH").filter(|v| !v.is_empty())?;
            if crate::host::on_wine() {
                tracing::warn!("Aftermath (LARP_AFTERMATH): not under Wine; off");
                return None;
            }
            Some(PathBuf::from(folder))
        })
        .as_ref()
}

/// Whether Aftermath is asked for: host objects are then named
/// (`crate::host::names_on`).
pub(crate) fn wanted() -> bool {
    folder().is_some()
}

/// `GFSDK_Aftermath_SUCCEED`.
fn ok(result: u32) -> bool {
    result & 0xFFF0_0000 != 0xBAD0_0000
}

/// A `GFSDK_Aftermath_Result` for the log: the failures of enabling and
/// of the device's initialisation by name.
fn said(result: u32) -> String {
    let name = match result {
        0xBAD0_0001 => "the library is of another API version",
        0xBAD0_0003 => "not an NVIDIA card",
        0xBAD0_0007 => "the driver's NvAPI is too old",
        0xBAD0_0009 => "already initialised",
        0xBAD0_000B => "the driver failed to initialise it",
        0xBAD0_000C => "the driver is too old",
        0xBAD0_0014 => "this D3D12 runtime is not supported",
        0xBAD0_0015 => "a tool that intercepts D3D12 is in the process (PIX)",
        0xBAD0_0016 => "forced off for this user (registry, NVIDIA Corporation\\Nsight Aftermath\\ForceOff)",
        _ => "",
    };
    if name.is_empty() { format!("result {result:#x}") } else { format!("{name} (result {result:#x})") }
}

/// Loads the library and enables crash dumps, if the switch is set; says
/// why not. Before the host device is made: the library takes no device
/// made earlier.
pub(crate) fn enable() {
    let Some(folder) = folder() else { return };
    if let Err(error) = std::fs::create_dir_all(folder) {
        tracing::warn!(folder = %folder.display(), %error, "Aftermath: the dumps' folder cannot be made; off");
        return;
    }
    let path = match std::env::var_os("LARP_AFTERMATH_PATH").filter(|v| !v.is_empty()) {
        Some(dir) => PathBuf::from(dir).join(DLL),
        None => PathBuf::from(DLL),
    };
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: a null-terminated path.
    let module = unsafe { LoadLibraryW(wide.as_ptr()) };
    if module.is_null() {
        let error = std::io::Error::last_os_error();
        tracing::warn!(
            path = %path.display(),
            %error,
            "Aftermath: the library did not load (LARP_AFTERMATH_PATH names its folder, else it lies beside the program); off"
        );
        return;
    }
    // An export of the library as the function its header declares.
    macro_rules! export {
        ($name:literal) => {{
            // SAFETY: a null-terminated name, a module that stays loaded.
            match unsafe { GetProcAddress(module, concat!($name, "\0").as_ptr()) } {
                // SAFETY: the export has the signature the header gives
                // it, which the place this goes to declares.
                Some(export) => unsafe { std::mem::transmute(export) },
                None => {
                    tracing::warn!(path = %path.display(), "Aftermath: the library has no {}; off", $name);
                    return;
                }
            }
        }};
    }
    // `GFSDK_Aftermath_EnableGpuCrashDumps(version, watched APIs, flags,
    // dump callback, debug information callback, description callback,
    // marker callback, user pointer)`.
    let enable: unsafe extern "C" fn(
        u32,
        u32,
        u32,
        Option<DataCb>,
        Option<DataCb>,
        Option<DescriptionCb>,
        Option<ResolveCb>,
        *mut c_void,
    ) -> u32 = export!("GFSDK_Aftermath_EnableGpuCrashDumps");
    let lib = Lib {
        folder: folder.clone(),
        initialize: export!("GFSDK_Aftermath_DX12_Initialize"),
        status: export!("GFSDK_Aftermath_GetCrashDumpStatus"),
        identifier: export!("GFSDK_Aftermath_GetShaderDebugInfoIdentifier"),
        create_decoder: export!("GFSDK_Aftermath_GpuCrashDump_CreateDecoder"),
        destroy_decoder: export!("GFSDK_Aftermath_GpuCrashDump_DestroyDecoder"),
        generate_json: export!("GFSDK_Aftermath_GpuCrashDump_GenerateJSON"),
        get_json: export!("GFSDK_Aftermath_GpuCrashDump_GetJSON"),
        shader_hash: export!("GFSDK_Aftermath_GetShaderHash"),
        context: export!("GFSDK_Aftermath_DX12_CreateContextHandle"),
        marker: export!("GFSDK_Aftermath_SetEventMarker"),
    };
    // SAFETY: the call as the header declares it; the callbacks are
    // functions of ours that live as long as the process. None comes
    // before a device has faulted, by when `LIB` is set.
    let result = unsafe {
        enable(
            API,
            WATCH_DX,
            DEFER_DEBUG_INFO,
            Some(on_dump),
            Some(on_debug_info),
            Some(on_description),
            Some(on_resolve_marker),
            std::ptr::null_mut(),
        )
    };
    if !ok(result) {
        tracing::warn!("Aftermath: crash dumps were not enabled: {}; off", said(result));
        return;
    }
    let _ = LIB.set(lib);
}

/// Asks the driver for its features on the host device, just made (the
/// driver tracks the resources made after this).
pub(crate) fn initialize(device: &ID3D12Device) {
    let Some(lib) = LIB.get() else { return };
    // SAFETY: the call as the header declares it, on a live device.
    let features = features();
    let result = unsafe { (lib.initialize)(API, features, device.as_raw()) };
    if ok(result) {
        tracing::info!(
            folder = %lib.folder.display(),
            markers = features & MARKERS != 0,
            "Aftermath: on; the driver tracks resources, and a fault's or a hang's dump goes to the folder, with the running shaders named by the title's{}",
            if features & SHADER_DEBUG_INFO != 0 {
                "; it keeps the shaders' debug information (LARP_AFTERMATH_SHADER_DEBUG=1: every pipeline compiles again)"
            } else {
                "; no shader debug information (LARP_AFTERMATH_SHADER_DEBUG=1 asks for it)"
            }
        );
    } else {
        tracing::warn!(
            "Aftermath: the device did not take it: {}; a dump, if one comes, has the fault alone",
            said(result)
        );
    }
}

/// After the host device was found removed: waits until the driver has
/// handed its dump over and [`on_dump`] has written it, so that the
/// process does not end under it. 10 s for the driver to say it saw a
/// fault of the card (a device removed for another reason has none), then
/// 30 s for the dump.
pub(crate) fn wait_dump() {
    let Some(lib) = LIB.get() else { return };
    let began = Instant::now();
    let mut status = UNKNOWN;
    loop {
        // SAFETY: the call as the header declares it.
        let result = unsafe { (lib.status)(&mut status) };
        if !ok(result) {
            tracing::error!("Aftermath: the dump's state was not said: {}", said(result));
            return;
        }
        let limit = if status == NOT_STARTED || status == UNKNOWN { 10 } else { 30 };
        if status == FINISHED || status == COLLECTING_FAILED || began.elapsed() > Duration::from_secs(limit) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    match status {
        // Said by `on_dump`.
        FINISHED => {}
        COLLECTING_FAILED => tracing::error!("Aftermath: the driver could not collect its dump"),
        NOT_STARTED | UNKNOWN => tracing::error!("Aftermath: no dump, the driver named no fault of the card in 10 s"),
        _ => tracing::error!("Aftermath: the dump was not whole after 30 s (state {status})"),
    }
}

/// The local time as `<date>_<time>`, as the crash-dump monitor names its
/// dumps.
fn stamp() -> String {
    let mut t = windows_sys::Win32::Foundation::SYSTEMTIME::default();
    // SAFETY: a plain query into a structure of ours.
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
    format!("{:04}{:02}{:02}_{:02}{:02}{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

impl Lib {
    /// The dump decoded as JSON text.
    ///
    /// # Safety
    /// `dump` is a dump of `size` bytes, as the library handed it over.
    unsafe fn json(&self, dump: *const c_void, size: u32) -> Result<Vec<u8>, String> {
        let mut decoder = std::ptr::null_mut();
        // SAFETY: the calls as the header declares them; the lookup
        // callbacks are optional and serve the mapping left out of `DECODE`.
        unsafe {
            let result = (self.create_decoder)(API, dump, size, &mut decoder);
            if !ok(result) {
                return Err(said(result));
            }
            let mut length = 0u32;
            asked().clear();
            let lookup: ShaderLookupCb = on_shader_lookup;
            let mut result = (self.generate_json)(
                decoder,
                DECODE,
                0,
                std::ptr::null(),
                lookup as *const c_void,
                std::ptr::null(),
                std::ptr::null_mut(),
                &mut length,
            );
            let mut text = vec![0u8; length as usize];
            if ok(result) && length > 0 {
                result = (self.get_json)(decoder, length, text.as_mut_ptr().cast());
            }
            (self.destroy_decoder)(decoder);
            if !ok(result) {
                return Err(said(result));
            }
            // The text ends in a zero.
            while text.last() == Some(&0) {
                text.pop();
            }
            Ok(text)
        }
    }
}

/// The driver's dump of a fault, on a thread of the driver's: written to
/// the folder, and decoded beside it. The card has stopped, and a thread
/// of ours that waits on it may wait for good: the run is ended from here
/// [`END_S`] seconds on, if the thread that finds the device removed has
/// not ended it by then (`crate::host::fail`, which waits for this call
/// to return).
unsafe extern "C" fn on_dump(dump: *const c_void, size: u32, _user: *mut c_void) {
    let Some(lib) = LIB.get() else { return };
    if dump.is_null() {
        return;
    }
    // SAFETY: the library's data, valid for this call.
    let bytes = unsafe { std::slice::from_raw_parts(dump.cast::<u8>(), size as usize) };
    let path = lib.folder.join(format!("larp-{}-{}.nv-gpudmp", std::process::id(), stamp()));
    match std::fs::write(&path, bytes) {
        Ok(()) => tracing::error!(path = %path.display(), bytes = size, "Aftermath: the card driver's dump of a fault"),
        Err(error) => tracing::error!(path = %path.display(), %error, "Aftermath: the dump could not be written"),
    }
    // SAFETY: the dump as handed over.
    match unsafe { lib.json(dump, size) } {
        Ok(text) => {
            let json = path.with_extension("json");
            match std::fs::write(&json, text) {
                Ok(()) => tracing::error!(path = %json.display(), "Aftermath: the dump decoded"),
                Err(error) => tracing::error!(path = %json.display(), %error, "Aftermath: the decoded dump could not be written"),
            }
            let running = running_shaders();
            for line in running.lines() {
                tracing::error!("Aftermath: running on the card: {line}");
            }
            let named = path.with_extension("shaders.txt");
            if let Err(error) = std::fs::write(&named, running) {
                tracing::error!(path = %named.display(), %error, "Aftermath: the running shaders could not be written");
            }
        }
        Err(why) => tracing::error!("Aftermath: the dump was not decoded: {why}"),
    }
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(END_S));
        crate::host::fail(format_args!(
            "the card driver wrote a fault's dump (Aftermath) {END_S} s ago and the run did not end"
        ));
    });
}

/// The driver's line tables of one shader in a dump (before [`on_dump`]):
/// written to the folder under the name NVIDIA's sample gives them, the
/// identifier the dump refers to them by.
unsafe extern "C" fn on_debug_info(data: *const c_void, size: u32, _user: *mut c_void) {
    let Some(lib) = LIB.get() else { return };
    if data.is_null() {
        return;
    }
    let mut id = [0u64; 2];
    // SAFETY: the call as the header declares it, on the library's data.
    let result = unsafe { (lib.identifier)(API, data, size, &mut id) };
    if !ok(result) {
        tracing::error!("Aftermath: a shader's debug information has no identifier: {}", said(result));
        return;
    }
    // SAFETY: the library's data, valid for this call.
    let bytes = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), size as usize) };
    let path = lib.folder.join(format!("shader-{:016x}-{:016x}.nvdbg", id[0], id[1]));
    if let Err(error) = std::fs::write(&path, bytes) {
        tracing::error!(path = %path.display(), %error, "Aftermath: a shader's debug information could not be written");
    }
}

/// What the dump says of the program that made it.
unsafe extern "C" fn on_description(add: AddDescription, _user: *mut c_void) {
    // SAFETY: the library's function, called on this thread before the
    // callback returns, as it asks.
    unsafe { add(KEY_APPLICATION, c"larp".as_ptr()) };
}

/// Each pipeline shader's Aftermath hash (`GFSDK_Aftermath_GetShaderHash`
/// of the code the host compiles) and the title's shader it came from:
/// what names a dump's running shaders ([`running_shaders`]).
static SHADERS: std::sync::Mutex<Option<(std::collections::HashMap<u64, String>, Option<std::fs::File>)>> =
    std::sync::Mutex::new(None);

/// Notes the shaders of a pipeline about to be made: per stage, the
/// title's stage and shader hash, whether it is the quad-mask variant, and
/// the code the host compiles. Each new hash also goes to
/// `shaders-<pid>.tsv` in the folder, for a dump read after the run.
pub(crate) fn note_shaders<'a>(stages: impl Iterator<Item = (&'a str, &'a str, bool, Option<&'a [u8]>)>) {
    let Some(lib) = LIB.get() else { return };
    let mut guard = SHADERS.lock().unwrap_or_else(|e| e.into_inner());
    let (known, file) = guard.get_or_insert_with(|| {
        let path = lib.folder.join(format!("shaders-{}.tsv", std::process::id()));
        let file = std::fs::File::create(&path)
            .inspect_err(|error| tracing::warn!(path = %path.display(), %error, "Aftermath: the shader list cannot be written"))
            .ok();
        (std::collections::HashMap::new(), file)
    });
    for (stage, title, quad, code) in stages {
        let Some(code) = code.filter(|c| !c.is_empty()) else { continue };
        let bytecode = D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() };
        let mut hash = 0u64;
        // SAFETY: the call as the header declares it, on code that lives
        // through it.
        if !ok(unsafe { (lib.shader_hash)(API, &bytecode, &mut hash) }) {
            continue;
        }
        if let std::collections::hash_map::Entry::Vacant(e) = known.entry(hash) {
            let what = format!("{stage} {title}{}", if quad { " (quad-mask variant)" } else { "" });
            if let Some(f) = file {
                use std::io::Write;
                let _ = writeln!(f, "{hash:#018x}\t{what}");
            }
            e.insert(what);
        }
    }
}

/// The binary hashes the decoder asked for (its running shaders), in order.
fn asked() -> std::sync::MutexGuard<'static, Vec<u64>> {
    static ASKED: std::sync::Mutex<Vec<u64>> = std::sync::Mutex::new(Vec::new());
    ASKED.lock().unwrap_or_else(|e| e.into_inner())
}

/// The decoder asks for a running shader's code by its hash: noted, and
/// no code handed over (the dump's JSON is then without line mapping).
unsafe extern "C" fn on_shader_lookup(hash: *const u64, _set: SetData, _user: *mut c_void) {
    if !hash.is_null() {
        // SAFETY: the decoder's hash, valid for this call.
        let hash = unsafe { *hash };
        let mut asked = asked();
        if !asked.contains(&hash) {
            asked.push(hash);
        }
    }
}

/// The shaders the decoder asked for, one line each, by the title's shader.
fn running_shaders() -> String {
    let asked = asked();
    let shaders = SHADERS.lock().unwrap_or_else(|e| e.into_inner());
    let known = shaders.as_ref().map(|(k, _)| k);
    if asked.is_empty() {
        return "no running shader in the dump (the card ran none, or the dump has no shader information)\n".into();
    }
    let mut text = String::new();
    for hash in asked.iter() {
        let what = known.and_then(|k| k.get(hash)).map_or(
            "not a title shader (the driver's, DLSS's or the layer's own)",
            String::as_str,
        );
        text.push_str(&format!("{hash:#018x} {what}\n"));
    }
    text
}

/// The markers' context handles, by host command list (kept with the
/// list, so that no other list is made at its address while it is here).
static LISTS: std::sync::Mutex<Vec<(ID3D12GraphicsCommandList, usize)>> = std::sync::Mutex::new(Vec::new());
/// Host lists opened, for the markers.
static OPENED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// A marker at the start of a host command list just opened for recording:
/// the frame, the list's own number, and whether it is the compute queue's
/// and its list behind (`side`). No data is copied: the marker is the
/// number itself ([`on_resolve_marker`] spells it out in a dump).
pub(crate) fn mark_list(list: &ID3D12GraphicsCommandList, side: usize, compute: bool) {
    if !markers_on() {
        return;
    }
    let Some(lib) = LIB.get() else { return };
    let handle = {
        let mut lists = LISTS.lock().unwrap_or_else(|e| e.into_inner());
        match lists.iter().find(|(l, _)| l == list) {
            Some(&(_, h)) => h,
            None => {
                let mut h = std::ptr::null_mut();
                // SAFETY: the call as the header declares it, on a list in
                // the recording state.
                if !ok(unsafe { (lib.context)(list.as_raw(), &mut h) }) || h.is_null() {
                    return;
                }
                lists.push((list.clone(), h as usize));
                h as usize
            }
        }
    };
    let n = OPENED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let code = marker_code(crate::frame::current(), n, compute, side);
    // SAFETY: the call as the header declares it; size 0 keeps the value
    // only, which no one reads as a pointer but [`on_resolve_marker`].
    unsafe { (lib.marker)(handle as *mut c_void, code as usize as *const c_void, 0) };
}

/// Spells out a marker of [`mark_list`] in the dump.
unsafe extern "C" fn on_resolve_marker(
    data: *const c_void,
    _size: u32,
    _user: *mut c_void,
    resolved: *mut *const c_void,
    resolved_size: *mut u32,
) {
    static TEXT: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
    let mut text = TEXT.lock().unwrap_or_else(|e| e.into_inner());
    *text = marker_text(data as usize as u64);
    // SAFETY: out pointers of the library's, valid for this call; the
    // text is copied before the next call (header: static memory is fine).
    unsafe {
        *resolved = text.as_ptr().cast();
        *resolved_size = text.len() as u32;
    }
}

/// A marker of [`mark_list`] as one number: the frame (40 bits), the list
/// opened (20 bits, wrapping), compute, the list behind, and the top bit,
/// so that it is never 0.
fn marker_code(frame: u64, n: u64, compute: bool, side: usize) -> u64 {
    ((frame & 0xFF_FFFF_FFFF) << 22) | ((n & 0xF_FFFF) << 2) | (u64::from(compute) << 1) | (side as u64 & 1) | (1 << 63)
}

/// A marker of [`marker_code`] spelled out.
fn marker_text(code: u64) -> String {
    format!(
        "frame {} host list #{} ({} queue{})",
        (code >> 22) & 0xFF_FFFF_FFFF,
        (code >> 2) & 0xF_FFFF,
        if code & 2 != 0 { "compute" } else { "direct" },
        if code & 1 != 0 { ", its list behind" } else { "" }
    )
}

#[cfg(test)]
mod tests {
    use super::{asked, marker_code, marker_text, running_shaders, SHADERS};

    #[test]
    fn a_marker_says_its_frame_list_and_queue() {
        assert_eq!(marker_text(marker_code(85833, 925412, false, 0)), "frame 85833 host list #925412 (direct queue)");
        assert_eq!(marker_text(marker_code(7, 3, true, 1)), "frame 7 host list #3 (compute queue, its list behind)");
        // The list number wraps at 20 bits and does not reach the frame.
        assert_eq!(marker_text(marker_code(5, (1 << 20) + 9, false, 0)), "frame 5 host list #9 (direct queue)");
        assert_ne!(marker_code(0, 0, false, 0), 0);
    }

    #[test]
    fn running_shaders_are_named_by_the_titles() {
        *SHADERS.lock().unwrap() = Some((std::iter::once((0xabcu64, "pixel 1234abcd".to_owned())).collect(), None));
        assert!(running_shaders().starts_with("no running shader"));
        asked().extend([0xabc, 0xdef]);
        let text = running_shaders();
        asked().clear();
        *SHADERS.lock().unwrap() = None;
        assert_eq!(
            text,
            "0x0000000000000abc pixel 1234abcd\n0x0000000000000def not a title shader (the driver's, DLSS's or the layer's own)\n"
        );
    }
}
