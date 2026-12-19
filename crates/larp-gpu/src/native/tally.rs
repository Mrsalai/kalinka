//! Counts for the reports, kept by each thread for itself and told to the
//! others now and then: a count all the translating threads write at every
//! argument is a line of memory they take from each other.

/// `$all`: the sums, `$n` of them; `$add(i, by)` adds to one (to take one
/// away, add `u64::MAX`). What a thread has not told yet is missing in them:
/// less than [`TOLD`] adds each.
macro_rules! tally {
    ($all:ident, $add:ident, $n:expr) => {
        static $all: [std::sync::atomic::AtomicU64; $n] = [const { std::sync::atomic::AtomicU64::new(0) }; $n];
        #[inline]
        fn $add(i: usize, by: u64) {
            use std::cell::Cell;
            thread_local!(static MINE: (Cell<u32>, [Cell<u64>; $n]) = const { (Cell::new(0), [const { Cell::new(0) }; $n]) });
            MINE.with(|(adds, mine)| {
                mine[i].set(mine[i].get().wrapping_add(by));
                adds.set(adds.get() + 1);
                if adds.get() >= $crate::native::tally::TOLD {
                    adds.set(0);
                    for (all, mine) in $all.iter().zip(mine) {
                        let n = mine.take();
                        if n != 0 {
                            all.fetch_add(n, std::sync::atomic::Ordering::Relaxed);
                        }
                    }
                }
            });
        }
    };
}
pub(crate) use tally;

pub(crate) const TOLD: u32 = 512;

/// Takes a sum; none below 0, where one was taken away before it was told.
pub(crate) fn take(sum: &std::sync::atomic::AtomicU64) -> u64 {
    (sum.swap(0, std::sync::atomic::Ordering::Relaxed) as i64).max(0) as u64
}

/// With `add` adding nothing: this thread has told all it has.
#[cfg(test)]
pub(crate) fn told(add: impl Fn()) {
    (0..TOLD).for_each(|_| add());
}

#[cfg(test)]
mod tests {
    use super::*;
    tally!(ALL, add, 2);

    #[test]
    fn every_thread_tells_its_own_in_the_end() {
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| (0..TOLD).for_each(|i| add((i % 2) as usize, 3)));
            }
        });
        add(0, 1);
        assert_eq!(ALL.each_ref().map(take), [4 * 3 * u64::from(TOLD) / 2; 2], "one add is not told yet");
        (0..TOLD - 1).for_each(|_| add(1, u64::MAX));
        assert_eq!(ALL.each_ref().map(take), [1, 0], "nothing below 0");
    }
}
