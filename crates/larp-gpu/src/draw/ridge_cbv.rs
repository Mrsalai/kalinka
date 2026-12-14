//! Compact CBV contents are built on the recording thread. The only access
//! to mapped memory here is the final sequential write.
use super::{Arg, HostList, HostPipeline, State, ridge_words};
use crate::descriptor::{Heap, View, host::HostHeap};
use crate::pipeline::host::{CbvPlan, CompactPlan};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

#[derive(Default)]
enum Block {
    #[default]
    Empty,
    Small([u32; 64]),
    Large([u32; 128]),
}

// A proof refers to the same live GPU bytes as tiny[14]. No material data
// is copied or read on the recording thread. The feed lives for the process.
pub(super) struct Predicate {
    pub(super) buffer: &'static windows::Win32::Graphics::Direct3D12::ID3D12Resource,
    pub(super) at: u64,
}

fn predicate_offset(tag: u32, units: u32, at: u64, size: u32, len: u64) -> Option<u64> {
    let bit = larp_shader::emit::CONSTANTS_IN_HEAP;
    if size < 128 || units & bit != 0 || tag != (bit | units)
        || at != u64::from(units) * 16 || at.checked_add(u64::from(size))? > len {
        return None;
    }
    // A zero 64-bit predicate implies a zero high dword (+124).
    // A nonzero low dword (+120) conservatively runs the general shader.
    Some(at + 120)
}

#[test]
fn material_predicate_requires_exact_source_and_full_word() {
    let tag = larp_shader::emit::CONSTANTS_IN_HEAP | 9;
    assert_eq!(predicate_offset(tag, 9, 144, 128, 272), Some(264));
    for (word, units, at, size, len) in [
        (9, 9, 144, 128, 272), (tag, 8, 144, 128, 272),
        (tag, 9, 145, 128, 273), (tag, 9, 144, 127, 272),
        (tag, 9, 144, 128, 271), (tag, tag, 144, 128, 272),
    ] {
        assert_eq!(predicate_offset(word, units, at, size, len), None);
    }
}

#[derive(Default)]
pub(super) struct Payload {
    buf: Block,
    shared: Option<u32>,
    used: usize,
    total: usize,
    promoted: bool,
}

// Count attempts by result. An accepted descriptor is not an executed draw:
// a later failure can still force the ordinary non-compact pipeline.
#[repr(usize)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Outcome {
    Accepted,
    Plain,
    BadPlan,
    NotConstant,
    Mismatch,
    Bounds,
    Hazard,
    NoSlot,
}
static OUTCOMES: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
static RESIDUALS: [AtomicU64; 16] = [const { AtomicU64::new(0) }; 16];
static ALT_BINDS: AtomicU64 = AtomicU64::new(0);

/// Original shader reads the feed SRV at (word << 4) + byte_offset.
/// Align the CBV down to 256 and preserve the low four register bits in
/// the private descriptor word. Reject every window that could change OOB
/// behavior, including the tail of the fixed heap SRV.
fn window(word: u32, end: u32, size: u32, len: u64) -> Result<u64, Outcome> {
    let len = len.min(larp_shader::emit::CONSTANTS_REACH);
    let offset = u64::from(word << 4);
    let aligned = offset & !255;
    if word & larp_shader::emit::CONSTANTS_IN_HEAP == 0 {
        return Err(Outcome::Plain);
    }
    if end == 0 || !end.is_multiple_of(16) || end > size
        || u64::from(end) + (offset - aligned) > 4096
        || aligned + 4096 > len || offset + u64::from(size) > len
    {
        return Err(Outcome::Bounds);
    }
    Ok(aligned)
}

fn replace_word(word: &mut u32, make: impl FnOnce(u32) -> Result<u32, Outcome>) -> Result<(), Outcome> {
    let index = make(*word)?;
    if index >= 1_000_000 {
        return Err(Outcome::NoSlot);
    }
    *word = index | ((*word & 15) << 28);
    Ok(())
}

/// Re-read only the title's CPU descriptor under the same persistent-table
/// guard as stand(). No mapped upload or GPU data is read. A changed record
/// must still describe the very same address and cover the verified reads.
fn constant(
    state: &State,
    compute: bool,
    plan: &CompactPlan,
    alt: CbvPlan,
    heap: &Heap,
) -> Option<(u64, u32)> {
    let i = alt.word.checked_sub(plan.offset)?;
    let &(row, k, b'r') = plan.words.get(i)? else { return None };
    let slot = usize::from(*plan.slots.get(usize::from(row))?);
    let &super::Root::Table(table) = state.roots_ref(compute).get(slot)? else { return None };
    let first = heap.index(table)?;
    if heap.handle(first)? != table {
        return None;
    }
    let described = state.table_slots[usize::from(compute)].get(slot)?;
    if described.table != table || k >= super::entries_in(heap, table) {
        return None;
    }
    let _guard = match described.described {
        super::Described::Persistent(i) => crate::list::table_reading(i),
        super::Described::Transient(_) => None,
        super::Described::None => return None,
    };
    let handle = heap.handle(first.checked_add(k)?)?;
    if handle != table.checked_add(u64::from(k) * 32)? {
        return None;
    }
    let record = crate::descriptor::record_words(handle);
    let View::Constant(address, size) = super::decoded_view(crate::descriptor::record_from_words(record))?
        else { return None };
    Some((address, size))
}

impl Payload {
    pub(super) fn gather(
        &mut self,
        plan: &CompactPlan,
        packed: bool,
        read: impl FnMut(u8, usize) -> Option<u32>,
        pack: impl FnOnce(&mut [u32]),
    ) -> Option<usize> {
        // Two graphics stages may share a 256-byte record. Only large
        // standalone compute tables need the second 256 bytes.
        let end = plan.offset.checked_add(plan.dwords)?;
        match (plan.shared, plan.offset, self.shared) {
            (false, 0, None) if end <= 128 => {
                self.buf = if end <= 64 {
                    Block::Small([0; 64])
                } else {
                    Block::Large([0; 128])
                };
            }
            (true, 0, None) if end <= 64 => {
                self.shared = Some(plan.param);
                self.buf = Block::Small([0; 64]);
            }
            (true, at, Some(p))
                if p == plan.param && at >= self.used && at % 4 == 0 && end <= 64 => {}
            _ => return None,
        }
        let data: &mut [u32] = match &mut self.buf {
            Block::Small(b) => b,
            Block::Large(b) => b,
            Block::Empty => return None,
        };
        let n = ridge_words::gather(
            data.get_mut(plan.offset..end)?,
            &plan.words,
            packed,
            read,
            pack,
        )?;
        if n == 0 || n != plan.dwords {
            return None;
        }
        self.used = plan.offset + n;
        self.total += n;
        Some(n)
    }
    pub(super) fn use_alt(&self) -> bool {
        self.promoted
    }

    pub(super) fn material(&self, state: &State, plan: &CompactPlan, heap: &Heap, host: &HostHeap)
        -> Option<Predicate>
    {
        let Block::Small(words) = &self.buf else { return None };
        if !self.promoted || self.used <= 14 || plan.offset != 0
            || !matches!(plan.words.get(14), Some((_, 0, b'r'))) {
            return None;
        }
        let view = CbvPlan { word: 14, end: 128 };
        let (address, size) = constant(state, false, plan, view, heap)?;
        address.checked_add(u64::from(size))?;
        let fed = crate::heapfeed::copy_holding(address, u64::from(size))?;
        let units = host.heap_view(address, size)?;
        let at = predicate_offset(words[14], units, fed.offset_in(address)?, size, fed.span().1)?;
        let from = usize::try_from(address.checked_add(120)?).ok()?;
        if !crate::heapfeed::fed_cbv_readable(from, from.checked_add(8)?) {
            return None;
        }
        Some(Predicate { buffer: &fed.buffer, at })
    }

    /// Called after gather and before send, even for the first half of a
    /// shared record. The original word survives every refusal. The normal
    /// bind has already retained the feed and registered its dependencies.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn promote(
        &mut self,
        state: &mut State,
        compute: bool,
        plan: &CompactPlan,
        alt: CbvPlan,
        heap: &Heap,
        host: &HostHeap,
        key: usize,
    ) {
        let measuring = crate::ridge::measuring();
        let data: &mut [u32] = match &mut self.buf {
            Block::Small(b) => b,
            Block::Large(b) => b,
            Block::Empty => return,
        };
        let result = data.get_mut(alt.word)
            .filter(|_| !self.promoted && alt.word >= plan.offset && alt.word < self.used)
            .ok_or(Outcome::BadPlan)
            .and_then(|word| replace_word(word, |old| {
                if old & larp_shader::emit::CONSTANTS_IN_HEAP == 0 {
                    return Err(Outcome::Plain);
                }
                if measuring {
                    RESIDUALS[(old & 15) as usize].fetch_add(1, Relaxed);
                }
                let (address, size) = constant(state, compute, plan, alt, heap)
                    .ok_or(Outcome::NotConstant)?;
                let fed = crate::heapfeed::copy_holding(address, u64::from(size))
                    .ok_or(Outcome::Mismatch)?;
                let (start, len) = fed.span();
                let base = window(old, alt.end, size, len)?;
                // Check the whole tag, not just its low bits. The tag is
                // also used for byte SRVs, hence the record check above.
                let units = host.heap_view(address, size).ok_or(Outcome::Mismatch)?;
                if old != (larp_shader::emit::CONSTANTS_IN_HEAP | units) {
                    return Err(Outcome::Mismatch);
                }
                let at = start.checked_add(base).ok_or(Outcome::Bounds)?;
                let gpu = fed.gpu(at);
                if gpu == 0 || !gpu.is_multiple_of(256) {
                    return Err(Outcome::Bounds);
                }
                let from = usize::try_from(at).map_err(|_| Outcome::Bounds)?;
                let to = from.checked_add(4096).ok_or(Outcome::Bounds)?;
                if !crate::heapfeed::fed_cbv_readable(from, to) {
                    return Err(Outcome::Hazard);
                }
                let index = state.single(key, host).ok_or(Outcome::NoSlot)?;
                if index >= 1_000_000 {
                    return Err(Outcome::NoSlot);
                }
                host.fed_cbv_at(index, &fed.buffer, gpu).ok_or(Outcome::NoSlot)?;
                Ok(index)
            }));
        self.promoted |= result.is_ok();
        if measuring {
            let category = result.err().unwrap_or(Outcome::Accepted);
            OUTCOMES[category as usize].fetch_add(1, Relaxed);
        }
    }

    pub(super) fn send(
        &mut self,
        state: &mut State,
        list: &HostList,
        compute: bool,
        plan: &CompactPlan,
    ) -> Option<()> {
        if plan.shared && plan.offset == 0 {
            return Some(());
        }
        let data: &[u32] = match &self.buf {
            Block::Small(b) => b,
            Block::Large(b) if compute => b,
            _ => return None,
        };
        // Compare only after gathering the current view shifts and
        // substitutions. Scratch is immutable until the list is reset.
        // Do not allocate overflow storage or read mapped memory.
        let record = &data[..self.used.next_multiple_of(4)];
        let small = record.len() <= super::HAD_INLINE_WORDS;
        if small && state.sent.at(compute, plan.param).matches_compact(record) {
            if crate::ridge::measuring() {
                REUSED.fetch_add(1, Relaxed);
            }
            self.buf = Block::Empty;
            self.shared = None;
            return Some(());
        }
        let (gpu, to) = list.scratch((data.len() * 4) as u64)?;
        if gpu == 0 || gpu % 256 != 0 || to.is_null() {
            return None;
        }
        // SAFETY: fresh aligned list allocation retained across
        // execution, disjoint from this stack array. Only full 16B CBV
        // registers used by the verified shader are transferred.
        unsafe {
            std::ptr::copy_nonoverlapping(
                data.as_ptr().cast::<u8>(),
                to,
                self.used.next_multiple_of(4) * 4,
            );
            let kind = if small { Arg::Compact } else { Arg::Cbv };
            state.sent.set(list, compute, plan.param, kind, gpu);
        }
        if small {
            state.sent.at(compute, plan.param).set_words(record);
        }
        self.buf = Block::Empty;
        self.shared = None;
        Some(())
    }
    pub(super) fn complete(&self) -> bool {
        self.shared.is_none()
    }
    pub(super) fn success(&self, p: &HostPipeline) {
        if !crate::ridge::measuring() {
            return;
        }
        if self.promoted {
            ALT_BINDS.fetch_add(1, Relaxed);
        }
        HITS[category(p)].fetch_add(1, Relaxed);
        WORDS.fetch_add(self.total as u64, Relaxed);
    }
}
// Encode one mesh hash and four independent stage flags per PSO. One
// increment even when both graphics stages use compact CBV.
fn category(p: &HostPipeline) -> usize {
    let mut k = 0;
    for s in &p.stages {
        if let Some(c) = &s.compact {
            k |= match s.shader.stage {
                "mesh" => {
                    1 | (match s.shader.hash.as_str() {
                        "0a2ea81ca59d6510" => 1,
                        "df4b2c7798c14c90" => 2,
                        "674e860f9713b8ce" => 3,
                        "fd08d25a8c755b78" => 4,
                        "dbbc6ccc56963935" => 5,
                        _ => 0,
                    } << 4)
                }
                "pixel" => 2,
                "compute" => 8,
                _ => 0,
            };
            if c.shared {
                k |= 4;
            }
        }
    }
    k
}
const N: usize = 16 * 8;
static HITS: [AtomicU64; N] = [const { AtomicU64::new(0) }; N];
static FALLBACK: [AtomicU64; N] = [const { AtomicU64::new(0) }; N];
static REUSED: AtomicU64 = AtomicU64::new(0);
static WORDS: AtomicU64 = AtomicU64::new(0);
#[cold]
pub(super) fn fallback(
    state: &mut State,
    list: &HostList,
    p: &HostPipeline,
    compute: bool,
) -> bool {
    if crate::ridge::measuring() {
        FALLBACK[category(p)].fetch_add(1, Relaxed);
    }
    // No draw has executed. bind() switches PSO and invalidates the root
    // arguments on signature change, and the original has no compact plans.
    p.compact_fallback
        .as_deref()
        .is_some_and(|orig| orig.compact_fallback.is_none() && state.bind(list, orig, compute))
}
pub(super) fn report(seq: u64) {
    let outcomes = OUTCOMES.each_ref().map(|n| n.swap(0, Relaxed));
    let residuals = RESIDUALS.each_ref().map(|n| n.swap(0, Relaxed));
    let alt = ALT_BINDS.swap(0, Relaxed);
    if alt != 0 || outcomes.iter().any(|&v| v != 0) {
        let [made, plain, plan, view, mismatch, bounds, hazard, slots] = outcomes;
        tracing::info!(
            "ridge_fed_cbv seq={seq} binds={alt} made={made} plain={plain} plan={plan} view={view} mismatch={mismatch} bounds={bounds} hazard={hazard} slots={slots} residuals={residuals:?}"
        );
    }
    let hits = HITS.each_ref().map(|n| n.swap(0, Relaxed));
    let ok = hits.iter().sum::<u64>();
    let words = WORDS.swap(0, Relaxed);
    let reused = REUSED.swap(0, Relaxed);
    let fallback = FALLBACK.each_ref().map(|n| n.swap(0, Relaxed));
    let fb = fallback.iter().sum::<u64>();
    if ok + fb == 0 {
        return;
    }
    let count = |a: &[u64; N], mask: usize| {
        a.iter()
            .enumerate()
            .filter(|(k, _)| k & mask != 0)
            .map(|(_, n)| *n)
            .sum::<u64>()
    };
    let mesh = |a: &[u64; N], tag: usize| a[tag * 16..tag * 16 + 16].iter().sum::<u64>();
    tracing::info!(
        "ridge_compact seq={} binds={} fallback={} ms={} ps={} shared={} ms_0a2e={} fallback_0a2e={} words={} cs={} fallback_cs={} ms_df4b={} fallback_df4b={} ms_674e={} fallback_674e={} ms_fd08={} fallback_fd08={} ms_dbbc={} fallback_dbbc={} reused_cbv={reused}",
        seq,
        ok,
        fb,
        count(&hits, 1),
        count(&hits, 2),
        count(&hits, 4),
        mesh(&hits, 1),
        mesh(&fallback, 1),
        words,
        count(&hits, 8),
        count(&fallback, 8),
        mesh(&hits, 2),
        mesh(&fallback, 2),
        mesh(&hits, 3),
        mesh(&fallback, 3),
        mesh(&hits, 4),
        mesh(&fallback, 4),
        mesh(&hits, 5),
        mesh(&fallback, 5)
    );
}
#[cfg(test)]
mod tests {
    use super::*;
    fn plan(offset: usize, len: usize, shared: bool) -> CompactPlan {
        CompactPlan {
            param: 6,
            alt_cbv: None,
            words: (0..len).map(|i| (0, i as u32, b'r')).collect(),
            slots: vec![8],
            dwords: len,
            offset,
            shared,
        }
    }
    #[test]
    fn fed_cbv_window_preserves_all_16_residuals_and_256_registers() {
        let cap = larp_shader::emit::CONSTANTS_REACH;
        for base in [0, 256, 4096, cap - 4096] {
            for r in 0..16u32 {
                let old = 0x8000_0000 | (base as u32 >> 4) | r;
                let end = 4096 - r * 16;
                assert_eq!(window(old, end, end, cap), Ok(base));
                let mut packed = old;
                replace_word(&mut packed, |_| Ok(987_654)).unwrap();
                assert_eq!(packed & 0x000f_ffff, 987_654);
                assert_eq!(packed & 0x0ff0_0000, 0);
                assert_eq!(packed >> 28, r);
                for i in 0..end / 16 {
                    let before = u64::from((old << 4) + i * 16);
                    let after = base + u64::from(((packed >> 28) + i) * 16);
                    assert_eq!(before, after);
                }
            }
        }
    }

    #[test]
    fn fed_cbv_refuses_unrepresentable_windows_and_never_partially_rewrites() {
        let tag = 0x8000_0000;
        let cap = larp_shader::emit::CONSTANTS_REACH;
        assert_eq!(window(123, 16, 16, cap), Err(Outcome::Plain));
        for (old, end, size, len) in [
            (tag, 0, 16, cap),
            (tag, 17, 256, cap),
            (tag, 256, 240, cap),
            (tag + 1, 4096, 4096, cap),
            (tag, 16, 16, 4095),
            (tag, 16, 4097, 4096),
            (tag | ((cap as u32 - 3840) >> 4), 16, 16, cap + 4096),
        ] {
            assert_eq!(window(old, end, size, len), Err(Outcome::Bounds));
        }
        let mut data = [1, tag | 9, 3];
        let saved = data;
        for outcome in [Err(Outcome::Hazard), Err(Outcome::NotConstant), Ok(1_000_000)] {
            assert!(replace_word(&mut data[1], |_| outcome).is_err());
            assert_eq!(data, saved);
        }
        replace_word(&mut data[1], |_| Ok(765_432)).unwrap();
        assert_eq!(data, [1, (9 << 28) | 765_432, 3]);
    }

    #[test]
    fn fed_cbv_first_shared_stage_survives_second_gather() {
        let mut payload = Payload::default();
        let m = plan(0, 10, true);
        let p = plan(12, 20, true);
        let original = [0x8000_0005; 10];
        payload.gather(&m, false, |_, i| Some(original[i]), |_| {}).unwrap();
        let Block::Small(data) = &mut payload.buf else { panic!() };
        replace_word(&mut data[6], |_| Ok(617_000)).unwrap();
        payload.promoted = true;
        payload.gather(&p, false, |_, i| Some(i as u32), |_| {}).unwrap();
        assert!(payload.use_alt());
        let Block::Small(data) = payload.buf else { panic!() };
        assert_eq!(data[6], (5 << 28) | 617_000);
        assert_eq!(data[5], original[5]);
        assert_eq!(data[12..32], std::array::from_fn::<_, 20, _>(|i| i as u32));
        assert_eq!(original[6], 0x8000_0005);
    }

    #[test]
    fn disjoint_stages_retain_separate_live_contents() {
        for first in 1usize..=60 {
            let at = first.next_multiple_of(4);
            let mut payload = Payload::default();
            let m = plan(0, first, true);
            let p = plan(at, 64 - at, true);
            assert_eq!(
                payload.gather(&m, false, |_, i| Some(i as u32 + 10), |_| {}),
                Some(first)
            );
            assert_eq!(
                payload.gather(&p, false, |_, i| Some(i as u32 + 500), |_| {}),
                Some(64 - at)
            );
            let Block::Small(v) = payload.buf else {
                panic!()
            };
            assert_eq!(payload.used, 64);
            for (i, w) in v.iter().enumerate() {
                assert_eq!(
                    *w,
                    if i < first {
                        i as u32 + 10
                    } else if i < at {
                        0
                    } else {
                        (i - at) as u32 + 500
                    }
                );
            }
        }
    }
    #[test]
    fn reject_overlaps_and_truncated_reads() {
        let mut payload = Payload::default();
        let m = plan(0, 37, true);
        let mut p = plan(36, 20, true);
        let mut go = |c: &CompactPlan| payload.gather(c, false, |_, i| Some(i as u32), |_| {});
        assert_eq!(go(&p), None);
        assert_eq!(go(&m), Some(37));
        assert_eq!(go(&p), None);
        p.offset = 40;
        p.param = 7;
        assert_eq!(go(&p), None);
        p.param = 6;
        assert_eq!(
            payload.gather(&p, false, |_, i| (i < 19).then_some(i as u32), |_| {}),
            None
        );
    }
    #[test]
    fn standalone_compute_boundaries() {
        for n in [1, 63, 64, 65, 127, 128, 129] {
            let mut payload = Payload::default();
            let c = plan(0, n, false);
            assert_eq!(
                payload.gather(
                    &c,
                    true,
                    |_, i| Some(i as u32),
                    |a| for x in a {
                        *x ^= 7
                    }
                ),
                (n <= 128).then_some(n)
            );
            let data: &[u32] = match &payload.buf {
                Block::Small(a) => {
                    assert!(n <= 64);
                    a
                }
                Block::Large(a) => {
                    assert!(n > 64);
                    a
                }
                Block::Empty => {
                    assert_eq!(n, 129);
                    continue;
                }
            };
            assert!(
                data[..n]
                    .iter()
                    .enumerate()
                    .all(|(i, w)| *w == i as u32 ^ 7)
            );
        }
    }
}
