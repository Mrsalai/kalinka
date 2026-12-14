//! Private CBV variants of compact shaders. A descriptor is meaningful only
//! alongside the matching PSO. Neither the global slot table nor the old
//! compact PSO uses the private word format.
use super::super::{AltCbvPso, CbvPlan};
use super::{CompactPlan, Stage, Variant, registry, valid};
use std::sync::{Arc, OnceLock};
use windows::Win32::Graphics::Direct3D12::{D3D12_SHADER_BYTECODE, ID3D12PipelineState};
use windows::core::Interface;

#[path = "ridge_mesh6.rs"]
pub(crate) mod mesh6;

struct Profile {
    id: &'static str,
    stage: &'static str,
    source: &'static str,
    plan: CbvPlan,
    loads: usize,
    code: &'static [u8],
    ready: OnceLock<bool>,
    logged: OnceLock<()>,
}
macro_rules! profile {
    ($id:literal, $stage:literal, $source:literal, $word:literal, $end:literal, $loads:literal) => {
        Profile {
            id: $id,
            stage: $stage,
            source: $source,
            plan: CbvPlan {
                word: $word,
                end: $end,
            },
            loads: $loads,
            code: include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../profiles/ridge/cbv6/",
                $id,
                ".dxil"
            )),
            ready: OnceLock::new(),
            logged: OnceLock::new(),
        }
    };
}
static PROFILES: [Profile; 43] = include!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../profiles/ridge/cbv6/entries.rs"
));

struct Visibility {
    id: &'static str,
    code: &'static [u8],
    cbv: &'static [u8],
    shared_code: OnceLock<Arc<[u8]>>,
    valid: OnceLock<bool>,
}
macro_rules! visibility {
    ($id:literal) => {
        Visibility {
            id: $id,
            code: include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../profiles/ridge/geometry6c/",
                $id,
                ".dxil"
            )),
            cbv: include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../profiles/ridge/cbv6/",
                $id,
                ".vis.dxil"
            )),
            shared_code: OnceLock::new(),
            valid: OnceLock::new(),
        }
    };
}
static VIS: [Visibility; 2] = [
    visibility!("df4b2c7798c14c90"),
    visibility!("a6a6702e5c2a8ba9"),
];

fn same_interface(stage: &str, base: &'static [u8], code: &'static [u8]) -> bool {
    use larp_shader::FourCC;
    let parse = super::ridge_final::parse;
    let psv = |v| parse(v).and_then(|(c, _)| c.part(FourCC::PSV0).map(|p| p.data));
    valid(
        stage,
        &Variant {
            group: "cbv6",
            id: "",
            base,
            code,
        },
    ) && psv(base) == psv(code)
}

impl Visibility {
    fn supports(&self, base: &'static [u8]) -> bool {
        *self.valid.get_or_init(|| {
            same_interface("mesh", base, self.code) && same_interface("mesh", self.code, self.cbv)
        })
    }
}
pub(in crate::pipeline::host) fn visibility(
    stages: &[Stage],
    codes: &mut [Option<Arc<[u8]>>],
) -> bool {
    static ENABLE: OnceLock<bool> = OnceLock::new();
    if !*ENABLE.get_or_init(|| std::env::var("LARP_RIDGE_VIS6").as_deref() == Ok("1")) {
        return false;
    }
    let Some(s) = stages.first() else {
        return false;
    };
    if s.compact.is_none() || s.shader.stage != "mesh" || s.fallback || s.quad {
        return false;
    }
    let Some(v) = VIS.iter().find(|v| v.id == s.shader.hash) else {
        return false;
    };
    let Some(base) = registry().get(v.id).map(|l| l.variant.code) else {
        return false;
    };
    if codes[0].as_deref() != Some(base) || !v.supports(base) {
        return false;
    }
    codes[0] = Some(
        v.shared_code
            .get_or_init(|| {
                tracing::info!(hash = v.id, "ridge_vis6 selected");
                Arc::from(v.code)
            })
            .clone(),
    );
    true
}

impl Profile {
    fn source_slot(&self, plan: &CompactPlan) -> Option<(u8, usize)> {
        let i = self.plan.word.checked_sub(plan.offset)?;
        if self.plan.end == 0
            || self.plan.end % 16 != 0
            || self.plan.end > 4096 - 240
            || plan.dwords != plan.words.len()
            || plan
                .words
                .iter()
                .any(|w| !matches!(w.2, b'r' | b'-' | b'u' | b'p'))
        {
            return None;
        }
        let &(row, k, b'r') = plan.words.get(i)? else {
            return None;
        };
        Some((*plan.slots.get(usize::from(row))?, k as usize))
    }
    fn select(&self, s: &Stage, current: &[u8]) -> Option<&'static [u8]> {
        if self.stage != s.shader.stage || self.id != s.shader.hash || s.fallback || s.quad {
            return None;
        }
        let plan = s.compact.as_ref()?;
        let source = registry().get(self.source)?;
        if plan.offset != source.offset || plan.dwords != source.dwords {
            return None;
        }
        let (slot, k) = self.source_slot(plan)?;
        let table = s.plan.tables.iter().find(|p| p.slot == slot)?;
        if table.named.get(k).copied().flatten() != Some(larp_shader::ResourceType::Cbv) {
            return None;
        }
        let base = source.variant.code;
        if current == base {
            return (*self
                .ready
                .get_or_init(|| same_interface(self.stage, base, self.code)))
            .then_some(self.code);
        }
        let vis = VIS.iter().find(|v| v.id == self.id)?;
        (current == vis.code && vis.supports(base)).then_some(vis.cbv)
    }
}

/// Produce at most one extra PSO. When two stages share an upload, change a
/// single word for the stage with the most matching reads. Do not construct
/// all four shader combinations or introduce a new root parameter.
pub(in crate::pipeline::host) fn build(
    stages: &mut [Stage],
    codes: &[Option<Arc<[u8]>>],
    create: impl FnOnce(
        D3D12_SHADER_BYTECODE,
        D3D12_SHADER_BYTECODE,
    ) -> windows::core::Result<ID3D12PipelineState>,
) -> Option<AltCbvPso> {
    static ENABLE: OnceLock<bool> = OnceLock::new();
    if !*ENABLE.get_or_init(|| std::env::var("LARP_RIDGE_CBV6").as_deref() == Ok("1"))
        || stages.len() > 2
        || !stages.iter().any(|s| s.compact.is_some())
    {
        return None;
    }
    let (i, p, alt) = stages
        .iter()
        .enumerate()
        .filter_map(|(i, s)| {
            let p = PROFILES.iter().find(|p| p.id == s.shader.hash)?;
            Some((i, p, p.select(s, codes.get(i)?.as_deref()?)?))
        })
        .max_by_key(|(_, p, _)| p.loads)?;
    let bytecode = |n| {
        let bytes = if n == i {
            Some(alt)
        } else {
            codes.get(n).and_then(Option::as_deref)
        };
        bytes
            .map(|b| D3D12_SHADER_BYTECODE {
                pShaderBytecode: b.as_ptr().cast(),
                BytecodeLength: b.len(),
            })
            .unwrap_or_default()
    };
    let pso = match create(bytecode(0), bytecode(1)) {
        Ok(v) => v,
        Err(e) => {
            if !crate::pipeline::blobs::passed_over() {
                tracing::warn!(hash=p.id,error=%e,"ridge_cbv6 keeping compact PSO");
            }
            return None;
        }
    };
    let pso_unk = Some(pso.cast::<windows::core::IUnknown>().ok()?);
    stages[i].compact.as_mut()?.alt_cbv = Some(p.plan);
    p.logged.get_or_init(|| {
        tracing::info!(
            hash = p.id,
            stage = p.stage,
            word = p.plan.word,
            end = p.plan.end,
            "ridge_cbv6 ready"
        )
    });
    Some(AltCbvPso { pso, pso_unk })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ridge_cbv6_interfaces_and_word_ownership() {
        let mut ids = std::collections::HashSet::new();
        assert_eq!(PROFILES.len(), 43);
        for p in &PROFILES {
            assert!(ids.insert(p.id));
            let l = &registry()[p.source];
            assert_eq!(l.stage, p.stage);
            assert_eq!(l.variant.id.split('.').next(), Some(p.id));
            assert_eq!(l.dwords, l.words.len());
            assert_eq!(l.words[p.plan.word - l.offset].2, b'r');
            assert!(p.plan.end > 0 && p.plan.end % 16 == 0 && p.plan.end + 240 <= 4096);
            assert!(same_interface(p.stage, l.variant.code, p.code), "{}", p.id);
        }
        for v in &VIS {
            assert!(v.supports(registry()[v.id].variant.code), "{}", v.id);
        }
    }
}
