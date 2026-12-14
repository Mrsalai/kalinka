//! Mesh pipelines on a host without mesh shaders, adapted from larp-amd. The
//! mesh program runs as a compute program that writes its primitives and vertices into a
//! buffer (`larp_shader::emit::translate_mesh_compute`), and a vertex shader of ours draws
//! them from there (`larp_shader::emit::mesh_emulation_vs`). `LARP_MESH_EMULATE=1` takes
//! this path on any host, to compare with the real mesh shaders.

use std::collections::HashMap;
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

/// All emulated draws run on the graphics queue. Reuse the same storage in
/// queue order, including when the group count never leaves the GPU.
const OUTPUT_BYTES: u32 = 96 << 20;

impl Emulation {
    pub(crate) fn group_limit(&self) -> u32 {
        (OUTPUT_BYTES / self.group_bytes).min(65_535)
    }
}

pub(crate) fn output() -> Option<u64> {
    static BUFFER: OnceLock<Option<ID3D12Resource>> = OnceLock::new();
    let buffer = BUFFER
        .get_or_init(|| {
            crate::host::host()?.uav_buffer(crate::hostmem::Pool::Bind, u64::from(OUTPUT_BYTES))
        })
        .as_ref()?;
    // SAFETY: the buffer stays alive for the lifetime of the host.
    Some(unsafe { buffer.GetGPUVirtualAddress() })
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

/// Wait for earlier vertex reads before reusing the output buffer.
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
    // Compute PSOs always stay live during a blob-only warm. Preserve the
    // outer graphics label and its warm state across the nested creation.
    let outer = super::blobs::label_now();
    let made = HostPipeline::new(&[shader], None, false)
        .map(Compute)
        .map(Arc::new);
    super::blobs::label(outer);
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
    let native = ms
        .dxil_bytes(false, true)
        .ok_or("missing mesh translation")?;
    let vs = larp_shader::emit::mesh_emulation_vs(&native, ps).map_err(|e| e.to_string())?;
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
