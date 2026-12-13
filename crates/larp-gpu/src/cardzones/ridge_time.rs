//! Sparse Ridge GPU timings. Captured during recording, consumed only on
//! the existing post-fence callback. No calibration, CPU wait or new fence.
use super::{Mark, Sum};
use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use std::io::{self, Write};
use std::sync::{OnceLock, mpsc};

// Never open or flush files on the draw/present thread. Batches can span
// multiple recording windows. Each row is a delta and its cycle prefix.
// A disk stall drops batches instead of applying backpressure to the game.
type Fusion = Box<dyn FnOnce(&mut dyn Write) -> io::Result<()> + Send>;
enum Batch {
    Gpu(Blocks),
    Fusion(Fusion),
}
static WRITER: OnceLock<Option<mpsc::SyncSender<Batch>>> = OnceLock::new();
static LOST: AtomicU64 = AtomicU64::new(0);

fn start() -> Option<mpsc::SyncSender<Batch>> {
    let path = std::env::var_os("LARP_RIDGE_REPORT").filter(|p| !p.is_empty())?;
    let (tx, rx) = mpsc::sync_channel(24);
    std::thread::Builder::new()
        .name("ridge-csv".into())
        .spawn(move || {
            if let Err(e) = write_batches(std::path::Path::new(&path), rx) {
                tracing::warn!("ridge_csv failed: {e}");
            }
        })
        .ok()?;
    Some(tx)
}

pub(crate) fn reporting() -> bool {
    WRITER.get_or_init(start).is_some()
}

pub(crate) fn fusion(rows: impl FnOnce(&mut dyn Write) -> io::Result<()> + Send + 'static) {
    if let Some(tx) = WRITER.get_or_init(start) {
        if tx.try_send(Batch::Fusion(Box::new(rows))).is_err() {
            LOST.fetch_add(1, Relaxed);
        }
    }
}

fn write_batches(path: &std::path::Path, rx: mpsc::Receiver<Batch>) -> io::Result<()> {
    std::fs::create_dir_all(path)?;
    let open = |name| {
        std::fs::File::create(path.join(format!("ridge-{name}-{}.csv", std::process::id())))
            .map(io::BufWriter::new)
    };
    let mut gpu = open("gpu")?;
    let mut runs = open("fusion")?;
    writeln!(
        gpu,
        "seq,cycle,q,scope,pass,hz,ticks,n,max_ticks,cycle_ticks,cycle_n,cycle_max_ticks,us,cycle_us"
    )?;
    let mut totals = Totals::default();
    for batch in rx {
        match batch {
            Batch::Gpu(blocks) => {
                for ((seq, q), block) in blocks {
                    totals.write(&mut gpu, seq, q, block)?;
                }
                gpu.flush()?;
            }
            Batch::Fusion(rows) => {
                rows(&mut runs)?;
                runs.flush()?;
            }
        }
    }
    Ok(())
}

#[derive(Default)]
struct Totals {
    latest: u64,
    cycles: HashMap<u64, HashMap<(usize, Pass), Sum>>,
}

impl Totals {
    fn write(&mut self, w: &mut impl Write, seq: u64, q: usize, block: Block) -> io::Result<()> {
        let cycle = seq.saturating_sub(1) / 12;
        if cycle > self.latest {
            self.latest = cycle;
            self.cycles.retain(|c, _| cycle.saturating_sub(*c) < 4);
        }
        let us = |ticks: u64| ticks as f64 * 1e6 / block.hz.max(1) as f64;
        let quote = |s: &str| s.replace('"', "\"\"");
        // Very late lists still have their exact deltas. Leave prefix
        // fields empty once their accumulator has expired.
        let retained = self.latest.saturating_sub(cycle) < 4;
        for (pass, row) in block.passes {
            write!(
                w,
                "{seq},{cycle},{q},\"{}\",\"{}\",{},{},{},{},",
                quote(pass.0.unwrap_or("")),
                quote(&pass.1),
                block.hz,
                row.ticks,
                row.stretches,
                row.longest
            )?;
            if retained {
                let v = self
                    .cycles
                    .entry(cycle)
                    .or_default()
                    .entry((q, pass))
                    .or_default();
                v.ticks += row.ticks;
                v.stretches += row.stretches;
                v.longest = v.longest.max(row.longest);
                writeln!(
                    w,
                    "{},{},{},{:.6},{:.6}",
                    v.ticks,
                    v.stretches,
                    v.longest,
                    us(row.ticks),
                    us(v.ticks)
                )?;
            } else {
                writeln!(w, ",,,{:.6},", us(row.ticks))?;
            }
        }
        Ok(())
    }
}
type Pass = (Option<&'static str>, Cow<'static, str>);
type Blocks = HashMap<(u64, usize), Block>;

#[derive(Default)]
struct Block {
    frames: BTreeSet<u64>,
    lists: usize,
    rejected: usize,
    zero: usize,
    marks: usize,
    ticks: u64,
    hz: u64,
    passes: HashMap<Pass, Sum>,
}

static PENDING: Mutex<Option<Blocks>> = Mutex::new(None);
static MISSED: AtomicU64 = AtomicU64::new(0);
static HZ: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

pub(super) fn missed() {
    MISSED.fetch_add(1, Relaxed);
}

fn frequency(queue: usize) -> Option<u64> {
    let cached = HZ.get(queue)?;
    let mut hz = cached.load(Relaxed);
    if hz == 0 {
        hz = crate::host::host()?.ridge_hz(queue).filter(|v| *v > 0)?;
        cached.store(hz, Relaxed);
    }
    Some(hz)
}

impl Block {
    fn record(&mut self, frame: u64, marks: &[Mark], t: &[u64], truncated: bool, hz: u64) {
        // A truncated list would charge all unmarked work to its last pass.
        // Timestamps from different queues are never subtracted or summed.
        if truncated
            || hz == 0
            || marks.is_empty()
            || t.len() != marks.len() + 1
            || t[0] == 0
            || t.windows(2).any(|p| p[1] < p[0])
            || t[t.len() - 1] == t[0]
            || t[t.len() - 1] - t[0] > hz
        {
            self.rejected += 1;
            return;
        }
        self.frames.insert(frame);
        self.hz = hz;
        self.lists += 1;
        self.marks += marks.len();
        self.ticks += t[t.len() - 1] - t[0];
        for (m, pair) in marks.iter().zip(t.windows(2)) {
            let ticks = pair[1] - pair[0];
            if ticks == 0 {
                self.zero += 1;
                continue;
            }
            self.passes
                .entry((m.scope, m.name.clone()))
                .or_default()
                .add(ticks);
        }
    }
}

pub(super) fn landed(
    queue: usize,
    seq: u64,
    frame: u64,
    marks: &[Mark],
    t: &[u64],
    truncated: bool,
) {
    let Some(hz) = frequency(queue) else {
        MISSED.fetch_add(1, Relaxed);
        return;
    };
    let Ok(mut pending) = PENDING.try_lock() else {
        MISSED.fetch_add(1, Relaxed);
        return;
    };
    pending
        .get_or_insert_with(Default::default)
        .entry((seq, queue))
        .or_default()
        .record(frame, marks, t, truncated, hz);
}

/// Emit deltas. A late list can produce another part with the same seq/q;
/// merge by adding durations and taking the union of frame_ids.
pub(crate) fn report() {
    if !crate::ridge::enabled() {
        return;
    }
    let Ok(mut pending) = PENDING.try_lock() else {
        return;
    };
    let blocks = pending.take();
    drop(pending);
    let missed = MISSED.swap(0, Relaxed);
    if missed > 0 {
        tracing::warn!("ridge_gpu_missed lists={missed}");
    }
    let lost = LOST.swap(0, Relaxed);
    if lost > 0 {
        tracing::warn!("ridge_csv dropped_batches={lost}");
    }
    let writer = WRITER.get_or_init(start);
    let Some(blocks) = blocks else { return };
    if let Some(tx) = writer {
        for ((seq, q), b) in &blocks {
            tracing::info!(
                "ridge_gpu seq={seq} q={q} frames={} lists={} rejected={} marks={} zero={} total_us={:.3} other_us=0.000 frame_ids={:?} csv_groups={}",
                b.frames.len(),
                b.lists,
                b.rejected,
                b.marks,
                b.zero,
                b.ticks as f64 * 1e6 / b.hz.max(1) as f64,
                b.frames,
                b.passes.len()
            );
        }
        if tx.try_send(Batch::Gpu(blocks)).is_err() {
            LOST.fetch_add(1, Relaxed);
        }
        return;
    }
    for ((seq, q), block) in blocks {
        let us = |ticks: u64| ticks as f64 * 1e6 / block.hz.max(1) as f64;
        let mut rows: Vec<_> = block.passes.into_iter().collect();
        rows.sort_unstable_by_key(|row| std::cmp::Reverse(row.1.ticks));
        let other_ticks = rows.iter().skip(20).map(|row| row.1.ticks).sum();
        tracing::info!(
            "ridge_gpu seq={seq} q={q} frames={} lists={} rejected={} marks={} zero={} total_us={:.3} other_us={:.3} frame_ids={:?}",
            block.frames.len(),
            block.lists,
            block.rejected,
            block.marks,
            block.zero,
            us(block.ticks),
            us(other_ticks),
            block.frames
        );
        for ((scope, pass), sum) in rows.into_iter().take(20) {
            tracing::info!(
                "ridge_pass seq={seq} q={q} us={:.3} n={} max_us={:.3} scope={:?} pass={pass:?}",
                us(sum.ticks),
                sum.stretches,
                us(sum.longest),
                scope.unwrap_or("")
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ridge_time_rejects_bad_lists_before_counting_any_pass() {
        let mut b = Block::default();
        let m = [Mark {
            scope: None,
            name: "draw".into(),
        }];
        for t in [&[0, 7][..], &[5, 5], &[7, 6], &[1, 200], &[8]] {
            b.record(1, &m, t, false, 100);
        }
        b.record(1, &m, &[1, 4], true, 100);
        b.record(1, &m, &[1, 4], false, 0);
        assert_eq!((b.rejected, b.lists, b.ticks, b.passes.len()), (7, 0, 0, 0));
    }

    #[test]
    fn ridge_time_keeps_scopes_distinct_and_excludes_zero_intervals() {
        let mut b = Block::default();
        let m = ["a", "b", "b"].map(|s| Mark {
            scope: Some(s),
            name: "draw".into(),
        });
        b.record(9, &m, &[5, 7, 7, 15], false, 100);
        b.record(9, &m, &[16, 20, 22, 23], false, 100);
        assert_eq!((b.frames.len(), b.lists, b.ticks, b.zero), (1, 2, 17, 1));
        assert_eq!(b.passes.len(), 2);
        let s = b.passes[&(Some("b"), Cow::Borrowed("draw"))];
        assert_eq!((s.ticks, s.stretches, s.longest), (11, 3, 8));
    }
    #[test]
    fn ridge_time_csv_complete_and_merges_late_lists() {
        let mut totals = Totals::default();
        let mut out = Vec::new();
        for (seq, q) in [(4, 0), (5, 0), (4, 1), (4, 0), (16, 0), (60, 0), (4, 0)] {
            let mut b = Block::default();
            let marks: Vec<_> = (0..35)
                .map(|i| Mark {
                    scope: Some("a,\"b"),
                    name: format!("ms{i}").into(),
                })
                .collect();
            b.record(3, &marks, &(1..=36).collect::<Vec<_>>(), false, 1_000_000);
            totals.write(&mut out, seq, q, b).unwrap();
        }
        let text = String::from_utf8(out).unwrap();
        assert_eq!(text.lines().count(), 245);
        assert!(text.contains("4,0,0,\"a,\"\"b\",\"ms33\",1000000,1,1,1,3,3,1,1.000000,3.000000"));
        assert!(text.contains("4,0,1,\"a,\"\"b\",\"ms33\",1000000,1,1,1,1,1,1,1.000000,1.000000"));
        assert!(text.contains("16,1,0,\"a,\"\"b\",\"ms33\",1000000,1,1,1,1,1,1,1.000000,1.000000"));
        assert!(text.contains("4,0,0,\"a,\"\"b\",\"ms33\",1000000,1,1,1,,,,1.000000,"));
    }
}
