//! Why an indirect command was not run: what refused it says so on its thread
//! ([`why`]), and the report counts the drops by reason every thirty seconds.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Instant;

/// D3D12's kinds of commands by number.
fn name(kind: u32) -> &'static str {
    match kind {
        0 => "draw",
        1 => "indexed draw",
        2 => "dispatch",
        10 => "mesh dispatch",
        _ => "command of another kind",
    }
}

thread_local!(static WHY: RefCell<Option<String>> = const { RefCell::new(None) });
/// Drops by kind and reason since the last report.
static DROPS: Mutex<(Option<Instant>, BTreeMap<(u32, String), u64>)> = Mutex::new((None, BTreeMap::new()));

/// A command is tried now on this thread.
pub(crate) fn begin() {
    WHY.set(None);
}

/// It is refused as `what`. The first to say so is closest to the cause.
pub(crate) fn why(what: &str) {
    WHY.with_borrow_mut(|w| _ = w.get_or_insert_with(|| what.to_owned()));
}

/// It was dropped: counted, and the reason.
#[cold]
pub(crate) fn dropped(kind: u32) -> String {
    let why = WHY.take().unwrap_or_else(|| "not said".to_owned());
    *DROPS.lock().unwrap_or_else(|e| e.into_inner()).1.entry((kind, why.clone())).or_default() += 1;
    why
}

fn line(drops: &BTreeMap<(u32, String), u64>) -> String {
    drops.iter().map(|((kind, why), n)| format!(" [{}, {why}: {n}]", name(*kind))).collect()
}

/// Called with the frame line, says them every thirty seconds, if any.
pub(crate) fn report() {
    let mut drops = DROPS.lock().unwrap_or_else(|e| e.into_inner());
    if drops.1.is_empty() || drops.0.is_some_and(|s| s.elapsed().as_secs() < 30) {
        return;
    }
    drops.0 = Some(Instant::now());
    let these = std::mem::take(&mut drops.1);
    drop(drops);
    tracing::info!("indirect commands dropped since the last of these lines:{}", line(&these));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_reason_stands_until_the_next_command() {
        begin();
        why("its pipeline");
        why("prepare failed");
        assert_eq!(dropped(10), "its pipeline");
        assert_eq!(dropped(10), "not said", "one reason for one drop");
        why("left over");
        begin();
        assert_eq!(dropped(2), "not said");
        let all = line(&BTreeMap::from([((10, "a".to_owned()), 2), ((2, "b".to_owned()), 1)]));
        assert_eq!(all, " [dispatch, b: 1] [mesh dispatch, a: 2]");
    }
}
