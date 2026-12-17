//! Opt-in GPU packing for the disjoint, zero-gap tail of a heap drain.
//! Normal scatter uses the original 16-byte layout and its own upload sources.

use super::{CopyUp, HEAP_SCATTER, HeapScatter, ScatterEntry, ScatterGroup, host, transition};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Once, OnceLock};
use windows::Win32::Graphics::Direct3D12::*;

pub(super) const PACK_BYTES: u64 = 4 << 20;
pub(super) const MAX_TABLE: u64 = 1 << 20;
pub(super) const MAX_SLOTS: usize = 8;
pub(super) const STRIDE: u64 = size_of::<Entry>() as u64;
const _: () = assert!(STRIDE == 8 && PACK_BYTES == (1 << 20) * 4);

fn requested(value: Option<&str>, full: bool) -> bool {
    !full
        && value.is_some_and(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "1" | "on" | "yes" | "true"
            )
        })
}

pub(super) fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        !cfg!(feature = "diagnostics")
            && requested(
                std::env::var("LARP_SMALL_SCATTER").ok().as_deref(),
                super::heap_scatter_on(),
            )
    })
}

// A real allocation failure must not trigger another allocation and
// thousands of zero-gap copy commands on every later drain. Merely running
// out of idle slots is temporary and does not disable future attempts.
static FAILED: AtomicBool = AtomicBool::new(false);

pub(super) fn allocation_failed() {
    if !FAILED.swap(true, Ordering::Relaxed) {
        tracing::warn!(
            "small heap scatter disabled for this process after a buffer allocation failure"
        );
    }
}

// Do not block a submission on shader compilation. The original gap policy
// remains active until the shader is available, even if initialization fails.
pub(super) fn ready() -> bool {
    if !enabled() || FAILED.load(Ordering::Relaxed) {
        return false;
    }
    static START: Once = Once::new();
    if HEAP_SCATTER.get().is_none() {
        START.call_once(|| {
            let _ = std::thread::Builder::new()
                .name("larp-small-scatter".into())
                .spawn(|| {
                    if let Some(device) = host() {
                        HEAP_SCATTER.get_or_init(|| HeapScatter::init(device));
                    }
                });
        });
    }
    HEAP_SCATTER.get().is_some_and(Option::is_some)
}

// The packed source occupies at most 4 MiB. A DWORD offset uses 20 bits,
// leaving 12 bits for 1..=4096 DWORDs. Destination offsets stay full width.
#[repr(C)]
#[derive(Clone, Copy)]
struct Entry {
    source_and_len: u32,
    dst_off: u32,
}

fn encode(src: u32, e: ScatterEntry) -> Entry {
    debug_assert!((src | e.dst_off) & 3 == 0 && (1..=4096).contains(&e.len_dw));
    debug_assert!(u64::from(src) + u64::from(e.len_dw) * 4 <= PACK_BYTES);
    Entry {
        source_and_len: (src >> 2) | ((e.len_dw - 1) << 20),
        dst_off: e.dst_off,
    }
}

struct Span {
    from: u64,
    to: u64,
    len: u64,
}

pub(super) struct Layout {
    spans: smallvec::SmallVec<[Span; 8]>,
    pub(super) table_bytes: u64,
}

// Each cut is filled in source order. Only bridge alignment padding, never
// an unrelated allocation. Finish all validation before recording commands.
pub(super) fn layout<'a>(
    groups: impl Iterator<Item = &'a [ScatterEntry]> + Clone,
) -> Option<Layout> {
    let count = groups
        .clone()
        .try_fold(0usize, |n, group| n.checked_add(group.len()))?;
    if count == 0 || count > (MAX_TABLE / STRIDE) as usize {
        return None;
    }
    let table_bytes = count as u64 * STRIDE;
    let mut next = table_bytes.next_multiple_of(16);
    let mut spans = smallvec::SmallVec::new();
    for group in groups {
        let start = u64::from(group.first()?.src_off);
        let mut end = start;
        for entry in group {
            let offset = u64::from(entry.src_off);
            if (entry.src_off | entry.dst_off) & 3 != 0
                || !(1..=4096).contains(&entry.len_dw)
                || offset < end
                || offset - end > 15
            {
                return None;
            }
            end = offset + u64::from(entry.len_dw) * 4;
            if end > u64::from(u32::MAX) {
                return None;
            }
        }
        let len = end - start;
        spans.push(Span {
            from: start,
            to: next,
            len,
        });
        next = (next + len).next_multiple_of(16);
        if next > PACK_BYTES {
            return None;
        }
    }
    Some(Layout { spans, table_bytes })
}

impl Layout {
    /// # Safety
    /// The groups must be the ones validated by layout(). The mapped table
    /// has room for table_bytes. All resources stay alive through retirement.
    pub(super) unsafe fn record(
        &self,
        list: &ID3D12GraphicsCommandList,
        groups: &[ScatterGroup],
        copies: &[CopyUp<&ID3D12Resource>],
        table: &ID3D12Resource,
        data: *mut u8,
        packed: &ID3D12Resource,
    ) -> u64 {
        // SAFETY: the CPU owns the mapped slot until this list is submitted.
        // Each validated source span fits next to the table in the idle slot.
        unsafe {
            list.ResourceBarrier(&[transition(
                packed,
                D3D12_RESOURCE_STATE_COMMON,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )]);
            list.CopyBufferRegion(packed, 0, table, 0, self.table_bytes);
            let mut index = 0;
            for (group, span) in groups.iter().zip(&self.spans) {
                let upload = copies[group.source_index].from;
                list.CopyBufferRegion(packed, span.to, upload, span.from, span.len);
                for &e in &group.entries {
                    let src = span.to + (u64::from(e.src_off) - span.from);
                    data.cast::<Entry>().add(index).write(encode(src as u32, e));
                    index += 1;
                }
            }
            debug_assert_eq!(index as u64 * STRIDE, self.table_bytes);
            list.ResourceBarrier(&[transition(
                packed,
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            )]);
            packed.GetGPUVirtualAddress()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(src_off: u32, len_dw: u32) -> ScatterEntry {
        ScatterEntry {
            src_off,
            dst_off: 0xffff_0000,
            len_dw,
            _pad: 0,
        }
    }

    #[test]
    fn small_scatter_requires_explicit_opt_in_and_respects_full_scatter() {
        assert!(!requested(None, false));
        for v in ["", "0", "false", "off", "auto", "2"] {
            assert!(!requested(Some(v), false));
        }
        for v in ["1", " yes ", "On", "TRUE"] {
            assert!(requested(Some(v), false));
            assert!(!requested(Some(v), true));
        }
    }

    #[test]
    fn shader_fields_preserve_dword_boundaries() {
        for len in [1, 2, 4095, 4096] {
            for src in [0, PACK_BYTES as u32 - len * 4] {
                let input = row(0, len);
                let e = encode(src, input);
                assert_eq!((e.source_and_len & 0x000f_ffff) << 2, src);
                assert_eq!((e.source_and_len >> 20) + 1, len);
                assert_eq!(e.dst_off, input.dst_off);
            }
        }
    }

    #[test]
    fn reject_sparse_overlapping_or_unrepresentable_sources() {
        for entries in [
            vec![],
            vec![row(2, 1)],
            vec![row(0, 0)],
            vec![row(0, 4097)],
            vec![row(0, 1), row(20, 1)],
            vec![row(16, 1), row(0, 1)],
            vec![row(0, 4), row(12, 1)],
            vec![row(u32::MAX - 3, 1)],
        ] {
            assert!(layout(std::iter::once(entries.as_slice())).is_none());
        }
        let first = [row(128, 1), row(144, 4096)];
        let second = [row(0, 2)];
        let p = layout([first.as_slice(), second.as_slice()].into_iter()).unwrap();
        assert_eq!(p.table_bytes, 24);
        assert_eq!(
            (p.spans[0].from, p.spans[0].to, p.spans[0].len),
            (128, 32, 16400)
        );
        assert_eq!(p.spans[1].to, 16432);
    }

    #[test]
    fn table_and_payload_share_a_bounded_slot() {
        let mut entries: Vec<_> = (0..256).map(|i| row(i * 16384, 4096)).collect();
        assert!(layout(std::iter::once(entries.as_slice())).is_none());
        entries[255].len_dw -= 512;
        assert!(layout(std::iter::once(entries.as_slice())).is_some());
        entries[255].len_dw += 1;
        assert!(layout(std::iter::once(entries.as_slice())).is_none());
        let oversized = vec![row(0, 1); (MAX_TABLE / STRIDE) as usize + 1];
        assert!(layout(std::iter::once(oversized.as_slice())).is_none());
    }
}
