//! Title memory read when a list is submitted, against what it held when
//! the list was recorded (`LARP_LATE_READS=check`).
//!
//! `HostList::defer_fill` notes an address and copies at the submission.
//! The title may have written there since for the next frame; the upstream
//! project found one such place (hair colours, its #1881). Here the bytes
//! are hashed at both ends, and those that changed are counted by the line
//! that asked. A change is a lead, not a fault by itself: what a title
//! writes between its call and its submission is meant to be seen. The
//! hashing reads everything twice more: for finding faults, not for playing.

use std::collections::HashMap;
use std::panic::Location;
use std::sync::Mutex;

type Caller = &'static Location<'static>;

/// What a deferred fill was asked for, by the fill's destination, which is
/// one list's own until it has run.
struct Asked {
    from: usize,
    len: usize,
    hash: u32,
    by: Caller,
}

const SHARDS: usize = 64;
/// Asked and never run (a list thrown away, a fill done on the card): a
/// shard past this many starts again.
const MOST: usize = 8192;
static ASKED: [Mutex<Option<HashMap<usize, Asked>>>; SHARDS] = [const { Mutex::new(None) }; SHARDS];

#[derive(Default, Clone, Copy)]
struct Seen {
    same: u64,
    changed: u64,
    changed_bytes: u64,
}

static SEEN: Mutex<Vec<(Caller, Seen)>> = Mutex::new(Vec::new());

fn on() -> bool {
    super::mode(super::Switch::LateReads).counts()
}

fn hash(from: *const u8, len: usize) -> u32 {
    thread_local! {
        static BYTES: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    BYTES.with_borrow_mut(|bytes| {
        // (Emptied, so memory that cannot be read counts as zeros.)
        bytes.clear();
        bytes.resize(len, 0);
        crate::host::copy_mapped(bytes.as_mut_ptr(), from, len, false);
        zlib_rs::crc32::crc32(0, bytes)
    })
}

fn shard(to: usize) -> &'static Mutex<Option<HashMap<usize, Asked>>> {
    &ASKED[(to >> 8) % SHARDS]
}

/// A fill of `len` bytes from `from` to `to` was put off to the submission.
pub(crate) fn asked(to: *const u8, from: *const u8, len: usize, by: Caller) {
    if !on() || len == 0 {
        return;
    }
    let asked = Asked { from: from as usize, len, hash: hash(from, len), by };
    note(&mut shard(to as usize).lock().unwrap_or_else(|e| e.into_inner()), to as usize, asked);
}

fn note(shard: &mut Option<HashMap<usize, Asked>>, to: usize, asked: Asked) {
    let shard = shard.get_or_insert_with(HashMap::new);
    if shard.len() >= MOST {
        shard.clear();
    }
    shard.insert(to, asked);
}

/// That fill is about to run.
pub(crate) fn runs(to: *const u8, from: *const u8, len: usize) {
    if !on() || len == 0 {
        return;
    }
    let asked = shard(to as usize).lock().unwrap_or_else(|e| e.into_inner()).as_mut().and_then(|s| s.remove(&(to as usize)));
    let Some(asked) = asked.filter(|a| (a.from, a.len) == (from as usize, len)) else { return };
    let same = hash(from, len) == asked.hash;
    tell(&mut SEEN.lock().unwrap_or_else(|e| e.into_inner()), asked.by, same, len);
}

fn tell(seen: &mut Vec<(Caller, Seen)>, by: Caller, same: bool, len: usize) {
    let at = seen.iter().position(|(c, _)| *c == by).unwrap_or_else(|| {
        seen.push((by, Seen::default()));
        seen.len() - 1
    });
    let seen = &mut seen[at].1;
    if same {
        seen.same += 1;
    } else {
        seen.changed += 1;
        seen.changed_bytes += len as u64;
    }
}

/// By caller, those with the most changes first; since the last line.
pub(super) fn report() {
    if !on() {
        return;
    }
    let seen = std::mem::take(&mut *SEEN.lock().unwrap_or_else(|e| e.into_inner()));
    tracing::info!("title memory read at submission, against its recording:{}", said(seen));
}

fn said(mut seen: Vec<(Caller, Seen)>) -> String {
    seen.sort_by_key(|(_, s)| std::cmp::Reverse((s.changed, s.same)));
    let name = |by: Caller| by.file().rsplit(['/', '\\']).next().unwrap_or_default().to_owned();
    seen.iter()
        .map(|(by, s)| {
            let all = s.same + s.changed;
            format!(" [{}:{} changed {} of {all}, {} bytes]", name(by), by.line(), s.changed, s.changed_bytes)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lines_with_changes_come_first() {
        let (a, b) = (Location::caller(), Location::caller());
        let mut seen = Vec::new();
        tell(&mut seen, a, true, 16);
        // (Two places of one line are two callers.)
        tell(&mut seen, b, false, 32);
        tell(&mut seen, b, true, 32);
        let line = said(seen);
        assert!(line.starts_with(&format!(" [late.rs:{} changed 1 of 2, 32 bytes]", b.line())), "{line}");
        assert_eq!(line.matches('[').count(), 2);
    }

    #[test]
    fn what_never_ran_does_not_pile_up() {
        let mut shard = None;
        for to in 0..MOST + 1 {
            note(&mut shard, to, Asked { from: 0, len: 1, hash: 0, by: Location::caller() });
        }
        assert_eq!(shard.unwrap().len(), 1);
    }

    #[test]
    fn a_hash_follows_the_bytes() {
        let mut bytes = [7u8; 300];
        let before = hash(bytes.as_ptr(), bytes.len());
        assert_eq!(hash(bytes.as_ptr(), bytes.len()), before);
        bytes[299] = 8;
        assert_ne!(hash(bytes.as_ptr(), bytes.len()), before);
    }
}
