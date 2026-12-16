//! Sort sharded snapshots by (heap offset, sequence) before coalescing.
//! Sort one u64 per write, then move each displaced 24-byte record once.

use super::ShardedSmallWrite;
use std::cell::RefCell;

// From most to least significant: 28 offset bits, 20 sequence bits and
// the original index. The omitted high sequence bits must all be equal.
const INDEX_BITS: u32 = u16::BITS;
const SEQ_BITS: u32 = 20;
const SEQ_MASK: u64 = (1 << SEQ_BITS) - 1;
const ADDR_SHIFT: u32 = SEQ_BITS + INDEX_BITS;
const MAX_AT: u64 = u64::MAX >> ADDR_SHIFT;
const MAX_WRITES: usize = 1 << INDEX_BITS;

thread_local! {
    static KEYS: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn sort(writes: &mut [ShardedSmallWrite]) {
    if !try_sort(writes) {
        writes.sort_unstable_by_key(|w| (w.at, w.seq));
    }
}

/// Every fallback leaves the original slice untouched.
fn try_sort(writes: &mut [ShardedSmallWrite]) -> bool {
    if !(128..=MAX_WRITES).contains(&writes.len()) {
        return false;
    }
    // Partitioning around large uploads can leave the clean writes sorted.
    if writes.is_sorted_by_key(|w| (w.at, w.seq)) {
        return true;
    }
    // Preserve the standard sort's linear path for strictly descending runs.
    if writes.is_sorted_by(|a, b| (a.at, a.seq) > (b.at, b.seq)) {
        writes.reverse();
        return true;
    }
    // A sequence window boundary is often visible at the ends. Check both
    // before growing the scratch vector, then validate every interior item.
    let first = writes[0];
    let last = writes[writes.len() - 1];
    if (first.at | last.at) > MAX_AT || (first.seq ^ last.seq) > SEQ_MASK {
        return false;
    }
    KEYS.try_with(|cell| {
        let Ok(mut keys) = cell.try_borrow_mut() else {
            return false;
        };
        keys.clear();
        // Grow geometrically, requesting at most 512 KiB per submitting thread.
        let capacity = writes.len().next_power_of_two();
        if keys.try_reserve_exact(capacity).is_err() {
            return false;
        }
        let high = first.seq >> SEQ_BITS;
        for (i, w) in writes.iter().enumerate() {
            if w.at > MAX_AT || w.seq >> SEQ_BITS != high {
                return false;
            }
            keys.push((w.at << ADDR_SHIFT) | ((w.seq & SEQ_MASK) << INDEX_BITS) | i as u64);
        }
        keys.sort_unstable();
        // Each low u16 is the source index for this destination. Follow
        // each cycle in place, marking visited indices as fixed points.
        for i in 0..keys.len() {
            if keys[i] as u16 as usize == i {
                continue;
            }
            let saved = writes[i];
            let mut j = i;
            loop {
                let next = keys[j] as u16 as usize;
                keys[j] = j as u64;
                if next == i {
                    writes[j] = saved;
                    break;
                }
                writes[j] = writes[next];
                j = next;
            }
        }
        true
    })
    .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn batch(n: usize) -> Vec<ShardedSmallWrite> {
        let mut seed = 0xcafe_1234u32;
        (0..n)
            .map(|i| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                ShardedSmallWrite {
                    at: MAX_AT - u64::from(seed >> 22),
                    seq: u64::MAX - i as u64,
                    scratch_off: i as u32 * 127,
                    len: (seed % 4096 + 1) as u16,
                    shard: (i % 8) as u8,
                }
            })
            .collect()
    }

    fn reference(writes: &[ShardedSmallWrite]) -> Vec<ShardedSmallWrite> {
        let mut expected = writes.to_vec();
        expected.sort_unstable_by_key(|w| (w.at, w.seq));
        expected
    }

    fn check_fallback(mut writes: Vec<ShardedSmallWrite>) {
        let original = writes.clone();
        assert!(!try_sort(&mut writes));
        assert_eq!(writes, original);
        sort(&mut writes);
        assert_eq!(writes, reference(&original));
    }

    #[test]
    fn preserves_every_snapshot_field_across_shards_and_equal_addresses() {
        for n in [128, 129, 511, 4096, 8191, MAX_WRITES] {
            let mut writes = batch(n);
            let expected = reference(&writes);
            assert!(try_sort(&mut writes));
            assert_eq!(writes, expected);
        }
        let mut writes = batch(257);
        for w in &mut writes {
            w.at = MAX_AT;
        }
        // Include both ends of a single sequence window at the highest offset.
        writes.last_mut().unwrap().seq = u64::MAX - SEQ_MASK;
        writes.swap(1, 2);
        let expected = reference(&writes);
        assert!(try_sort(&mut writes));
        assert_eq!(writes, expected);
    }

    #[test]
    fn follows_one_cycle_through_the_last_u16_index() {
        let mut writes = batch(MAX_WRITES);
        for (i, w) in writes.iter_mut().enumerate() {
            w.at = ((i + 1) % MAX_WRITES) as u64;
        }
        let expected = reference(&writes);
        assert!(try_sort(&mut writes));
        assert_eq!(writes, expected);
    }

    #[test]
    fn descending_run_needs_no_scratch() {
        let expected = reference(&batch(8192));
        let mut rows = expected.clone();
        rows.reverse();
        KEYS.with_borrow_mut(|_| assert!(try_sort(&mut rows)));
        assert_eq!(rows, expected);
    }

    #[test]
    fn size_offset_and_sequence_overflow_fall_back_without_reordering() {
        for n in [0, 1, 127, MAX_WRITES + 1] {
            check_fallback(batch(n));
        }
        for i in [0, 128, 255, 256] {
            let mut writes = batch(257);
            writes[i].at = MAX_AT + 1;
            check_fallback(writes);
            let mut writes = batch(257);
            writes[i].seq -= 1 << SEQ_BITS;
            check_fallback(writes);
        }
        // A late rejection can leave scratch keys behind for the next call.
        let mut writes = batch(128);
        let expected = reference(&writes);
        assert!(try_sort(&mut writes));
        assert_eq!(writes, expected);
    }

    #[test]
    fn busy_scratch_uses_original_sort_and_sorted_input_needs_no_scratch() {
        KEYS.with_borrow_mut(|_| {
            let writes = batch(257);
            let mut sorted = reference(&writes);
            check_fallback(writes);
            let expected = sorted.clone();
            assert!(try_sort(&mut sorted));
            assert_eq!(sorted, expected);
        });
    }

    // Keep timing out of CI. Compare identical inputs and check the whole
    // output with allocations, input reset and verification outside the timer.
    #[test]
    #[ignore = "manual release benchmark"]
    fn benchmark_sharded_sort() {
        use std::{hint::black_box, time::Instant};

        for n in [128, 512, 2048, 8192, 32_768, MAX_WRITES] {
            let input = batch(n);
            let expected = reference(&input);
            let mut rows = input.clone();
            let mut times = [Vec::new(), Vec::new()];
            for round in 0..53 {
                for step in 0..2 {
                    let mode = (round + step) % 2;
                    rows.copy_from_slice(&input);
                    let data = black_box(&mut rows[..]);
                    let start = Instant::now();
                    if mode == 0 {
                        data.sort_unstable_by_key(|w| (w.at, w.seq));
                    } else {
                        sort(data);
                    }
                    let ns = start.elapsed().as_nanos();
                    assert_eq!(rows, expected);
                    if round >= 2 {
                        times[mode].push(ns);
                    }
                }
            }
            let [old, new] = times.map(|mut t| {
                t.sort_unstable();
                t[t.len() / 2]
            });
            println!("{n} writes, median of 51 runs in ns, original={old} compact={new}");
        }
    }
}
