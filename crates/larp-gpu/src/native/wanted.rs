//! Which entries of a table its programs read through a slot alone.
//!
//! A program reads a buffer of the graphics heap by its place, with no view of
//! it, except where it takes the entry's number for a view's slot
//! (`TablePlan::slot_bits`). A table's layout belongs to its program, so which
//! entries those are is known with the layout: the first bind of a stage says it
//! here, and every later fill of that layout gives them a view of their own, from
//! the slots of the filling thread's frame (`stage::frame_slot`). A program that
//! could read such an entry by its place reads it through the slot as well.

use std::sync::atomic::{AtomicU64, Ordering::{AcqRel, Acquire, Relaxed, Release}};

/// Layouts with such entries, more than there are; entries of one.
const LAYOUTS: usize = 4096;
const WORDS: usize = 4;

struct Wanted {
    layout: AtomicU64,
    entries: [AtomicU64; WORDS],
}

pub(crate) struct Wants(Box<[Wanted]>);

impl Wants {
    fn new() -> Self {
        Wants((0..LAYOUTS).map(|_| Wanted { layout: AtomicU64::new(0), entries: [const { AtomicU64::new(0) }; WORDS] }).collect())
    }

    /// The places `layout` may be at, in order.
    fn places(layout: u64) -> impl Iterator<Item = usize> {
        let from = (layout.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 52) as usize;
        (0..16).map(move |i| (from + i) % LAYOUTS)
    }

    /// Entry `k` of tables by `layout` is read through a slot. Whether that is new.
    pub(crate) fn add(&self, layout: u64, k: u32) -> bool {
        let (word, bit) = (k as usize / 64, 1u64 << (k % 64));
        if layout == 0 || word >= WORDS {
            return false;
        }
        for at in Self::places(layout) {
            let w = &self.0[at];
            let there = w.layout.compare_exchange(0, layout, AcqRel, Acquire).unwrap_or_else(|l| l);
            if there == 0 || there == layout {
                return w.entries[word].fetch_or(bit, Release) & bit == 0;
            }
        }
        false
    }

    /// The entries of `layout` read so, as bits; none of most layouts.
    #[inline]
    pub(crate) fn of(&self, layout: u64) -> Option<[u64; WORDS]> {
        for at in Self::places(layout) {
            match self.0[at].layout.load(Acquire) {
                0 => return None,
                l if l == layout => return Some(self.0[at].entries.each_ref().map(|e| e.load(Relaxed))),
                _ => {}
            }
        }
        None
    }
}

pub(crate) fn wants() -> &'static Wants {
    static ALL: std::sync::OnceLock<Wants> = std::sync::OnceLock::new();
    ALL.get_or_init(Wants::new)
}

/// Entries a bind found a view of per-frame memory for, as their fill had none.
pub(crate) fn late() -> &'static Wants {
    static ALL: std::sync::OnceLock<Wants> = std::sync::OnceLock::new();
    ALL.get_or_init(Wants::new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_layout_is_told_once_for_each_entry() {
        let w = Wants::new();
        assert_eq!(w.of(0x1000), None);
        assert!(w.add(0x1000, 3) && !w.add(0x1000, 3) && w.add(0x1000, 70));
        assert_eq!(w.of(0x1000), Some([1 << 3, 1 << 6, 0, 0]));
        assert!(!w.add(0x1000, 256), "past what is kept: found at the bind, as before");
        assert!(!w.add(0, 1));
        assert_eq!(w.of(0x1008), None);
    }

    #[test]
    fn many_layouts_keep_apart_from_all_threads() {
        let w = Wants::new();
        std::thread::scope(|s| {
            for t in 0..4u64 {
                let w = &w;
                s.spawn(move || (1..=500u64).for_each(|l| _ = w.add(l * 64, ((l + t) % 200) as u32)));
            }
        });
        for l in 1..=500u64 {
            let mut bits = [0u64; WORDS];
            (0..4).map(|t| (l + t) % 200).for_each(|k| bits[k as usize / 64] |= 1 << (k % 64));
            assert_eq!(w.of(l * 64), Some(bits), "{l}");
        }
    }
}
