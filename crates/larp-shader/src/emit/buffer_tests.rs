//! Synthetic Wave64 compute programs adapted from LarpCity #6131. These exercise
//! translation on a simulated Wave32 host without dispatching a divergent shader.

use super::{HostShader, lane_pairs, lower, paired_or_refused, validator::Validator};
use crate::native::{
    ComputeIo, HwStage, NativeProgram, ResourceType, RootParam, RootType, StageIo, UsedResource,
};
use crate::{Container, ShaderError, io, ir, resource, structure, with_translation_setting};

const EMPTY: Container<'static> = Container {
    digest: [0; 16],
    version: (0, 0),
    size: 0,
    parts: Vec::new(),
    raw: &[],
};

/// One console wave. Load the output UAV from the table in s4, pass s0..s3
/// to the body in v1..v4, and store the result in v0 at byte zero.
fn compute(body: &[u32], lds_bytes: u32) -> NativeProgram {
    let mut words = vec![
        0xBE85_0380, // s_mov_b32 s5, 0
        0xF408_0202, // s_load_dwordx4 s[8:11], s[4:5], 0
        125 << 25,
    ];
    for i in 0..4 {
        words.push(0x7E00_0200 | (i + 1) << 17 | i); // v_mov_b32 v(i+1), s(i)
    }
    words.extend_from_slice(body);
    words.extend([
        0xE070_0000, // buffer_store_dword v0, off, s[8:11], 0
        0x8002_0000,
        0xBF81_0000, // s_endpgm
    ]);
    NativeProgram {
        stage: HwStage::Cs,
        wave64: true,
        vgprs: 16,
        layout: vec![
            RootParam {
                root: RootType::Constants,
                table_offset_dwords: 0,
                sgprs: 4,
                base_register: 0,
                user_data: 0,
                slot: 0,
            },
            RootParam {
                root: RootType::Table,
                table_offset_dwords: 0,
                sgprs: 1,
                base_register: 0,
                user_data: 4,
                slot: 1,
            },
        ],
        used: vec![UsedResource {
            kind: ResourceType::Uav,
            root: RootType::Table,
            table_offset_dwords: 0,
            lower_bound: 0,
            stride: 0,
            dwords: 4,
            user_data: 4,
            slot: 1,
        }],
        io: StageIo::Cs(ComputeIo {
            rsrc2: 5 << 1 | lds_bytes.div_ceil(512) << 15,
            threads: [64, 1, 1],
        }),
        code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
    }
}

fn validate(shader: &HostShader) {
    match Validator::load(Validator::default_path().as_deref()) {
        Ok(mut v) => v
            .validate(&mut shader.dxil.clone())
            .expect("DXIL validation"),
        Err(e) if std::env::var_os("LARP_DXIL").is_some() => panic!("LARP_DXIL: {e}"),
        Err(_) => {}
    }
}

fn paired(native: &NativeProgram, p: &ir::Program) -> HostShader {
    let (shader, wave) = lane_pairs(&EMPTY, native, p).expect("lane pairs");
    assert_eq!(wave, Some(32));
    assert_eq!(shader.lds_meetings, [0, 0]);
    shader
}

/// Check the hazard in the original lowering independently of the emitter's
/// choice. Only the loop cases should switch to the paired form.
fn check_selection(body: &[u32], lds_bytes: u32, loop_barrier: bool) -> HostShader {
    let native = compute(body, lds_bytes);
    let p = ir::build(&native.code, native.wave64, native.vgprs).expect("IR");
    let st = structure::structure(&p).expect("structure");
    let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resources");
    let io = io::raise(&p, &native).expect("IO");
    with_translation_setting(&lower::TEST_HOST_WAVE32, Some(true), || {
        let split = lower::lower(&lower::Parts {
            native: &native,
            p: &p,
            st: &st,
            io: &io,
            res: &res,
            inputs: Vec::new(),
            outputs: Vec::new(),
            prims: Vec::new(),
            mesh_stride: 0,
        })
        .expect("split lowering");
        assert_eq!(split.loop_barriers, loop_barrier);
        assert_eq!(split.wave_size, Some(32));
        if lds_bytes != 0 {
            assert!(split.lds_meetings[0] > 0, "{:?}", split.lds_meetings);
        }
        let emitted = super::emit(&EMPTY, &native, &p, &st, &io, &res).expect("emit");
        if loop_barrier {
            assert_ne!(emitted.dxil, split.dxil);
            assert_eq!(emitted, paired(&native, &p));
        } else {
            assert_eq!(emitted.dxil, split.dxil);
            assert_eq!(emitted.lds_meetings, split.lds_meetings);
        }
        validate(&emitted);
        emitted
    })
}

/// Save EXEC and jump past the head on the first iteration. On subsequent
/// iterations s[12:13] excludes lanes that have already left.
const HEAD: [u32; 4] = [
    0xBE8E_047E, // s_mov_b64 s[14:15], exec
    0xBE8C_047E, // s_mov_b64 s[12:13], exec
    0xBF82_0001, // s_branch past the head
    0x87FE_0C00, // s_and_b64 exec, s[0:1], s[12:13]
];

/// Slot ring in ae0deeafe219c15c. Each lane leaves when its read is
/// smaller than the value returned by its atomic add.
#[test]
fn group_memory_in_a_divergent_loop_takes_lane_pairs() {
    let mut body = vec![0x7E0A_0280]; // v_mov_b32 v5, 0
    body.extend(HEAD);
    body.extend([
        0xD8D8_0014,
        0x0600_0005, // ds_read_b32 v6, v5 offset:20
        0xD880_0040,
        0x0700_0005,                             // ds_add_rtn_u32 v7, v5, v0 offset:64
        0xBF8C_C07F,                             // s_waitcnt lgkmcnt(0)
        0x7C00_0000 | 0xC1 << 17 | 7 << 9 | 262, // v_cmp_lt_u32 vcc, v6, v7
        0xBE80_246A,                             // s_and_saveexec_b64 s[0:1], vcc
        0x8A8C_7E0C,                             // s_andn2_b64 s[12:13], s[12:13], exec
        0xBF85_FFF6,                             // s_cbranch_scc1 head
        0xBEFE_040E,                             // s_mov_b64 exec, s[14:15]
    ]);
    check_selection(&body, 68, true);
}

const LANE_NUMBER: [u32; 4] = [
    0xD765_0005,
    126 | 128 << 9, // v_mbcnt_lo_u32_b32 v5, exec_lo, 0
    0xD766_0005,
    127 | 261 << 9, // v_mbcnt_hi_u32_b32 v5, exec_hi, v5
];

fn straight_line() -> Vec<u32> {
    let mut body = LANE_NUMBER.to_vec();
    body.extend([
        0x340C_0A82, // v_lshlrev_b32 v6, 2, v5
        0xD834_0000,
        0x0000_0506, // ds_write_b32 v6, v5
        0xD8D8_0000,
        0x0900_0006, // ds_read_b32 v9, v6
        0xBF8C_C07F, // s_waitcnt lgkmcnt(0)
    ]);
    body
}

#[test]
fn straight_line_group_memory_keeps_two_host_waves() {
    check_selection(&straight_line(), 256, false);
}

/// The lowest remaining lane leaves each round. The two halves run 32
/// and 64 rounds respectively. The optional barrier has its own block.
fn rank_loop(barrier: bool) -> Vec<u32> {
    let mut body = HEAD.to_vec();
    if barrier {
        body.extend([0xBF8A_0000, 0xBF82_0000]); // s_barrier, s_branch +0
    }
    body.extend([
        0xD765_0008,
        126 | 128 << 9, // v_mbcnt_lo_u32_b32 v8, exec_lo, 0
        0xD766_0008,
        127 | 264 << 9,                          // v_mbcnt_hi_u32_b32 v8, exec_hi, v8
        0x7C00_0000 | 0xC2 << 17 | 8 << 9 | 128, // v_cmp_eq_u32 vcc, 0, v8
        0xBE80_246A,                             // s_and_saveexec_b64 s[0:1], vcc
        0x8A8C_7E0C,                             // s_andn2_b64 s[12:13], s[12:13], exec
        if barrier { 0xBF85_FFF5 } else { 0xBF85_FFF7 }, // s_cbranch_scc1 head
        0xBEFE_040E,                             // s_mov_b64 exec, s[14:15]
    ]);
    body
}

#[test]
fn lane_count_in_a_divergent_loop_takes_lane_pairs() {
    check_selection(&rank_loop(false), 0, true);
}

#[test]
fn explicit_barrier_in_a_divergent_loop_takes_lane_pairs() {
    let native = compute(&rank_loop(true), 0);
    let p = ir::build(&native.code, native.wave64, native.vgprs).expect("IR");
    let st = structure::structure(&p).expect("structure");
    let barrier = p
        .blocks
        .iter()
        .position(|b| b.insts.iter().any(|i| i.name() == "s_barrier"))
        .expect("explicit barrier");
    assert!(!lower::own_loop_tests(&st).unwrap()[barrier]);
    assert!(lower::own_loop_blocks(&st).unwrap()[barrier]);

    // The EXEC join is in the barrier block. The first split lowering cannot
    // exchange that mask there. Exercise the emitter's retries, whose local
    // lane count still leaves the explicit barrier inside the loop.
    let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resources");
    let io = io::raise(&p, &native).expect("IO");
    with_translation_setting(&lower::TEST_HOST_WAVE32, Some(true), || {
        let emitted = super::emit(&EMPTY, &native, &p, &st, &io, &res).expect("emit");
        assert_eq!(emitted, paired(&native, &p));
        validate(&emitted);
    });
}

#[test]
fn refused_pairing_fails_on_wave32_but_preserves_the_wave64_retry() {
    // Supply distinguishable shaders to the selection policy. A real pairing
    // refusal need not depend on a particular unsupported instruction.
    let split = check_selection(&straight_line(), 256, false);
    let native = compute(&rank_loop(false), 0);
    let p = ir::build(&native.code, native.wave64, native.vgprs).expect("IR");
    let pairs = paired(&native, &p);
    let hash = 0x0123_4567_89ab_cdef;
    for host32 in [true, false] {
        let choose = |attempt| paired_or_refused(Ok(split.clone()), attempt, hash, host32);
        assert_eq!(choose(None), Ok(split.clone()));
        assert_eq!(
            choose(Some(Ok((pairs.clone(), Some(32))))),
            Ok(pairs.clone())
        );
        let refusal = |what| (Err(ShaderError::Unsupported { offset: 0, what }), what);
        for (attempted, reason) in [
            refusal("lane pairs: a write to memory other than the thread group's"),
            refusal("a per-lane descriptor written where some lanes may keep the old one"),
            (Ok((pairs.clone(), Some(64))), "64-lane waves"),
        ] {
            let result = choose(Some(attempted));
            if !host32 {
                assert_eq!(result, Ok(split.clone()));
                continue;
            }
            let Err(ShaderError::Unsupported { what, .. }) = result else {
                panic!("expected Wave32 refusal for {reason}");
            };
            for detail in ["0123456789abcdef", "loop", "32-lane", reason] {
                assert!(what.contains(detail), "{detail:?} missing from {what:?}");
            }
        }
    }
}

/// Both of the upstream readback programs must translate. The DXIL checks
/// here cover their masked LDS accesses, not device memory ordering.
#[test]
fn paired_masked_peer_exchanges_keep_group_memory() {
    for peer in [
        &[0x3A10_0AA0][..],          // n ^ 32, on the same host thread
        &[0x4A10_0A81, 0x3610_10BF], // (n + 1) & 63, on another thread
    ] {
        let mut body = LANE_NUMBER.to_vec();
        body.extend([
            0x340C_0A82, // v6 = n * 4
            0x4A0E_0B02, // v7 = n + v2
        ]);
        body.extend_from_slice(peer);
        body.extend([
            0x4A14_1102,                             // v10 = peer + v2
            0x3410_1082,                             // v8 = peer * 4
            0x7C00_0000 | 0xC1 << 17 | 1 << 9 | 261, // v_cmp_lt_u32 vcc, v5, v1
            0xBE8C_246A,                             // s_and_saveexec_b64 s[12:13], vcc
            0xD834_0000,
            0x0000_0706, // ds_write_b32 v6, v7
            0xD8D8_0000,
            0x0900_0008,                              // ds_read_b32 v9, v8
            0xBF8C_C07F,                              // s_waitcnt lgkmcnt(0)
            0xBEFE_040C,                              // s_mov_b64 exec, s[12:13]
            0x7C00_0000 | 0xC5 << 17 | 10 << 9 | 265, // v_cmp_ne_u32 vcc, v9, v10
            0xBE90_106A,                              // s_bcnt1_i32_b64 s16, vcc
            0x7E00_0210,                              // v_mov_b32 v0, s16
        ]);
        let native = compute(&body, 256);
        let p = ir::build(&native.code, native.wave64, native.vgprs).expect("IR");
        let shader = paired(&native, &p);
        let names = lower::int_image_load_tests::dxil_names(&shader.dxil);
        assert!(names.iter().any(|n| n == "lds"), "{names:?}");
        validate(&shader);
    }
}

/// Two returning LDS counter atomics in straight-line code (as in CS_Visibility,
/// 369cbe906ea72764, which assigns emitter sort-key prefixes and sorted-buffer base
/// offsets on separate LDS dwords). Two 32-lane host waves race independently at each
/// atomic and can interleave in different orders, so the single console wave must pair.
#[test]
fn multiple_returning_lds_counter_atomics_take_lane_pairs() {
    let body = [
        0x7E0A_0280, // v_mov_b32 v5, 0
        0x4A0C_0181, // v_add_nc_u32 v6, 1, v0
        0xD880_0008,
        0x0700_0005, // ds_add_rtn_u32 v7, v5, v0 offset:8
        0xD880_000C,
        0x0800_0605, // ds_add_rtn_u32 v8, v5, v6 offset:12
        0xBF8C_C07F, // s_waitcnt lgkmcnt(0)
        0x4A00_1107, // v_add_nc_u32 v0, v7, v8
    ];
    let native = compute(&body, 64);
    let p = ir::build(&native.code, native.wave64, native.vgprs).expect("IR");
    let st = structure::structure(&p).expect("structure");
    let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resources");
    let io = io::raise(&p, &native).expect("IO");
    with_translation_setting(&lower::TEST_HOST_WAVE32, Some(true), || {
        let split = lower::lower(&lower::Parts {
            native: &native,
            p: &p,
            st: &st,
            io: &io,
            res: &res,
            inputs: Vec::new(),
            outputs: Vec::new(),
            prims: Vec::new(),
            mesh_stride: 0,
        })
        .expect("split lowering");
        assert!(!split.loop_barriers);
        assert!(split.split_lds_atomics);
        assert!(split.lds_meetings[0] > 0, "{:?}", split.lds_meetings);
        let emitted = super::emit(&EMPTY, &native, &p, &st, &io, &res).expect("emit");
        assert_ne!(emitted.dxil, split.dxil);
        assert_eq!(emitted, paired(&native, &p));
        validate(&emitted);
    });
    with_translation_setting(&lower::TEST_HOST_WAVE32, Some(false), || {
        let wave64 = lower::lower(&lower::Parts {
            native: &native,
            p: &p,
            st: &st,
            io: &io,
            res: &res,
            inputs: Vec::new(),
            outputs: Vec::new(),
            prims: Vec::new(),
            mesh_stride: 0,
        })
        .expect("wave64 lowering");
        assert!(!wave64.split_lds_atomics);
        assert_eq!(wave64.wave_size, Some(64));
    });
}

#[test]
fn single_returning_lds_counter_atomic_keeps_two_host_waves() {
    let body = [
        0x7E0A_0280, // v_mov_b32 v5, 0
        0xD880_0008,
        0x0700_0005, // ds_add_rtn_u32 v7, v5, v0 offset:8
        0xBF8C_C07F, // s_waitcnt lgkmcnt(0)
        0x7E00_0307, // v_mov_b32 v0, v7
    ];
    check_selection(&body, 64, false);
}

/// `LARP_HOST_FLOAT` (larpcity/larp #484, `lower::host_float_bits`): each bit changes only its
/// own instruction's lowering, and nothing changes off NVIDIA. Ported from that PR's
/// `bitmask_isolates_each_fast_path_in_emitted_dxil` and
/// `wave32_non_nvidia_keeps_host_float_disabled_while_nvidia_enables_it`; its runs on a device
/// (hardware and WARP) need the D3D12 test harness this tree does not have.
mod host_float_tests {
    use super::*;

    fn with_float_bits<R>(bits: u32, f: impl FnOnce() -> R) -> R {
        struct Reset(Option<u32>);
        impl Drop for Reset {
            fn drop(&mut self) {
                lower::set_test_host_float_bits(self.0);
            }
        }
        let _reset = Reset(lower::set_test_host_float_bits(Some(bits)));
        f()
    }

    const fn vgpr(n: u8) -> u16 {
        256 + n as u16
    }

    const fn vop1(op: u32, vdst: u8, src0: u16) -> u32 {
        0x7E00_0000 | (vdst as u32) << 17 | op << 9 | (src0 as u32 & 0x1FF)
    }

    const fn vop2(op: u32, vdst: u8, vsrc1: u8, src0: u16) -> u32 {
        (op << 25) | ((vdst as u32) << 17) | ((vsrc1 as u32) << 9) | (src0 as u32 & 0x1FF)
    }

    const fn v_mov_lit(vdst: u8, lit: u32) -> [u32; 2] {
        [vop1(0x01, vdst, 0xFF), lit]
    }

    /// VOP3 `v_med3_f32 vdst, src0, src1, src2`.
    const fn vop3_med3(vdst: u8, src0: u16, src1: u16, src2: u16) -> [u32; 2] {
        [(0x35 << 26) | (0x157 << 16) | (vdst as u32), ((src2 as u32) << 18) | ((src1 as u32) << 9) | (src0 as u32)]
    }

    /// `body` (reading v1..v4, writing v0) as [`super::super::emit`] translates it.
    fn build_valu_cs(body: &[u32]) -> HostShader {
        let native = compute(body, 0);
        let p = ir::build(&native.code, native.wave64, native.vgprs).expect("IR");
        let st = structure::structure(&p).expect("structure");
        let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resources");
        let io = io::raise(&p, &native).expect("IO");
        let shader = super::super::emit(&EMPTY, &native, &p, &st, &io, &res).expect("emit");
        validate(&shader);
        shader
    }

    /// The DXIL of `body` with `LARP_HOST_FLOAT` bits `bits`, under the passes of
    /// `LARP_SHADER_OPT` without the fast float forms (`FAST_FP`, `FAST_MUL_LEGACY`), which are
    /// on by default off AMD and already give `FMax`/`FMin` and the med3 clamp: the host float
    /// bits are what gives them then.
    fn dxil(bits: u32, body: &[u32]) -> Vec<u8> {
        let exact = super::super::bitcode::opt::ALL;
        with_translation_setting(&super::super::TEST_SHADER_OPT, Some(exact), || {
            with_float_bits(bits, || build_valu_cs(body).dxil)
        })
    }

    #[test]
    fn bitmask_isolates_each_fast_path_in_emitted_dxil() {
        // 1. FMax/FMin: only bit 0 changes emitted DXIL.
        let max_body = [vop2(0x10, 0, 2, vgpr(1))];
        let d0 = dxil(0, &max_body);
        assert_ne!(d0, dxil(1, &max_body), "bit 0 must affect v_max_f32 lowering");
        assert_eq!(d0, dxil(2, &max_body), "bit 1 must not affect v_max_f32 lowering");
        assert_eq!(d0, dxil(4, &max_body), "bit 2 must not affect v_max_f32 lowering");

        // 2. legacy_mul of two dynamic operands is unchanged by every bit.
        let mul_body = [vop2(0x07, 0, 2, vgpr(1))];
        let m0 = dxil(0, &mul_body);
        for bits in [1, 2, 4] {
            assert_eq!(m0, dxil(bits, &mul_body), "bit {bits} must leave dynamic v_mul_legacy_f32 unchanged");
        }

        // 3. legacy_mul with a normal constant skips its own zero check; a subnormal literal
        // does not.
        let sub_const_body = [vop2(0x07, 0, 1, 0xFF), 0x0000_0001];
        let norm_const_body = [vop2(0x07, 0, 1, 244)]; // 2.0 inline float
        let sub_dxil = dxil(2, &sub_const_body);
        let norm_base = dxil(0, &norm_const_body);
        let norm_dxil = dxil(2, &norm_const_body);
        assert_ne!(sub_dxil, norm_dxil, "a subnormal constant must not take the normal-constant shortcut");
        assert_eq!(sub_dxil, dxil(0, &sub_const_body), "a subnormal constant keeps the baseline");
        assert!(norm_dxil.len() <= norm_base.len(), "the constant shortcut must not grow the DXIL");

        // 4. med3 with two non-NaN constants in each position: only bit 2 changes it.
        for perm in [
            [vgpr(1), 128u16, 242u16], // (v, 0.0, 1.0)
            [128u16, vgpr(1), 242u16], // (0.0, v, 1.0)
            [128u16, 242u16, vgpr(1)], // (0.0, 1.0, v)
        ] {
            let med_body = vop3_med3(0, perm[0], perm[1], perm[2]);
            let d0 = dxil(0, &med_body);
            assert_eq!(d0, dxil(1, &med_body), "bit 0 must not affect med3 lowering");
            assert_eq!(d0, dxil(2, &med_body), "bit 1 must not affect med3 lowering");
            assert_ne!(d0, dxil(4, &med_body), "bit 2 must affect two-constant med3 lowering");
        }

        // 5. med3 with a NaN constant, or of three dynamic operands, keeps the baseline.
        let mut nan_med = v_mov_lit(2, 0x7FC0_0000).to_vec();
        nan_med.extend_from_slice(&v_mov_lit(3, 1.0f32.to_bits()));
        nan_med.extend_from_slice(&vop3_med3(0, vgpr(1), vgpr(2), vgpr(3)));
        assert_eq!(dxil(0, &nan_med), dxil(4, &nan_med), "a NaN constant in med3 keeps the baseline");
        let dyn_med = vop3_med3(0, vgpr(1), vgpr(2), vgpr(3));
        assert_eq!(dxil(0, &dyn_med), dxil(4, &dyn_med), "a dynamic med3 keeps the baseline");
    }

    #[test]
    fn wave32_non_nvidia_keeps_host_float_disabled_while_nvidia_enables_it() {
        assert_eq!(lower::resolve_host_float_bits(0b111, false), 0);
        assert_eq!(lower::resolve_host_float_bits(0b111, true), 0b111);
        assert_eq!(lower::resolve_host_float_bits(0b101, true), 0b101);

        let max_body = [vop2(0x10, 0, 2, vgpr(1))];
        with_translation_setting(&lower::TEST_HOST_WAVE32, Some(true), || {
            let base = dxil(0, &max_body);
            let non_nvidia = dxil(lower::resolve_host_float_bits(0b111, false), &max_body);
            let nvidia = dxil(lower::resolve_host_float_bits(0b111, true), &max_body);
            assert_eq!(base, non_nvidia, "a Wave32 host that is not NVIDIA's keeps the baseline");
            assert_ne!(base, nvidia, "an NVIDIA host with LARP_HOST_FLOAT takes the native forms");
        });
    }
}
