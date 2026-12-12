//! Mesh pipelines on a host without mesh shaders (the RX 5000 series and older cards): the
//! mesh program runs as a compute program that writes its primitives and vertices into a
//! buffer (`larp_shader::emit::translate_mesh_compute`), and a vertex shader of ours draws
//! them from there (`larp_shader::emit::mesh_emulation_vs`). `LARP_MESH_EMULATE=1` takes
//! this path on any host, to compare with the real mesh shaders.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use larp_shader::native::StageIo;
use larp_shader::{Container, FourCC};
use windows::Win32::Graphics::Direct3D12::*;

use super::host::HostPipeline;
use super::{Shader, Translated};

pub(crate) struct Compute(pub(crate) HostPipeline);

// SAFETY: the two IUnknown handles in this immutable pipeline are cached
// casts of D3D12 PSO and root signature interfaces, both free-threaded.
unsafe impl Send for Compute {}
// SAFETY: the same D3D12 objects may be bound concurrently on separate lists.
unsafe impl Sync for Compute {}

/// What a mesh pipeline draws with, beside its graphics pipeline.
pub(crate) struct Emulation {
    /// The mesh program as a compute pipeline.
    pub(crate) compute: Arc<Compute>,
    /// Primitive slots per group: the draw has three vertices for each.
    pub(crate) max_primitives: u32,
    /// The bytes of the output buffer each group takes.
    pub(crate) group_bytes: u32,
}

/// Whether mesh pipelines are emulated on a host that has mesh shaders (`has`) or has not.
pub(crate) fn wanted(has: bool) -> bool {
    static FORCED: OnceLock<bool> = OnceLock::new();
    !has || *FORCED
        .get_or_init(|| std::env::var("LARP_MESH_EMULATE").is_ok_and(|v| v.trim() == "1"))
}

/// The compute pipeline of each mesh program, by its hash: many graphics pipelines share one.
static COMPUTE: Mutex<Option<HashMap<String, Option<Arc<Compute>>>>> = Mutex::new(None);

/// The buffer emulated mesh programs write: one, handed out in chunks round and round.
/// A list waits for all vertex and compute work before it first writes a chunk
/// ([`before_writes`]), so whoever had those bytes before has read them; within its chunk
/// it never writes a byte twice.
const RING_BYTES: u64 = 96 << 20;
const CHUNK_BYTES: u64 = 2 << 20;

struct Ring {
    _buffer: ID3D12Resource,
    gpu: u64,
    next: Mutex<u64>,
}

fn ring() -> Option<&'static Ring> {
    static MADE: OnceLock<Option<Ring>> = OnceLock::new();
    MADE.get_or_init(|| {
        let buffer = crate::host::host()?.uav_buffer(crate::hostmem::Pool::Bind, RING_BYTES)?;
        // SAFETY: a live buffer.
        let gpu = unsafe { buffer.GetGPUVirtualAddress() };
        Some(Ring {
            _buffer: buffer,
            gpu,
            next: Mutex::new(0),
        })
    })
    .as_ref()
}

/// What emulation did since the start, for the periodic report: dispatches drawn, their
/// groups, indirect dispatches not drawn, dispatches too big for the ring.
static COUNTS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

pub(crate) fn count_drawn(groups: u32) {
    COUNTS[0].fetch_add(1, Ordering::Relaxed);
    COUNTS[1].fetch_add(u64::from(groups), Ordering::Relaxed);
}

pub(crate) fn count_indirect() {
    COUNTS[2].fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn count_too_big() {
    COUNTS[3].fetch_add(1, Ordering::Relaxed);
}

/// The report's line; none while nothing was emulated.
pub(crate) fn report() -> Option<String> {
    let [drawn, groups, indirect, big] = std::array::from_fn(|i| COUNTS[i].load(Ordering::Relaxed));
    (drawn + indirect + big != 0).then(|| {
        format!(
            "mesh emulation since the start: {drawn} dispatches drawn ({groups} groups); not drawn: {indirect} indirect, \
             {big} too big"
        )
    })
}

/// The part of the ring a title list's host list `list` is writing.
#[derive(Default, Clone, Copy)]
pub(crate) struct Chunk {
    list: u64,
    next: u64,
    end: u64,
}

impl Chunk {
    /// The host address of `bytes` of the ring for host list `list`, and whether they begin a
    /// new chunk (then [`before_writes`] comes first). `None`: more than the ring holds, or
    /// there is no ring.
    pub(crate) fn take(&mut self, list: u64, bytes: u64) -> Option<(u64, bool)> {
        let ring = ring()?;
        if bytes > RING_BYTES {
            return None;
        }
        let new = self.list != list || self.next + bytes > self.end;
        if new {
            let size = bytes.max(CHUNK_BYTES);
            let mut next = ring.next.lock().unwrap_or_else(|e| e.into_inner());
            if *next + size > RING_BYTES {
                *next = 0;
            }
            *self = Chunk {
                list,
                next: *next,
                end: *next + size,
            };
            *next += size;
        }
        let at = self.next;
        self.next += bytes.next_multiple_of(256);
        Some((ring.gpu + at, new))
    }
}

fn barrier(list: &ID3D12GraphicsCommandList7, global: D3D12_GLOBAL_BARRIER) {
    let group = D3D12_BARRIER_GROUP {
        Type: D3D12_BARRIER_TYPE_GLOBAL,
        NumBarriers: 1,
        Anonymous: D3D12_BARRIER_GROUP_0 {
            pGlobalBarriers: &global,
        },
    };
    // SAFETY: an open list; the group points at a barrier that lives through the call.
    unsafe { list.Barrier(&[group]) };
}

/// Before the first write of a chunk: earlier draws have read it.
pub(crate) fn before_writes(list: &ID3D12GraphicsCommandList7) {
    barrier(
        list,
        D3D12_GLOBAL_BARRIER {
            SyncBefore: D3D12_BARRIER_SYNC_VERTEX_SHADING | D3D12_BARRIER_SYNC_COMPUTE_SHADING,
            SyncAfter: D3D12_BARRIER_SYNC_COMPUTE_SHADING,
            AccessBefore: D3D12_BARRIER_ACCESS_SHADER_RESOURCE
                | D3D12_BARRIER_ACCESS_UNORDERED_ACCESS,
            AccessAfter: D3D12_BARRIER_ACCESS_UNORDERED_ACCESS,
        },
    );
}

/// After a dispatch: its draw's vertex shader reads what it wrote.
pub(crate) fn after_writes(list: &ID3D12GraphicsCommandList7) {
    barrier(
        list,
        D3D12_GLOBAL_BARRIER {
            SyncBefore: D3D12_BARRIER_SYNC_COMPUTE_SHADING,
            SyncAfter: D3D12_BARRIER_SYNC_VERTEX_SHADING,
            AccessBefore: D3D12_BARRIER_ACCESS_UNORDERED_ACCESS,
            AccessAfter: D3D12_BARRIER_ACCESS_SHADER_RESOURCE,
        },
    );
}

/// A shader of ours in the place of a title's: `hash` is not a program's, so nothing is found
/// by it.
fn ours(stage: &'static str, hash: String, translated: Translated) -> Arc<Shader> {
    let mut translated = translated;
    *translated.dxil.get_mut().unwrap_or_else(|e| e.into_inner()) =
        Some(Arc::from(std::mem::take(&mut translated.host.dxil)));
    let cell = OnceLock::new();
    let _ = cell.set(Some(translated));
    Arc::new(Shader {
        stage,
        hash,
        cull: false,
        builder_spilled: OnceLock::new(),
        unreplaced: OnceLock::new(),
        container: Vec::new(),
        translated: cell,
        compile_started: Default::default(),
        quad: OnceLock::new(),
    })
}

fn compute_pipeline(ms: &Shader) -> Result<Arc<Compute>, String> {
    let kept = |hash: &str| {
        COMPUTE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_or_insert_with(HashMap::new)
            .get(hash)
            .cloned()
    };
    let refused = || "its compute pipeline was refused".to_owned();
    if let Some(made) = kept(&ms.hash) {
        return made.ok_or_else(refused);
    }
    let host = crate::shader_cache::host_shader_mesh_compute(&ms.container)?;
    let c = Container::parse(&ms.container).map_err(|e| e.to_string())?;
    let part = c.part(FourCC::DXIL).ok_or("no DXIL part")?;
    let programs = larp_shader::native_programs(part.data).map_err(|e| e.to_string())?;
    let threads = programs.iter().find_map(|p| match &p.io {
        StageIo::Ms(io) => Some([io.threads, 1, 1]),
        _ => None,
    });
    let mut translated = super::native_half(host, programs);
    translated.threads = threads;
    let shader = ours("compute", format!("{}-mesh-cs", ms.hash), translated);
    // Even a blob-only warm of the outer graphics pipeline needs a live
    // inner compute PSO. Skipping it would cache a refusal for this hash.
    let made = super::blobs::unless_on_disk(false, || HostPipeline::new(&[shader], None, false))
        .0
        .map(Compute)
        .map(Arc::new);
    COMPUTE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(HashMap::new)
        .entry(ms.hash.clone())
        .or_insert(made)
        .clone()
        .ok_or_else(refused)
}

/// The vertex shader and compute pipeline that stand for mesh shader `ms` in a pipeline with
/// pixel shader `ps`.
pub(super) fn of(ms: &Shader, ps: Option<&[u8]>) -> Result<(Arc<Shader>, Emulation), String> {
    crate::descriptor::host::probe_view_limit();
    // The program as a mesh shader: its signatures say where its outputs lie.
    let native = crate::shader_cache::host_shader(&ms.container)?;
    let vs = larp_shader::emit::mesh_emulation_vs(&native.dxil, ps).map_err(|e| e.to_string())?;
    let compute = compute_pipeline(ms)?;
    let translated = Translated {
        host: vs.shader,
        used: Vec::new(),
        stores: false,
        stores_by_address: false,
        stores_images: false,
        threads: None,
        replaced: false,
        plan: OnceLock::new(),
        dxil: Mutex::new(None),
    };
    let shader = ours("vertex", format!("{}-mesh-vs", ms.hash), translated);
    Ok((
        shader,
        Emulation {
            compute,
            max_primitives: vs.max_primitives,
            group_bytes: vs.group_bytes,
        },
    ))
}
