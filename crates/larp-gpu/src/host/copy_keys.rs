//! Membership only. Keep short card-copy plans allocation free, and avoid
//! rescanning the entire history for every new buffer in a long plan.
use super::FastSet;

#[derive(Default)]
pub(super) struct CopyKeys {
    first: [usize; 32],
    len: usize,
    large: Option<FastSet<usize>>,
}

impl CopyKeys {
    pub(super) fn contains(&self, key: &usize) -> bool {
        match &self.large {
            Some(set) => set.contains(key),
            None => self.first[..self.len].contains(key),
        }
    }

    pub(super) fn insert(&mut self, key: usize) {
        if let Some(set) = &mut self.large {
            set.insert(key);
        } else if self.len < self.first.len() {
            self.first[self.len] = key;
            self.len += 1;
        } else {
            let mut set = FastSet::default();
            set.reserve(self.len * 2);
            set.extend(self.first);
            set.insert(key);
            self.large = Some(set);
        }
    }
}

pub(super) fn take(reads: &mut CopyKeys, writes: &mut CopyKeys, from: &[usize], to: usize) -> bool {
    if from.iter().any(|f| writes.contains(f) || *f == to) || reads.contains(&to) {
        return false;
    }
    for &src in from {
        reads.insert(src);
    }
    writes.insert(to);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn membership_survives_duplicates_and_promotion() {
        let mut keys = CopyKeys::default();
        let mut original = Vec::new();
        for n in 0..512 {
            let k = (n * 17) % 103;
            for probe in 0..110 {
                assert_eq!(keys.contains(&probe), original.contains(&probe));
            }
            keys.insert(k);
            keys.insert(k);
            original.push(k);
        }
    }

    #[test]
    fn the_key_that_promotes_is_kept_when_each_key_is_inserted_once() {
        let mut keys = CopyKeys::default();
        let capacity = keys.first.len();
        for k in 0..capacity {
            keys.insert(k);
            assert!(keys.large.is_none(), "promoted early at key {k}");
        }
        keys.insert(capacity);
        assert!(keys.large.is_some(), "did not promote at key {capacity}");
        for k in 0..=capacity {
            assert!(keys.contains(&k), "lost key {k} at promotion");
        }
        assert!(!keys.contains(&(capacity + 1)));
    }

    #[test]
    fn conflicts_match_linear_plan_before_and_after_promotion() {
        let (mut reads, mut writes) = (CopyKeys::default(), CopyKeys::default());
        let (mut old_reads, mut old_writes) = (Vec::new(), Vec::new());
        for i in 0..256 {
            let src = 2 * i;
            let dst = src + 1;
            for (from, to) in [
                (vec![src], dst),
                (vec![src], dst),
                (vec![src, dst], 1000 + i),
                (vec![2000 + i], src),
                (vec![3000 + i], 3000 + i),
                (vec![src, 1000 + i], 2000 + i),
                (vec![], dst),
            ] {
                let allowed = !from.iter().any(|f| old_writes.contains(f) || *f == to)
                    && !old_reads.contains(&to);
                assert_eq!(take(&mut reads, &mut writes, &from, to), allowed);
                if allowed {
                    old_reads.extend(from);
                    old_writes.push(to);
                }
            }
        }
    }
}
