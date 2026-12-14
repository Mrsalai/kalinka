//! Ridge tail diagnostics. No logging from submitters, workers or table
//! readers. A watch exists only for a recording somebody actually sleeps on.
//! Durations on overlapping threads must not be added to wall time.
use std::sync::{
    Mutex,
    atomic::{AtomicU64, Ordering::Relaxed},
};
use std::time::Instant;

thread_local! {
    static TABLE_US: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[inline]
pub(super) fn reset_table_time() {
    TABLE_US.set(0);
}

#[cold]
pub(super) fn blocked_read(
    lock: &'static std::sync::RwLock<()>,
) -> std::sync::RwLockReadGuard<'static, ()> {
    let start = crate::ridge::enabled().then(Instant::now);
    let g = lock.read().unwrap_or_else(|e| e.into_inner());
    if let Some(t) = start {
        TABLE_US.set(
            TABLE_US
                .get()
                .saturating_add(t.elapsed().as_micros() as u64),
        );
    }
    g
}

#[derive(Default, Clone, Copy)]
pub(super) struct Tail {
    pub(super) wait: u64,
    pub(super) remaining: u64,
    pub(super) progress: u64,
    pub(super) max_gap: u64,
    pub(super) table: u64,
    pub(super) resume: u64,
    mask: u64,
    words: usize,
    lane: usize,
}

pub(super) struct Watch {
    last: Instant,
    end: Option<Instant>,
    tail: Tail,
}

impl Watch {
    pub(super) fn new(start: Instant, remaining: u64) -> Self {
        Self {
            last: start,
            end: None,
            tail: Tail {
                remaining,
                ..Default::default()
            },
        }
    }
    pub(super) fn chunk(&mut self, words: &[u64], closed: bool) {
        let now = Instant::now();
        let gap = now.saturating_duration_since(self.last).as_micros() as u64;
        self.last = now;
        if closed {
            self.end = Some(now);
        }
        self.tail.progress += 1;
        self.tail.table += TABLE_US.get();
        if gap > self.tail.max_gap {
            self.tail.max_gap = gap;
            self.tail.lane = super::SHARD.get();
            self.tail.words = words.len();
            // The bitset describes the whole slow chunk, never a claim
            // that a particular opcode consumed the interval.
            self.tail.mask = if gap >= 1000 {
                super::commands(words).fold(0, |mask, (op, _)| mask | (1u64 << op.min(63)))
            } else {
                0
            };
        }
    }

    pub(super) fn finish(&self, start: Instant, now: Instant) -> Tail {
        Tail {
            wait: now.saturating_duration_since(start).as_micros() as u64,
            resume: self
                .end
                .map_or(0, |t| now.saturating_duration_since(t).as_micros() as u64),
            ..self.tail
        }
    }
}

#[derive(Default)]
pub(super) struct Batch {
    pub(super) begin: u64,
    pub(super) end: u64,
    pub(super) total: u64,
    pub(super) close: u64,
    pub(super) inline: u64,
    pub(super) sleep: u64,
    pub(super) waits: usize,
    pub(super) pending: usize,
    pub(super) stolen: usize,
    pub(super) lists: usize,
    pub(super) chunks: u64,
    pub(super) tail: Tail,
}

#[derive(Default)]
struct Frame {
    count: u64,
    total: u64,
    close: u64,
    inline: u64,
    sleep: u64,
    waits: usize,
    pending: usize,
    stolen: usize,
    lists: usize,
    chunks: u64,
    crossed: u64,
    peak: Batch,
}
impl Frame {
    fn add(&mut self, b: Batch) {
        self.count += 1;
        self.total += b.total;
        self.close += b.close;
        self.inline += b.inline;
        self.sleep += b.sleep;
        self.waits += b.waits;
        self.pending += b.pending;
        self.stolen += b.stolen;
        self.lists += b.lists;
        self.chunks += b.chunks;
        self.crossed += u64::from(b.begin != b.end);
        if b.total > self.peak.total {
            self.peak = b
        }
    }
}
static DATA: Mutex<Option<Frame>> = Mutex::new(None);
static LOST: AtomicU64 = AtomicU64::new(0);
pub(super) fn record(b: Batch) {
    if let Ok(mut frame) = DATA.try_lock() {
        frame.get_or_insert_with(Default::default).add(b)
    } else {
        LOST.fetch_add(1, Relaxed);
    }
}

// Meter::frame runs immediately after the Ridge frame counter advances.
// Emit only exceptional frames, plus their immediate successor. A racing
// submit can land either side of the swap, so report both measured IDs.
pub(super) fn frame() {
    static FOLLOW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let Ok(mut lock) = DATA.try_lock() else {
        LOST.fetch_add(1, Relaxed);
        return;
    };
    let f = lock.take().unwrap_or_default();
    drop(lock);
    let missed = LOST.swap(0, Relaxed);
    let after = FOLLOW.swap(f.total >= 5_000, Relaxed);
    if !after && f.total < 5_000 && missed == 0 {
        return;
    }
    let b = f.peak;
    let t = b.tail;
    tracing::info!(
        "ridge_thin_tail seq={} frame={} missed={missed} batches={} total_us={} close_us={} inline_us={} sleep_us={} waits={} pending={} stolen={} lists={} chunks={} crossed={} peak_us={} begin={} end={} peak_lists={} peak_pending={} peak_inline_us={} peak_sleep_us={} wait_us={} remaining={} progress={} gap_us={} resume_us={} table_us={} words={} lane={} op_mask={:016x}",
        crate::ridge::seq(),
        crate::ridge::frame_id().saturating_sub(1),
        f.count,
        f.total,
        f.close,
        f.inline,
        f.sleep,
        f.waits,
        f.pending,
        f.stolen,
        f.lists,
        f.chunks,
        f.crossed,
        b.total,
        b.begin,
        b.end,
        b.lists,
        b.pending,
        b.inline,
        b.sleep,
        t.wait,
        t.remaining,
        t.progress,
        t.max_gap,
        t.resume,
        t.table,
        t.words,
        t.lane,
        t.mask
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keeps_peak_and_its_frame_ids_separate_from_frame_totals() {
        let mut f = Frame::default();
        for (total, begin, end) in [(12, 7, 7), (25000, 7, 8), (3, 8, 8)] {
            f.add(Batch {
                total,
                begin,
                end,
                lists: 2,
                chunks: 5,
                ..Default::default()
            });
        }
        assert_eq!(
            (f.count, f.lists, f.chunks, f.total, f.crossed),
            (3, 6, 15, 25015, 1)
        );
        assert_eq!((f.peak.begin, f.peak.end, f.peak.total), (7, 8, 25000));
    }
}
