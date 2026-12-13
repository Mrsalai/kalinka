//! Ridge-only submission totals, sampled at the same boundary as HITCH_PREP.
//! A submit can finish on the other side of a present. Keep the two totals
//! visible rather than silently forcing a match. No list or step timers here.
use std::sync::{
    Mutex,
    atomic::{AtomicU64, Ordering::Relaxed},
};

#[derive(Default)]
struct Frame {
    count: u64,
    lists: u64,
    refreshes: u64,
    net: u64,
    settled: u64,
    peak: u64,
    peak_queue: usize,
    gross: [u64; 19],
}

static ROW: Mutex<Option<Frame>> = Mutex::new(None);
static MISSED: AtomicU64 = AtomicU64::new(0);

impl Frame {
    fn add(
        &mut self,
        net: u64,
        settled: u64,
        lists: usize,
        refreshes: usize,
        queue: usize,
        gross: &[u64; 19],
    ) {
        self.count += 1;
        self.lists += lists as u64;
        self.refreshes += refreshes as u64;
        self.net += net;
        self.settled += settled;
        if net > self.peak {
            self.peak = net;
            self.peak_queue = queue;
        }
        for (total, dt) in self.gross.iter_mut().zip(gross) {
            *total += dt;
        }
    }
}

pub(super) fn record(
    net: u64,
    settled: u64,
    lists: usize,
    refreshes: usize,
    queue: usize,
    gross: &[u64; 19],
) {
    let Ok(mut row) = ROW.try_lock() else {
        MISSED.fetch_add(1, Relaxed);
        return;
    };
    row.get_or_insert_with(Default::default)
        .add(net, settled, lists, refreshes, queue, gross);
}

pub(super) fn frame(dt: u32, hitch: u64) {
    let Ok(mut row) = ROW.try_lock() else {
        MISSED.fetch_add(1, Relaxed);
        return;
    };
    let f = row.take().unwrap_or_default();
    drop(row);
    let missed = MISSED.swap(0, Relaxed);
    if missed == 0 && dt < 40_000 && hitch < 10_000 && f.net < 10_000 {
        return;
    }
    // Per-stage values are gross. Do not add settled back to these numbers.
    // The trigger includes control windows, like the existing ridge_cpu rows.
    let g = f.gross;
    tracing::info!(
        "ridge_prep seq={} frame={} dt_us={dt} hitch_us={hitch} net_us={} settled_us={} missed={missed} submits={} lists={} final_refreshes={} peak_us={} peak_q={} init_us={} heap_us={} early_pieces_us={} early_small_us={} early_signal_us={} watch_us={} lists_us={} flush_us={} snapshots_us={} settle_us={} pieces_us={} pool_us={} texture_us={} objects_us={} uploads_us={} mapping_us={} declared_us={} card_us={} signal_us={}",
        crate::ridge::seq(),
        crate::ridge::frame_id(),
        f.net,
        f.settled,
        f.count,
        f.lists,
        f.refreshes,
        f.peak,
        f.peak_queue,
        g[0],
        g[1],
        g[2],
        g[3],
        g[4],
        g[15],
        g[16],
        g[17],
        g[5],
        g[6],
        g[7],
        g[8],
        g[9],
        g[10],
        g[11],
        g[12],
        g[18],
        g[13],
        g[14]
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sums_mixed_queues_without_counting_a_wait_twice() {
        let mut f = Frame::default();
        let mut a = [0; 19];
        a[15] = 12_000;
        let mut b = [0; 19];
        b[18] = 7_000;
        f.add(5_000, 7_000, 12, 8, 0, &a);
        f.add(7_000, 0, 2, 4, 1, &b);
        assert_eq!(
            (f.net, f.settled, f.peak_queue, f.peak),
            (12_000, 7_000, 1, 7_000)
        );
        assert_eq!(f.gross.iter().sum::<u64>(), 19_000);
        assert_eq!((f.count, f.lists, f.refreshes), (2, 14, 12));
    }
}
