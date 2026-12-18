//! The display planes of a present, drawn into the window's back buffer.
//!
//! The title hands the display one or two planes with each present
//! (`frame_end`): its back buffer, and, where its video settings ask for a
//! user interface of its own size (its Series S preset does), a second
//! back buffer that its HUD phase draws the whole interface into: start
//! screen, menus, map, HUD (`pass_rphase_hud_postfx_q`; with one plane it
//! draws the interface into a target of its own and lays that over its
//! back buffer itself). Each plane covers the whole screen (the placement
//! it passes is the constant 0, 0, 1, 1) whatever its size, and the
//! console's display lays them over each other.
//!
//! The window's back buffer has the first plane's resolution. Later planes
//! are sampled over the full buffer and blended in the order the title
//! gives them, so a 4K interface scales to a 1080p scene. The interface is
//! premultiplied by its alpha when drawn into its cleared target, so the
//! SDR composition uses blend factors one and one minus source alpha.
//! On an HDR10 pair we instead sample the original scene and apply the
//! coverage in linear light. Multiplying PQ codes by alpha crushes text.
//!
//! In HDR10 the title can supply its interface first. The queue selects
//! the PQ scene as base before this module ever sees the UI. Alpha uses
//! the same coordinates and sampler as the visible UI, without tonemapping.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

const SOURCE: &str = r#"
Texture2D<float4> plane : register(t0);
Texture2D<float4> background : register(t1);
SamplerState stretch : register(s0);
cbuffer Params : register(b0) {
    float paper_white_nits;
    uint flags;
};
struct Corner {
    float4 at : SV_Position;
    float2 uv : TEXCOORD0;
};
Corner corner(uint i : SV_VertexID) {
    Corner c;
    c.uv = float2(float(i & 1), float(i >> 1)) * 2.0;
    c.at = float4(c.uv.x * 2.0 - 1.0, 1.0 - c.uv.y * 2.0, 0.0, 1.0);
    return c;
}
float3 linear_to_pq(float3 nits) {
    float3 y = saturate(nits / 10000.0);
    float3 p = pow(y, 0.1593017578125);
    return pow((0.8359375 + 18.8515625 * p) / (1.0 + 18.6875 * p), 78.84375);
}
float3 pq_to_linear(float3 code) {
    float3 p = pow(saturate(code), 1.0 / 78.84375);
    return 10000.0 * pow(max(p - 0.8359375, 0.0) / (18.8515625 - 18.6875 * p),
                         1.0 / 0.1593017578125);
}
// The game renders premultiplied SDR code values into an 8-bit UNORM plane.
// Resolve coverage separately from the non-linear colour conversion.
float3 ui_nits(float4 col) {
    float3 straight = col.rgb / max(col.a, 1e-4);
    float3 lin709 = pow(saturate(straight), 2.2);
    return paper_white_nits * float3(
        0.6274039 * lin709.r + 0.3292830 * lin709.g + 0.0433131 * lin709.b,
        0.0690973 * lin709.r + 0.9195404 * lin709.g + 0.0113623 * lin709.b,
        0.0163914 * lin709.r + 0.0880133 * lin709.g + 0.8955953 * lin709.b
    );
}
float4 composite(Corner c) : SV_Target {
    int3 at = int3(c.at.xy, 0);
    float4 ui = plane.Load(at);
    float4 scene = background.Load(at);
    // Uncovered pixels bypass both transfer functions, including the blacks.
    [branch] if (ui.a <= 0.0) return scene;
    float3 light = ui_nits(ui);
    [branch] if (ui.a < 1.0) light = lerp(pq_to_linear(scene.rgb), light, ui.a);
    return float4(linear_to_pq(light), ui.a + scene.a * (1.0 - ui.a));
}
float4 texel(Corner c) : SV_Target {
    float4 col = plane.Sample(stretch, c.uv);
    // flags & 2: SDR UI plane over HDR10 PQ back buffer (un-premultiply before sRGB->PQ, then re-premultiply)
    if ((flags & 2u) != 0u) {
        float alpha = saturate(col.a);
        col.rgb = linear_to_pq(ui_nits(col)) * alpha;
        col.a = alpha;
    }
    return col;
}
"#;

/// Views of planes, in a heap of ours used as a ring: a view lasts until
/// its list has run. Reserve two adjacent views per draw even for the
/// single-source entries, maintaining the original 64-draw lifetime.
const VIEWS: u32 = 2 * 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Copy,
    Blend,
    Composite,
}

/// What the planes are drawn with: the heap of their views, the root
/// signature, and a pipeline for each back buffer format, blending or not
/// (`None`: the host refused).
struct Pass {
    views: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: u32,
    next: AtomicU32,
    root: ID3D12RootSignature,
    made: Mutex<Vec<(i32, Op, Option<ID3D12PipelineState>)>>,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

fn pass(device: &ID3D12Device) -> Option<&'static Pass> {
    static PASS: OnceLock<Option<Pass>> = OnceLock::new();
    PASS.get_or_init(|| match Pass::new(device) {
        Ok(pass) => Some(pass),
        Err(e) => {
            tracing::warn!(error = %e, "present planes: nothing to draw them with, only the first is shown, if it has the window's size");
            None
        }
    })
    .as_ref()
}

impl Pass {
    fn new(device: &ID3D12Device) -> windows::core::Result<Pass> {
        let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        let range = D3D12_DESCRIPTOR_RANGE {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
            NumDescriptors: 2,
            BaseShaderRegister: 0,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: D3D12_DESCRIPTOR_RANGE_OFFSET_APPEND,
        };
        let params = [
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                        NumDescriptorRanges: 1,
                        pDescriptorRanges: &range,
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
            },
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    Constants: D3D12_ROOT_CONSTANTS {
                        ShaderRegister: 0,
                        RegisterSpace: 0,
                        Num32BitValues: 2,
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
            },
        ];
        let sampler = D3D12_STATIC_SAMPLER_DESC {
            Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            ComparisonFunc: D3D12_COMPARISON_FUNC_NEVER,
            MaxLOD: f32::MAX,
            ShaderRegister: 0,
            RegisterSpace: 0,
            ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
            ..Default::default()
        };
        let desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: params.len() as u32,
            pParameters: params.as_ptr(),
            NumStaticSamplers: 1,
            pStaticSamplers: &sampler,
            Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
        };
        // SAFETY: the description points at the live parameter, range and
        // sampler; the blob's bytes are used before it is dropped; plain
        // heap creation and queries.
        unsafe {
            let mut blob: Option<windows::Win32::Graphics::Direct3D::ID3DBlob> = None;
            D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)?;
            let blob = blob.ok_or_else(windows::core::Error::empty)?;
            let bytes = std::slice::from_raw_parts(
                blob.GetBufferPointer().cast::<u8>(),
                blob.GetBufferSize(),
            );
            let root: ID3D12RootSignature = device.CreateRootSignature(0, bytes)?;
            let views: ID3D12DescriptorHeap =
                device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: kind,
                    NumDescriptors: VIEWS,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })?;
            Ok(Pass {
                cpu: views.GetCPUDescriptorHandleForHeapStart().ptr,
                gpu: views.GetGPUDescriptorHandleForHeapStart().ptr,
                step: device.GetDescriptorHandleIncrementSize(kind),
                views,
                next: AtomicU32::new(0),
                root,
                made: Mutex::default(),
            })
        }
    }

    /// Each output format can have a copy, fixed-function blend or linear composite.
    fn pipeline(
        &self,
        device: &ID3D12Device,
        format: DXGI_FORMAT,
        op: Op,
    ) -> Option<ID3D12PipelineState> {
        let mut made = self.made.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, _, pipeline)) = made.iter().find(|m| (m.0, m.1) == (format.0, op)) {
            return pipeline.clone();
        }
        let pipeline = match self.make(device, format, op) {
            Ok(pipeline) => Some(pipeline),
            Err(e) => {
                tracing::warn!(error = %e, format = format.0, ?op, "present planes: pipeline unavailable");
                None
            }
        };
        made.push((format.0, op, pipeline.clone()));
        pipeline
    }

    fn make(
        &self,
        device: &ID3D12Device,
        format: DXGI_FORMAT,
        op: Op,
    ) -> windows::core::Result<ID3D12PipelineState> {
        use windows::core::s;
        let vs = crate::host::compile(SOURCE, s!("corner"), s!("vs_5_1"))?;
        let entry = match op {
            Op::Composite => s!("composite"),
            _ => s!("texel"),
        };
        let ps = crate::host::compile(SOURCE, entry, s!("ps_5_1"))?;
        let code = |bytes: &[u8]| D3D12_SHADER_BYTECODE {
            pShaderBytecode: bytes.as_ptr().cast(),
            BytecodeLength: bytes.len(),
        };
        let mut blending = D3D12_BLEND_DESC::default();
        blending.RenderTarget[0] = D3D12_RENDER_TARGET_BLEND_DESC {
            BlendEnable: (op == Op::Blend).into(),
            SrcBlend: D3D12_BLEND_ONE,
            DestBlend: D3D12_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D12_BLEND_OP_ADD,
            SrcBlendAlpha: D3D12_BLEND_ONE,
            DestBlendAlpha: D3D12_BLEND_INV_SRC_ALPHA,
            BlendOpAlpha: D3D12_BLEND_OP_ADD,
            LogicOp: D3D12_LOGIC_OP_NOOP,
            RenderTargetWriteMask: D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8,
            ..Default::default()
        };
        let mut targets = [DXGI_FORMAT_UNKNOWN; 8];
        targets[0] = format;
        // SAFETY: the description points at live data through the call.
        unsafe {
            let desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&self.root),
                VS: code(&vs[..]),
                PS: code(&ps[..]),
                BlendState: blending,
                SampleMask: u32::MAX,
                RasterizerState: D3D12_RASTERIZER_DESC {
                    FillMode: D3D12_FILL_MODE_SOLID,
                    CullMode: D3D12_CULL_MODE_NONE,
                    DepthClipEnable: true.into(),
                    ..Default::default()
                },
                PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
                NumRenderTargets: 1,
                RTVFormats: targets,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                ..Default::default()
            };
            device.CreateGraphicsPipelineState(&desc)
        }
    }
}

/// Prepare all fallible resources before putting either source into SRV
/// state. The caller keeps the original copy + blend path on failure.
pub(crate) struct HdrPair<'a> {
    pass: &'a Pass,
    pipeline: ID3D12PipelineState,
    scene: &'a ID3D12Resource,
    ui: &'a ID3D12Resource,
    viewed: DXGI_FORMAT,
}

fn pair_formats(scene: DXGI_FORMAT, viewed: DXGI_FORMAT) -> bool {
    scene == DXGI_FORMAT_R10G10B10A2_UNORM
        && matches!(
            viewed,
            DXGI_FORMAT_R8G8B8A8_UNORM | DXGI_FORMAT_B8G8R8A8_UNORM
        )
}

pub(crate) fn hdr_pair<'a>(
    device: &ID3D12Device,
    scene: &'a ID3D12Resource,
    format: DXGI_FORMAT,
    ui: &'a ID3D12Resource,
    viewed: DXGI_FORMAT,
) -> Option<HdrPair<'a>> {
    if !crate::hdr::hdr_active() || !pair_formats(format, viewed) {
        return None;
    }
    // SAFETY: a live plane held by the present. Only allow a typed or
    // typeless 10-bit SRV, never reinterpret a UINT or a copy-only target.
    let desc = unsafe { scene.GetDesc() };
    if !matches!(
        desc.Format,
        DXGI_FORMAT_R10G10B10A2_UNORM | DXGI_FORMAT_R10G10B10A2_TYPELESS
    ) || desc.Flags.0 & D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE.0 != 0
        || desc.SampleDesc.Count != 1
    {
        return None;
    }
    let pass = pass(device)?;
    let pipeline = pass.pipeline(device, format, Op::Composite)?;
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| {
        tracing::info!(
            ui_format = viewed.0,
            paper_white = crate::hdr::paper_white(),
            "HDR HUD: compositing the paired UI in linear light"
        );
    });
    Some(HdrPair {
        pass,
        pipeline,
        scene,
        ui,
        viewed,
    })
}

impl HdrPair<'_> {
    pub(crate) fn record(
        &self,
        device: &ID3D12Device,
        list: &ID3D12GraphicsCommandList,
        target: D3D12_CPU_DESCRIPTOR_HANDLE,
        size: [u32; 2],
        paper_white: f32,
    ) {
        issue(
            device,
            self.pass,
            &self.pipeline,
            list,
            target,
            size,
            self.ui,
            self.viewed,
            Some(self.scene),
            1,
            paper_white,
        );
    }
}

/// Records into `list`, a list of the layer's own, the draw of `plane`
/// over all of `back`: `back` a render target of `size` and `format`,
/// `plane` readable by pixel shaders and viewed as `viewed`; blended over
/// what `back` holds (`blend`) or in place of it. The draw sets the list's
/// descriptor heap, root signature, pipeline, target, viewport, scissor
/// and topology and puts none of them back. False if nothing was drawn.
pub(crate) fn record(
    host: &crate::host::Host,
    list: &ID3D12GraphicsCommandList,
    back: &ID3D12Resource,
    size: [u32; 2],
    format: DXGI_FORMAT,
    plane: &ID3D12Resource,
    viewed: DXGI_FORMAT,
    blend: bool,
) -> bool {
    let Some(pass) = pass(&host.device) else {
        return false;
    };
    draw(
        &host.device,
        pass,
        list,
        host.rtv(0, Some(back), None),
        size,
        format,
        plane,
        viewed,
        blend,
        crate::hdr::hdr_active(),
        crate::hdr::paper_white(),
    )
}

#[allow(clippy::too_many_arguments)]
fn draw(
    device: &ID3D12Device,
    pass: &Pass,
    list: &ID3D12GraphicsCommandList,
    target: D3D12_CPU_DESCRIPTOR_HANDLE,
    size: [u32; 2],
    format: DXGI_FORMAT,
    plane: &ID3D12Resource,
    viewed: DXGI_FORMAT,
    blend: bool,
    hdr: bool,
    paper_white: f32,
) -> bool {
    let op = if blend { Op::Blend } else { Op::Copy };
    let Some(pipeline) = pass.pipeline(device, format, op) else {
        return false;
    };
    let flags = if hdr && blend {
        2
    } else if hdr {
        1
    } else {
        0
    };
    issue(
        device,
        pass,
        &pipeline,
        list,
        target,
        size,
        plane,
        viewed,
        None,
        flags,
        paper_white,
    );
    true
}

#[allow(clippy::too_many_arguments)]
fn issue(
    device: &ID3D12Device,
    pass: &Pass,
    pipeline: &ID3D12PipelineState,
    list: &ID3D12GraphicsCommandList,
    target: D3D12_CPU_DESCRIPTOR_HANDLE,
    size: [u32; 2],
    plane: &ID3D12Resource,
    viewed: DXGI_FORMAT,
    background: Option<&ID3D12Resource>,
    flags: u32,
    paper_white: f32,
) {
    let slot = pass.next.fetch_add(2, Ordering::Relaxed) % VIEWS;
    let view = D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: viewed,
        ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D12_TEX2D_SRV {
                MostDetailedMip: 0,
                MipLevels: 1,
                ..Default::default()
            },
        },
    };
    let cpu = D3D12_CPU_DESCRIPTOR_HANDLE {
        ptr: pass.cpu + (slot * pass.step) as usize,
    };
    let gpu = D3D12_GPU_DESCRIPTOR_HANDLE {
        ptr: pass.gpu + u64::from(slot * pass.step),
    };
    // SAFETY: an open list; a slot of our heap; live resources and objects
    // (the pass's own live as long as the process).
    unsafe {
        device.CreateShaderResourceView(plane, Some(&view), cpu);
        crate::shows::wrote(cpu, Some(plane), "as a pass's view of a plane");
        let next = D3D12_CPU_DESCRIPTOR_HANDLE {
            ptr: cpu.ptr + pass.step as usize,
        };
        let other = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_R10G10B10A2_UNORM,
            ..view
        };
        device.CreateShaderResourceView(background, Some(&other), next);
        crate::shows::wrote(next, background, "as a pass's optional HDR scene");
        list.SetDescriptorHeaps(&[Some(pass.views.clone())]);
        list.SetGraphicsRootSignature(&pass.root);
        list.SetPipelineState(pipeline);
        list.SetGraphicsRootDescriptorTable(0, gpu);
        let constants = [paper_white.to_bits(), flags];
        list.SetGraphicsRoot32BitConstants(1, constants.len() as u32, constants.as_ptr().cast(), 0);
        list.OMSetRenderTargets(1, Some(&target), false, None);
        list.RSSetViewports(&[D3D12_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: size[0] as f32,
            Height: size[1] as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        }]);
        list.RSSetScissorRects(&[RECT {
            left: 0,
            top: 0,
            right: size[0] as i32,
            bottom: size[1] as i32,
        }]);
        list.IASetPrimitiveTopology(windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY(
            4,
        ));
        list.DrawInstanced(3, 1, 0, 0);
    }
}

/// A distinct set of shader-visible views for the presentation queue.
/// A slot belongs to one output list until its fence completes.
pub(crate) struct FinalPass {
    pass: Pass,
    pipeline: ID3D12PipelineState,
}
impl FinalPass {
    pub(crate) fn new(device: &ID3D12Device) -> Option<Self> {
        let pass = Pass::new(device).ok()?;
        let pipeline = pass.pipeline(device, DXGI_FORMAT_R10G10B10A2_UNORM, Op::Composite)?;
        Some(Self { pass, pipeline })
    }
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn record(
        &mut self,
        dev: &ID3D12Device,
        list: &ID3D12GraphicsCommandList,
        rtv: D3D12_CPU_DESCRIPTOR_HANDLE,
        ui: &ID3D12Resource,
        scene: &ID3D12Resource,
        white: f32,
        slot: usize,
    ) {
        debug_assert!(slot < VIEWS as usize / 2);
        self.pass.next.store(slot as u32 * 2, Ordering::Relaxed);
        issue(
            dev,
            &self.pass,
            &self.pipeline,
            list,
            rtv,
            [3840, 2160],
            ui,
            DXGI_FORMAT_R8G8B8A8_UNORM,
            Some(scene),
            1,
            white,
        );
    }
}

#[cfg(test)]
mod final_tests {
    use super::*;
    #[test]
    fn only_pq_with_an_sdr_code_plane_is_a_linear_pair() {
        let pq = DXGI_FORMAT_R10G10B10A2_UNORM;
        assert!(pair_formats(pq, DXGI_FORMAT_R8G8B8A8_UNORM));
        assert!(!pair_formats(pq, DXGI_FORMAT_R8G8B8A8_UNORM_SRGB));
        assert!(!pair_formats(pq, pq));
    }
    #[test]
    fn compile_composite() -> windows::core::Result<()> {
        use windows::core::s;
        crate::host::compile(SOURCE, s!("composite"), s!("ps_5_1"))?;
        Ok(())
    }
}
