//! AMD FSR frame generation: the second of [`crate::dlssfg`]'s two
//! generators, through AMD's runtime ([`crate::ffx`]), which runs the newest
//! version the card has (FSR 4's frame generation on the cards that have
//! it, else FSR 3.1's frame interpolation). It generates one frame to each
//! of the title's.
//!
//! By default it is driven by hand (`frame-interpolation-api.md`, "Dispatch
//! frame generation"): AMD's replacement swap chain is not made, since
//! [`crate::dlssfg`] shows and paces the pictures itself. The configuration
//! and the preparation name `FFX_FRAMEGENERATION_FLAG_NO_SWAPCHAIN_CONTEXT_NOTIFY`
//! (the generation has no flags), which keeps the
//! context off the swap chain, as AMD's sample does where it has no
//! replacement swap chain (`fsrapirendermodule.cpp`).
//!
//! A frame of the title's is given to it by three calls, in the order FSR 4
//! requires (`frame-interpolation-ml.md`, "Call order"), all recorded at the
//! title's present on [`crate::dlssfg`]'s list, on the graphics queue
//! (no asynchronous work): the configuration, with the title's picture
//! without its interface where `crate::hudless` has one; the preparation,
//! with the frame's depth, motion vectors, jitter and camera, as the title gives
//! them to its own FidelityFX upscaler; and the generation, with the
//! title's picture in and the frame before it out. The three name one
//! frame number, one more than the last frame's: any other step, or a
//! reset, starts the generation anew.
//!
//! The context is not thread-safe (`frame-interpolation-api.md`, "Thread
//! safety"): it is made, used and destroyed under [`crate::dlssfg`]'s lock
//! of its presenting side, which AMD's swap chain's Present (below), calling
//! back into it, is made under too.
//!
//! **AMD's swap chain** (`LARP_FSR_FG_PROXY=1`, off by default): the layer's
//! swap chain is handed to AMD's frame generation swap chain ([`wrap`]) when
//! it is made. The context is then configured onto it, with a generation
//! callback and without `NO_SWAPCHAIN_CONTEXT_NOTIFY`; a frame is given by
//! the configuration and the preparation only, and the title's own picture
//! is presented at once. AMD's swap chain generates the frame before it and
//! shows both, paced by its own thread, as AMD's sample does; the title's
//! interface planes and the layer's panels are drawn over each picture it
//! shows by [`present_callback`]. Ported from iceboerg00/larp-amd via
//! VGLALALA/vodka-rdna (04d66b4, 20b03d5; the run-wide frame generation off
//! check from 001fa6e, hombx).

use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_CPU_DESCRIPTOR_HANDLE, D3D12_DESCRIPTOR_HEAP_DESC, D3D12_DESCRIPTOR_HEAP_FLAG_NONE,
    D3D12_DESCRIPTOR_HEAP_TYPE_RTV, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE,
    D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATES, ID3D12CommandQueue, ID3D12DescriptorHeap,
    ID3D12GraphicsCommandList, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT,
};
use windows::Win32::Graphics::Dxgi::{IDXGISwapChain3, IDXGISwapChain4};
use windows::core::Interface;

use crate::ffx::{self, Header, OK, Resource};

/// `FfxApiCreateContextFramegenerationFlags`.
const MOTION_VECTORS_AT_OUTPUT: u32 = 1 << 1;
const MOTION_VECTORS_JITTERED: u32 = 1 << 2;
const DEPTH_INVERTED: u32 = 1 << 3;
const HIGH_DYNAMIC_RANGE: u32 = 1 << 5;

/// `FFX_FRAMEGENERATION_FLAG_NO_SWAPCHAIN_CONTEXT_NOTIFY`.
const NO_SWAP_CHAIN: u32 = 1 << 3;

/// `FFX_FRAMEGENERATION_VERSION`: the headers these descriptions are from
/// (4.0.2).
const HEADERS_VERSION: u32 = (4 << 22) | 2;

/// `FfxApiBackbufferTransferFunction`.
const TRANSFER_SRGB: u32 = 0;
const TRANSFER_PQ: u32 = 1;
const TRANSFER_SCRGB: u32 = 2;

/// `ffxCreateContextDescFrameGeneration`.
#[repr(C)]
struct CreateDesc {
    header: Header,
    flags: u32,
    display: [u32; 2],
    max_render: [u32; 2],
    format: u32,
}

/// `ffxCreateContextDescFrameGenerationVersion`.
#[repr(C)]
struct CreateVersion {
    header: Header,
    version: u32,
}

/// `FFX_API_DESC_TYPE_OVERRIDE_VERSION` and `ffxOverrideVersion`: the
/// version of an effect a creation takes, by the id the runtime lists it
/// under ([`ffx::versions`]).
const OVERRIDE_VERSION: u64 = 5;

#[repr(C)]
struct OverrideVersion {
    header: Header,
    id: u64,
}

/// `ffxConfigureDescFrameGeneration`.
#[repr(C)]
struct Configure {
    header: Header,
    swap_chain: *mut c_void,
    present_callback: *const c_void,
    present_callback_context: *mut c_void,
    generation_callback: *const c_void,
    generation_callback_context: *mut c_void,
    enabled: bool,
    allow_async: bool,
    hudless: Resource,
    flags: u32,
    only_generated: bool,
    rect: [i32; 4],
    frame: u64,
}

/// `ffxDispatchDescFrameGenerationPrepareV2`.
#[repr(C)]
struct Prepare {
    header: Header,
    frame: u64,
    flags: u32,
    list: *mut c_void,
    render: [u32; 2],
    jitter: [f32; 2],
    vectors_scale: [f32; 2],
    frame_ms: f32,
    reset: bool,
    near: f32,
    far: f32,
    fov: f32,
    meters: f32,
    depth: Resource,
    vectors: Resource,
    position: [f32; 3],
    up: [f32; 3],
    right: [f32; 3],
    forward: [f32; 3],
}

/// `ffxDispatchDescFrameGeneration`.
#[repr(C)]
struct Generate {
    header: Header,
    list: *mut c_void,
    picture: Resource,
    outputs: [Resource; 4],
    count: u32,
    reset: bool,
    transfer: u32,
    luminance: [f32; 2],
    rect: [i32; 4],
    frame: u64,
}

/// `FfxApiEffectMemoryUsage` and `ffxQueryDescFrameGenerationGetGPUMemoryUsage`.
#[repr(C)]
#[derive(Default)]
struct MemoryUsage {
    total: u64,
    aliasable: u64,
}

#[repr(C)]
struct MemoryQuery {
    header: Header,
    usage: *mut MemoryUsage,
}

// The headers' layouts on x64.
const _: () = {
    assert!(std::mem::size_of::<Resource>() == 48);
    assert!(std::mem::size_of::<CreateDesc>() == 40);
    assert!(std::mem::size_of::<Configure>() == 144);
    assert!(std::mem::size_of::<Prepare>() == 232);
    assert!(std::mem::size_of::<Generate>() == 312);
};

/// The context's creation flags for these inputs and pictures; a context
/// is made again when they change.
pub(crate) fn flags(depth_inverted: bool, vectors_jittered: bool, vectors_at_output: bool, picture: DXGI_FORMAT) -> u32 {
    let mut flags = 0;
    for (on, flag) in [
        (depth_inverted, DEPTH_INVERTED),
        (vectors_jittered, MOTION_VECTORS_JITTERED),
        (vectors_at_output, MOTION_VECTORS_AT_OUTPUT),
        (hdr(picture), HIGH_DYNAMIC_RANGE),
    ] {
        if on {
            flags |= flag;
        }
    }
    flags
}

/// The swap chain's colour space is left at DXGI's default, which for a
/// half-float picture is linear scRGB: the one picture format of ours that
/// is high dynamic range.
fn hdr(picture: DXGI_FORMAT) -> bool {
    picture == DXGI_FORMAT_R16G16B16A16_FLOAT
        || (picture == DXGI_FORMAT_R10G10B10A2_UNORM && crate::hdr::hdr_active())
}

fn transfer_and_luminance(picture: DXGI_FORMAT) -> (u32, [f32; 2]) {
    if picture == DXGI_FORMAT_R10G10B10A2_UNORM && crate::hdr::hdr_active() {
        (TRANSFER_PQ, [0.0, 10000.0])
    } else if picture == DXGI_FORMAT_R16G16B16A16_FLOAT {
        (TRANSFER_SCRGB, [0.0, 80.0])
    } else {
        (TRANSFER_SRGB, [0.0, 0.0])
    }
}

/// Why a context for pictures of `size` in the runtime's surface format
/// `format`, from inputs of `render` at most, is not asked of the runtime,
/// if it is not: a size of nothing, inputs larger than the pictures or a
/// format the runtime has no name for (0). What it would make of such a
/// description it does not always return as an error.
fn unfit_context(size: [u32; 2], render: [u32; 2], format: u32) -> Option<String> {
    let [w, h] = size;
    let [rw, rh] = render;
    if w == 0 || h == 0 || rw == 0 || rh == 0 {
        return Some(format!("a size of nothing (pictures {w}x{h}, inputs {rw}x{rh})"));
    }
    if rw > w || rh > h {
        return Some(format!("inputs of {rw}x{rh}, larger than the pictures of {w}x{h}"));
    }
    if format == 0 {
        return Some("a picture format the runtime has no name for".to_owned());
    }
    None
}

/// Why a frame is not given to a context made for pictures of `size` and
/// inputs of `max_render` at most, if it is not: its pictures and inputs
/// are not of the sizes the context was made for, or its depth or motion
/// vector texture is smaller than the part of it the frame uses (the
/// runtime would read outside it).
fn unfit_frame(
    size: [u32; 2],
    max_render: [u32; 2],
    frame: [u32; 2],
    render: [u32; 2],
    depth: [u32; 2],
    vectors: [u32; 2],
    picture: [u32; 2],
    output: [u32; 2],
) -> Option<String> {
    let fits = |inner: [u32; 2], outer: [u32; 2]| inner[0] <= outer[0] && inner[1] <= outer[1];
    let text = |s: [u32; 2]| format!("{}x{}", s[0], s[1]);
    if frame != size || picture != size || output != size {
        return Some(format!(
            "pictures of {} (ours {} and {}) given to a context made for {}",
            text(frame),
            text(picture),
            text(output),
            text(size)
        ));
    }
    if render[0] == 0 || render[1] == 0 || !fits(render, max_render) {
        return Some(format!("inputs of {} given to a context made for {} at most", text(render), text(max_render)));
    }
    if !fits(render, depth) || !fits(render, vectors) {
        return Some(format!(
            "inputs of {} in a depth texture of {} and a motion vector texture of {}",
            text(render),
            text(depth),
            text(vectors)
        ));
    }
    None
}

/// The width and height of a texture.
fn dims(texture: &ID3D12Resource) -> [u32; 2] {
    // SAFETY: a live resource.
    let desc = unsafe { texture.GetDesc() };
    [u32::try_from(desc.Width).unwrap_or(u32::MAX), desc.Height]
}

/// `ffxCreateContextDescFrameGenerationSwapChainWrapDX12`.
#[repr(C)]
struct WrapDx12 {
    header: Header,
    swap_chain: *mut *mut c_void,
    queue: *mut c_void,
}

/// `ffxCreateContextDescFrameGenerationSwapChainVersionDX12`.
#[repr(C)]
struct SwapChainVersion {
    header: Header,
    version: u32,
}

/// `ffxDispatchDescFrameGenerationSwapChainWaitForPresentsDX12`.
#[repr(C)]
struct WaitForPresents {
    header: Header,
}

/// `ffxCallbackDescFrameGenerationPresent`.
#[repr(C)]
struct PresentParams {
    header: Header,
    device: *mut c_void,
    command_list: *mut c_void,
    current: Resource,
    current_ui: Resource,
    output: Resource,
    generated: bool,
    frame: u64,
}

const _: () = assert!(std::mem::size_of::<PresentParams>() == 192);

/// `FFX_FRAMEGENERATION_SWAPCHAIN_DX12_VERSION` (4.0.0).
const SWAP_CHAIN_VERSION: u32 = 4 << 22;

/// AMD's swap chain was asked for: `LARP_FSR_FG_PROXY` is `1` (or `on`,
/// `true`, `yes`), and frame generation is not off for the whole run
/// ([`generation_fixed_off`]). Off by default. Read once: the swap chain is
/// made once.
pub(crate) fn proxy_asked() -> bool {
    static ASKED: OnceLock<bool> = OnceLock::new();
    *ASKED.get_or_init(|| {
        let asked = switched_on(std::env::var("LARP_FSR_FG_PROXY").ok().as_deref());
        let fixed_off = generation_fixed_off(std::env::var("LARP_FRAME_GENERATION").ok().as_deref());
        if asked && fixed_off {
            tracing::info!(
                "FSR frame generation: LARP_FSR_FG_PROXY=1, but LARP_FRAME_GENERATION keeps frame generation off for the \
                 run; AMD's swap chain is not made"
            );
        }
        asked && !fixed_off
    })
}

/// `LARP_FSR_FG_PROXY`'s value asks for AMD's swap chain.
fn switched_on(value: Option<&str>) -> bool {
    value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes"))
}

/// `LARP_FRAME_GENERATION` (`var`) fixes frame generation off for the run
/// (`off` or `0`, as the settings read it; the launcher's safe start sets
/// `off`): F10 cannot turn it on, so AMD's swap chain would only stand
/// between the title and the screen with nothing to generate. Any other
/// value, or none, leaves it to the menu, which may turn it on later.
fn generation_fixed_off(var: Option<&str>) -> bool {
    var.map(str::trim).is_some_and(|v| v == "0" || v.eq_ignore_ascii_case("off"))
}

/// Of the versions of AMD's swap chain the runtime `offered` (newest
/// first), the one asked for by `LARP_FSR_SWAPCHAIN_VERSION` (`wanted`: the
/// first whose name holds it), else the newest 3.x: the 4.0 swap chain took
/// an RX 9070 XT down as its frame generation context was made. None: the
/// runtime's own pick.
fn swap_chain_version<'a>(offered: &'a [(u64, String)], wanted: Option<&str>) -> Option<&'a (u64, String)> {
    match wanted.map(str::trim).filter(|w| !w.is_empty()) {
        Some(w) => offered.iter().find(|(_, name)| name.contains(w)),
        None => offered.iter().find(|(_, name)| name.starts_with('3')),
    }
}

/// The context of AMD's swap chain, once [`wrap`] made it (0: none), and
/// the version it runs as the runtime names it. Kept for the run: it owns
/// the swap chain the layer presents to.
static SWAP_CONTEXT: AtomicUsize = AtomicUsize::new(0);
static SWAP_VERSION: OnceLock<String> = OnceLock::new();

/// Whether the layer presents to AMD's swap chain: FSR frame generation is
/// then given to it rather than generated and paced by the layer.
pub(crate) fn proxy() -> bool {
    SWAP_CONTEXT.load(Relaxed) != 0
}

/// Hands `swap_chain`, presenting on `queue`, to AMD's frame generation
/// swap chain when it was asked for ([`proxy_asked`]) and the runtime has
/// one. AMD's runtime does not wrap: it releases the swap chain it is given
/// and makes a new one for the same window (FidelityFX SDK,
/// `ffxReplaceSwapchainForFrameinterpolationDX12`), which Windows allows only
/// once no other swap chain of the window lives. So the layer keeps no
/// reference of its own. `Ok`: AMD's swap chain; `Err(Some(_))`: the layer's
/// back untouched (not asked for, no runtime); `Err(None)`: the runtime took
/// it and failed, and the caller makes its own again.
pub(crate) fn wrap(swap_chain: IDXGISwapChain3, queue: &ID3D12CommandQueue) -> Result<IDXGISwapChain3, Option<IDXGISwapChain3>> {
    if !proxy_asked() || proxy() {
        return Err(Some(swap_chain));
    }
    // The runtime is loaded by the first that asks for it; the host device
    // is made by now.
    let api = match crate::host::host().map(|_| ffx::prepare()) {
        Some(Ok(_)) => ffx::api(),
        _ => None,
    };
    let Some(api) = api else {
        tracing::warn!(
            "FSR frame generation: AMD's swap chain was asked for (LARP_FSR_FG_PROXY), but there is no FidelityFX runtime"
        );
        return Err(Some(swap_chain));
    };
    let Ok(four) = swap_chain.cast::<IDXGISwapChain4>() else { return Err(Some(swap_chain)) };
    drop(swap_chain);
    let offered = ffx::versions(ffx::CREATE_FGSWAPCHAIN_WRAP_DX12);
    let wanted = std::env::var("LARP_FSR_SWAPCHAIN_VERSION").ok();
    let pick = swap_chain_version(&offered, wanted.as_deref());
    tracing::info!(
        offered = ?offered.iter().map(|(_, name)| name.as_str()).collect::<Vec<_>>(),
        picked = pick.map_or("the runtime's", |(_, name)| name.as_str()),
        "FSR frame generation: AMD's swap chain versions (LARP_FSR_SWAPCHAIN_VERSION)"
    );
    // The layer's only reference goes in; the runtime releases it, and on
    // success leaves its own swap chain there with one reference for us.
    let mut raw = four.into_raw();
    let mut version = SwapChainVersion { header: Header::new(ffx::CREATE_FGSWAPCHAIN_VERSION_DX12), version: SWAP_CHAIN_VERSION };
    let mut over = OverrideVersion {
        header: Header { kind: OVERRIDE_VERSION, next: &mut version.header },
        id: pick.map_or(0, |(id, _)| *id),
    };
    let chained: *mut Header = if pick.is_some() { &mut over.header } else { &mut version.header };
    let mut desc = WrapDx12 {
        header: Header { kind: ffx::CREATE_FGSWAPCHAIN_WRAP_DX12, next: chained },
        swap_chain: &mut raw,
        queue: queue.as_raw(),
    };
    let mut handle: ffx::Context = std::ptr::null_mut();
    // SAFETY: descriptions that live until the call returns; a live swap
    // chain and queue.
    let result = unsafe { (api.create)(&mut handle, &mut desc.header, std::ptr::null()) };
    if result != OK || handle.is_null() || raw.is_null() {
        // What `raw` holds now is not ours: the runtime released the
        // layer's swap chain.
        tracing::warn!(result, "FSR frame generation: AMD's swap chain could not be made; the layer makes its own again");
        return Err(None);
    }
    // SAFETY: the one reference of ours, to the swap chain the call left there.
    let back = unsafe { IDXGISwapChain4::from_raw(raw) };
    SWAP_CONTEXT.store(handle as usize, Relaxed);
    let runs = ffx::provider(&mut handle).or_else(|| pick.map(|(_, name)| name.clone())).unwrap_or_else(|| "?".to_owned());
    tracing::info!(version = %runs, "FSR frame generation: AMD's swap chain presents and paces the frames (LARP_FSR_FG_PROXY)");
    let _ = SWAP_VERSION.set(runs);
    back.cast::<IDXGISwapChain3>().map_err(|_| None)
}

/// The major and minor parts of the first version number in `name`
/// (`3.1.7`, `FSR 3.1.7`: 3 and 1).
fn line(name: &str) -> Option<(u32, u32)> {
    let start = name.find(|c: char| c.is_ascii_digit())?;
    let mut parts = name[start..].split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.chars().take_while(char::is_ascii_digit).collect::<String>().parse().ok()?;
    Some((major, minor))
}

/// The version of frame generation a context is made with under AMD's swap
/// chain: of those `offered` (newest first), the newest of the swap chain's
/// own line (`swap_chain`, as the runtime names it). None: the runtime's own
/// pick.
fn context_version(offered: &[(u64, String)], swap_chain: &str) -> Option<u64> {
    let wanted = line(swap_chain)?;
    offered.iter().find(|(_, name)| line(name) == Some(wanted)).map(|(id, _)| *id)
}

/// AMD's swap chain calls this during Present to record the generation
/// (`FfxApiFrameGenerationDispatchFunc`); the user context is the context's
/// handle.
unsafe extern "C" fn generation_callback(params: *mut Header, context: *mut c_void) -> u32 {
    let Some(api) = ffx::api() else { return ffx::ERROR };
    let mut handle: ffx::Context = context;
    // SAFETY: the runtime's description and a live context of ours (the
    // swap chain is told to stop calling before the context is destroyed).
    unsafe { (api.dispatch)(&mut handle, params) }
}

/// What is drawn over the pictures AMD's swap chain shows: the title's
/// interface planes (our copies, each with the format it is read in) and
/// the layer's panels, for a picture of `size` and `format`.
pub(crate) struct PresentUi {
    pub planes: Vec<(ID3D12Resource, DXGI_FORMAT)>,
    pub panels: Option<crate::overlay::PreparedPanels>,
    pub size: [u32; 2],
    pub format: DXGI_FORMAT,
}

static INTERFACE: Mutex<Option<Arc<PresentUi>>> = Mutex::new(None);

/// The interface drawn over AMD's swap chain's pictures from now on (none:
/// the pictures as they are).
pub(crate) fn set_interface(interface: Option<PresentUi>) {
    let interface = interface.filter(|ui| !ui.planes.is_empty() || ui.panels.is_some());
    *INTERFACE.lock().unwrap_or_else(|e| e.into_inner()) = interface.map(Arc::new);
}

/// Waits until AMD's swap chain has shown every picture it was given.
fn wait_for_presents() -> Result<(), u32> {
    let mut swap = SWAP_CONTEXT.load(Relaxed) as ffx::Context;
    let Some(api) = ffx::api() else { return Err(ffx::ERROR) };
    let wait = WaitForPresents { header: Header::new(ffx::DISPATCH_FGSWAPCHAIN_WAIT_FOR_PRESENTS_DX12) };
    // SAFETY: the swap chain's context is kept for the run.
    let result = unsafe { (api.dispatch)(&mut swap, &wait.header) };
    if result == OK { Ok(()) } else { Err(result) }
}

/// Before the title's planes are copied into ours again or the panels
/// change: AMD's swap chain is let finish the pictures that read them.
/// Panels that did not change are read from the same uploads.
pub(crate) fn finish_interface(panels: Option<&crate::overlay::PreparedPanels>) -> Result<(), u32> {
    let in_use = INTERFACE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .is_some_and(|ui| !ui.planes.is_empty() || ui.panels.as_ref() != panels);
    if in_use {
        wait_for_presents()?;
        set_interface(None);
    }
    Ok(())
}

/// A D3D12 state for an `FfxApiResourceState`.
fn d3d12_state(state: u32) -> D3D12_RESOURCE_STATES {
    D3D12_RESOURCE_STATES(ffx::legacy_state(state) as i32)
}

/// Render target views of our own for [`present_callback`], which runs on
/// AMD's swap chain's thread and does not share the host's: a ring.
struct Views {
    heap: ID3D12DescriptorHeap,
    start: usize,
    step: usize,
    next: AtomicUsize,
}

const VIEW_RING: usize = 16;

fn views(host: &crate::host::Host) -> Option<&'static Views> {
    static VIEWS: OnceLock<Option<Views>> = OnceLock::new();
    VIEWS
        .get_or_init(|| {
            let desc = D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                NumDescriptors: VIEW_RING as u32,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_NONE,
                NodeMask: 0,
            };
            // SAFETY: plain object creation on the host device.
            let heap: ID3D12DescriptorHeap = unsafe { host.device.CreateDescriptorHeap(&desc) }.ok()?;
            // SAFETY: as above.
            let start = unsafe { heap.GetCPUDescriptorHandleForHeapStart() }.ptr;
            // SAFETY: as above.
            let step = unsafe { host.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV) } as usize;
            Some(Views { heap, start, step, next: AtomicUsize::new(0) })
        })
        .as_ref()
}

/// AMD's swap chain calls this for every picture it shows, real or
/// generated (`FfxApiPresentCallbackFunc`), to put it into the buffer that
/// is presented: copied, with the interface ([`set_interface`]) drawn over
/// it. A generated one is counted as shown for F9.
unsafe extern "C" fn present_callback(params: *mut PresentParams, _context: *mut c_void) -> u32 {
    let Some(host) = crate::host::host() else { return ffx::ERROR };
    // SAFETY: the runtime's description, live through the call.
    let p = unsafe { &*params };
    // SAFETY: borrowed pointers the runtime gives for the call.
    let (Some(list), Some(current), Some(output)) = (unsafe {
        (
            ID3D12GraphicsCommandList::from_raw_borrowed(&p.command_list),
            ID3D12Resource::from_raw_borrowed(&p.current.resource),
            ID3D12Resource::from_raw_borrowed(&p.output.resource),
        )
    }) else {
        return ffx::ERROR;
    };
    if p.generated {
        crate::overlay::perf::presented_more(1);
    }
    let (current_state, output_state) = (d3d12_state(p.current.state), d3d12_state(p.output.state));
    let out_size = [p.output.description.width, p.output.description.height];
    let interface = INTERFACE.lock().unwrap_or_else(|e| e.into_inner()).clone().filter(|ui| ui.size == out_size);
    let to = |resource: &ID3D12Resource, from: D3D12_RESOURCE_STATES, to: D3D12_RESOURCE_STATES| {
        if from != to {
            // SAFETY: an open list the runtime gave and its resources.
            unsafe { list.ResourceBarrier(&[crate::host::transition(resource, from, to)]) };
        }
    };
    to(current, current_state, D3D12_RESOURCE_STATE_COPY_SOURCE);
    to(output, output_state, D3D12_RESOURCE_STATE_COPY_DEST);
    // SAFETY: as above.
    unsafe { list.CopyResource(output, current) };
    let mut last = D3D12_RESOURCE_STATE_COPY_DEST;
    if let Some(ui) = interface.as_deref()
        && let Some(views) = views(host)
    {
        to(output, last, D3D12_RESOURCE_STATE_RENDER_TARGET);
        last = D3D12_RESOURCE_STATE_RENDER_TARGET;
        let slot = views.next.fetch_add(1, Relaxed) % VIEW_RING;
        let target = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: views.start + slot * views.step };
        // SAFETY: a slot of our own heap and the runtime's live buffer.
        unsafe { host.device.CreateRenderTargetView(output, None, target) };
        let _ = &views.heap;
        for (plane, viewed) in &ui.planes {
            crate::planes::record_to(host, list, target, ui.size, ui.format, plane, *viewed, true);
        }
        // The layer's panels blend over the planes (`crate::overlay`).
        if let Some(panels) = &ui.panels {
            panels.record(host, list, target);
        }
    }
    to(output, last, output_state);
    to(current, D3D12_RESOURCE_STATE_COPY_SOURCE, current_state);
    OK
}

/// A frame generation context of the runtime's.
pub(crate) struct Context {
    handle: ffx::Context,
    /// The swap chain it was configured onto under AMD's swap chain (0:
    /// none).
    configured_onto: AtomicUsize,
    /// The pictures' size and the largest inputs it was made for.
    size: [u32; 2],
    max_render: [u32; 2],
    /// The number of the next frame given to it.
    next: AtomicU64,
    /// The version the runtime runs for it, as it names it.
    pub(crate) provider: String,
    /// The card memory it took, in bytes (0: not said).
    pub(crate) memory: u64,
}

// SAFETY: the runtime's handle, used under [`crate::dlssfg`]'s lock.
unsafe impl Send for Context {}
// SAFETY: as above.
unsafe impl Sync for Context {}

impl Context {
    /// Takes the context off AMD's swap chain, if it is on it, and waits
    /// for the pictures it was given: before a frame is presented without
    /// it, before another context goes onto the swap chain, and before the
    /// context goes.
    pub(crate) fn pause_proxy(&self) {
        let onto = self.configured_onto.load(Relaxed);
        if onto == 0 {
            return;
        }
        let Some(api) = ffx::api() else { return };
        let off = Configure {
            header: Header::new(ffx::CONFIGURE_FRAMEGENERATION),
            swap_chain: onto as *mut c_void,
            present_callback: std::ptr::null(),
            present_callback_context: std::ptr::null_mut(),
            generation_callback: std::ptr::null(),
            generation_callback_context: std::ptr::null_mut(),
            enabled: false,
            allow_async: false,
            hudless: Resource::NONE,
            flags: 0,
            only_generated: false,
            rect: [0; 4],
            frame: self.next.load(Relaxed),
        };
        let mut handle = self.handle;
        // SAFETY: a live context and its swap chain, under the presenting
        // side's lock as its Present is.
        let result = unsafe { (api.configure)(&mut handle, &off.header) };
        if result == OK {
            self.configured_onto.store(0, Relaxed);
        } else {
            tracing::warn!(result, "FSR frame generation: the context could not be taken off AMD's swap chain");
        }
        match wait_for_presents() {
            Ok(()) => set_interface(None),
            Err(result) => tracing::warn!(result, "FSR frame generation: AMD's swap chain's presents could not be waited for"),
        }
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        // As the SDK's shutdown: off AMD's swap chain first, which flushes
        // its work.
        self.pause_proxy();
        let Some(api) = ffx::api() else { return };
        // Every list of ours that named the context has run (as for NGX's
        // feature, `crate::dlssfg`).
        // SAFETY: a context the runtime made.
        let result = unsafe { (api.destroy)(&mut self.handle, std::ptr::null()) };
        if result != OK {
            tracing::warn!(result, "FSR frame generation: the context could not be destroyed");
        }
    }
}

/// What one generation is given.
pub(crate) struct Frame<'a> {
    /// The swap chain the pictures are shown on.
    pub swap_chain: *mut c_void,
    /// Our copies of the frame's depth and motion vectors, in the state of
    /// a shader's read outside the pixel stage.
    pub depth: &'a ID3D12Resource,
    pub vectors: &'a ID3D12Resource,
    /// The title's picture, in the same state; and the generated one's
    /// texture, in the state of unordered access (none under AMD's swap
    /// chain, which has its own). Each is left as it was.
    pub picture: &'a ID3D12Resource,
    pub output: Option<&'a ID3D12Resource>,
    pub size: [u32; 2],
    pub format: DXGI_FORMAT,
    pub render: [u32; 2],
    /// As the title gives them to its upscaler: jitter in render pixels,
    /// the motion vectors' scale to pixels, the two plane distances in its
    /// order and the vertical field of view in radians.
    pub jitter: [f32; 2],
    pub vectors_scale: [f32; 2],
    pub planes: [f32; 2],
    pub fov: f32,
    pub frame_ms: f32,
    pub reset: bool,
    /// The camera in the world: its position and its unit axes.
    pub position: [f32; 3],
    pub up: [f32; 3],
    pub right: [f32; 3],
    pub forward: [f32; 3],
    /// The title's picture without its interface (`crate::hudless`), in
    /// the state of a shader's read outside the pixel stage; none: the
    /// runtime has no such input.
    pub hudless: Option<&'a ID3D12Resource>,
}

impl Context {
    /// A context for pictures of `size` and `format`, from inputs of
    /// `render` at most, with creation `flags` ([`flags`]).
    pub(crate) fn make(size: [u32; 2], format: DXGI_FORMAT, render: [u32; 2], flags: u32) -> Result<Context, String> {
        let api = ffx::api().ok_or("no FidelityFX runtime")?;
        if ffx::device_removed() {
            return Err("the host device is removed".to_owned());
        }
        if let Some(why) = unfit_context(size, render, ffx::surface_format(format)) {
            return Err(format!("the context is not asked for: {why}"));
        }
        // Under AMD's swap chain, the frame generation of its own line.
        let pin = SWAP_VERSION
            .get()
            .filter(|_| proxy())
            .and_then(|swap_chain| context_version(&ffx::versions(ffx::CREATE_FRAMEGENERATION), swap_chain));
        let create = |pin: Option<u64>| -> Result<(u32, ffx::Context), String> {
            let mut backend = ffx::backend().ok_or("no host device")?;
            let mut over =
                OverrideVersion { header: Header { kind: OVERRIDE_VERSION, next: &mut backend.header }, id: pin.unwrap_or(0) };
            let after: *mut Header = if pin.is_some() { &mut over.header } else { &mut backend.header };
            let mut version =
                CreateVersion { header: Header { kind: ffx::CREATE_FRAMEGENERATION_VERSION, next: after }, version: HEADERS_VERSION };
            let mut desc = CreateDesc {
                header: Header { kind: ffx::CREATE_FRAMEGENERATION, next: &mut version.header },
                flags,
                display: size,
                max_render: render,
                format: ffx::surface_format(format),
            };
            let mut handle: ffx::Context = std::ptr::null_mut();
            // SAFETY: a chain of descriptions that live until the call
            // returns; no allocation callbacks.
            let result = unsafe { (api.create)(&mut handle, &mut desc.header, std::ptr::null()) };
            Ok((result, handle))
        };
        let (mut result, mut handle) = create(pin)?;
        if pin.is_some() && (result != OK || handle.is_null()) {
            tracing::warn!(result, "FSR frame generation: the version of AMD's swap chain's line was refused; made with the newest");
            (result, handle) = create(None)?;
        }
        if result != OK || handle.is_null() {
            return Err(format!("the context could not be made (FidelityFX {result})"));
        }
        let provider = ffx::provider(&mut handle).unwrap_or_else(|| "?".to_owned());
        let mut usage = MemoryUsage::default();
        let mut query = MemoryQuery { header: Header::new(ffx::QUERY_FRAMEGENERATION_GPU_MEMORY_USAGE), usage: &mut usage };
        // SAFETY: a context the runtime made; it writes the usage.
        let memory = if unsafe { (api.query)(&mut handle, &mut query.header) } == OK { usage.total } else { 0 };
        Ok(Context {
            handle,
            configured_onto: AtomicUsize::new(0),
            size,
            max_render: render,
            next: AtomicU64::new(0),
            provider,
            memory,
        })
    }

    /// Records the generation of the frame before `f`'s picture on `list`;
    /// Err: the call that failed and its code.
    pub(crate) fn generate(&self, list: &ID3D12GraphicsCommandList, f: &Frame) -> Result<(), String> {
        let api = ffx::api().ok_or("no FidelityFX runtime")?;
        if ffx::device_removed() {
            return Err("the host device is removed".to_owned());
        }
        let unfit = unfit_frame(
            self.size,
            self.max_render,
            f.size,
            f.render,
            dims(f.depth),
            dims(f.vectors),
            dims(f.picture),
            f.output.map_or(f.size, dims),
        );
        if let Some(why) = unfit {
            return Err(format!("the frame is not given to the context: {why}"));
        }
        let frame = self.next.fetch_add(1, Relaxed);
        let rect = [0, 0, f.size[0] as i32, f.size[1] as i32];
        let mut handle = self.handle;
        // Under AMD's swap chain it generates and shows the frame itself:
        // the context goes onto it, with the callback that records the
        // generation and the one that draws the interface over every
        // picture it shows; only the configuration and preparation are ours.
        let onto = proxy();
        let own_flags = if onto { 0 } else { NO_SWAP_CHAIN };
        let configure = Configure {
            header: Header::new(ffx::CONFIGURE_FRAMEGENERATION),
            swap_chain: f.swap_chain,
            present_callback: if onto { present_callback as *const c_void } else { std::ptr::null() },
            present_callback_context: std::ptr::null_mut(),
            generation_callback: if onto { generation_callback as *const c_void } else { std::ptr::null() },
            generation_callback_context: if onto { self.handle } else { std::ptr::null_mut() },
            enabled: true,
            allow_async: false,
            hudless: f.hudless.map_or(Resource::NONE, |t| ffx::resource(t, ffx::STATE_COMPUTE_READ)),
            flags: own_flags,
            only_generated: false,
            rect,
            frame,
        };
        if onto {
            self.configured_onto.store(f.swap_chain as usize, Relaxed);
        }
        // SAFETY: a context the runtime made and a description that lives
        // until the call returns.
        let result = unsafe { (api.configure)(&mut handle, &configure.header) };
        if result != OK {
            return Err(format!("configuring returned FidelityFX {result}"));
        }
        let prepare = Prepare {
            header: Header::new(ffx::DISPATCH_FRAMEGENERATION_PREPARE_V2),
            frame,
            flags: own_flags,
            list: list.as_raw(),
            render: f.render,
            jitter: f.jitter,
            vectors_scale: f.vectors_scale.map(|v| if v == 0.0 { 1.0 } else { v }),
            frame_ms: f.frame_ms,
            reset: f.reset,
            near: f.planes[0],
            far: f.planes[1],
            fov: f.fov,
            // As AMD's sample: the runtime's own unit.
            meters: 0.0,
            depth: ffx::resource(f.depth, ffx::STATE_COMPUTE_READ),
            vectors: ffx::resource(f.vectors, ffx::STATE_COMPUTE_READ),
            position: f.position,
            up: f.up,
            right: f.right,
            forward: f.forward,
        };
        // SAFETY: as above; an open list of ours and live textures.
        let result = unsafe { (api.dispatch)(&mut handle, &prepare.header) };
        if result != OK {
            return Err(format!("the preparation returned FidelityFX {result}"));
        }
        if onto {
            return Ok(());
        }
        let output = f.output.ok_or("no output texture")?;
        let mut outputs = [Resource::NONE; 4];
        outputs[0] = ffx::resource(output, ffx::STATE_UNORDERED_ACCESS);
        let (transfer, luminance) = transfer_and_luminance(f.format);
        let generate = Generate {
            header: Header::new(ffx::DISPATCH_FRAMEGENERATION),
            list: list.as_raw(),
            picture: ffx::resource(f.picture, ffx::STATE_COMPUTE_READ),
            outputs,
            count: 1,
            reset: f.reset,
            transfer,
            luminance,
            rect,
            frame,
        };
        // SAFETY: as above.
        let result = unsafe { (api.dispatch)(&mut handle, &generate.header) };
        if result != OK {
            return Err(format!("the generation returned FidelityFX {result}"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{context_version, generation_fixed_off, swap_chain_version, switched_on, unfit_context, unfit_frame};

    #[test]
    fn amds_swap_chain_only_when_asked_and_frame_generation_can_run() {
        assert!(!switched_on(None));
        for off in ["", "0", "off", "false", "no", "2"] {
            assert!(!switched_on(Some(off)), "{off}");
        }
        for on in ["1", "on", "true", "yes", " ON "] {
            assert!(switched_on(Some(on)), "{on}");
        }
        // Frame generation fixed off for the run (the launcher's safe start).
        assert!(generation_fixed_off(Some("off")));
        assert!(generation_fixed_off(Some(" OFF ")));
        assert!(generation_fixed_off(Some("0")));
        // Unset, or a rate: the menu decides, and may turn it on later.
        assert!(!generation_fixed_off(None));
        for on in ["2x", "1", "2", "3", "4", ""] {
            assert!(!generation_fixed_off(Some(on)), "{on}");
        }
    }

    #[test]
    fn amds_swap_chain_takes_3_x_unless_another_is_asked_for() {
        let offered = [(40, "4.0.0".to_owned()), (317, "3.1.7".to_owned()), (316, "3.1.6".to_owned())];
        assert_eq!(swap_chain_version(&offered, None).map(|v| v.0), Some(317));
        assert_eq!(swap_chain_version(&offered, Some(" ")).map(|v| v.0), Some(317));
        assert_eq!(swap_chain_version(&offered, Some("4.0")).map(|v| v.0), Some(40));
        assert_eq!(swap_chain_version(&offered, Some("3.1.6")).map(|v| v.0), Some(316));
        assert_eq!(swap_chain_version(&offered, Some("5")), None);
        assert_eq!(swap_chain_version(&offered[..1], None), None);
    }

    #[test]
    fn the_context_under_amds_swap_chain_is_of_its_line() {
        let offered = [(40, "4.0.2".to_owned()), (318, "3.1.8".to_owned()), (317, "3.1.7".to_owned())];
        assert_eq!(context_version(&offered, "3.1.7"), Some(318));
        assert_eq!(context_version(&offered, "4.0.0"), Some(40));
        assert_eq!(context_version(&offered, "3.0.1"), None);
        assert_eq!(context_version(&offered, "FSR 3.1.4 (proxy)"), Some(318));
        assert_eq!(context_version(&offered, "?"), None);
        assert_eq!(context_version(&offered, "3"), None);
    }

    #[test]
    fn a_context_is_asked_only_for_sizes_and_a_format_it_can_take() {
        // The run that crashed: 2560x1440 pictures (R8G8B8A8_UNORM, 10 to
        // the runtime) from FSR Quality's 1712x960.
        assert_eq!(unfit_context([2560, 1440], [1712, 960], 10), None);
        assert_eq!(unfit_context([2560, 1440], [2560, 1440], 10), None);
        assert!(unfit_context([0, 1440], [1712, 960], 10).is_some());
        assert!(unfit_context([2560, 1440], [1712, 0], 10).is_some());
        assert!(unfit_context([1712, 960], [2560, 1440], 10).is_some());
        assert!(unfit_context([2560, 1440], [1712, 960], 0).is_some());
    }

    #[test]
    fn a_frame_is_given_only_as_the_context_was_made() {
        let (size, render) = ([2560, 1440], [1712, 960]);
        // Inputs in textures of the render size or larger (the part the
        // frame uses at their top left), motion vectors at either size.
        assert_eq!(unfit_frame(size, render, size, render, render, render, size, size), None);
        assert_eq!(unfit_frame(size, render, size, render, size, size, size, size), None);
        assert_eq!(unfit_frame(size, render, size, [1280, 720], render, render, size, size), None);
        // Pictures of another size than the context's, or ours not of it.
        assert!(unfit_frame(size, render, [3840, 2160], render, render, render, size, size).is_some());
        assert!(unfit_frame(size, render, size, render, render, render, [3840, 2160], size).is_some());
        assert!(unfit_frame(size, render, size, render, render, render, size, render).is_some());
        // Inputs past the most the context was made for, or of nothing.
        assert!(unfit_frame(size, render, size, [1968, 1104], size, size, size, size).is_some());
        assert!(unfit_frame(size, render, size, [0, 960], render, render, size, size).is_some());
        // A depth or motion vector texture smaller than the part used.
        assert!(unfit_frame(size, render, size, render, [1280, 720], render, size, size).is_some());
        assert!(unfit_frame(size, render, size, render, render, [1712, 720], size, size).is_some());
    }
}
