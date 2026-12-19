//! A bind's arguments from the engine's fills (`crate::native::args`): no
//! console descriptor is read. Each argument by itself: one without a source
//! is bound as before, the others of its stage are not.

use super::*;
use crate::native::args::{Kind, Mode, Place, mode, took};

/// Whether argument `i` of a kind is among those bound natively.
#[inline]
pub(super) fn has(done: u64, i: usize) -> bool {
    i < 64 && done & 1 << i != 0
}

impl State {
    /// Before the first stage: the numbers by slot are made with the first
    /// table bound.
    pub(super) fn native_ready(&mut self, compute: bool) {
        if self.heaps[0] == 0 {
            return;
        }
        let heap = crate::descriptor::heap(self.heaps[0] as This);
        let Some(host) = heap.host() else { return };
        let table = self.roots_ref(compute).iter().find_map(|r| match r {
            Root::Table(t) if crate::slotwords::index_of(*t).is_none() => heap.index(*t).map(|first| (*t, first)),
            _ => None,
        });
        if let Some((table, first)) = table {
            crate::slotwords::make(host, table, first, first + view_records_in(heap, table));
        }
    }

    fn native_index(&self, compute: bool, slot: u8, entry: u32) -> Option<(u32, u64)> {
        let Some(&Root::Table(table)) = self.roots_ref(compute).get(usize::from(slot)) else { return None };
        let handle = table + u64::from(entry) * 32;
        Some((crate::slotwords::index_of(handle)?, handle))
    }

    /// Where the entry of a table lies on the card, as its fill knew.
    fn native_place(&self, compute: bool, slot: u8, entry: u32) -> Option<Place> {
        crate::slotwords::place(self.native_index(compute, slot, entry)?.0)
    }

    fn native_hold(&mut self, list: &HostList, who: Who) -> bool {
        let Some(start) = crate::heapfeed::start() else { return false };
        let Some(copy) = crate::heapfeed::copy_holding(start, 16) else { return false };
        hold_fed_once(&mut self.fed_held, list, copy, start, 16, who);
        true
    }

    /// The list holds what `place` lies in: the graphics heap's buffer or a
    /// large one of streamed memory. (The zeros live as long as the run.)
    fn native_holds(&mut self, list: &HostList, place: Place, who: Who) -> bool {
        let Place::At(at) = place else { return true };
        let Some(piece) = at.piece else { return self.native_hold(list, who) };
        let held = &mut self.native_pieces;
        if held.0 != list.id() {
            *held = (list.id(), Default::default());
        }
        if !held.1.contains(&piece) {
            let Some(large) = crate::pieces::large(piece) else { return false };
            list.hold_copy(&large);
            held.1.push(piece);
        }
        true
    }

    /// A buffer read at fixed places: the address it is bound at, and the
    /// bytes the shader adds. Where the view is shorter than the program reads,
    /// the copy with zeros behind it that the old way makes.
    fn native_srv(&mut self, list: &HostList, compute: bool, slot: u8, entry: u32, most: u32) -> Option<(u64, u32)> {
        let place = self.native_place(compute, slot, entry)?;
        if let Some(found) = place.as_bytes(most.max(16)) {
            return self.native_holds(list, place, Who::TableSrv).then_some(found);
        }
        let (address, len) = place.short_bytes()?;
        self.short_fed_srv(list, address, len, most).map(|gpu| (gpu, 0))
    }

    /// Constants of a table: where they lie, or where they cannot be bound
    /// (off 256 bytes) the copy the old way makes of them.
    fn native_constant(&mut self, list: &HostList, compute: bool, slot: u8, entry: u32, steady: &mut bool) -> Option<u64> {
        let place = self.native_place(compute, slot, entry)?;
        if let Some(gpu) = place.as_constants() {
            return self.native_holds(list, place, Who::TableCbv).then_some(gpu);
        }
        let (address, len) = place.copied_constants()?;
        self.constants_at(list, address, len, steady).ok()
    }

    /// The buffers of a stage read at fixed places, as root views: those with
    /// a source, a bit each by their place in the stage's list ([`has`]).
    pub(super) fn native_bytes(
        &mut self,
        list: &HostList,
        stage: &crate::pipeline::host::Stage,
        compute: bool,
        shifts: &mut u32,
        pending: &mut Option<PendingStage>,
    ) -> u64 {
        let mut done = 0;
        if mode() != Mode::On {
            return done;
        }
        for (i, &(index, slot, entry, most, param)) in stage.promoted_srvs.iter().enumerate().take(64) {
            let found = self.native_srv(list, compute, slot, entry, most);
            took(Kind::Bytes, found.is_some());
            let Some((gpu, bias)) = found else { continue };
            done |= 1 << i;
            *shifts |= ((bias >> 2) & 3) << (2 * u32::from(index));
            if let Some(pending) = pending {
                pending.push(PromotedStageArg { value: gpu, param, kind: Arg::Srv }, true);
            }
            // SAFETY: an open list; an address in memory the list holds, with the bytes the
            // program reads behind it.
            unsafe { self.sent.set(list, compute, param, Arg::Srv, gpu) };
        }
        done
    }

    /// The constants of a stage, as root views: those with a source, a bit
    /// each by their place in the stage's list ([`has`]).
    pub(super) fn native_constants(
        &mut self,
        list: &HostList,
        stage: &crate::pipeline::host::Stage,
        compute: bool,
        pending: &mut Option<PendingStage>,
    ) -> u64 {
        let mut done = 0;
        if mode() != Mode::On {
            return done;
        }
        for (i, &(slot, entry, param)) in stage.promoted_cbvs.iter().enumerate().take(64) {
            let mut steady = true;
            let found = self.native_constant(list, compute, slot, entry, &mut steady);
            took(Kind::Constants, found.is_some());
            let Some(gpu) = found else { continue };
            done |= 1 << i;
            if let Some(pending) = pending {
                pending.push(PromotedStageArg { value: gpu, param, kind: Arg::Cbv }, steady);
            }
            // SAFETY: an open list; on 256 bytes, with room for the size, in memory the list
            // holds.
            unsafe { self.sent.set(list, compute, param, Arg::Cbv, gpu) };
        }
        done
    }

    /// With the check: the address the old way bound a buffer at.
    pub(super) fn check_bytes(&self, compute: bool, slot: u8, entry: u32, most: u32, old: u64) {
        let place = self.native_place(compute, slot, entry);
        match place.and_then(|p| p.as_bytes(most.max(16))) {
            Some((gpu, bias)) => crate::native::args::compared(Kind::Bytes, Some(gpu + u64::from(bias)), old, || {
                format!("table {slot} entry {entry}, {most} bytes, {place:x?}")
            }),
            None => self.check_copied(Kind::Bytes, place.and_then(Place::short_bytes), compute, slot, entry),
        }
    }

    /// With the check: the address the old way bound constants at.
    pub(super) fn check_constants(&self, compute: bool, slot: u8, entry: u32, old: u64) {
        let place = self.native_place(compute, slot, entry);
        match place.and_then(Place::as_constants) {
            Some(gpu) => crate::native::args::compared(Kind::Constants, Some(gpu), old, || {
                format!("table {slot} entry {entry}, {place:x?}")
            }),
            None => self.check_copied(Kind::Constants, place.and_then(Place::copied_constants), compute, slot, entry),
        }
    }

    /// Of an argument that is a copy, the copy is the old way's own: what is
    /// compared is the address and the bytes it is made of.
    fn check_copied(&self, kind: Kind, native: Option<(u64, u32)>, compute: bool, slot: u8, entry: u32) {
        let Some((_, handle)) = self.native_index(compute, slot, entry) else { return took(kind, false) };
        let record = crate::descriptor::record_words(handle);
        let Some(native) = native else {
            crate::native::args::elsewhere(kind, record);
            return took(kind, false);
        };
        let old = match crate::descriptor::record_from_words(record) {
            Some(DecodedRecord::Constant(address, size)) => (address, size),
            Some(DecodedRecord::Staged(r)) => crate::descriptor::stage::carried_bytes(&r).unwrap_or_default(),
            None => (0, 0),
        };
        let pack = |(address, len): (u64, u32)| u128::from(len) << 64 | u128::from(address);
        crate::native::args::compared(kind, Some(pack(native)), pack(old), || format!("table {slot} entry {entry}, copied"));
    }

    /// `len` bytes at `at` of the graphics heap, fewer than the `most` a
    /// program reads: a copy with zeros behind them, made once a list (where
    /// the card writes the bytes: once until its next write).
    pub(super) fn short_fed_srv(&mut self, list: &HostList, at: u64, len: u32, most: u32) -> Option<u64> {
        let need = u64::from(most.max(16));
        let copy_len = u64::from(len).min(need);
        let key = (at, len, most);
        if !crate::heapfeed::touches_cards_own(at, copy_len) {
            if let Some(&gpu) = self.fed_srv_pad_cache.get(&key) {
                inc_promoted_srv(2);
                return Some(gpu);
            }
            let (_, _, gpu, to) = list.scratch_view(need)?;
            let copy_len = copy_len as usize;
            // SAFETY: scratch is mapped for `need` bytes and copy_len <= need.
            unsafe { std::ptr::write_bytes(to.add(copy_len), 0, need as usize - copy_len) };
            list.defer_fill(to, at as *const u8, copy_len, crate::host::StepFrom::FillTable);
            self.fed_srv_pad_cache.insert(key, gpu);
            inc_promoted_srv(1);
            return Some(gpu);
        }
        if let Some(&gpu) = self.fed_pad_gpu_cache.get(&key) {
            inc_promoted_srv(2);
            return Some(gpu);
        }
        let copy = crate::heapfeed::copy_holding(at, copy_len)?;
        hold_fed_once(&mut self.fed_held, list, copy, at, copy_len, Who::TableSrv);
        inc_promoted_srv(11);
        let gpu = list.card_srv_padded(copy, at, copy_len, need).filter(|&gpu| gpu != 0)?;
        self.fed_pad_gpu_cache.insert(key, gpu);
        Some(gpu)
    }

    /// The slot of a view of a table, as the engine's view object has it, and
    /// the bytes its raw view begins early. It shows the shape the program
    /// declares and is made readable (or writable) for this command.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn native_view(
        &mut self,
        list: &HostList,
        host: &crate::descriptor::host::HostHeap,
        staged_here: Option<(u32, u32)>,
        compute: bool,
        slot: u8,
        entry: u32,
        encoded_shape: u8,
        kind: ResourceType,
        steady: &mut bool,
    ) -> Option<(u32, u32)> {
        use crate::{descriptor::stage, slotwords};
        if mode() == Mode::Off {
            return None;
        }
        slotwords::view(host, false)?;
        let (base, slots) = staged_here?;
        let (index, handle) = self.native_index(compute, slot, entry)?;
        let e = slotwords::entry(host, index, handle, stage::moved(), &self.live)?;
        let group = if kind == ResourceType::Uav { 1 } else { 0 };
        if e.kind != slotwords::VIEW || e.group != group {
            return None;
        }
        let shape = if group == 1 { (encoded_shape & 0x3F) | crate::descriptor::host::UAV_SHAPE } else { encoded_shape & 0x7F };
        let (shown, shift) = host.slot_meta(e.word);
        // (Raw bytes of per-frame memory the old way shows through a view of its own.)
        let raw = encoded_shape & 0x3F == 11;
        if shown != shape || raw && e.framed {
            return None;
        }
        let bias = if raw { u32::from(shift) } else { 0 };
        if mode() == Mode::Check {
            // (Made ready by the old way, which follows.)
            return Some((e.word, bias));
        }
        if e.framed {
            return self.native_hold(list, Who::TableSrv).then_some((e.word, bias));
        }
        let n = stage::numbered_in(base, slots, e.word)?;
        let ready = |s: &mut Self| s.seen.named.test(n) && s.seen.ready(list, n, kind, e.texture).is_some();
        if !ready(self) {
            if !self.make_ready(list, kind, e.word, n, handle) {
                return None;
            }
            *steady &= ready(self);
        }
        Some((e.word, bias))
    }

    /// Counts a view bound natively, or compares it with the old way's.
    pub(super) fn native_view_was(kind: Kind, native: Option<(u32, u32)>, used: (u32, u32), (slot, entry, shape): (u8, u32, u8)) {
        match mode() {
            Mode::Off => {}
            Mode::On => took(kind, native.is_some()),
            Mode::Check => {
                let native = native.map(|n| if crate::descriptor::stage::same_framed(n.0, used.0) { (used.0, n.1) } else { n });
                crate::native::args::compared(
                    kind,
                    native.map(|n| u64::from(n.1) << 32 | u64::from(n.0)),
                    u64::from(used.1) << 32 | u64::from(used.0),
                    || format!("table {slot} entry {entry} shape {shape:#x}"),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Some arguments are bound natively, the rest after them the old way:
    /// views still come before constants, and one unsteady spoils the stage.
    #[test]
    fn a_stage_is_kept_whole_whichever_way_its_arguments_came() {
        let arg = |param: u32, kind| PromotedStageArg { value: u64::from(param) * 16, param, kind };
        let mut pending = PendingStage::new(Default::default(), [PromotedTableSnapshot::default(); PROMOTED_STAGE_MAX_TABLES], 0);
        let srvs = 0b101u64;
        for i in (0..3).filter(|&i| has(srvs, i)).chain((0..3).filter(|&i| !has(srvs, i))) {
            pending.push(arg(i as u32, Arg::Srv), true);
        }
        pending.push(arg(3, Arg::Table), true);
        let cbvs = 0b10u64;
        for i in (0..2).filter(|&i| has(cbvs, i)).chain((0..2).filter(|&i| !has(cbvs, i))) {
            pending.push(arg(4 + i as u32, Arg::Cbv), has(cbvs, i));
        }
        assert_eq!((pending.srv_table_len, pending.total_len, pending.all_steady), (4, 6, false));
        // SAFETY: the first `total_len` were pushed.
        let params: Vec<u32> = pending.args[..6].iter().map(|a| unsafe { a.assume_init_ref() }.param).collect();
        assert_eq!(params, [0, 2, 1, 3, 5, 4]);
        assert!(!has(u64::MAX, 64), "none past the bits there are");
    }
}
