//! Offline single-block geometry decode. Never install a specialized program
//! in the general shader cache: its precondition is a draw-time property of b0.
use super::{AltCbvPso, PROFILES, Stage, VIS, registry};
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicU64, Ordering::Relaxed},
};
use windows::Win32::Graphics::Direct3D12::{D3D12_SHADER_BYTECODE as Code, ID3D12PipelineState};
use windows::core::Interface;

struct Version {
    code: &'static [u8],
    input: &'static str,
    output: &'static str,
    valid: OnceLock<bool>,
}
macro_rules! special {
    ($id:literal,$flavor:literal,$input:literal,$output:literal) => {
        Version {
            code: include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../profiles/ridge/mesh6special/",
                $id,
                ".",
                $flavor,
                ".dxil"
            )),
            input: $input,
            output: $output,
            valid: OnceLock::new(),
        }
    };
}
struct Family {
    id: &'static str,
    pixel: &'static str,
    // Index: VIS6 | CBV6 << 1. Each variant keeps its own input contract.
    versions: [Version; 4],
    ready: OnceLock<()>,
    counts: [AtomicU64; 4],
}
static FAMILIES: [Family; 2] = [
    Family {
        id: "df4b2c7798c14c90",
        pixel: "d9fcb8a4425fc59b",
        versions: [
            special!(
                "df4b2c7798c14c90",
                "plain",
                "6fefc8bbeef000a4595e9c3aac2b63a9b9cdc1965ab07914a4b8200b478ceb55",
                "75ef9ed7dedce30a518259f716c73ea6e6c0a94e1eab9dcecf0699907f5ce62a"
            ),
            special!(
                "df4b2c7798c14c90",
                "vis",
                "39f9a48238b337d2e35236a916e8ca5dd527aa403aeed38fa061706f524d9b20",
                "7732ec7480837aecabe4633b7fa512625f1716b0bf428d05e683664b8dc3b18d"
            ),
            special!(
                "df4b2c7798c14c90",
                "cbv",
                "a4a9e498900fb6fd94c2c6f702ec7b532e8e2d8525b1a9f2dbbb3f24885fa7e4",
                "8b0e3be5aa382d9d9a27f2844e8d2cf27289e6d8e5bb7ef3ff0605b4494f73cc"
            ),
            special!(
                "df4b2c7798c14c90",
                "cbvvis",
                "414f0d34066d3f84688b36cfb1efb6412b26998c801abb8a79ef215370e4f16c",
                "d31720ec36f92f027bf3a9bf6251d81afdccba164614cafb4940f31e47ec85db"
            ),
        ],
        ready: OnceLock::new(),
        counts: [const { AtomicU64::new(0) }; 4],
    },
    Family {
        id: "a6a6702e5c2a8ba9",
        pixel: "43fc2af1f70920f1",
        versions: [
            special!(
                "a6a6702e5c2a8ba9",
                "plain",
                "7095f734a48b8a40d0d7c667281224aa3b02a36b3706c7e16521d0ae8503e638",
                "c281c4a9fe3d765c59bb0ef87ae26394316f825b3465698403720eace8925898"
            ),
            special!(
                "a6a6702e5c2a8ba9",
                "vis",
                "e8e6988b481cb1a7b67c7b5331a9252aad5a31bf19354aecbecc96719257fd9b",
                "dd6a422357043e8ee90ee6f87856bc1c6126a0bd70d15965eb347f74013f5d1d"
            ),
            special!(
                "a6a6702e5c2a8ba9",
                "cbv",
                "a7454b4df78935eaa03681702012cbd3ade29e199624083b00463e66b7429afe",
                "43421a74dfe320d6aebad4affae6ba27cf9a22f55203439bf7e6f2b48f8f87c4"
            ),
            special!(
                "a6a6702e5c2a8ba9",
                "cbvvis",
                "c055e95df38e63fb78a42de7687b56001fe879a52d50f4b8bc045e0de10180f1",
                "b20587044fc133659d1e44ed3bcca9b8601346eacbc1aedb8b5fc39cb79d3530"
            ),
        ],
        ready: OnceLock::new(),
        counts: [const { AtomicU64::new(0) }; 4],
    },
];

#[inline]
pub(crate) fn single_block(b0: &[u32]) -> bool {
    b0.get(17) == Some(&0) && b0[13] >> 29 == 0
}

pub(crate) struct Special {
    family: &'static Family,
    normal: Option<AltCbvPso>,
    promoted: Option<AltCbvPso>,
    pub(crate) material_zero: Option<AltCbvPso>,
}

// Only 10:0:r of a6a6. The alternate CBV lives at word 12, whereas
// the material at word 14 keeps its ordinary tagged raw-heap encoding.
static ZERO: Version = Version {
    code: include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../profiles/ridge/material6/a6a6702e5c2a8ba9.0.dxil"
    )),
    input: "b20587044fc133659d1e44ed3bcca9b8601346eacbc1aedb8b5fc39cb79d3530",
    output: "f3de866a4063069c0c8a6aae9f9ec23680806f508f8f516d2bc41d71f2d90638",
    valid: OnceLock::new(),
};

// Single-header only. The vertex and triangle loops use a logical lane
// (base + physical lane), sharing the invariant header and exact counts.
static NARROW: [Version; 5] = [
    special!(
        "df4b2c7798c14c90",
        "vis32",
        "7732ec7480837aecabe4633b7fa512625f1716b0bf428d05e683664b8dc3b18d",
        "f8cae4d8fc7f512029cae59dc672faa525fac29d9b3816d43c204dfffa9af617"
    ),
    special!(
        "df4b2c7798c14c90",
        "cbvvis32",
        "d31720ec36f92f027bf3a9bf6251d81afdccba164614cafb4940f31e47ec85db",
        "6bdbea5f4314d236404784c8c3f87556f3a8b36d60091c53b2732e8f9b57c137"
    ),
    special!(
        "a6a6702e5c2a8ba9",
        "vis32",
        "dd6a422357043e8ee90ee6f87856bc1c6126a0bd70d15965eb347f74013f5d1d",
        "dff429eb473dbd5eb1b85a11f869fbf863487b2b8b1569f3af71b368175f1cc7"
    ),
    special!(
        "a6a6702e5c2a8ba9",
        "cbvvis32",
        "b20587044fc133659d1e44ed3bcca9b8601346eacbc1aedb8b5fc39cb79d3530",
        "724c1b94179e390f21ee46f67c099b3e7ff260b7c775dcceb06cb1aeac1cad68"
    ),
    special!(
        "a6a6702e5c2a8ba9",
        "032",
        "f3de866a4063069c0c8a6aae9f9ec23680806f508f8f516d2bc41d71f2d90638",
        "1d156e2d52fd8b3b65cda4561ba8198569d32355350ab0a16b4fe6f1f469c0c7"
    ),
];

fn narrow_index(family: &Family, variant: usize) -> Option<usize> {
    let second = std::ptr::eq(family, &FAMILIES[1]);
    match variant {
        1 => Some(if second { 2 } else { 0 }),
        3 => Some(if second { 3 } else { 1 }),
        4 if second => Some(4),
        _ => None,
    }
}

impl Special {
    pub(crate) fn material_pair(&self, current: usize) -> Option<(&AltCbvPso, &AltCbvPso)> {
        let close = self.promoted.as_ref()?;
        (close.pso.as_raw() as usize == current).then_some((self.material_zero.as_ref()?, close))
    }

    // A private packed CBV is never readable by the ordinary compact PSO.
    #[inline]
    pub(crate) fn pick(&self, single: bool, promoted: bool) -> Option<&AltCbvPso> {
        let selected = if !single {
            None
        } else if promoted {
            self.promoted.as_ref()
        } else {
            self.normal.as_ref()
        };
        if crate::ridge::measuring() {
            let category = match (single, selected.is_some(), promoted) {
                (false, _, _) => 0,
                (true, false, _) => 1,
                (_, true, false) => 2,
                (_, true, true) => 3,
            };
            self.family.counts[category].fetch_add(1, Relaxed);
        }
        selected
    }
}
pub(crate) fn report(seq: u64) {
    for f in &FAMILIES {
        let [other, missing, normal, promoted] = f.counts.each_ref().map(|n| n.swap(0, Relaxed));
        if other + missing + normal + promoted != 0 {
            tracing::info!(
                "ridge_mesh6 seq={seq} hash={} other={other} missing={missing} single={normal} single_cbv={promoted}",
                f.id
            );
        }
    }
}

// The single-block decoder no longer uses the wave operations of the
// multi-header reduction. The VIS path still needs them. Keep all other
// features, signatures, resource metadata and unknown parts byte-identical.
// This exception applies only after both shader digests have matched.
fn same_contract(parent: &[u8], code: &[u8], narrow: bool) -> bool {
    use super::super::ridge_final::parse;
    use larp_shader::{FourCC, ShaderKind};
    let (Some((a, x)), Some((b, y))) = (parse(parent), parse(code)) else {
        return false;
    };
    if x.kind != ShaderKind::Mesh
        || x.kind != y.kind
        || x.shader_model != y.shader_model
        || x.dxil_version != y.dxil_version
        || a.version != b.version
        || x.bitcode == y.bitcode
    {
        return false;
    }
    let stable = |tag| !matches!(tag, FourCC::HASH | FourCC::STAT | FourCC::DXIL);
    a.parts.iter().all(|p| {
        !stable(p.fourcc)
            || b.part(p.fourcc).is_some_and(|q| {
                p.data == q.data
                    || (narrow && p.fourcc == FourCC::PSV0
                        && p.data.len() >= 52 && p.data.len() == q.data.len()
                        && p.data[..40] == q.data[..40]
                        && p.data[40..44] == 128u32.to_le_bytes()
                        && q.data[40..44] == 32u32.to_le_bytes()
                        && p.data[44..] == q.data[44..])
                    || (!narrow && p.fourcc == FourCC::SFI0
                        && p.data == 0x06004000_u64.to_le_bytes()
                        && q.data == 0x06000000_u64.to_le_bytes())
            })
    }) && b
        .parts
        .iter()
        .all(|p| !stable(p.fourcc) || a.part(p.fourcc).is_some())
}

impl Version {
    // Call only with this version's fixed, embedded parent. Live DXIL is
    // compared separately for each pipeline, including deserialized ones.
    fn accepts(&self, parent: &'static [u8]) -> bool {
        *self.valid.get_or_init(|| {
            blake3::hash(parent).to_hex().as_str() == self.input
                && blake3::hash(self.code).to_hex().as_str() == self.output
                && same_contract(parent, self.code, NARROW.iter().any(|v| std::ptr::eq(v, self)))
        })
    }
}
fn bytecode(bytes: &[u8]) -> Code {
    Code {
        pShaderBytecode: bytes.as_ptr().cast(),
        BytecodeLength: bytes.len(),
    }
}

pub(crate) fn build(
    stages: &[Stage],
    codes: &[Option<Arc<[u8]>>],
    create: impl Fn(Code, Code) -> windows::core::Result<ID3D12PipelineState>,
) -> Option<Box<Special>> {
    static ENABLE: OnceLock<bool> = OnceLock::new();
    if !*ENABLE.get_or_init(|| std::env::var("LARP_RIDGE_MESH6").as_deref() == Ok("1")) {
        return None;
    }
    let [ms, ps] = stages else { return None };
    if ms.shader.stage != "mesh"
        || ps.shader.stage != "pixel"
        || ms.fallback
        || ps.fallback
        || ms.quad
        || ps.quad
        || ms.user_data?.1 < 18
    {
        return None;
    }
    let plan = ms.compact.as_ref()?;
    let family = FAMILIES
        .iter()
        .find(|f| f.id == ms.shader.hash && f.pixel == ps.shader.hash)?;
    let [Some(live), Some(pixel)] = codes else {
        return None;
    };
    let compact = registry().get(family.id)?.variant.code;
    let vis = VIS.iter().find(|v| v.id == family.id)?;
    let (version, base) = if live.as_ref() == compact {
        (0, compact)
    } else if live.as_ref() == vis.code && vis.supports(compact) {
        (1, vis.code)
    } else {
        return None;
    };
    static USE_NARROW: OnceLock<bool> = OnceLock::new();
    let narrow = larp_shader::emit::host_nvidia()
        && larp_shader::emit::host_max_wave() == 32
        && *USE_NARROW.get_or_init(|| std::env::var("LARP_RIDGE_MESH32").as_deref() == Ok("1"));
    let make = |n: usize, parent: &'static [u8]| -> Option<AltCbvPso> {
        let v = if n == 4 { &ZERO } else { &family.versions[n] };
        if !v.accepts(parent) {
            tracing::warn!(hash = family.id, n, "ridge_mesh6 rejected DXIL");
            return None;
        }
        // Keep the original specialization on any mismatch or driver refusal.
        let candidate = narrow.then(|| narrow_index(family, n)).flatten()
            .map(|i| &NARROW[i]).filter(|w| w.accepts(v.code));
        let fast = candidate.and_then(|w| create(bytecode(w.code), bytecode(pixel)).ok());
        if candidate.is_some() {
            tracing::debug!(hash=family.id, n, accepted=fast.is_some(), "ridge_mesh32");
            #[cfg(test)]
            eprintln!("ridge_mesh32 {} {n} accepted={}",family.id,fast.is_some());
        }
        let pso = match fast.map_or_else(|| create(bytecode(v.code), bytecode(pixel)), Ok) {
            Ok(pso) => pso,
            Err(e) => {
                if !crate::pipeline::blobs::passed_over() {
                    tracing::warn!(hash=family.id,n,error=%e,"ridge_mesh6 keeping general decoder");
                }
                return None;
            }
        };
        let pso_unk = Some(pso.cast::<windows::core::IUnknown>().ok()?);
        Some(AltCbvPso { pso, pso_unk })
    };
    let normal = make(version, base);
    let promoted = plan.alt_cbv.and_then(|armed| {
        let p = PROFILES.iter().find(|p| p.id == family.id)?;
        if armed.word != p.plan.word || armed.end != p.plan.end {
            return None;
        }
        make(version + 2, p.select(ms, live)?)
    });
    if normal.is_none() && promoted.is_none() {
        return None;
    }
    let material_zero = if family.id == "a6a6702e5c2a8ba9"
        && promoted.is_some()
        && version == 1
        && plan.offset == 0
        && plan.alt_cbv.is_some_and(|p| p.word == 12)
        && !ms.translated().stores
        && !ps.translated().stores
        && std::env::var("LARP_RIDGE_MATERIAL6").as_deref() == Ok("1")
    {
        make(4, family.versions[3].code)
    } else {
        None
    };
    family.ready.get_or_init(|| {
        tracing::info!(
            hash = family.id,
            pixel = family.pixel,
            vis = version == 1,
            mesh32_requested = narrow,
            normal = normal.is_some(),
            cbv = promoted.is_some(),
            material = material_zero.is_some(),
            "ridge_mesh6 ready"
        );
    });
    Some(Box::new(Special {
        family,
        normal,
        promoted,
        material_zero,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_proven_single_block_is_specialized() {
        let mut b = [0u32; 20];
        for n in 0..18 {
            assert!(!single_block(&b[..n]));
        }
        for mode in 0..8 {
            for low in [0, 1, 0x1fffffff] {
                for w in [0, 1, 0x80000000, u32::MAX] {
                    b[13] = mode << 29 | low;
                    b[17] = w;
                    assert_eq!(single_block(&b), mode == 0 && w == 0);
                }
            }
        }
    }
    #[test]
    fn narrow_decoders_match_only_their_single_header_parent() {
        let mut seen = 0;
        for family in &FAMILIES {
            for n in 0..=4 {
                if let Some(i) = narrow_index(family, n) {
                    let parent = if n == 4 { &ZERO } else { &family.versions[n] };
                    assert!(NARROW[i].accepts(parent.code));
                    assert!(!same_contract(parent.code, NARROW[i].code, false));
                    seen += 1;
                }
            }
        }
        assert_eq!(seen, 5);
        for vertices in 1..=128 {
            for triangles in 1..=128 {
                let mut visits = [0; 128];
                for base in (0..vertices.max(triangles)).step_by(32) {
                    for lane in 0..32 {
                        let j = base + lane;
                        visits[j] += usize::from(j < vertices) + 2 * usize::from(j < triangles);
                    }
                }
                for (j, actual) in visits.iter().enumerate() {
                    assert_eq!(*actual, usize::from(j < vertices) + 2 * usize::from(j < triangles));
                }
            }
        }
    }

    #[test]
    fn each_decoder_matches_its_exact_parent() {
        assert!(ZERO.accepts(FAMILIES[1].versions[3].code));
        for f in &FAMILIES {
            let vis = VIS.iter().find(|v| v.id == f.id).unwrap();
            let cbv = PROFILES.iter().find(|v| v.id == f.id).unwrap();
            let base = registry().get(f.id).unwrap().variant.code;
            for (v, parent) in f.versions.iter().zip([base, vis.code, cbv.code, vis.cbv]) {
                assert!(v.accepts(parent), "{} {}", f.id, v.input);
                assert_ne!(v.input, v.output);
            }
        }
    }
}
