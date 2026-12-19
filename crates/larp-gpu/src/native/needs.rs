//! What a dispatch asks of whoever records it: the kinds of root arguments its
//! program takes, counted by dispatches (`LARP_NATIVE_COMPUTE=packet`).
//!
//! A packet can be recorded with no look at the console's descriptors where
//! every kind its program takes has a native source. This says how far that
//! reaches, and which kind to see to next.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Instant;

use larp_shader::emit::{SLOT_MEMORY, SLOT_SHIFTS, SLOT_STRIDES, SLOT_TABLES, sites};

use crate::pipeline::host::Stage;

/// One bit a kind, named in [`NAMES`] in the same order.
pub(crate) type Needs = u32;
const NAMES: [&str; 14] = [
    "table lists",
    "constants of a table",
    "raw views of a table by address",
    "texture views of a table",
    "a bundle of views",
    "unordered views of a table",
    "samplers",
    "root constants views",
    "root buffers",
    "root unordered buffers",
    "memory by address",
    "ray tracing structures",
    "buffers picked by index",
    "a replacement",
];

/// What `stage` takes.
pub(crate) fn of(stage: &Stage) -> Needs {
    let title = |slot: u8| slot < sites::SLOT_RTAS && ![SLOT_MEMORY, SLOT_TABLES, SLOT_STRIDES, SLOT_SHIFTS].contains(&slot);
    let reads = |slot: u8| stage.root_srvs.iter().any(|s| s.0 == slot);
    [
        stage.plan.lists,
        !stage.promoted_cbvs.is_empty(),
        !stage.promoted_srvs.is_empty(),
        !stage.promoted_table_srvs.is_empty(),
        stage.promoted_bundle.is_some() || stage.promoted_uav_bundle.is_some(),
        !stage.promoted_table_uavs.is_empty(),
        !stage.promoted_samplers.is_empty(),
        !stage.root_cbvs.is_empty(),
        stage.root_srvs.iter().any(|s| title(s.0)),
        stage.root_uavs.iter().any(|s| title(s.0)),
        stage.plan.memory,
        stage.plan.structures || stage.heap_structures,
        reads(SLOT_STRIDES),
        stage.translated().replaced,
    ]
    .iter()
    .enumerate()
    .fold(0, |all, (i, &is)| all | u32::from(is) << i)
}

fn text(needs: Needs) -> String {
    let names: Vec<_> = NAMES.iter().enumerate().filter(|(i, _)| needs & 1 << i != 0).map(|(_, n)| *n).collect();
    if names.is_empty() { "nothing".into() } else { names.join(" + ") }
}

struct Seen {
    since: Option<Instant>,
    /// Dispatches by what they need.
    by: BTreeMap<Needs, u64>,
}
static SEEN: Mutex<Seen> = Mutex::new(Seen { since: None, by: BTreeMap::new() });

thread_local!(static MINE: std::cell::RefCell<(BTreeMap<Needs, u64>, u32)> = const { std::cell::RefCell::new((BTreeMap::new(), 0)) });

/// Whether this dispatch is one of those looked at: one in 64 of a thread's.
/// (The look costs a search of all the program's arguments.)
pub(crate) fn looks() -> bool {
    thread_local!(static N: std::cell::Cell<u32> = const { std::cell::Cell::new(0) });
    let n = N.get();
    N.set(n.wrapping_add(1));
    n % 64 == 0
}

/// A packet of a program that takes `needs` was played. Told to the others
/// now and then.
pub(crate) fn played(needs: Needs) {
    MINE.with_borrow_mut(|(by, n)| {
        *by.entry(needs).or_default() += 1;
        *n += 1;
        if *n >= 16 {
            *n = 0;
            let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
            for (needs, n) in std::mem::take(by) {
                *seen.by.entry(needs).or_default() += n;
            }
        }
    });
}

/// The share of dispatches that take each kind, then the commonest wholes.
fn lines(by: &BTreeMap<Needs, u64>) -> Option<(String, String)> {
    let all: u64 = by.values().sum();
    if all == 0 {
        return None;
    }
    let share = |n: u64| n as f64 * 100.0 / all as f64;
    let mut kinds: Vec<(u64, &str)> = NAMES
        .iter()
        .enumerate()
        .map(|(i, name)| (by.iter().filter(|(needs, _)| **needs & 1 << i != 0).map(|(_, n)| n).sum(), *name))
        .filter(|k| k.0 != 0)
        .collect();
    kinds.sort_by_key(|k| std::cmp::Reverse(k.0));
    let mut wholes: Vec<_> = by.iter().collect();
    wholes.sort_by_key(|w| std::cmp::Reverse(*w.1));
    Some((
        kinds.iter().map(|(n, name)| format!(" [{name}: {:.1}%]", share(*n))).collect(),
        wholes.iter().take(10).map(|(needs, n)| format!(" [{:.1}%: {}]", share(**n), text(**needs))).collect(),
    ))
}

/// Called with the frame line, says it every thirty seconds.
pub(crate) fn report() {
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if seen.by.is_empty() || seen.since.is_some_and(|s| s.elapsed().as_secs() < 30) {
        return;
    }
    seen.since = Some(Instant::now());
    let by = std::mem::take(&mut seen.by);
    drop(seen);
    if let Some((kinds, wholes)) = lines(&by) {
        tracing::info!("native compute, what dispatches take, of {}:{kinds}", by.values().sum::<u64>());
        tracing::info!("native compute, the commonest programs' wholes:{wholes}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares_are_of_dispatches_and_sorted() {
        assert!(lines(&BTreeMap::new()).is_none());
        let (kinds, wholes) = lines(&BTreeMap::from([(0b1001, 3), (0b0001, 1), (0, 4)])).unwrap();
        assert_eq!(kinds, " [table lists: 50.0%] [texture views of a table: 37.5%]");
        assert_eq!(wholes, " [50.0%: nothing] [37.5%: table lists + texture views of a table] [12.5%: table lists]");
    }
}
