//! Compact CBV contents are built on the recording thread. The only access
//! to mapped memory here is the final sequential write.
use super::{Arg, HostList, HostPipeline, State, ridge_words};
use crate::pipeline::host::CompactPlan;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

#[derive(Default)]
pub(super) struct Payload {
    buf: Option<[u32; 64]>,
    shared: Option<u32>,
    used: usize,
    total: usize,
}
impl Payload {
    pub(super) fn gather(
        &mut self,
        plan: &CompactPlan,
        packed: bool,
        read: impl FnMut(u8, usize) -> Option<u32>,
        pack: impl FnOnce(&mut [u32]),
    ) -> Option<usize> {
        let end = match (plan.shared, plan.offset, self.shared) {
            (false, 0, None) => 64,
            (true, 0, None) => {
                self.shared = Some(plan.param);
                32
            }
            (true, 32, Some(p)) if p == plan.param => 64,
            _ => return None,
        };
        let data = self.buf.get_or_insert_with(|| [0; 64]);
        let n = ridge_words::gather(&mut data[plan.offset..end], &plan.words, packed, read, pack)?;
        if n == 0 {
            return None;
        }
        self.used = plan.offset + n;
        self.total += n;
        Some(n)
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
        let data = self.buf.as_ref()?;
        let (gpu, to) = list.scratch(256)?;
        if gpu == 0 || gpu % 256 != 0 || to.is_null() {
            return None;
        }
        // SAFETY: fresh aligned 256-byte list allocation retained across
        // execution, disjoint from this stack array. Only full 16B CBV
        // registers used by the verified shader are transferred.
        unsafe {
            std::ptr::copy_nonoverlapping(
                data.as_ptr().cast::<u8>(),
                to,
                self.used.next_multiple_of(4) * 4,
            );
            state.sent.set(list, compute, plan.param, Arg::Cbv, gpu);
        }
        self.buf = None;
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
    let hits = HITS.each_ref().map(|n| n.swap(0, Relaxed));
    let ok = hits.iter().sum::<u64>();
    let words = WORDS.swap(0, Relaxed);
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
        "ridge_compact seq={} binds={} fallback={} ms={} ps={} shared={} ms_0a2e={} fallback_0a2e={} words={} cs={} fallback_cs={} ms_df4b={} fallback_df4b={} ms_674e={} fallback_674e={} ms_fd08={} fallback_fd08={} ms_dbbc={} fallback_dbbc={}",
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
