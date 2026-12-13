use std::borrow::Borrow;
use std::collections::HashMap;
use std::hash::Hash;

/// Retain recently used exact keys on overflow. A single tick touches at most
/// one entry, so the last 3/4 capacity ticks cannot fill the entire cache.
pub(super) struct SizeCache<K,V> {
    entries: HashMap<K,(V,u64)>,
    tick: u64,
    cap: usize,
}

impl<K: Eq + Hash, V: Copy> SizeCache<K,V> {
    pub(super) fn new(cap: usize) -> Self {
        assert!(cap >= 2);
        Self { entries: HashMap::new(), tick: 0, cap }
    }
    pub(super) fn get<Q: ?Sized + Eq + Hash>(&mut self, k: &Q) -> Option<V> where K: Borrow<Q> {
        let (value, last) = self.entries.get_mut(k)?;
        self.tick = self.tick.wrapping_add(1);
        *last = self.tick;
        Some(*value)
    }
    pub(super) fn insert(&mut self, key: K, value: V) {
        if self.entries.len() >= self.cap {
            let recent = (self.cap * 3 / 4) as u64;
            let tick = self.tick;
            self.entries.retain(|_, (_, last)| tick.wrapping_sub(*last) < recent);
        }
        self.tick = self.tick.wrapping_add(1);
        self.entries.insert(key, (value, self.tick));
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_and_bounded() {
        let mut c = SizeCache::new(2);
        c.insert(vec![1u64,2].into_boxed_slice(), 5);
        c.insert(vec![1u64,3].into_boxed_slice(), 6);
        assert_eq!(c.get(&[1,2][..]), Some(5));
        c.insert(vec![1u64,4].into_boxed_slice(), 7);
        assert_eq!(c.get(&[1,3][..]), None);
        assert_eq!(c.get(&[1,4][..]), Some(7));
        assert_eq!(c.get(&[1,2][..]), Some(5));
    }
}
