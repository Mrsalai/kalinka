//! Tables that need nothing at a bind (`LARP_NATIVE_COMPLETE=1`, with
//! `LARP_NATIVE_ARGS=1`): the fill, which knows every entry, leaves one word for
//! the whole table ([`Whole`], kept by `crate::slotwords` at the table's first
//! slot). A bind compares it and passes the table's place; it looks at no entry.
//!
//! The word says it only where each entry is final by what the engine tells:
//!
//! | Entry | Why a bind has nothing to do | What ends that |
//! |---|---|---|
//! | Nothing, or constants of nothing | Its number is the same for the run | - |
//! | Constants in memory with an address of ours, on 256 bytes | The slot of a view of them where they lie, which holds their buffer for the run | - |
//! | Constants or bytes of the graphics heap | Its one buffer on the card is the only copy, and lives as long as the run | - |
//! | A view to read of a texture or of a buffer in memory of the card's own (`stage::Quick::settled`) | Its slot shows it; layouts are the engine's barriers' (`crate::barriers`); the order against other queues' writes is the engine's fences', and the layer's own copies wait for all that is in the air (`crate::host` `graphics_send`) | A change of what it shows or its release: both move `stage::moved` |
//! | A view of per-frame memory | The slot of the thread's set it was made in | The set's end: the table names the sets its views are in, and a bind asks whether those stand (`stage::set_stands`); another thread's end of a frame is nothing to it |
//!
//! A slot named by a complete table is not given back, nor what it shows let go,
//! while a list is live that may have bound it (`crate::descriptor::stage`, "The
//! order of lists"): the engine's release ends a view at once for new binds and
//! for the card only behind those lists. So no bind holds anything.
//!
//! What a program does not read does not count: the fill leaves beside the word
//! which entries are not final, and a bind holds them against those its stage
//! reads. One of them may have been found since (a view made by another bind).
//!
//! Views of per-frame memory have no slot at their making where a list could name
//! their bytes by place, and a bytes' place off 16 has no such name; one carried
//! in a record ends with its thread's frame. A bind that meets one says so for the
//! layout (`super::wanted` `late`), and later fills find or make it.
//!
//! Everything else goes the way of before, and is counted by what stands in the
//! way: views to write (each use is told to the list, for the order between
//! queues and the copies back), views of memory mirrored from the title's or sent
//! at an unlock, textures another one is written in, constants in memory of the
//! title's, and views nobody has made yet.
//!
//! A view or a bundle's entry bound alone, and an entry of a table that is not
//! complete, go by the same: its number says whether it is settled, and then the
//! list is told nothing of it.
//!
//! `LARP_NATIVE_COMPLETE=check` looks at the entries all the same and compares.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    Off,
    On,
    Check,
}

pub(crate) fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let mode = match std::env::var("LARP_NATIVE_COMPLETE").as_deref().map(str::trim) {
            _ if super::args::mode() != super::args::Mode::On || cfg!(feature = "diagnostics") => Mode::Off,
            Ok("1") => Mode::On,
            Ok("check") => Mode::Check,
            _ => Mode::Off,
        };
        if mode != Mode::Off {
            tracing::info!(?mode, "native tables: one word of the fill's for a whole table");
        }
        mode
    })
}

#[inline]
pub(crate) fn on() -> bool {
    mode() != Mode::Off
}

/// What an entry is at the fill.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Entry {
    /// Nothing, or zeros.
    Nothing,
    /// Constants, or bytes a list names by their place, of the graphics heap.
    Constants,
    Bytes,
    /// A view with a slot; of per-frame memory; `settled` as a bind would find
    /// nothing to do for it.
    View { framed: bool, settled: bool, written: bool },
    /// Constants outside the graphics heap.
    Elsewhere,
    NotMade,
    /// A view of per-frame memory whose set the table does not name.
    Alone,
}

/// Why a table is not complete, or not any more.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(usize)]
pub(crate) enum Not {
    /// No fill has left a word.
    Unknown,
    NotMade,
    Elsewhere,
    Written,
    Unsettled,
    /// A view has moved since.
    Moved,
    SetEnded,
    /// What the stage reads: an entry past the table; halves; bytes as a view.
    Reach,
    Halves,
    AsSlots,
}
const NOTS: [&str; 10] = [
    "no word of a fill",
    "a view not made",
    "constants outside the graphics heap",
    "a view to write",
    "a view with work left at each list",
    "a view moved since",
    "a thread's per-frame views ended",
    "read past its end",
    "halves of a view",
    "bytes read as a view",
];

/// The word of a table.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct Whole {
    pub(crate) entries: u16,
    /// It reads the graphics heap's buffer; it names bytes by their place; it has
    /// views of per-frame memory.
    pub(crate) fed: bool,
    pub(crate) bytes: bool,
    pub(crate) framed: bool,
    /// How many sets its views of per-frame memory are in.
    pub(crate) sets: u8,
    pub(crate) not: Option<Not>,
}

impl Whole {
    /// Another of its entries. Whether it is final.
    pub(crate) fn take(&mut self, e: Entry) -> bool {
        let not = match e {
            Entry::Nothing => None,
            Entry::Constants => {
                self.fed = true;
                None
            }
            Entry::Bytes => {
                (self.fed, self.bytes) = (true, true);
                None
            }
            Entry::View { written: true, .. } => Some(Not::Written),
            Entry::View { framed: true, .. } => {
                (self.fed, self.framed) = (true, true);
                None
            }
            Entry::View { settled: true, .. } => None,
            Entry::View { .. } => Some(Not::Unsettled),
            Entry::Elsewhere => Some(Not::Elsewhere),
            Entry::NotMade => Some(Not::NotMade),
            Entry::Alone => Some(Not::SetEnded),
        };
        self.not = self.not.or(not);
        not.is_none()
    }

    const STAMP: u32 = 40;
    const KNOWN: u64 = 1;

    /// With `moved`, the count of views moved read before the first entry.
    pub(crate) fn pack(self, moved: u64) -> u64 {
        let bit = |is: bool, at: u32| u64::from(is) << at;
        moved << Self::STAMP
            | u64::from(self.sets) << 32
            | u64::from(self.entries) << 16
            | self.not.map_or(0, |n| n as u64 + 1) << 8
            | bit(self.framed, 3)
            | bit(self.bytes, 2)
            | bit(self.fed, 1)
            | Self::KNOWN
    }

    /// Whether `word` was left under the count `moved`.
    pub(crate) fn under(word: u64, moved: u64) -> bool {
        word >> Self::STAMP == moved & 0xFF_FFFF
    }

    /// The table of `word`, if no view has moved since: complete, or why some entry
    /// was not final at the fill (`slotwords::open_now` says whether one a stage
    /// reads is among those, and still is not).
    pub(crate) fn of(word: u64, moved: u64) -> Result<Self, Not> {
        const ALL: [Not; 7] = [Not::Unknown, Not::NotMade, Not::Elsewhere, Not::Written, Not::Unsettled, Not::Moved, Not::SetEnded];
        if word & Self::KNOWN == 0 {
            return Err(Not::Unknown);
        }
        if !Self::under(word, moved) {
            return Err(Not::Moved);
        }
        let not = match word >> 8 & 0xFF {
            0 => None,
            n => Some(ALL.get(n as usize - 1).copied().unwrap_or(Not::Unknown)),
        };
        let bit = |at: u32| word >> at & 1 != 0;
        Ok(Self { entries: (word >> 16) as u16, fed: bit(1), bytes: bit(2), framed: bit(3), sets: (word >> 32) as u8, not })
    }

    /// Whether a stage may read it so: `most` entries from its first on.
    pub(crate) fn serves(&self, most: u32, halves: bool, as_slots: bool) -> Result<(), Not> {
        if halves {
            Err(Not::Halves)
        } else if most > u32::from(self.entries) {
            Err(Not::Reach)
        } else if self.bytes && as_slots {
            Err(Not::AsSlots)
        } else {
            Ok(())
        }
    }
}

/// Tables bound by their word alone; by why not; stages, and those of which
/// every table was; then tables judged again after a view moved.
const DONE: usize = NOTS.len();
const STAGES: usize = DONE + 1;
/// Then entries bound by their own number, with nothing told to the list.
const ALONE: usize = STAGES + 3;
super::tally::tally!(COUNTS, add, ALONE + 1);
static CHECKED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

#[inline]
pub(crate) fn bound(table: Result<(), Not>) {
    add(table.map_or_else(|n| n as usize, |()| DONE), 1);
}

#[inline]
pub(crate) fn stage(whole: bool) {
    add(STAGES, 1);
    if whole {
        add(STAGES + 1, 1);
    }
}

#[inline]
pub(crate) fn alone() {
    add(ALONE, 1);
}

pub(crate) fn judged_again() {
    add(STAGES + 2, 1);
}

/// With the check: an entry of a complete table as a look at it finds it.
pub(crate) fn checked(differs: Option<String>) {
    CHECKED[0].fetch_add(1, Relaxed);
    if let Some(what) = differs
        && CHECKED[1].fetch_add(1, Relaxed) < 32
    {
        tracing::warn!("native tables: an entry of a complete table is not as its fill said: {what}");
    }
}

/// Called with the frame line, says it every thirty seconds.
pub(crate) fn report() {
    static LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    if !on() {
        return;
    }
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.is_some_and(|l| l.elapsed().as_secs() < 30) {
        return;
    }
    *last = Some(std::time::Instant::now());
    let n = COUNTS.each_ref().map(super::tally::take);
    let all: u64 = n[..STAGES].iter().sum();
    let why: String = n.iter().zip(NOTS).filter(|(n, _)| **n != 0).map(|(n, why)| format!(" [{why}: {n}]")).collect();
    let [checked, other] = CHECKED.each_ref().map(|n| n.swap(0, Relaxed));
    let compared = if mode() == Mode::Check { format!("; entries compared {checked}, differ {other}") } else { String::new() };
    tracing::info!(
        "native tables ({:?}): {} of {all} bound by their word alone ({:.1}%), {} of {} stages whole; looked at:{why}; judged again {}; entries settled by their own number {}{compared}",
        mode(),
        n[DONE],
        n[DONE] as f64 * 100.0 / all.max(1) as f64,
        n[STAGES + 1],
        n[STAGES],
        n[STAGES + 2],
        n[ALONE]
    );
    tracing::info!("native tables, the view heap: {}", crate::descriptor::host::slots_said());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(entries: &[Entry]) -> Whole {
        let mut w = Whole { entries: entries.len() as u16, ..Whole::default() };
        entries.iter().for_each(|&e| _ = w.take(e));
        w
    }
    const SETTLED: Entry = Entry::View { framed: false, settled: true, written: false };
    const FRAMED: Entry = Entry::View { framed: true, settled: false, written: false };

    #[test]
    fn one_entry_that_is_not_final_keeps_the_table_from_it() {
        let good = [Entry::Nothing, Entry::Constants, Entry::Bytes, SETTLED, FRAMED];
        assert_eq!(of(&good), Whole { entries: 5, fed: true, bytes: true, framed: true, sets: 0, not: None });
        let bad = [
            (Entry::NotMade, Not::NotMade),
            (Entry::Elsewhere, Not::Elsewhere),
            (Entry::Alone, Not::SetEnded),
            (Entry::View { framed: false, settled: false, written: false }, Not::Unsettled),
            // Written is never settled, whatever it is of.
            (Entry::View { framed: false, settled: true, written: true }, Not::Written),
            (Entry::View { framed: true, settled: false, written: true }, Not::Written),
        ];
        for (entry, why) in bad {
            for at in 0..=good.len() {
                let mut all = good.to_vec();
                all.insert(at, entry);
                let w = of(&all);
                assert_eq!(w.not, Some(why), "{entry:?} at {at}");
                assert_eq!(Whole::of(w.pack(7), 7), Ok(w), "{entry:?} at {at}");
            }
        }
    }

    #[test]
    fn the_word_stands_until_a_view_moves() {
        let w = of(&[SETTLED, Entry::Bytes]);
        let word = w.pack(0x1234_5678);
        assert_eq!(Whole::of(word, 0x1234_5678), Ok(w));
        assert_eq!(Whole::of(word, 0x1234_5679), Err(Not::Moved));
        assert_eq!(Whole::of(0, 0), Err(Not::Unknown), "a fill under way has none");
        for fed in [false, true] {
            for bytes in [false, true] {
                for framed in [false, true] {
                    let w = Whole { entries: u16::MAX, fed, bytes, framed, sets: if framed { u8::MAX } else { 0 }, not: None };
                    assert_eq!(Whole::of(w.pack(u64::MAX), u64::MAX), Ok(w));
                }
            }
        }
    }

    #[test]
    fn a_stage_is_served_only_what_it_can_read() {
        let w = of(&[SETTLED, Entry::Bytes]);
        assert_eq!(w.serves(2, false, false), Ok(()));
        assert_eq!(w.serves(3, false, false), Err(Not::Reach));
        assert_eq!(w.serves(2, true, false), Err(Not::Halves));
        assert_eq!(w.serves(2, false, true), Err(Not::AsSlots));
        assert_eq!(of(&[SETTLED]).serves(1, false, true), Ok(()), "no bytes there to take for a slot");
    }
}
