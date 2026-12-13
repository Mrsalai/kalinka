//! CS_TemporalResolve2_Water. The tile builder writes the four-groups-per-tile
//! record at +0 and the half-resolution record at +64 only for a half-size
//! trace (see the spatial filter rules in larp-shader's by_hash/code.rs).
//! Use +0 only with the matching opt-in shader from VODKA #533 (aqu1nex).

use super::{HostPipeline, ResourceType, Root, RootType, State, View};
use windows::Win32::Graphics::Direct3D12::*;

const HALF_RECORD: u64 = 64;

/// Only consult the pipeline and bound views for a candidate water dispatch.
#[inline]
pub(super) fn select_record(
    single_dispatch: bool,
    stride: u32,
    (offset, size): (u64, u64),
    address: u64,
    full: impl FnOnce(u64, u64) -> Option<u64>,
) -> u64 {
    if single_dispatch && stride == 12 && offset == HALF_RECORD {
        full(address, size).unwrap_or(address)
    } else {
        address
    }
}

/// Called only for a single 12-byte dispatch at +64 in the title buffer.
pub(super) fn full_record(
    state: &State,
    pipeline: &HostPipeline,
    address: u64,
    title_size: u64,
    shadow: (u64, u64),
) -> Option<u64> {
    let stage = pipeline.stages.first()?;
    if !stage.shader.water_resolve() {
        return None;
    }
    let t = stage.translated();
    if t.replaced {
        return None;
    }
    let full = checked_record(address, title_size, shadow)?;
    let &Root::Table(table) = state.roots_ref(true).get(1)? else {
        return None;
    };
    let view = |offset, kind| {
        t.used.iter().find(|u| {
            u.root == RootType::Table
                && u.slot == 1
                && u.table_offset_dwords == offset
                && u.kind == kind
        })?;
        crate::descriptor::view(table.checked_add(u64::from(offset) * 4)?)
    };
    let traced = view(104, ResourceType::Srv)?;
    let written = view(128, ResourceType::Uav)?;
    let (width, height) = matching_views(&traced, &written, |resource| {
        let held = crate::resource::held_texture(resource)?;
        let copy = crate::resource::host_copy_made(held.get())?;
        // SAFETY: the Arc owns this texture throughout GetDesc.
        Some(unsafe { copy.texture.GetDesc() })
    })?;
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| {
        tracing::info!(
            width,
            height,
            "water reflections: using the full-resolution record (LARP_WATER_RESOLVE=1)"
        )
    });
    Some(full)
}

// A host copy can cover a larger heap, or start within the title buffer.
// Both 12-byte records must fit in both without crossing an allocation boundary.
fn checked_record(address: u64, title_size: u64, (base, size): (u64, u64)) -> Option<u64> {
    address.checked_add(12)?;
    let full = address.checked_sub(HALF_RECORD)?;
    let at = full.checked_sub(base)?;
    let end = HALF_RECORD + 12;
    (at.is_multiple_of(4) && title_size >= end && size.checked_sub(at)? >= end).then_some(full)
}

/// Compare the selected mip extents. HostTexture::shape() counts mips, slices
/// and planes, so two one-mip targets can have different resolutions.
fn matching_views(
    traced: &View,
    written: &View,
    describe: impl Fn(usize) -> Option<D3D12_RESOURCE_DESC>,
) -> Option<(u32, u32)> {
    let (View::Shader(src, srv), View::Unordered(dst, 0, uav)) = (traced, written) else {
        return None;
    };
    if src == dst || *src == 0 || *dst == 0 {
        return None;
    }
    let extent = |resource, mip: u32, count| {
        let d = describe(resource)?;
        let mips = u32::from(d.MipLevels);
        if d.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D
            || d.DepthOrArraySize != 1
            || d.SampleDesc.Count != 1
            || mip >= mips
            || count == 0
            || (count != u32::MAX && count > mips - mip)
        {
            return None;
        }
        let width = u32::try_from(d.Width).ok()?.checked_shr(mip)?;
        let height = d.Height.checked_shr(mip)?;
        // Reject null/placeholder textures, including a 1x1 fallback.
        (width >= 8 && height >= 8).then_some((width, height))
    };
    let (read, count) = match srv {
        None => (0, u32::MAX),
        Some(d) if d[1] == D3D12_SRV_DIMENSION_TEXTURE2D.0 as u32 && d[6] == 0 && d[7] == 0 => {
            (d[4], d[5])
        }
        _ => return None,
    };
    let write = match uav {
        None => 0,
        Some(d) if d[1] == D3D12_UAV_DIMENSION_TEXTURE2D.0 as u32 && d[3] == 0 => d[2],
        _ => return None,
    };
    let size = extent(*src, read, count)?;
    (size == extent(*dst, write, 1)?).then_some(size)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texture(width: u64, height: u32, mips: u16) -> D3D12_RESOURCE_DESC {
        let mut d = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: width,
            Height: height,
            MipLevels: mips,
            DepthOrArraySize: 1,
            ..Default::default()
        };
        d.SampleDesc.Count = 1;
        d
    }

    #[test]
    fn only_a_matching_single_dispatch_can_redirect_the_argument_record() {
        for (single, stride, offset) in [(false, 12, 64), (true, 16, 64), (true, 12, 0), (true, 12, 60)] {
            let at = 1024 + offset;
            assert_eq!(select_record(single, stride, (offset, 76), at, |_, _| unreachable!()), at);
        }
        let resolve = |size| {
            select_record(true, 12, (64, size), 1088, |addr, len| checked_record(addr, len, (1024, 76)))
        };
        assert_eq!(resolve(76), 1024);
        assert_eq!(resolve(75), 1088);
        assert_eq!(select_record(true, 12, (64, 76), 1088, |_, _| None), 1088);
    }

    #[test]
    fn both_argument_records_must_fit_the_title_buffer_and_host_copy() {
        assert_eq!(checked_record(1088, 76, (1024, 76)), Some(1024));
        assert_eq!(checked_record(1088, 76, (0, 2048)), Some(1024));
        assert_eq!(checked_record(1088, 75, (0, 2048)), None);
        assert_eq!(checked_record(1088, 76, (1024, 75)), None);
        assert_eq!(checked_record(1088, 76, (1088, 12)), None);
        assert_eq!(checked_record(1088, 76, (1023, 80)), None);
        assert_eq!(checked_record(60, 76, (0, 128)), None);
        assert_eq!(checked_record(u64::MAX - 3, 76, (u64::MAX - 67, 76)), None);
    }

    #[test]
    fn equal_mip_counts_do_not_imply_a_full_resolution_trace() {
        let src = View::Shader(1, None);
        let dst = View::Unordered(2, 0, None);
        let compare = |w, h| {
            matching_views(&src, &dst, |id| {
                Some(if id == 1 {
                    texture(w, h, 1)
                } else {
                    texture(1920, 1080, 1)
                })
            })
        };
        assert_eq!(compare(1920, 1080), Some((1920, 1080)));
        assert_eq!(compare(960, 540), None);
        assert_eq!(compare(1920, 540), None);
        assert_eq!(compare(960, 1080), None);
        assert_eq!(matching_views(&src, &dst, |_| None), None);
        assert_eq!(matching_views(&src, &dst, |_| Some(texture(1, 1, 1))), None);
        assert_eq!(
            matching_views(&dst, &src, |_| Some(texture(1920, 1080, 1))),
            None
        );
    }

    #[test]
    fn compare_the_views_at_the_mip_actually_bound() {
        let mut srv = [0; 10];
        srv[1] = D3D12_SRV_DIMENSION_TEXTURE2D.0 as u32;
        srv[4] = 1;
        srv[5] = u32::MAX;
        let mut uav = [0; 10];
        uav[1] = D3D12_UAV_DIMENSION_TEXTURE2D.0 as u32;
        let compare = |s, u| {
            matching_views(
                &View::Shader(1, Some(s)),
                &View::Unordered(2, 0, Some(u)),
                |_| Some(texture(3840, 2160, 2)),
            )
        };
        assert_eq!(compare(srv, uav), None);
        uav[2] = 1;
        assert_eq!(compare(srv, uav), Some((1920, 1080)));
        srv[5] = 2;
        assert_eq!(compare(srv, uav), None);
        srv[5] = 1;
        srv[1] = D3D12_SRV_DIMENSION_BUFFER.0 as u32;
        assert_eq!(compare(srv, uav), None);
    }
}
