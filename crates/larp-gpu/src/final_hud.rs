//! Native HDR HUD composited on the application's own output queue.
//!
//! A private, opt-in 4K HDR10 path. DXGI receives only a scene from DLSS-G.
//! Keep a small set of unmodified UI snapshots on the GPU. Read the newest
//! completed game submission, never the CPU's next frame counter. The queue
//! producing the UI and the queue delivering the result can be different.
use crate::host::transition;
use std::sync::atomic::{
    AtomicBool, AtomicU64,
    Ordering::{AcqRel, Acquire, Release},
};
use std::sync::{Mutex, OnceLock};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{IDXGIFactory2, IDXGISwapChain4};
use windows::core::Interface;
type Raw = *mut std::ffi::c_void;
#[cfg(not(target_env = "msvc"))]
unsafe fn local_hdr_factory(_: Raw, _: Raw, _: Raw) -> Raw {
    std::ptr::null_mut()
}
#[cfg(target_env = "msvc")]
unsafe extern "C" {
    fn local_hdr_factory(f: Raw, window: Raw, device: Raw) -> Raw;
}
static TARGET: AtomicU64 = AtomicU64::new(0);
static PQ: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static POST: OnceLock<Option<Mutex<Session>>> = OnceLock::new();
const UI_COUNT: usize = 6;
const N_OUTPUT: usize = 9;
const REST: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATES(
    D3D12_RESOURCE_STATE_COPY_SOURCE.0 | D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE.0,
);
const HDR: DXGI_FORMAT = DXGI_FORMAT_R10G10B10A2_UNORM;
const UI: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;
pub const UHD: (u32, u32) = (3840, 2160);
static RESERVED: AtomicBool = AtomicBool::new(false);

/// Both the layout and DXGI adapter are selected once, before rendering.
pub fn requested() -> bool {
    static VALUE: OnceLock<bool> = OnceLock::new();
    *VALUE.get_or_init(|| {
        cfg!(target_env = "msvc")
            && !cfg!(feature = "diagnostics")
            && std::env::var("LARP_DLSS_FINAL_HUD").as_deref() == Ok("1")
    })
}
pub fn commit_split(ready: bool) {
    RESERVED.store(ready, Release);
}
pub fn split() -> bool {
    RESERVED.load(Acquire)
}

#[derive(Default)]
pub(crate) struct Candidate {
    pub accepted: bool,
    pub cut: bool,
}
pub(crate) fn switching_generator() {
    if selected() {
        stop("generator changed");
    }
}
fn selected() -> bool {
    TARGET.load(Acquire) != 0 && PQ.load(Acquire) && !STOP.load(Acquire)
}
pub(crate) fn factory(f: &IDXGIFactory2, h: HWND, d: &ID3D12Device) -> Option<IDXGIFactory2> {
    if !requested() || STOP.load(Acquire) {
        return None;
    }
    // SAFETY: The adapter owns a reference to f and d. It wraps only
    // CreateSwapChainForHwnd with this HWND and D3D12 device.
    let p = unsafe { local_hdr_factory(f.as_raw(), h.0, d.as_raw()) };
    if p.is_null() {
        return None;
    }
    Some(unsafe { IDXGIFactory2::from_raw(p) })
}
fn stop(why: &'static str) {
    if !STOP.swap(true, AcqRel) {
        tracing::warn!(why, "Final HUD: returning to ordinary composition");
    }
}
#[unsafe(no_mangle)]
extern "C" fn local_hdr_target(swap: Raw) {
    if TARGET
        .compare_exchange(0, swap as u64, AcqRel, Acquire)
        .is_err()
    {
        stop("another output");
    }
}
#[unsafe(no_mangle)]
extern "C" fn local_hdr_color(swap: Raw, pq: u32) {
    if TARGET.load(Acquire) != swap as u64 {
        return;
    }
    if PQ.swap(pq != 0, AcqRel) && pq == 0 {
        stop("color space changed");
    }
    if pq != 0 {
        tracing::info!("Final HUD: application HDR10 surface confirmed");
    }
}
#[unsafe(no_mangle)]
extern "C" fn local_hdr_stop(swap: Raw, why: u32) -> u32 {
    if TARGET.load(Acquire) != swap as u64 {
        return 1;
    }
    if !STOP.load(Acquire) {
        tracing::info!(why, "Final HUD: output retired");
    }
    STOP.store(true, Release);
    drain() as u32
}
pub(crate) fn drain() -> bool {
    let Some(Some(m)) = POST.get() else {
        return true;
    };
    let (done, value) = {
        let Ok(mut s) = m.lock() else { return false };
        s.halted = true;
        (s.done.clone(), s.serial)
    };
    // Wait outside the submission lock. Release only after all lists
    // naming the old back buffers have completed, including on resize.
    let start = std::time::Instant::now();
    loop {
        let v = unsafe { done.GetCompletedValue() };
        if v == u64::MAX {
            stop("removed during drain");
            break;
        }
        if v >= value {
            break;
        }
        if start.elapsed().as_millis() > 1500 {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let Ok(mut s) = m.lock() else { return false };
    for b in &mut s.work {
        b.surface = None;
    }
    true
}
#[derive(Clone, Copy, Default, Debug)]
struct Record {
    seq: u64,
    id: u64,
    slot: Option<usize>,
    separate: bool,
    cut: bool,
    visible: bool,
    white: f32,
}
#[derive(Clone, Copy, Default)]
struct History {
    observed: u64,
    at: u64,
}
impl History {
    // One prior UI on the first intermediate. Exactly one UI is drawn on
    // every output, with the original coverage, pose and position.
    fn responsive(&self, latest: u64) -> bool {
        self.observed != 0 && self.observed <= latest && latest - self.observed <= 2
    }
    fn next(&self, cur: Record, prior: Record) -> Record {
        if cur.separate
            && !cur.cut
            && prior.separate
            && cur.seq == prior.seq + 1
            && cur.id == prior.id + 1
            && self.observed == prior.seq
            && self.at >= 2
            && prior.visible == cur.visible
            && prior.slot.is_some()
        {
            prior
        } else {
            cur
        }
    }
    fn presented(&mut self, seq: u64) {
        self.at = if self.observed == seq {
            self.at.saturating_add(1)
        } else {
            1
        };
        self.observed = seq;
    }
}
struct Snapshot {
    image: ID3D12Resource,
    written: u64,
    last: u64,
}
struct Output {
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    last: u64,
    surface: Option<ID3D12Resource>,
}
struct Session {
    device: ID3D12Device,
    _rtvs: ID3D12DescriptorHeap,
    rtv: D3D12_CPU_DESCRIPTOR_HANDLE,
    scene: ID3D12Resource,
    shader: crate::planes::FinalPass,
    ui: Vec<Snapshot>,
    work: Vec<Output>,
    ready: ID3D12Fence,
    done: ID3D12Fence,
    serial: u64,
    seq: u64,
    records: [Record; 12],
    history: History,
    pending: Option<u64>,
    queue: Option<ID3D12CommandQueue>,
    halted: bool,
}
impl Session {
    fn make(dev: &ID3D12Device) -> Option<Self> {
        // SAFETY: device remains alive for the graphics session.
        unsafe {
            let views: ID3D12DescriptorHeap = dev
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                    NumDescriptors: 1,
                    ..Default::default()
                })
                .ok()?;
            let rtv = views.GetCPUDescriptorHandleForHeapStart();
            let scene = crate::dlssfg::present_target([3840, 2160], HDR)?;
            let mut ui = Vec::new();
            for _ in 0..UI_COUNT {
                ui.push(Snapshot {
                    image: crate::dlssfg::present_target([3840, 2160], UI)?,
                    written: 0,
                    last: 0,
                });
            }
            let shader = crate::planes::FinalPass::new(dev)?;
            let mut work = Vec::new();
            for _ in 0..N_OUTPUT {
                let allocator: ID3D12CommandAllocator = dev
                    .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)
                    .ok()?;
                let list: ID3D12GraphicsCommandList = dev
                    .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)
                    .ok()?;
                list.Close().ok()?;
                work.push(Output {
                    allocator,
                    list,
                    last: 0,
                    surface: None,
                });
            }
            let ready = dev.CreateFence(0, D3D12_FENCE_FLAG_NONE).ok()?;
            let done = dev.CreateFence(0, D3D12_FENCE_FLAG_NONE).ok()?;
            Some(Self {
                device: dev.clone(),
                _rtvs: views,
                rtv,
                scene,
                shader,
                ui,
                work,
                ready,
                done,
                serial: 0,
                seq: 0,
                history: History::default(),
                records: Default::default(),
                pending: None,
                queue: None,
                halted: false,
            })
        }
    }
    fn record(&self, seq: u64) -> Record {
        let x = self.records[(seq % self.records.len() as u64) as usize];
        if x.seq == seq { x } else { Record::default() }
    }
    fn fences(&self) -> Option<(u64, u64)> {
        let (r, d) = unsafe {
            (
                self.ready.GetCompletedValue(),
                self.done.GetCompletedValue(),
            )
        };
        if r == u64::MAX || d == u64::MAX {
            stop("device removed");
            return None;
        }
        Some((r, d))
    }
    fn available(&self) -> Option<usize> {
        let (ready, done) = self.fences()?;
        if self.halted
            || self.seq > ready + 2
            || self.work.iter().filter(|w| w.last <= done).count() < 4
        {
            return None;
        }
        self.ui
            .iter()
            .enumerate()
            .filter(|(_, u)| u.last <= done && (u.written == 0 || u.written + 1 < ready))
            .min_by_key(|(_, u)| u.written)
            .map(|(i, _)| i)
    }
}
pub(crate) fn eligible(dev: &ID3D12Device, tex: &ID3D12Resource) -> bool {
    if !split()
        || !selected()
        || crate::overlay::shown()
        || crate::dlssfg::generated_each() != 2
        || crate::dlssfg::running() != Some(crate::dlssfg::Generator::Dlss)
    {
        return false;
    }
    // Wait for eight confirmed 3x presents once. A camera reset can
    // invalidate history without changing the presentation mode.
    if !ACTIVE.load(Acquire) && !crate::dlssfg::steady_triple() {
        return false;
    }
    // SAFETY: caller owns the current plane for the whole frame.
    let d = unsafe { tex.GetDesc() };
    if !(d.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
        && d.Width == 3840
        && d.Height == 2160
        && d.MipLevels == 1
        && d.DepthOrArraySize == 1
        && d.SampleDesc.Count == 1
        && d.SampleDesc.Quality == 0
        && matches!(d.Format.0, 27 | 28))
    {
        return false;
    }
    let Some(state) = POST.get_or_init(|| Session::make(dev).map(Mutex::new)) else {
        stop("resources unavailable");
        return false;
    };
    state.lock().is_ok_and(|s| s.available().is_some())
}
// Only the game's serialized present thread writes slots. A slot selected
// here is older than both usable snapshots, including all unretired
// candidates. The output queue never looks further back than one frame.
pub(crate) struct Staged(Record);
impl Staged {
    pub(crate) fn separate(&self) -> bool {
        self.0.separate
    }
}
pub(crate) fn stage(
    list: &ID3D12GraphicsCommandList,
    id: u64,
    plane: &crate::resource::HostTexture,
    src: &ID3D12Resource,
    white: f32,
    visible: bool,
    cut: bool,
) -> Option<Staged> {
    if !selected() {
        return None;
    }
    let state = POST.get()?.as_ref()?;
    let mut lock = state.lock().ok()?;
    let s = &mut *lock;
    let i = s.available()?;
    let seq = s.seq + 1;
    let h = s.record(s.seq);
    // The first source after a discontinuity still uses normal composition.
    let separate = h.slot.is_some() && h.id + 1 == id && selected() && s.history.responsive(s.seq);
    let snap = &mut s.ui[i];
    if visible {
        let (before, after) = crate::barriers::bracket(plane, crate::barriers::ACCESS_COPY_SOURCE);
        crate::barriers::record_textures(list, &before);
        // SAFETY: these are independent compatible 4K single-mip textures.
        // The source is in COPY_SOURCE. The private destination cannot be
        // sampled while writing and returns to read-only state.
        unsafe {
            list.ResourceBarrier(&[transition(
                &snap.image,
                REST,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )]);
            list.CopyResource(&snap.image, src);
            list.ResourceBarrier(&[transition(
                &snap.image,
                D3D12_RESOURCE_STATE_COPY_DEST,
                REST,
            )]);
        }
        crate::barriers::record_textures(list, &after);
    }
    snap.written = seq;
    Some(Staged(Record {
        seq,
        id,
        slot: Some(i),
        separate,
        cut,
        visible,
        white,
    }))
}
pub(crate) fn publish(q: &ID3D12CommandQueue, id: u64, staged: Option<Staged>) {
    let Some(Some(m)) = POST.get() else { return };
    if STOP.load(Acquire) {
        return;
    }
    let Ok(mut lock) = m.lock() else {
        stop("producer lock");
        return;
    };
    let s = &mut *lock;
    if s.halted {
        return;
    }
    let seq = s.seq + 1;
    let r = staged.map(|t| t.0).unwrap_or(Record {
        seq,
        id,
        ..Default::default()
    });
    if r.seq != seq || r.id != id || s.fences().is_none_or(|(ready, _)| seq > ready + 10) {
        stop("producer overrun");
        return;
    }
    let previous = s.record(s.seq);
    ACTIVE.store(r.slot.is_some(), Release);
    // The final graphics list has already been submitted. Even an ordinary
    // frame gets a ready value so it cannot inherit a stale overlay.
    if unsafe { q.Signal(&s.ready, seq) }.is_err() {
        stop("producer signal failed");
        return;
    }
    s.records[(seq % s.records.len() as u64) as usize] = r;
    s.seq = seq;
    if r.separate != previous.separate || r.separate && seq % 450 == 0 {
        tracing::info!(
            id,
            seq,
            active = r.separate,
            outputs = s.serial,
            "Final HUD: source"
        );
    }
}
impl Session {
    fn paint(
        &mut self,
        swap: &IDXGISwapChain4,
        q: &ID3D12CommandQueue,
    ) -> windows::core::Result<()> {
        if self.halted || !selected() {
            return Ok(());
        }
        if self.pending.is_some() {
            stop("overlapping output");
            return Ok(());
        }
        if let Some(prior) = self.queue.as_ref() {
            if prior.as_raw() != q.as_raw() {
                stop("new presentation queue");
                return Ok(());
            }
        } else {
            self.queue = Some(q.clone());
        }
        let Some((ready, done)) = self.fences() else {
            return Ok(());
        };
        let cur = self.record(ready);
        if cur.seq != ready {
            stop("expired submission");
            return Ok(());
        }
        self.pending = Some(ready);
        if !cur.separate {
            return Ok(());
        }
        let prev = self.record(ready.saturating_sub(1));
        let chosen = self.history.next(cur, prev);
        let Some(which) = chosen.slot else {
            stop("missing UI record");
            return Ok(());
        };
        let ui = &mut self.ui[which];
        if chosen.seq != ui.written {
            stop("replaced snapshot");
            return Ok(());
        }
        if !chosen.visible {
            return Ok(());
        }
        let Some((slot, work)) = self
            .work
            .iter_mut()
            .enumerate()
            .find(|(_, b)| b.last <= done)
        else {
            stop("all output buffers in use");
            return Ok(());
        };
        // SAFETY: this queue owns the application's actual flip surface.
        // The preceding submission producing the snapshot has finished.
        // The HUD draw runs immediately before DXGI presents this image.
        unsafe {
            let idx = swap.GetCurrentBackBufferIndex();
            let surface: ID3D12Resource = swap.GetBuffer(idx)?;
            let desc = surface.GetDesc();
            if desc.Width != 3840
                || desc.Height != 2160
                || desc.Format != HDR
                || desc.SampleDesc.Count != 1
                || desc.DepthOrArraySize != 1
                || desc.MipLevels != 1
                || (desc.Flags.0 & D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET.0) == 0
            {
                stop("incompatible surface");
                return Ok(());
            }
            self.device.CreateRenderTargetView(&surface, None, self.rtv);
            work.allocator.Reset()?;
            work.list.Reset(&work.allocator, None)?;
            let list = &work.list;
            list.ResourceBarrier(&[
                transition(
                    &surface,
                    D3D12_RESOURCE_STATE_PRESENT,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                ),
                transition(&self.scene, REST, D3D12_RESOURCE_STATE_COPY_DEST),
            ]);
            list.CopyResource(&self.scene, &surface);
            list.ResourceBarrier(&[
                transition(
                    &surface,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                ),
                transition(&self.scene, D3D12_RESOURCE_STATE_COPY_DEST, REST),
            ]);
            self.shader.record(
                &self.device,
                list,
                self.rtv,
                &ui.image,
                &self.scene,
                chosen.white,
                slot,
            );
            list.ResourceBarrier(&[transition(
                &surface,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                D3D12_RESOURCE_STATE_PRESENT,
            )]);
            list.Close()?;
            work.surface = Some(surface);
            q.ExecuteCommandLists(&[Some(list.cast()?)]);
            self.serial += 1;
            q.Signal(&self.done, self.serial)?;
            ui.last = self.serial;
            work.last = self.serial;
        }
        Ok(())
    }
}
#[unsafe(no_mangle)]
extern "C" fn local_hdr_output(raw: Raw, queue: Raw) {
    if !selected() || TARGET.load(Acquire) != raw as u64 {
        return;
    }
    let Some(Some(state)) = POST.get() else {
        return;
    };
    // SAFETY: borrowed COM references are live for this DXGI call only.
    let swap = unsafe { std::mem::ManuallyDrop::new(IDXGISwapChain4::from_raw(raw)) };
    let q = unsafe { std::mem::ManuallyDrop::new(ID3D12CommandQueue::from_raw(queue)) };
    let Ok(mut lock) = state.lock() else {
        stop("output lock");
        return;
    };
    if let Err(err) = lock.paint(&swap, &q) {
        tracing::warn!(?err, "Final HUD: draw error");
        stop("output error")
    }
}
#[unsafe(no_mangle)]
extern "C" fn local_hdr_complete(raw: Raw, ok: u32) {
    if !selected() || TARGET.load(Acquire) != raw as u64 {
        return;
    }
    let Some(Some(state)) = POST.get() else {
        return;
    };
    let Ok(mut s) = state.lock() else {
        stop("completion lock");
        return;
    };
    if ok == 0 {
        stop("present failed");
        return;
    }
    if let Some(seen) = s.pending.take() {
        s.history.presented(seen);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn rec(seq: u64, late: bool) -> Record {
        Record {
            seq,
            id: seq + 8,
            separate: late,
            cut: false,
            slot: Some((seq % 6) as usize),
            visible: true,
            white: 250.,
        }
    }
    #[test]
    fn one_original_and_two_generated_presentations() {
        let mut h = History::default();
        for i in 2..=4 {
            let cur = rec(i, true);
            let prev = rec(i - 1, true);
            for k in 0..3 {
                let choice = h.next(cur, prev);
                assert_eq!(choice.seq, if i > 2 && k == 0 { i - 1 } else { i });
                h.presented(i);
            }
        }
    }
    #[test]
    fn require_recent_successful_delivery_and_forget_before_cut() {
        let mut h = History::default();
        assert!(!h.responsive(1));
        h.presented(1);
        assert!(h.responsive(1) && h.responsive(2) && h.responsive(3));
        assert!(!h.responsive(4) && !h.responsive(0));
        h.presented(1);
        let mut cur = rec(2, true);
        cur.cut = true;
        assert_eq!(h.next(cur, rec(1, true)).seq, 2);
    }
    #[test]
    fn ordinary_frames_skipped_inputs_and_restarts_never_resurrect_stale_ui() {
        let h = History {
            observed: 77,
            at: 3,
        };
        let cur = rec(78, true);
        let mut prior = rec(77, true);
        assert_eq!(h.next(cur, prior).seq, 77);
        prior.separate = false;
        assert_eq!(h.next(cur, prior).seq, 78);
        prior = rec(77, true);
        assert_eq!(h.next(rec(79, true), prior).seq, 79);
        assert_eq!(h.next(rec(78, false), prior).seq, 78);
        prior.id = 3;
        assert_eq!(h.next(cur, prior).seq, 78);
        prior = rec(77, true);
        prior.visible = false;
        assert_eq!(h.next(cur, prior).seq, 78);
        prior = rec(77, true);
        prior.slot = None;
        assert_eq!(h.next(cur, prior).seq, 78);
        assert_eq!(
            History {
                observed: 77,
                at: 1
            }
            .next(cur, rec(77, true))
            .seq,
            78
        );
    }
}
