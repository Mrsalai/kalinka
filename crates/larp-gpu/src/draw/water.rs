//! Full-resolution water resolve, adapted from Nerr/larp-nerr f73e22b
//! via aqu1nex (VODKA #533). See the paired tile and coordinate rules in
//! larp-shader's by_hash/code.rs. The title uses the half-size dispatch
//! record even when only the full-size record has been populated.

use super::*;

const RESOLVE: &str = "9a33a94e28209a2f";
const RECORD_DISTANCE: u64 = 64;

type Extent = (u64, u32);

pub(super) struct FullRecord {
    pub address: u64,
    pub needs_split: bool,
    pub fits_split: bool,
}

// The +0 record counts four 8x8 groups per active 16x16 tile. We know
// the grid, not the GPU's active count. Only route a redirected record
// through the split pass when the grid can exceed the host X limit.
fn needs_split((width, height): Extent) -> bool {
    tiles(width, height) > u64::from(crate::indirect::PART / 4)
}

fn tiles(width: u64, height: u32) -> u64 {
    width.div_ceil(16).saturating_mul(u64::from(height.div_ceil(16)))
}

// The split pass holds at most SPLIT parts of PART groups each, and the
// clamp shader drops every group past the last part. A grid whose four
// groups per tile do not fit there must be executed as the title made it,
// or its bottom rows never resolve.
fn fits_split((width, height): Extent) -> bool {
    tiles(width, height).saturating_mul(4) <= u64::from(crate::indirect::SPLIT) * u64::from(crate::indirect::PART)
}

// A water grid too large for the split pass's six parts is executed as
// the title made it: the clamp shader would drop every group past part
// six. A grid that fits keeps the split pass, as on main.
pub(super) fn exempt_from_split(r: &FullRecord) -> bool {
    !(r.needs_split && r.fits_split)
}

// Settings and internal resolution can change during play. Report each
// observed layout once, with a hard limit for dynamic resolution. Repeated
// dispatches read only the initialised entries, even on recording workers.
type Layout = (Extent, Extent, bool);

fn first_layout(seen: &[std::sync::OnceLock<Layout>], layout: Layout) -> bool {
    for slot in seen {
        let mut first = false;
        let saved = slot.get_or_init(|| {
            first = true;
            layout
        });
        if *saved == layout {
            return first;
        }
    }
    false
}

fn full_record(
    records: &crate::indirect::Records,
    (start, bytes): (u64, u64),
    traced: Extent,
    written: Extent,
) -> Option<u64> {
    if traced != written || traced.0 == 0 || traced.1 == 0 || records.bytes < 12 {
        return None;
    }
    let offset = records.address.checked_sub(start)?;
    if offset % 4 != 0 || offset.checked_add(records.bytes)? > bytes {
        return None;
    }
    // A shadow may contain adjacent title buffers. Never redirect into
    // the preceding one, even if both addresses share the same copy.
    let at = records.address.checked_sub(RECORD_DISTANCE)?;
    (at >= start && at >= records.buffer_start).then_some(at)
}

// Heap::index accepts any byte in a slot. The descriptor reader needs a
// complete slot, even for the optional diagnostics at the end of the table.
fn view_handle(heap: &crate::descriptor::Heap, table: u64, offset_dwords: u32) -> Option<u64> {
    let handle = table.checked_add(u64::from(offset_dwords) * 4)?;
    (heap.handle(heap.index(handle)?)? == handle).then_some(handle)
}

impl State {
    pub(super) fn water_arguments(
        &self,
        pipeline: &HostPipeline,
        records: &crate::indirect::Records,
        span: (u64, u64),
    ) -> Option<FullRecord> {
        let stage = pipeline.stages.first()?;
        if !stage.shader.hash.eq_ignore_ascii_case(RESOLVE) {
            return None;
        }
        let &Root::Table(table) = self.roots_ref(true).get(1)? else {
            return None;
        };
        let heap = self.heap_of(table)?;
        if heap.samplers() {
            return None;
        }
        let extent = |offset: u32, kind| -> Option<Extent> {
            if !stage.translated().used.iter().any(|u| {
                u.root == RootType::Table
                    && u.slot == 1
                    && u.kind == kind
                    && u.table_offset_dwords == offset
            }) {
                return None;
            }
            let handle = view_handle(heap, table, offset)?;
            let view = crate::descriptor::view(handle)?;
            let view = crate::descriptor::host::placed_texture(&view).unwrap_or(view);
            // SRV MostDetailedMip and UAV MipSlice are at different offsets.
            let (resource, mip) = match (kind, view) {
                (ResourceType::Srv, View::Shader(r, None))
                | (ResourceType::Uav, View::Unordered(r, _, None)) => (r, 0),
                (ResourceType::Srv, View::Shader(r, Some(d)))
                    if d[1] == D3D12_SRV_DIMENSION_TEXTURE2D.0 as u32 =>
                {
                    (r, d[4])
                }
                (ResourceType::Uav, View::Unordered(r, _, Some(d)))
                    if d[1] == D3D12_UAV_DIMENSION_TEXTURE2D.0 as u32 =>
                {
                    (r, d[2])
                }
                _ => return None,
            };
            let copy = crate::resource::host_copy(resource as This)?;
            // SAFETY: the shared host copy retains the texture for this call.
            let desc = unsafe { copy.texture.GetDesc() };
            if desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D
                || mip >= u32::from(desc.MipLevels)
            {
                return None;
            }
            Some((
                desc.Width.checked_shr(mip)?.max(1),
                desc.Height.checked_shr(mip)?.max(1),
            ))
        };
        let traced = extent(104, ResourceType::Srv)?;
        let written = extent(128, ResourceType::Uav)?;
        let record = full_record(records, span, traced, written);
        static SEEN: [std::sync::OnceLock<Layout>; 16] = [const { std::sync::OnceLock::new() }; 16];
        if first_layout(&SEEN, (traced, written, record.is_some())) {
            // Only inspect the ray IDs for diagnostics. Missing metadata
            // must not disable the full-resolution dispatch correction.
            let ray_ids = extent(48, ResourceType::Srv);
            // The packed output branch uses a second UAV. Record its extent
            // without assuming which branch the per-dispatch constants select.
            let packed_output = extent(144, ResourceType::Uav);
            tracing::info!(
                ?traced,
                ?written,
                full_record = record.is_some(),
                split_grid = record.is_some() && needs_split(written),
                ?ray_ids,
                ?packed_output,
                "water reflections: temporal resolve"
            );
        }
        record.map(|address| FullRecord {
            address,
            needs_split: needs_split(written),
            fits_split: fits_split(written),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_resolve_preserves_tile_quarters_across_the_group_limit() {
        let part = crate::indirect::PART;
        assert!(!needs_split((127 * 16, 129 * 16))); // 16,383 tiles
        assert!(needs_split((2048, 2048))); // 16,384 tiles
        assert!(!needs_split((1920, 1080)));
        assert!(needs_split((3840, 2160)));
        for tiles in [16_383, 16_384, 240 * 135, 240 * 136] {
            let groups = tiles * 4;
            assert!(groups <= crate::indirect::SPLIT * part);
            let mut seen = vec![0u8; tiles as usize];
            for base in (0..groups).step_by(part as usize) {
                for local in 0..part.min(groups - base) {
                    // The translated group base is added before the shift
                    // and mask. Part two can begin on the fourth quarter.
                    let group = local + base;
                    let mask = &mut seen[(group >> 2) as usize];
                    let quarter = 1 << (group & 3);
                    assert_eq!(*mask & quarter, 0);
                    *mask |= quarter;
                }
            }
            assert!(seen.iter().all(|&mask| mask == 0xf));
        }
    }

    #[test]
    fn a_grid_past_the_split_capacity_is_not_routed_to_parts() {
        let part = u64::from(crate::indirect::PART);
        let split = u64::from(crate::indirect::SPLIT);
        // The split pass holds split * part groups, four per 16x16 tile.
        let max_tiles = split * part / 4;
        assert_eq!(max_tiles, 98_302);
        let grid = |n: u64| (n * 16, 16);
        assert!(needs_split(grid(max_tiles)));
        assert!(fits_split(grid(max_tiles)));
        assert!(!fits_split(grid(max_tiles + 1)));
        // Native 7680x4320: 129,600 tiles, 518,400 groups.
        assert!(needs_split((7680, 4320)));
        assert!(!fits_split((7680, 4320)));
        // Such a record is executed as made, never in parts.
        for tiles in [max_tiles + 1, 129_600] {
            let extent = grid(tiles);
            assert!(needs_split(extent) && !fits_split(extent));
        }
        // A grid that fits keeps the parts path.
        assert!(needs_split((3840, 2160)) && fits_split((3840, 2160)));
    }

    #[test]
    fn only_grids_that_fit_the_split_pass_keep_the_parts_path() {
        let record = |needs_split, fits_split| FullRecord {
            address: 0,
            needs_split,
            fits_split,
        };
        // The filter in draw.rs exempts a grid only when it needs the
        // split pass but does not fit it.
        assert!(exempt_from_split(&record(true, false)));
        // A grid that fits keeps the split pass, as on main (!needs_split
        // was false for it there too).
        assert!(!exempt_from_split(&record(true, true)));
        // A small grid never needed the split pass and stays as made.
        assert!(exempt_from_split(&record(false, true)));
        assert!(exempt_from_split(&record(false, false)));
    }

    #[test]
    fn water_views_require_complete_slots_in_the_bound_heap() {
        let heap = crate::descriptor::test_view_heap();
        let table = heap.end() - 32 - 144 * 4;
        for offset in [48, 104, 128, 144] {
            assert_eq!(
                view_handle(&heap, table, offset),
                Some(table + u64::from(offset) * 4)
            );
        }
        // The old range check accepted a read starting four bytes from the end.
        assert!(heap.index(heap.end() - 4).is_some());
        assert_eq!(view_handle(&heap, table + 28, 144), None);
        assert_eq!(view_handle(&heap, table + 32, 144), None);
        assert_eq!(view_handle(&heap, u64::MAX - 3, 104), None);
    }

    #[test]
    fn water_reports_distinct_layouts_and_record_changes_with_a_limit() {
        let seen = [const { std::sync::OnceLock::new() }; 3];
        let full = (1280, 720);
        let half = (640, 360);
        assert!(first_layout(&seen, (half, full, false)));
        assert!(!first_layout(&seen, (half, full, false)));
        assert!(first_layout(&seen, (full, full, false)));
        assert!(first_layout(&seen, (full, full, true)));
        assert!(!first_layout(&seen, (half, full, false)));
        assert!(!first_layout(&seen, ((960, 540), (1920, 1080), false)));
    }

    #[test]
    fn water_record_requires_equal_nonzero_extents_and_both_records_in_one_buffer() {
        let full = (1920, 1080);
        let args = |address, bytes, buffer_start| crate::indirect::Records {
            address,
            bytes,
            buffer_start,
            counter: None,
        };
        let record = |offset: u64, traced| {
            full_record(&args(4096 + offset, 12, 4096), (4096, 96), traced, full)
        };
        assert_eq!(record(64, full), Some(4096));
        assert_eq!(record(84, full), Some(4116));
        for offset in [0, 60, 65, 88] {
            assert_eq!(record(offset, full), None);
        }
        for traced in [(960, 540), (960, 1080), (1920, 540)] {
            assert_eq!(record(64, traced), None);
        }
        // Both records are covered by the shadow but only the second
        // belongs to the resource passed to ExecuteIndirect.
        assert_eq!(full_record(&args(4160, 12, 4160), (4096, 96), full, full), None);
        assert_eq!(full_record(&args(64, 12, 0), (0, 96), (0, 0), (0, 0)), None);
        assert_eq!(full_record(&args(32, 12, 0), (0, 96), full, full), None);
        assert_eq!(full_record(&args(64, 8, 0), (0, 96), full, full), None);
        assert_eq!(
            full_record(&args(u64::MAX - 3, 12, 0), (0, u64::MAX), full, full),
            None
        );
    }
}
