//! Bundles of views put together at a table's fill (`LARP_NATIVE_BUNDLES=1`, with
//! `LARP_NATIVE_COMPLETE=1`).
//!
//! A program that reads several views of a table at fixed places gets them as one
//! root table: slots in a row with a copy of each view. A bind looked up each
//! entry, and the row by their slots. Which rows a layout's programs want is known
//! at the first bind of each ([`Wants::add`]); later fills of that layout, which have
//! just found every entry's slot, make the row and leave its place beside the table
//! (`crate::slotwords`). A bind finds the row there and looks at no entry.
//!
//! A row lies in slots of the filling thread's frame (`stage::bundle`), each row of
//! the same views once, and stands as long as that frame's set does and the
//! table's word: no view moved since, and every set it names standing.
//!
//! Not: rows of views to write; of entries from several tables; with an entry that
//! is not final at the fill, or whose view is made again in the shape declared. Those
//! go entry by entry.
//!
//! `LARP_NATIVE_BUNDLES=check` finds each entry all the same and compares.

use std::sync::atomic::{AtomicPtr, AtomicU64, Ordering::{AcqRel, Acquire, Relaxed}};
use std::sync::{Mutex, OnceLock};

use crate::pipeline::host::BundlePlan;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    Off,
    On,
    Check,
}

#[inline]
pub(crate) fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let mode = match std::env::var("LARP_NATIVE_BUNDLES").as_deref().map(str::trim) {
            _ if !super::complete::on() => Mode::Off,
            Ok("1") => Mode::On,
            Ok("check") => Mode::Check,
            _ => Mode::Off,
        };
        if mode != Mode::Off {
            tracing::info!(?mode, "native bundles: put together at the fill");
        }
        mode
    })
}

/// An entry of a row: its place in the row, the place of its shift in the stage's
/// (0xFF: none), its entry of the table, the shape declared.
pub(crate) type Entry = (u8, u8, u32, u8);

/// A row as the fills make it: one for all programs that want the same.
#[derive(PartialEq, Eq, Debug)]
pub(crate) struct Row {
    /// Not 0.
    pub(crate) id: u32,
    pub(crate) count: u8,
    pub(crate) entries: Vec<Entry>,
}

/// The row of `bundle` and the root parameter of its one table.
pub(crate) fn row_of(bundle: &BundlePlan) -> Option<(&'static Row, u8)> {
    *bundle.at_fill.get_or_init(|| {
        let table = bundle.entries.first()?.2;
        if !bundle.entries.iter().all(|e| e.2 == table && e.0 < bundle.count) {
            return None;
        }
        static ROWS: Mutex<Vec<&'static Row>> = Mutex::new(Vec::new());
        let entries: Vec<Entry> = bundle.entries.iter().map(|&(at, shift, _, k, shape)| (at, shift, k, shape)).collect();
        let mut rows = ROWS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&row) = rows.iter().find(|r| r.count == bundle.count && r.entries == entries) {
            return Some((row, table));
        }
        // (As many as the pipelines have different ones, for the run.)
        let row: &'static Row = Box::leak(Box::new(Row { id: rows.len() as u32 + 1, count: bundle.count, entries }));
        rows.push(row);
        Some((row, table))
    })
}

const LAYOUTS: usize = 4096;
/// The rows of one layout, and as many places beside a table.
pub(crate) const ROWS: usize = 8;

struct Wanted {
    layout: AtomicU64,
    rows: [AtomicPtr<Row>; ROWS],
}

pub(crate) struct Wants(Box<[Wanted]>);

impl Wants {
    fn new() -> Self {
        let none = || Wanted { layout: AtomicU64::new(0), rows: [const { AtomicPtr::new(std::ptr::null_mut()) }; ROWS] };
        Wants((0..LAYOUTS).map(|_| none()).collect())
    }

    fn places(layout: u64) -> impl Iterator<Item = usize> {
        let from = (layout.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 52) as usize;
        (0..16).map(move |i| (from + i) % LAYOUTS)
    }

    /// A program reads `row` of tables by `layout`. Whether fills will make it.
    pub(crate) fn add(&self, layout: u64, row: &'static Row) -> bool {
        if layout == 0 {
            return false;
        }
        let new = std::ptr::from_ref(row).cast_mut();
        for at in Self::places(layout) {
            let w = &self.0[at];
            let there = w.layout.compare_exchange(0, layout, AcqRel, Acquire).unwrap_or_else(|l| l);
            if there == 0 || there == layout {
                return w.rows.iter().any(|r| match r.compare_exchange(std::ptr::null_mut(), new, AcqRel, Acquire) {
                    Ok(_) => true,
                    Err(there) => there == new,
                });
            }
        }
        false
    }

    /// The rows of `layout`, each at its place.
    #[inline]
    pub(crate) fn of(&self, layout: u64) -> impl Iterator<Item = &'static Row> {
        let found = Self::places(layout).map(|at| &self.0[at]).find_map(|w| match w.layout.load(Acquire) {
            0 => Some(None),
            l => (l == layout).then_some(Some(w)),
        });
        // SAFETY: rows that were leaked ([`row_of`]).
        found.flatten().into_iter().flat_map(|w| w.rows.iter().map_while(|r| unsafe { r.load(Acquire).as_ref() }))
    }
}

pub(crate) fn wants() -> &'static Wants {
    static ALL: OnceLock<Wants> = OnceLock::new();
    ALL.get_or_init(Wants::new)
}

/// Why a bind found no row.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(usize)]
pub(crate) enum Not {
    /// Of several tables, or to write.
    Kind,
    /// The table's word does not stand.
    Table,
    /// The fill made none.
    Made,
    /// Its thread's frame has ended.
    Ended,
}
const NOTS: [&str; 4] = ["of several tables or to write", "its table moved on", "none made at the fill", "its thread's frame ended"];

const BOUND: usize = NOTS.len();
const FOUND: usize = BOUND + 1;
// Not bound, by why; bound; at fills: found again, made, their slots, left out.
super::tally::tally!(COUNTS, add, FOUND + 4);
static CHECKED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

#[inline]
pub(crate) fn bound(found: Result<(), Not>) {
    add(found.map_or_else(|n| n as usize, |()| BOUND), 1);
}

/// A fill wanted a row of `slots`: none, one found again, or made.
pub(crate) fn at_fill(made: Option<bool>, slots: usize) {
    match made {
        Some(false) => add(FOUND, 1),
        Some(true) => {
            add(FOUND + 1, 1);
            add(FOUND + 2, slots as u64);
        }
        None => add(FOUND + 3, 1),
    }
}

/// With the check: the slots each row was copied from, by its first.
static SOURCES: Mutex<Option<std::collections::HashMap<u32, Vec<u32>>>> = Mutex::new(None);

pub(crate) fn made_of(first: u32, slots: &[u32]) {
    if mode() == Mode::Check {
        SOURCES.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().insert(first, slots.to_vec());
    }
}

pub(crate) fn source(first: u32, at: u8) -> Option<u32> {
    SOURCES.lock().unwrap_or_else(|e| e.into_inner()).as_ref()?.get(&first)?.get(usize::from(at)).copied()
}

pub(crate) fn checked(differs: Option<String>) {
    CHECKED[0].fetch_add(1, Relaxed);
    if let Some(what) = differs
        && CHECKED[1].fetch_add(1, Relaxed) < 32
    {
        tracing::warn!("native bundles: an entry of a row is not as its fill had it: {what}");
    }
}

/// Called with the frame line, says it every thirty seconds.
pub(crate) fn report() {
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    if mode() == Mode::Off {
        return;
    }
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.is_some_and(|l| l.elapsed().as_secs() < 30) {
        return;
    }
    *last = Some(std::time::Instant::now());
    let n = COUNTS.each_ref().map(super::tally::take);
    let all: u64 = n[..=BOUND].iter().sum();
    let why: String = n.iter().zip(NOTS).filter(|(n, _)| **n != 0).map(|(n, why)| format!(" [{why}: {n}]")).collect();
    let [checked, other] = CHECKED.each_ref().map(|n| n.swap(0, Relaxed));
    let compared = if mode() == Mode::Check { format!("; entries compared {checked}, differ {other}") } else { String::new() };
    tracing::info!(
        "native bundles ({:?}): {} of {all} bound as their fill made them ({:.1}%); entry by entry:{why}; at fills: {} made of {} slots, \
         {} found again, {} with an entry that is not final{compared}",
        mode(),
        n[BOUND],
        n[BOUND] as f64 * 100.0 / all.max(1) as f64,
        n[FOUND + 1],
        n[FOUND + 2],
        n[FOUND],
        n[FOUND + 3]
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(param: u32, entries: Vec<(u8, u8, u8, u32, u8)>) -> BundlePlan {
        BundlePlan { at_fill: OnceLock::new(), param, count: 3, entries }
    }

    #[test]
    fn programs_that_want_the_same_row_share_it() {
        let a = plan(3, vec![(0, 0xFF, 1, 70, 2), (2, 15, 1, 71, 11)]);
        let b = plan(9, vec![(0, 0xFF, 4, 70, 2), (2, 15, 4, 71, 11)]);
        let (row, table) = row_of(&a).unwrap();
        assert_eq!((table, row.count, &row.entries[..]), (1, 3, &[(0, 0xFF, 70, 2), (2, 15, 71, 11)][..]));
        let (other, table) = row_of(&b).unwrap();
        assert!(std::ptr::eq(row, other) && table == 4 && row.id != 0);
        assert!(row_of(&plan(3, vec![(0, 0xFF, 1, 70, 2), (2, 15, 2, 71, 11)])).is_none(), "of two tables");
        assert!(row_of(&plan(3, vec![(3, 0xFF, 1, 70, 2)])).is_none(), "past its own end");
        assert!(row_of(&plan(3, vec![])).is_none());
    }

    #[test]
    fn a_layout_keeps_each_row_at_its_place() {
        let rows: Vec<&'static Row> =
            (0..ROWS as u32 + 1).map(|k| row_of(&plan(0, vec![(0, 0xFF, 0, 900 + k, 2)])).unwrap().0).collect();
        let w = Wants::new();
        assert_eq!(w.of(0x1000).count(), 0);
        for (i, &row) in rows[..ROWS].iter().enumerate() {
            assert!(w.add(0x1000, row) && w.add(0x1000, row));
            assert_eq!(w.of(0x1000).map(|r| r.id).collect::<Vec<_>>(), rows[..=i].iter().map(|r| r.id).collect::<Vec<_>>());
        }
        assert!(!w.add(0x1000, rows[ROWS]), "no place left: entry by entry, as before");
        assert!(!w.add(0, rows[0]));
        assert_eq!(w.of(0x2000).count(), 0);
    }
}
