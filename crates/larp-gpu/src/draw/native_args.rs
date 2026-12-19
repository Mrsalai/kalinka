//! A bind's arguments from the engine's fills (`crate::native::args`): no
//! console descriptor is read. Each function answers for a whole kind of a
//! stage or not at all; what it does not answer is bound as before.

use super::*;
use crate::native::args::{Kind, Mode, Place, mode, took};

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
    pub(super) fn native_place(&self, compute: bool, slot: u8, entry: u32) -> Option<Place> {
        crate::slotwords::place(self.native_index(compute, slot, entry)?.0)
    }

    /// With the check: where an entry without a source lies.
    pub(super) fn native_missing(&self, kind: Kind, compute: bool, slot: u8, entry: u32) {
        if let Some((_, handle)) = self.native_index(compute, slot, entry) {
            crate::native::args::elsewhere(kind, crate::descriptor::record_words(handle));
        }
    }

    fn native_hold(&mut self, list: &HostList, who: Who) -> bool {
        let Some(start) = crate::heapfeed::start() else { return false };
        let Some(copy) = crate::heapfeed::copy_holding(start, 16) else { return false };
        hold_fed_once(&mut self.fed_held, list, copy, start, 16, who);
        true
    }

    /// The list holds the graphics heap's buffer and the large ones of
    /// streamed memory `pieces` names.
    fn native_holds(&mut self, list: &HostList, pieces: impl Iterator<Item = u16>, who: Who) -> bool {
        for piece in pieces {
            let held = &mut self.native_pieces;
            if held.0 != list.id() {
                *held = (list.id(), Default::default());
            }
            if held.1.contains(&piece) {
                continue;
            }
            let Some(large) = crate::pieces::large(piece) else { return false };
            list.hold_copy(&large);
            self.native_pieces.1.push(piece);
        }
        self.native_hold(list, who)
    }

    /// The buffers of a stage read at fixed places, as root views.
    pub(super) fn native_bytes(
        &mut self,
        list: &HostList,
        stage: &crate::pipeline::host::Stage,
        compute: bool,
        shifts: &mut u32,
        pending: &mut Option<PendingStage>,
    ) -> bool {
        if mode() != Mode::On {
            return false;
        }
        let found: Option<smallvec::SmallVec<[(u8, u32, u64, u32, Option<u16>); 16]>> = stage
            .promoted_srvs
            .iter()
            .map(|&(index, slot, entry, most, param)| {
                let place = self.native_place(compute, slot, entry)?;
                let (gpu, bias) = place.as_bytes(most.max(16))?;
                Some((index, param, gpu, bias, place.piece()))
            })
            .collect();
        let found = found.filter(|f| self.native_holds(list, f.iter().filter_map(|f| f.4), Who::TableSrv));
        stage.promoted_srvs.iter().for_each(|_| took(Kind::Bytes, found.is_some()));
        let Some(found) = found else { return false };
        for (index, param, gpu, bias, _) in found {
            *shifts |= ((bias >> 2) & 3) << (2 * u32::from(index));
            if let Some(pending) = pending {
                pending.push(PromotedStageArg { value: gpu, param, kind: Arg::Srv }, true);
            }
            // SAFETY: an open list; an address in the graphics heap's buffer, which the list
            // holds, with the bytes the program reads behind it.
            unsafe { self.sent.set(list, compute, param, Arg::Srv, gpu) };
        }
        true
    }

    /// The constants of a stage, as root views.
    pub(super) fn native_constants(
        &mut self,
        list: &HostList,
        stage: &crate::pipeline::host::Stage,
        compute: bool,
        pending: &mut Option<PendingStage>,
    ) -> bool {
        if mode() != Mode::On || stage.promoted_cbvs.is_empty() {
            return false;
        }
        let found: Option<smallvec::SmallVec<[(u32, u64, Option<u16>); 16]>> = stage
            .promoted_cbvs
            .iter()
            .map(|&(slot, entry, param)| {
                let place = self.native_place(compute, slot, entry)?;
                Some((param, place.as_constants()?, place.piece()))
            })
            .collect();
        let found = found.filter(|f| self.native_holds(list, f.iter().filter_map(|f| f.2), Who::TableCbv));
        stage.promoted_cbvs.iter().for_each(|_| took(Kind::Constants, found.is_some()));
        let Some(found) = found else { return false };
        for (param, gpu, _) in found {
            if let Some(pending) = pending {
                pending.push(PromotedStageArg { value: gpu, param, kind: Arg::Cbv }, true);
            }
            // SAFETY: an open list; on 256 bytes, with room for the size, in the graphics
            // heap's buffer, which the list holds.
            unsafe { self.sent.set(list, compute, param, Arg::Cbv, gpu) };
        }
        true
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
