//! The arguments of a whole dispatch at once (`LARP_NATIVE_WHOLE=1`, with
//! `LARP_NATIVE_COMPUTE=packet` and `LARP_NATIVE_ARGS=1`): where every kind the
//! packet's program takes has a native source, all of them are found first and
//! then set. The old way is asked for the single argument that lacks a source,
//! and for no other.
//!
//! It stands inside [`State::bind`], behind what that does for any command:
//! the barriers waiting, the heaps, the root signature and the pipeline with
//! their holds, the order of lists, and the counts a memory's copies stand
//! under. What goes before and after a bind stays the dispatch's own. An
//! argument not to be had at all refuses the dispatch before anything is set, and
//! the bind goes on as before: what was made ready by then is ready for it too.
//!
//! `LARP_NATIVE_WHOLE=check` then binds as before on top and compares: the old
//! way must visit the same parameters and change none of them.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use larp_shader::emit::{SLOT_MEMORY, SLOT_SHIFTS, SLOT_STRIDES, SLOT_TABLES, USER_GROUP_BASE, USER_PROMOTED_SRV_SHIFTS, USER_QUAD_MASK, USER_VIEW_BIAS, USER_ZERO, sites};
use smallvec::SmallVec;

use super::*;
use crate::native::args::{KINDS, Kind, Mode, mode, took_many};

fn way() -> Mode {
    static WAY: OnceLock<Mode> = OnceLock::new();
    *WAY.get_or_init(|| {
        let way = match std::env::var("LARP_NATIVE_WHOLE").as_deref().map(str::trim) {
            // (The checkers of diagnostics builds look at each argument as it is bound.)
            _ if cfg!(feature = "diagnostics") || mode() != Mode::On => Mode::Off,
            Ok("1") => Mode::On,
            Ok("check") => Mode::Check,
            _ => Mode::Off,
        };
        if way != Mode::Off {
            tracing::info!(?way, "native dispatches: the arguments of a packet set at once");
        }
        way
    })
}

/// What the state keeps for it.
#[derive(Default)]
pub(super) struct Whole {
    /// The dispatch being run came as a packet.
    packet: bool,
    /// With the check: what was set, for the end of the bind.
    set: Option<Box<Set>>,
}

/// The arguments of a dispatch, by root parameter.
#[derive(Default)]
struct Set {
    args: SmallVec<[(u32, Arg, u64); 32]>,
    constants: Option<(u32, SmallVec<[u32; 64]>)>,
    /// Of the first 64 words, those that say where a list of this dispatch's own
    /// lies.
    placed: u64,
    /// Of the parameters, those with a copy made anew at each bind.
    fresh: u64,
    /// How many of each kind, for the report: with a source, and without.
    kinds: [[u64; 2]; KINDS],
}

impl Set {
    fn add(&mut self, param: u32, kind: Arg, value: u64) {
        self.args.push((param, kind, value));
    }

    fn count(&mut self, kind: Kind, native: bool) {
        self.kinds[kind as usize][usize::from(!native)] += 1;
    }

    /// `param` gets another value at each bind.
    fn anew(&mut self, param: u32) {
        if param < 64 {
            self.fresh |= 1 << param;
        }
    }
}

/// Why a dispatch was bound as before.
#[derive(Clone, Copy, Debug)]
#[repr(usize)]
enum No {
    Stages,
    Kind,
    Heap,
    Lists,
    Bytes,
    View,
    Bundle,
    Unordered,
    Samplers,
    Constants,
    Root,
    Ours,
}
const WHYS: [&str; 12] = [
    "more than one stage",
    "takes a kind with no source",
    "no view heap",
    "table lists",
    "a buffer by address",
    "a view",
    "a bundle",
    "an unordered view",
    "samplers",
    "constants",
    "a root buffer",
    "a table of the layer's",
];
static WHOLE: AtomicU64 = AtomicU64::new(0);
static LEFT: [AtomicU64; 12] = [const { AtomicU64::new(0) }; 12];
/// Compared, and of those otherwise.
static CHECKED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Whether all of what `stage` takes is of kinds with a native source; which
/// views and constants have one is seen when they are asked for.
fn fits(stage: &crate::pipeline::host::Stage) -> bool {
    let (plan, t) = (&stage.plan, stage.translated());
    !(plan.memory || plan.structures || stage.heap_structures || stage.walks_listed || t.replaced)
        && stage.root_cbvs.is_empty()
        && stage.root_uavs.is_empty()
        && stage.root_srvs.iter().all(|s| ours(s.0) || titles(s.0))
        && t.host.user_data.iter().all(|u| !matches!(u.root, RootType::Other(word) if !counted(word)))
}

/// The layer's own tables, which no descriptor of the title's is read for.
fn ours(slot: u8) -> bool {
    [SLOT_TABLES, SLOT_STRIDES, SLOT_SHIFTS].contains(&slot)
}

/// What the shader adds to its offsets in a view that begins `bias` bytes
/// early, at its place among the stage's (0xFF: it has none).
fn shift(index: u8, bias: u32) -> u32 {
    if index == 0xFF { 0 } else { ((bias >> 2) & 3) << (2 * u32::from(index)) }
}

/// The title's own root buffers, by the address it bound.
fn titles(slot: u8) -> bool {
    slot < sites::SLOT_RTAS && slot != SLOT_MEMORY && !ours(slot)
}

/// Words the host gives a shader without looking at a view of a table.
fn counted(word: u32) -> bool {
    [USER_GROUP_BASE, USER_ZERO, USER_QUAD_MASK, USER_PROMOTED_SRV_SHIFTS, USER_VIEW_BIAS].contains(&word)
}

/// What a bind found out before its stages: the bound view heap, its host
/// side, its key, the staged slots in it, the list and the serial.
pub(super) type Views<'a> =
    Option<(&'a crate::descriptor::Heap, &'a crate::descriptor::host::HostHeap, usize, Option<(u32, u32)>, u64, u64)>;

impl State {
    /// `dispatch` runs what a packet holds.
    pub(crate) fn as_packet<T>(&mut self, dispatch: impl FnOnce(&mut Self) -> T) -> T {
        self.whole.packet = true;
        let result = dispatch(self);
        self.whole.packet = false;
        result
    }

    /// The arguments of a packet's dispatch, all of them set: true, and
    /// nothing is left to bind. Else nothing was set.
    #[inline]
    pub(super) fn whole_dispatch(&mut self, list: &HostList, p: &HostPipeline, views: Views<'_>) -> bool {
        self.whole.set = None;
        if !self.whole.packet || way() == Mode::Off {
            return false;
        }
        let set = match self.whole_set(list, p, views) {
            Ok(set) => set,
            Err(why) => {
                LEFT[why as usize].fetch_add(1, Relaxed);
                return false;
            }
        };
        WHOLE.fetch_add(1, Relaxed);
        if set.kinds[Kind::Lists as usize][0] != 0 {
            crate::slotwords::took_whole();
        }
        for (kind, &n) in set.kinds.iter().enumerate() {
            took_many(kind, n);
        }
        // What was made ready may have written on the card: every argument is set behind it.
        let epochs = (list.id(), list.indirect_epoch(), list.texture_writes(), list.rt_write_epoch());
        self.sent.sync_epochs(true, epochs, p.static_data_params, p.rtas_params);
        for &(param, kind, value) in &set.args {
            // SAFETY: an open list with the root signature set; addresses in memory the list
            // holds, tables in the bound heaps whose slots stand while the list does.
            unsafe { self.sent.set(list, true, param, kind, value) };
        }
        if let Some((param, values)) = &set.constants {
            // SAFETY: an open list; `values` covers the parameter.
            unsafe { self.sent.constants(list, true, *param, values) };
        }
        if way() == Mode::Check {
            self.whole.set = Some(Box::new(set));
            self.sent.visited = 0;
            return false;
        }
        self.sent.finish(list, true);
        true
    }

    fn whole_set(&mut self, list: &HostList, p: &HostPipeline, views: Views<'_>) -> Result<Set, No> {
        let [stage] = &p.stages[..] else { return Err(No::Stages) };
        if !fits(stage) {
            return Err(No::Kind);
        }
        let (t, plan) = (stage.translated(), &stage.plan);
        let mut set = Set::default();
        let mut shifts = 0u32;
        // The order is the bind's: a texture read through a view in another format is looked
        // at before the write of the same dispatch.
        let mut made = std::mem::take(&mut self.scratch.made);
        made.clear();
        let lists = if plan.lists {
            STORES.set(t.stores);
            let lists = self.whole_lists(list, t, plan, views, &mut made);
            STORES.set(true);
            lists.map(Some)
        } else {
            self.sampler_tables(list, &plan.table_used, true);
            Ok(None)
        };
        let values = lists.and_then(|lists| {
            if lists.is_some() {
                set.count(Kind::Lists, true);
            }
            self.whole_views(list, stage, views, &mut set, &mut shifts)?;
            for &(slot, param) in &stage.root_srvs {
                let (kind, value) = match slot {
                    SLOT_TABLES => {
                        if lists.is_some_and(|l| l.1) {
                            set.anew(param);
                        }
                        (Arg::Table, lists.map(|l| l.0))
                    }
                    SLOT_STRIDES => (Arg::Srv, self.heap_buffers(list)),
                    SLOT_SHIFTS => (Arg::Srv, self.view_shifts(list)),
                    slot => {
                        let Some(&Root::View(address, size)) = self.compute.get(usize::from(slot)) else { return Err(No::Root) };
                        let gpu = self.root_srv(list, address, size, plan.biased(slot)).map_err(|_| No::Root)?;
                        (Arg::Srv, gpu.or_else(crate::shadow::zeros))
                    }
                };
                set.add(param, kind, value.ok_or(No::Ours)?);
            }
            let Some((param, dwords)) = stage.user_data else { return Ok(None) };
            let (words, placed) = self.whole_words(t, dwords as usize, shifts, &made)?;
            if lists.is_some_and(|l| l.1) {
                set.placed = placed;
            }
            Ok(Some((param, words)))
        });
        self.scratch.made = made;
        set.constants = values?;
        Ok(set)
    }

    /// The lists of the numbers of the stage's tables, by the view over the
    /// twin (`crate::slotwords`), or over lists of this dispatch's own.
    fn whole_lists(
        &mut self,
        list: &HostList,
        t: &crate::pipeline::Translated,
        plan: &crate::pipeline::host::Plan,
        views: Views<'_>,
        made: &mut Vec<(u8, u32)>,
    ) -> Result<(u64, bool), No> {
        let (heap, host, _, region, ..) = views.ok_or(No::Heap)?;
        let region = region.ok_or(No::Heap)?;
        if !crate::slotwords::binds(true) || crate::slotwords::checks() {
            return Err(No::Lists);
        }
        self.seen.refreshes_now(list);
        self.seen.textures_now(list);
        let moved = crate::descriptor::stage::moved();
        let (view, own) = self.native_lists(list, t, plan, true, (heap, host), region, moved, made).map_err(|_| No::Lists)?;
        Ok((view.ptr, own))
    }

    /// Buffers by address, views, bundles, samplers and constants.
    fn whole_views(
        &mut self,
        list: &HostList,
        stage: &crate::pipeline::host::Stage,
        views: Views<'_>,
        set: &mut Set,
        shifts: &mut u32,
    ) -> Result<(), No> {
        // (Whether a copy stands for the rest of the list matters to the caches alone.)
        let steady = &mut true;
        for &(index, slot, entry, most, param) in &stage.promoted_srvs {
            let native = self.native_srv(list, true, slot, entry, most);
            let (gpu, bias) = match native {
                Some(found) => found,
                None => {
                    let mut stands = true;
                    let old = self.promoted_srv_gpu_with(list, true, slot, entry, most, None, &mut stands);
                    if !stands {
                        set.anew(param);
                    }
                    old.map_err(|_| No::Bytes)?
                }
            };
            *shifts |= shift(index, bias);
            set.add(param, Arg::Srv, gpu);
            set.count(Kind::Bytes, native.is_some());
        }
        if !stage.promoted_table_srvs.is_empty()
            || !stage.promoted_table_uavs.is_empty()
            || stage.promoted_bundle.is_some()
            || stage.promoted_uav_bundle.is_some()
        {
            let (heap, host, heap_key, region, ..) = views.ok_or(No::Heap)?;
            self.seen.textures_now(list);
            // (As the bind does before its first view: what the old way keeps of them.)
            let moved = crate::descriptor::stage::moved();
            self.staged_memo.observe_move(moved);
            self.prepare_table_srv_cache(list.refresh_key(), crate::descriptor::stage::seq(), moved);
            let kinds = [
                (&stage.promoted_table_srvs, &stage.promoted_bundle, ResourceType::Srv, Kind::View, No::View),
                (&stage.promoted_table_uavs, &stage.promoted_uav_bundle, ResourceType::Uav, Kind::Unordered, No::Unordered),
            ];
            for (single, bundle, kind, count, no) in kinds {
                for &(index, slot, entry, shape, param) in single {
                    let native = self.native_view(list, host, region, true, slot, entry, shape, kind, steady);
                    let (found, bias) = match native {
                        Some(found) => found,
                        None => self
                            .promoted_table_view_slot(
                                list, host, heap, heap_key, region, true, slot, entry, shape, kind, false, None, &mut false, steady,
                            )
                            .ok_or(no)?,
                    };
                    *shifts |= shift(index, bias);
                    set.add(param, Arg::Table, host.gpu_handle(found).ptr);
                    set.count(count, native.is_some());
                }
                if let Some(bundle) = bundle {
                    let (mut more, mut others) = (0, 0);
                    let old = Some((heap, &mut others));
                    let first = self.native_run(list, host, region, true, bundle, kind, &mut more, steady, old).ok_or(No::Bundle)?;
                    *shifts |= more;
                    set.add(bundle.param, Arg::Table, host.gpu_handle(first).ptr);
                    set.count(Kind::Bundles, others == 0);
                    crate::native::args::entries(bundle.entries.len() as u64, others);
                }
            }
        }
        for &(slot, first, count, param) in &stage.promoted_samplers {
            let table = self.promoted_sampler_table_gpu(true, slot, first, count).ok_or(No::Samplers)?;
            set.add(param, Arg::Table, table);
        }
        for &(slot, entry, param) in &stage.promoted_cbvs {
            let mut stands = true;
            let native = self.native_constant(list, true, slot, entry, &mut stands);
            let gpu = match native {
                Some(gpu) => gpu,
                None => {
                    self.promoted_cbv_gpu_tracked(list, true, slot, entry, None, &mut stands).map_err(|_| No::Constants)?
                }
            };
            if !stands {
                set.anew(param);
            }
            set.add(param, Arg::Cbv, gpu);
            set.count(Kind::Constants, native.is_some());
        }
        Ok(())
    }

    /// The words of the stage's user data, and which of the first 64 say where
    /// a table's list lies.
    fn whole_words(
        &mut self,
        t: &crate::pipeline::Translated,
        dwords: usize,
        shifts: u32,
        made: &[(u8, u32)],
    ) -> Result<(SmallVec<[u32; 64]>, u64), No> {
        let mut values: SmallVec<[u32; 64]> = smallvec::smallvec![0; dwords];
        let mut placed = 0;
        for u in &t.host.user_data {
            values[u.index as usize] = match u.root {
                RootType::Other(USER_PROMOTED_SRV_SHIFTS) => shifts,
                RootType::Other(USER_VIEW_BIAS) => view_bias(&self.compute, &self.upload_blocks, u.slot, |a| {
                    Ok(self.memo.find_ref(a, 1, Asker::ViewBias)?.map(|s| (s.offset(a) & 15) as u32))
                })
                .map_err(|_| No::Root)?,
                RootType::Other(word) => self.host_word(true, word, u.slot, u.dword, None),
                root => match made.iter().find(|m| root == RootType::Table && m.0 == u.slot) {
                    Some(&(_, offset)) => {
                        placed |= 1u64.checked_shl(u.index as u32).unwrap_or(0);
                        offset
                    }
                    None => self.user_value(true, u.slot, u.root, u.dword),
                },
            };
        }
        Ok((values, placed))
    }

    /// With the check, at the end of a bind that set everything once more the
    /// old way: what it left otherwise.
    pub(super) fn whole_compared(&mut self, p: &HostPipeline) {
        let Some(set) = self.whole.set.take() else { return };
        let words = set.constants.as_ref().map(|(param, _)| {
            let of = self.sent.const_params[1].iter().find(|c| c.0 == *param);
            (*param, of.map_or(&[][..], |c| c.1.words()))
        });
        let now = |param: u32| self.sent.slots[1].get(param as usize).map_or((None, 0), |s| (s.kind, s.value));
        let other = differs(&set, self.sent.visited, now, words.map_or(&[], |w| w.1));
        CHECKED[0].fetch_add(1, Relaxed);
        if let Some(other) = other
            && CHECKED[1].fetch_add(1, Relaxed) < 24
        {
            tracing::warn!("native dispatches: {} bound otherwise as before: {other}", p.name);
        }
    }
}

/// What differs between the arguments `set` and those the old way visited
/// (`visited`, a bit a parameter below 64) and left (`now`, `words`).
fn differs(set: &Set, visited: u64, now: impl Fn(u32) -> (Option<Arg>, u64), words: &[u32]) -> Option<String> {
    let below = set.args.iter().filter(|a| a.0 < 64);
    let ours = below.clone().fold(0u64, |all, a| all | 1 << a.0);
    if ours != visited {
        return Some(format!("parameters {ours:#x} at once, {visited:#x} before"));
    }
    if let Some(&(param, kind, value)) = below.clone().filter(|a| set.fresh & 1 << a.0 == 0).find(|a| now(a.0) != (Some(a.1), a.2)) {
        return Some(format!("parameter {param}: {kind:?} {value:#x} at once, {:x?} before", now(param)));
    }
    let given = set.constants.as_ref().map_or(&[][..], |c| &c.1);
    let compares = |i: usize| i >= 64 || set.placed & 1 << i == 0;
    let same = given.len() == words.len() && given.iter().zip(words).enumerate().all(|(i, (a, b))| a == b || !compares(i));
    (!same).then(|| format!("words {given:x?} at once, {words:x?} before"))
}

/// Called with the frame line's reports, every thirty seconds.
pub(crate) fn report() {
    if way() == Mode::Off {
        return;
    }
    let whole = WHOLE.swap(0, Relaxed);
    let left = LEFT.each_ref().map(|n| n.swap(0, Relaxed));
    let all = whole + left.iter().sum::<u64>();
    if all == 0 {
        return;
    }
    let line: String = left.iter().zip(WHYS).filter(|(n, _)| **n != 0).map(|(n, why)| format!(" [{why}: {n}]")).collect();
    let [checked, other] = CHECKED.each_ref().map(|n| n.swap(0, Relaxed));
    let compared = if way() == Mode::Check { format!("; compared {checked}, differ {other}") } else { String::new() };
    tracing::info!(
        "native dispatches ({:?}): set at once {whole} of {all} ({:.1}%); as before:{line}{compared}",
        way(),
        whole as f64 * 100.0 / all as f64
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_needs_no_look_at_the_titles_memory_fits() {
        use larp_shader::emit::{USER_MEMORY_BASE, USER_VIEW_ADDRESS};
        assert!([SLOT_TABLES, SLOT_STRIDES, SLOT_SHIFTS].into_iter().all(|s| ours(s) && !titles(s)));
        assert!([0, 7].into_iter().all(|s| titles(s) && !ours(s)));
        assert!(![SLOT_MEMORY, sites::SLOT_RTAS].into_iter().any(|s| ours(s) || titles(s)));
        assert!([USER_GROUP_BASE, USER_ZERO, USER_PROMOTED_SRV_SHIFTS, USER_VIEW_BIAS].into_iter().all(counted));
        assert!(![USER_MEMORY_BASE, USER_VIEW_ADDRESS, USER_VIEW_ADDRESS + 1, sites::USER_RTAS].into_iter().any(counted));
    }

    #[test]
    fn a_view_that_begins_early_is_shifted_at_its_place() {
        assert_eq!([shift(0, 12), shift(3, 4), shift(15, 8), shift(2, 0)], [3, 1 << 6, 2 << 30, 0]);
        assert_eq!(shift(0xFF, 12), 0);
    }

    #[test]
    fn the_check_sees_a_parameter_a_value_and_a_word() {
        let mut set = Set::default();
        set.add(2, Arg::Cbv, 0x100);
        set.add(5, Arg::Table, 0x40);
        set.constants = Some((0, SmallVec::from_slice(&[1, 2, 3])));
        let left = |param: u32| match param {
            2 => (Some(Arg::Cbv), 0x100),
            5 => (Some(Arg::Table), 0x40),
            _ => (None, 0),
        };
        assert_eq!(differs(&set, 0b10_0100, left, &[1, 2, 3]), None);
        assert!(differs(&set, 0b110_0100, left, &[1, 2, 3]).unwrap().contains("parameters"), "one was left out");
        let moved = |param| if param == 5 { (Some(Arg::Table), 0x60) } else { left(param) };
        assert!(differs(&set, 0b10_0100, moved, &[1, 2, 3]).unwrap().contains("parameter 5"));
        assert!(differs(&set, 0b10_0100, left, &[1, 9, 3]).unwrap().contains("words"));
        set.fresh = 1 << 5;
        assert_eq!(differs(&set, 0b10_0100, moved, &[1, 2, 3]), None, "a copy made anew lies elsewhere");
        set.placed = 1 << 1;
        assert_eq!(differs(&set, 0b10_0100, moved, &[1, 9, 3]), None, "so does a list of the dispatch's own");
        assert!(differs(&set, 0b10_0100, moved, &[1, 9, 4]).is_some());
        assert!(differs(&set, 0b10_0100, moved, &[1, 9]).is_some());
    }
}
