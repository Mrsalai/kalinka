//! Diagnostics: what each host descriptor shows, and the descriptors that
//! show a host object the host has destroyed.
//!
//! A descriptor holds no reference: a slot that shows a texture stays as
//! it was written when the texture is destroyed, and a program that reads
//! it then reads memory the card has unmapped, a page fault of the card.
//! The layer keeps a slot's texture alive by a reference beside the slot
//! (`crate::descriptor::host`, `HostHeap::kept`; a list's and a staged
//! view's own). This record does not rest on those references: every
//! write of a view descriptor tells it the object written ([`wrote`]), and
//! the host tells it each such object's end (`crate::host::watch_shown`).
//! A descriptor that shows the object then is one the references missed:
//! it is said with the place that wrote it ([`gone`]), counted until it is
//! written again, and said again when a stage's list of slots names it
//! ([`listed`]): that stage's program reads the destroyed object.
//!
//! In a build without diagnostics the functions are empty.

use windows::Win32::Graphics::Direct3D12::{D3D12_CPU_DESCRIPTOR_HANDLE, ID3D12Resource};

#[cfg(feature = "diagnostics")]
pub(crate) use on::{WHAT, gone, heap, line, listed, stale_any};

/// The descriptor at `at` was written by `by`: a view of `object`, or one
/// of no host object (a null view, a constant view, a structure's). `at`
/// may be the CPU shadow of a heap's slot: it is recorded as the slot's
/// shader-visible handle, the one binds name.
#[inline]
pub(crate) fn wrote(at: D3D12_CPU_DESCRIPTOR_HANDLE, object: Option<&ID3D12Resource>, by: &'static str) {
    #[cfg(feature = "diagnostics")]
    on::wrote(at.ptr, object, by);
    #[cfg(not(feature = "diagnostics"))]
    let _ = (at, object, by);
}

/// Descriptors were copied to the consecutive run from `to`, one from each
/// handle of `from` (handles as [`wrote`] takes them, `to`'s step apart in
/// the same heap): each shows what its source shows.
#[inline]
pub(crate) fn copied(to: usize, from: &[usize]) {
    #[cfg(feature = "diagnostics")]
    on::copied(to, from);
    #[cfg(not(feature = "diagnostics"))]
    let _ = (to, from);
}

/// The slots `first..first + n` (`step` apart, shader-visible) were given
/// back: until written again no bind reads them, so they show nothing.
#[inline]
pub(crate) fn released(first: usize, step: usize, n: usize) {
    #[cfg(feature = "diagnostics")]
    on::released(first, step, n);
    #[cfg(not(feature = "diagnostics"))]
    let _ = (first, step, n);
}

#[cfg(feature = "diagnostics")]
mod on {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

    use windows::Win32::Graphics::Direct3D12::ID3D12Resource;
    use windows::core::Interface;

    use crate::host::FastMap;

    /// What `crate::host`'s note of an object's end carries for this record.
    pub(crate) const WHAT: &str = "an object a descriptor showed";

    /// A descriptor's last write of an object.
    #[derive(Clone, Copy)]
    struct Shown {
        object: usize,
        by: &'static str,
        frame: u64,
    }

    /// A descriptor that shows a destroyed object.
    struct Stale {
        shape: std::sync::Arc<str>,
        by: &'static str,
        /// The frames of the write and of the object's end.
        frames: [u64; 2],
        /// Whether a list that names it was said.
        said: bool,
    }

    /// A host view heap's slots, for a descriptor's place: its first
    /// handle, the handles' step, and where its title slots, its lists'
    /// single slots and its staged views end.
    #[derive(Clone, Copy)]
    struct Heap {
        cpu: usize,
        step: usize,
        ends: [u32; 3],
        /// The first handle of its CPU shadow, where most views are made
        /// before they are published (0: none).
        shadow: usize,
    }

    impl Heap {
        fn len(&self) -> usize {
            self.step * self.ends[2] as usize
        }
    }

    #[derive(Default)]
    struct Record {
        /// By descriptor handle.
        shown: FastMap<usize, Shown>,
        /// By object, from its first write into a descriptor to its end:
        /// the descriptors that show it now.
        objects: FastMap<usize, u32>,
        stale: FastMap<usize, Stale>,
        heaps: Vec<Heap>,
    }

    static RECORD: Mutex<Option<Record>> = Mutex::new(None);
    /// The stale descriptors now ([`Record::stale`]'s length).
    static STALE: AtomicUsize = AtomicUsize::new(0);
    /// Since the start: objects destroyed while a descriptor showed them,
    /// those descriptors, the ones written again since, and binds whose
    /// list named one.
    static N: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
    const N_OBJECTS: usize = 0;
    const N_SLOTS: usize = 1;
    const N_REWRITTEN: usize = 2;
    const N_LISTED: usize = 3;
    /// The lines said of each kind.
    const SAID_MOST: u64 = 600;

    fn record() -> std::sync::MutexGuard<'static, Option<Record>> {
        RECORD.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A host view heap was made: its first handle, the handles' step, and
    /// the ends of its title slots, single slots and staged views.
    /// The heap starts null: what the record has of handles in its range
    /// (a heap made before in the same memory) is dropped.
    pub(crate) fn heap(cpu: usize, step: u32, ends: [u32; 3], shadow: usize) {
        let mut guard = record();
        let r = guard.get_or_insert_with(Default::default);
        r.heap(Heap { cpu, step: step as usize, ends, shadow });
        STALE.store(r.stale.len(), Relaxed);
    }

    impl Record {
        fn heap(&mut self, h: Heap) {
            let range = h.cpu..h.cpu + h.len();
            self.drop_range(range.clone());
            self.heaps.retain(|o| !range.contains(&o.cpu));
            self.heaps.push(h);
        }

        /// What `at` is recorded as: a shadow handle as its slot's
        /// shader-visible one.
        fn visible(&self, at: usize) -> usize {
            self.heaps
                .iter()
                .find(|h| h.shadow != 0 && (h.shadow..h.shadow + h.len()).contains(&at))
                .map_or(at, |h| h.cpu + (at - h.shadow))
        }

        /// Forgets what the handles in `range` show (shown or stale).
        fn drop_range(&mut self, range: std::ops::Range<usize>) {
            let Record { shown, objects, stale, .. } = self;
            shown.retain(|at, s| {
                let out = !range.contains(at);
                if !out && let Some(n) = objects.get_mut(&s.object) {
                    *n = n.saturating_sub(1);
                }
                out
            });
            stale.retain(|at, _| !range.contains(at));
        }

        /// Forgets the `n` slots from `first`, `step` apart. Releases are
        /// frequent and small, so look each slot up instead of scanning
        /// the whole record (a full scan here held the lock for every list
        /// reset and stalled recording); fall back to the scan for a range
        /// larger than the record.
        fn drop_slots(&mut self, first: usize, step: usize, n: usize) {
            if step == 0 || n > self.shown.len() + self.stale.len() {
                self.drop_range(first..first + step.max(1) * n);
                return;
            }
            for k in 0..n {
                let at = first + k * step;
                if let Some(s) = self.shown.remove(&at)
                    && let Some(c) = self.objects.get_mut(&s.object)
                {
                    *c = c.saturating_sub(1);
                }
                self.stale.remove(&at);
            }
        }

        /// Records the write; true for the object's first descriptor.
        fn wrote(&mut self, at: usize, raw: usize, by: &'static str, frame: u64) -> bool {
            let at = self.visible(at);
            if self.stale.remove(&at).is_some() {
                N[N_REWRITTEN].fetch_add(1, Relaxed);
            }
            let old = if raw == 0 { self.shown.remove(&at) } else { self.shown.insert(at, Shown { object: raw, by, frame }) };
            if old.is_some_and(|o| o.object == raw) {
                return false;
            }
            if let Some(n) = old.and_then(|o| self.objects.get_mut(&o.object)) {
                *n = n.saturating_sub(1);
            }
            if raw == 0 {
                return false;
            }
            match self.objects.get_mut(&raw) {
                Some(n) => {
                    *n += 1;
                    false
                }
                None => {
                    self.objects.insert(raw, 1);
                    true
                }
            }
        }

        fn copied(&mut self, to: usize, from: &[usize]) {
            let to = self.visible(to);
            let step = self.heaps.iter().find(|h| (h.cpu..h.cpu + h.len()).contains(&to)).map_or(0, |h| h.step);
            for (k, &f) in from.iter().enumerate() {
                let f = self.visible(f);
                let dst = to + k * step;
                match (self.shown.get(&f).copied(), self.stale.get(&f).map(|s| (s.shape.clone(), s.by, s.frames))) {
                    (Some(s), _) => {
                        self.wrote(dst, s.object, s.by, s.frame);
                    }
                    (None, Some((shape, by, frames))) => {
                        self.wrote(dst, 0, by, frames[0]);
                        self.stale.insert(dst, Stale { shape, by, frames, said: false });
                    }
                    (None, None) => {
                        self.wrote(dst, 0, "as a copy of a null or unrecorded view", 0);
                    }
                }
                if step == 0 {
                    break;
                }
            }
        }

        /// The handles now showing `object`, which ended: they turn stale.
        fn gone(&mut self, object: usize) -> Vec<(usize, Shown)> {
            if self.objects.remove(&object).is_none_or(|n| n == 0) {
                return Vec::new();
            }
            let at: Vec<(usize, Shown)> =
                self.shown.iter().filter(|(_, s)| s.object == object).map(|(&at, &s)| (at, s)).collect();
            for (at, _) in &at {
                self.shown.remove(at);
            }
            at
        }
    }

    pub(super) fn copied(to: usize, from: &[usize]) {
        let mut guard = record();
        let Some(r) = guard.as_mut() else { return };
        r.copied(to, from);
        STALE.store(r.stale.len(), Relaxed);
    }

    pub(super) fn released(first: usize, step: usize, n: usize) {
        let mut guard = record();
        let Some(r) = guard.as_mut() else { return };
        let first = r.visible(first);
        r.drop_slots(first, step, n);
        STALE.store(r.stale.len(), Relaxed);
    }

    /// Where the descriptor at `at` is.
    fn place(heaps: &[Heap], at: usize) -> String {
        for h in heaps {
            let Some(index) = at.checked_sub(h.cpu).map(|d| d / h.step.max(1)) else {
                continue;
            };
            if index as u64 >= u64::from(h.ends[2]) {
                continue;
            }
            let index = index as u32;
            let region = match index {
                i if i < h.ends[0] => "a title slot",
                i if i < h.ends[1] => "a single slot of a list's",
                _ => "a staged view's slot",
            };
            return format!("slot {index} ({region})");
        }
        format!("a descriptor of another heap at {at:#x}")
    }

    pub(super) fn wrote(at: usize, object: Option<&ID3D12Resource>, by: &'static str) {
        let frame = crate::frame::current();
        let raw = object.map_or(0, |o| o.as_raw() as usize);
        let first = {
            let mut guard = record();
            let r = guard.get_or_insert_with(Default::default);
            let first = r.wrote(at, raw, by, frame);
            STALE.store(r.stale.len(), Relaxed);
            first
        };
        // The object's first descriptor: its end is told from here on. (The
        // caller holds the object, so it does not end before this.)
        if first && let Some(object) = object {
            // SAFETY: a plain query of a live object.
            let d = unsafe { object.GetDesc() };
            crate::host::watch_shown(
                object,
                format!(
                    "{}x{}x{} levels={} format={} flags={:#x} dimension={}, object {raw:#x}",
                    d.Width, d.Height, d.DepthOrArraySize, d.MipLevels, d.Format.0, d.Flags.0, d.Dimension.0
                ),
            );
        }
    }

    /// The host destroyed `object` (`shape`: what it was). Called from the
    /// host's destruction of the object, on whatever thread let go of its
    /// last reference: nothing of the layer's is locked here but the record.
    pub(crate) fn gone(object: usize, shape: &str) {
        let frame = crate::frame::current();
        let mut said = Vec::new();
        {
            let mut guard = record();
            let Some(r) = guard.as_mut() else { return };
            let at = r.gone(object);
            if at.is_empty() {
                return;
            }
            N[N_OBJECTS].fetch_add(1, Relaxed);
            N[N_SLOTS].fetch_add(at.len() as u64, Relaxed);
            let shape: std::sync::Arc<str> = shape.into();
            for (at, s) in at {
                said.push(format!("{}, written {} in frame {}", place(&r.heaps, at), s.by, s.frame));
                r.stale.insert(at, Stale { shape: shape.clone(), by: s.by, frames: [s.frame, frame], said: false });
            }
            STALE.store(r.stale.len(), Relaxed);
        }
        static SAID: AtomicU64 = AtomicU64::new(0);
        if SAID.fetch_add(1, Relaxed) < SAID_MOST {
            let n = said.len();
            said.truncate(12);
            tracing::error!(
                "descriptors of destroyed objects: the host destroyed {shape} in frame {frame} while {n} descriptor(s) showed \
                 it: {}",
                said.join("; ")
            );
        }
    }

    /// Whether any descriptor shows a destroyed object now.
    pub(crate) fn stale_any() -> bool {
        STALE.load(Relaxed) != 0
    }

    /// A bind of `program` reads the list of slots `words` (a word with its
    /// top bit set is no slot); `cpu` gives a slot's handle. Said for each
    /// stale descriptor a list names, once.
    pub(crate) fn listed(words: &[u32], cpu: impl Fn(u32) -> usize, program: impl FnOnce() -> String) {
        if !stale_any() {
            return;
        }
        let frame = crate::frame::current();
        let mut said = Vec::new();
        let mut named = 0;
        {
            let mut guard = record();
            let Some(r) = guard.as_mut() else { return };
            for (k, &word) in words.iter().enumerate() {
                if word & (1 << 31) != 0 {
                    continue;
                }
                let at = cpu(word);
                let Some(s) = r.stale.get_mut(&at) else { continue };
                named += 1;
                if !s.said {
                    s.said = true;
                    said.push(format!(
                        "entry {k}: {} shows {}, written {} in frame {}, destroyed in frame {}",
                        place(&r.heaps, at),
                        s.shape,
                        s.by,
                        s.frames[0],
                        s.frames[1]
                    ));
                }
            }
        }
        if named == 0 {
            return;
        }
        N[N_LISTED].fetch_add(1, Relaxed);
        static SAID: AtomicU64 = AtomicU64::new(0);
        if !said.is_empty() && SAID.fetch_add(1, Relaxed) < SAID_MOST {
            tracing::error!(
                "descriptors of destroyed objects: in frame {frame} a bind of program {} reads a list of slots that names \
                 {named} of them (each said at its first bind): {}",
                program(),
                said.join("; ")
            );
        }
    }

    /// The report's line: the counts since the start and the stale
    /// descriptors now, by where they are and what wrote them.
    pub(crate) fn line() {
        let n: [u64; 4] = std::array::from_fn(|i| N[i].load(Relaxed));
        if n[N_OBJECTS] == 0 {
            return;
        }
        let (now, kinds) = {
            let guard = record();
            let Some(r) = guard.as_ref() else { return };
            let mut kinds: std::collections::BTreeMap<(String, &'static str), u32> = std::collections::BTreeMap::new();
            for (&at, s) in &r.stale {
                let place = place(&r.heaps, at);
                let region = place.split_once('(').map_or(place.as_str(), |p| p.1.trim_end_matches(')')).to_owned();
                *kinds.entry((region, s.by)).or_default() += 1;
            }
            (r.stale.len(), kinds)
        };
        let kinds: Vec<String> = kinds.into_iter().map(|((region, by), n)| format!("{n} {region} written {by}")).collect();
        tracing::debug!(
            "  descriptors of destroyed objects (must be 0): since the start {} objects destroyed while {} descriptors showed \
             them, {} of those written again since, {} binds whose list of slots named one; now {now}: {}",
            n[N_OBJECTS],
            n[N_SLOTS],
            n[N_REWRITTEN],
            n[N_LISTED],
            if kinds.is_empty() { "none".to_owned() } else { kinds.join(", ") }
        );
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        const STEP: usize = 32;
        const VISIBLE: usize = 0x10_0000;
        const SHADOW: usize = 0x80_0000;

        fn record() -> Record {
            let mut r = Record::default();
            r.heap(Heap { cpu: VISIBLE, step: STEP, ends: [10, 100, 200], shadow: SHADOW });
            r
        }

        /// What `gone` leaves stale, as `crate::shows::gone` does.
        fn end(r: &mut Record, object: usize) -> usize {
            let at = r.gone(object);
            for (at, s) in &at {
                r.stale.insert(*at, Stale { shape: "x".into(), by: s.by, frames: [s.frame, 9], said: false });
            }
            at.len()
        }

        fn slot(i: usize) -> usize {
            VISIBLE + i * STEP
        }

        #[test]
        fn a_given_back_scratch_slot_is_not_stale_when_its_chunk_ends() {
            // A list's single slot shows a view of a scratch chunk, the list
            // gives the slot back, the chunk ends, another list copies a live
            // view into the slot and binds it: nothing is stale.
            let mut r = record();
            let (chunk, other) = (0xa000, 0xb000);
            r.wrote(SHADOW + 50 * STEP, chunk, "as a buffer view", 1);
            r.wrote(slot(51), other, "as a buffer view", 1);
            r.drop_range(slot(50)..slot(51));
            assert_eq!(end(&mut r, chunk), 0);
            r.copied(slot(50), &[slot(51)]);
            assert!(r.stale.is_empty());
            assert_eq!(r.shown.get(&slot(50)).map(|s| s.object), Some(other));
        }

        #[test]
        fn a_slot_still_showing_an_ended_object_is_stale_by_its_visible_handle() {
            let mut r = record();
            let object = 0xc000;
            // Made in the shadow, read through the visible heap.
            r.wrote(SHADOW + 60 * STEP, object, "as a shader view of an object", 1);
            assert_eq!(end(&mut r, object), 1);
            assert!(r.stale.contains_key(&slot(60)));
            // A copy of it carries the stale view along; a rewrite clears it.
            r.copied(slot(61), &[slot(60)]);
            assert!(r.stale.contains_key(&slot(61)));
            r.wrote(slot(60), 0, "null", 2);
            assert!(!r.stale.contains_key(&slot(60)));
        }

        #[test]
        fn released_slots_forget_their_views_one_by_one() {
            let mut r = record();
            let (ended, live) = (0xe000, 0xf000);
            r.wrote(slot(70), ended, "as a buffer view", 1);
            r.wrote(slot(72), live, "as a buffer view", 1);
            r.wrote(slot(74), live, "as a buffer view", 1);
            assert_eq!(end(&mut r, ended), 1);
            // Two slots of a list's release, by lookup (fewer than recorded).
            r.drop_slots(slot(70), 2 * STEP, 2);
            assert!(r.stale.is_empty());
            assert!(!r.shown.contains_key(&slot(72)));
            assert_eq!(r.shown.get(&slot(74)).map(|s| s.object), Some(live));
            assert_eq!(r.objects.get(&live), Some(&1));
        }

        #[test]
        fn handles_of_no_heap_are_kept_as_they_are() {
            let mut r = record();
            r.wrote(0x5000, 0xd000, "as sharpener's view", 1);
            assert!(r.shown.contains_key(&0x5000));
        }
    }
}
