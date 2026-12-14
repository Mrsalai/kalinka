//! Final DXIL admission after all translator, replacement and paired-PSO choices.
//! No filesystem reads, recompilation, or lookup on the draw path. A manifest
//! entry is trusted for semantics only after offline verification by its author.
//! Here we enforce byte identity of the input and the host-visible interface.
use larp_shader::{Container, DxilProgram, FourCC, ShaderKind};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

#[path = "ridge_wave6.rs"]
mod wave6;

struct Pair {
    stage: &'static str,
    id: &'static str,
    base: &'static [u8],
    opt: &'static [u8],
}

#[allow(unused_macros)]
macro_rules! pair {
    ($stage:literal, $id:literal) => {
        Pair {
            stage: $stage,
            id: $id,
            base: include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../profiles/ridge/final/",
                $id,
                ".base.dxil"
            )),
            opt: include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../profiles/ridge/final/",
                $id,
                ".opt.dxil"
            )),
        }
    };
}

static PAIRS: &[Pair] = include!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../profiles/ridge/final/pairs.rs"
));

pub(super) fn parse(bytes: &[u8]) -> Option<(Container<'_>, DxilProgram<'_>)> {
    let c = Container::parse(bytes).ok()?;
    if c.size != bytes.len()
        || c.part(FourCC::PSV0)?.data.is_empty()
        || c.part(FourCC::SFI0)?.data.len() != 8
    {
        return None;
    }
    let mut end = 32 + 4 * c.parts.len();
    let mut tags = HashSet::new();
    for p in &c.parts {
        if p.offset < end || !tags.insert(p.fourcc) {
            return None;
        }
        end = p.offset + 8 + p.data.len();
    }
    let part = c.part(FourCC::DXIL)?.data;
    let dx = DxilProgram::parse(part).ok()?;
    if !dx.prefix.is_empty() || !dx.trailer.is_empty() || dx.bitcode.len() + 24 != part.len() {
        return None;
    }
    Some((c, dx))
}

fn compatible(stage: &str, before: &[u8], after: &[u8]) -> bool {
    let (Some((a, x)), Some((b, y))) = (parse(before), parse(after)) else {
        return false;
    };
    if !matches!(
        (stage, x.kind),
        ("mesh", ShaderKind::Mesh)
            | ("pixel", ShaderKind::Pixel)
            | ("vertex", ShaderKind::Vertex)
            | ("compute", ShaderKind::Compute)
    ) || a.version != b.version
        || x.kind != y.kind
        || x.shader_model != y.shader_model
        || x.dxil_version != y.dxil_version
        || x.bitcode == y.bitcode
    {
        return false;
    }
    // Signatures (including per-primitive data), resources, feature flags,
    // embedded root signatures and unknown parts must match in both directions.
    let contract = |tag: FourCC| {
        !matches!(
            tag,
            FourCC::HASH | FourCC::STAT | FourCC::ILDB | FourCC::ILDN | FourCC::DXIL
        )
    };
    a.parts
        .iter()
        .all(|p| !contract(p.fourcc) || b.part(p.fourcc).is_some_and(|q| p.data == q.data))
        && b.parts
            .iter()
            .all(|p| !contract(p.fourcc) || a.part(p.fourcc).is_some())
}

struct Entry {
    pair: &'static Pair,
    code: OnceLock<Arc<[u8]>>,
}

#[derive(Default)]
struct Trace {
    seen: HashSet<(&'static str, String, &'static str, bool, bool)>,
    hits: usize,
    applied: usize,
}

struct Index {
    enabled: bool,
    trace: Option<Mutex<Trace>>,
    // Stage and size filter candidates; equality is never inferred
    // from the title hash, DXBC digest, a pointer or a truncated key.
    by_input: HashMap<(&'static str, usize), Vec<Entry>>,
}

impl Index {
    fn build(pairs: &'static [Pair], enabled: bool, trace: bool) -> Self {
        let mut this = Self {
            enabled,
            trace: trace.then(Mutex::default),
            by_input: HashMap::new(),
        };
        for p in pairs {
            if !compatible(p.stage, p.base, p.opt)
                || pairs
                    .iter()
                    .any(|q| q.stage == p.stage && q.base == p.base && q.opt != p.opt)
            {
                tracing::warn!(
                    id = p.id,
                    stage = p.stage,
                    "ridge_final invalid or conflicting pair"
                );
                continue;
            }
            this.by_input
                .entry((p.stage, p.base.len()))
                .or_default()
                .push(Entry {
                    pair: p,
                    code: OnceLock::new(),
                });
        }
        this
    }

    fn lookup(&self, stage: &'static str, bytes: &[u8]) -> Option<&Entry> {
        self.by_input
            .get(&(stage, bytes.len()))?
            .iter()
            .find(|e| e.pair.base == bytes)
    }
}

fn index() -> Option<&'static Index> {
    static INDEX: OnceLock<Option<Index>> = OnceLock::new();
    INDEX
        .get_or_init(|| {
            let flag = |name| std::env::var(name).as_deref() == Ok("1");
            let enabled = flag("LARP_RIDGE_FINAL");
            let trace = flag("LARP_RIDGE_TRACE");
            (enabled || trace).then(|| Index::build(PAIRS, enabled, trace))
        })
        .as_ref()
}

pub(super) fn select(
    stage: &'static str,
    hash: &str,
    origin: &'static str,
    bytes: &[u8],
    quad: bool,
    fallback: bool,
) -> Option<Arc<[u8]>> {
    // Both warm-cache replay and live creation reach this point with the
    // actual host DXIL. The PSO key is derived from the returned bytes.
    let wave = wave6::select(stage, hash, origin, bytes, quad, fallback);
    #[cfg(test)]
    super::super::ridge6_device_test::observe_wave(hash, wave.as_deref(), fallback);
    if let Some(code) = wave {
        return Some(code);
    }
    let index = index()?;
    let found = index.lookup(stage, bytes);
    let code = found
        .filter(|_| index.enabled && !quad && !fallback)
        .map(|e| e.code.get_or_init(|| Arc::from(e.pair.opt)).clone());
    if let Some(trace) = &index.trace {
        let mut counts = trace.lock().unwrap_or_else(|e| e.into_inner());
        if counts
            .seen
            .insert((stage, hash.to_owned(), origin, quad, fallback))
        {
            counts.hits += usize::from(found.is_some());
            counts.applied += usize::from(code.is_some());
            tracing::info!(
                hash,
                stage,
                origin,
                quad,
                fallback,
                hit = found.is_some(),
                applied = code.is_some(),
                variant = found.map_or("-", |e| e.pair.id),
                seen = counts.seen.len(),
                hits = counts.hits,
                selected = counts.applied,
                "ridge_final"
            );
        }
    }
    code
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ridge_final_manifest_checks_both_interfaces_and_exact_inputs() {
        let index = Index::build(PAIRS, true, false);
        for p in PAIRS {
            let got = index
                .lookup(p.stage, p.base)
                .unwrap_or_else(|| panic!("invalid pair {}", p.id));
            assert_eq!(got.pair.opt, p.opt);
            assert!(!compatible("invalid", p.base, p.opt));
            assert!(!compatible(p.stage, p.base, p.base));
            assert!(!compatible(p.stage, p.base, &p.opt[..p.opt.len() - 1]));
            let mut changed = p.base.to_vec();
            changed[4] ^= 1;
            assert!(index.lookup(p.stage, &changed).is_none());
            let mut altered = p.opt.to_vec();
            let at = Container::parse(&altered)
                .unwrap()
                .part(FourCC::PSV0)
                .unwrap()
                .offset
                + 8;
            altered[at] ^= 1;
            assert!(!compatible(p.stage, p.base, &altered));
        }
    }
}
