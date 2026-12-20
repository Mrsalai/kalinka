//! Apex Neural Rendering frame generation (ANR FG V.B20): a cross-vendor
//! neural frame generator through Apex Compute's `nvngx_dlssg.dll` D3D12 NGX
//! interface. Generates 1 to 3 frames to each of the title's (2x to 4x),
//! shown and paced by [`crate::dlssfg`].
//!
//! Loaded dynamically on demand from `LARP_ANR_PATH` (else `anr-fg` beside the
//! executable) only when `frame_generator = anr` is selected. Requires
//! `nr_fg.ini` beside `nvngx_dlssg.dll` so NVIDIA's own DLSS-G library is never
//! mistaken for ANR.
//!
//! Unlike NVIDIA's Streamline path, ANR FG does not replace the swap chain: it
//! evaluates directly onto `ID3D12GraphicsCommandList` into our output textures,
//! using the same depth, motion-vector, camera, and HUD-less inputs gathered by
//! [`crate::dlssfg`].

use std::collections::BTreeMap;
use std::ffi::{CStr, c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::{ID3D12GraphicsCommandList, ID3D12Resource};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM,
    DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT,
};
use windows::core::Interface;

const NGX_SUCCESS: u32 = 1;
const NGX_FAIL: u32 = 0xBAD0_0000;
const NGX_SDK_VERSION: u32 = 0x15;
const NGX_FEATURE_FRAME_GENERATION: u32 = 11;
const APP_ID: u64 = 0x564F_444B; // "VODK"

/// ANR FG V.B20 supported resolution bounds.
const MIN_WIDTH: u32 = 640;
const MIN_HEIGHT: u32 = 360;
const MAX_WIDTH: u32 = 7680;
const MAX_HEIGHT: u32 = 4320;

const IDENTITY: [[f32; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

type InitExtFn = unsafe extern "system" fn(u64, *const u16, *mut c_void, u32, *const c_void) -> u32;
type PopulateFn = unsafe extern "system" fn(*mut NgxParams) -> u32;
type CreateFeatureFn = unsafe extern "system" fn(*mut c_void, u32, *mut NgxParams, *mut *mut c_void) -> u32;
type EvaluateFeatureFn = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut NgxParams, *const c_void) -> u32;
type ReleaseFeatureFn = unsafe extern "system" fn(*mut c_void) -> u32;

struct Api {
    create: CreateFeatureFn,
    evaluate: EvaluateFeatureFn,
    release: ReleaseFeatureFn,
    max_generated: u32,
    folder: String,
    /// Serializes CreateFeature / EvaluateFeature / ReleaseFeature calls into the DLL.
    lock: Mutex<()>,
}

// SAFETY: function pointers into a permanently loaded DLL, serialized via `lock`.
unsafe impl Send for Api {}
unsafe impl Sync for Api {}

static API: OnceLock<Result<Api, String>> = OnceLock::new();

// ---------------------------------------------------------------------------
// MSVC-ABI `NVSDK_NGX_Parameter` implementation
// ---------------------------------------------------------------------------
//
// `nvngx_dlssg.dll` (ANR FG V.B20) does not export `AllocateParameters`; the
// host provides an `NVSDK_NGX_Parameter` object whose vtable follows MSVC's
// reverse-overload layout (matching `dlss.rs` `LAYOUTS[0]`):
//   0: Set(const char*, void*)
//   1: Set(const char*, ID3D12Resource*)
//   2: Set(const char*, ID3D11Resource*)
//   3: Set(const char*, int)
//   4: Set(const char*, unsigned int)
//   5: Set(const char*, double)
//   6: Set(const char*, float)
//   7: Set(const char*, unsigned long long)
//   8..15: corresponding Get(const char*, T*) -> NVSDK_NGX_Result
//   16: Reset()

#[derive(Clone, Copy)]
enum ParamValue {
    U64(u64),
    I32(i32),
    F64(f64),
    Ptr(*mut c_void),
}

// SAFETY: raw pointers stored in the map are D3D12 resources or matrix buffers
// whose lifetimes are managed by `Context` under `dlssfg`'s lock.
unsafe impl Send for ParamValue {}

#[repr(C)]
struct NgxVtable {
    set_ptr: unsafe extern "system" fn(*mut NgxParams, *const c_char, *mut c_void),
    set_d3d12: unsafe extern "system" fn(*mut NgxParams, *const c_char, *mut c_void),
    set_d3d11: unsafe extern "system" fn(*mut NgxParams, *const c_char, *mut c_void),
    set_i32: unsafe extern "system" fn(*mut NgxParams, *const c_char, i32),
    set_u32: unsafe extern "system" fn(*mut NgxParams, *const c_char, u32),
    set_f64: unsafe extern "system" fn(*mut NgxParams, *const c_char, f64),
    set_f32: unsafe extern "system" fn(*mut NgxParams, *const c_char, f32),
    set_u64: unsafe extern "system" fn(*mut NgxParams, *const c_char, u64),
    get_ptr: unsafe extern "system" fn(*const NgxParams, *const c_char, *mut *mut c_void) -> u32,
    get_d3d12: unsafe extern "system" fn(*const NgxParams, *const c_char, *mut *mut c_void) -> u32,
    get_d3d11: unsafe extern "system" fn(*const NgxParams, *const c_char, *mut *mut c_void) -> u32,
    get_i32: unsafe extern "system" fn(*const NgxParams, *const c_char, *mut i32) -> u32,
    get_u32: unsafe extern "system" fn(*const NgxParams, *const c_char, *mut u32) -> u32,
    get_f64: unsafe extern "system" fn(*const NgxParams, *const c_char, *mut f64) -> u32,
    get_f32: unsafe extern "system" fn(*const NgxParams, *const c_char, *mut f32) -> u32,
    get_u64: unsafe extern "system" fn(*const NgxParams, *const c_char, *mut u64) -> u32,
    reset: unsafe extern "system" fn(*mut NgxParams),
}

#[repr(C)]
struct NgxParams {
    vtable: *const NgxVtable,
    values: Mutex<BTreeMap<String, ParamValue>>,
}

// SAFETY: `vtable` points to a `'static` table and `values` is mutex-protected.
unsafe impl Send for NgxParams {}
unsafe impl Sync for NgxParams {}

static VTABLE: NgxVtable = NgxVtable {
    set_ptr: vt_set_ptr,
    set_d3d12: vt_set_ptr,
    set_d3d11: vt_set_ptr,
    set_i32: vt_set_i32,
    set_u32: vt_set_u32,
    set_f64: vt_set_f64,
    set_f32: vt_set_f32,
    set_u64: vt_set_u64,
    get_ptr: vt_get_ptr,
    get_d3d12: vt_get_ptr,
    get_d3d11: vt_get_ptr,
    get_i32: vt_get_i32,
    get_u32: vt_get_u32,
    get_f64: vt_get_f64,
    get_f32: vt_get_f32,
    get_u64: vt_get_u64,
    reset: vt_reset,
};

fn key_str(key: *const c_char) -> Option<String> {
    if key.is_null() {
        return None;
    }
    // SAFETY: NUL-terminated C string from NGX / caller.
    Some(unsafe { CStr::from_ptr(key) }.to_string_lossy().into_owned())
}

fn f64_to_u64_sat(d: f64) -> u64 {
    if !(d > 0.0) {
        0
    } else if d >= 18446744073709551616.0 {
        u64::MAX
    } else {
        d as u64
    }
}

impl NgxParams {
    fn new() -> Box<Self> {
        Box::new(Self { vtable: &VTABLE, values: Mutex::new(BTreeMap::new()) })
    }

    fn put(&self, key: &str, value: ParamValue) {
        let mut map = self.values.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(slot) = map.get_mut(key) {
            *slot = value;
        } else {
            map.insert(key.to_owned(), value);
        }
    }

    fn set_u32(&self, key: &str, value: u32) {
        self.put(key, ParamValue::U64(u64::from(value)));
    }

    fn set_u64(&self, key: &str, value: u64) {
        self.put(key, ParamValue::U64(value));
    }

    fn set_f32(&self, key: &str, value: f32) {
        self.put(key, ParamValue::F64(f64::from(value)));
    }

    fn set_ptr(&self, key: &str, value: *mut c_void) {
        self.put(key, ParamValue::Ptr(value));
    }

    fn lookup(&self, key: *const c_char) -> Option<ParamValue> {
        let k = key_str(key)?;
        let map = self.values.lock().unwrap_or_else(|e| e.into_inner());
        map.get(&k).copied()
    }

    fn get_u32(&self, key: &str) -> Option<u32> {
        let map = self.values.lock().unwrap_or_else(|e| e.into_inner());
        match *map.get(key)? {
            ParamValue::U64(n) => Some(n as u32),
            ParamValue::I32(i) => Some(i as u32),
            ParamValue::F64(d) => Some(f64_to_u64_sat(d) as u32),
            ParamValue::Ptr(_) => None,
        }
    }
}

unsafe extern "system" fn vt_set_ptr(this: *mut NgxParams, key: *const c_char, val: *mut c_void) {
    if !this.is_null() && let Some(k) = key_str(key) {
        // SAFETY: valid `NgxParams` pointer.
        unsafe { (*this).put(&k, ParamValue::Ptr(val)) };
    }
}

unsafe extern "system" fn vt_set_i32(this: *mut NgxParams, key: *const c_char, val: i32) {
    if !this.is_null() && let Some(k) = key_str(key) {
        // SAFETY: valid `NgxParams` pointer.
        unsafe { (*this).put(&k, ParamValue::I32(val)) };
    }
}

unsafe extern "system" fn vt_set_u32(this: *mut NgxParams, key: *const c_char, val: u32) {
    if !this.is_null() && let Some(k) = key_str(key) {
        // SAFETY: valid `NgxParams` pointer.
        unsafe { (*this).put(&k, ParamValue::U64(u64::from(val))) };
    }
}

unsafe extern "system" fn vt_set_f64(this: *mut NgxParams, key: *const c_char, val: f64) {
    if !this.is_null() && let Some(k) = key_str(key) {
        // SAFETY: valid `NgxParams` pointer.
        unsafe { (*this).put(&k, ParamValue::F64(val)) };
    }
}

unsafe extern "system" fn vt_set_f32(this: *mut NgxParams, key: *const c_char, val: f32) {
    if !this.is_null() && let Some(k) = key_str(key) {
        // SAFETY: valid `NgxParams` pointer.
        unsafe { (*this).put(&k, ParamValue::F64(f64::from(val))) };
    }
}

unsafe extern "system" fn vt_set_u64(this: *mut NgxParams, key: *const c_char, val: u64) {
    if !this.is_null() && let Some(k) = key_str(key) {
        // SAFETY: valid `NgxParams` pointer.
        unsafe { (*this).put(&k, ParamValue::U64(val)) };
    }
}

unsafe extern "system" fn vt_get_ptr(this: *const NgxParams, key: *const c_char, out: *mut *mut c_void) -> u32 {
    if this.is_null() || out.is_null() {
        return NGX_FAIL;
    }
    // SAFETY: valid `NgxParams` pointer.
    let Some(val) = (unsafe { (*this).lookup(key) }) else { return NGX_FAIL };
    let ptr = match val {
        ParamValue::Ptr(p) => p,
        ParamValue::U64(n) => n as usize as *mut c_void,
        ParamValue::I32(i) => i as u64 as usize as *mut c_void,
        ParamValue::F64(d) => f64_to_u64_sat(d) as usize as *mut c_void,
    };
    // SAFETY: caller-provided writable output pointer.
    unsafe { *out = ptr };
    NGX_SUCCESS
}

unsafe extern "system" fn vt_get_i32(this: *const NgxParams, key: *const c_char, out: *mut i32) -> u32 {
    if this.is_null() || out.is_null() {
        return NGX_FAIL;
    }
    // SAFETY: valid `NgxParams` pointer.
    let Some(val) = (unsafe { (*this).lookup(key) }) else { return NGX_FAIL };
    let v = match val {
        ParamValue::I32(i) => i,
        ParamValue::U64(n) => n as i32,
        ParamValue::F64(d) => f64_to_u64_sat(d) as i32,
        ParamValue::Ptr(_) => return NGX_FAIL,
    };
    // SAFETY: caller-provided writable output pointer.
    unsafe { *out = v };
    NGX_SUCCESS
}

unsafe extern "system" fn vt_get_u32(this: *const NgxParams, key: *const c_char, out: *mut u32) -> u32 {
    if this.is_null() || out.is_null() {
        return NGX_FAIL;
    }
    // SAFETY: valid `NgxParams` pointer.
    let Some(val) = (unsafe { (*this).lookup(key) }) else { return NGX_FAIL };
    let v = match val {
        ParamValue::U64(n) => n as u32,
        ParamValue::I32(i) => i as u32,
        ParamValue::F64(d) => f64_to_u64_sat(d) as u32,
        ParamValue::Ptr(_) => return NGX_FAIL,
    };
    // SAFETY: caller-provided writable output pointer.
    unsafe { *out = v };
    NGX_SUCCESS
}

unsafe extern "system" fn vt_get_f64(this: *const NgxParams, key: *const c_char, out: *mut f64) -> u32 {
    if this.is_null() || out.is_null() {
        return NGX_FAIL;
    }
    // SAFETY: valid `NgxParams` pointer.
    let Some(val) = (unsafe { (*this).lookup(key) }) else { return NGX_FAIL };
    let v = match val {
        ParamValue::F64(d) => d,
        ParamValue::I32(i) => f64::from(i),
        ParamValue::U64(n) => n as f64,
        ParamValue::Ptr(_) => return NGX_FAIL,
    };
    // SAFETY: caller-provided writable output pointer.
    unsafe { *out = v };
    NGX_SUCCESS
}

unsafe extern "system" fn vt_get_f32(this: *const NgxParams, key: *const c_char, out: *mut f32) -> u32 {
    if this.is_null() || out.is_null() {
        return NGX_FAIL;
    }
    // SAFETY: valid `NgxParams` pointer.
    let Some(val) = (unsafe { (*this).lookup(key) }) else { return NGX_FAIL };
    let v = match val {
        ParamValue::F64(d) => d as f32,
        ParamValue::I32(i) => i as f32,
        ParamValue::U64(n) => n as f32,
        ParamValue::Ptr(_) => return NGX_FAIL,
    };
    // SAFETY: caller-provided writable output pointer.
    unsafe { *out = v };
    NGX_SUCCESS
}

unsafe extern "system" fn vt_get_u64(this: *const NgxParams, key: *const c_char, out: *mut u64) -> u32 {
    if this.is_null() || out.is_null() {
        return NGX_FAIL;
    }
    // SAFETY: valid `NgxParams` pointer.
    let Some(val) = (unsafe { (*this).lookup(key) }) else { return NGX_FAIL };
    let v = match val {
        ParamValue::U64(n) => n,
        ParamValue::I32(i) => i as u64,
        ParamValue::F64(d) => f64_to_u64_sat(d),
        ParamValue::Ptr(_) => return NGX_FAIL,
    };
    // SAFETY: caller-provided writable output pointer.
    unsafe { *out = v };
    NGX_SUCCESS
}

unsafe extern "system" fn vt_reset(this: *mut NgxParams) {
    if !this.is_null() {
        // SAFETY: valid `NgxParams` pointer.
        unsafe { (*this).values.lock().unwrap_or_else(|e| e.into_inner()).clear() };
    }
}

// ---------------------------------------------------------------------------
// Runtime discovery & initialization
// ---------------------------------------------------------------------------

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn export(module: usize, name: &CStr) -> Result<usize, String> {
    use windows_sys::Win32::System::LibraryLoader::GetProcAddress;
    // SAFETY: a loaded module and NUL-terminated symbol name.
    match unsafe { GetProcAddress(module as _, name.as_ptr().cast()) } {
        Some(f) => Ok(f as usize),
        None => Err(format!("ANR nvngx_dlssg.dll lacks {}", name.to_string_lossy())),
    }
}

fn is_anr_dir(dir: &Path) -> bool {
    dir.join("nvngx_dlssg.dll").is_file() && dir.join("nr_fg.ini").is_file()
}

fn absolutize(p: PathBuf) -> PathBuf {
    if p.is_absolute() {
        p
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(p)
    } else {
        p
    }
}

fn find_folder() -> Result<PathBuf, String> {
    if let Ok(val) = std::env::var("LARP_ANR_PATH") {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            let p = absolutize(PathBuf::from(trimmed));
            if is_anr_dir(&p) {
                return Ok(p);
            }
            return Err(format!("LARP_ANR_PATH ({trimmed}) does not contain nvngx_dlssg.dll + nr_fg.ini"));
        }
    }
    let mut tried = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        let p = parent.join("anr-fg");
        if is_anr_dir(&p) {
            return Ok(p);
        }
        tried.push(p.display().to_string());
    }
    Err(format!(
        "no ANR FG runtime (nvngx_dlssg.dll + nr_fg.ini) in LARP_ANR_PATH or {}",
        if tried.is_empty() { "anr-fg\\".to_owned() } else { tried.join(", ") }
    ))
}

fn load() -> Result<Api, String> {
    use windows_sys::Win32::System::LibraryLoader::{LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW};
    let host = crate::host::host().ok_or("no host D3D12 device")?;
    let folder = find_folder()?;
    let dll = folder.join("nvngx_dlssg.dll");
    let dll_str = dll.to_string_lossy().into_owned();
    let folder_str = folder.to_string_lossy().into_owned();
    let w_dll = wide(&dll_str);
    // SAFETY: terminated absolute path; altered search path resolves side-by-side deps.
    let module = unsafe { LoadLibraryExW(w_dll.as_ptr(), std::ptr::null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH) };
    if module.is_null() {
        return Err(format!("could not load ANR runtime at {dll_str}"));
    }
    let module = module as usize;
    let init_ext: InitExtFn = unsafe { std::mem::transmute(export(module, c"NVSDK_NGX_D3D12_Init_Ext")?) };
    let populate: PopulateFn = unsafe { std::mem::transmute(export(module, c"NVSDK_NGX_D3D12_PopulateParameters_Impl")?) };
    let create: CreateFeatureFn = unsafe { std::mem::transmute(export(module, c"NVSDK_NGX_D3D12_CreateFeature")?) };
    let evaluate: EvaluateFeatureFn = unsafe { std::mem::transmute(export(module, c"NVSDK_NGX_D3D12_EvaluateFeature")?) };
    let release: ReleaseFeatureFn = unsafe { std::mem::transmute(export(module, c"NVSDK_NGX_D3D12_ReleaseFeature")?) };

    let w_data = wide(&folder_str);
    // SAFETY: live D3D12 device and NUL-terminated UTF-16 path.
    let rc = unsafe { init_ext(APP_ID, w_data.as_ptr(), host.device.as_raw(), NGX_SDK_VERSION, std::ptr::null()) };
    if rc != NGX_SUCCESS {
        return Err(format!("ANR NVSDK_NGX_D3D12_Init_Ext failed ({rc:#010x})"));
    }

    let mut caps = NgxParams::new();
    // SAFETY: initialized ANR runtime and valid MSVC-vtable `NgxParams`.
    let rc = unsafe { populate(caps.as_mut()) };
    if rc != NGX_SUCCESS {
        return Err(format!("ANR NVSDK_NGX_D3D12_PopulateParameters_Impl failed ({rc:#010x})"));
    }
    let max_generated = caps
        .get_u32("DLSSG.MultiFrameCountMax")
        .filter(|&n| (1..=5).contains(&n))
        .unwrap_or(1);

    tracing::info!(folder = %folder_str, max_generated, "ANR FG runtime initialized");
    Ok(Api { create, evaluate, release, max_generated, folder: folder_str, lock: Mutex::new(()) })
}

/// Initializes the ANR FG D3D12 runtime once per process. Returns the max
/// frames ANR can generate per real frame (1..=5), or why it is unavailable.
pub(crate) fn prepare() -> Result<u32, String> {
    match API.get_or_init(load) {
        Ok(api) => Ok(api.max_generated),
        Err(why) => Err(why.clone()),
    }
}

pub(crate) fn installed() -> bool {
    find_folder().is_ok()
}

pub(crate) fn folder() -> Option<&'static str> {
    API.get().and_then(|r| r.as_ref().ok()).map(|a| a.folder.as_str())
}

// ---------------------------------------------------------------------------
// Feature context & per-frame evaluation
// ---------------------------------------------------------------------------

fn supported_format(format: DXGI_FORMAT) -> bool {
    matches!(
        format,
        DXGI_FORMAT_R8G8B8A8_UNORM
            | DXGI_FORMAT_B8G8R8A8_UNORM
            | DXGI_FORMAT_R10G10B10A2_UNORM
            | DXGI_FORMAT_R16G16B16A16_FLOAT
    )
}

fn hdr_format(format: DXGI_FORMAT) -> bool {
    format == DXGI_FORMAT_R16G16B16A16_FLOAT
        || (format == DXGI_FORMAT_R10G10B10A2_UNORM && crate::hdr::hdr_active())
}

struct CameraMatrices {
    view_to_clip: [[f32; 4]; 4],
    clip_to_view: [[f32; 4]; 4],
    clip_to_prev_clip: [[f32; 4]; 4],
    prev_clip_to_clip: [[f32; 4]; 4],
}

/// An active ANR FG feature handle and its parameter map.
pub(crate) struct Context {
    handle: *mut c_void,
    params: Box<NgxParams>,
    matrices: Mutex<Box<CameraMatrices>>,
    size: [u32; 2],
    max_render: [u32; 2],
    next_frame_id: AtomicU64,
}

// SAFETY: accessed under `dlssfg`'s presenter lock and `Api::lock`.
unsafe impl Send for Context {}
unsafe impl Sync for Context {}

impl Drop for Context {
    fn drop(&mut self) {
        let Some(Ok(api)) = API.get() else { return };
        if self.handle.is_null() {
            return;
        }
        let _guard = api.lock.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: feature handle created by this API; all GPU lists using it have completed.
        let rc = unsafe { (api.release)(self.handle) };
        if rc != NGX_SUCCESS {
            tracing::warn!(code = format_args!("{rc:#010x}"), "ANR FG: ReleaseFeature returned error");
        }
    }
}

/// Inputs for one ANR FG real frame (`outputs.len()` generated frames, 1..=3).
pub(crate) struct Frame<'a> {
    pub depth: &'a ID3D12Resource,
    pub vectors: &'a ID3D12Resource,
    pub picture: &'a ID3D12Resource,
    pub outputs: &'a [ID3D12Resource],
    pub size: [u32; 2],
    pub format: DXGI_FORMAT,
    pub render: [u32; 2],
    pub vectors_size: [u32; 2],
    pub jitter: [f32; 2],
    pub vectors_scale: [f32; 2],
    pub depth_inverted: bool,
    pub vectors_jittered: bool,
    pub reset: bool,
    pub view_to_clip: [[f32; 4]; 4],
    pub clip_to_view: [[f32; 4]; 4],
    pub clip_to_prev_clip: [[f32; 4]; 4],
    pub prev_clip_to_clip: [[f32; 4]; 4],
    pub position: [f32; 3],
    pub up: [f32; 3],
    pub right: [f32; 3],
    pub forward: [f32; 3],
    pub near: f32,
    pub far: f32,
    pub fov: f32,
    pub aspect: f32,
}

fn dims(texture: &ID3D12Resource) -> [u32; 2] {
    // SAFETY: live D3D12 resource.
    let desc = unsafe { texture.GetDesc() };
    [u32::try_from(desc.Width).unwrap_or(u32::MAX), desc.Height]
}

impl Context {
    /// Creates an ANR FG feature on an open direct command list.
    pub(crate) fn make(
        list: &ID3D12GraphicsCommandList,
        size: [u32; 2],
        format: DXGI_FORMAT,
        render: [u32; 2],
    ) -> Result<Self, String> {
        let Some(Ok(api)) = API.get() else {
            return Err("ANR FG runtime is not initialized".to_owned());
        };
        if crate::descriptor::host::device_removed().is_some() {
            return Err("the host device is removed".to_owned());
        }
        let [w, h] = size;
        let [rw, rh] = render;
        if w < MIN_WIDTH || h < MIN_HEIGHT || w > MAX_WIDTH || h > MAX_HEIGHT {
            return Err(format!("ANR FG V.B20 requires {MIN_WIDTH}x{MIN_HEIGHT} through {MAX_WIDTH}x{MAX_HEIGHT} (got {w}x{h})"));
        }
        if rw == 0 || rh == 0 || rw > w || rh > h {
            return Err(format!("invalid render size {rw}x{rh} for {w}x{h} picture"));
        }
        if !supported_format(format) {
            return Err(format!("unsupported backbuffer format {}", format.0));
        }

        let mut params = NgxParams::new();
        params.set_u32("CreationNodeMask", 1);
        params.set_u32("VisibilityNodeMask", 1);
        params.set_u32("Width", w);
        params.set_u32("Height", h);
        params.set_u32("DLSSG.Width", w);
        params.set_u32("DLSSG.Height", h);
        params.set_u32("DLSSG.BackbufferFormat", format.0 as u32);
        params.set_u32("DLSSG.RenderWidth", rw);
        params.set_u32("DLSSG.RenderHeight", rh);
        params.set_u32("DLSSG.InternalWidth", rw);
        params.set_u32("DLSSG.InternalHeight", rh);
        params.set_u32("DLSSG.DynamicResolution", 1);
        params.set_u32("DLSSG.LiteCandidateBlendingEnabled", 1);
        params.set_u32("DLSSG.UserInterfaceRecompositionEnabled", 0);

        let mut handle: *mut c_void = std::ptr::null_mut();
        let rc = {
            let _guard = api.lock.lock().unwrap_or_else(|e| e.into_inner());
            // SAFETY: open command list, initialized ANR runtime, boxed stable `NgxParams`.
            unsafe { (api.create)(list.as_raw(), NGX_FEATURE_FRAME_GENERATION, params.as_mut(), &mut handle) }
        };
        if rc != NGX_SUCCESS || handle.is_null() {
            return Err(format!("ANR NVSDK_NGX_D3D12_CreateFeature failed ({rc:#010x})"));
        }

        Ok(Self {
            handle,
            params,
            matrices: Mutex::new(Box::new(CameraMatrices {
                view_to_clip: IDENTITY,
                clip_to_view: IDENTITY,
                clip_to_prev_clip: IDENTITY,
                prev_clip_to_clip: IDENTITY,
            })),
            size,
            max_render: render,
            next_frame_id: AtomicU64::new(1),
        })
    }

    /// Records ANR FG evaluation for `f.outputs.len()` intermediate frames on `list`.
    pub(crate) fn generate(&self, list: &ID3D12GraphicsCommandList, f: &Frame<'_>) -> Result<(), String> {
        let Some(Ok(api)) = API.get() else {
            return Err("ANR FG runtime is not initialized".to_owned());
        };
        if crate::descriptor::host::device_removed().is_some() {
            return Err("the host device is removed".to_owned());
        }
        let count = f.outputs.len() as u32;
        if count == 0 || count > api.max_generated {
            return Err(format!("invalid generated frame count {count} (max {})", api.max_generated));
        }
        if f.size != self.size || dims(f.picture) != self.size {
            return Err(format!("picture size {:?} does not match context {:?}", f.size, self.size));
        }
        if f.render[0] == 0 || f.render[1] == 0 || f.render[0] > self.max_render[0] || f.render[1] > self.max_render[1] {
            return Err(format!("render size {:?} exceeds context max {:?}", f.render, self.max_render));
        }
        let depth_dims = dims(f.depth);
        let mv_dims = dims(f.vectors);
        if f.render[0] > depth_dims[0] || f.render[1] > depth_dims[1]
            || f.vectors_size[0] > mv_dims[0] || f.vectors_size[1] > mv_dims[1]
        {
            return Err("depth or motion vector texture smaller than active rect".to_owned());
        }
        for out in f.outputs {
            if dims(out) != self.size {
                return Err("output texture size does not match context".to_owned());
            }
        }

        let frame_id = self.next_frame_id.fetch_add(1, Relaxed);
        let _guard = api.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut mats = self.matrices.lock().unwrap_or_else(|e| e.into_inner());
        mats.view_to_clip = f.view_to_clip;
        mats.clip_to_view = f.clip_to_view;
        mats.clip_to_prev_clip = f.clip_to_prev_clip;
        mats.prev_clip_to_clip = f.prev_clip_to_clip;

        let p = &self.params;
        let pic = f.picture.as_raw();
        p.set_ptr("DLSSG.Backbuffer", pic);
        p.set_ptr("DLSSG.HUDLess", pic);
        p.set_ptr("DLSSG.Depth", f.depth.as_raw());
        p.set_ptr("DLSSG.MVecs", f.vectors.as_raw());
        p.set_u32("DLSSG.MultiFrameCount", count);
        p.set_u64("DLSSG.BackbufferFrameID", frame_id);
        p.set_u32("DLSSG.Reset", u32::from(f.reset));

        p.set_ptr("DLSSG.CameraViewToClip", std::ptr::from_ref(&mats.view_to_clip).cast_mut().cast());
        p.set_ptr("DLSSG.ClipToCameraView", std::ptr::from_ref(&mats.clip_to_view).cast_mut().cast());
        p.set_ptr("DLSSG.ClipToLensClip", std::ptr::from_ref(&IDENTITY).cast_mut().cast());
        p.set_ptr("DLSSG.ClipToPrevClip", std::ptr::from_ref(&mats.clip_to_prev_clip).cast_mut().cast());
        p.set_ptr("DLSSG.PrevClipToClip", std::ptr::from_ref(&mats.prev_clip_to_clip).cast_mut().cast());

        // ANR consumes pixel-space motion scales (same convention as FSR / nr-record FORMAT.md).
        let mv_scale = |v: f32| if v == 0.0 || !v.is_finite() { 1.0 } else { v };
        p.set_f32("DLSSG.MvecScaleX", mv_scale(f.vectors_scale[0]));
        p.set_f32("DLSSG.MvecScaleY", mv_scale(f.vectors_scale[1]));
        p.set_f32("DLSSG.JitterOffsetX", f.jitter[0]);
        p.set_f32("DLSSG.JitterOffsetY", f.jitter[1]);
        p.set_f32("DLSSG.CameraPinholeOffsetX", 0.0);
        p.set_f32("DLSSG.CameraPinholeOffsetY", 0.0);

        p.set_f32("DLSSG.CameraPosX", f.position[0]);
        p.set_f32("DLSSG.CameraPosY", f.position[1]);
        p.set_f32("DLSSG.CameraPosZ", f.position[2]);
        p.set_f32("DLSSG.CameraUpX", f.up[0]);
        p.set_f32("DLSSG.CameraUpY", f.up[1]);
        p.set_f32("DLSSG.CameraUpZ", f.up[2]);
        p.set_f32("DLSSG.CameraRightX", f.right[0]);
        p.set_f32("DLSSG.CameraRightY", f.right[1]);
        p.set_f32("DLSSG.CameraRightZ", f.right[2]);
        p.set_f32("DLSSG.CameraFwdX", f.forward[0]);
        p.set_f32("DLSSG.CameraFwdY", f.forward[1]);
        p.set_f32("DLSSG.CameraFwdZ", f.forward[2]);
        p.set_f32("DLSSG.CameraNear", f.near);
        p.set_f32("DLSSG.CameraFar", f.far);
        p.set_f32("DLSSG.CameraFOV", f.fov);
        p.set_f32("DLSSG.CameraAspectRatio", f.aspect);

        p.set_u32("DLSSG.ColorBuffersHDR", u32::from(hdr_format(f.format)));
        p.set_u32("DLSSG.DepthInverted", u32::from(f.depth_inverted));
        p.set_u32("DLSSG.CameraMotionIncluded", 1);
        p.set_u32("DLSSG.NotRenderingGameFrames", 0);
        p.set_u32("DLSSG.OrthoProjection", 0);
        p.set_u32("DLSSG.MvecDilated", 0);
        p.set_u32("DLSSG.MvecJittered", u32::from(f.vectors_jittered));
        p.set_f32("DLSSG.MvecInvalidValue", f32::MAX);
        p.set_f32("DLSSG.MinRelativeLinearDepthObjectSeparation", 40.0);
        p.set_u32("DLSSG.MenuDetectionEnabled", 0);

        for (bx, by, bw, bh, w, h) in [
            ("DLSSG.InputBackbufferSubrectBaseX", "DLSSG.InputBackbufferSubrectBaseY", "DLSSG.InputBackbufferSubrectWidth", "DLSSG.InputBackbufferSubrectHeight", f.size[0], f.size[1]),
            ("DLSSG.BackbufferSubrectBaseX", "DLSSG.BackbufferSubrectBaseY", "DLSSG.BackbufferSubrectWidth", "DLSSG.BackbufferSubrectHeight", f.size[0], f.size[1]),
            ("DLSSG.HUDLessSubrectBaseX", "DLSSG.HUDLessSubrectBaseY", "DLSSG.HUDLessSubrectWidth", "DLSSG.HUDLessSubrectHeight", f.size[0], f.size[1]),
            ("DLSSG.OutputInterpolatedSubrectBaseX", "DLSSG.OutputInterpolatedSubrectBaseY", "DLSSG.OutputInterpolatedSubrectWidth", "DLSSG.OutputInterpolatedSubrectHeight", f.size[0], f.size[1]),
            ("DLSSG.DepthSubrectBaseX", "DLSSG.DepthSubrectBaseY", "DLSSG.DepthSubrectWidth", "DLSSG.DepthSubrectHeight", f.render[0], f.render[1]),
            ("DLSSG.MVecsSubrectBaseX", "DLSSG.MVecsSubrectBaseY", "DLSSG.MVecsSubrectWidth", "DLSSG.MVecsSubrectHeight", f.vectors_size[0], f.vectors_size[1]),
        ] {
            p.set_u32(bx, 0);
            p.set_u32(by, 0);
            p.set_u32(bw, w);
            p.set_u32(bh, h);
        }

        let params_ptr = std::ptr::from_ref(p.as_ref()).cast_mut();
        for (i, out) in f.outputs.iter().enumerate() {
            p.set_ptr("DLSSG.OutputInterpolated", out.as_raw());
            p.set_u32("DLSSG.MultiFrameIndex", i as u32 + 1);
            // SAFETY: open command list, live feature handle, valid parameters and matrices held under lock.
            let rc = unsafe { (api.evaluate)(list.as_raw(), self.handle, params_ptr, std::ptr::null()) };
            if rc != NGX_SUCCESS {
                return Err(format!("ANR EvaluateFeature[{}/{}] failed ({rc:#010x})", i + 1, count));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ngx_params_msvc_vtable_roundtrips_values() {
        let mut p = NgxParams::new();
        let raw: *mut NgxParams = p.as_mut();
        unsafe {
            let vt = &*(*raw).vtable;
            (vt.set_i32)(raw, c"DLSSG.Reset".as_ptr(), 1);
            (vt.set_u32)(raw, c"DLSSG.MultiFrameCountMax".as_ptr(), 5);
            (vt.set_f32)(raw, c"DLSSG.CameraFOV".as_ptr(), 1.25);
            let dummy = 0x1234_5678usize as *mut c_void;
            (vt.set_d3d12)(raw, c"DLSSG.Backbuffer".as_ptr(), dummy);

            let mut u = 0u32;
            assert_eq!((vt.get_u32)(raw, c"DLSSG.MultiFrameCountMax".as_ptr(), &mut u), NGX_SUCCESS);
            assert_eq!(u, 5);
            assert_eq!((vt.get_u32)(raw, c"DLSSG.Reset".as_ptr(), &mut u), NGX_SUCCESS);
            assert_eq!(u, 1);

            let mut f = 0.0f32;
            assert_eq!((vt.get_f32)(raw, c"DLSSG.CameraFOV".as_ptr(), &mut f), NGX_SUCCESS);
            assert!((f - 1.25).abs() < 1e-6);

            let mut got = std::ptr::null_mut();
            assert_eq!((vt.get_d3d12)(raw, c"DLSSG.Backbuffer".as_ptr(), &mut got), NGX_SUCCESS);
            assert_eq!(got, dummy);

            assert_eq!((vt.get_u32)(raw, c"Missing".as_ptr(), &mut u), NGX_FAIL);
            (vt.reset)(raw);
            assert_eq!((vt.get_u32)(raw, c"DLSSG.MultiFrameCountMax".as_ptr(), &mut u), NGX_FAIL);
        }
    }
}
