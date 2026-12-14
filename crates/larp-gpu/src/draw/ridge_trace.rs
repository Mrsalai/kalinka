//! Recording-thread CPU samples only. No fence, query or readback. A
//! sample belongs to the interval in which the operation began.
use super::{HostPipeline, State, This};
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::{
    Mutex,
    atomic::{AtomicU64, Ordering},
};
use std::time::Instant;

static SEED: AtomicU64 = AtomicU64::new(1);
static BUSY: AtomicU64 = AtomicU64::new(0);
thread_local! {
    static RNG: Cell<u64> = Cell::new(SEED.fetch_add(1, Ordering::Relaxed).wrapping_mul(0x9e3779b97f4a7c15));
}
#[inline]
pub(super) fn pick() -> bool {
    crate::ridge::measuring()
        && RNG
            .try_with(|s| {
                let v = s.get().wrapping_mul(6364136223846793005).wrapping_add(1);
                s.set(v);
                v >> 59 == 0
            })
            .unwrap_or(false)
}
#[derive(Default)]
pub(super) struct Tables {
    pub fast: usize,
    pub own_hits: usize,
    pub tables: usize,
    pub words: usize,
    pub private: usize,
    pub small: usize,
}
#[derive(Default, Clone, Copy)]
struct Stats {
    n: u64,
    ns: u64,
    peak: u64,
    fast: u64,
    own_hits: u64,
    tables: u64,
    words: u64,
    private: u64,
    small: u64,
    packed: u64,
    fail: u64,
    units: u64,
    counted: u64,
    split: u64,
    clamp: u64,
    rect: u64,
    exempt: u64,
}
impl Stats {
    fn add(&mut self, o: Self) {
        macro_rules! accum { ($($f:ident),*) => { $(self.$f=self.$f.saturating_add(o.$f);)* } }
        accum!(
            n, ns, fast, own_hits, tables, words, private, small, packed, fail, units, counted,
            split, clamp, rect, exempt
        );
        self.peak = self.peak.max(o.peak);
    }
}
#[derive(Default, Clone, Copy, Hash, Eq, PartialEq)]
struct Key {
    kind: &'static str,
    hash: u64,
    pixel: u64,
    vp: [u32; 2],
    fmt: i32,
    depth: i32,
    colors: usize,
}
#[derive(Default)]
struct Bucket {
    seq: u64,
    stats: HashMap<Key, Stats>,
    dropped: u64,
}
static DATA: [Mutex<Option<Bucket>>; 2] = [const { Mutex::new(None) }; 2];
fn id(h: &str) -> u64 {
    u64::from_str_radix(h, 16).unwrap_or_default()
}
fn save(seq: u64, key: Key, value: Stats) {
    let Ok(mut guard) = DATA[(seq & 1) as usize].try_lock() else {
        BUSY.fetch_add(1, Ordering::Relaxed);
        return;
    };
    let b = guard.get_or_insert_with(|| Bucket {
        seq,
        ..Default::default()
    });
    if b.seq > seq {
        BUSY.fetch_add(1, Ordering::Relaxed);
        return;
    }
    if b.seq != seq {
        b.stats.clear();
        b.seq = seq;
        b.dropped = 0;
    }
    if b.stats.len() >= 1024 && !b.stats.contains_key(&key) {
        b.dropped += 1;
        return;
    }
    b.stats.entry(key).or_default().add(value);
}
pub(super) fn table(seq: u64, start: Instant, hash: &str, t: Tables, packed: bool, fail: bool) {
    let ns = start.elapsed().as_nanos() as u64;
    save(
        seq,
        Key {
            kind: "tables",
            hash: id(hash),
            ..Default::default()
        },
        Stats {
            n: 1,
            ns,
            peak: ns,
            fast: t.fast as u64,
            own_hits: t.own_hits as u64,
            tables: t.tables as u64,
            words: t.words as u64,
            private: t.private as u64,
            small: t.small as u64,
            packed: packed as u64,
            fail: fail as u64,
            ..Default::default()
        },
    );
}
pub(super) fn direct(s: &State, kind: &'static str, x: u32, y: u32, z: u32) {
    if !pick() {
        return;
    }
    let seq = crate::ridge::seq();
    if let Some(p) = crate::pipeline::peek_host_pipeline(s.pipeline as This) {
        let units = u64::from(x)
            .saturating_mul(y as u64)
            .saturating_mul(z as u64);
        work(
            seq,
            s,
            &p,
            kind,
            Stats {
                n: 1,
                units,
                ..Default::default()
            },
        );
    }
}
#[allow(clippy::too_many_arguments)]
pub(super) fn indirect(
    seq: u64,
    s: &State,
    p: &HostPipeline,
    kind: u32,
    max: u32,
    counted: bool,
    split: bool,
    guard: bool,
    rect: bool,
    exempt: bool,
    ns: u64,
) {
    let name = match kind {
        0 => "ind_draw",
        1 => "ind_index",
        2 => "ind_cs",
        10 => "ind_mesh",
        _ => "ind_other",
    };
    work(
        seq,
        s,
        p,
        name,
        Stats {
            n: 1,
            ns,
            peak: ns,
            units: max as u64,
            counted: counted as u64,
            split: split as u64,
            clamp: guard as u64,
            rect: rect as u64,
            exempt: exempt as u64,
            ..Default::default()
        },
    );
}
fn work(seq: u64, s: &State, p: &HostPipeline, kind: &'static str, stats: Stats) {
    let mut key = Key {
        kind,
        ..Default::default()
    };
    for stage in &p.stages {
        if stage.shader.stage == "pixel" {
            key.pixel = id(&stage.shader.hash)
        } else if key.hash == 0 {
            key.hash = id(&stage.shader.hash)
        }
    }
    if !p.compute {
        if let Some(v) = s.viewports.first() {
            key.vp = [v.Width as u32, v.Height as u32];
        }
        key.colors = s.target_views.len();
        key.fmt = s
            .target_views
            .first()
            .and_then(|r| r.desc())
            .map_or(0, |r| r.Format.0);
        key.depth = s
            .depth_view
            .as_ref()
            .and_then(|r| r.depth_desc())
            .map_or(0, |r| r.Format.0);
    }
    save(seq, key, stats);
}
pub(super) fn report(seq: u64) {
    let mut data = {
        let Ok(mut g) = DATA[(seq & 1) as usize].lock() else {
            return;
        };
        if !g.as_ref().is_some_and(|b| b.seq == seq) {
            return;
        }
        g.take().unwrap()
    };
    let busy = BUSY.swap(0, Ordering::Relaxed);
    let mut rows: Vec<_> = data.stats.drain().collect();
    let mut tables = Stats::default();
    let mut ind = Stats::default();
    let mut direct = Stats::default();
    for (k, v) in &rows {
        if k.kind == "tables" {
            tables.add(*v)
        } else if k.kind.starts_with("ind_") {
            ind.add(*v)
        } else {
            direct.add(*v)
        }
    }
    let t = tables;
    let i = ind;
    tracing::info!(
        "ridge_cpu seq={seq} rate=32 table_n={} table_ns={} peak_ns={} failed={} lists={} fast={} own_hits={} words={} private_words={} small={} packed={} direct_n={} indirect_n={} indirect_prep_ns={} max_records={} counted={} split={} guarded={} rect={} exempt={} busy={busy} overflow={}",
        t.n,
        t.ns,
        t.peak,
        t.fail,
        t.tables,
        t.fast,
        t.own_hits,
        t.words,
        t.private,
        t.small,
        t.packed,
        direct.n,
        i.n,
        i.ns,
        i.units,
        i.counted,
        i.split,
        i.clamp,
        i.rect,
        i.exempt,
        data.dropped
    );
    rows.sort_unstable_by_key(|(_, s)| std::cmp::Reverse(s.ns));
    for (k, v) in rows.iter().filter(|(k, _)| k.kind == "tables").take(6) {
        tracing::info!(
            "ridge_table seq={seq} hash={:016x} n={} ns={} peak_ns={} lists={} fast={} own_hits={} words={} private_words={} small={} packed={} failed={}",
            k.hash,
            v.n,
            v.ns,
            v.peak,
            v.tables,
            v.fast,
            v.own_hits,
            v.words,
            v.private,
            v.small,
            v.packed,
            v.fail
        );
    }
    rows.sort_unstable_by_key(|(_, s)| std::cmp::Reverse(s.n));
    for ind in [true, false] {
        for (k, v) in rows
            .iter()
            .filter(|(k, _)| k.kind != "tables" && k.kind.starts_with("ind_") == ind)
            .take(6)
        {
            tracing::info!(
                "ridge_work seq={seq} op={} hash={:016x} ps={:016x} n={} units={} ns={} split={} guarded={} rect={} counted={} vp={}x{} colors={} fmt={} depth={}",
                k.kind,
                k.hash,
                k.pixel,
                v.n,
                v.units,
                v.ns,
                v.split,
                v.clamp,
                v.rect,
                v.counted,
                k.vp[0],
                k.vp[1],
                k.colors,
                k.fmt,
                k.depth
            );
        }
    }
}
