use super::*;
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

#[test]
fn every_small_triangle_has_a_place_of_its_own() {
    for level in 0..6 {
        let (side, third) = (1u32 << level, 1.0 / 3.0);
        let mut seen = vec![false; 1 << (2 * level)];
        for i in 0..side {
            for j in 0..side - i {
                for upper in [false, true] {
                    if upper && i + j + 1 >= side {
                        continue;
                    }
                    let into = if upper { 2.0 * third } else { third };
                    let at = place((i as f32 + into) / side as f32, (j as f32 + into) / side as f32, level) as usize;
                    assert!(!std::mem::replace(&mut seen[at], true), "level {level}: {at} twice");
                }
            }
        }
        assert!(seen.into_iter().all(|s| s), "level {level}");
    }
    // The first division: corner 0, the middle, corner 1, corner 2.
    assert_eq!([(0.1, 0.1), (0.4, 0.4), (0.8, 0.1), (0.1, 0.8)].map(|(u, v)| place(u, v, 1)), [0, 1, 2, 3]);
}

#[test]
fn a_state_is_known_where_all_its_texels_agree() {
    let corners = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]];
    assert_eq!(bake(corners, [8, 8], 2, |_, _| true), [0x55; 4]);
    assert_eq!(bake(corners, [8, 8], 2, |_, _| false), [0; 4]);
    // The left half is opaque: what touches the middle is not known.
    let inside = [[0.1, 0.1], [0.9, 0.1], [0.1, 0.9]];
    let half = bake(inside, [64, 64], 2, |x, _| x < 32);
    let of = |u: f32, v: f32| {
        let at = place(u, v, 2) as usize;
        half[at / 4] >> (2 * (at % 4)) & 3
    };
    assert_eq!((of(0.05, 0.05), of(0.3, 0.05), of(0.6, 0.05), of(0.9, 0.05)), (OPAQUE, NOT_KNOWN, NOT_KNOWN, CLEAR));
}

const TEXELS: u32 = 64;
const LEVEL: u32 = 5;
const RAYS: u32 = 512;

/// Leaf-like: discs with holes, one quarter of it noise; not symmetric.
fn alpha(x: u32, y: u32) -> f32 {
    let (fx, fy) = (x as f32 / TEXELS as f32, y as f32 / TEXELS as f32);
    let disc = |cx: f32, cy: f32, r: f32| (fx - cx).hypot(fy - cy) < r;
    if x >= TEXELS / 2 && y >= TEXELS * 3 / 4 {
        return (x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663)) as u8 as f32 / 255.0;
    }
    if disc(0.35, 0.4, 0.3) && !disc(0.3, 0.3, 0.1) || disc(0.8, 0.2, 0.15) { 1.0 } else { 0.0 }
}
const CUT: f32 = 0.1;

/// The quad's triangles by their coordinates, which are their positions too.
const CORNERS: [[[f32; 2]; 3]; 2] = [[[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]], [[1.0, 1.0], [0.0, 1.0], [1.0, 0.0]]];

const PROGRAM: &str = r"
RaytracingAccelerationStructure scene : register(t0);
ByteAddressBuffer alpha : register(t1);
RWByteAddressBuffer found : register(u0);
static const float2 corners[6] = { {0,0}, {1,0}, {0,1}, {1,1}, {0,1}, {1,0} };
[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    RayDesc ray = { float3((id.xy + 0.5) / RAYS, -1), 0, float3(0, 0, 1), 10 };
    RayQuery<RAY_FLAG_NONE> q;
    q.TraceRayInline(scene, RAY_FLAG_NONE, 0xFF, ray);
    uint asked = 0;
    while (q.Proceed()) {
        asked++;
        uint p = 3 * q.CandidatePrimitiveIndex();
        float2 b = q.CandidateTriangleBarycentrics();
        float2 uv = corners[p] + b.x * (corners[p + 1] - corners[p]) + b.y * (corners[p + 2] - corners[p]);
        uint2 texel = min(uint2(uv * TEXELS), TEXELS - 1);
        if (asfloat(alpha.Load(4 * (texel.y * TEXELS + texel.x))) >= 0.1) q.CommitNonOpaqueTriangleHit();
    }
    uint hit = q.CommittedStatus() == COMMITTED_TRIANGLE_HIT ? 1 + q.CommittedPrimitiveIndex() : 0;
    found.Store2(8 * (id.y * RAYS + id.x), uint2(hit, asked));
}";

/// The program by `dxc` (`DXC`, else on the path), for Shader Model 6.6 as the
/// replacements are.
fn compiled() -> Vec<u8> {
    let dir = std::env::temp_dir().join(format!("larp-omm-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (from, to) = (dir.join("omm.hlsl"), dir.join("omm.dxil"));
    std::fs::write(&from, PROGRAM).unwrap();
    let dxc = std::env::var_os("DXC").unwrap_or_else(|| "dxc".into());
    let run = std::process::Command::new(dxc)
        .args(["-T", "cs_6_6", "-E", "main"])
        .args([format!("-DRAYS={RAYS}"), format!("-DTEXELS={TEXELS}")])
        .arg("-Fo")
        .args([&to, &from])
        .output()
        .expect("dxc starts");
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    let code = std::fs::read(&to).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    code
}

#[repr(C)]
struct Histogram {
    count: u32,
    level: u32,
    format: u32,
}
#[repr(C)]
struct Array {
    entries: u32,
    histogram: *const Histogram,
    input: u64,
    each: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE,
}
#[repr(C)]
struct Linkage {
    index: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE,
    format: DXGI_FORMAT,
    base: u32,
    array: u64,
}
/// The header's `D3D12_RAYTRACING_GEOMETRY_OMM_TRIANGLES_DESC`.
#[repr(C)]
struct Linked {
    triangles: *const D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC,
    linkage: *const Linkage,
}
const TYPE_ARRAY: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE(2);
const TYPE_LINKED: D3D12_RAYTRACING_GEOMETRY_TYPE = D3D12_RAYTRACING_GEOMETRY_TYPE(2);
const FOUR_STATES: u32 = 2;

struct Card {
    device: ID3D12Device5,
    queue: ID3D12CommandQueue,
    messages: Option<ID3D12InfoQueue>,
}

impl Card {
    /// The runtime of `LARP_TEST_D3D12` (a folder with `D3D12Core.dll` and
    /// `d3d12SDKLayers.dll` of 1.620.2).
    unsafe fn new() -> Card {
        let folder = std::env::var("LARP_TEST_D3D12").expect("LARP_TEST_D3D12: the Agility SDK's folder");
        let folder = std::ffi::CString::new(folder).unwrap();
        // SAFETY: the runtime's own objects.
        unsafe {
            let mut sdk: Option<ID3D12SDKConfiguration1> = None;
            D3D12GetInterface(&CLSID_D3D12SDKConfiguration, &mut sdk).unwrap();
            let factory: ID3D12DeviceFactory =
                sdk.unwrap().CreateDeviceFactory(620, windows::core::PCSTR(folder.as_ptr().cast())).expect("the SDK's runtime");
            match factory.GetConfigurationInterface::<ID3D12Debug>(&CLSID_D3D12Debug) {
                Ok(debug) => debug.EnableDebugLayer(),
                Err(e) => println!("no debug layer: {e}"),
            }
            let mut device: Option<ID3D12Device5> = None;
            factory.CreateDevice(None::<&windows::core::IUnknown>, D3D_FEATURE_LEVEL_12_0, &mut device).unwrap();
            let device = device.unwrap();
            let mut tier = D3D12_FEATURE_DATA_D3D12_OPTIONS5::default();
            device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS5, (&raw mut tier).cast(), size_of_val(&tier) as u32).unwrap();
            println!("ray tracing tier {}", tier.RaytracingTier.0);
            assert!(tier.RaytracingTier.0 >= 12, "no micromaps on this card");
            let queue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()).unwrap();
            let messages = device.cast().ok();
            Card { device, queue, messages }
        }
    }

    unsafe fn buffer(&self, heap: D3D12_HEAP_TYPE, size: u64, flags: D3D12_RESOURCE_FLAGS, state: D3D12_RESOURCE_STATES) -> ID3D12Resource {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: size.max(256),
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: flags,
            ..Default::default()
        };
        let heap = D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() };
        let mut out: Option<ID3D12Resource> = None;
        // SAFETY: a buffer's description.
        unsafe { self.device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut out).unwrap() };
        out.unwrap()
    }

    unsafe fn filled<T: Copy>(&self, with: &[T]) -> ID3D12Resource {
        // SAFETY: a mapped buffer of that size.
        unsafe {
            let b = self.buffer(D3D12_HEAP_TYPE_UPLOAD, size_of_val(with) as u64, D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_GENERIC_READ);
            let mut to = std::ptr::null_mut();
            b.Map(0, None, Some(&mut to)).unwrap();
            std::ptr::copy_nonoverlapping(with.as_ptr(), to.cast(), with.len());
            b
        }
    }

    /// Records the build of `inputs`; the structure and the bytes asked for.
    unsafe fn build(
        &self, list: &ID3D12GraphicsCommandList4, inputs: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS, keep: &mut Vec<ID3D12Resource>,
    ) -> (u64, D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO) {
        let uav = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
        // SAFETY: the caller's inputs live through the call; the buffers until the queue is done.
        unsafe {
            let mut info = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO::default();
            self.device.GetRaytracingAccelerationStructurePrebuildInfo(&inputs, &mut info);
            assert_ne!(info.ResultDataMaxSizeInBytes, 0);
            let state = D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE;
            let to = self.buffer(D3D12_HEAP_TYPE_DEFAULT, info.ResultDataMaxSizeInBytes, uav, state);
            let scratch = self.buffer(D3D12_HEAP_TYPE_DEFAULT, info.ScratchDataSizeInBytes, uav, D3D12_RESOURCE_STATE_COMMON);
            let desc = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC {
                DestAccelerationStructureData: to.GetGPUVirtualAddress(),
                Inputs: inputs,
                ScratchAccelerationStructureData: scratch.GetGPUVirtualAddress(),
                ..Default::default()
            };
            list.BuildRaytracingAccelerationStructure(&desc, None);
            let wait = D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() };
            list.ResourceBarrier(&[wait]);
            let at = to.GetGPUVirtualAddress();
            keep.extend([to, scratch]);
            (at, info)
        }
    }

    /// How much of what the debug layer said is a warning or worse, but for
    /// the advice to ask for features in a newer way.
    unsafe fn said(&self) -> u32 {
        let Some(messages) = &self.messages else { return 0 };
        let mut bad = 0;
        // SAFETY: each message into memory of its length.
        unsafe {
            for i in 0..messages.GetNumStoredMessages() {
                let mut len = 0;
                let _ = messages.GetMessage(i, None, &mut len);
                let mut text = vec![0u64; len.div_ceil(8)];
                let message = text.as_mut_ptr().cast::<D3D12_MESSAGE>();
                messages.GetMessage(i, Some(message), &mut len).unwrap();
                let text = std::ffi::CStr::from_ptr((*message).pDescription.cast()).to_string_lossy();
                if text.contains("CheckFeatureSupport is superseded") {
                    continue;
                }
                println!("{:?}: {text}", (*message).Severity);
                bad += u32::from((*message).Severity.0 <= D3D12_MESSAGE_SEVERITY_WARNING.0);
            }
        }
        bad
    }
}

/// Where `micromaps` is, they are built, linked and the pipeline allows them.
/// Each ray's hit (0, or 1 and the triangle) and how often the program was asked.
unsafe fn trace(card: &Card, code: &[u8], micromaps: bool) -> Vec<[u32; 2]> {
    let uav = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    // SAFETY: every object lives until the queue is done.
    unsafe {
        let allocator: ID3D12CommandAllocator = card.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
        let list: ID3D12GraphicsCommandList4 = card.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
        let mut keep = Vec::new();
        let positions: Vec<[f32; 3]> = CORNERS.iter().flatten().map(|c| [c[0], c[1], 0.0]).collect();
        let vertices = card.filled(&positions);
        let triangles = D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC {
            VertexFormat: DXGI_FORMAT_R32G32B32_FLOAT,
            VertexCount: 6,
            VertexBuffer: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE { StartAddress: vertices.GetGPUVirtualAddress(), StrideInBytes: 12 },
            ..Default::default()
        };
        let mut geometry = D3D12_RAYTRACING_GEOMETRY_DESC {
            Type: D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES,
            Anonymous: D3D12_RAYTRACING_GEOMETRY_DESC_0 { Triangles: triangles },
            ..Default::default()
        };
        let mut linkage = Linkage {
            index: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE { StartAddress: 0, StrideInBytes: 2 },
            format: DXGI_FORMAT_R16_UINT,
            base: 0,
            array: 0,
        };
        let linked = Linked { triangles: &triangles, linkage: &linkage };
        let inputs = |kind, flags, pointer: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0| D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
            Type: kind,
            Flags: flags,
            NumDescs: 1,
            DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
            Anonymous: pointer,
        };
        let fast = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PREFER_FAST_TRACE;
        if micromaps {
            let states: Vec<u8> = CORNERS.iter().flat_map(|c| bake(*c, [TEXELS; 2], LEVEL, |x, y| alpha(x, y) >= CUT)).collect();
            let mut by_state = [0u32; 4];
            states.iter().flat_map(|b| (0..4).map(move |i| b >> (2 * i) & 3)).for_each(|s| by_state[usize::from(s)] += 1);
            println!("small triangles clear {}, opaque {}, not known {}", by_state[0], by_state[1], by_state[2] + by_state[3]);
            let states = card.filled(&states);
            let each: Vec<[u32; 2]> = (0..2).map(|i| [i * bytes(LEVEL) as u32, LEVEL | FOUR_STATES << 16]).collect();
            let each = card.filled(&each);
            let of = card.filled(&[0u16, 1]);
            let histogram = Histogram { count: 2, level: LEVEL, format: FOUR_STATES };
            let array = Array {
                entries: 1,
                histogram: &histogram,
                input: states.GetGPUVirtualAddress(),
                each: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE { StartAddress: each.GetGPUVirtualAddress(), StrideInBytes: 8 },
            };
            let pointer = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 { pGeometryDescs: (&raw const array).cast() };
            let (at, info) = card.build(&list, inputs(TYPE_ARRAY, fast, pointer), &mut keep);
            println!("micromaps: {} bytes of states, {} on the card, {} scratch", 2 * bytes(LEVEL), info.ResultDataMaxSizeInBytes, info.ScratchDataSizeInBytes);
            linkage.array = at;
            linkage.index.StartAddress = of.GetGPUVirtualAddress();
            keep.extend([states, each, of]);
            geometry.Type = TYPE_LINKED;
            geometry.Anonymous = D3D12_RAYTRACING_GEOMETRY_DESC_0 { Triangles: Default::default() };
            (&raw mut geometry.Anonymous).cast::<Linked>().write(Linked { triangles: linked.triangles, linkage: &raw const linkage });
        }
        let pointer = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 { pGeometryDescs: &geometry };
        let (bottom, info) = card.build(&list, inputs(D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL, fast, pointer), &mut keep);
        println!("bottom level, micromaps {micromaps}: {} bytes, {} scratch", info.ResultDataMaxSizeInBytes, info.ScratchDataSizeInBytes);
        let one = |r: usize, c: usize| if r == c { 1.0f32.to_bits() } else { 0 };
        let mut instance = [0u32; 16];
        (0..3).for_each(|r| (0..4).for_each(|c| instance[4 * r + c] = one(r, c)));
        (instance[12], instance[14], instance[15]) = (0xFF << 24, bottom as u32, (bottom >> 32) as u32);
        let instance = card.filled(&instance);
        let pointer = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 { InstanceDescs: instance.GetGPUVirtualAddress() };
        let (top, _) = card.build(&list, inputs(D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL, fast, pointer), &mut keep);

        let root = crate::host::root_signature_from_params(
            &card.device.cast().unwrap(),
            &[
                crate::host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_SRV, 0),
                crate::host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_SRV, 1),
                crate::host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_UAV, 0),
            ],
        )
        .unwrap();
        let pipeline: ID3D12PipelineState = card
            .device
            .CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                Flags: D3D12_PIPELINE_STATE_FLAGS(if micromaps { ALLOW_IN_OLDER_PROGRAMS } else { 0 }),
                ..Default::default()
            })
            .expect("the pipeline");
        let texture: Vec<f32> = (0..TEXELS * TEXELS).map(|i| alpha(i % TEXELS, i / TEXELS)).collect();
        let texture = card.filled(&texture);
        let size = u64::from(RAYS * RAYS) * 8;
        let found = card.buffer(D3D12_HEAP_TYPE_DEFAULT, size, uav, D3D12_RESOURCE_STATE_COMMON);
        let back = card.buffer(D3D12_HEAP_TYPE_READBACK, size, D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_COPY_DEST);
        list.SetComputeRootSignature(&root);
        list.SetPipelineState(&pipeline);
        list.SetComputeRootShaderResourceView(0, top);
        list.SetComputeRootShaderResourceView(1, texture.GetGPUVirtualAddress());
        list.SetComputeRootUnorderedAccessView(2, found.GetGPUVirtualAddress());
        list.Dispatch(RAYS / 8, RAYS / 8, 1);
        list.ResourceBarrier(&[crate::host::transition(&found, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
        list.CopyResource(&back, &found);
        list.Close().unwrap();
        card.queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
        let fence: ID3D12Fence = card.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
        card.queue.Signal(&fence, 1).unwrap();
        fence.SetEventOnCompletion(1, Default::default()).unwrap();
        card.device.GetDeviceRemovedReason().expect("the device lives");
        let mut seen = std::ptr::null_mut();
        back.Map(0, None, Some(&mut seen)).unwrap();
        std::slice::from_raw_parts(seen.cast::<[u32; 2]>(), (RAYS * RAYS) as usize).to_vec()
    }
}

/// What 1000 micromaps take, and how long the CPU has for one.
unsafe fn costs(card: &Card) {
    for level in 2..=6 {
        let histogram = Histogram { count: 1000, level, format: FOUR_STATES };
        // (Any address but 0, as none is looked at.)
        let each = D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE { StartAddress: 256, StrideInBytes: 8 };
        let array = Array { entries: 1, histogram: &histogram, input: 256, each };
        let inputs = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
            Type: TYPE_ARRAY,
            Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PREFER_FAST_TRACE,
            NumDescs: 1,
            DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
            Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 { pGeometryDescs: (&raw const array).cast() },
        };
        let mut info = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO::default();
        // SAFETY: the inputs live through the call.
        unsafe { card.device.GetRaytracingAccelerationStructurePrebuildInfo(&inputs, &mut info) };
        let begin = std::time::Instant::now();
        for _ in 0..100 {
            std::hint::black_box(bake(CORNERS[0], [TEXELS; 2], level, |x, y| alpha(x, y) >= CUT));
        }
        println!(
            "level {level}: {} bytes of states each, 1000 are {} on the card, {} scratch; baked in {:.1} us each",
            bytes(level), info.ResultDataMaxSizeInBytes, info.ScratchDataSizeInBytes, begin.elapsed().as_secs_f64() * 1e4
        );
    }
}

/// `LARP_TEST_D3D12=<folder of the Agility SDK 1.620.2> DXC=<dxc.exe> cargo test ... -- --ignored --nocapture the_same_hits`
#[test]
#[ignore = "needs a card with ray tracing tier 1.2, the Agility SDK's runtime and dxc"]
fn the_same_hits_with_micromaps_as_without() {
    let code = compiled();
    // SAFETY: as each says.
    unsafe {
        let card = Card::new();
        let without = trace(&card, &code, false);
        let with = trace(&card, &code, true);
        costs(&card);
        let bad = card.said();
        // What the texture says, by the CPU.
        let texel = |r: usize| (r as u32 * TEXELS + TEXELS / 2) / RAYS;
        let side = RAYS as usize;
        let wrong = (0..side * side).filter(|&i| (alpha(texel(i % side), texel(i / side)) >= CUT) != (without[i][0] != 0)).count();
        let differ = (0..side * side).filter(|&i| with[i][0] != without[i][0]).count();
        let sum = |of: &[[u32; 2]], i: usize| of.iter().map(|r| u64::from(if i == 0 { r[0].min(1) } else { r[1] })).sum::<u64>();
        println!(
            "{} rays: {} hits, the program asked {} times; with micromaps {} hits, asked {} times; {differ} differ, {wrong} unlike the texture",
            side * side, sum(&without, 0), sum(&without, 1), sum(&with, 0), sum(&with, 1)
        );
        assert_eq!((differ, wrong, bad), (0, 0, 0));
        assert!(sum(&with, 1) * 2 < sum(&without, 1), "the micromaps were not used");
    }
}
