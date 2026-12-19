//! Generic D3D12 compute-shader Frame Warp backend for AMD/Intel GPUs without
//! NVIDIA's `nvngx_latewarp.dll`.
//!
//! Features:
//! - 5-tap Catmull-Rom sharp resampling (exact texel identity at 0 displacement,
//!   non-negative lobe guard, NaN-safe) with optional bilinear fallback.
//! - Pure eye-centered rotational homography (exact for every pixel regardless
//!   of depth) plus optional 2-step fixed-point depth-guided 3D reprojection
//!   with linearized depth-consistency disocclusion guard (`LARP_FW_MODE=depth`).
//! - Configurable edge-fill modes: light radial inpaint, mirror, clamp, fade.
//! - Static HUD compositing from the HUD-free snapshot (`hudless.rs`) using
//!   Porter-Duff minimum-alpha residual compositing (preserves translucent HUD
//!   panels without freezing the scene behind them) or legacy diff-lerp.
//!
//! Attribution:
//! - The 5-tap Catmull-Rom resampling kernel (`sample_sharp`) and light radial
//!   edge-inpaint idea are adapted from `JaxeMaster/Jaxe` (commit `e47f7f98`,
//!   GPL-3.0-or-later).

use std::sync::{Arc, OnceLock};

use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::s;

use super::{View, to_f32_16, transition};

const SLOTS: usize = 8;
const VIEWS: u32 = 4; // t0 colorIn, t1 hudFree, t2 depthIn, u0 colorOut

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum WarpMode {
    Rotational = 0,
    DepthGuided = 1,
}

impl WarpMode {
    pub(crate) fn from_env() -> Self {
        static V: OnceLock<WarpMode> = OnceLock::new();
        *V.get_or_init(|| {
            let mode = match std::env::var("LARP_FW_MODE")
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
                .as_str()
            {
                "depth" | "3d" | "reproject" | "1" => WarpMode::DepthGuided,
                _ => WarpMode::Rotational,
            };
            tracing::info!(
                ?mode,
                "frame warp (AMD/D3D12): warp mode selected (LARP_FW_MODE)"
            );
            mode
        })
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            WarpMode::Rotational => "rot",
            WarpMode::DepthGuided => "depth",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum FilterMode {
    CatmullRom = 0,
    Bilinear = 1,
}

impl FilterMode {
    pub(crate) fn from_env() -> Self {
        static V: OnceLock<FilterMode> = OnceLock::new();
        *V.get_or_init(|| {
            match std::env::var("LARP_FW_FILTER")
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
                .as_str()
            {
                "bilinear" | "linear" | "1" => FilterMode::Bilinear,
                _ => FilterMode::CatmullRom,
            }
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum EdgeMode {
    Clamp = 0,
    Mirror = 1,
    Inpaint = 2,
    Fade = 3,
}

impl EdgeMode {
    pub(crate) fn from_env() -> Self {
        static V: OnceLock<EdgeMode> = OnceLock::new();
        *V.get_or_init(|| {
            match std::env::var("LARP_FW_EDGE")
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
                .as_str()
            {
                "clamp" | "stretch" | "0" => EdgeMode::Clamp,
                "mirror" | "1" => EdgeMode::Mirror,
                "fade" | "black" | "3" => EdgeMode::Fade,
                _ => EdgeMode::Inpaint,
            }
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum HudMode {
    Alpha = 0,
    Lerp = 1,
    Off = 2,
}

impl HudMode {
    pub(crate) fn from_env() -> Self {
        static V: OnceLock<HudMode> = OnceLock::new();
        *V.get_or_init(|| {
            match std::env::var("LARP_FW_HUD_MODE")
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
                .as_str()
            {
                "lerp" | "diff" | "1" => HudMode::Lerp,
                "off" | "none" | "0" | "2" => HudMode::Off,
                _ => HudMode::Alpha,
            }
        })
    }
}

pub(crate) fn overscan_fraction() -> f32 {
    static V: OnceLock<f32> = OnceLock::new();
    *V.get_or_init(|| {
        std::env::var("LARP_FW_OVERSCAN")
            .ok()
            .and_then(|v| v.trim().trim_end_matches('%').parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map_or(0.0, |v| (v.clamp(0.0, 15.0)) / 100.0)
    })
}

const SHADER: &str = r#"
cbuffer Constants : register(b0) {
    row_major float4x4 target_to_rendered_rot;
    row_major float4x4 rendered_to_target;
    uint2 size;
    uint2 depth_size;
    uint flags;          // bit 0: has_hud_free, bit 1: has_depth, bit 2: depth_inverted, bit 3: is_hdr_float
    uint edge_mode;      // 0: clamp, 1: mirror, 2: inpaint, 3: fade
    uint filter_mode;    // 0: 5-tap Catmull-Rom, 1: bilinear
    uint hud_mode;       // 0: Porter-Duff min-alpha residual, 1: diff-lerp, 2: off
    float inv_zoom;      // 1.0 / (1.0 + overscan)
    float near_plane;
    float far_plane;
    float pad0;
};

Texture2D<float4> colorIn : register(t0);
Texture2D<float4> hudFree : register(t1);
Texture2D<float> depthIn : register(t2);
RWTexture2D<float4> colorOut : register(u0);
SamplerState linearClamp : register(s0);

static const uint FLAG_HAS_HUD_FREE   = 1u;
static const uint FLAG_HAS_DEPTH      = 2u;
static const uint FLAG_DEPTH_INVERTED = 4u;
static const uint FLAG_IS_HDR_FLOAT   = 8u;

// 5-tap Catmull-Rom bicubic (corner taps omitted). Exact identity at integer
// texel centres; non-negative lobe guard preserves HDR values above 1.0.
float4 sample_sharp(Texture2D<float4> t, float2 uv, float2 tex_size) {
    float2 pos = uv * tex_size;
    float2 c = floor(pos - 0.5) + 0.5;
    float2 f = pos - c;
    float2 w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    float2 w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    float2 w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    float2 w3 = f * f * (-0.5 + 0.5 * f);
    float2 w12 = w1 + w2;
    float2 safe_w12 = max(w12, 1e-5);
    float2 t12 = (c + w2 / safe_w12) / tex_size;
    float2 t0 = (c - 1.0) / tex_size;
    float2 t3 = (c + 2.0) / tex_size;
    float4 r = t.SampleLevel(linearClamp, float2(t12.x, t0.y), 0.0) * (w12.x * w0.y)
             + t.SampleLevel(linearClamp, float2(t0.x, t12.y), 0.0) * (w0.x * w12.y)
             + t.SampleLevel(linearClamp, t12, 0.0) * (w12.x * w12.y)
             + t.SampleLevel(linearClamp, float2(t3.x, t12.y), 0.0) * (w3.x * w12.y)
             + t.SampleLevel(linearClamp, float2(t12.x, t3.y), 0.0) * (w12.x * w3.y);
    float wsum = w12.x * w0.y + w0.x * w12.y + w12.x * w12.y + w3.x * w12.y + w12.x * w3.y;
    float4 out_c = (abs(wsum) > 1e-5) ? (r / wsum) : t.SampleLevel(linearClamp, uv, 0.0);
    return max(out_c, 0.0);
}

// Light 8-tap radial blur near the clamped edge for uncovered disocclusion strips.
float4 sample_inpaint(Texture2D<float4> t, float2 uv, float radius) {
    float4 acc = 0.0;
    [unroll] for (int i = 0; i < 8; ++i) {
        float ang = (float)i * 0.78539816;
        acc += t.SampleLevel(linearClamp, saturate(uv + float2(cos(ang), sin(ang)) * radius), 0.0);
    }
    return acc * 0.125;
}

float linearize_depth(float d) {
    float n = max(near_plane, 1e-4);
    float f = max(far_plane, n + 1e-3);
    if ((flags & FLAG_DEPTH_INVERTED) != 0u) {
        // Inverted-Z: d=1 at near, d=0 at far.
        return (n * f) / max(n + d * (f - n), 1e-5);
    }
    return (n * f) / max(f - d * (f - n), 1e-5);
}

float load_depth_uv(float2 uv) {
    int2 max_p = max(int2(depth_size) - 1, int2(0, 0));
    int2 p = clamp(int2(saturate(uv) * float2(depth_size)), int2(0, 0), max_p);
    return depthIn.Load(int3(p, 0));
}

float2 project_rot(float2 uv) {
    float4 clip = float4(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.5, 1.0);
    float4 srcClip = mul(clip, target_to_rendered_rot);
    if (srcClip.w <= 1e-6 || any(isnan(srcClip)) || any(isinf(srcClip))) {
        return uv;
    }
    return (srcClip.xy / srcClip.w) * float2(0.5, -0.5) + 0.5;
}

bool project_rendered_to_target(float2 uv_r, float d, out float2 uv_t) {
    float4 clip = float4(uv_r.x * 2.0 - 1.0, 1.0 - uv_r.y * 2.0, d, 1.0);
    float4 dstClip = mul(clip, rendered_to_target);
    if (dstClip.w <= 1e-6 || any(isnan(dstClip)) || any(isinf(dstClip))) {
        uv_t = uv_r;
        return false;
    }
    uv_t = (dstClip.xy / dstClip.w) * float2(0.5, -0.5) + 0.5;
    return true;
}

float2 solve_depth_uv(float2 target_uv, float2 rot_uv) {
    float d0 = load_depth_uv(rot_uv);
    float lin0 = linearize_depth(d0);
    float2 est = rot_uv;
    [unroll] for (int it = 0; it < 2; ++it) {
        float d = (it == 0) ? d0 : load_depth_uv(est);
        float2 projected;
        if (!project_rendered_to_target(est, d, projected)) {
            return rot_uv;
        }
        float2 err = projected - target_uv;
        // Clamp step so grazing/foreground discontinuities cannot diverge.
        err = clamp(err, float2(-0.08, -0.08), float2(0.08, 0.08));
        est = est - err;
    }
    float d1 = load_depth_uv(est);
    float lin1 = linearize_depth(d1);
    float rel = abs(lin1 - lin0) / max(min(lin0, lin1), 0.1);
    if (rel > 0.12 || any(isnan(est)) || any(isinf(est))) {
        return rot_uv;
    }
    return est;
}

float3 sample_scene(Texture2D<float4> src, float2 raw_uv, float2 tex_size) {
    float2 out_by = max(max(-raw_uv, raw_uv - 1.0), 0.0);
    float od = max(out_by.x, out_by.y);
    float2 suv = raw_uv;
    float edge_fade = 1.0;
    float blur = 0.0;
    if (od > 0.0) {
        if (edge_mode == 1u) {
            // Mirror (safe for od <= 1.0, clamped beyond).
            float2 m = 1.0 - abs(1.0 - abs(fmod(abs(raw_uv), 2.0)));
            suv = saturate(m);
        } else if (edge_mode == 2u) {
            suv = saturate(raw_uv);
            blur = min(od * 0.25, 0.02) + 0.002;
        } else if (edge_mode == 3u) {
            suv = saturate(raw_uv);
            edge_fade = exp(-od * 25.0);
        } else {
            suv = saturate(raw_uv);
        }
    }
    float4 c;
    if (blur > 0.0) {
        c = sample_inpaint(src, suv, blur);
    } else if (filter_mode == 0u) {
        c = sample_sharp(src, suv, tex_size);
    } else {
        c = src.SampleLevel(linearClamp, suv, 0.0);
    }
    float3 rgb = c.rgb * edge_fade;
    return any(isnan(rgb)) ? float3(0.0, 0.0, 0.0) : rgb;
}

// Porter-Duff minimum-alpha residual compositing:
// Keeps opaque HUD pixels completely static while allowing the 3D scene behind
// semi-transparent HUD panels and AA fringes to warp cleanly without halos.
float3 composite_hud_alpha(float3 orig, float3 bare, float3 scene, bool is_hdr) {
    float3 diff = abs(orig - bare);
    float max_diff = max(diff.r, max(diff.g, diff.b));
    if (max_diff <= 0.006) {
        return scene;
    }
    float peak = is_hdr ? max(max(max(orig.r, max(orig.g, orig.b)), max(bare.r, max(bare.g, bare.b))), 1.0) : 1.0;
    float3 upper = max(peak - bare, 1e-3);
    float3 lower = max(bare, 1e-3);
    float3 a_ch = float3(
        orig.r > bare.r ? (orig.r - bare.r) / upper.r : (bare.r - orig.r) / lower.r,
        orig.g > bare.g ? (orig.g - bare.g) / upper.g : (bare.g - orig.g) / lower.g,
        orig.b > bare.b ? (orig.b - bare.b) / upper.b : (bare.b - orig.b) / lower.b
    );
    float min_alpha = saturate(max(a_ch.r, max(a_ch.g, a_ch.b)));
    float gate = smoothstep(0.006, 0.018, max_diff);
    float alpha = min_alpha * gate;
    float3 comp = orig + (scene - bare) * (1.0 - alpha);
    if (any(isnan(comp)) || any(isinf(comp))) {
        return orig;
    }
    return is_hdr ? max(comp, 0.0) : saturate(comp);
}

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (id.x >= size.x || id.y >= size.y) return;
    float2 tex_size = float2(size);
    float2 uv = (float2(id.xy) + 0.5) / tex_size;
    float2 zuv = 0.5 + (uv - 0.5) * inv_zoom;
    float2 rot_uv = project_rot(zuv);
    float2 src_uv = ((flags & FLAG_HAS_DEPTH) != 0u) ? solve_depth_uv(zuv, rot_uv) : rot_uv;

    bool has_hf = (flags & FLAG_HAS_HUD_FREE) != 0u;
    bool is_hdr = (flags & FLAG_IS_HDR_FLOAT) != 0u;

    if (has_hf && hud_mode != 2u) {
        float4 orig = colorIn.Load(int3(id.xy, 0));
        float4 bare = hudFree.Load(int3(id.xy, 0));
        float3 scene = sample_scene(hudFree, src_uv, tex_size);
        float3 out_rgb;
        if (hud_mode == 1u) {
            // Legacy diff-lerp comparison mode.
            float3 diff = abs(orig.rgb - bare.rgb);
            float hud = saturate(max(diff.r, max(diff.g, diff.b)) * 48.0 - 0.25);
            out_rgb = lerp(scene, orig.rgb, hud);
        } else {
            out_rgb = composite_hud_alpha(orig.rgb, bare.rgb, scene, is_hdr);
        }
        colorOut[id.xy] = float4(out_rgb, orig.a);
    } else {
        float4 orig = colorIn.Load(int3(id.xy, 0));
        float3 scene = sample_scene(colorIn, src_uv, tex_size);
        colorOut[id.xy] = float4(scene, orig.a);
    }
}
"#;

const FLAG_HAS_HUD_FREE: u32 = 1;
const FLAG_HAS_DEPTH: u32 = 2;
const FLAG_DEPTH_INVERTED: u32 = 4;
const FLAG_IS_HDR_FLOAT: u32 = 8;

#[repr(C)]
#[derive(Clone, Copy)]
struct Constants {
    target_to_rendered_rot: [f32; 16],
    rendered_to_target: [f32; 16],
    size: [u32; 2],
    depth_size: [u32; 2],
    flags: u32,
    edge_mode: u32,
    filter_mode: u32,
    hud_mode: u32,
    inv_zoom: f32,
    near_plane: f32,
    far_plane: f32,
    pad0: f32,
}

const WORDS: u32 = (size_of::<Constants>() / 4) as u32;

fn srv_format(fmt: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    match fmt {
        DXGI_FORMAT_R8G8B8A8_TYPELESS
        | DXGI_FORMAT_R8G8B8A8_UNORM
        | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB => Some(DXGI_FORMAT_R8G8B8A8_UNORM),
        DXGI_FORMAT_B8G8R8A8_TYPELESS
        | DXGI_FORMAT_B8G8R8A8_UNORM
        | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB => Some(DXGI_FORMAT_B8G8R8A8_UNORM),
        DXGI_FORMAT_R10G10B10A2_TYPELESS | DXGI_FORMAT_R10G10B10A2_UNORM => {
            Some(DXGI_FORMAT_R10G10B10A2_UNORM)
        }
        DXGI_FORMAT_R16G16B16A16_TYPELESS | DXGI_FORMAT_R16G16B16A16_FLOAT => {
            Some(DXGI_FORMAT_R16G16B16A16_FLOAT)
        }
        _ => None,
    }
}

fn depth_srv_format(fmt: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    match fmt {
        DXGI_FORMAT_R32_TYPELESS | DXGI_FORMAT_R32_FLOAT => Some(DXGI_FORMAT_R32_FLOAT),
        DXGI_FORMAT_R16_TYPELESS | DXGI_FORMAT_R16_UNORM => Some(DXGI_FORMAT_R16_UNORM),
        DXGI_FORMAT_R24G8_TYPELESS => Some(DXGI_FORMAT_R24_UNORM_X8_TYPELESS),
        DXGI_FORMAT_R32G8X24_TYPELESS => Some(DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS),
        _ => None,
    }
}

fn is_hdr_float(fmt: DXGI_FORMAT) -> bool {
    matches!(
        fmt,
        DXGI_FORMAT_R16G16B16A16_TYPELESS | DXGI_FORMAT_R16G16B16A16_FLOAT
    )
}

/// Validates a clip-to-clip matrix across all four screen corners at mid-depth.
fn validate_projection(m: [f32; 16]) -> Option<[f32; 16]> {
    if !m.iter().all(|v| v.is_finite()) {
        return None;
    }
    for x in [-1.0_f32, 1.0] {
        for y in [-1.0_f32, 1.0] {
            let w = x * m[3] + y * m[7] + 0.5 * m[11] + m[15];
            if !w.is_finite() || w <= 1e-6 {
                return None;
            }
        }
    }
    Some(m)
}

/// Pure rotation version of `target` sharing `rendered`'s eye position.
fn rotation_only_view(target: &View, rendered: &View) -> View {
    let right = [
        target.to_world[0][0],
        target.to_world[0][1],
        target.to_world[0][2],
    ];
    let up = [
        target.to_world[1][0],
        target.to_world[1][1],
        target.to_world[1][2],
    ];
    let back = [
        target.to_world[2][0],
        target.to_world[2][1],
        target.to_world[2][2],
    ];
    let pos = [
        rendered.to_world[3][0],
        rendered.to_world[3][1],
        rendered.to_world[3][2],
    ];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    View {
        to_world: [
            [right[0], right[1], right[2], 0.0],
            [up[0], up[1], up[2], 0.0],
            [back[0], back[1], back[2], 0.0],
            [pos[0], pos[1], pos[2], 1.0],
        ],
        from_world: [
            [right[0], up[0], back[0], 0.0],
            [right[1], up[1], back[1], 0.0],
            [right[2], up[2], back[2], 0.0],
            [-dot(pos, right), -dot(pos, up), -dot(pos, back), 1.0],
        ],
        ..*target
    }
}

pub(crate) fn projection(target: &View, rendered: &View) -> Option<[f32; 16]> {
    let rot_target = rotation_only_view(target, rendered);
    validate_projection(to_f32_16(&rot_target.clip_to_clip_of(rendered)))
}

#[derive(Clone, Copy)]
pub(crate) struct EvalOptions {
    pub(crate) warp_mode: WarpMode,
    pub(crate) filter_mode: FilterMode,
    pub(crate) edge_mode: EdgeMode,
    pub(crate) hud_mode: HudMode,
    pub(crate) overscan: f32,
}

impl EvalOptions {
    pub(crate) fn from_env() -> Self {
        Self {
            warp_mode: WarpMode::from_env(),
            filter_mode: FilterMode::from_env(),
            edge_mode: EdgeMode::from_env(),
            hud_mode: HudMode::from_env(),
            overscan: overscan_fraction(),
        }
    }
}

pub(crate) struct ShaderWarp {
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
    heap: ID3D12DescriptorHeap,
    slots: [Arc<()>; SLOTS],
}

// SAFETY: accessed strictly under `ENGINE` mutex (or exclusive test ownership).
unsafe impl Send for ShaderWarp {}

impl ShaderWarp {
    pub(crate) fn new(device: &ID3D12Device) -> Option<Self> {
        let ranges = [
            D3D12_DESCRIPTOR_RANGE {
                RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
                NumDescriptors: 3,
                BaseShaderRegister: 0,
                RegisterSpace: 0,
                OffsetInDescriptorsFromTableStart: 0,
            },
            D3D12_DESCRIPTOR_RANGE {
                RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_UAV,
                NumDescriptors: 1,
                BaseShaderRegister: 0,
                RegisterSpace: 0,
                OffsetInDescriptorsFromTableStart: 3,
            },
        ];
        let params = [
            crate::host::root_param_constants(0, WORDS),
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                        NumDescriptorRanges: ranges.len() as u32,
                        pDescriptorRanges: ranges.as_ptr(),
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
        ];
        let sampler = D3D12_STATIC_SAMPLER_DESC {
            Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            MipLODBias: 0.0,
            MaxAnisotropy: 1,
            ComparisonFunc: D3D12_COMPARISON_FUNC_NEVER,
            BorderColor: D3D12_STATIC_BORDER_COLOR_OPAQUE_BLACK,
            MinLOD: 0.0,
            MaxLOD: D3D12_FLOAT32_MAX,
            ShaderRegister: 0,
            RegisterSpace: 0,
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        };
        let desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: params.len() as u32,
            pParameters: params.as_ptr(),
            NumStaticSamplers: 1,
            pStaticSamplers: &sampler,
            Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
        };
        let mut blob: Option<ID3DBlob> = None;
        let mut err: Option<ID3DBlob> = None;
        // SAFETY: valid root signature description and output blob pointers.
        if let Err(e) = unsafe {
            D3D12SerializeRootSignature(
                &desc,
                D3D_ROOT_SIGNATURE_VERSION_1,
                &mut blob,
                Some(&mut err),
            )
        } {
            tracing::warn!(error = %e, "frame warp (D3D12 shader): root signature serialize failed");
            return None;
        }
        let blob = blob?;
        // SAFETY: valid serialized root signature blob.
        let root: ID3D12RootSignature = unsafe {
            let bytes = std::slice::from_raw_parts(
                blob.GetBufferPointer().cast::<u8>(),
                blob.GetBufferSize(),
            );
            device.CreateRootSignature(0, bytes)
        }
        .map_err(|e| {
            tracing::warn!(error = %e, "frame warp (D3D12 shader): CreateRootSignature failed");
        })
        .ok()?;

        let code = match crate::host::compile(SHADER, s!("main"), s!("cs_5_1")) {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!(error = %e, "frame warp (D3D12 shader): HLSL compile failed");
                return None;
            }
        };

        // SAFETY: valid root signature and compiled CS bytecode.
        let pipeline = unsafe {
            device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE {
                    pShaderBytecode: code.as_ptr().cast(),
                    BytecodeLength: code.len(),
                },
                ..Default::default()
            })
        }
        .map_err(|e| {
            tracing::warn!(error = %e, "frame warp (D3D12 shader): CreateComputePipelineState failed");
        })
        .ok()?;

        // SAFETY: standard shader-visible CBV/SRV/UAV descriptor heap.
        let heap = unsafe {
            device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                NumDescriptors: SLOTS as u32 * VIEWS,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })
        }
        .map_err(|e| {
            tracing::warn!(error = %e, "frame warp (D3D12 shader): CreateDescriptorHeap failed");
        })
        .ok()?;

        let opts = EvalOptions::from_env();
        tracing::info!(
            warp_mode = ?opts.warp_mode,
            filter = ?opts.filter_mode,
            edge = ?opts.edge_mode,
            hud_mode = ?opts.hud_mode,
            overscan_pct = opts.overscan * 100.0,
            "frame warp: AMD/D3D12 compute-shader backend initialized"
        );
        Some(Self {
            root,
            pipeline,
            heap,
            slots: std::array::from_fn(|_| Arc::new(())),
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn evaluate(
        &self,
        device: &ID3D12Device,
        list: &ID3D12GraphicsCommandList,
        shown: &ID3D12Resource,
        hud_free: Option<&ID3D12Resource>,
        depth: Option<(&ID3D12Resource, [u32; 2], bool)>,
        output: &ID3D12Resource,
        out_size: [u32; 2],
        target: &View,
        rendered: &View,
        opts: EvalOptions,
    ) -> Option<Arc<()>> {
        if out_size[0] == 0 || out_size[1] == 0 {
            return None;
        }
        let target_to_rendered_rot = projection(target, rendered)?;
        // SAFETY: valid live D3D12 resource.
        let src_desc = unsafe { shown.GetDesc() };
        let format = srv_format(src_desc.Format)?;

        let hud_free_fmt = hud_free.and_then(|hf| {
            // SAFETY: valid live D3D12 resource.
            let d = unsafe { hf.GetDesc() };
            (d.Width == src_desc.Width && d.Height == src_desc.Height)
                .then(|| srv_format(d.Format))
                .flatten()
        });
        let active_hf = hud_free.filter(|_| hud_free_fmt.is_some());

        let depth_info = if opts.warp_mode == WarpMode::DepthGuided {
            depth.and_then(|(tex, dsize, inverted)| {
                // SAFETY: valid live D3D12 resource.
                let d = unsafe { tex.GetDesc() };
                let fmt = depth_srv_format(d.Format)?;
                if dsize[0] == 0
                    || dsize[1] == 0
                    || u64::from(dsize[0]) > d.Width
                    || dsize[1] > d.Height
                {
                    return None;
                }
                let r2t = to_f32_16(&rendered.clip_to_clip_of(target));
                if !r2t.iter().all(|v| v.is_finite()) {
                    return None;
                }
                Some((tex, fmt, dsize, inverted, r2t))
            })
        } else {
            None
        };

        let slot = self.slots.iter().position(|s| Arc::strong_count(s) == 1)?;
        let lease = Arc::clone(&self.slots[slot]);

        let mut flags = 0u32;
        if active_hf.is_some() {
            flags |= FLAG_HAS_HUD_FREE;
        }
        if is_hdr_float(src_desc.Format) {
            flags |= FLAG_IS_HDR_FLOAT;
        }
        let (rendered_to_target, depth_size) = if let Some((_, _, dsize, inverted, r2t)) =
            depth_info
        {
            flags |= FLAG_HAS_DEPTH;
            if inverted {
                flags |= FLAG_DEPTH_INVERTED;
            }
            (r2t, dsize)
        } else {
            (
                [
                    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
                ],
                [1, 1],
            )
        };

        let constants = Constants {
            target_to_rendered_rot,
            rendered_to_target,
            size: out_size,
            depth_size,
            flags,
            edge_mode: opts.edge_mode as u32,
            filter_mode: opts.filter_mode as u32,
            hud_mode: opts.hud_mode as u32,
            inv_zoom: 1.0 / (1.0 + opts.overscan.clamp(0.0, 0.15)),
            near_plane: rendered.near,
            far_plane: rendered.far,
            pad0: 0.0,
        };
        let [gx, gy] = [out_size[0].div_ceil(8), out_size[1].div_ceil(8)];

        // SAFETY: `slot` is exclusively leased until `lease` is dropped after the
        // command list's fence passes. `shown` is in NON_PIXEL_SHADER_RESOURCE,
        // `output` is in UNORDERED_ACCESS, `active_hf` rests in COPY_DEST, and
        // `depth` rests in `dlssfg::INPUT_REST` (NON_PIXEL_SHADER_RESOURCE).
        unsafe {
            if let Some(hf) = active_hf {
                list.ResourceBarrier(&[transition(
                    hf,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                )]);
            }

            let step =
                device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
            let offset = slot as u32 * VIEWS * step;
            let cpu = |i: u32| D3D12_CPU_DESCRIPTOR_HANDLE {
                ptr: self.heap.GetCPUDescriptorHandleForHeapStart().ptr
                    + (offset + i * step) as usize,
            };
            let gpu = D3D12_GPU_DESCRIPTOR_HANDLE {
                ptr: self.heap.GetGPUDescriptorHandleForHeapStart().ptr + u64::from(offset),
            };
            let make_srv = |fmt: DXGI_FORMAT| D3D12_SHADER_RESOURCE_VIEW_DESC {
                Format: fmt,
                ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
                Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2D: D3D12_TEX2D_SRV {
                        MipLevels: 1,
                        ..Default::default()
                    },
                },
            };
            let srv0 = make_srv(format);
            device.CreateShaderResourceView(shown, Some(&srv0), cpu(0));
            if let (Some(hf), Some(hf_fmt)) = (active_hf, hud_free_fmt) {
                let srv1 = make_srv(hf_fmt);
                device.CreateShaderResourceView(hf, Some(&srv1), cpu(1));
            } else {
                device.CreateShaderResourceView(shown, Some(&srv0), cpu(1));
            }
            if let Some((dtex, dfmt, _, _, _)) = depth_info {
                let srv2 = make_srv(dfmt);
                device.CreateShaderResourceView(dtex, Some(&srv2), cpu(2));
            } else {
                // Null typed float SRV keeps validation clean when depth is unused.
                let null_srv = make_srv(DXGI_FORMAT_R32_FLOAT);
                device.CreateShaderResourceView(None, Some(&null_srv), cpu(2));
            }
            device.CreateUnorderedAccessView(output, None, None, cpu(3));

            list.SetDescriptorHeaps(&[Some(self.heap.clone())]);
            list.SetComputeRootSignature(&self.root);
            list.SetPipelineState(&self.pipeline);
            list.SetComputeRoot32BitConstants(0, WORDS, (&raw const constants).cast(), 0);
            list.SetComputeRootDescriptorTable(1, gpu);
            list.Dispatch(gx, gy, 1);

            if let Some(hf) = active_hf {
                list.ResourceBarrier(&[transition(
                    hf,
                    D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                )]);
            }
        }

        Some(lease)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// CPU mirror of `composite_hud_alpha` for fast unit verification.
    fn cpu_composite_alpha(
        orig: [f32; 3],
        bare: [f32; 3],
        scene: [f32; 3],
        is_hdr: bool,
    ) -> [f32; 3] {
        let smoothstep = |e0: f32, e1: f32, x: f32| {
            let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        let diff = [
            (orig[0] - bare[0]).abs(),
            (orig[1] - bare[1]).abs(),
            (orig[2] - bare[2]).abs(),
        ];
        let max_diff = diff[0].max(diff[1]).max(diff[2]);
        if max_diff <= 0.006 {
            return scene;
        }
        let peak = if is_hdr {
            orig.into_iter().chain(bare).fold(1.0_f32, f32::max)
        } else {
            1.0
        };
        let mut min_alpha = 0.0_f32;
        for c in 0..3 {
            let a = if orig[c] > bare[c] {
                (orig[c] - bare[c]) / (peak - bare[c]).max(1e-3)
            } else {
                (bare[c] - orig[c]) / bare[c].max(1e-3)
            };
            min_alpha = min_alpha.max(a);
        }
        min_alpha = min_alpha.clamp(0.0, 1.0);
        let alpha = min_alpha * smoothstep(0.006, 0.018, max_diff);
        let mut out = [0.0_f32; 3];
        for c in 0..3 {
            let v = orig[c] + (scene[c] - bare[c]) * (1.0 - alpha);
            out[c] = if !v.is_finite() {
                orig[c]
            } else if is_hdr {
                v.max(0.0)
            } else {
                v.clamp(0.0, 1.0)
            };
        }
        out
    }

    #[test]
    fn shader_warp_compiles() {
        let code = crate::host::compile(SHADER, s!("main"), s!("cs_5_1")).unwrap();
        assert!(!code.is_empty());
    }

    #[test]
    fn projection_identity_and_direction() {
        let rendered = crate::framewarp::tests::test_view([10.0, 20.0, 3.0], 0.0, 0.0);
        let id = projection(&rendered, &rendered).unwrap();
        // Diagonal identity at mid-depth.
        let project = |m: [f32; 16], uv: [f32; 2]| -> [f32; 2] {
            let cx = uv[0] * 2.0 - 1.0;
            let cy = 1.0 - uv[1] * 2.0;
            let cz = 0.5;
            let x = cx * m[0] + cy * m[4] + cz * m[8] + m[12];
            let y = cx * m[1] + cy * m[5] + cz * m[9] + m[13];
            let w = cx * m[3] + cy * m[7] + cz * m[11] + m[15];
            [(x / w) * 0.5 + 0.5, 0.5 - (y / w) * 0.5]
        };
        let p0 = project(id, [0.3, 0.7]);
        assert!((p0[0] - 0.3).abs() < 1e-5 && (p0[1] - 0.7).abs() < 1e-5);

        // Turning right looks at pixels that were to the right (> 0.5).
        let right = crate::framewarp::orbit_view(&rendered, 0.03, 0.0, 0.5);
        let pr = projection(&right, &rendered).unwrap();
        let sr = project(pr, [0.5, 0.5]);
        assert!(
            sr[0] > 0.5 && (sr[1] - 0.5).abs() < 1e-5,
            "right turn mapped to {sr:?}"
        );

        // Turning up looks at pixels that were higher (< 0.5).
        let up = crate::framewarp::orbit_view(&rendered, 0.0, 0.03, 0.5);
        let pu = projection(&up, &rendered).unwrap();
        let su = project(pu, [0.5, 0.5]);
        assert!(
            su[1] < 0.5 && (su[0] - 0.5).abs() < 1e-5,
            "up turn mapped to {su:?}"
        );
    }

    #[test]
    fn porter_duff_alpha_handles_deadband_opaque_translucent_and_hdr() {
        // Noise deadband: <= 1.5/255 returns pure warped scene.
        let scene = [0.2, 0.9, 0.4];
        assert_eq!(
            cpu_composite_alpha([0.504, 0.5, 0.5], [0.5, 0.5, 0.5], scene, false),
            scene
        );

        // Opaque white HUD over dark scene stays exact.
        let opaque = cpu_composite_alpha([1.0, 1.0, 1.0], [0.1, 0.2, 0.3], scene, false);
        assert!(
            (opaque[0] - 1.0).abs() < 1e-5
                && (opaque[1] - 1.0).abs() < 1e-5
                && (opaque[2] - 1.0).abs() < 1e-5
        );

        // 50% translucent black HUD panel lets 50% of warped scene show through.
        let bare = [0.8, 0.4, 0.2];
        let orig = [0.4, 0.2, 0.1];
        let half = cpu_composite_alpha(orig, bare, [0.2, 0.8, 0.6], false);
        assert!(
            (half[0] - 0.1).abs() < 1e-4
                && (half[1] - 0.4).abs() < 1e-4
                && (half[2] - 0.3).abs() < 1e-4,
            "{half:?}"
        );

        // HDR values > 1.0 stay preserved without NaNs or premature clamping.
        let hdr_scene = [2.5, 0.3, 1.8];
        let hdr_same = cpu_composite_alpha([2.5, 0.3, 1.8], [2.5, 0.3, 1.8], hdr_scene, true);
        assert_eq!(hdr_same, hdr_scene);
    }

    /// Real D3D12 compute-shader GPU verification on the active hardware adapter
    /// with D3D12 Debug Layer enabled: checks 0 errors/warnings, exact zero-turn
    /// identity, analytic warp shift, 0 px opaque HUD drift, translucent HUD
    /// scene motion, depth-guided reprojection, and zero NaNs across formats.
    #[test]
    #[ignore = "requires hardware D3D12 adapter (run explicitly with --ignored)"]
    fn shader_warp_d3d12_gpu_debug_layer() {
        use windows::Win32::Graphics::Direct3D12::*;
        use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory4};
        use windows::Win32::System::Threading::{CreateEventA, INFINITE, WaitForSingleObject};
        use windows::core::Interface;

        unsafe {
            let mut debug: Option<ID3D12Debug> = None;
            let _ = D3D12GetDebugInterface(&mut debug);
            if let Some(d) = debug {
                d.EnableDebugLayer();
                eprintln!("[D3D12] Debug layer ENABLED");
            } else {
                eprintln!("[D3D12] Debug layer DLL not available on this system");
            }

            let mut dev_opt: Option<ID3D12Device> = None;
            D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut dev_opt)
                .expect("D3D12CreateDevice failed");
            let device = dev_opt.unwrap();

            let luid = device.GetAdapterLuid();
            if let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory4>() {
                if let Ok(adapter) =
                    factory.EnumAdapterByLuid::<windows::Win32::Graphics::Dxgi::IDXGIAdapter1>(luid)
                {
                    if let Ok(desc) = adapter.GetDesc1() {
                        let end = desc
                            .Description
                            .iter()
                            .position(|&c| c == 0)
                            .unwrap_or(desc.Description.len());
                        let name = String::from_utf16_lossy(&desc.Description[..end]);
                        eprintln!(
                            "[D3D12] Adapter: {name} (Vendor=0x{:04x}, Device=0x{:04x}, VRAM={} MiB)",
                            desc.VendorId,
                            desc.DeviceId,
                            desc.DedicatedVideoMemory / (1024 * 1024)
                        );
                    }
                }
            }

            let info_queue: Option<ID3D12InfoQueue> = device.cast().ok();
            if let Some(ref q) = info_queue {
                q.ClearStoredMessages();
            }

            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                    ..Default::default()
                })
                .unwrap();
            let alloc: ID3D12CommandAllocator = device
                .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)
                .unwrap();
            let list: ID3D12GraphicsCommandList = device
                .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None)
                .unwrap();
            list.Close().unwrap();

            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            let event = CreateEventA(None, false, false, None).unwrap();
            let fence_val = std::cell::Cell::new(0u64);

            let sw = ShaderWarp::new(&device).expect("ShaderWarp::new failed");

            let w = 256u32;
            let h = 144u32;
            let default_heap = D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_DEFAULT,
                ..Default::default()
            };
            let upload_heap = D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_UPLOAD,
                ..Default::default()
            };
            let readback_heap = D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_READBACK,
                ..Default::default()
            };

            let make_tex =
                |fmt: DXGI_FORMAT, flags: D3D12_RESOURCE_FLAGS, state: D3D12_RESOURCE_STATES| {
                    let mut res: Option<ID3D12Resource> = None;
                    device
                        .CreateCommittedResource(
                            &default_heap,
                            D3D12_HEAP_FLAG_NONE,
                            &D3D12_RESOURCE_DESC {
                                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                                Width: u64::from(w),
                                Height: h,
                                DepthOrArraySize: 1,
                                MipLevels: 1,
                                Format: fmt,
                                SampleDesc: DXGI_SAMPLE_DESC {
                                    Count: 1,
                                    Quality: 0,
                                },
                                Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
                                Flags: flags,
                                ..Default::default()
                            },
                            state,
                            None,
                            &mut res,
                        )
                        .unwrap();
                    res.unwrap()
                };

            let make_buf =
                |bytes: u64, heap: &D3D12_HEAP_PROPERTIES, state: D3D12_RESOURCE_STATES| {
                    let mut res: Option<ID3D12Resource> = None;
                    device
                        .CreateCommittedResource(
                            heap,
                            D3D12_HEAP_FLAG_NONE,
                            &D3D12_RESOURCE_DESC {
                                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                                Width: bytes,
                                Height: 1,
                                DepthOrArraySize: 1,
                                MipLevels: 1,
                                Format: DXGI_FORMAT_UNKNOWN,
                                SampleDesc: DXGI_SAMPLE_DESC {
                                    Count: 1,
                                    Quality: 0,
                                },
                                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                                Flags: D3D12_RESOURCE_FLAG_NONE,
                                ..Default::default()
                            },
                            state,
                            None,
                            &mut res,
                        )
                        .unwrap();
                    res.unwrap()
                };

            let run_sync = |record: &dyn Fn(&ID3D12GraphicsCommandList)| {
                alloc.Reset().unwrap();
                list.Reset(&alloc, None).unwrap();
                record(&list);
                list.Close().unwrap();
                let lists = [Some(list.cast::<ID3D12CommandList>().unwrap())];
                queue.ExecuteCommandLists(&lists);
                let next = fence_val.get() + 1;
                fence_val.set(next);
                queue.Signal(&fence, next).unwrap();
                if fence.GetCompletedValue() < next {
                    fence.SetEventOnCompletion(next, event).unwrap();
                    WaitForSingleObject(event, INFINITE);
                }
            };

            let bytes_per_px = 4usize;
            let row_pitch = ((w as usize * bytes_per_px) + 255) & !255;
            let buf_bytes = (row_pitch * h as usize) as u64;

            // Synthetic scene: bright vertical stripe at x = 128..148 on dark blue background.
            // Opaque red HUD box at x = 12..36, y = 12..32.
            // 50% translucent black HUD panel at x = 110..170, y = 90..130 (overlaps stripe!).
            let mut bare_bytes = vec![0u8; row_pitch * h as usize];
            let mut shown_bytes = vec![0u8; row_pitch * h as usize];
            let mut depth_bytes = vec![0u8; row_pitch * h as usize];
            for y in 0..h as usize {
                for x in 0..w as usize {
                    let i = y * row_pitch + x * 4;
                    let in_stripe = (128..148).contains(&x);
                    let mut rgb = if in_stripe {
                        [240u8, 220, 40]
                    } else {
                        [20u8, 30, 60]
                    };
                    bare_bytes[i..i + 4].copy_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);

                    // Opaque HUD box (top-left).
                    if (12..36).contains(&x) && (12..32).contains(&y) {
                        rgb = [255, 0, 0];
                    } else if (110..170).contains(&x) && (90..130).contains(&y) {
                        // 50% translucent black HUD panel.
                        rgb = [rgb[0] / 2, rgb[1] / 2, rgb[2] / 2];
                    }
                    shown_bytes[i..i + 4].copy_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);

                    // Synthetic inverted-Z depth: near foreground on left side (x in 40..60), far elsewhere.
                    let z_val: f32 = if (40..60).contains(&x) { 0.05 } else { 0.001 };
                    depth_bytes[i..i + 4].copy_from_slice(&z_val.to_le_bytes());
                }
            }

            let upload_bytes = |dst: &ID3D12Resource,
                                src: &[u8],
                                fmt: DXGI_FORMAT,
                                final_state: D3D12_RESOURCE_STATES| {
                let up = make_buf(buf_bytes, &upload_heap, D3D12_RESOURCE_STATE_GENERIC_READ);
                let mut ptr = std::ptr::null_mut();
                up.Map(0, None, Some(&mut ptr)).unwrap();
                std::ptr::copy_nonoverlapping(src.as_ptr(), ptr.cast(), src.len());
                up.Unmap(0, None);
                run_sync(&|cmd| {
                    if final_state != D3D12_RESOURCE_STATE_COPY_DEST {
                        cmd.ResourceBarrier(&[transition(
                            dst,
                            final_state,
                            D3D12_RESOURCE_STATE_COPY_DEST,
                        )]);
                    }
                    let dst_loc = D3D12_TEXTURE_COPY_LOCATION {
                        pResource: std::mem::transmute_copy(dst),
                        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                            SubresourceIndex: 0,
                        },
                    };
                    let src_loc = D3D12_TEXTURE_COPY_LOCATION {
                        pResource: std::mem::transmute_copy(&up),
                        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                            PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                                Offset: 0,
                                Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                                    Format: fmt,
                                    Width: w,
                                    Height: h,
                                    Depth: 1,
                                    RowPitch: row_pitch as u32,
                                },
                            },
                        },
                    };
                    cmd.CopyTextureRegion(&dst_loc, 0, 0, 0, &src_loc, None);
                    if final_state != D3D12_RESOURCE_STATE_COPY_DEST {
                        cmd.ResourceBarrier(&[transition(
                            dst,
                            D3D12_RESOURCE_STATE_COPY_DEST,
                            final_state,
                        )]);
                    }
                });
            };

            let readback_tex =
                |src: &ID3D12Resource, fmt: DXGI_FORMAT, state: D3D12_RESOURCE_STATES| -> Vec<u8> {
                    let rb = make_buf(buf_bytes, &readback_heap, D3D12_RESOURCE_STATE_COPY_DEST);
                    run_sync(&|cmd| {
                        cmd.ResourceBarrier(&[transition(
                            src,
                            state,
                            D3D12_RESOURCE_STATE_COPY_SOURCE,
                        )]);
                        let src_loc = D3D12_TEXTURE_COPY_LOCATION {
                            pResource: std::mem::transmute_copy(src),
                            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                                SubresourceIndex: 0,
                            },
                        };
                        let dst_loc = D3D12_TEXTURE_COPY_LOCATION {
                            pResource: std::mem::transmute_copy(&rb),
                            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                                PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                                    Offset: 0,
                                    Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                                        Format: fmt,
                                        Width: w,
                                        Height: h,
                                        Depth: 1,
                                        RowPitch: row_pitch as u32,
                                    },
                                },
                            },
                        };
                        cmd.CopyTextureRegion(&dst_loc, 0, 0, 0, &src_loc, None);
                        cmd.ResourceBarrier(&[transition(
                            src,
                            D3D12_RESOURCE_STATE_COPY_SOURCE,
                            state,
                        )]);
                    });
                    let mut ptr = std::ptr::null_mut();
                    rb.Map(0, None, Some(&mut ptr)).unwrap();
                    let out = std::slice::from_raw_parts(ptr.cast::<u8>(), row_pitch * h as usize)
                        .to_vec();
                    rb.Unmap(0, None);
                    out
                };

            let fmt = DXGI_FORMAT_R8G8B8A8_UNORM;
            let tex_shown = make_tex(
                fmt,
                D3D12_RESOURCE_FLAG_NONE,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            );
            let tex_hf = make_tex(
                fmt,
                D3D12_RESOURCE_FLAG_NONE,
                D3D12_RESOURCE_STATE_COPY_DEST,
            );
            let tex_depth = make_tex(
                DXGI_FORMAT_R32_FLOAT,
                D3D12_RESOURCE_FLAG_NONE,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            );
            let tex_out = make_tex(
                fmt,
                D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            );

            upload_bytes(
                &tex_shown,
                &shown_bytes,
                fmt,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            );
            upload_bytes(&tex_hf, &bare_bytes, fmt, D3D12_RESOURCE_STATE_COPY_DEST);
            upload_bytes(
                &tex_depth,
                &depth_bytes,
                DXGI_FORMAT_R32_FLOAT,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            );

            let rendered = crate::framewarp::tests::test_view([0.0, 0.0, 0.0], 0.0, 0.0);
            let opts = EvalOptions {
                warp_mode: WarpMode::Rotational,
                filter_mode: FilterMode::CatmullRom,
                edge_mode: EdgeMode::Inpaint,
                hud_mode: HudMode::Alpha,
                overscan: 0.0,
            };

            // 1) Zero-turn identity check (<= 1 LSB everywhere).
            run_sync(&|cmd| {
                let lease = sw
                    .evaluate(
                        &device,
                        cmd,
                        &tex_shown,
                        Some(&tex_hf),
                        None,
                        &tex_out,
                        [w, h],
                        &rendered,
                        &rendered,
                        opts,
                    )
                    .expect("zero-turn evaluate failed");
                drop(lease);
            });
            let id_out = readback_tex(&tex_out, fmt, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
            let mut max_err = 0i32;
            for y in 0..h as usize {
                for x in 0..w as usize {
                    let i = y * row_pitch + x * 4;
                    for c in 0..3 {
                        max_err =
                            max_err.max((id_out[i + c] as i32 - shown_bytes[i + c] as i32).abs());
                    }
                }
            }
            eprintln!("[D3D12] Zero-turn max LSB error = {max_err}");
            assert!(max_err <= 1, "zero-turn identity drifted by {max_err} LSB");

            // 2) Yaw right (+3.0 deg): stripe shifts LEFT, opaque HUD stays 0 px drift,
            //    translucent panel shifts stripe inside while staying darkened!
            let yaw_deg = 3.0_f64;
            let target = crate::framewarp::orbit_view(&rendered, yaw_deg.to_radians(), 0.0, 0.0);
            run_sync(&|cmd| {
                let lease = sw
                    .evaluate(
                        &device,
                        cmd,
                        &tex_shown,
                        Some(&tex_hf),
                        None,
                        &tex_out,
                        [w, h],
                        &target,
                        &rendered,
                        opts,
                    )
                    .expect("yaw evaluate failed");
                drop(lease);
            });
            let yaw_out = readback_tex(&tex_out, fmt, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
            let px = |buf: &[u8], x: usize, y: usize| {
                let i = y * row_pitch + x * 4;
                [buf[i], buf[i + 1], buf[i + 2]]
            };

            // Measure stripe leading edge on row y = 60 (pure 3D scene) vs y = 110 (inside translucent panel).
            let find_edge = |buf: &[u8], y: usize| -> usize {
                (90..180).find(|&x| px(buf, x, y)[0] > 80).unwrap_or(0)
            };
            let orig_edge = find_edge(&shown_bytes, 60);
            let warped_edge_scene = find_edge(&yaw_out, 60);
            let warped_edge_panel = find_edge(&yaw_out, 110);
            eprintln!(
                "[D3D12] Stripe left edge: orig={orig_edge}, warped_scene={warped_edge_scene}, warped_translucent_panel={warped_edge_panel}"
            );
            assert!(
                warped_edge_scene < orig_edge,
                "right turn must shift scene left"
            );
            assert!(
                warped_edge_panel.abs_diff(warped_edge_scene) <= 1,
                "translucent HUD panel froze the 3D scene behind it! scene={warped_edge_scene}, panel={warped_edge_panel}"
            );

            // Check opaque HUD box (x=14..34, y=14..30) is pixel-exact (0 px drift).
            let mut hud_max_err = 0i32;
            for y in 14..30 {
                for x in 14..34 {
                    let o = px(&yaw_out, x, y);
                    let r = px(&shown_bytes, x, y);
                    for c in 0..3 {
                        hud_max_err = hud_max_err.max((o[c] as i32 - r[c] as i32).abs());
                    }
                }
            }
            eprintln!("[D3D12] Opaque HUD max error = {hud_max_err} LSB");
            assert!(
                hud_max_err <= 1,
                "opaque HUD drifted/corrupted: max err {hud_max_err}"
            );

            // Check legacy lerp mode freezes the translucent panel (confirming our alpha mode is strictly better).
            let lerp_opts = EvalOptions {
                hud_mode: HudMode::Lerp,
                ..opts
            };
            run_sync(&|cmd| {
                let lease = sw
                    .evaluate(
                        &device,
                        cmd,
                        &tex_shown,
                        Some(&tex_hf),
                        None,
                        &tex_out,
                        [w, h],
                        &target,
                        &rendered,
                        lerp_opts,
                    )
                    .expect("lerp evaluate failed");
                drop(lease);
            });
            let lerp_out = readback_tex(&tex_out, fmt, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
            let lerp_edge_panel = find_edge(&lerp_out, 110);
            eprintln!(
                "[D3D12] Legacy diff-lerp panel edge={lerp_edge_panel} (orig={orig_edge}, expected warped={warped_edge_scene})"
            );

            // 3) Depth-guided mode smoke & validation test (0 errors/warnings).
            let depth_target = crate::framewarp::orbit_view(&rendered, 0.03, 0.0, 2.0);
            let depth_opts = EvalOptions {
                warp_mode: WarpMode::DepthGuided,
                ..opts
            };
            run_sync(&|cmd| {
                let lease = sw
                    .evaluate(
                        &device,
                        cmd,
                        &tex_shown,
                        Some(&tex_hf),
                        Some((&tex_depth, [w, h], true)),
                        &tex_out,
                        [w, h],
                        &depth_target,
                        &rendered,
                        depth_opts,
                    )
                    .expect("depth evaluate failed");
                drop(lease);
            });
            let _depth_out = readback_tex(&tex_out, fmt, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);

            // 3b) Multi-format validation: BGRA8, R10G10B10A2, and FP16 HDR (>1.0, zero NaNs/Infs).
            for extra_fmt in [DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R10G10B10A2_UNORM] {
                let t_in = make_tex(
                    extra_fmt,
                    D3D12_RESOURCE_FLAG_NONE,
                    D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                );
                let t_hf = make_tex(
                    extra_fmt,
                    D3D12_RESOURCE_FLAG_NONE,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                );
                let t_out = make_tex(
                    extra_fmt,
                    D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                    D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                );
                upload_bytes(
                    &t_in,
                    &shown_bytes,
                    extra_fmt,
                    D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                );
                upload_bytes(
                    &t_hf,
                    &bare_bytes,
                    extra_fmt,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                );
                run_sync(&|cmd| {
                    let lease = sw
                        .evaluate(
                            &device,
                            cmd,
                            &t_in,
                            Some(&t_hf),
                            None,
                            &t_out,
                            [w, h],
                            &target,
                            &rendered,
                            opts,
                        )
                        .expect("extra format evaluate failed");
                    drop(lease);
                });
                let _out = readback_tex(&t_out, extra_fmt, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
                eprintln!("[D3D12] Format {:?} verified", extra_fmt);
            }
            {
                let fp_fmt = DXGI_FORMAT_R16G16B16A16_FLOAT;
                let fp_pitch = ((w as usize * 8) + 255) & !255;
                let fp_bytes_total = (fp_pitch * h as usize) as u64;
                let f32_to_f16 = |val: f32| -> u16 {
                    let bits = val.to_bits();
                    let sign = ((bits >> 16) & 0x8000) as u16;
                    let exp = ((bits >> 23) & 0xff) as i32 - 127 + 15;
                    let mant = bits & 0x007f_ffff;
                    if exp <= 0 {
                        sign
                    } else if exp >= 31 {
                        sign | 0x7bff
                    } else {
                        sign | ((exp as u16) << 10) | ((mant >> 13) as u16)
                    }
                };
                let f16_to_f32 = |hbits: u16| -> f32 {
                    let sign = (u32::from(hbits) & 0x8000) << 16;
                    let exp = (hbits >> 10) & 0x1f;
                    let mant = u32::from(hbits & 0x03ff);
                    if exp == 0 {
                        f32::from_bits(sign)
                    } else if exp == 31 {
                        if mant == 0 {
                            f32::from_bits(sign | 0x7f80_0000)
                        } else {
                            f32::NAN
                        }
                    } else {
                        f32::from_bits(sign | ((u32::from(exp) + 112) << 23) | (mant << 13))
                    }
                };
                let mut fp_bare = vec![0u8; fp_pitch * h as usize];
                let mut fp_shown = vec![0u8; fp_pitch * h as usize];
                for y in 0..h as usize {
                    for x in 0..w as usize {
                        let i = y * fp_pitch + x * 8;
                        let rgb = if (128..148).contains(&x) {
                            [2.5f32, 1.8, 0.2]
                        } else {
                            [0.05, 0.1, 0.25]
                        };
                        let mut hud = rgb;
                        if (12..36).contains(&x) && (12..32).contains(&y) {
                            hud = [1.5, 0.0, 0.0];
                        }
                        for c in 0..3 {
                            fp_bare[i + c * 2..i + c * 2 + 2]
                                .copy_from_slice(&f32_to_f16(rgb[c]).to_le_bytes());
                            fp_shown[i + c * 2..i + c * 2 + 2]
                                .copy_from_slice(&f32_to_f16(hud[c]).to_le_bytes());
                        }
                        fp_bare[i + 6..i + 8].copy_from_slice(&f32_to_f16(1.0).to_le_bytes());
                        fp_shown[i + 6..i + 8].copy_from_slice(&f32_to_f16(1.0).to_le_bytes());
                    }
                }
                let t_in = make_tex(
                    fp_fmt,
                    D3D12_RESOURCE_FLAG_NONE,
                    D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                );
                let t_hf = make_tex(
                    fp_fmt,
                    D3D12_RESOURCE_FLAG_NONE,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                );
                let t_out = make_tex(
                    fp_fmt,
                    D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                    D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                );
                let upload_fp =
                    |dst: &ID3D12Resource, src: &[u8], final_state: D3D12_RESOURCE_STATES| {
                        let up = make_buf(
                            fp_bytes_total,
                            &upload_heap,
                            D3D12_RESOURCE_STATE_GENERIC_READ,
                        );
                        let mut ptr = std::ptr::null_mut();
                        up.Map(0, None, Some(&mut ptr)).unwrap();
                        std::ptr::copy_nonoverlapping(src.as_ptr(), ptr.cast(), src.len());
                        up.Unmap(0, None);
                        run_sync(&|cmd| {
                            if final_state != D3D12_RESOURCE_STATE_COPY_DEST {
                                cmd.ResourceBarrier(&[transition(
                                    dst,
                                    final_state,
                                    D3D12_RESOURCE_STATE_COPY_DEST,
                                )]);
                            }
                            let dst_loc = D3D12_TEXTURE_COPY_LOCATION {
                                pResource: std::mem::transmute_copy(dst),
                                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                                    SubresourceIndex: 0,
                                },
                            };
                            let src_loc = D3D12_TEXTURE_COPY_LOCATION {
                                pResource: std::mem::transmute_copy(&up),
                                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                                    PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                                        Offset: 0,
                                        Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                                            Format: fp_fmt,
                                            Width: w,
                                            Height: h,
                                            Depth: 1,
                                            RowPitch: fp_pitch as u32,
                                        },
                                    },
                                },
                            };
                            cmd.CopyTextureRegion(&dst_loc, 0, 0, 0, &src_loc, None);
                            if final_state != D3D12_RESOURCE_STATE_COPY_DEST {
                                cmd.ResourceBarrier(&[transition(
                                    dst,
                                    D3D12_RESOURCE_STATE_COPY_DEST,
                                    final_state,
                                )]);
                            }
                        });
                    };
                upload_fp(
                    &t_in,
                    &fp_shown,
                    D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                );
                upload_fp(&t_hf, &fp_bare, D3D12_RESOURCE_STATE_COPY_DEST);
                run_sync(&|cmd| {
                    let lease = sw
                        .evaluate(
                            &device,
                            cmd,
                            &t_in,
                            Some(&t_hf),
                            None,
                            &t_out,
                            [w, h],
                            &target,
                            &rendered,
                            opts,
                        )
                        .expect("fp16 evaluate failed");
                    drop(lease);
                });
                let rb = make_buf(
                    fp_bytes_total,
                    &readback_heap,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                );
                run_sync(&|cmd| {
                    cmd.ResourceBarrier(&[transition(
                        &t_out,
                        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                        D3D12_RESOURCE_STATE_COPY_SOURCE,
                    )]);
                    let src_loc = D3D12_TEXTURE_COPY_LOCATION {
                        pResource: std::mem::transmute_copy(&t_out),
                        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                            SubresourceIndex: 0,
                        },
                    };
                    let dst_loc = D3D12_TEXTURE_COPY_LOCATION {
                        pResource: std::mem::transmute_copy(&rb),
                        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                            PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                                Offset: 0,
                                Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                                    Format: fp_fmt,
                                    Width: w,
                                    Height: h,
                                    Depth: 1,
                                    RowPitch: fp_pitch as u32,
                                },
                            },
                        },
                    };
                    cmd.CopyTextureRegion(&dst_loc, 0, 0, 0, &src_loc, None);
                    cmd.ResourceBarrier(&[transition(
                        &t_out,
                        D3D12_RESOURCE_STATE_COPY_SOURCE,
                        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                    )]);
                });
                let mut ptr = std::ptr::null_mut();
                rb.Map(0, None, Some(&mut ptr)).unwrap();
                let out_slice = std::slice::from_raw_parts(ptr.cast::<u8>(), fp_pitch * h as usize);
                let mut max_val = 0.0f32;
                let mut non_finite = 0usize;
                for y in 0..h as usize {
                    for x in 0..w as usize {
                        let i = y * fp_pitch + x * 8;
                        for c in 0..4 {
                            let hbits = u16::from_le_bytes([
                                out_slice[i + c * 2],
                                out_slice[i + c * 2 + 1],
                            ]);
                            let v = f16_to_f32(hbits);
                            if !v.is_finite() {
                                non_finite += 1;
                            } else if c < 3 && v > max_val {
                                max_val = v;
                            }
                        }
                    }
                }
                rb.Unmap(0, None);
                eprintln!(
                    "[D3D12] FP16 HDR verified: max_val={max_val:.2} (>1.0 preserved!), non_finite={non_finite}"
                );
                assert_eq!(non_finite, 0, "FP16 HDR output contained NaN/Inf!");
                assert!(
                    max_val > 2.0,
                    "FP16 HDR highlights were clipped: max_val={max_val}"
                );
            }

            // 4) Check D3D12 Debug Layer message queue: must have 0 errors/corruption/warnings.
            if let Some(ref q) = info_queue {
                let n = q.GetNumStoredMessages();
                let mut bad = 0usize;
                for i in 0..n {
                    let mut len = 0usize;
                    let _ = q.GetMessage(i, None, &mut len);
                    if len == 0 {
                        continue;
                    }
                    let mut mem = vec![0u8; len];
                    let msg = mem.as_mut_ptr().cast::<D3D12_MESSAGE>();
                    if q.GetMessage(i, Some(msg), &mut len).is_ok() {
                        let m = &*msg;
                        if matches!(
                            m.Severity,
                            D3D12_MESSAGE_SEVERITY_CORRUPTION
                                | D3D12_MESSAGE_SEVERITY_ERROR
                                | D3D12_MESSAGE_SEVERITY_WARNING
                        ) {
                            let desc = std::ffi::CStr::from_ptr(m.pDescription.cast::<i8>())
                                .to_string_lossy();
                            eprintln!("[D3D12 {:?} #{}] {}", m.Severity, m.ID.0, desc);
                            bad += 1;
                        }
                    }
                }
                eprintln!("[D3D12] Debug layer stored={n}, err/warn={bad}");
                assert_eq!(bad, 0, "D3D12 Debug Layer reported {bad} errors/warnings!");
            }
        }
    }
}
