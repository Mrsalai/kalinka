//! Offline-generated, byte-exact compact resource layouts for Ridge.
//! Added only to a second PSO. Its unmodified counterpart stays alive for
//! an ordinary bind if the current title tables do not satisfy the plan.
use super::{Stage, ridge_final};
use larp_shader::{FourCC, RootType, ShaderKind};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use windows::Win32::Graphics::Direct3D12::*;

pub(crate) struct CompactPlan {
    /// Only armed after the alternate PSO has actually been created.
    pub(crate) alt_cbv: Option<super::CbvPlan>,
    pub(crate) param: u32,
    /// Each word indexes this dense list, not the guest root slot.
    pub(crate) slots: Vec<u8>,
    pub(crate) words: Vec<(u8, u32, u8)>,
    pub(crate) dwords: usize,
    pub(crate) offset: usize,
    pub(crate) shared: bool,
}
struct Variant {
    group: &'static str,
    id: &'static str,
    base: &'static [u8],
    code: &'static [u8],
}
macro_rules! entry {
    ($dir:literal, $id:literal) => {
        Variant {
            group: $dir,
            id: $id,
            base: include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../profiles/ridge/",
                $dir,
                "/",
                $id,
                ".base.dxil"
            )),
            code: include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../profiles/ridge/",
                $dir,
                "/",
                $id,
                ".dxil"
            )),
        }
    };
}
static VARIANTS: &[Variant] = include!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../profiles/ridge/dispatch/entries.rs"
));
const MANIFEST: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../profiles/ridge/dispatch/manifest.csv"
));
struct Layout {
    variant: &'static Variant,
    stage: &'static str,
    zero: u32,
    dwords: usize,
    offset: usize,
    words: Vec<(u8, u32, u8)>,
    code: OnceLock<Arc<[u8]>>,
}

fn valid(stage: &str, v: &Variant) -> bool {
    let (Some((a, x)), Some((b, y))) = (ridge_final::parse(v.base), ridge_final::parse(v.code))
    else {
        return false;
    };
    if !matches!(
        (stage, x.kind),
        ("compute", ShaderKind::Compute)
            | ("mesh", ShaderKind::Mesh)
            | ("pixel", ShaderKind::Pixel)
    ) || x.kind != y.kind
        || x.shader_model != y.shader_model
        || x.dxil_version != y.dxil_version
        || a.version != b.version
        || x.bitcode == y.bitcode
    {
        return false;
    }
    // Binding metadata changes. All input, output and feature contracts remain identical.
    let stable = |t: FourCC| {
        !matches!(
            t,
            FourCC::PSV0 | FourCC::DXIL | FourCC::HASH | FourCC::STAT | FourCC::ILDB | FourCC::ILDN
        )
    };
    a.parts.iter().all(|p| {
        !stable(p.fourcc) || b.part(p.fourcc).is_some_and(|q| q.data == p.data)
            // DXC omits an empty per-primitive signature on round-trip.
            // No other missing or changed signature is equivalent.
            || (stage=="mesh" && p.fourcc==FourCC(*b"PSG1")
                && p.data==[0,0,0,0,8,0,0,0] && b.part(p.fourcc).is_none())
    }) && b
        .parts
        .iter()
        .all(|p| !stable(p.fourcc) || a.part(p.fourcc).is_some())
}

fn parse(line: &'static str) -> Option<Layout> {
    let mut cols = line.split(',');
    let id = cols.next()?;
    let variant = VARIANTS.iter().find(|v| v.id == id)?;
    let stage = cols.next()?;
    let zero = cols.next()?.parse().ok()?;
    let offset: usize = cols.next()?.parse().ok()?;
    let cs2 = matches!(variant.group, "compute2" | "compute3" | "compute5") && stage == "compute";
    let unpack = cs2 || (stage == "mesh" && matches!(variant.group, "geometry" | "geometry2" | "geometry3" | "geometry4" | "geometry6"));
    if offset > 64 {
        return None;
    }
    let mut n = offset;
    let mut words = Vec::new();
    for token in cols.next()?.split(';') {
        if token == "-" {
            words.push((0, 0, b'-'));
            n += 1;
            continue;
        }
        let mut f = token.split(':');
        let lane: u8 = f.next()?.parse().ok()?;
        let word: u32 = f.next()?.parse().ok()?;
        let mode = match f.next()? {
            "s" if unpack => b's',
            "n" if unpack => b'n',
            "u" if cs2 => b'u',
            "p" if cs2 => b'p',
            "r" => b'r',
            "b" => b'b',
            "z" => b'z',
            _ => return None,
        };
        if f.next().is_some() || u32::from(lane) == zero || word > 65535 {
            return None;
        }
        words.push((lane, word, mode));
        n += match mode {
            b'r' | b'u' | b'p' => 1,
            b's' => 3,
            _ => 2,
        };
    }
    let shared = id.ends_with(".shared");
    let offset_ok = if variant.group == "dual" {
        stage == "pixel" && offset > 0 && offset % 4 == 0 && id.ends_with(&format!(".dual{offset}"))
    } else {
        offset == if shared && stage == "pixel" { 32 } else { 0 }
    };
    if words.is_empty()
        || (zero == u32::MAX) != (stage == "compute")
        || cols.next().is_some()
        || !valid(stage, variant)
        || n > if cs2 { 128 } else { 64 }
        || !offset_ok
        || (shared && stage == "mesh" && n > 32)
    {
        return None;
    }
    Some(Layout {
        variant,
        stage,
        zero,
        dwords: n - offset,
        offset,
        words,
        code: OnceLock::new(),
    })
}
fn registry() -> &'static HashMap<&'static str, Layout> {
    static ALL: OnceLock<HashMap<&'static str, Layout>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut all = HashMap::new();
        for row in MANIFEST.lines().skip(1) {
            if let Some(l) = parse(row) {
                all.insert(l.variant.id, l);
            } else {
                tracing::warn!(
                    "ridge_bind rejected offline entry {:?}",
                    row.split(',').next()
                );
            }
        }
        tracing::info!(
            "ridge_bind layouts={} expected={}",
            all.len(),
            VARIANTS.len()
        );
        all
    })
}
fn mode() -> u8 {
    static MODE: OnceLock<u8> = OnceLock::new();
    *MODE.get_or_init(|| {
        std::env::var("LARP_RIDGE_BIND")
            .ok()
            .and_then(|v| v.parse().ok())
            .filter(|v| *v <= 3)
            .unwrap_or(0)
    })
}
fn dispatch() -> bool {
    static ENABLE: OnceLock<bool> = OnceLock::new();
    *ENABLE.get_or_init(|| std::env::var("LARP_RIDGE_DISPATCH").as_deref() == Ok("1"))
}
fn allowed(stage: &str, id: &str) -> bool {
    if !dispatch()
        && !registry()
            .get(id)
            .is_some_and(|l| matches!(l.variant.group, "bind" | "geometry5"))
    {
        return false;
    }
    match stage {
        "mesh" => true,
        "compute" => mode() == 3 && dispatch(),
        "pixel" => mode() >= 2,
        _ => false,
    }
}
pub(super) fn candidate(stages: &[Stage]) -> bool {
    mode() > 0
        && stages.iter().any(|s| {
            allowed(s.shader.stage, &s.shader.hash)
                && registry().contains_key(s.shader.hash.as_str())
        })
}
fn resolve(
    s: &Stage,
    bytes: &[u8],
    id: &str,
    param: u32,
    shared: bool,
) -> Option<(CompactPlan, Arc<[u8]>)> {
    let layout = registry().get(id)?;
    let t = s.translated();
    if s.quad
        || s.fallback
        || !s.plan.lists
        || layout.stage != s.shader.stage
        || layout.variant.base != bytes
        || t.host.root_cbvs.contains(&1)
        || layout.zero != u32::MAX
            && !t.host.user_data.iter().any(|u| {
                u.index == layout.zero && u.root == RootType::Other(larp_shader::emit::USER_ZERO)
            })
    {
        return None;
    }
    let mut slots = Vec::with_capacity(3);
    let mut words = Vec::with_capacity(layout.words.len());
    for &(idx, word, mode) in &layout.words {
        if mode == b'-' {
            words.push((0, 0, b'-'));
            continue;
        }
        if matches!(mode, b'b' | b'z' | b'p') && !s.plan.packed_tables
            || matches!(mode, b's' | b'n') && s.plan.packed_tables
        {
            return None;
        }
        let u = t
            .host
            .user_data
            .iter()
            .find(|u| u.index == u32::from(idx) && u.root == RootType::Table)?;
        if !s.plan.tables.iter().any(|p| p.slot == u.slot) {
            return None;
        }
        let slot = if let Some(i) = slots.iter().position(|&s| s == u.slot) {
            i
        } else {
            if slots.len() == 8 {
                return None;
            }
            slots.push(u.slot);
            slots.len() - 1
        };
        words.push((slot as u8, word, mode));
    }
    // Never redirect other live title-table roots into the compact buffer.
    if t.host.user_data.iter().any(|u| {
        u.root == RootType::Table
            && !layout
                .words
                .iter()
                .any(|&(i, _, m)| m != b'-' && u32::from(i) == u.index)
    }) {
        return None;
    }
    Some((
        CompactPlan {
            alt_cbv: None,
            param,
            slots,
            words,
            dwords: layout.dwords,
            offset: layout.offset,
            shared,
        },
        layout
            .code
            .get_or_init(|| Arc::from(layout.variant.code))
            .clone(),
    ))
}
#[path = "ridge_cbv6.rs"]
pub(super) mod cbv6;
fn append(params: &mut Vec<D3D12_ROOT_PARAMETER1>, vis: D3D12_SHADER_VISIBILITY) {
    params.push(D3D12_ROOT_PARAMETER1 {
        ParameterType: D3D12_ROOT_PARAMETER_TYPE_CBV,
        Anonymous: D3D12_ROOT_PARAMETER1_0 {
            Descriptor: D3D12_ROOT_DESCRIPTOR1 {
                ShaderRegister: 1,
                RegisterSpace: 1,
                Flags: D3D12_ROOT_DESCRIPTOR_FLAG_DATA_VOLATILE,
            },
        },
        ShaderVisibility: vis,
    });
}
pub(super) fn install(
    stages: &mut [Stage],
    codes: &mut [Option<Arc<[u8]>>],
    params: &mut Vec<D3D12_ROOT_PARAMETER1>,
    paired: bool,
) -> Option<()> {
    // Limit D3D12 root cost before serialization. Existing arrays contain
    // constants, one-view descriptor tables and root descriptors only.
    let cost: usize = params
        .iter()
        .map(|p| {
            if p.ParameterType == D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE {
                1
            } else if p.ParameterType == D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS {
                // SAFETY: the parameter type selects Constants.
                unsafe { p.Anonymous.Constants.Num32BitValues as usize }
            } else {
                2
            }
        })
        .sum();
    if cost > 62 {
        return None;
    }
    let param = params.len() as u32;
    if mode() == 3
        && paired
        && stages.len() == 2
        && stages[0].shader.hash == "0a2ea81ca59d6510"
        && stages[1].shader.hash == "19acd330dacc8f32"
        && let Some((m, mc)) = resolve(
            &stages[0],
            codes[0].as_deref()?,
            "0a2ea81ca59d6510.pair.shared",
            param,
            true,
        )
        && let Some((p, pc)) = resolve(
            &stages[1],
            codes[1].as_deref()?,
            "19acd330dacc8f32.shared",
            param,
            true,
        )
    {
        append(params, D3D12_SHADER_VISIBILITY_ALL);
        stages[0].compact = Some(m);
        stages[1].compact = Some(p);
        codes[0] = Some(mc);
        codes[1] = Some(pc);
        return Some(());
    }
    // These MS/PS layouts share a single aligned upload and a single
    // b1 root descriptor. The pixel loads have been shifted by a whole
    // number of 16-byte rows. Each stage still gathers its own live words.
    if mode() == 3
        && dispatch()
        && !paired
        && stages.len() == 2
        && stages[0].shader.stage == "mesh"
        && stages[1].shader.stage == "pixel"
        && let Some(ms) = registry().get(stages[0].shader.hash.as_str())
        && let Some(ps) = registry().get(stages[1].shader.hash.as_str())
        && let offset = ms.dwords.next_multiple_of(4)
        && offset + ps.dwords <= 64
        && let id = format!("{}.dual{}", stages[1].shader.hash, offset)
        && let Some(shifted) = registry().get(id.as_str())
        && shifted.offset == offset
        && shifted.words == ps.words
        && shifted.zero == ps.zero
        && let Some((m, mc)) = resolve(&stages[0], codes[0].as_deref()?, ms.variant.id, param, true)
        && let Some((p, pc)) = resolve(
            &stages[1],
            codes[1].as_deref()?,
            shifted.variant.id,
            param,
            true,
        )
    {
        append(params, D3D12_SHADER_VISIBILITY_ALL);
        stages[0].compact = Some(m);
        stages[1].compact = Some(p);
        codes[0] = Some(mc);
        codes[1] = Some(pc);
        return Some(());
    }
    let mut changed = false;
    for (i, s) in stages.iter_mut().enumerate() {
        if !allowed(s.shader.stage, &s.shader.hash)
            || cost + 2 * (params.len() - param as usize + 1) > 64
        {
            continue;
        }
        let id = if i == 0 && paired {
            "0a2ea81ca59d6510.pair"
        } else {
            &s.shader.hash
        };
        if let Some((plan, code)) = resolve(s, codes[i].as_deref()?, id, params.len() as u32, false)
        {
            append(
                params,
                if s.shader.stage == "compute" {
                    D3D12_SHADER_VISIBILITY_ALL
                } else if s.shader.stage == "mesh" {
                    D3D12_SHADER_VISIBILITY_MESH
                } else {
                    D3D12_SHADER_VISIBILITY_PIXEL
                },
            );
            s.compact = Some(plan);
            codes[i] = Some(code);
            changed = true;
        }
    }
    changed.then_some(())
}
pub(super) fn accepted(stages: &[Stage]) {
    static SEEN: OnceLock<Mutex<HashSet<(String, bool)>>> = OnceLock::new();
    let mut seen = SEEN
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    for s in stages {
        if let Some(c) = &s.compact
            && seen.insert((s.shader.hash.to_string(), c.shared))
        {
            tracing::info!(
                "ridge_bind accepted stage={} hash={} shared={} offset={} entries={} root={}",
                s.shader.stage,
                s.shader.hash,
                c.shared,
                c.offset,
                c.words.len(),
                c.param
            );
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ridge_bind_manifest_is_exact_and_bounded() {
        assert_eq!(registry().len(), VARIANTS.len());
        assert!(VARIANTS.len() >= 7);
        for v in VARIANTS {
            let l = &registry()[v.id];
            assert_eq!(l.variant.code, v.code);
            assert!(l.words.iter().any(|w| w.2 != b'-'));
        }
    }
    #[test]
    fn ridge_dispatch_whitelist_contracts() {
        let mesh = &registry()["a6a6702e5c2a8ba9"];
        assert_eq!(mesh.stage, "mesh");
        assert_eq!(mesh.dwords, 36);
        assert!(mesh.words.iter().all(|w| w.2 == b'r'));
        let mut cs = 0;
        for v in VARIANTS {
            let l = &registry()[v.id];
            if matches!(v.group, "compute" | "compute2" | "compute3" | "compute5") {
                assert_eq!(l.stage, "compute");
                assert_eq!(l.zero, u32::MAX);
                if v.group == "compute" {
                    assert!(l.words.iter().all(|w| matches!(w.2, b'r' | b'-')));
                }
                assert!(l.dwords <= 128);
                assert!(!v.id.contains('.'));
                cs += 1;
            } else {
                assert_ne!(l.zero, u32::MAX);
            }
        }
        assert!(cs > 0);
        for id in ["674e860f9713b8ce", "fd08d25a8c755b78"] {
            let l = &registry()[id];
            assert!(matches!(l.variant.group, "geometry" | "geometry2" | "geometry3" | "geometry4" | "geometry6"));
            assert!(l.words.iter().any(|w| w.2 == b's'));
        }
    }
    #[test]
    fn ridge_pair_offsets_are_disjoint_and_equivalent() {
        let mut count = 0;
        for v in VARIANTS.iter().filter(|v| v.group == "dual") {
            let (id, shift) = v.id.split_once(".dual").unwrap();
            let x = &registry()[v.id];
            let y = &registry()[id];
            assert_eq!(x.offset, shift.parse::<usize>().unwrap());
            assert_eq!(x.words, y.words);
            assert_eq!(x.zero, y.zero);
            assert_eq!(v.base, y.variant.base);
            assert!(x.offset + x.dwords <= 64 && x.offset % 4 == 0);
            count += 1;
        }
        assert!(count > 0);
    }
    #[test]
    fn ridge_bind_shared_pair_matches_both_bases() {
        for id in ["0a2ea81ca59d6510.pair", "19acd330dacc8f32"] {
            let original = &registry()[id];
            let both = &registry()[format!("{id}.shared").as_str()];
            assert_eq!(both.variant.base, original.variant.base);
        }
    }
}
