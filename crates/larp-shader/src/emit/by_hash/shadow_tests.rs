//! Shadow program rules and cache keys, without title files.
use super::{classifier_setting, lowering_of, rule_digest, shadow_pair_host, shadow_pair_target};
use crate::dxbc::{Container, FourCC, u32_at};
use crate::native::{
    ComputeIo, HwStage, NativeProgram, ResourceType, RootParam, RootType, StageIo, UsedResource,
};
use crate::{ShaderError, emit, ir};

#[test]
fn only_fixed_wave32_native_nvidia_can_opt_in() {
    assert!(shadow_pair_host(true, false, true, 32, 32));
    assert!(!shadow_pair_host(false, false, true, 32, 32));
    assert!(!shadow_pair_host(true, true, true, 32, 32));
    assert!(!shadow_pair_host(true, false, false, 32, 32));
    for (min, max) in [(0, 0), (16, 32), (32, 64), (64, 64)] {
        assert!(!shadow_pair_host(true, false, true, min, max));
    }
}

// Exercise the real digest with a supplied hash and no title code.
fn key_for(h: u64, typed: bool, paired: bool) -> [u8; 32] {
    key_for_host(h, typed, paired, false)
}

fn key_for_host(h: u64, typed: bool, paired: bool, nvidia: bool) -> [u8; 32] {
    let c = Container { digest: [0; 16], version: (0, 0), size: 0, parts: vec![], raw: &[] };
    rule_digest(&c, h, lowering_of(h, typed, nvidia), paired)
}

#[test]
fn rounding_only_rekeys_the_nvidia_min_max_pyramid() {
    const PYRAMID: u64 = 0x52a8_6f2c_41d1_882b;
    assert_eq!(super::ROUNDED_POINT_SAMPLES, &[PYRAMID]);
    for h in [PYRAMID, PYRAMID ^ 1, 0x9991e29feaa26e3e, 0xbe6ce5d849d51127] {
        assert!(!lowering_of(h, false, false).rounded_points);
        assert_eq!(lowering_of(h, false, true).rounded_points, h == PYRAMID);
        for (typed, paired) in [(false, false), (true, true)] {
            let key = |nvidia| key_for_host(h, typed, paired, nvidia);
            assert_eq!(key(true) != key(false), h == PYRAMID, "{h:016x}");
        }
    }
}

#[test]
fn classifier_switch_respects_off_and_preserves_existing_opt_ins() {
    assert!(!classifier_setting(None));
    for off in ["0", " Off ", "FALSE", "no"] {
        assert!(!classifier_setting(Some(off)));
    }
    for on in ["1", "on", "yes", "", "enabled"] {
        assert!(classifier_setting(Some(on)));
    }
}

#[test]
fn typed_flags_rekey_the_three_classifiers_only() {
    assert!(!crate::SWITCHES.contains(&"LARP_CLASSIFIER_UINT"));
    for h in [0x9991e29feaa26e3e, 0x67353810417f6c19, 0x4e9b58cc637d9272] {
        assert_eq!(lowering_of(h, false, false).uint_buffer, None);
        assert_eq!(lowering_of(h, true, false).uint_buffer, Some((4, 480)));
        assert_ne!(key_for(h, false, false), key_for(h, true, false));
        assert_eq!(key_for(h, true, false), key_for(h, true, true));
    }
    for h in [0, 0x9991e29feaa26e3f, 0xbe6ce5d849d51127, 0x922e1d0ee1e19a85] {
        for paired in [false, true] {
            assert_eq!(key_for(h, false, paired), key_for(h, true, paired));
        }
    }
}

#[test]
fn only_the_two_measured_hashes_change_cache_keys() {
    assert!(!crate::SWITCHES.contains(&"LARP_SHADOW_LANE_PAIRS"));
    let key = |h, on| key_for(h, false, on);
    for h in [0xbe6ce5d849d51127, 0x922e1d0ee1e19a85] {
        assert!(shadow_pair_target(h) && super::stripped_gone_of(h));
        assert_eq!(super::rule_of(h), None);
        assert_ne!(key(h, false), key(h, true));
    }
    // Plain Cascades has a replacement. Leave it, PPPC and every
    // already-paired sibling on their regular paths.
    for &h in super::STRIPPED_GONE {
        if !matches!(h, 0xbe6ce5d849d51127 | 0x922e1d0ee1e19a85) {
            assert!(!shadow_pair_target(h));
            assert_eq!(key(h, false), key(h, true));
        }
    }
}

// Each guest thread writes 1 + its 64-lane index to its own UAV word.
// Address by guest (x, y) independently, so omitting a half-wave is visible.
fn program(barrier: bool) -> (NativeProgram, ir::Program) {
    let vop2 = |op: u32, dst: u32, src0: u32, src1: u32| op << 25 | dst << 17 | src1 << 9 | src0;
    let mut words = vec![
        0xbe82_03c1,
        0xbe83_0380,           // s[0:1] is the root descriptor address, s2 = -1, s3 = 0
        vop2(0x1a, 1, 131, 1), // v1 = y << 3
        vop2(0x1c, 1, 256, 1), // v1 |= x
        vop2(0x1b, 1, 255, 1),
        127,                   // bound the root UAV index even for incorrect thread IDs
        vop2(0x1a, 1, 130, 1), // v1 *= 4
        0x35 << 26 | 0x365 << 16,
        193 | (128 << 9), // v_mbcnt_lo_u32_b32 v0, -1, 0
        0x35 << 26 | 0x366 << 16,
        193 | (256 << 9),      // v_mbcnt_hi_u32_b32 v0, -1, v0
        vop2(0x25, 0, 129, 0), // v0 += 1
    ];
    if barrier {
        words.push(0xbf8a_0000); // s_barrier
    }
    words.extend([0x38 << 26 | 0x1c << 18 | 1 << 12, 0x80 << 24 | 1]); // buffer_store_dword v0, v1, s[0:3], 0 offen
    words.push(0xbf81_0000); // s_endpgm
    let native = NativeProgram {
        stage: HwStage::Cs,
        wave64: true,
        vgprs: 8,
        layout: vec![RootParam {
            root: RootType::Descriptor,
            table_offset_dwords: 0,
            sgprs: 2,
            base_register: 0,
            user_data: 0,
            slot: 0,
        }],
        used: vec![UsedResource {
            kind: ResourceType::Uav,
            root: RootType::Descriptor,
            table_offset_dwords: 0,
            lower_bound: 0,
            stride: 0,
            dwords: 4,
            user_data: 0,
            slot: 0,
        }],
        io: StageIo::Cs(ComputeIo {
            rsrc2: 2 << 1 | 1 << 11,
            threads: [8, 16, 1],
        }),
        code: words.into_iter().flat_map(u32::to_le_bytes).collect(),
    };
    let p = ir::build(&native.code, native.wave64, native.vgprs).unwrap();
    (native, p)
}

fn variants(native: &NativeProgram, p: &ir::Program) -> (emit::HostShader, emit::HostShader) {
    crate::with_translation_setting(&emit::lower::TEST_HOST_WAVE32, Some(true), || {
        let c = Container {
            digest: [0; 16],
            version: (0, 0),
            size: 0,
            parts: vec![],
            raw: &[],
        };
        let stock = emit::translate_built(&c, native, p).unwrap();
        assert_eq!(stock.root_uavs, [0]);
        let mut selected = stock.clone();
        assert!(emit::try_shadow_pairs(&mut selected, native, p, || {
            emit::lane_pairs(&c, native, p)
        }));
        assert_eq!(selected.user_data, stock.user_data);
        assert_ne!(selected.dxil, stock.dxil);
        let paired = Container::parse(&selected.dxil).unwrap();
        let psv = paired.part(FourCC::PSV0).unwrap().data;
        // PSV runtime info v2: min/max lanes, then thread dimensions.
        assert_eq!(
            [16, 20, 36, 40, 44].map(|at| u32_at(psv, 4 + at).unwrap()),
            [32, 32, 64, 1, 1]
        );
        (stock, selected)
    })
}

#[test]
fn two_guest_waves_become_64_host_threads_with_a_guarded_fallback() {
    let (mut native, p) = program(false);
    let (stock, selected) = variants(&native, &p);
    let mut changed = selected.clone();
    changed.root_uavs.push(1);
    for result in [
        Err(ShaderError::Malformed("cannot pair")),
        Ok((selected, Some(64))),
        Ok((changed, Some(32))),
    ] {
        let mut kept = stock.clone();
        assert!(!emit::try_shadow_pairs(&mut kept, &native, &p, || result));
        assert_eq!(kept, stock);
    }
    let mut kept = stock.clone();
    let unexpected = || panic!("ineligible program reached lane pairing");
    assert!(!emit::try_shadow_pairs(
        &mut kept,
        &native,
        &program(true).1,
        unexpected
    ));
    native.wave64 = false;
    assert!(!emit::try_shadow_pairs(&mut kept, &native, &p, unexpected));
    native.wave64 = true;
    for (threads, rsrc2) in [([16, 8, 1], 0), ([8, 16, 1], 1 << 15)] {
        native.io = StageIo::Cs(ComputeIo { threads, rsrc2 });
        assert!(!emit::try_shadow_pairs(&mut kept, &native, &p, unexpected));
    }
    assert_eq!(kept, stock);
}

#[cfg(feature = "host")]
#[test]
#[ignore = "requires an NVIDIA D3D12 device with fixed Wave32"]
fn shadow_pair_lane_indices_on_hardware() {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::{
        Common::DXGI_SAMPLE_DESC, CreateDXGIFactory2, IDXGIAdapter1, IDXGIFactory4,
    };
    use windows::core::Interface;

    // Keep the device and any driver timeout isolated from the test runner.
    const CHILD: &str = "LARP_TEST_SHADOW_PAIR_INDICES";
    if std::env::var_os(CHILD).is_none() {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                std::thread::current().name().unwrap(),
                "--nocapture",
            ])
            .env(CHILD, "1")
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let start = Instant::now();
        while child.try_wait().unwrap().is_none() {
            if start.elapsed() > Duration::from_secs(15) {
                let _ = child.kill();
                let _ = child.wait();
                panic!("shadow-pair D3D12 test timed out");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let output = child.wait_with_output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed;"),
            "{stdout}"
        );
        print!("{stdout}");
        return;
    }

    let host = emit::host::Host::new().expect("D3D12 shader test device");
    let device = &host.device;
    // SAFETY: the queries use the device's own LUID and correctly sized output structs.
    unsafe {
        let factory: IDXGIFactory4 = CreateDXGIFactory2(Default::default()).unwrap();
        let adapter: IDXGIAdapter1 = factory.EnumAdapterByLuid(device.GetAdapterLuid()).unwrap();
        let desc = adapter.GetDesc1().unwrap();
        let mut o = D3D12_FEATURE_DATA_D3D12_OPTIONS1::default();
        device
            .CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS1,
                (&raw mut o).cast(),
                size_of_val(&o) as u32,
            )
            .unwrap();
        assert_eq!(desc.VendorId, 0x10de);
        assert!(o.WaveOps.as_bool());
        assert_eq!((o.WaveLaneCountMin, o.WaveLaneCountMax), (32, 32));
        println!(
            "adapter: {}",
            String::from_utf16_lossy(&desc.Description).trim_end_matches('\0')
        );
    }

    type Output = [u32; 128];
    const BYTES: u64 = size_of::<Output>() as u64;
    let buffer = |kind, state, flags| -> ID3D12Resource {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: BYTES,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: flags,
            ..Default::default()
        };
        let heap = D3D12_HEAP_PROPERTIES {
            Type: kind,
            ..Default::default()
        };
        let mut out = None;
        // SAFETY: valid heap and buffer descriptions and an owned COM out pointer.
        unsafe {
            device.CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &desc,
                state,
                None,
                &mut out,
            )
        }
        .unwrap();
        out.unwrap()
    };
    let run = |shader: &emit::HostShader| -> Output {
        let (root, pso) = host.compute_pipeline(shader).unwrap();
        let data = buffer(
            D3D12_HEAP_TYPE_DEFAULT,
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        );
        let readback = buffer(
            D3D12_HEAP_TYPE_READBACK,
            D3D12_RESOURCE_STATE_COPY_DEST,
            D3D12_RESOURCE_FLAG_NONE,
        );
        let constants = vec![0u32; shader.user_data_dwords().max(1) as usize];
        // SAFETY: only user constants (zero UAV bias) and one root UAV are bound.
        // All resources stay alive through the fence. The transition borrows
        // data's COM pointer without releasing it, as in the GPU host.
        unsafe {
            let direct = D3D12_COMMAND_LIST_TYPE_DIRECT;
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: direct,
                    ..Default::default()
                })
                .unwrap();
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(direct).unwrap();
            let list: ID3D12GraphicsCommandList = device
                .CreateCommandList(0, direct, &allocator, &pso)
                .unwrap();
            list.SetComputeRootSignature(&root);
            list.SetComputeRoot32BitConstants(
                0,
                constants.len() as u32,
                constants.as_ptr().cast(),
                0,
            );
            list.SetComputeRootUnorderedAccessView(1, data.GetGPUVirtualAddress());
            list.Dispatch(1, 1, 1);
            list.ResourceBarrier(&[D3D12_RESOURCE_BARRIER {
                Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
                Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
                Anonymous: D3D12_RESOURCE_BARRIER_0 {
                    Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                        pResource: std::mem::transmute_copy(&data),
                        Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                        StateBefore: D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                        StateAfter: D3D12_RESOURCE_STATE_COPY_SOURCE,
                    }),
                },
            }]);
            list.CopyBufferRegion(&readback, 0, &data, 0, BYTES);
            list.Close().unwrap();
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
            queue.Signal(&fence, 1).unwrap();
            while fence.GetCompletedValue() == 0 {
                std::thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(fence.GetCompletedValue(), 1, "device removed");
            let mut mapped = std::ptr::null_mut();
            readback.Map(0, None, Some(&mut mapped)).unwrap();
            let words = mapped.cast::<Output>().read_unaligned();
            readback.Unmap(0, None);
            words
        }
    };
    let (native, p) = program(false);
    let (stock, paired) = variants(&native, &p);
    let expected: Output = std::array::from_fn(|i| (i % 64 + 1) as u32);
    assert_eq!(run(&stock), expected, "standard Wave32 translation");
    assert_eq!(run(&paired), expected, "paired Wave32 translation");
}
