//! What binds still do for the views they read, counted by kind and reason
//! (`LARP_NATIVE_READY=1`, every 30 seconds): the list of what has to be told by
//! the engine before a table can be bound with no look at its entries.
//!
//! A bind makes a view ready for its command (`crate::draw` `readable`). What
//! that does, and where the engine says the same:
//!
//! | Of | What is done | Who knows it |
//! |---|---|---|
//! | A texture the card writes | The list holds it, notes that it reads or writes it, for the order between the host's queues (`crate::host` `Touch`) and the copy back | The engine's barriers name it (`000320E0`, and `04DBF3C0` for a pass's), and the lists that state its first layout |
//! | A texture nothing writes after its upload | The list holds it | Its release (`04FB0460`), once the card is done |
//! | A buffer in memory of ours | The list holds the copy | Its release (`04FAFDB0`) |
//! | A buffer object sent at its unlock | Held, and noted while a lock is open | `04E8ABE0`, its unlock |
//! | A buffer mirrored from title memory | Its range goes up ahead of the list | Nobody: to be gone with native buffers |
//!
//! Each ask is counted with why it came: the list's first use of the view; a
//! use after something its work lasted until has happened (a texture of the
//! list written, a lock opened, a refresh emptied); or every use, as nothing
//! says when it would have to be done again. And with whether it changed
//! anything for the list.
//!
//! The second line says what views and textures are made during a bind, by the
//! functions of the engine that made the view.

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, OnceLock};

use crate::descriptor::View;

#[inline]
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_NATIVE_READY").is_ok_and(|v| v.trim() == "1"))
}

/// What a view is of.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(usize)]
pub(crate) enum Of {
    /// A texture object: one the card writes, or not.
    Written,
    Still,
    Streamed,
    Placed,
    /// Bytes: in the graphics heap, in memory of ours, of a buffer object sent
    /// at its unlock, mirrored from title memory.
    Frame,
    Native,
    Object,
    Mirrored,
    /// Nothing, or no copy of it.
    Nothing,
}
const OF: [&str; 9] = [
    "a texture the card writes",
    "a texture nothing writes",
    "a streamed texture",
    "a placed texture",
    "per-frame bytes",
    "a native buffer",
    "a buffer sent at its unlock",
    "a mirrored buffer",
    "nothing",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(usize)]
pub(crate) enum Reason {
    First,
    Again,
    Always,
}
const REASONS: [&str; 3] = ["first in its list", "after a change", "at every use"];

/// By what, whether it is written, why; asks and those that changed something.
const PLACES: usize = OF.len() * 2 * REASONS.len() * 2;

/// What a stage's entries were when its tables were bound by their numbers.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(usize)]
pub(crate) enum Entry {
    /// No look was needed: nothing, constants or bytes of the graphics heap.
    Number,
    /// A view of per-frame memory, with its set's life to ask for.
    Frame,
    /// Ready by what the list did before.
    Ready,
    Asked,
    /// Found in its record.
    Record,
}
const ENTRIES: [&str; 5] = ["a number alone", "a per-frame view", "ready already", "made ready", "from its record"];
/// The asks; behind them what the entries were; then the stages bound by
/// number, and those whose every entry was a number alone, or that and ready
/// already.
const VISITS: usize = PLACES;
const STAGES: usize = VISITS + ENTRIES.len();
super::tally::tally!(COUNTS, add, STAGES + 3);

thread_local! {
    /// What the last view made ready was of, and whether that changed something.
    static LAST: Cell<Option<(Of, bool)>> = const { Cell::new(None) };
    static BINDING: Cell<bool> = const { Cell::new(false) };
}

fn place(of: Of, written: bool, reason: Reason, changed: bool) -> usize {
    ((of as usize * 2 + usize::from(written)) * REASONS.len() + reason as usize) * 2 + usize::from(changed)
}

/// A view was made ready: what of, and whether the list did not have it so.
#[inline]
pub(crate) fn note(of: impl FnOnce() -> Of, changed: bool) {
    if on() || super::writes::mode() == super::writes::Mode::Check {
        LAST.set(Some((of(), changed)));
    }
}

/// Whether what was last made ready changed something for its list.
pub(crate) fn changed() -> bool {
    LAST.get().is_some_and(|(_, changed)| changed)
}

/// The work for a view numbered in a list is done: `named` before it, and with
/// `lasts` if a later use needs nothing for a while.
#[inline]
pub(crate) fn asked(named: bool, lasts: bool, written: bool) {
    if let Some((of, changed)) = LAST.take() {
        let reason = match (named, lasts) {
            (false, _) => Reason::First,
            (true, true) => Reason::Again,
            (true, false) => Reason::Always,
        };
        add(place(of, written, reason, changed), 1);
    }
}

/// The entries of one stage.
#[derive(Default)]
pub(crate) struct Stage([u32; ENTRIES.len()]);

impl Stage {
    #[inline]
    pub(crate) fn saw(&mut self, entry: Entry) {
        self.0[entry as usize] += 1;
    }

    /// The stage is bound.
    #[inline]
    pub(crate) fn bound(&self) {
        if !on() {
            return;
        }
        for (i, &n) in self.0.iter().enumerate() {
            if n != 0 {
                add(VISITS + i, u64::from(n));
            }
        }
        let of = |e: Entry| self.0[e as usize] != 0;
        let more = of(Entry::Frame) || of(Entry::Asked) || of(Entry::Record);
        add(STAGES, 1);
        if !more {
            add(STAGES + if of(Entry::Ready) { 2 } else { 1 }, 1);
        }
    }
}

/// While it lives, what this thread makes is made at a bind.
pub(crate) struct Binding(bool);

#[inline]
pub(crate) fn binding() -> Binding {
    Binding(on() && !BINDING.replace(true))
}

impl Drop for Binding {
    fn drop(&mut self) {
        if self.0 {
            BINDING.set(false);
        }
    }
}

/// Places in the engine, the innermost first.
type Places = [u32; 3];
/// Of the views made since the start, by their record's words: who made them.
static MAKERS: Mutex<Option<HashMap<u64, Places>>> = Mutex::new(None);
/// Made at a bind: what, and who had made the view.
static LATE: Mutex<BTreeMap<(String, Places), u64>> = Mutex::new(BTreeMap::new());

/// The engine makes a view, whose record has the words `i`, `generation`.
/// (Those of per-frame memory, thousands a frame, are known for what they are.)
pub(crate) fn maker(view: &View, i: u32, generation: u32) {
    if !on() || crate::descriptor::host::buffer_range(view).is_some_and(|(at, len)| crate::heapfeed::holds(at, len)) {
        return;
    }
    let Some(by) = super::texture::asked_by::<3>() else { return };
    let mut makers = MAKERS.lock().unwrap_or_else(|e| e.into_inner());
    let makers = makers.get_or_insert_default();
    if makers.len() < 1 << 20 {
        makers.insert(u64::from(generation) << 32 | u64::from(i), by);
    }
}

/// A host view or texture is made now for the record of `key` (0: not known).
#[cold]
fn late(what: String, key: u64) {
    let by = MAKERS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(&key).copied()).unwrap_or_default();
    let mut late = LATE.lock().unwrap_or_else(|e| e.into_inner());
    if late.len() < 4096 || late.contains_key(&(what.clone(), by)) {
        *late.entry((what, by)).or_default() += 1;
    }
}

/// The host view of `view` is made, for the record of `key`.
pub(crate) fn view_made(view: &View, key: u64) {
    if !BINDING.get() {
        return;
    }
    let what = match view {
        View::Shader(..) if !view.is_buffer() => "a texture's view to read",
        View::Unordered(..) if !view.is_buffer() => "a texture's view to write",
        View::Shader(..) => "a buffer object's view to read",
        View::Unordered(..) => "a buffer object's view to write",
        View::Placed(written, resource, _) if resource[0] == 1 => match crate::descriptor::host::buffer_range(view) {
            Some((at, len)) if crate::heapfeed::holds(at, len) => {
                if *written { "a view of per-frame bytes to write" } else { "a view of per-frame bytes to read" }
            }
            _ if *written => "a placed buffer's view to write",
            _ => "a placed buffer's view to read",
        },
        View::Placed(..) => "a placed texture's view",
        _ => "another view",
    };
    late(what.to_owned(), key);
}

/// The host texture of the title's `texture` is made.
pub(crate) fn texture_made(texture: crate::object::This) {
    if BINDING.get() {
        late(format!("the texture itself, {}", crate::resource::shape(texture)), 0);
    }
}

/// Entries fills found no number for: what, in which group, whether a program of
/// the layout has read it without one.
type Unnumbered = (&'static str, usize, bool);
#[derive(Default)]
struct Met {
    n: u64,
    /// How many records, up to a limit; by which functions, of one in 64.
    records: std::collections::HashSet<u64>,
    by: BTreeMap<Places, u64>,
}
static UNNUMBERED: Mutex<BTreeMap<Unnumbered, Met>> = Mutex::new(BTreeMap::new());

#[cold]
pub(crate) fn unnumbered(r: &crate::descriptor::Record, group: usize, read: bool) {
    const RECORDS: usize = 1 << 16;
    let what = crate::descriptor::stage::why_no_number(r);
    let mut all = UNNUMBERED.lock().unwrap_or_else(|e| e.into_inner());
    let met = all.entry((what, group, read)).or_default();
    if met.n % 64 == 0
        && let Some(by) = super::texture::asked_by::<3>()
    {
        *met.by.entry(by).or_default() += 1;
    }
    met.n += 1;
    if met.records.len() < RECORDS {
        met.records.insert(u64::from(r.generation) << 32 | u64::from(r.i));
    }
}

fn unnumbered_line(all: BTreeMap<Unnumbered, Met>) -> String {
    let mut rows: Vec<_> = all.into_iter().collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.1.n));
    let one = |((what, group, read), met): &(Unnumbered, Met)| {
        let mut by: Vec<_> = met.by.iter().collect();
        by.sort_by_key(|b| std::cmp::Reverse(b.1));
        let by: String = by.iter().take(3).map(|(by, n)| format!(" {by:x?} {n}")).collect();
        let group = ["read", "written", "constants"][(*group).min(2)];
        format!(" [{what}, {group}, {}: {}, {} records; filled by{by}]", if *read { "met by a bind" } else { "not met by a bind" }, met.n, met.records.len())
    };
    rows.iter().take(16).map(one).collect()
}

/// Called with the frame line, says it every thirty seconds.
pub(crate) fn report() {
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    if !on() {
        return;
    }
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.is_some_and(|l| l.elapsed().as_secs() < 30) {
        return;
    }
    *last = Some(std::time::Instant::now());
    let all = COUNTS.each_ref().map(super::tally::take);
    let [stages, numbers, ready] = [0, 1, 2].map(|i| all[STAGES + i]);
    if stages != 0 {
        let visits: String = all[VISITS..].iter().zip(ENTRIES).map(|(n, e)| format!(" [{e}: {n}]")).collect();
        tracing::info!(
            "native readiness: {stages} stages bound by numbers; {numbers} had nothing but numbers, {ready} more only what was \
             ready already; entries:{visits}"
        );
    }
    if let Some(line) = line(&all[..PLACES]) {
        tracing::info!("native readiness, views made ready, and of them those new to the list:{line}");
    }
    let unnumbered = std::mem::take(&mut *UNNUMBERED.lock().unwrap_or_else(|e| e.into_inner()));
    if !unnumbered.is_empty() {
        tracing::info!("native readiness, entries with no number at their fill:{}", unnumbered_line(unnumbered));
    }
    let late = std::mem::take(&mut *LATE.lock().unwrap_or_else(|e| e.into_inner()));
    if !late.is_empty() {
        let mut rows: Vec<_> = late.into_iter().collect();
        rows.sort_by_key(|r| std::cmp::Reverse(r.1));
        let line: String = rows.iter().take(24).map(|((what, by), n)| format!(" [{what}, by {by:x?}: {n}]")).collect();
        tracing::info!("native readiness, made during a bind, {} kinds:{line}", rows.len());
    }
}

fn line(asks: &[u64]) -> Option<String> {
    let mut rows = Vec::new();
    for (of, name) in OF.iter().enumerate() {
        for written in [false, true] {
            for (reason, why) in REASONS.iter().enumerate() {
                let at = ((of * 2 + usize::from(written)) * REASONS.len() + reason) * 2;
                let (same, new) = (asks[at], asks[at + 1]);
                if same + new != 0 {
                    rows.push((same + new, format!(" [{name}, {}, {why}: {}, new {new}]", if written { "written" } else { "read" }, same + new)));
                }
            }
        }
    }
    rows.sort_by_key(|r| std::cmp::Reverse(r.0));
    (!rows.is_empty()).then(|| rows.into_iter().map(|r| r.1).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_and_reason_has_a_place_of_its_own() {
        let ofs = [Of::Written, Of::Still, Of::Streamed, Of::Placed, Of::Frame, Of::Native, Of::Object, Of::Mirrored, Of::Nothing];
        let mut all: Vec<usize> = Vec::new();
        for of in ofs {
            for written in [false, true] {
                for reason in [Reason::First, Reason::Again, Reason::Always] {
                    all.extend([false, true].map(|changed| place(of, written, reason, changed)));
                }
            }
        }
        all.sort_unstable();
        assert_eq!(all, (0..PLACES).collect::<Vec<_>>());
        let mut asks = [0; PLACES];
        assert_eq!(line(&asks), None);
        asks[place(Of::Object, false, Reason::Again, false)] = 5;
        asks[place(Of::Object, false, Reason::Again, true)] = 2;
        asks[place(Of::Written, true, Reason::Always, false)] = 9;
        assert_eq!(
            line(&asks).unwrap(),
            " [a texture the card writes, written, at every use: 9, new 0] [a buffer sent at its unlock, read, after a change: 7, new 2]"
        );
    }
}
