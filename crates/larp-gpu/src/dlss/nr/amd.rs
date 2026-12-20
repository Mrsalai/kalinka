//! Neural rendering on Radeon RX 7000 and RX 9000 cards: the DLSS 5 network
//! run by `vodka_nr.dll` on the output of FSR ([`crate::fsr`]) or XeSS
//! ([`crate::xess`]). Experimental and off by default.
//!
//! Adapted from VGLALALA/vodka-rdna (0f7de3d to f6ac979). `vodka_nr.dll` is
//! that project's C ABI over DLSSNR-AMD's D3D12 backend (mochizuki0323, MIT),
//! built and released by it with its licences; nothing of NVIDIA's is in it.
//! The layouts below follow its `native/nr/vodka_nr.h` and change with
//! [`ABI`].
//!
//! The NVIDIA path ([`super`]) evaluates NGX at the title's present. This
//! one runs where the upscaler's dispatch stands, on its output in place,
//! with the same depth, motion vectors and exposure the upscaler read. Both
//! take the `neural_rendering` and `neural_rendering_scale` settings; this
//! path also takes `neural_reuse`. The host adapter's vendor picks one
//! ([`host`]).
//!
//! The library is loaded only once neural rendering is asked for, on a
//! thread of its own, from the folder `LARP_NR_PATH` names, else `nr\`
//! beside the program. No model ships: the player makes it from their own
//! nvngx_dlssnr.dll with `dlssnr_extract_model.exe` (the launcher runs it).
//! A frame the library cannot run on stays as the upscaler made it.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, OnceLock};

use windows::Win32::Graphics::Direct3D12::ID3D12Device;
use windows::core::Interface;

use crate::object::This;

/// The library's file name.
const LIBRARY: &str = "vodka_nr.dll";
/// `VNR_ABI`.
const ABI: u32 = 3;
/// The model files the library takes, newest first. One is enough.
const MODELS: [&str; 2] = ["CC_SMALL_FP8.bin", "CC_SILVER_AARDWOLD.bin"];
/// The smallest network size the library runs, each side as a part of
/// the output's.
const MIN_SCALE: f32 = 0.5;

/// `VnrFrame`.
#[repr(C)]
struct Frame {
    size: u32,
    flags: u32,
    list: *mut c_void,
    output: *mut c_void,
    depth: *mut c_void,
    motion: *mut c_void,
    exposure: *mut c_void,
    width: u32,
    height: u32,
    motion_w: u32,
    motion_h: u32,
    depth_w: u32,
    depth_h: u32,
    motion_scale_x: f32,
    motion_scale_y: f32,
    pre_exposure: f32,
    reuse_frames: u32,
    scale: f32,
    style: u32,
    intensity: f32,
    local_structure: f32,
    local_tone: f32,
    skin_structure: f32,
    automatic_mask: u32,
    reserved: u32,
}

/// `VnrStatus`.
#[repr(C)]
struct Status {
    size: u32,
    building: u32,
    gpu_ms: f32,
    reserved: u32,
    vram_bytes: u64,
    network: [u8; 64],
    why: [u8; 256],
}

impl Status {
    fn empty() -> Status {
        Status {
            size: size_of::<Status>() as u32,
            building: 0,
            gpu_ms: 0.0,
            reserved: 0,
            vram_bytes: 0,
            network: [0; 64],
            why: [0; 256],
        }
    }
}

type Create = unsafe extern "C" fn(*mut c_void) -> u32;
type Record = unsafe extern "C" fn(*const Frame, *mut u64) -> u32;
type FrameDone = unsafe extern "C" fn(u64);
type GetStatus = unsafe extern "C" fn(*mut Status);
type Release = unsafe extern "C" fn() -> u32;

/// The library's calls. It locks for itself.
struct Api {
    record: Record,
    frame_done: FrameDone,
    status: GetStatus,
    release: Release,
}

static API: OnceLock<Api> = OnceLock::new();

static ASKED: AtomicBool = AtomicBool::new(false);
static REUSE: AtomicU32 = AtomicU32::new(0);
static SCALE: AtomicU32 = AtomicU32::new(1.0_f32.to_bits());
/// Turned on, or another scale or reuse count chosen: what the library
/// holds goes, with any refusal it or [`STOPPED`] holds on to, before the
/// next frame.
static RESTART: AtomicBool = AtomicBool::new(false);
/// The library has been given frames since it last let go of everything.
static HOLDS: AtomicBool = AtomicBool::new(false);
/// The network that runs has been named in the log since then.
static NAMED: AtomicBool = AtomicBool::new(false);

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// This backend serves the host adapter: an AMD card. Before the host
/// device is made, no adapter is chosen and the NVIDIA path answers.
pub(crate) fn host() -> bool {
    crate::vendor::policy().vendor == crate::vendor::Vendor::Amd
}

/// Turns it on or off ([`super::ask`]).
pub(super) fn ask(on: bool) {
    if !ASKED.swap(on, Relaxed) && on {
        RESTART.store(true, Relaxed);
    }
}

fn asked() -> bool {
    ASKED.load(Relaxed)
}

/// Frames rebuilt along the motion vectors after each one the network runs
/// on, 0 to 3 ([`super::ask_reuse`]).
pub(super) fn ask_reuse(frames: u32) {
    let clamped = reuse_in_range(frames);
    if REUSE.swap(clamped, Relaxed) != clamped {
        RESTART.store(true, Relaxed);
    }
}

fn reuse_in_range(frames: u32) -> u32 {
    frames.min(3)
}

/// The network's size as a part of the output's ([`super::ask_scale`]).
/// The library runs at 50% to 100%: 25% runs at 50%.
pub(super) fn ask_scale(scale: f32) {
    let bits = scale_in_range(scale).to_bits();
    if SCALE.swap(bits, Relaxed) != bits {
        RESTART.store(true, Relaxed);
    }
}

fn scale_in_range(scale: f32) -> f32 {
    if scale.is_nan() {
        1.0
    } else {
        scale.clamp(MIN_SCALE, 1.0)
    }
}

/// It takes card memory: it runs, or has not let go of it yet
/// (`crate::cardmem`).
pub(crate) fn holds() -> bool {
    HOLDS.load(Relaxed) || (asked() && API.get().is_some())
}

/// Whether the card can run the network, else why not. A card the
/// library does not know is refused by its own check.
fn supported(vendor: crate::vendor::Vendor, device: u32) -> Result<(), String> {
    if vendor != crate::vendor::Vendor::Amd {
        return Err("Needs an AMD Radeon RX 7000 or RX 9000 card".to_owned());
    }
    if larp_shader::emit::rdna2_device(device) {
        return Err("Needs an RX 7000 or RX 9000 card, not RX 6000".to_owned());
    }
    Ok(())
}

fn folder() -> Result<PathBuf, String> {
    if let Some(folder) = std::env::var_os("LARP_NR_PATH").filter(|p| !p.is_empty()) {
        return Ok(folder.into());
    }
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    Ok(program
        .parent()
        .ok_or("The program has no folder")?
        .join("nr"))
}

/// Whether `folder` holds the library and a model, else what is missing,
/// what to do first: the F10 row shows the start.
fn check_folder(folder: &Path) -> Result<(), String> {
    if !folder.join(LIBRARY).is_file() {
        return Err(format!(
            "No {LIBRARY}: get it in the launcher's System page ({})",
            folder.display()
        ));
    }
    let data = folder.join("dlssnr-amd");
    if MODELS.iter().any(|model| data.join(model).is_file()) {
        return Ok(());
    }
    Err(format!(
        "No model: extract it from your own nvngx_dlssnr.dll in the launcher (no {} in {})",
        MODELS[0],
        data.display()
    ))
}

fn export(module: usize, name: &std::ffi::CStr) -> Result<usize, String> {
    use windows_sys::Win32::System::LibraryLoader::GetProcAddress;
    // SAFETY: a loaded module and a terminated name.
    match unsafe { GetProcAddress(module as _, name.as_ptr().cast()) } {
        Some(f) => Ok(f as usize),
        None => Err(format!("{LIBRARY} has no {}", name.to_string_lossy())),
    }
}

/// Loads the library once the host device is made. Ok: its path; Err: why
/// it is not used. Calling again returns the first answer, but for a
/// missing file, which is looked for again, so a model made while the
/// title runs is found.
fn prepare() -> Result<String, String> {
    static ANSWER: OnceLock<Result<String, String>> = OnceLock::new();
    if let Some(answer) = ANSWER.get() {
        return answer.clone();
    }
    let device = &crate::host::host()
        .ok_or("No host D3D12 device yet")?
        .device;
    let policy = crate::vendor::policy();
    supported(policy.vendor, policy.device_id)?;
    let folder = folder()?;
    check_folder(&folder)?;
    ANSWER.get_or_init(|| load(device, &folder)).clone()
}

/// Where loading the library stands. It is loaded on a thread of its own:
/// what asks for it are the title's render thread and the menu, which the
/// load (the library and its check of the device) would hold up.
#[derive(Debug)]
enum Loader {
    Idle,
    Loading,
    Loaded,
    /// Why not. `files`: the library or the model was not there.
    Missing {
        why: String,
        files: bool,
    },
}

static LOADER: Mutex<Loader> = Mutex::new(Loader::Idle);

impl Loader {
    /// Whether to load now: nothing was tried yet, or files that were
    /// missing are `there`. True once: the load is then under way.
    fn begin(&mut self, there: impl FnOnce() -> bool) -> bool {
        let start = match self {
            Loader::Idle => true,
            Loader::Missing { files: true, .. } => there(),
            _ => false,
        };
        if start {
            *self = Loader::Loading;
        }
        start
    }

    fn ended(&mut self, result: Result<(), String>, files: bool) {
        *self = match result {
            Ok(()) => Loader::Loaded,
            Err(why) => Loader::Missing { why, files },
        };
    }

    /// Asked for anew: a load that failed may be tried again.
    fn again(&mut self) {
        if let Loader::Missing { .. } = self {
            *self = Loader::Idle;
        }
    }

    fn why(&self) -> &str {
        match self {
            Loader::Idle | Loader::Loading => "Loading vodka_nr.dll.",
            Loader::Loaded => "",
            Loader::Missing { why, .. } => why,
        }
    }
}

/// Loads the library on its own thread where that is due, and says why it
/// is not there. `look`: whether to look again for files that were missing.
fn load_aside(look: bool) -> String {
    let files = || folder().and_then(|folder| check_folder(&folder)).is_ok();
    let mut loader = held(&LOADER);
    if loader.begin(|| look && files()) {
        let load = move || {
            let result = prepare();
            match &result {
                Ok(path) => tracing::info!(path, "AMD neural rendering: the library is loaded"),
                Err(why) => tracing::warn!(why, "AMD neural rendering: not available"),
            }
            let missing = !files();
            held(&LOADER).ended(result.map(drop), missing);
        };
        if let Err(e) = std::thread::Builder::new()
            .name("larp neural rendering".into())
            .spawn(load)
        {
            loader.ended(Err(format!("No thread to load it on: {e}")), false);
        }
    }
    loader.why().to_owned()
}

fn load(device: &ID3D12Device, folder: &Path) -> Result<String, String> {
    use windows_sys::Win32::System::LibraryLoader::{
        LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW,
    };
    let path = folder.join(LIBRARY);
    let wide: Vec<u16> = std::os::windows::ffi::OsStrExt::encode_wide(path.as_os_str())
        .chain(Some(0))
        .collect();
    // SAFETY: a terminated absolute path.
    let module = unsafe {
        LoadLibraryExW(
            wide.as_ptr(),
            std::ptr::null_mut(),
            LOAD_WITH_ALTERED_SEARCH_PATH,
        )
    };
    if module.is_null() {
        return Err(format!(
            "{} did not load: {}",
            path.display(),
            std::io::Error::last_os_error()
        ));
    }
    let module = module as usize;
    // SAFETY: the library's exports, of these signatures (`vodka_nr.h`).
    let (abi, create, api) = unsafe {
        (
            std::mem::transmute::<usize, unsafe extern "C" fn() -> u32>(export(
                module, c"vnr_abi",
            )?),
            std::mem::transmute::<usize, Create>(export(module, c"vnr_create")?),
            Api {
                record: std::mem::transmute::<usize, Record>(export(module, c"vnr_record")?),
                frame_done: std::mem::transmute::<usize, FrameDone>(export(
                    module,
                    c"vnr_frame_done",
                )?),
                status: std::mem::transmute::<usize, GetStatus>(export(module, c"vnr_status")?),
                release: std::mem::transmute::<usize, Release>(export(module, c"vnr_release")?),
            },
        )
    };
    // SAFETY: takes nothing.
    let made_for = unsafe { abi() };
    if made_for != ABI {
        return Err(format!(
            "{LIBRARY} is for another VODKA version (ABI {made_for}, not {ABI}): update it"
        ));
    }
    // SAFETY: the live host device, which the library keeps a reference to.
    let code = unsafe { create(device.as_raw()) };
    if code != 0 {
        return Err(format!(
            "{LIBRARY} refused the device ({code}): {}",
            text(&read_status(&api).why)
        ));
    }
    let _ = API.set(api);
    Ok(path.display().to_string())
}

fn read_status(api: &Api) -> Status {
    let mut status = Status::empty();
    // SAFETY: a status of the size it says.
    unsafe { (api.status)(&mut status) };
    status
}

fn text(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

/// Why a frame did not run, without the library's route names and what it
/// did with the frame.
fn cause(why: &str) -> &str {
    let mut cause = why;
    for prefix in [
        "not run (the Vulkan bridge, latched): ",
        "not run (the Vulkan bridge): ",
        "not run yet: ",
        "the RenoDX route: ",
        "the network: ",
    ] {
        cause = cause.strip_prefix(prefix).unwrap_or(cause);
    }
    cause.split(" (frames pass through").next().unwrap_or(cause)
}

fn scale_name(scale: f32) -> String {
    format!("{:.0}% resolution", scale * 100.0)
}

fn line(status: &Status, scale: f32) -> String {
    let why = text(&status.why);
    if status.building != 0 {
        "Building the network.".to_owned()
    } else if !why.is_empty() {
        format!("Not running: {}", cause(&why))
    } else if status.network[0] == 0 {
        "Waiting for a frame from FSR or XeSS.".to_owned()
    } else {
        format!(
            "Active at {} on AMD. {:.1} ms, {} MB.",
            scale_name(scale),
            status.gpu_ms,
            status.vram_bytes >> 20
        )
    }
}

/// The F10 row ([`super::status`]): empty while it is off.
pub(super) fn status() -> String {
    if !asked() {
        return String::new();
    }
    if STOPPED.load(Relaxed) {
        return "Stopped after repeated refusals. Turn it off and on to retry.".to_owned();
    }
    match API.get() {
        Some(api) => line(&read_status(api), f32::from_bits(SCALE.load(Relaxed))),
        None => load_aside(true),
    }
}

/// `vnr_record`'s results: it ran; it is not ready yet; it cannot run.
/// The last two leave the picture as it was.
const RAN: u32 = 0;
#[cfg(test)]
const WAITING: u32 = 1;
const FAILED: u32 = 2;

/// `VnrFrame::flags`.
const HDR: u32 = 1;
const DEPTH_INVERTED: u32 = 2;
const RESET: u32 = 4;
const AUTO_EXPOSURE: u32 = 8;

/// Frames in a row the library refuses before it is asked no more.
const GIVE_UP_AFTER: u32 = 300;

/// One upscaler dispatch's host resources, all on its list already.
pub(crate) struct Inputs {
    pub output: *mut c_void,
    pub depth: *mut c_void,
    pub vectors: *mut c_void,
    /// Null where the title gives none.
    pub exposure: *mut c_void,
    pub render: [u32; 2],
    pub upscale: [u32; 2],
    /// What brings a vector to pixels of its own extent.
    pub vectors_scale: [f32; 2],
    pub pre_exposure: f32,
    pub reset: bool,
    pub hdr: bool,
    pub auto_exposure: bool,
    pub depth_inverted: bool,
    pub vectors_at_output: bool,
}

/// A resource as the title names it, and the legacy state it is in.
#[derive(Clone, Copy)]
pub(crate) struct Named {
    pub resource: This,
    pub state: u32,
}

/// What goes through the common state for the library, with the state it
/// comes from: the title's output and exposure, where there is a host copy
/// and the layer's barriers drive it.
fn crossing(
    inputs: &Inputs,
    output: Named,
    exposure: Named,
    driven: impl Fn(This) -> bool,
) -> Vec<(usize, u32)> {
    [(output, inputs.output), (exposure, inputs.exposure)]
        .into_iter()
        .filter(|(named, host)| {
            !named.resource.is_null() && !host.is_null() && driven(named.resource)
        })
        .map(|(named, _)| (named.resource as usize, named.state))
        .collect()
}

/// After an upscaler's dispatch, while every input is still as it read it:
/// runs the network on the output when it is asked for. The library
/// records legacy barriers of the output and the exposure, which go through
/// the common state for it, the one the title's enhanced barriers and the
/// library's legacy ones may both name. True when anything was recorded:
/// the caller sets the list's state again
/// ([`crate::draw::State::after_foreign`]).
pub(crate) fn after_upscaler(
    list: &crate::host::HostList,
    output: Named,
    exposure: Named,
    mut inputs: Inputs,
) -> bool {
    if !wanted() {
        return false;
    }
    let driven = |resource: This| crate::resource::host_side(resource).is_some();
    if exposure.resource.is_null() || !driven(exposure.resource) {
        inputs.exposure = std::ptr::null_mut();
    }
    let crossing = crossing(&inputs, output, exposure, driven);
    for &(resource, state) in &crossing {
        crate::barriers::title_transition(list, resource, u32::MAX, state, 0);
    }
    record(list, &inputs);
    for &(resource, state) in &crossing {
        crate::barriers::title_transition(list, resource, u32::MAX, 0, state);
    }
    true
}

/// `stale`: the network did not run on the frame before, so what it kept
/// of the past is not this frame's.
fn frame_of(list: *mut c_void, i: &Inputs, stale: bool, scale: f32, reuse: u32) -> Frame {
    let vectors = if i.vectors_at_output {
        i.upscale
    } else {
        i.render
    };
    let part = |axis: usize| {
        let scale = if i.vectors_scale[axis] == 0.0 {
            1.0
        } else {
            i.vectors_scale[axis]
        };
        scale / vectors[axis].max(1) as f32
    };
    let flag = |on: bool, bit: u32| if on { bit } else { 0 };
    Frame {
        size: size_of::<Frame>() as u32,
        flags: flag(i.hdr, HDR)
            | flag(i.depth_inverted, DEPTH_INVERTED)
            | flag(i.reset || stale, RESET)
            | flag(i.auto_exposure || i.exposure.is_null(), AUTO_EXPOSURE),
        list,
        output: i.output,
        depth: i.depth,
        motion: i.vectors,
        exposure: i.exposure,
        width: i.upscale[0],
        height: i.upscale[1],
        motion_w: vectors[0],
        motion_h: vectors[1],
        depth_w: i.render[0],
        depth_h: i.render[1],
        motion_scale_x: part(0),
        motion_scale_y: part(1),
        pre_exposure: if i.pre_exposure.is_finite() && i.pre_exposure > 0.0 {
            i.pre_exposure
        } else {
            1.0
        },
        // Frame reuse count; look parameters stay at the network's defaults.
        reuse_frames: reuse,
        scale,
        style: 0,
        intensity: 1.0,
        local_structure: 1.0,
        local_tone: 1.0,
        skin_structure: -1.0,
        automatic_mask: 0,
        reserved: 0,
    }
}

/// How the frames before went.
#[derive(Default)]
struct Run {
    ran_last: bool,
    refused: u32,
}

impl Run {
    fn stale(&self) -> bool {
        !self.ran_last
    }

    /// A frame ended with `result`. True when it is time to give up.
    fn ended(&mut self, result: u32) -> bool {
        self.ran_last = result == RAN;
        self.refused = if result == FAILED {
            self.refused + 1
        } else {
            0
        };
        self.refused >= GIVE_UP_AFTER
    }
}

static RUN: Mutex<Run> = Mutex::new(Run {
    ran_last: false,
    refused: 0,
});
/// Given up on, until it is turned off and on again or the scale changes.
static STOPPED: AtomicBool = AtomicBool::new(false);

/// Held by the list the network was recorded into, which lets go of it
/// once it has run or was dropped: the library may then free what it used.
struct Done(u64);

impl Drop for Done {
    fn drop(&mut self) {
        if let Some(api) = API.get() {
            // SAFETY: a token the library gave, returned once.
            unsafe { (api.frame_done)(self.0) };
        }
    }
}

/// Whether this frame is to be given to [`record`]. Asked once a frame, on
/// or off. Off, the library lets go of its card memory.
fn wanted() -> bool {
    if !asked() && !RESTART.load(Relaxed) && !HOLDS.load(Relaxed) {
        return false;
    }
    let mut run = held(&RUN);
    let restart = RESTART.swap(false, Relaxed);
    if restart {
        STOPPED.store(false, Relaxed);
        *run = Run::default();
        held(&LOADER).again();
    }
    let on = asked() && !STOPPED.load(Relaxed);
    if !on {
        run.ran_last = false;
    }
    if let Some(api) = API.get() {
        // SAFETY: takes nothing. It keeps what lists still running use.
        if (restart || !on) && HOLDS.load(Relaxed) && unsafe { (api.release)() } == 0 {
            HOLDS.store(false, Relaxed);
            NAMED.store(false, Relaxed);
        }
        on
    } else {
        if on {
            load_aside(false);
        }
        false
    }
}

/// Runs the network on an upscaled frame, in place, where the list stands.
fn record(list: &crate::host::HostList, inputs: &Inputs) {
    let mut run = held(&RUN);
    let Some(api) = API.get() else { return };
    HOLDS.store(true, Relaxed);
    crate::cardzones::own(list, "layer: neural rendering (AMD)");
    let scale = f32::from_bits(SCALE.load(Relaxed));
    let reuse = REUSE.load(Relaxed);
    let frame = frame_of(list.list.as_raw(), inputs, run.stale(), scale, reuse);
    let mut token = 0;
    // SAFETY: an open host list and the live host resources of its dispatch.
    let result = unsafe { (api.record)(&frame, &mut token) };
    if token != 0 {
        list.hold(Box::new(Done(token)));
    }
    if run.ended(result) {
        STOPPED.store(true, Relaxed);
        tracing::warn!(
            why = text(&read_status(api).why),
            "AMD neural rendering: refused {GIVE_UP_AFTER} frames in a row; off until it is turned on again"
        );
    } else if result == FAILED && run.refused == 1 {
        tracing::warn!(
            why = text(&read_status(api).why),
            "AMD neural rendering: a frame was left as the upscaler made it"
        );
    } else if result == RAN && !NAMED.swap(true, Relaxed) {
        tracing::info!(
            network = text(&read_status(api).network),
            "AMD neural rendering: running"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vendor::Vendor;

    #[test]
    fn the_frame_and_status_match_the_c_layout() {
        assert_eq!(size_of::<Frame>(), 120);
        assert_eq!(std::mem::offset_of!(Frame, list), 8);
        assert_eq!(std::mem::offset_of!(Frame, width), 48);
        assert_eq!(std::mem::offset_of!(Frame, reuse_frames), 84);
        assert_eq!(std::mem::offset_of!(Frame, scale), 88);
        assert_eq!(std::mem::offset_of!(Frame, style), 92);
        assert_eq!(std::mem::offset_of!(Frame, automatic_mask), 112);
        assert_eq!(size_of::<Status>(), 344);
        assert_eq!(std::mem::offset_of!(Status, vram_bytes), 16);
        assert_eq!(std::mem::offset_of!(Status, why), 88);
    }

    #[test]
    fn a_folder_without_a_model_says_what_to_do_first() {
        let dir = std::env::temp_dir().join(format!("vodka-amd-nr-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("dlssnr-amd")).unwrap();
        let no_library = check_folder(&dir).unwrap_err();
        std::fs::write(dir.join(LIBRARY), b"").unwrap();
        let no_model = check_folder(&dir).unwrap_err();
        std::fs::write(dir.join("dlssnr-amd/CC_SILVER_AARDWOLD.bin"), b"").unwrap();
        let older_model = check_folder(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(no_library.starts_with("No vodka_nr.dll"), "{no_library}");
        // F10 shows one 74-column row: what to do comes before where.
        let shown: String = no_model.chars().take(74).collect();
        assert!(
            shown.contains("No model") && shown.contains("nvngx_dlssnr.dll"),
            "{shown}"
        );
        assert!(no_model.contains("CC_SMALL_FP8.bin"), "{no_model}");
        assert_eq!(older_model, Ok(()));
    }

    #[test]
    fn the_scale_stays_in_the_librarys_range() {
        for (asked, taken) in [
            (1.0, 1.0),
            (0.75, 0.75),
            (0.5, 0.5),
            (0.25, 0.5),
            (2.0, 1.0),
            (f32::NAN, 1.0),
        ] {
            assert_eq!(scale_in_range(asked), taken);
        }
    }

    #[test]
    fn rdna2_and_other_vendors_are_refused() {
        assert!(supported(Vendor::Amd, 0x744C).is_ok(), "RX 7900 XTX");
        assert!(supported(Vendor::Amd, 0x7550).is_ok(), "RX 9070 XT");
        assert!(
            supported(Vendor::Amd, 0x73BF)
                .unwrap_err()
                .contains("RX 7000"),
            "RX 6900 XT"
        );
        assert!(
            supported(Vendor::Nvidia, 0x2684)
                .unwrap_err()
                .contains("AMD"),
            "RTX 4090"
        );
    }

    #[test]
    fn the_cause_comes_without_the_librarys_route_names() {
        for (why, cause_is) in [
            (
                "not run (the Vulkan bridge, latched): the RenoDX route: the network: no memory",
                "no memory",
            ),
            (
                "not run (the Vulkan bridge): canary failed: no network for this GPU",
                "canary failed: no network for this GPU",
            ),
            (
                "not run yet: canary running (frames pass through with no NR; the bridge is not used)",
                "canary running",
            ),
            ("out of memory", "out of memory"),
        ] {
            assert_eq!(cause(why), cause_is);
        }
    }

    #[test]
    fn the_library_is_loaded_once_and_again_only_when_that_can_help() {
        let (there, gone) = (|| true, || false);
        let mut l = Loader::Idle;
        assert!(l.begin(gone), "nothing tried yet");
        assert!(!l.begin(there), "one load at a time");
        l.ended(Err("No model".to_owned()), true);
        assert_eq!(l.why(), "No model");
        assert!(!l.begin(gone), "the files are still missing");
        assert!(l.begin(there), "the player has made them");
        // Refused by the card: the files do not change that, only asking anew.
        l.ended(
            Err("Needs an AMD Radeon RX 7000 or RX 9000 card".to_owned()),
            false,
        );
        assert!(!l.begin(there));
        l.again();
        assert!(l.begin(gone));
        l.again();
        assert!(!l.begin(there), "a load under way is left to end");
        l.ended(Ok(()), false);
        assert!(!l.begin(there) && l.why().is_empty());
    }

    #[test]
    fn the_status_fits_one_f10_row() {
        let mut s = Status::empty();
        assert_eq!(line(&s, 1.0), "Waiting for a frame from FSR or XeSS.");
        s.building = 1;
        assert_eq!(line(&s, 1.0), "Building the network.");
        s.building = 0;
        s.gpu_ms = 4.26;
        s.vram_bytes = 900 << 20;
        s.network[..5].copy_from_slice(b"SMALL");
        assert_eq!(
            line(&s, 0.75),
            "Active at 75% resolution on AMD. 4.3 ms, 900 MB."
        );
        s.gpu_ms = 123.45;
        s.vram_bytes = 12_345 << 20;
        assert!(line(&s, 0.75).chars().count() <= 74);
        s.why[..7].copy_from_slice(b"no card");
        assert_eq!(line(&s, 1.0), "Not running: no card");
    }

    fn inputs() -> Inputs {
        let at = |n: usize| n as *mut c_void;
        Inputs {
            output: at(16),
            depth: at(32),
            vectors: at(48),
            exposure: at(64),
            render: [1280, 720],
            upscale: [1920, 1080],
            vectors_scale: [1280.0, 720.0],
            pre_exposure: 1.0,
            reset: false,
            hdr: false,
            auto_exposure: false,
            depth_inverted: false,
            vectors_at_output: false,
        }
    }

    fn frame(i: &Inputs) -> Frame {
        frame_of(std::ptr::null_mut(), i, false, 1.0, 0)
    }

    #[test]
    fn only_what_the_layer_drives_crosses_to_the_common_state() {
        let named = |n: usize, state| Named {
            resource: n as This,
            state,
        };
        let (output, exposure) = (named(1, 0x8), named(2, 0x40));
        let i = inputs();
        assert_eq!(
            crossing(&i, output, exposure, |_| true),
            vec![(1, 0x8), (2, 0x40)]
        );
        assert_eq!(
            crossing(&i, output, exposure, |r| r as usize == 1),
            vec![(1, 0x8)]
        );
        assert_eq!(
            crossing(&i, output, named(0, 0), |_| true),
            vec![(1, 0x8)],
            "the title gives no exposure"
        );
        let i = Inputs {
            exposure: std::ptr::null_mut(),
            ..i
        };
        assert_eq!(
            crossing(&i, output, exposure, |_| true),
            vec![(1, 0x8)],
            "no host copy of it"
        );
    }

    #[test]
    fn vectors_are_a_part_of_the_screen_over_their_own_extent() {
        let mut i = inputs();
        let f = frame(&i);
        assert_eq!(
            (f.motion_w, f.motion_h, f.depth_w, f.depth_h),
            (1280, 720, 1280, 720)
        );
        assert_eq!((f.motion_scale_x, f.motion_scale_y), (1.0, 1.0));
        i.vectors_at_output = true;
        i.vectors_scale = [1920.0, -1080.0];
        let f = frame(&i);
        assert_eq!(
            (f.motion_w, f.motion_h, f.depth_w, f.depth_h),
            (1920, 1080, 1280, 720)
        );
        assert_eq!((f.motion_scale_x, f.motion_scale_y), (1.0, -1.0));
    }

    #[test]
    fn history_restarts_on_a_reset_and_after_a_gap() {
        let mut i = inputs();
        assert_eq!(frame(&i).flags & RESET, 0);
        assert_eq!(
            frame_of(std::ptr::null_mut(), &i, true, 1.0, 0).flags & RESET,
            RESET
        );
        i.reset = true;
        assert_eq!(frame(&i).flags & RESET, RESET);
    }

    #[test]
    fn the_flags_are_the_librarys() {
        let mut i = inputs();
        assert_eq!(frame(&i).flags, 0);
        (i.hdr, i.depth_inverted, i.reset, i.auto_exposure) = (true, true, true, true);
        assert_eq!(frame(&i).flags, 1 | 2 | 4 | 8);
        // No exposure texture: the network's own measure.
        (i.hdr, i.depth_inverted, i.reset, i.auto_exposure) = (false, false, false, false);
        i.exposure = std::ptr::null_mut();
        assert_eq!(frame(&i).flags, 8);
    }

    #[test]
    fn a_bad_pre_exposure_becomes_one() {
        let mut i = inputs();
        for bad in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            i.pre_exposure = bad;
            assert_eq!(frame(&i).pre_exposure, 1.0);
        }
    }

    #[test]
    fn the_look_is_the_networks_own_and_every_frame_runs() {
        let f = frame(&inputs());
        assert_eq!((f.reuse_frames, f.style, f.automatic_mask), (0, 0, 0));
        assert_eq!(
            (
                f.intensity,
                f.local_structure,
                f.local_tone,
                f.skin_structure
            ),
            (1.0, 1.0, 1.0, -1.0)
        );
    }

    #[test]
    fn reuse_is_clamped_to_three_and_passed_in_the_frame() {
        assert_eq!(reuse_in_range(0), 0);
        assert_eq!(reuse_in_range(1), 1);
        assert_eq!(reuse_in_range(3), 3);
        assert_eq!(reuse_in_range(4), 3);
        assert_eq!(reuse_in_range(u32::MAX), 3);
        let f = frame_of(std::ptr::null_mut(), &inputs(), false, 1.0, 2);
        assert_eq!(f.reuse_frames, 2);
    }

    #[test]
    fn it_stops_after_many_failures_in_a_row_only() {
        let mut run = Run::default();
        assert!(run.stale(), "nothing has run yet");
        run.ended(RAN);
        assert!(!run.stale());
        run.ended(WAITING);
        assert!(run.stale(), "a frame without it leaves the history behind");
        for _ in 0..GIVE_UP_AFTER - 1 {
            assert!(!run.ended(FAILED));
        }
        assert!(!run.ended(RAN) && !run.stale());
        for _ in 0..GIVE_UP_AFTER - 1 {
            assert!(!run.ended(FAILED));
        }
        assert!(run.ended(FAILED));
    }
}
