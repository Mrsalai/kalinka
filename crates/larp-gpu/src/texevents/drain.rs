//! One worker and one submission thread. Only reorder *CPU reads*, never
//! modify the pending queue or GPU copy order. A busy read stays registered
//! so release can still reject it while the submission thread helps.

/// A producer only appends, and cancellation leaves a Dropped entry in
/// place. Another drain can replace the whole vector between two passes,
/// even with one of exactly the same length.
#[derive(Default)]
pub(super) struct Cursor {
    generation: u64,
    scanned: usize,
}

impl Cursor {
    /// Call again only after assist has settled every job from this slice.
    /// A drain always finishes its own reads, even when staging fails.
    pub(super) fn suffix<'a, T>(&mut self, generation: u64, uploads: &'a [T]) -> &'a [T] {
        let start = if self.generation == generation && self.scanned <= uploads.len() {
            self.scanned
        } else {
            0
        };
        self.generation = generation;
        self.scanned = uploads.len();
        &uploads[start..]
    }
}

pub(super) fn assist<T>(
    jobs: &[T],
    same: impl Fn(&T, &T) -> bool,
    mut read: impl FnMut(&T, bool) -> bool,
) {
    // At most one background reader. If another item has become busy,
    // the previous item has already settled or returned to Waiting.
    let mut pending: Option<&T> = None;
    for job in jobs {
        if let Some(first) = pending
            && same(first, job)
        {
            read(first, true);
            pending = None;
        }
        if !read(job, false) {
            if let Some(first) = pending.replace(job) {
                read(first, true);
            }
        }
    }
    if let Some(last) = pending {
        read(last, true);
    }
}

/// Conservative rejection before a full scan. An old slot held on a
/// descriptor must stay in the minima so it can expire in the same frame.
pub(super) struct Lingers<T> {
    items: Vec<(u64, u64, u64, T)>,
    first_submission: u64,
    first_frame: u64,
}
impl<T> Lingers<T> {
    pub(super) const fn new() -> Self {
        Self {
            items: Vec::new(),
            first_submission: u64::MAX,
            first_frame: u64::MAX,
        }
    }
    pub(super) fn push(&mut self, submission: u64, frame: u64, slot: u64, t: T) {
        self.first_submission = self.first_submission.min(submission);
        self.first_frame = self.first_frame.min(frame);
        self.items.push((submission, frame, slot, t));
    }
    pub(super) fn may_expire(&self, finished: u64, frame: u64, age: u64) -> bool {
        self.first_submission <= finished
            && frame
                .checked_sub(age)
                .is_some_and(|f| f >= self.first_frame)
    }
    pub(super) fn expire(
        &mut self,
        finished: u64,
        frame: u64,
        age: u64,
        held: impl Fn(&u64) -> bool,
    ) -> Vec<(u64, T)> {
        let mut out = Vec::new();
        let mut i = 0;
        self.first_submission = u64::MAX;
        self.first_frame = u64::MAX;
        while i < self.items.len() {
            let (n, f, h, _) = &self.items[i];
            if *n <= finished && frame.saturating_sub(*f) >= age && !held(h) {
                let (_, _, slot, t) = self.items.swap_remove(i);
                out.push((slot, t));
            } else {
                self.first_submission = self.first_submission.min(*n);
                self.first_frame = self.first_frame.min(*f);
                i += 1;
            }
        }
        out
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scan_resets_if_another_drain_replaces_the_queue() {
        let mut cursor = Cursor::default();
        assert_eq!(cursor.suffix(0, &[1, 2]), [1, 2]);
        assert_eq!(cursor.suffix(1, &[3, 4]), [3, 4]);
        assert_eq!(cursor.suffix(2, &[5, 6, 7]), [5, 6, 7]);
        assert!(cursor.suffix(2, &[5, 6, 7]).is_empty());
        assert_eq!(cursor.suffix(3, &[8]), [8]);
    }

    #[test]
    fn assist_settles_busy_prefix_before_scanning_appends() {
        use std::cell::Cell;
        // Waiting, Reading (worker can return to Waiting), Read, Dropped.
        let mut states = vec![Cell::new(0), Cell::new(1), Cell::new(0), Cell::new(2)];
        let mut cursor = Cursor::default();
        let mut scans = 0;
        for round in 0..=32 {
            let suffix = cursor.suffix(0, &states);
            scans += suffix.len();
            assist(suffix, |a, b| std::ptr::eq(a, b), |job, wait| {
                if job.get() == 1 && !wait {
                    job.set(0);
                    return false;
                }
                if job.get() < 2 { job.set(2); }
                true
            });
            assert!(states.iter().all(|s| s.get() >= 2));
            states[round].set(3);
            if round < 32 { states.extend([Cell::new(1), Cell::new(0)]); }
        }
        assert!(cursor.suffix(0, &states).is_empty());
        assert_eq!(scans, states.len());
    }

    #[test]
    fn read_independent_jobs_before_waiting_but_same_texture_in_order() {
        let mut order = Vec::new();
        assist(
            &[10, 20, 11, 30],
            |a, b| a / 10 == b / 10,
            |&i, wait| {
                if !wait && i == 10 {
                    return false;
                }
                order.push(i);
                true
            },
        );
        assert_eq!(order, [20, 10, 11, 30]);
    }
    #[test]
    fn worker_moves_on_and_the_drain_retries_all_busy_reads() {
        let mut order = Vec::new();
        assist(
            &[1, 2, 3, 4],
            |a, b| a == b,
            |&i, wait| {
                if !wait && i % 2 == 1 {
                    return false;
                }
                order.push(i);
                true
            },
        );
        assert_eq!(order, [2, 1, 4, 3]);
    }
    #[test]
    fn matches_original_linger_scan_with_changing_holds_and_completion() {
        let mut slow = Vec::new();
        let mut fast = Lingers::new();
        for n in 0u64..4000 {
            let f = n / 37;
            let done = n.saturating_sub(7);
            let held = |slot: &u64| (slot + n) % 7 < 2;
            if n % 4 == 0 {
                slow.push((n, f, n % 131, n));
                fast.push(n, f, n % 131, n);
            }
            let mut out = Vec::new();
            let mut i = 0;
            while i < slow.len() {
                let (sub, frame, slot, t) = slow[i];
                if sub <= done && frame + 2 <= f && !held(&slot) {
                    slow.swap_remove(i);
                    out.push((slot, t));
                } else {
                    i += 1;
                }
            }
            let actual = if fast.may_expire(done, f, 2) {
                fast.expire(done, f, 2, held)
            } else {
                Vec::new()
            };
            assert_eq!(actual, out);
        }
    }
}
