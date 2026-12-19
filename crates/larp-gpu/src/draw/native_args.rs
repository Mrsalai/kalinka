//! A bind's arguments from the engine's fills (`crate::native::args`): no
//! console descriptor is read. Each argument by itself: one without a source
//! is bound as before, the others of its stage are not.

use super::*;
use crate::native::args::{Kind, Lack, Mode, Place, mode, took};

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
    pub(super) fn native_srv(&mut self, list: &HostList, compute: bool, slot: u8, entry: u32, most: u32) -> Option<(u64, u32)> {
        let place = self.native_place(compute, slot, entry)?;
        if let Some(found) = place.as_bytes(most.max(16)) {
            return self.native_holds(list, place, Who::TableSrv).then_some(found);
        }
        let (address, len) = place.short_bytes()?;
        self.short_fed_srv(list, address, len, most).map(|gpu| (gpu, 0))
    }

    /// Constants of a table: where they lie, or where they cannot be bound
    /// (off 256 bytes) the copy the old way makes of them.
    pub(super) fn native_constant(&mut self, list: &HostList, compute: bool, slot: u8, entry: u32, steady: &mut bool) -> Option<u64> {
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

    /// Whether a stage that moves 16-bit halves through the views at `dwords`
    /// of the table at `table`, of `count` entries, is shown each as it is:
    /// none has an unsigned twin to be read in its place (`crate::halves`).
    pub(super) fn shown_as_they_are(&self, table: u64, count: u32, dwords: &[u32]) -> bool {
        if dwords.iter().any(|&d| d / 8 >= count) {
            return false;
        }
        let records: smallvec::SmallVec<[[u64; 4]; 8]> =
            dwords.iter().map(|&d| crate::descriptor::record_words(table + u64::from(d / 8) * 32)).collect();
        let mut twins = Vec::new();
        half_twins(&self.live, dwords, &records, &mut twins);
        twins.is_empty()
    }

    /// A view whose number could not be made ready as it moved since the count
    /// `moved` was read: its number under the count of now, made ready. (The
    /// numbers taken before stand: a live list's slot shows its view on.)
    #[allow(clippy::too_many_arguments)]
    pub(super) fn moved_and_ready(
        &mut self,
        list: &HostList,
        host: &crate::descriptor::host::HostHeap,
        (base, slots): (u32, u32),
        index: u32,
        handle: u64,
        moved: u64,
        was: &crate::slotwords::Entry,
        kind: ResourceType,
    ) -> bool {
        use crate::{descriptor::stage, slotwords};
        let now = stage::moved();
        if now == moved {
            return false;
        }
        let Some(e) = slotwords::entry(host, index, handle, now, &self.live) else { return false };
        if e.kind != slotwords::VIEW || e.word == was.word || e.group != was.group || e.framed {
            return false;
        }
        stage::numbered_in(base, slots, e.word).is_some_and(|n| self.make_ready(list, kind, e.word, n, handle))
    }

    /// The table at `table`, whose first slot in the twin is `first`, if the
    /// stage can be given it with no look at an entry, and how many entries it
    /// reads from the first on.
    pub(super) fn whole_table(
        &self,
        host: &crate::descriptor::host::HostHeap,
        plan: &crate::pipeline::host::TablePlan,
        compute: bool,
        table: u64,
        first: u32,
        moved: u64,
    ) -> Result<(crate::native::complete::Whole, u32), crate::native::complete::Not> {
        use crate::native::complete::Not;
        let mut whole = crate::slotwords::whole(first, moved);
        if whole == Err(Not::Moved) {
            // One the engine fills once and binds from many places is worth a look at all of it.
            let at = self.table_slots[usize::from(compute)].get(usize::from(plan.slot)).filter(|s| s.table == table);
            if matches!(at.map(|s| s.described), Some(Described::Persistent(_))) {
                crate::slotwords::judge_again(host, first, table, moved, &self.live);
                whole = crate::slotwords::whole(first, moved);
            }
        }
        let whole = whole?;
        let picked = plan.indexed.iter().map(|i| {
            let constant = self.user_value(compute, i.constant_slot, RootType::Constants, i.constant_dword);
            (i.byte_offset.wrapping_add(constant << i.shift) / 32).saturating_add(1)
        });
        let most = picked.fold(plan.named.len() as u32, u32::max);
        let as_slots = whole.bytes && crate::slotwords::bytes_among(first, &plan.slot_bits, plan.every_slot, most);
        whole.serves(most, !plan.halves.is_empty(), as_slots)?;
        if whole.not.is_none() {
            return Ok((whole, most));
        }
        // Some entry was not final at the fill: one this stage reads?
        let picked = plan.indexed.iter().map(|i| {
            let constant = self.user_value(compute, i.constant_slot, RootType::Constants, i.constant_dword);
            i.byte_offset.wrapping_add(constant << i.shift) / 32
        });
        let framed = crate::slotwords::open_now(first, table, moved, &self.live, &plan.named_bits, picked)?;
        // (No fill meanwhile.)
        if crate::slotwords::whole(first, moved) != Ok(whole) {
            return Err(Not::Unknown);
        }
        let whole = crate::native::complete::Whole { fed: whole.fed || framed, framed: whole.framed || framed, not: None, ..whole };
        Ok((whole, most))
    }

    /// The lists of a stage's tables in the list's scratch memory: their
    /// numbers, with the entries that have none found in their records as the
    /// old way finds them. The view over them; each table's place into `made`.
    pub(super) fn own_lists(
        &mut self,
        list: &HostList,
        host: &crate::descriptor::host::HostHeap,
        region: (u32, u32),
        shifts: bool,
        own: &OwnLists,
        made: &mut Vec<(u8, u32)>,
    ) -> Option<D3D12_GPU_DESCRIPTOR_HANDLE> {
        let heap_key = self.view_heap_key();
        let mut words = std::mem::take(&mut self.own_words);
        let starts = own.fill(&mut words, |i| crate::slotwords::word(host, i, shifts).unwrap_or_else(|| host.title_null()));
        let of = (list.id(), self.part, self.live.serial());
        if self.own_constants.of != of {
            self.own_constants.words.clear();
            self.own_constants.of = of;
        }
        let found = self.try_table_slots(|state| {
            own.others.iter().try_for_each(|o| {
                words[starts[o.table] + o.k as usize] = state.own_word(list, host, heap_key, region, shifts, o)?;
                Some(())
            })
        });
        if found.is_none() {
            // (Slots this try took are given back.)
            self.own_constants.words.clear();
        }
        let placed = found.and_then(|()| self.put(list, heap_key, host, &words));
        self.own_words = words;
        let (chunk, offset) = placed?;
        if !self.has_list_view(heap_key, chunk) {
            return None;
        }
        made.extend(own.tables.iter().zip(&starts).map(|(t, &start)| (t.0, ((offset + start as u64 * 4) * 8) as u32)));
        crate::slotwords::own_list(own.others.iter().map(|o| o.kind));
        Some(host.gpu_handle(self.last_list_view.2))
    }

    /// The word of an entry without a number, from its record.
    fn own_word(
        &mut self,
        list: &HostList,
        host: &crate::descriptor::host::HostHeap,
        heap_key: usize,
        region: (u32, u32),
        shifts: bool,
        o: &Unnumbered,
    ) -> Option<u32> {
        let record = crate::descriptor::record_words(o.handle);
        let kind = match o.group {
            0 => ResourceType::Srv,
            1 => ResourceType::Uav,
            _ => ResourceType::Cbv,
        };
        let decoded = crate::descriptor::record_from_words(record);
        let copied = matches!(decoded, Some(DecodedRecord::Constant(..)));
        if copied && let Some(&word) = self.own_constants.words.get(&(o.handle, o.stands)) {
            return Some(word);
        }
        let staged = if let Some(DecodedRecord::Staged(r)) = &decoded { Some(r) } else { None };
        let word = match bytes_word_from_record(list, host, &mut self.fed_held, staged) {
            Some(_) if o.as_slot => self.view_entry(list, host, heap_key, record, kind)?,
            Some(word) => word,
            None => {
                let index = crate::slotwords::index_of(o.handle);
                self.list_entry(list, index, host, heap_key, Some(region), kind, true, None, decoded)?.word
            }
        };
        if copied {
            self.own_constants.words.insert((o.handle, o.stands), word);
        }
        const IN_HEAP: u32 = larp_shader::emit::BYTES_IN_HEAP | larp_shader::emit::CONSTANTS_IN_HEAP;
        let early = if shifts && word & IN_HEAP == 0 { host.slot_shift(word) } else { 0 };
        Some(if (1..16).contains(&early) { word | u32::from(early >> 2) << larp_shader::emit::SHIFT_PACK_SHIFT } else { word })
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
        self.native_slot(list, host, staged_here, compute, (slot, entry, encoded_shape), kind, false, steady)
    }

    /// [`State::native_view`], for a bundle (`in_bundle`) too: a slot that is
    /// copied from has its view in the PC's memory as well.
    #[allow(clippy::too_many_arguments)]
    fn native_slot(
        &mut self,
        list: &HostList,
        host: &crate::descriptor::host::HostHeap,
        staged_here: Option<(u32, u32)>,
        compute: bool,
        place: (u8, u32, u8),
        kind: ResourceType,
        in_bundle: bool,
        steady: &mut bool,
    ) -> Option<(u32, u32)> {
        if mode() == Mode::Off {
            return None;
        }
        let found = self.native_slot_or(list, host, staged_here, compute, place, kind, in_bundle, steady);
        found.inspect_err(|&why| crate::native::args::lacks(in_bundle, why)).ok()
    }

    #[allow(clippy::too_many_arguments)]
    fn native_slot_or(
        &mut self,
        list: &HostList,
        host: &crate::descriptor::host::HostHeap,
        staged_here: Option<(u32, u32)>,
        compute: bool,
        (slot, entry, encoded_shape): (u8, u32, u8),
        kind: ResourceType,
        in_bundle: bool,
        steady: &mut bool,
    ) -> Result<(u32, u32), Lack> {
        use crate::{descriptor::stage, native::complete, slotwords};
        slotwords::view(host, false).ok_or(Lack::Number)?;
        let (base, slots) = staged_here.ok_or(Lack::Number)?;
        let (index, handle) = self.native_index(compute, slot, entry).ok_or(Lack::Number)?;
        let group = if kind == ResourceType::Uav { 1 } else { 0 };
        let raw = encoded_shape & 0x3F == 11;
        // Bytes of the graphics heap read raw: where they lie is all there is to know, whether or
        // not a list can name them by their place (those on 16 bytes alone).
        if raw && group == 0 && in_graphics_heap(slotwords::place(index)) {
            return self.native_raw(list, host, index, in_bundle).ok_or(Lack::Ready);
        }
        let e = slotwords::entry(host, index, handle, stage::moved(), &self.live).ok_or(Lack::Number)?;
        let nothing = |s: &mut Self| {
            let slot = s.null_view_of_shape(s.view_heap_key(), host, encoded_shape, kind);
            slot.map(|slot| (slot, 0)).ok_or(Lack::Ready)
        };
        match e.kind {
            slotwords::VIEW => {}
            // The engine filled it with no view: one of nothing, of the shape declared.
            slotwords::NULL => return nothing(self),
            slotwords::BYTES => return Err(Lack::Bytes),
            slotwords::CONSTANTS | slotwords::ELSEWHERE | slotwords::PIECE => return Err(Lack::Constants),
            slotwords::NULL_CONSTANTS => return Err(Lack::Nothing),
            _ => return Err(Lack::Made),
        }
        let shape = if group == 1 { (encoded_shape & 0x3F) | crate::descriptor::host::UAV_SHAPE } else { encoded_shape & 0x7F };
        let (shown, shift) = host.slot_meta(e.word);
        match fitting(shape, shown, self.flags.array_views) {
            Fit::Same if e.group != group => return Err(Lack::Made),
            Fit::Same => {}
            Fit::Other => return nothing(self),
            Fit::Remade(why) => return Err(why),
        }
        // (Raw bytes of per-frame memory the old way shows through a view of its own.)
        if raw && e.framed {
            return Err(Lack::Framed);
        }
        let bias = if raw { u32::from(shift) } else { 0 };
        if mode() == Mode::Check {
            // (Made ready by the old way, which follows.)
            return Ok((e.word, bias));
        }
        if e.framed {
            return self.native_hold(list, Who::TableSrv).then_some((e.word, bias)).ok_or(Lack::Ready);
        }
        let n = stage::numbered_in(base, slots, e.word).ok_or(Lack::Number)?;
        if e.settled && group == 0 && complete::mode() == complete::Mode::Check {
            complete::checked(slotwords::entry_checked(host, index, handle, &e));
        }
        if self.nothing_to_tell(list, kind, &e, n) {
            // (A write has to be looked at again at the next bind, as before.)
            *steady &= group == 0;
            return Ok((e.word, bias));
        }
        let ready = |s: &mut Self| s.seen.named.test(n) && s.seen.ready(list, n, kind, e.texture).is_some();
        if !ready(self) {
            if !self.make_ready(list, kind, e.word, n, handle) {
                return Err(Lack::Ready);
            }
            *steady &= ready(self);
        }
        Ok((e.word, bias))
    }

    /// The bound view heap, as the caches of slots name it.
    fn view_heap_key(&self) -> usize {
        std::ptr::from_ref(crate::descriptor::heap(self.heaps[0] as This)) as usize
    }

    /// The raw view of the graphics heap's bytes entry `index` is of, found or
    /// made as [`State::promoted_table_view_slot`] does, from the address its
    /// fill kept.
    fn native_raw(
        &mut self,
        list: &HostList,
        host: &crate::descriptor::host::HostHeap,
        index: u32,
        in_bundle: bool,
    ) -> Option<(u32, u32)> {
        let Place::At(at) = crate::slotwords::place(index)? else { return None };
        if !at.buffer || at.piece.is_some() {
            return None;
        }
        let address = at.address()?;
        let heap_key = self.view_heap_key();
        let key = (heap_key, address, at.len);
        if let Some(found) = self.fed_table_srv_cache.get(key, in_bundle) {
            return Some(found);
        }
        let copy = crate::heapfeed::copy_holding(address, u64::from(at.len))?;
        let (from, len, bias) = raw_range(copy.offset(address), copy.left(address), at.len)?;
        hold_fed_once(&mut self.fed_held, list, copy, address, len, Who::TableSrv);
        let slot = self.single(heap_key, host)?;
        self.write_raw_srv(host, slot, &copy.buffer, copy.direct_lease(), from, len, in_bundle);
        self.fed_table_srv_cache.insert(key, slot, bias, in_bundle);
        Some((slot, bias))
    }

    /// A bundle with its entries' views by number; only those without one are
    /// found in the records, each for itself.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn native_bundle(
        &mut self,
        list: &HostList,
        host: &crate::descriptor::host::HostHeap,
        heap: &crate::descriptor::Heap,
        staged_here: Option<(u32, u32)>,
        compute: bool,
        bundle: &crate::pipeline::host::BundlePlan,
        kind: ResourceType,
        shifts_out: &mut u32,
        steady_out: &mut bool,
    ) -> Option<u32> {
        let mut others = 0;
        let first = self.native_run(list, host, staged_here, compute, bundle, kind, shifts_out, steady_out, Some((heap, &mut others)));
        took(Kind::Bundles, first.is_some() && others == 0);
        crate::native::args::entries(bundle.entries.len() as u64, others);
        first
    }

    /// Consecutive slots for a bundle, each entry's view by the number its
    /// fill knew; a set met before is found again by those numbers. An entry
    /// without one is found the old way, and counted, with the heap `old`
    /// names; without it the bundle is refused.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn native_run(
        &mut self,
        list: &HostList,
        host: &crate::descriptor::host::HostHeap,
        staged_here: Option<(u32, u32)>,
        compute: bool,
        bundle: &crate::pipeline::host::BundlePlan,
        kind: ResourceType,
        shifts_out: &mut u32,
        steady_out: &mut bool,
        mut old: Option<(&crate::descriptor::Heap, &mut u64)>,
    ) -> Option<u32> {
        use crate::native::bundles;
        let at_fill = if bundles::mode() == bundles::Mode::Off { None } else { self.row_at_fill(list, compute, bundle, kind) };
        if let Some((first, shifts)) = at_fill
            && bundles::mode() == bundles::Mode::On
        {
            *shifts_out |= shifts;
            return Some(first);
        }
        let heap_key = self.view_heap_key();
        let mut inline: BundleSlots = [0; BUNDLE_INLINE];
        let mut wide = Vec::new();
        let slots = bundle_slots(bundle.count, &mut inline, &mut wide);
        let (mut shifts, mut steady) = (0, true);
        let all = resolve_bundle_entries(bundle, slots, &mut shifts, &mut steady, |slot, entry, shape, steady| {
            if let Some(found) = self.native_slot(list, host, staged_here, compute, (slot, entry, shape), kind, true, steady) {
                return Some(found);
            }
            let (heap, others) = old.as_mut()?;
            **others += 1;
            self.promoted_table_view_slot(
                list, host, heap, heap_key, staged_here, compute, slot, entry, shape, kind, true, None, &mut false, steady,
            )
        });
        if let Some((first, theirs)) = at_fill.filter(|_| all) {
            let bytes = |table: u8, k: u32| match self.native_place(compute, table, k) {
                Some(Place::At(at)) if in_graphics_heap(Some(Place::At(at))) => Some((at.address()?, at.len)),
                _ => None,
            };
            row_checked(host, bundle, (first, theirs), slots, shifts, bytes);
        }
        let first = if all { self.bundle_of(host, heap_key, kind, slots) } else { None };
        if first.is_some() {
            *shifts_out |= shifts;
            *steady_out &= steady;
        }
        first
    }

    /// The row of `bundle` as its table's fill made it (`crate::native::bundles`): its
    /// first slot and the shifts of the stage. Where there is none, later fills of the
    /// layout are told to make it.
    fn row_at_fill(
        &mut self,
        list: &HostList,
        compute: bool,
        bundle: &crate::pipeline::host::BundlePlan,
        kind: ResourceType,
    ) -> Option<(u32, u32)> {
        use crate::native::bundles::{self, Not};
        let found = match bundles::row_of(bundle).filter(|_| kind == ResourceType::Srv) {
            None => Err(Not::Kind),
            Some((row, slot)) => {
                let (index, table) = self.native_index(compute, slot, 0)?;
                let found = crate::slotwords::row_at(index, crate::descriptor::stage::moved(), row.id);
                if found == Err(Not::Made) {
                    let at = self.table_slots[usize::from(compute)].get(usize::from(slot)).filter(|s| s.table == table);
                    let layout = match at.map_or(Described::None, |s| s.described) {
                        Described::Transient(layout) => layout,
                        Described::Persistent(i) => crate::tablefill::persistent_layout(i),
                        Described::None => 0,
                    };
                    bundles::wants().add(layout, row);
                }
                found
            }
        };
        bundles::bound(found.map(|_| ()));
        // (A view of it may be of the graphics heap, which the list holds once.)
        found.ok().filter(|_| self.native_hold(list, Who::TableSrv))
    }

    /// With the check, before a bundle is bound as before: each entry's slot
    /// beside the one the old way finds for it. (Not the bundle's first slot:
    /// the same views may have been copied elsewhere too.)
    #[allow(clippy::too_many_arguments)]
    pub(super) fn check_bundle(
        &mut self,
        list: &HostList,
        host: &crate::descriptor::host::HostHeap,
        heap: &crate::descriptor::Heap,
        heap_key: usize,
        staged_here: Option<(u32, u32)>,
        compute: bool,
        bundle: &crate::pipeline::host::BundlePlan,
        kind: ResourceType,
    ) {
        let pack = |(slot, bias): (u32, u32)| u64::from(bias) << 32 | u64::from(slot);
        let mut missing = false;
        for &(at, _, slot, entry, shape) in &bundle.entries {
            let native = self.native_slot(list, host, staged_here, compute, (slot, entry, shape), kind, true, &mut true);
            let Some(native) = native else {
                missing = true;
                continue;
            };
            let Some(old) = self.promoted_table_view_slot(
                list, host, heap, heap_key, staged_here, compute, slot, entry, shape, kind, true, None, &mut false, &mut true,
            ) else {
                return;
            };
            if !same_view(native, old, crate::descriptor::stage::same_framed) {
                crate::native::args::compared(Kind::Bundles, Some(pack(native)), pack(old), || {
                    format!("register {at} of {}, table {slot} entry {entry} shape {shape:#x}", bundle.count)
                });
                return;
            }
        }
        took(Kind::Bundles, !missing);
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

/// Whether a fill knew an entry as a buffer's bytes in the graphics heap: its
/// record carries them, and the old way shows them through a view of its own.
fn in_graphics_heap(place: Option<Place>) -> bool {
    matches!(place, Some(Place::At(at)) if at.buffer && at.piece.is_none())
}

/// The tables of a stage whose lists are bound by number, and the entries it
/// reads that have none.
#[derive(Default)]
pub(super) struct OwnLists {
    /// Root slot, first slot of the twin, entries the stage may read.
    tables: smallvec::SmallVec<[(u8, u32, u32); 4]>,
    others: smallvec::SmallVec<[Unnumbered; 8]>,
}

struct Unnumbered {
    table: usize,
    k: u32,
    handle: u64,
    /// As the twin has them.
    group: u32,
    kind: usize,
    /// The shader takes the entry's word as a view's slot alone.
    as_slot: bool,
    /// What the bytes of its constants stand under: the fill, or the writes
    /// into a table that stays.
    stands: u64,
}

impl OwnLists {
    pub(super) fn table(&mut self, slot: u8, first: u32, entries: u32) {
        self.tables.push((slot, first, entries));
    }

    /// The stage reads entry `k` of the last table.
    pub(super) fn reads(&mut self, k: u32) {
        if let Some(t) = self.tables.last_mut() {
            t.2 = t.2.max(k + 1);
        }
    }

    pub(super) fn without(&mut self, k: u32, handle: u64, group: u32, kind: usize, as_slot: bool, stands: u64) {
        self.others.push(Unnumbered { table: self.tables.len() - 1, k, handle, group, kind, as_slot, stands });
    }

    pub(super) fn needed(&self) -> bool {
        !self.others.is_empty()
    }

    /// The tables' numbers one behind the other, by `number`, into `words`:
    /// where each table's begin.
    fn fill(&self, words: &mut Vec<u32>, number: impl Fn(u32) -> u32) -> smallvec::SmallVec<[usize; 4]> {
        words.clear();
        let lay = |&(_, first, entries): &(u8, u32, u32)| {
            let start = words.len();
            words.extend((first..first + entries).map(&number));
            start
        };
        self.tables.iter().map(lay).collect()
    }
}

/// Slots of constants that are copied, for one host list: while their fill
/// stands, its bytes are not copied again.
#[derive(Default)]
pub(super) struct Copied {
    of: (u64, u64, u64),
    words: crate::host::FastMap<(u64, u64), u32>,
}

/// How a view of shape `shown` serves where `shape` is declared, as
/// [`State::promoted_table_view_slot`] takes it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Fit {
    Same,
    /// It is made once more in the shape declared.
    Remade(Lack),
    /// It does not: a view of nothing is bound.
    Other,
}

fn fitting(shape: u8, shown: u8, arrays: bool) -> Fit {
    const UAV: u8 = crate::descriptor::host::UAV_SHAPE;
    match (shape, shown) {
        (a, b) if a == b => Fit::Same,
        (_, 0) => Fit::Remade(Lack::Made),
        (7, 2) | (0x47, 0x42) if arrays => Fit::Remade(Lack::Array),
        (11, 10) => Fit::Remade(Lack::Typed),
        (a, b) if a == UAV | 11 && b == UAV | 10 => Fit::Remade(Lack::Typed),
        _ => Fit::Other,
    }
}

/// Whether a view of the memory `from..to` begins at `at` and has its `len` bytes.
fn same_bytes((from, to): (u64, u64), (at, len): (u64, u32)) -> bool {
    from == at && to.saturating_sub(from) >= u64::from(len)
}

/// With the check: the row at `first`, and its shifts, beside the slots a look at each
/// entry found.
fn row_checked(
    host: &crate::descriptor::host::HostHeap,
    bundle: &crate::pipeline::host::BundlePlan,
    (first, theirs): (u32, u32),
    slots: &[u32],
    shifts: u32,
    bytes: impl Fn(u8, u32) -> Option<(u64, u32)>,
) {
    use crate::descriptor::stage;
    use crate::native::bundles;
    for &(at, _, table, k, shape) in &bundle.entries {
        let found = slots[usize::from(at)];
        let source = bundles::source(first, at);
        // Raw bytes of per-frame memory have a slot of each list's own: their memory is compared
        // (the slot's own shift is not: a list keeps it beside, and the stage's shifts are below).
        // So has a view of nothing, by shape.
        let same = |s: u32| {
            s == found
                || stage::same_framed(s, found)
                || match (stage::memory_shown(s), bytes(table, k)) {
                    (Some(shown), Some(asked)) => same_bytes(shown, asked),
                    (None, _) => !stage::in_region(s) && !stage::in_region(found) && host.slot_meta(s) == host.slot_meta(found),
                    _ => false,
                }
        };
        let differs = !source.is_some_and(same) || theirs != shifts;
        bundles::checked(differs.then(|| {
            format!("register {at} at {first:#x}, table {table} entry {k} shape {shape:#x}: from {source:x?}, now {found:#x}, memory {:x?} {:x?}, shifts {theirs:#x} {shifts:#x}",
                source.and_then(stage::memory_shown), bytes(table, k))
        }));
    }
}

/// A raw view of `len` bytes at `offset` of a buffer that has `left` from
/// there on: from the 16 bytes below; its offset, its bytes and how many the
/// shader adds.
fn raw_range(offset: u64, left: u64, len: u32) -> Option<(u64, u64, u32)> {
    let bias = offset & 15;
    let len = left.min(u64::from(len));
    (len > 0).then_some((offset - bias, len + bias, bias as u32))
}

/// Whether two slots, each with the bytes its view begins early, show the
/// same: the same slot, or a thread's own one of the same per-frame view.
fn same_view(a: (u32, u32), b: (u32, u32), same_framed: impl Fn(u32, u32) -> bool) -> bool {
    a.1 == b.1 && (a.0 == b.0 || same_framed(a.0, b.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_check_of_raw_bytes_goes_by_their_memory() {
        assert!(same_bytes((0x1008, 0x1048), (0x1008, 64)));
        assert!(!same_bytes((0x1000, 0x1048), (0x1008, 64)), "another place, whatever the shift");
        assert!(!same_bytes((0x1008, 0x1028), (0x1008, 64)), "too few bytes");
    }

    #[test]
    fn a_raw_view_begins_on_16_bytes_and_ends_with_its_buffer() {
        assert_eq!(raw_range(0x120, 0x1000, 64), Some((0x120, 64, 0)));
        assert_eq!(raw_range(0x12C, 0x1000, 64), Some((0x120, 76, 12)));
        assert_eq!(raw_range(0x12C, 20, 64), Some((0x120, 32, 12)), "no further than the buffer");
        assert_eq!(raw_range(0x120, 0, 64), None);
    }

    #[test]
    fn a_view_of_another_shape_is_remade_or_read_as_nothing() {
        const UAV: u8 = crate::descriptor::host::UAV_SHAPE;
        assert_eq!(UAV, 0x40, "the array shapes above are written with it");
        assert_eq!([fitting(2, 2, true), fitting(UAV | 2, UAV | 2, true)], [Fit::Same; 2]);
        assert_eq!([fitting(7, 2, true), fitting(UAV | 7, UAV | 2, true)], [Fit::Remade(Lack::Array); 2]);
        assert_eq!([fitting(7, 2, false), fitting(2, 7, true)], [Fit::Other; 2], "no array is taken for one slice");
        assert_eq!([fitting(11, 10, true), fitting(UAV | 11, UAV | 10, true)], [Fit::Remade(Lack::Typed); 2]);
        assert_eq!([fitting(2, UAV | 2, true), fitting(UAV | 2, 2, true)], [Fit::Other; 2], "read and written apart");
        assert_eq!(fitting(2, 0, true), Fit::Remade(Lack::Made), "what it shows is not known");
    }

    #[test]
    fn a_stages_own_lists_hold_every_entry_it_reads() {
        let mut own = OwnLists::default();
        own.table(3, 100, 2);
        own.reads(1);
        assert!(!own.needed());
        own.table(5, 400, 1);
        own.reads(4);
        own.without(4, 0x80, 2, 7, false, 1);
        assert!(own.needed());
        let mut words = vec![9; 40];
        let starts = own.fill(&mut words, |i| i);
        assert_eq!(starts[..], [0, 2]);
        assert_eq!(words, [100, 101, 400, 401, 402, 403, 404], "one picked by a constant lies past those named");
        let o = &own.others[0];
        assert_eq!(words[starts[o.table] + o.k as usize], 404);
    }

    #[test]
    fn only_a_buffers_bytes_in_the_graphics_heap_are_shown_from_their_place() {
        let at = crate::native::args::At { va: 0x1_0004, len: 60, constants: false, buffer: true, piece: None };
        assert!(in_graphics_heap(Some(Place::At(at))), "off 16 bytes too");
        for place in [None, Some(Place::Nothing)] {
            assert!(!in_graphics_heap(place));
        }
        let streamed = crate::native::args::At { piece: Some(3), ..at };
        let constants = crate::native::args::At { buffer: false, constants: true, ..at };
        assert!(!in_graphics_heap(Some(Place::At(streamed))) && !in_graphics_heap(Some(Place::At(constants))));
    }

    #[test]
    fn slots_are_the_same_by_what_they_show() {
        let framed = |a: u32, b: u32| (a, b) == (7, 9);
        assert!(same_view((5, 4), (5, 4), framed));
        assert!(same_view((7, 4), (9, 4), framed), "another thread's slot of the same view");
        assert!(!same_view((7, 4), (9, 0), framed), "it begins elsewhere");
        assert!(!same_view((7, 4), (8, 4), framed));
    }

    /// A set of slots bound before is the same run of copies, whichever way
    /// its slots were found.
    #[test]
    fn a_bundle_is_found_again_by_its_slots() {
        let mut state = State::default();
        let slots = [3, 9, 12];
        let mut copies = 0;
        for _ in 0..3 {
            let first = state.finish_bundle(&slots, 7, ResourceType::Srv, |_, s| {
                assert_eq!(s, slots);
                copies += 1;
                Some(40)
            });
            assert_eq!(first, Some(40));
        }
        assert_eq!(copies, 1);
        let other = state.finish_bundle(&slots, 7, ResourceType::Uav, |_, _| Some(50));
        assert_eq!(other, Some(50), "views to write are no views to read");
    }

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
