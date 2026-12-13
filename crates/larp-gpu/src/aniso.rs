//! Host-only filtering policy. Translation and the stored shader stay unchanged.
use std::sync::{OnceLock, atomic::{AtomicU64, Ordering::Relaxed}};
use windows::Win32::Graphics::Direct3D12::{D3D12_FILTER, D3D12_SAMPLER_DESC};

fn parse(value: &str) -> u32 {
    match value.trim() {
        "4" => 4,
        "8" => 8,
        "16" => 16,
        _ => 0,
    }
}

pub(crate) fn level() -> u32 {
    static LEVEL: OnceLock<u32> = OnceLock::new();
    *LEVEL.get_or_init(|| {
        let value = std::env::var("LARP_ANISO").unwrap_or_default();
        let level = parse(&value);
        if level != 0 {
            tracing::info!("LARP_ANISO={level} trilinear and anisotropic mip chains");
        } else if !matches!(value.trim(), "" | "0") {
            tracing::warn!("invalid LARP_ANISO, keeping original filters");
        }
        level
    })
}

// Exact D3D12 filter values exclude comparison, min/max, point and mixed
// filters. Do not change fixed LOD, bias, addresses, or border colour.
pub(crate) fn policy(level: u32, filter: u32, max: u32, lo: f32, hi: f32) -> (u32, u32) {
    if level != 0 && lo < hi && matches!(filter, 0x15 | 0x55) {
        (0x55, level)
    } else {
        (filter, max)
    }
}

static DYNAMIC: AtomicU64 = AtomicU64::new(0);
static STATIC: AtomicU64 = AtomicU64::new(0);

pub(crate) fn dynamic(mut d: D3D12_SAMPLER_DESC) -> D3D12_SAMPLER_DESC {
    let before = (d.Filter.0 as u32, d.MaxAnisotropy);
    let after = policy(level(), before.0, before.1, d.MinLOD, d.MaxLOD);
    if before != after {
        d.Filter = D3D12_FILTER(after.0 as i32);
        d.MaxAnisotropy = after.1;
        DYNAMIC.fetch_add(1, Relaxed);
    }
    d
}

pub(crate) fn adjusted_static() {
    STATIC.fetch_add(1, Relaxed);
}

pub(crate) fn report() {
    let af = level();
    if af != 0 {
        tracing::info!("LARP_ANISO={af} cumulative changed sampler descriptors dynamic={} static={}",
            DYNAMIC.load(Relaxed), STATIC.load(Relaxed));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aniso_dynamic_preserves_bias_and_lod() {
        let mut words = [0; 27];
        words[1] = 1;
        words[2] = 1;
        words[3] = 2;
        words[10] = 12f32.to_bits();
        words[11] = (-1.25f32).to_bits();
        let source = crate::mip_bias::adjust_console(&words);
        let d = dynamic(source);
        assert_eq!(d.MipLODBias, source.MipLODBias);
        assert_eq!((d.MinLOD, d.MaxLOD), (source.MinLOD, source.MaxLOD));
        assert_eq!(d.Filter.0, if level() == 0 { 0x15 } else { 0x55 });
        assert_eq!(d.MaxAnisotropy, level().max(1));
        words[16] = 4;
        let comparison = crate::mip_bias::adjust_console(&words);
        assert_eq!(dynamic(comparison).Filter, comparison.Filter);
    }

    #[test]
    fn aniso_modes_preserve_special_filters_and_locked_lods() {
        for (s, n) in [("", 0), ("0", 0), ("4", 4), ("8", 8), (" 16 ", 16), ("32", 0)] {
            assert_eq!(parse(s), n);
            for f in 0..=0x1ff {
                let expected = if n > 0 && matches!(f, 0x15 | 0x55) { (0x55, n) } else { (f, 2) };
                assert_eq!(policy(n, f, 2, 0.0, 12.0), expected);
                assert_eq!(policy(n, f, 2, 1.0, 1.0), (f, 2));
            }
        }
    }
}
