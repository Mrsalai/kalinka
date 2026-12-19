//! Starts an image whose code was moved by a rebuild (`LARP_REBUILT_IMAGE`).
//!
//! Such an image is the original with a second code section behind it: every
//! unit of code (a function, mostly) has a copy there, at an address of its
//! own, and everything in the data that names code names the copies. The old
//! code keeps its bytes, and a map in the image says what went where.
//!
//! Our hooks and patches are written for the addresses and bytes of the
//! original. They are placed in the old code as ever, and before the title
//! starts [`carry_over`] writes every unit they changed into its copy, with
//! what its instructions name seen through the map, and aims our own jumps
//! back into the title's code at the copies. From then on the old code
//! cannot be executed. A call to an address of the original still works: the
//! first one to each place faults, is sent on, and leaves a jump to the copy
//! there for the next. So each place is seen once, and the log says which
//! they are and who called. Only the first byte of each instruction becomes a
//! trap: some of our code reads the numbers in the engine's instructions, and
//! finds them as they were.
//!
//! Some functions the rebuild made ready to be linked: whatever names one of
//! them goes to a jump through a slot in the image's data. [`crate::detour()`]
//! and [`crate::replace`] put our function into the slot and write no code;
//! the engine's is there beside, whole, for who wants to call it. A slot that
//! nobody fills gets the engine's function.
//!
//! And some bytes inside functions the rebuild changed already, as
//! [`crate::patch`] would at every start. It says done if it is asked for
//! exactly that. Where nobody asks, the engine's bytes are put back before the
//! title starts, so a setting that is off stays off.

use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use anyhow::{Context, Result, bail, ensure};
use iced_x86::{Decoder, DecoderOptions, OpKind};
use windows_sys::Win32::Foundation::{EXCEPTION_ACCESS_VIOLATION, EXCEPTION_BREAKPOINT};
use windows_sys::Win32::System::Diagnostics::Debug::{
    AddVectoredExceptionHandler, EXCEPTION_POINTERS, FlushInstructionCache,
};
use windows_sys::Win32::System::Memory::{
    PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_READONLY, PAGE_READWRITE, VirtualProtect,
};
use windows_sys::Win32::System::Threading::{FlushProcessWriteBuffers, GetCurrentProcess};

use crate::PreparedImage;

const SECTION: &str = ".larpmap";
const MAGIC: &[u8; 8] = b"LARPMAP1";
/// With a fourth number for each range: its length now, if its code is
/// another than the original's, or 0.
const WITH_OTHERS: &[u8; 8] = b"LARPMAP2";
/// And in the highest bit of it whether something outside the image may
/// reach the range by the original's address.
const WITH_MARKS: &[u8; 8] = b"LARPMAP3";
/// The same with functions to link behind the ranges: how many, for each its
/// old offset, its entry, its slot and its name's length, with the highest
/// bit set for one call and not a function, then the names.
const WITH_LINKS: &[u8; 8] = b"LARPMAP4";
/// The same with bytes changed inside functions: behind the heads of the links
/// how many, for each its old offset, length, entry and slot (or 0) and its
/// name's length; behind the names of the links the bytes that were, those
/// that are, and the name.
const WITH_CHANGES: &[u8; 8] = b"LARPMAP5";
const REACHED: u32 = 1 << 31;
const CALL: u32 = 1 << 31;
const PAGE: u32 = 0x1000;
/// `jmp [rip+0]`, followed by the address.
const JUMP: [u8; 6] = [0xFF, 0x25, 0, 0, 0, 0];
const EXCEPTION_CONTINUE_EXECUTION: i32 = -1;
const EXCEPTION_CONTINUE_SEARCH: i32 = 0;

/// One unit of code: where it was, its length, where its copy is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Moved {
    old: u32,
    len: u32,
    new: u32,
    /// How long it is now, if the rebuild put other code in its place. Then
    /// only its begin means the same in both.
    other: Option<u32>,
    /// Whether it gets its jump before the title starts: nothing in the image
    /// names it, so something outside does (the scripts their functions), or
    /// the rebuild was told that our code calls it.
    reached: bool,
}

impl Moved {
    fn new_len(&self) -> u32 {
        self.other.unwrap_or(self.len)
    }
}

/// A function to link, or one call: `entry` is a jump through `slot`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Link {
    old: u32,
    call: bool,
    entry: u32,
    slot: u32,
    name: String,
}

/// Bytes that the rebuild changed inside a function, and what its copy would
/// have had there. With a slot they lead to what that holds.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Change {
    old: u32,
    was: Vec<u8>,
    new: Vec<u8>,
    slot: u32,
    name: String,
}

/// Where the code of a rebuilt image went, as offsets in the image.
#[derive(Debug, Clone)]
pub struct Map {
    original: blake3::Hash,
    text: Range<u32>,
    /// By old offset.
    moved: Vec<Moved>,
    /// The same by new offset.
    back: Vec<Moved>,
    /// The functions by old offset, then the calls.
    links: Vec<Link>,
    /// By old offset.
    changes: Vec<Change>,
}

impl Map {
    fn parse(bytes: &[u8]) -> Result<Self> {
        let changed = bytes.starts_with(WITH_CHANGES);
        let linked = changed || bytes.starts_with(WITH_LINKS);
        let marks = linked || bytes.starts_with(WITH_MARKS);
        let others = marks || bytes.starts_with(WITH_OTHERS);
        let magic = if changed { WITH_CHANGES } else if linked { WITH_LINKS } else if marks { WITH_MARKS } else if others { WITH_OTHERS } else { MAGIC };
        let body = bytes.strip_prefix(magic.as_slice()).context("not an address map")?;
        let (hash, body) = body.split_first_chunk::<32>().context("a short address map")?;
        let mut words = body.chunks_exact(4).map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]));
        let mut next = || words.next().context("a short address map");
        let (start, end, count) = (next()?, next()?, next()? as usize);
        ensure!(count <= body.len() / if others { 16 } else { 12 }, "a short address map");
        let moved = (0..count)
            .map(|_| {
                let (old, len, new) = (next()?, next()?, next()?);
                let last = if others { next()? } else { 0 };
                let (len_now, reached) = if marks { (last & !REACHED, last & REACHED != 0) } else { (last, false) };
                let other = Some(len_now).filter(|&len| len != 0);
                Ok(Moved { old, len, new, other, reached })
            })
            .collect::<Result<Vec<_>>>()?;
        let mut links = Vec::new();
        let mut changes = Vec::new();
        if linked {
            let many = next()? as usize;
            let heads = (0..many).map(|_| Ok([next()?, next()?, next()?, next()?])).collect::<Result<Vec<_>>>()?;
            let places = if changed { next()? as usize } else { 0 };
            let more = (0..places).map(|_| Ok([next()?, next()?, next()?, next()?, next()?])).collect::<Result<Vec<_>>>()?;
            let end = 12 + 16 * count + 4 + 16 * many + if changed { 4 + 20 * places } else { 0 };
            let mut names = body.get(end..).context("a short address map")?;
            for [old, entry, slot, len] in heads {
                let (name, rest) = names.split_at_checked((len & !CALL) as usize).context("a short address map")?;
                names = rest;
                links.push(Link { old, call: len & CALL != 0, entry, slot, name: String::from_utf8_lossy(name).into_owned() });
            }
            let known = |l: &Link| {
                let i = moved.partition_point(|m: &Moved| m.old <= l.old).checked_sub(1);
                i.map(|i| moved[i]).is_some_and(|m| if l.call { m.other.is_none() && l.old - m.old + 5 <= m.len } else { l.old == m.old })
            };
            let sorted = links.windows(2).all(|w| (w[0].call, w[0].old) < (w[1].call, w[1].old));
            ensure!(links.iter().all(known) && sorted, "a link to no function");
            for [old, len, _, slot, name] in more {
                let mut take = |len: u32| {
                    let (part, rest) = names.split_at_checked(len as usize).context("a short address map")?;
                    names = rest;
                    Ok::<_, anyhow::Error>(part.to_vec())
                };
                let (was, new) = (take(len)?, take(len)?);
                changes.push(Change { old, was, new, slot, name: String::from_utf8_lossy(&take(name)?).into_owned() });
            }
            let inside = |c: &Change| {
                let i = moved.partition_point(|m: &Moved| m.old <= c.old).checked_sub(1);
                i.map(|i| moved[i]).is_some_and(|m| m.other.is_none() && (c.old - m.old) as usize + c.was.len() <= m.len as usize)
            };
            let apart = changes.windows(2).all(|w| w[0].old as usize + w[0].was.len() <= w[1].old as usize);
            ensure!(changes.iter().all(inside) && apart, "a change that is not inside a function");
        }
        let mut back = moved.clone();
        back.sort_unstable_by_key(|m| m.new);
        let apart = |a: u32, len: u32, b: u32| a.checked_add(len).is_some_and(|end| end <= b);
        let sound = moved.iter().all(|m| m.len != 0 && m.old >= start && apart(m.old, m.len, end) && m.new >= end)
            && moved.windows(2).all(|w| apart(w[0].old, w[0].len, w[1].old))
            && back.windows(2).all(|w| apart(w[0].new, w[0].new_len(), w[1].new));
        ensure!(sound, "the address map's ranges overlap");
        Ok(Self { original: blake3::Hash::from_bytes(*hash), text: start..end, moved, back, links, changes })
    }

    fn unit(&self, rva: u32) -> Option<Moved> {
        let i = self.moved.partition_point(|m| m.old <= rva).checked_sub(1)?;
        Some(self.moved[i]).filter(|m| rva - m.old < m.len)
    }

    fn link(&self, rva: u32, call: bool) -> Option<usize> {
        self.links.binary_search_by_key(&(call, rva), |l| (l.call, l.old)).ok()
    }

    /// Where what names or calls `rva` has to go: a function to link is
    /// entered by its slot.
    fn to_new(&self, rva: u32) -> u32 {
        if let Some(i) = self.link(rva, false) {
            return self.links[i].entry;
        }
        // The inside of a unit with other code is nowhere else.
        let there = self.unit(rva).filter(|m| m.other.is_none() || rva == m.old);
        there.map_or(rva, |m| m.new + (rva - m.old))
    }

    fn to_old(&self, rva: u32) -> u32 {
        if let Some(link) = self.links.iter().find(|l| l.entry == rva && !l.call) {
            return link.old;
        }
        let i = self.back.partition_point(|m| m.new <= rva);
        let found = i.checked_sub(1).map(|i| self.back[i]).filter(|m| rva - m.new < m.new_len());
        found.map_or(rva, |m| if m.other.is_some() { m.old } else { m.old + (rva - m.new) })
    }
}

/// Takes `bytes`, a rebuilt image, in place of the original it was made of,
/// whose hash is `original`: the result goes by the original's hash, for
/// all that is written for that build.
pub fn prepare_rebuilt(bytes: &[u8], original: blake3::Hash) -> Result<PreparedImage> {
    let mut prepared = crate::prepare(bytes)?;
    let section = prepared
        .info
        .sections
        .iter()
        .find(|s| s.name.trim_end_matches('\0') == SECTION)
        .context("the image holds no address map")?;
    let at = section.file_offset as usize;
    let map = Map::parse(bytes.get(at..at + section.virtual_size.min(section.file_size) as usize).context("the address map is cut off")?)?;
    ensure!(map.original == original, "it was made from another executable ({})", map.original.to_hex());
    prepared.file_hash = prepared.original_hash;
    prepared.original_hash = original;
    prepared.rebuilt = Some(map);
    prepared.apart = crate::largepages::Apart::of(bytes, &prepared.info);
    Ok(prepared)
}

struct Live {
    base: usize,
    map: Map,
    /// The old code before any hook of ours.
    before: Mutex<Vec<u8>>,
    started: AtomicBool,
    /// Which pages of the old code hold jumps by now.
    pages: Vec<AtomicBool>,
    filling: Mutex<()>,
    /// For each function to link, whether its slot holds ours.
    linked: Vec<AtomicBool>,
    /// For each change the rebuild made, whether it was asked for.
    asked: Vec<AtomicBool>,
}

static LIVE: OnceLock<Live> = OnceLock::new();
static FAULTS: AtomicU64 = AtomicU64::new(0);
static FILLED: AtomicUsize = AtomicUsize::new(0);
/// Where old code was entered, each place once: the offset, what lay on top of
/// the stack, and whether it has a jump now. And how many there are.
static ENTRIES: [Entry; 8192] = [const { Entry(AtomicUsize::new(0), AtomicUsize::new(0), AtomicBool::new(false)) }; 8192];
static ENTRY_COUNT: AtomicUsize = AtomicUsize::new(0);

struct Entry(AtomicUsize, AtomicUsize, AtomicBool);

impl Entry {
    /// Keeps a place not kept yet. Under the lock of `filling`.
    fn keep(rva: u32, above: usize, jump: bool) {
        let count = ENTRY_COUNT.load(Ordering::Relaxed);
        if count >= ENTRIES.len() || ENTRIES[..count].iter().any(|e| e.0.load(Ordering::Relaxed) == rva as usize) {
            return;
        }
        ENTRIES[count].0.store(rva as usize, Ordering::Relaxed);
        ENTRIES[count].1.store(above, Ordering::Relaxed);
        ENTRIES[count].2.store(jump, Ordering::Relaxed);
        ENTRY_COUNT.store(count + 1, Ordering::Release);
    }
}

impl Live {
    fn old_code(&self) -> &'static [u8] {
        let text = &self.map.text;
        // SAFETY: the code section of the mapped image, always readable.
        unsafe { std::slice::from_raw_parts((self.base + text.start as usize) as *const u8, text.len()) }
    }

    fn rva(&self, address: usize) -> Option<u32> {
        address.checked_sub(self.base).and_then(|rva| u32::try_from(rva).ok())
    }
}

/// The image is mapped and nothing of ours is in it yet but what belongs in
/// both codes.
pub(crate) fn mapped(base: usize, map: &Map) -> Result<()> {
    let pages = map.text.len().div_ceil(PAGE as usize);
    let live = Live {
        base,
        map: map.clone(),
        before: Mutex::new(Vec::new()),
        started: AtomicBool::new(false),
        pages: (0..pages).map(|_| AtomicBool::new(false)).collect(),
        filling: Mutex::new(()),
        linked: map.links.iter().map(|_| AtomicBool::new(false)).collect(),
        asked: map.changes.iter().map(|_| AtomicBool::new(false)).collect(),
    };
    *live.before.lock().unwrap_or_else(|e| e.into_inner()) = live.old_code().to_vec();
    if LIVE.set(live).is_err() {
        bail!("a rebuilt image is mapped already");
    }
    Ok(())
}

/// Where the code at `address`, an address of the original, is now.
pub fn to_new(address: usize) -> usize {
    through(address, Map::to_new)
}

/// The address the original has for the code at `address`: what reports and
/// tables go by.
pub fn to_old(address: usize) -> usize {
    through(address, Map::to_old)
}

/// Links `hook` in the place of the function at `target`, where the rebuilt
/// image has a slot for it, and gives where the engine's own is. `None`: it
/// has none, and a hook has to be written. An error: the slot is taken.
/// Before the title starts.
pub(crate) fn link(target: usize, hook: usize) -> Option<Result<usize>> {
    let live = LIVE.get()?;
    let rva = live.rva(target)?;
    let own = live.base + live.map.unit(rva)?.new as usize;
    put_in_slot(live, live.map.link(rva, false)?, hook).map(|done| done.map(|()| own))
}

/// The same for the one call at `target`, whose callee is none of its
/// business. `false`: it has no slot, and the call has to be written.
pub(crate) fn link_call(target: usize, hook: usize) -> Result<bool> {
    let slot = LIVE.get().and_then(|live| Some((live, live.map.link(live.rva(target)?, true)?)));
    let done = slot.and_then(|(live, i)| put_in_slot(live, i, hook));
    done.map_or(Ok(false), |done| done.map(|()| true))
}

/// Places of the title's code that were written over, each with the source
/// file that asked for it.
static HOOKED: Mutex<Vec<(&'static str, usize)>> = Mutex::new(Vec::new());

/// Notes a place of the title's code that was written over, for the log.
#[track_caller]
pub(crate) fn hooked(target: usize) {
    if LIVE.get().is_some_and(|live| live.rva(target).is_some_and(|rva| live.map.text.contains(&rva))) {
        let by = std::panic::Location::caller().file();
        HOOKED.lock().unwrap_or_else(|e| e.into_inner()).push((by.rsplit(['/', '\\']).next().unwrap_or(by), target));
    }
}

/// Says what was written over all the same, by the file that did it. `written`
/// are the functions whose copy was changed, from the bytes themselves: those
/// no file noted are named too.
fn say_hooked(live: &Live, written: &[u32]) {
    let hooked = HOOKED.lock().unwrap_or_else(|e| e.into_inner());
    let mut by: std::collections::BTreeMap<&str, (Vec<String>, Vec<String>)> = std::collections::BTreeMap::new();
    for &(file, target) in hooked.iter() {
        let Some(rva) = live.rva(target) else { continue };
        let (whole, inside) = by.entry(file).or_default();
        let begin = live.map.unit(rva).is_some_and(|m| m.old == rva);
        let list = if begin { whole } else { inside };
        list.push(format!("{rva:x}"));
    }
    let noted: std::collections::HashSet<u32> =
        hooked.iter().filter_map(|h| live.map.unit(live.rva(h.1)?).map(|m| m.old)).collect();
    let others: Vec<String> = written.iter().filter(|rva| !noted.contains(rva)).map(|rva| format!("{rva:x}")).collect();
    tracing::info!(
        functions_written = written.len(),
        for_moved_arrays = others.len(),
        at = others.join(" "),
        "rebuilt image: functions changed at this start"
    );
    let whole: usize = by.values().map(|b| b.0.len()).sum();
    tracing::info!(functions = whole, places = hooked.len() - whole, "rebuilt image: what is still hooked");
    for (file, (whole, inside)) in by {
        tracing::info!(
            by = file,
            functions = whole.len(),
            places = inside.len(),
            at_functions = whole.join(" "),
            at_places = inside.join(" "),
            "rebuilt image: still hooked"
        );
    }
}

/// Whether the rebuild wrote `new` for `old` at `target` already: then that is
/// asked for now. The other way round it is no more. Bytes at both ends that
/// stay the same say nothing.
pub(crate) fn changed_already(target: usize, old: &[u8], new: &[u8]) -> bool {
    let Some(live) = LIVE.get() else { return false };
    let Some(head) = old.iter().zip(new).position(|(a, b)| a != b) else { return true };
    let tail = old.iter().rev().zip(new.iter().rev()).take_while(|(a, b)| a == b).count();
    let (target, old, new) = (target + head, &old[head..old.len() - tail], &new[head..new.len() - tail]);
    let Some(i) = live.rva(target).and_then(|rva| live.map.changes.binary_search_by_key(&rva, |c| c.old).ok()) else { return false };
    let change = &live.map.changes[i];
    let (made, unmade) = (change.slot == 0 && change.new == new, change.slot == 0 && change.new == old);
    if made || unmade {
        live.asked[i].store(made, Ordering::Release);
    }
    made
}

/// Whether the rebuild made a way at `target`, a call or a jump (`op`) over
/// `len` bytes: then it leads to `to` now.
pub(crate) fn way_already(target: usize, op: u8, len: usize, to: usize) -> Result<bool> {
    let found = LIVE.get().and_then(|live| {
        let i = live.map.changes.binary_search_by_key(&live.rva(target)?, |c| c.old).ok()?;
        let c = &live.map.changes[i];
        (c.slot != 0 && c.new.len() == len && c.new[0] == op).then_some((live, i))
    });
    let Some((live, i)) = found else { return Ok(false) };
    ensure!(!live.asked[i].swap(true, Ordering::AcqRel), "it is taken already");
    // SAFETY: a slot in the mapped image's data; no title code runs yet.
    unsafe { write(live.base + live.map.changes[i].slot as usize, &to.to_le_bytes())? };
    Ok(true)
}

/// Puts the engine's bytes back where the rebuild changed them and nobody
/// asked. Before the hooks are carried over, so one that wrote something else
/// there has the last word.
fn put_back(live: &Live) -> Result<()> {
    let mut back = Vec::new();
    for (c, asked) in live.map.changes.iter().zip(&live.asked) {
        if !asked.load(Ordering::Acquire) {
            // (Not through `to_new`: a linked function's begin is its entry.)
            let unit = live.map.unit(c.old).context("a change in no function")?;
            let at = live.base + (unit.new + c.old - unit.old) as usize;
            // SAFETY: the unit's copy in the mapped image; no title code runs.
            unsafe { write(at, &c.was)? };
            back.push(c.name.as_str());
        }
    }
    if !live.map.changes.is_empty() {
        let made = live.map.changes.len() - back.len();
        tracing::info!(made, put_back = back.len(), names = back.join(", "), "rebuilt image: changes the rebuild made");
    }
    Ok(())
}

fn put_in_slot(live: &Live, i: usize, hook: usize) -> Option<Result<()>> {
    if live.linked[i].swap(true, Ordering::AcqRel) {
        return Some(Err(anyhow::anyhow!("it is linked already")));
    }
    // SAFETY: a slot in the mapped image's data; no title code runs yet.
    Some(unsafe { write(live.base + live.map.links[i].slot as usize, &hook.to_le_bytes()) })
}

/// The source files of ours that belong to a part, for parts whose places the
/// rebuild names `<part>/<place>`.
static PARTS: OnceLock<&'static [(&'static str, &'static [&'static str])]> = OnceLock::new();

/// Says which of our source files belong to which part, before they place
/// anything: for [`say_parts`].
pub fn parts(parts: &'static [(&'static str, &'static [&'static str])]) {
    let _ = PARTS.set(parts);
}

/// How each part went in: without writing over code, or what is missing for
/// that. `LARP_REBUILT_LINKS=<part>,<part>` stops the start if one of these
/// has something left to hooks or to the engine.
fn say_parts(live: &Live) -> Result<()> {
    let wanted = std::env::var("LARP_REBUILT_LINKS").unwrap_or_default();
    let mut wanted: Vec<&str> = wanted.split(',').map(str::trim).filter(|p| !p.is_empty() && *p != "all").collect();
    let mut wrong = Vec::new();
    for (part, files) in PARTS.get().copied().unwrap_or_default() {
        let of_it = |name: &str| name.strip_prefix(part).is_some_and(|rest| rest.starts_with('/'));
        let count = |names: &mut dyn Iterator<Item = (&str, bool)>| {
            let (mut done, mut left) = (0usize, Vec::new());
            names.filter(|n| of_it(n.0)).for_each(|(name, is)| if is { done += 1 } else { left.push(name.to_owned()) });
            (done, left)
        };
        let is = |b: &AtomicBool| b.load(Ordering::Acquire);
        let (linked, mut left) = count(&mut live.map.links.iter().zip(&live.linked).map(|(l, b)| (l.name.as_str(), is(b))));
        let (made, unused) = count(&mut live.map.changes.iter().zip(&live.asked).map(|(c, b)| (c.name.as_str(), is(b))));
        left.extend(unused);
        let hooked = HOOKED.lock().unwrap_or_else(|e| e.into_inner());
        let over: Vec<String> = hooked
            .iter()
            .filter(|h| files.contains(&h.0))
            .map(|h| format!("{} at title+{:#x}", h.0, h.1 - live.base))
            .collect();
        tracing::info!(
            part,
            linked,
            changed_by_the_rebuild = made,
            hooks = over.len(),
            hooks_at = over.join(", "),
            left_to_the_engine = left.len(),
            names = left.join(", "),
            "rebuilt image: part"
        );
        let asked = wanted.contains(part);
        wanted.retain(|w| w != part);
        if asked && linked + made == 0 {
            wrong.push(format!("{part}: the image names nothing of it"));
        } else if asked && over.len() + left.len() != 0 {
            wrong.push(format!("{part}: {} hooks ({}), {} left to the engine ({})", over.len(), over.join(", "), left.len(), left.join(", ")));
        }
    }
    wrong.extend(wanted.iter().map(|w| format!("no part is called {w}")));
    ensure!(wrong.is_empty(), "LARP_REBUILT_LINKS: {}", wrong.join("; "));
    Ok(())
}

/// Gives the slots nobody filled the engine's functions, and says which have
/// ours. `LARP_REBUILT_LINKS=all` stops the start if one was left. `code` is
/// the old code before any hook.
fn settle_links(live: &Live, code: &[u8]) -> Result<()> {
    let (mut ours, mut engine) = (Vec::new(), Vec::new());
    for (link, linked) in live.map.links.iter().zip(&live.linked) {
        if linked.load(Ordering::Acquire) {
            ours.push(link.name.as_str());
            continue;
        }
        engine.push(link.name.as_str());
        let own = if link.call {
            let at = (link.old - live.map.text.start) as usize;
            let distance = code.get(at + 1..at + 5).context("a link to no call")?;
            let distance = u32::from_le_bytes(distance.try_into()?);
            live.map.to_new((link.old + 5).wrapping_add(distance))
        } else {
            live.map.unit(link.old).context("a link to no function")?.new
        };
        let own = live.base + own as usize;
        // SAFETY: as in `link`.
        unsafe { write(live.base + link.slot as usize, &own.to_le_bytes())? };
    }
    if live.map.links.is_empty() {
        return Ok(());
    }
    tracing::info!(linked = ours.len(), names = ours.join(", "), "rebuilt image: functions of ours linked in");
    if !engine.is_empty() {
        tracing::info!(count = engine.len(), names = engine.join(", "), "rebuilt image: the engine's own run where ours could be linked");
        let all = std::env::var("LARP_REBUILT_LINKS").is_ok_and(|v| v == "all");
        ensure!(!all, "LARP_REBUILT_LINKS=all: nothing was linked for {}", engine.join(", "));
    }
    Ok(())
}

fn through(address: usize, way: fn(&Map, u32) -> u32) -> usize {
    LIVE.get().and_then(|live| live.rva(address).map(|rva| live.base + way(&live.map, rva) as usize)).unwrap_or(address)
}

/// For reports: where an address of a rebuilt image lies, and the address as
/// it is. Nothing for other addresses.
pub(crate) fn place(address: usize) -> Option<(&'static str, usize)> {
    let live = LIVE.get()?;
    let rva = live.rva(address)?;
    let map = &live.map;
    let end = map.back.last().map_or(map.text.end, |m| m.new + m.new_len());
    let what = if map.links.iter().any(|l| (l.entry..l.entry + 6).contains(&rva)) {
        "the way to a linked function"
    } else if map.text.contains(&rva) {
        if map.unit(rva).is_some() { "old code" } else { "code that stayed" }
    } else if map.back.first().is_some_and(|m| (m.new..end).contains(&rva)) {
        "moved code"
    } else if rva < end {
        "data"
    } else {
        return None;
    };
    Some((what, rva as usize))
}

/// What a search through the image's code has to look at: the old code alone,
/// with the function table by its addresses.
pub(crate) fn as_original(base: usize, code: &mut Vec<Range<u32>>, functions: &mut [(u32, u32)]) {
    let Some(live) = LIVE.get().filter(|live| live.base == base) else { return };
    code.retain(|section| section.start < live.map.text.end);
    for f in functions.iter_mut() {
        *f = (live.map.to_old(f.0), live.map.to_old(f.1 - 1) + 1);
    }
    functions.sort_unstable();
}

/// Writes what hooks changed in a unit of the old code into its copy.
/// `before` and `bytes` are the unit as it was and is, `copy` the copy,
/// `base` the image's address. Instructions no hook touched stay as the
/// rebuild wrote them: it may have left one naming the original's address
/// on purpose.
fn carried(map: &Map, base: usize, unit: Moved, before: &[u8], bytes: &[u8], copy: &[u8]) -> Result<Vec<u8>> {
    let mut out = copy.to_vec();
    let (old, new) = (base as u64 + u64::from(unit.old), base as u64 + u64::from(unit.new));
    let inside = old..old + u64::from(unit.len);
    let mut decoder = Decoder::with_ip(64, bytes, old, DecoderOptions::NONE);
    while decoder.can_decode() {
        let at = decoder.position();
        // A jump of ours with its address behind it: eight bytes, no code.
        if bytes[at..].starts_with(&JUMP) && at + JUMP.len() + 8 <= bytes.len() {
            let behind = at + JUMP.len() + 8;
            out[at..behind].copy_from_slice(&bytes[at..behind]);
            decoder.set_position(behind)?;
            decoder.set_ip(old + behind as u64);
            continue;
        }
        let i = decoder.decode();
        ensure!(!i.is_invalid(), "no instruction at title+{:#x}", unit.old as usize + at);
        let whole = at..at + i.len();
        if before[whole.clone()] == bytes[whole.clone()] {
            continue;
        }
        out[whole.clone()].copy_from_slice(&bytes[whole]);
        let offsets = decoder.get_constant_offsets(&i);
        let (target, field, size) = if i.is_ip_rel_memory_operand() {
            (i.ip_rel_memory_address(), offsets.displacement_offset(), offsets.displacement_size())
        } else if i.op_count() > 0 && i.op0_kind() == OpKind::NearBranch64 {
            (i.near_branch_target(), offsets.immediate_offset(), offsets.immediate_size())
        } else {
            continue;
        };
        if inside.contains(&target) {
            continue;
        }
        ensure!(size == 4, "a short branch leaves the unit at title+{:#x}", unit.old as usize + at);
        let rva = target.checked_sub(base as u64).and_then(|rva| u32::try_from(rva).ok());
        let target = rva.map_or(target, |rva| base as u64 + u64::from(map.to_new(rva)));
        let next = new + (at + i.len()) as u64;
        let value = i32::try_from(target.wrapping_sub(next) as i64)
            .with_context(|| format!("title+{:#x} cannot reach what it names", unit.old as usize + at))?;
        out[at + field..at + field + 4].copy_from_slice(&value.to_le_bytes());
    }
    Ok(out)
}

/// Runs of bytes that differ, a run ending where one is the same again.
fn changed_ranges(before: &[u8], now: &[u8]) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    for (page, (a, b)) in before.chunks(PAGE as usize).zip(now.chunks(PAGE as usize)).enumerate() {
        if a == b {
            continue;
        }
        for at in (0..a.len()).filter(|&i| a[i] != b[i]).map(|i| page * PAGE as usize + i) {
            match out.last_mut() {
                Some(last) if last.end == at => last.end = at + 1,
                _ => out.push(at..at + 1),
            }
        }
    }
    out
}

/// Reads a carried unit again: each instruction that hooks changed has to be
/// the same one in the copy, with the same bytes but for a field that names
/// something by its distance, which has to name the same thing. Gives the
/// number of changed ranges found that way.
fn same_effect(map: &Map, base: usize, unit: Moved, before: &[u8], now: &[u8], copy: &[u8]) -> Result<usize> {
    let ranges = changed_ranges(before, now);
    let mut seen = vec![false; now.len()];
    let at_old = base as u64 + u64::from(unit.old);
    let at_new = base as u64 + u64::from(unit.new);
    let mut places = Vec::new();
    instructions(now, |at| places.push(at));
    for (n, &at) in places.iter().enumerate() {
        let end = places.get(n + 1).copied().unwrap_or(now.len());
        if before[at..end] == now[at..end] {
            continue;
        }
        seen[at..end].fill(true);
        let name = || format!("the change at title+{:#x} is another in the moved code", unit.old as usize + at);
        if now[at..].starts_with(&JUMP) && end - at >= JUMP.len() + 8 {
            ensure!(now[at..end] == copy[at..end], name());
            continue;
        }
        let read = |bytes: &[u8], ip: u64| {
            let mut d = Decoder::with_ip(64, &bytes[at..end], ip + at as u64, DecoderOptions::NONE);
            let i = d.decode();
            let offsets = d.get_constant_offsets(&i);
            let named = if i.is_ip_rel_memory_operand() {
                Some((i.ip_rel_memory_address(), offsets.displacement_offset()))
            } else if i.op_count() > 0 && i.op0_kind() == OpKind::NearBranch64 {
                (offsets.immediate_size() == 4).then(|| (i.near_branch_target(), offsets.immediate_offset()))
            } else {
                None
            };
            (i.code(), named)
        };
        let ((code, a), (other, b)) = (read(now, at_old), read(copy, at_new));
        ensure!(code == other, name());
        let field = match (a, b) {
            (Some((a, field)), Some((b, _))) => {
                let rva = a.checked_sub(base as u64).and_then(|rva| u32::try_from(rva).ok());
                ensure!(rva.map_or(a, |rva| base as u64 + u64::from(map.to_new(rva))) == b, name());
                field..field + 4
            }
            (None, None) => 0..0,
            _ => bail!(name()),
        };
        let same = |i: usize| field.contains(&i) || now[at + i] == copy[at + i];
        ensure!((0..end - at).all(same), name());
    }
    ensure!(ranges.iter().all(|r| seen[r.clone()].iter().all(|&s| s)), "a change of title+{:#x} was not read", unit.old);
    Ok(ranges.len())
}

/// Writes every unit that changed since the image was mapped into its copy
/// and takes the old code out of use. Nothing for an image not rebuilt.
///
/// # Safety
/// No title code runs yet, and all hooks and patches are in.
pub(crate) unsafe fn carry_over() -> Result<()> {
    let Some(live) = LIVE.get() else { return Ok(()) };
    let map = &live.map;
    let before = std::mem::take(&mut *live.before.lock().unwrap_or_else(|e| e.into_inner()));
    let now = live.old_code();
    put_back(live)?;
    let mut changed: Vec<Moved> = Vec::new();
    let mut written = Vec::new();
    let mut ranges = 0;
    let mut kept = 0usize;
    for (page, (a, b)) in before.chunks(PAGE as usize).zip(now.chunks(PAGE as usize)).enumerate() {
        if a == b {
            continue;
        }
        let first = map.text.start + page as u32 * PAGE;
        for i in (0..a.len()).filter(|&i| a[i] != b[i]) {
            let rva = first + i as u32;
            if changed.last().is_some_and(|m| rva < m.old + m.len) {
                continue;
            }
            match map.unit(rva) {
                Some(unit) => changed.push(unit),
                None => kept += 1,
            }
        }
    }
    for unit in &changed {
        // The tool leaves units alone that it is told of; this one it was not.
        ensure!(
            unit.other.is_none(),
            "a hook changes title+{:#x}, which the rebuilt image has other code for: build it with that address in the list for --leave",
            unit.old
        );
        let at = (unit.old - map.text.start) as usize;
        let here = at..at + unit.len as usize;
        let to = live.base + unit.new as usize;
        // SAFETY: the unit's copy in the mapped image; no title code runs.
        unsafe {
            let copy = std::slice::from_raw_parts(to as *const u8, unit.len as usize);
            let bytes = carried(map, live.base, *unit, &before[here.clone()], &now[here.clone()], copy)?;
            // (What the rebuild changed already is there.)
            if bytes != copy {
                write(to, &bytes)?;
                written.push(unit.old);
            }
            ranges += same_effect(map, live.base, *unit, &before[here.clone()], &now[here], copy)?;
        }
    }
    // Every changed range of the old code is in one of those units, or in
    // code that stays and runs where it was changed.
    let all = changed_ranges(&before, now);
    let stayed = all.iter().filter(|r| map.unit(map.text.start + r.start as u32).is_none()).count();
    ensure!(ranges + stayed == all.len(), "{} changed places of the old code, {ranges} in the new and {stayed} in what stays", all.len());
    let was_code = before;
    let checked = ranges;
    say_hooked(live, &written);
    settle_links(live, &was_code)?;
    say_parts(live)?;
    crate::largepages::written();
    let aimed = crate::tls::pages_of_ours(|page| aim(map, live.base, page))?;
    crate::after::aim(to_new);

    // The old code: not to be executed, but for the pages with units that
    // stayed.
    live.started.store(true, Ordering::Release);
    // SAFETY: our handler, valid for the process.
    unsafe { AddVectoredExceptionHandler(1, Some(stray)) };
    let mut was = 0;
    // SAFETY: the old code section, which nothing executes now.
    if unsafe { VirtualProtect(now.as_ptr().cast(), now.len(), PAGE_READONLY, &mut was) } == 0 {
        bail!("VirtualProtect(old code) failed: {}", std::io::Error::last_os_error());
    }
    let mut stays = 0;
    let mut end = map.text.start;
    for unit in map.moved.iter().copied().chain([Moved { old: map.text.end, len: 0, new: 0, other: None, reached: false }]) {
        // More than padding between two units: code that stayed.
        let between = &now[(end - map.text.start) as usize..(unit.old - map.text.start) as usize];
        if between.iter().any(|&b| b != 0xCC) {
            for page in (end - map.text.start) / PAGE..=(unit.old - map.text.start - 1) / PAGE {
                fill(live, page);
                stays += 1;
            }
        }
        end = unit.old + unit.len;
    }
    // What something outside reaches: the way there before it comes.
    let mut ready = 0;
    for m in map.moved.iter().filter(|m| m.reached) {
        let page = (m.old - map.text.start) / PAGE;
        fill(live, page);
        // SAFETY: the old code, always readable.
        ready += usize::from(unsafe { ((live.base + m.old as usize) as *const u8).read() } == 0xE9);
    }
    tracing::info!(
        ready_for_calls_from_outside = ready,
        units = map.moved.len(),
        carried = changed.len(),
        changed_places_checked = checked,
        jumps_back = aimed,
        bytes_in_code_that_stays = kept,
        pages_that_stay = stays,
        "rebuilt image: hooks carried over, old code off"
    );
    std::thread::Builder::new().name("rebuilt-log".into()).spawn(report)?;
    Ok(())
}

/// Who entered old code: what kind of caller, and from where.
fn entered_by(live: &Live, above: usize) -> (&'static str, String) {
    let mut place = crate::locate(above);
    if let Some(end) = place.find(" [") {
        place.truncate(end);
    }
    let Some((what, _)) = self::place(above).filter(|p| p.0 != "data") else {
        return ("our code", place);
    };
    // What lies before the address a call returns to is the call. Anything
    // else on top of the stack: it was jumped to, by a function at its end.
    let code = |len: usize| {
        // SAFETY: code of the mapped image right before `above`, readable.
        let bytes = unsafe { std::slice::from_raw_parts((above - len) as *const u8, len) };
        let i = Decoder::with_ip(64, bytes, (above - len) as u64, DecoderOptions::NONE).decode();
        (!i.is_invalid() && i.len() == len).then_some(i)
    };
    let inside = above >= live.base + live.map.text.start as usize + 16;
    let before = (2..=8).filter(|_| inside).filter_map(code);
    let calls: Vec<_> = before.filter(|i| i.is_call_near() || i.is_call_near_indirect()).collect();
    let kind = match (&calls[..], what) {
        ([], _) => "a jump at the end of a function called here",
        (calls, _) if calls.iter().any(|i| i.is_call_near_indirect()) => "the engine, through a pointer",
        (_, "code that stayed") => "code that stayed",
        _ => "the engine, directly",
    };
    (kind, place)
}

/// Says every 30 s what old addresses came into use since: each place once,
/// by who called. With `LARP_REBUILT_PLACES=<file>` all of them are written
/// there, one a line.
fn report() {
    let Some(live) = LIVE.get() else { return };
    let list = std::env::var_os("LARP_REBUILT_PLACES").filter(|p| !p.is_empty());
    let (mut said, mut named) = (u64::MAX, 0);
    loop {
        std::thread::sleep(std::time::Duration::from_secs(30));
        let count = ENTRY_COUNT.load(Ordering::Acquire);
        let mut groups: std::collections::BTreeMap<(&str, String), Vec<String>> = std::collections::BTreeMap::new();
        let mut lines = String::new();
        for entry in &ENTRIES[named..count] {
            let rva = entry.0.load(Ordering::Relaxed);
            let holder = live.map.unit(rva as u32).map_or(rva, |m| m.old as usize);
            let by = entered_by(live, entry.1.load(Ordering::Relaxed));
            let mut name = format!("title+{holder:#x}");
            if holder != rva {
                name += &format!(" at +{:#x}", rva - holder);
            }
            if !entry.2.load(Ordering::Relaxed) {
                name += " (no room for a jump: faults each time)";
            }
            lines += &format!("{name}\t{}\t{}\n", by.0, by.1);
            groups.entry(by).or_default().push(name);
        }
        for ((kind, from), mut places) in groups {
            let new = places.len();
            let more = new.saturating_sub(6);
            places.truncate(6);
            tracing::info!(new, by = kind, from, places = places.join(", "), more, "rebuilt image: old addresses in use");
        }
        if let Some(path) = list.as_ref().filter(|_| !lines.is_empty()) {
            use std::io::Write;
            let file = std::fs::OpenOptions::new().create(true).append(named != 0).write(true).truncate(named == 0).open(path);
            if let Err(e) = file.and_then(|mut f| f.write_all(lines.as_bytes())) {
                tracing::warn!("LARP_REBUILT_PLACES: {e}");
            }
        }
        named = count;
        let faults = FAULTS.load(Ordering::Relaxed);
        if faults != said {
            said = faults;
            // As many faults as places: each was seen once. More: some lie
            // where no jump has room, or two threads came at once.
            tracing::info!(
                faults,
                places = count,
                places_full = count == ENTRIES.len(),
                pages_filled = FILLED.load(Ordering::Relaxed),
                "rebuilt image: calls to old addresses"
            );
        }
    }
}

/// Aims the jumps of one page of ours (`jmp [rip+0]` and the address) that
/// lead into the old code at the copies. Returns how many there were.
fn aim(map: &Map, base: usize, page: &mut [u8]) -> usize {
    let mut count = 0;
    for at in 0..page.len().saturating_sub(13) {
        if page[at..at + 6] != JUMP {
            continue;
        }
        let field = at + 6..at + 14;
        let to = u64::from_le_bytes(page[field.clone()].try_into().expect("eight bytes"));
        let Some(rva) = to.checked_sub(base as u64).and_then(|rva| u32::try_from(rva).ok()) else { continue };
        if map.unit(rva).is_some() {
            let new = base as u64 + u64::from(map.to_new(rva));
            page[field].copy_from_slice(&new.to_le_bytes());
            count += 1;
        }
    }
    count
}

/// # Safety
/// `to` is mapped code of the title's that no thread runs.
unsafe fn write(to: usize, bytes: &[u8]) -> Result<()> {
    // SAFETY: by contract.
    if unsafe { crate::largepages::write(to, bytes) } {
        return Ok(());
    }
    let mut was = 0;
    // SAFETY: by contract; the protection is given back.
    unsafe {
        if VirtualProtect(to as *const _, bytes.len(), PAGE_EXECUTE_READWRITE, &mut was) == 0 {
            bail!("VirtualProtect(code) failed: {}", std::io::Error::last_os_error());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), to as *mut u8, bytes.len());
        VirtualProtect(to as *const _, bytes.len(), was, &mut was);
        FlushInstructionCache(GetCurrentProcess(), to as *const _, bytes.len());
    }
    Ok(())
}

/// Calls `each` with the place of every instruction of a unit, read from its
/// copy, whose instructions have the same lengths.
fn instructions(copy: &[u8], mut each: impl FnMut(usize)) {
    let mut decoder = Decoder::new(64, copy, DecoderOptions::NONE);
    let mut i = iced_x86::Instruction::default();
    while decoder.can_decode() {
        let at = decoder.position();
        each(at);
        decoder.decode_out(&mut i);
        if copy[at..].starts_with(&JUMP) {
            // A jump of ours, its address behind it.
            let behind = (at + JUMP.len() + 8).min(copy.len());
            if decoder.set_position(behind).is_err() {
                return;
            }
        }
    }
}

/// What a page of the old code becomes: a trap where an instruction began, a
/// jump where a unit did that something outside reaches, and the code that
/// stayed as it was. `copy` gives the copy of a unit.
fn page_of_traps<'a>(map: &Map, start: u32, bytes: &mut [u8], copy: impl Fn(&Moved) -> &'a [u8]) {
    page_of_only_traps(map, start, bytes, copy);
    let end = start + bytes.len() as u32;
    let first = map.moved.partition_point(|m| m.old < start);
    for m in map.moved[first..].iter().take_while(|m| m.old < end).filter(|m| jump_fits(m, end)) {
        let at = (m.old - start) as usize;
        // A short one needs the padding behind it.
        if bytes[at..at + 5].iter().skip(m.len as usize).any(|&b| b != 0xCC) {
            continue;
        }
        bytes[at] = 0xE9;
        bytes[at + 1..at + 5].copy_from_slice(&map.to_new(m.old).wrapping_sub(m.old + 5).to_le_bytes());
    }
}

/// Whether a unit gets its jump with its page, which ends at `end`, if what
/// is behind a short one is padding.
fn jump_fits(m: &Moved, end: u32) -> bool {
    m.reached && m.old + 5 <= end
}

fn page_of_only_traps<'a>(map: &Map, start: u32, bytes: &mut [u8], copy: impl Fn(&Moved) -> &'a [u8]) {
    let end = start + bytes.len() as u32;
    let first = map.moved.partition_point(|m| m.old + m.len <= start);
    for m in map.moved[first..].iter().take_while(|m| m.old < end) {
        if m.other.is_some() {
            // Its copy says nothing about where instructions began.
            let begin = m.old.max(start) - start;
            bytes[begin as usize..((m.old + m.len).min(end) - start) as usize].fill(0xCC);
            continue;
        }
        instructions(copy(m), |at| {
            let rva = m.old + at as u32;
            if (start..end).contains(&rva) {
                bytes[(rva - start) as usize] = 0xCC;
            }
        });
    }
}

fn fill(live: &Live, page: u32) {
    let _one = live.filling.lock().unwrap_or_else(|e| e.into_inner());
    let Some(done) = live.pages.get(page as usize) else { return };
    if done.load(Ordering::Acquire) {
        return;
    }
    let start = live.map.text.start + page * PAGE;
    let len = (live.map.text.end - start).min(PAGE) as usize;
    let at = live.base + start as usize;
    let mut was = 0;
    // SAFETY: a page of the old code, which cannot be executed until it is
    // filled, and is filled once; this thread alone writes it.
    unsafe {
        if VirtualProtect(at as *const _, len, PAGE_READWRITE, &mut was) == 0 {
            return;
        }
        let copy = |m: &Moved| std::slice::from_raw_parts((live.base + m.new as usize) as *const u8, m.len as usize);
        page_of_traps(&live.map, start, std::slice::from_raw_parts_mut(at as *mut u8, len), copy);
        VirtualProtect(at as *const _, len, PAGE_EXECUTE_READ, &mut was);
        FlushInstructionCache(GetCurrentProcess(), at as *const _, len);
    }
    done.store(true, Ordering::Release);
    FILLED.fetch_add(1, Ordering::Relaxed);
}

/// Puts a jump to the copy at `rva`, in `unit`, on a page that is filled and
/// may be running: its first byte, a trap until then, last. Whether there was
/// room: in the unit or the padding behind it, and not over another jump.
fn jump_at(live: &Live, unit: Moved, rva: u32) -> bool {
    let (end, page) = (rva + 5, (rva - live.map.text.start) / PAGE);
    let count = ENTRY_COUNT.load(Ordering::Relaxed);
    let near = |e: &Entry| e.2.load(Ordering::Relaxed) && e.0.load(Ordering::Relaxed).abs_diff(rva as usize) < 5;
    // Over the one that came with the page?
    let page_end = live.map.text.start + (page + 1) * PAGE;
    let over = rva < unit.old + 5 && jump_fits(&unit, page_end.min(live.map.text.end));
    if over || count == ENTRIES.len() || ENTRIES[..count].iter().any(near) {
        return false;
    }
    if end > live.map.text.end || (end - 1 - live.map.text.start) / PAGE != page {
        return false;
    }
    let behind = (unit.old + unit.len).max(rva) as usize..end as usize;
    let padding = behind.map(|r| live.old_code()[r - live.map.text.start as usize]);
    let next = live.map.moved.partition_point(|m| m.old <= unit.old);
    if padding.into_iter().any(|b| b != 0xCC) || live.map.moved.get(next).is_some_and(|m| m.old < end) {
        return false;
    }
    let at = (live.base + rva as usize) as *mut u8;
    let to = live.map.to_new(rva).wrapping_sub(end);
    let mut was = 0;
    // SAFETY: five bytes of one filled page of the old code, readable. Only
    // this writes there, under the lock. A thread that comes by meanwhile
    // runs the trap or the whole jump: the displacement is seen by every
    // processor before the first byte changes.
    unsafe {
        if *at != 0xCC {
            return false;
        }
        if VirtualProtect(at.cast(), 5, PAGE_EXECUTE_READWRITE, &mut was) == 0 {
            return false;
        }
        at.add(1).cast::<u32>().write_unaligned(to);
        FlushProcessWriteBuffers();
        at.write_volatile(0xE9);
        VirtualProtect(at.cast(), 5, was, &mut was);
        FlushInstructionCache(GetCurrentProcess(), at.cast(), 5);
    }
    true
}

/// Execution at an address of the old code goes on in the copy.
unsafe extern "system" fn stray(info: *mut EXCEPTION_POINTERS) -> i32 {
    // SAFETY: the system passes a valid record and context.
    let (record, context) = unsafe { (&*(*info).ExceptionRecord, &mut *(*info).ContextRecord) };
    let at = record.ExceptionAddress as usize;
    let executed = match record.ExceptionCode {
        // 8: the access was an execution, of the address given.
        EXCEPTION_ACCESS_VIOLATION => record.ExceptionInformation[0] == 8 && record.ExceptionInformation[1] == at,
        EXCEPTION_BREAKPOINT => true,
        _ => false,
    };
    let Some(live) = LIVE.get().filter(|_| executed) else { return EXCEPTION_CONTINUE_SEARCH };
    let Some(unit) = live.rva(at).and_then(|rva| live.map.unit(rva)) else { return EXCEPTION_CONTINUE_SEARCH };
    let rva = (at - live.base) as u32;
    if unit.other.is_some() && rva != unit.old {
        // Nowhere to go on: the report names the place.
        return EXCEPTION_CONTINUE_SEARCH;
    }
    FAULTS.fetch_add(1, Ordering::Relaxed);
    fill(live, (rva - live.map.text.start) / PAGE);
    {
        let _one = live.filling.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: the stack of the thread that came here.
        let above = unsafe { (context.Rsp as *const usize).read() };
        Entry::keep(rva, above, jump_at(live, unit, rva));
    }
    context.Rip = live.base as u64 + u64::from(live.map.to_new(rva));
    EXCEPTION_CONTINUE_EXECUTION
}

/// Whether the title's image is a rebuilt one.
pub fn runs() -> bool {
    LIVE.get().is_some()
}

/// The entries of a function table (begin, end, record) that begin at `from`
/// or behind it.
pub(crate) fn entries_from(table: &[[u32; 3]], from: u32) -> &[[u32; 3]] {
    &table[table.partition_point(|f| f[0] < from)..]
}

/// Whether the title runs a rebuilt image already: a hook placed now would
/// go into code that is off.
pub(crate) fn too_late(target: usize) -> bool {
    let late = LIVE.get().is_some_and(|live| {
        live.started.load(Ordering::Acquire) && live.rva(target).is_some_and(|rva| live.map.text.contains(&rva))
    });
    if late {
        tracing::error!(place = %crate::locate(target), "rebuilt image: a hook or patch after the start is refused");
    }
    late
}

/// Names a page with code of ours whose jumps (`jmp [rip+0]` and the address)
/// lead into the title's code, made other than by this crate. Before the
/// title starts.
pub fn page_of_ours(page: usize) {
    crate::tls::add_page(page);
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: usize = 0x1_4000_0000;

    /// Units at 0x1000 (32 bytes) and 0x1030 (8), copies at 0x9100 and 0x9000.
    fn map() -> Map {
        let mut bytes = MAGIC.to_vec();
        bytes.extend([0u8; 32]);
        for v in [0x1000u32, 0x2000, 2, 0x1000, 32, 0x9100, 0x1030, 8, 0x9000] {
            bytes.extend(v.to_le_bytes());
        }
        Map::parse(&bytes).unwrap()
    }

    #[test]
    fn a_map_goes_both_ways_and_a_cut_one_is_refused() {
        let map = map();
        for (old, new) in [(0x1000, 0x9100), (0x101F, 0x911F), (0x1020, 0x1020), (0x1031, 0x9001)] {
            assert_eq!((map.to_new(old), map.to_old(new)), (new, old));
        }
        assert!(Map::parse(&MAGIC[..]).is_err());
    }

    #[test]
    fn a_unit_with_other_code_is_known_by_its_begin_alone() {
        let mut bytes = WITH_OTHERS.to_vec();
        bytes.extend([0u8; 32]);
        for v in [0x1000u32, 0x2000, 2, 0x1000, 32, 0x9100, 0x40, 0x1030, 8, 0x9000, 0] {
            bytes.extend(v.to_le_bytes());
        }
        // The same with the second marked as reached from outside.
        let mut marked = bytes.clone();
        marked[..8].copy_from_slice(WITH_MARKS);
        let last = marked.len() - 1;
        marked[last] = 0x80;
        let marked = Map::parse(&marked).unwrap();
        assert_eq!(marked.moved.iter().map(|m| (m.other, m.reached)).collect::<Vec<_>>(), [(Some(0x40), false), (None, true)]);
        let mut page = vec![0x11u8; 0x1000];
        page_of_traps(&marked, 0x1000, &mut page, |m| &[0x90; 8][..m.len as usize]);
        assert_eq!((page[0], page[0x30]), (0xCC, 0xE9));
        assert_eq!(0x1035 + i32::from_le_bytes(page[0x31..0x35].try_into().unwrap()), 0x9000);
        assert!(page[0x35..0x38].iter().all(|&b| b == 0xCC));
        let map = Map::parse(&bytes).unwrap();
        assert_eq!((map.to_new(0x1000), map.to_new(0x1004), map.to_new(0x1034)), (0x9100, 0x1004, 0x9004));
        assert_eq!((map.to_old(0x9100), map.to_old(0x913F), map.to_old(0x9004)), (0x1000, 0x1000, 0x1034));
        let mut page = vec![0x11u8; 0x1000];
        page_of_traps(&map, 0x1000, &mut page, |m| &[0x90; 8][..m.len as usize]);
        assert!(page[..0x20].iter().chain(&page[0x30..0x38]).all(|&b| b == 0xCC));
        assert!(page[0x20..0x30].iter().all(|&b| b == 0x11));
    }

    #[test]
    fn a_linked_function_is_entered_by_its_slot_and_known_by_its_name() {
        let mut bytes = WITH_LINKS.to_vec();
        bytes.extend([0u8; 32]);
        for v in [0x1000u32, 0x2000, 2, 0x1000, 32, 0x9100, 0, 0x1030, 8, 0x9000, REACHED, 1, 0x1030, 0x8FF0, 0x8000, 3] {
            bytes.extend(v.to_le_bytes());
        }
        bytes.extend(b"one");
        let map = Map::parse(&bytes).unwrap();
        assert_eq!(map.links, [Link { old: 0x1030, call: false, entry: 0x8FF0, slot: 0x8000, name: "one".into() }]);
        assert_eq!((map.to_new(0x1030), map.to_new(0x1031), map.to_old(0x8FF0)), (0x8FF0, 0x9001, 0x1030));
        // One shorter than a jump gets it over the padding, if it is that.
        let short = Map { moved: vec![Moved { old: 0x1030, len: 1, new: 0x9000, other: None, reached: true }], links: Vec::new(), ..map.clone() };
        for (behind, first) in [(0xCC, 0xE9), (0x90, 0xCC)] {
            let mut page = vec![behind; 0x1000];
            page_of_traps(&short, 0x1000, &mut page, |_| &[0xC3]);
            assert_eq!(page[0x30], first);
        }
        // With changes behind: one of a number, one that leads to a slot.
        let mut more = WITH_CHANGES.to_vec();
        more.extend(&bytes[8..bytes.len() - 3]);
        for v in [2u32, 0x1004, 3, 0, 0, 6, 0x1010, 5, 0x8FE8, 0x8008, 3] {
            more.extend(v.to_le_bytes());
        }
        more.extend(b"one");
        more.extend([1, 2, 3, 4, 5, 6]);
        more.extend(b"number");
        more.extend([0x90; 5]);
        more.extend([0xE8, 1, 2, 3, 4]);
        more.extend(b"way");
        let changed = Map::parse(&more).unwrap();
        assert_eq!(changed.links, map.links);
        assert_eq!(
            changed.changes,
            [
                Change { old: 0x1004, was: vec![1, 2, 3], new: vec![4, 5, 6], slot: 0, name: "number".into() },
                Change { old: 0x1010, was: vec![0x90; 5], new: vec![0xE8, 1, 2, 3, 4], slot: 0x8008, name: "way".into() },
            ]
        );
        assert!(Map::parse(&more[..more.len() - 1]).is_err());
        // Who comes by the old address finds ours too.
        let mut page = vec![0x11u8; 0x1000];
        page_of_traps(&map, 0x1000, &mut page, |m| &[0x90; 32][..m.len as usize]);
        assert_eq!(0x1035 + i32::from_le_bytes(page[0x31..0x35].try_into().unwrap()), 0x8FF0);
        assert!(Map::parse(&bytes[..bytes.len() - 1]).is_err());
        let at = bytes.len() - 3 - 16;
        bytes[at] = 0x31;
        assert!(Map::parse(&bytes).is_err());
    }

    #[test]
    fn a_carried_unit_names_what_it_named() {
        // call 0x1030; jmp 0x5000_0000 + base (a relay); lea rax, [0x3000];
        // then a jump with its address behind it, which would decode as a call.
        let mut code = vec![0xE8];
        code.extend((0x1030i32 - 0x1005).to_le_bytes());
        code.push(0xE9);
        code.extend((0x5000_0000i32 - 0x100A).to_le_bytes());
        code.extend([0x48, 0x8D, 0x05]);
        code.extend((0x3000i32 - 0x1011).to_le_bytes());
        code.extend([0xFF, 0x25, 0, 0, 0, 0, 0xE8, 1, 2, 3, 4, 5, 6, 7]);
        code.push(0xCC);
        let map = map();
        // Nothing of it was there before; the copy's last byte was.
        let out = carried(&map, BASE, map.moved[0], &[0; 32], &code, &[0xCC; 32]).unwrap();
        let field = |at: usize| i32::from_le_bytes(out[at..at + 4].try_into().unwrap());
        assert_eq!(0x9105 + field(1), 0x9000);
        assert_eq!(0x910A + field(6), 0x5000_0000);
        assert_eq!(0x9111 + field(13), 0x3000);
        assert_eq!(out[17..], code[17..]);
        // And the check reads it so, but not one that names another place.
        let before = [0; 32];
        assert_eq!(same_effect(&map, BASE, map.moved[0], &before, &code, &out).unwrap(), changed_ranges(&before, &code).len());
        for at in [1, 6, 13, 24] {
            let mut wrong = out.clone();
            wrong[at] ^= 4;
            assert!(same_effect(&map, BASE, map.moved[0], &before, &code, &wrong).is_err(), "{at}");
        }
    }

    #[test]
    fn what_no_hook_touched_stays_as_the_rebuild_wrote_it() {
        // lea rax, [0x1030]; nop; the copy names the original's address.
        let mut before = vec![0x90u8; 32];
        before[..3].copy_from_slice(&[0x48, 0x8D, 0x05]);
        before[3..7].copy_from_slice(&(0x1030i32 - 0x1007).to_le_bytes());
        let mut copy = before.clone();
        copy[3..7].copy_from_slice(&(0x1030i32 - 0x9107).to_le_bytes());
        let mut now = before.clone();
        now[10] = 0xF4;
        let map = map();
        let out = carried(&map, BASE, map.moved[0], &before, &now, &copy).unwrap();
        copy[10] = 0xF4;
        assert_eq!(out, copy);
    }

    #[test]
    fn jumps_back_go_to_the_copy_and_others_stay() {
        let mut page = vec![0u8; 64];
        for (at, to) in [(0, BASE + 0x1007), (20, BASE + 0x3000), (40, 0x7FF0_0000_1000)] {
            page[at..at + 6].copy_from_slice(&[0xFF, 0x25, 0, 0, 0, 0]);
            page[at + 6..at + 14].copy_from_slice(&(to as u64).to_le_bytes());
        }
        assert_eq!(aim(&map(), BASE, &mut page), 1);
        let to = |at: usize| u64::from_le_bytes(page[at + 6..at + 14].try_into().unwrap()) as usize;
        assert_eq!((to(0), to(20), to(40)), (BASE + 0x9107, BASE + 0x3000, 0x7FF0_0000_1000));
    }

    #[test]
    fn an_old_page_traps_and_keeps_its_numbers_and_what_stayed() {
        let mut page = vec![0x11u8; 0x1000];
        page[0x38..].fill(0x22);
        // mov r8d, 0x100; a run of one-byte instructions.
        let mut copy = vec![0x90u8; 32];
        copy[8..14].copy_from_slice(&[0x41, 0xB8, 0, 1, 0, 0]);
        page[..32].copy_from_slice(&copy);
        page_of_traps(&map(), 0x1000, &mut page, |m| &copy[..m.len as usize]);
        // The number in the instruction can still be read, behind a trap.
        assert_eq!(page[8..14], [0xCC, 0xB8, 0, 1, 0, 0]);
        assert!(page[..8].iter().chain(&page[14..0x20]).all(|&b| b == 0xCC));
        assert!(page[0x20..0x30].iter().all(|&b| b == 0x11));
        assert_eq!(page[0x30], 0xCC);
        assert!(page[0x38..].iter().all(|&b| b == 0x22));
    }

    /// Numbers that look random, the same each time.
    struct Dice(u64);
    impl Dice {
        fn roll(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB)
        }
    }

    /// Whether the unit at `at` (an address) only computes: no calls, no
    /// memory but the image's constants and what it pushes itself, nothing
    /// that can fault. And whether it has a jump table or constant.
    fn only_computes(at: usize, len: usize, constants: &Range<usize>) -> Option<bool> {
        use iced_x86::{FlowControl, InstructionInfoFactory, Mnemonic, OpAccess, Register};
        // SAFETY: a unit of the mapped image.
        let bytes = unsafe { std::slice::from_raw_parts(at as *const u8, len) };
        let mut info = InstructionInfoFactory::new();
        let mut decoder = Decoder::with_ip(64, bytes, at as u64, DecoderOptions::NONE);
        let (mut names, mut returns) = (false, false);
        while decoder.can_decode() {
            let i = decoder.decode();
            // Forwards only: a loop may run as often as an argument says.
            let inside = |to: u64| (i.next_ip()..(at + len) as u64).contains(&to);
            match i.flow_control() {
                FlowControl::Next => {}
                FlowControl::Return => returns = true,
                FlowControl::UnconditionalBranch | FlowControl::ConditionalBranch if inside(i.near_branch_target()) => {}
                _ => return None,
            }
            if i.is_invalid() || i.is_privileged() || i.is_string_instruction() || i.is_stack_instruction() && !i.mnemonic().eq(&Mnemonic::Ret) {
                return None;
            }
            if matches!(i.mnemonic(), Mnemonic::Div | Mnemonic::Idiv | Mnemonic::Int3 | Mnemonic::Ud2 | Mnemonic::Rdtsc | Mnemonic::Cpuid | Mnemonic::Rdtscp | Mnemonic::Xgetbv) {
                return None;
            }
            for m in info.info(&i).used_memory() {
                if i.mnemonic() == Mnemonic::Ret || m.access() == OpAccess::NoMemAccess {
                    continue;
                }
                let fixed = m.base() == Register::None && m.index() == Register::None && m.segment() != Register::GS;
                if !fixed || m.access() != OpAccess::Read || !constants.contains(&(m.displacement() as usize)) {
                    return None;
                }
                names = true;
            }
            // An address itself may be in the result, and differs.
            if i.mnemonic() == Mnemonic::Lea && i.is_ip_rel_memory_operand() {
                return None;
            }
        }
        returns.then_some(names)
    }

    /// Calls the function at `at` with the four words of `with` in the
    /// integer and the vector argument registers and zero in the other
    /// volatile ones; gives rax and xmm0.
    #[unsafe(naked)]
    unsafe extern "system" fn run(at: usize, with: *const [u64; 4], out: *mut [u64; 3]) {
        core::arch::naked_asm!(
            "push rbx",
            "sub rsp, 0x20",
            "mov rbx, r8",
            "mov r11, rcx",
            "mov r10, rdx",
            "vpxor xmm4, xmm4, xmm4",
            "vpxor xmm5, xmm5, xmm5",
            "vmovq xmm0, qword ptr [r10]",
            "vmovq xmm1, qword ptr [r10 + 8]",
            "vmovq xmm2, qword ptr [r10 + 16]",
            "vmovq xmm3, qword ptr [r10 + 24]",
            "mov rcx, [r10]",
            "mov rdx, [r10 + 8]",
            "mov r8, [r10 + 16]",
            "mov r9, [r10 + 24]",
            "mov [rsp + 0x18], r11",
            "xor eax, eax",
            "xor r10d, r10d",
            "xor r11d, r11d",
            "call [rsp + 0x18]",
            "mov [rbx], rax",
            "vmovups [rbx + 8], xmm0",
            "add rsp, 0x20",
            "pop rbx",
            "ret",
        )
    }

    /// What a unit is given: rcx, rdx, r8, r9, rax, r10, r11, then xmm0 to
    /// xmm3, eight words of stack arguments, and the eight integer registers it
    /// has to keep. And what it leaves: rax, xmm0 to xmm3, those eight, xmm6
    /// to xmm15.
    #[repr(C, align(16))]
    #[derive(Clone, Copy)]
    struct Given([u64; 32]);
    #[repr(C, align(16))]
    #[derive(Clone, Copy, PartialEq, Eq)]
    struct Left([u64; 38]);
    static STACK: AtomicUsize = AtomicUsize::new(0);
    static RECOVER: AtomicUsize = AtomicUsize::new(0);
    static RUNNING: AtomicUsize = AtomicUsize::new(0);
    static FAULT: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];

    /// Runs the unit at `at`. One that faults is left where it is.
    #[unsafe(naked)]
    unsafe extern "system" fn run_whole(at: usize, with: *const Given, out: *mut Left) {
        core::arch::naked_asm!(
            "push rbx", "push rbp", "push rsi", "push rdi", "push r12", "push r13", "push r14", "push r15",
            "sub rsp, 0x118",
            "vmovups [rsp + 0x60], xmm6", "vmovups [rsp + 0x70], xmm7", "vmovups [rsp + 0x80], xmm8",
            "vmovups [rsp + 0x90], xmm9", "vmovups [rsp + 0xA0], xmm10", "vmovups [rsp + 0xB0], xmm11",
            "vmovups [rsp + 0xC0], xmm12", "vmovups [rsp + 0xD0], xmm13", "vmovups [rsp + 0xE0], xmm14",
            "vmovups [rsp + 0xF0], xmm15",
            "mov [rsp + 0x100], r8",
            "mov [rsp + 0x108], rcx",
            "mov [rip + {stack}], rsp",
            "lea rax, [rip + 3f]",
            "mov [rip + {recover}], rax",
            "vzeroall",
            "vmovups xmm0, [rdx + 128]", "vmovups xmm1, [rdx + 144]",
            "vmovups [rsp + 0x20], xmm0", "vmovups [rsp + 0x30], xmm1",
            "vmovups xmm0, [rdx + 160]", "vmovups xmm1, [rdx + 176]",
            "vmovups [rsp + 0x40], xmm0", "vmovups [rsp + 0x50], xmm1",
            "vmovups xmm0, [rdx + 64]", "vmovups xmm1, [rdx + 80]",
            "vmovups xmm2, [rdx + 96]", "vmovups xmm3, [rdx + 112]",
            "mov rbx, [rdx + 192]", "mov rbp, [rdx + 200]", "mov rsi, [rdx + 208]", "mov rdi, [rdx + 216]",
            "mov r12, [rdx + 224]", "mov r13, [rdx + 232]", "mov r14, [rdx + 240]", "mov r15, [rdx + 248]",
            "mov rcx, [rdx]", "mov r8, [rdx + 16]", "mov r9, [rdx + 24]",
            "mov rax, [rdx + 32]", "mov r10, [rdx + 40]", "mov r11, [rdx + 48]",
            "mov rdx, [rdx + 8]",
            "call [rsp + 0x108]",
            "mov rcx, [rsp + 0x100]",
            "mov [rcx], rax",
            "vmovups [rcx + 16], xmm0", "vmovups [rcx + 32], xmm1", "vmovups [rcx + 48], xmm2", "vmovups [rcx + 64], xmm3",
            "mov [rcx + 80], rbx", "mov [rcx + 88], rbp", "mov [rcx + 96], rsi", "mov [rcx + 104], rdi",
            "mov [rcx + 112], r12", "mov [rcx + 120], r13", "mov [rcx + 128], r14", "mov [rcx + 136], r15",
            "vmovups [rcx + 144], xmm6", "vmovups [rcx + 160], xmm7", "vmovups [rcx + 176], xmm8",
            "vmovups [rcx + 192], xmm9", "vmovups [rcx + 208], xmm10", "vmovups [rcx + 224], xmm11",
            "vmovups [rcx + 240], xmm12", "vmovups [rcx + 256], xmm13", "vmovups [rcx + 272], xmm14",
            "vmovups [rcx + 288], xmm15",
            "3:",
            "cld",
            "vzeroupper",
            "vmovups xmm6, [rsp + 0x60]", "vmovups xmm7, [rsp + 0x70]", "vmovups xmm8, [rsp + 0x80]",
            "vmovups xmm9, [rsp + 0x90]", "vmovups xmm10, [rsp + 0xA0]", "vmovups xmm11, [rsp + 0xB0]",
            "vmovups xmm12, [rsp + 0xC0]", "vmovups xmm13, [rsp + 0xD0]", "vmovups xmm14, [rsp + 0xE0]",
            "vmovups xmm15, [rsp + 0xF0]",
            "add rsp, 0x118",
            "pop r15", "pop r14", "pop r13", "pop r12", "pop rdi", "pop rsi", "pop rbp", "pop rbx",
            "ret",
            stack = sym STACK,
            recover = sym RECOVER,
        )
    }

    unsafe extern "system" fn caught(info: *mut EXCEPTION_POINTERS) -> i32 {
        use windows_sys::Win32::System::Threading::GetCurrentThreadId;
        // SAFETY: the system passes a valid record and context.
        let (record, context) = unsafe { (&*(*info).ExceptionRecord, &mut *(*info).ContextRecord) };
        // SAFETY: no arguments.
        if RUNNING.load(Ordering::SeqCst) != unsafe { GetCurrentThreadId() } as usize {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        FAULT[0].store(record.ExceptionCode as u32 as usize, Ordering::SeqCst);
        FAULT[1].store(if record.NumberParameters >= 2 { record.ExceptionInformation[1] } else { 0 }, Ordering::SeqCst);
        context.Rip = RECOVER.load(Ordering::SeqCst) as u64;
        context.Rsp = STACK.load(Ordering::SeqCst) as u64;
        EXCEPTION_CONTINUE_EXECUTION
    }

    /// Whether the unit can run alone, with whatever it is given: it goes
    /// forward, calls nothing and leaves the thread's block alone. With it the
    /// places in the image it names as memory.
    fn runs_alone(at: usize, len: usize) -> Result<Vec<usize>, &'static str> {
        use iced_x86::{FlowControl, Mnemonic, Register};
        // SAFETY: a unit of the mapped image.
        let bytes = unsafe { std::slice::from_raw_parts(at as *const u8, len) };
        let mut decoder = Decoder::with_ip(64, bytes, at as u64, DecoderOptions::NONE);
        let mut places = Vec::new();
        while decoder.can_decode() {
            let i = decoder.decode();
            if i.is_invalid() {
                return Err("it cannot be read");
            }
            let inside = |to: u64| (i.next_ip()..(at + len) as u64).contains(&to);
            match i.flow_control() {
                FlowControl::Next | FlowControl::Return | FlowControl::Interrupt | FlowControl::Exception => {}
                FlowControl::UnconditionalBranch | FlowControl::ConditionalBranch if inside(i.near_branch_target()) => {}
                FlowControl::Call | FlowControl::IndirectCall => return Err("it calls"),
                FlowControl::IndirectBranch => return Err("it has a jump table or jumps away"),
                _ => return Err("it loops or jumps away"),
            }
            if matches!(i.segment_prefix(), Register::GS | Register::FS) {
                return Err("it reads the thread's block");
            }
            let counts = i.has_rep_prefix() || i.has_repne_prefix();
            if i.is_privileged() || counts && i.is_string_instruction() || matches!(i.mnemonic(), Mnemonic::Rdtsc | Mnemonic::Rdtscp | Mnemonic::Cpuid | Mnemonic::Syscall) {
                return Err("it does what cannot be repeated");
            }
            if i.is_ip_rel_memory_operand() {
                places.push(i.ip_rel_memory_address() as usize);
            }
        }
        Ok(places)
    }

    /// Every unit with other code that can run alone, beside the original, in
    /// memory made for it: the same registers, bytes and faults. What differs
    /// in a result register is listed, and whether the original leaves rubbish
    /// there, which shows by another value in rax at its begin.
    ///
    /// Variables as for the test below; `LARP_TEST_ROUNDS` for more than 400,
    /// `LARP_TEST_UNITS=<address>,<address>` for these alone,
    /// `LARP_TEST_NAMES=1` to name each before it runs. With many rounds a
    /// unit may write through a random number that is an address of the test's
    /// own: then it ends early, and says so by having no last line.
    #[test]
    #[ignore = "needs LARP_TEST_IMAGE and LARP_REBUILT_IMAGE"]
    fn units_with_other_code_do_the_same() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, MEMORY_BASIC_INFORMATION, VirtualAlloc, VirtualQuery};
        use windows_sys::Win32::System::Threading::GetCurrentThreadId;
        const ROOM: usize = 0x4_0000;
        let read = |name: &str| std::fs::read(std::env::var_os(name).expect(name)).unwrap();
        let rounds: u32 = std::env::var("LARP_TEST_ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(400);
        let original = crate::prepare(&read("LARP_TEST_IMAGE")).unwrap();
        let rebuilt = prepare_rebuilt(&read("LARP_REBUILT_IMAGE"), original.original_hash).unwrap();
        let folder = std::env::temp_dir().join("larp-rebuilt-test");
        let first = crate::load(&original, &folder).unwrap();
        let second = crate::load(&rebuilt, &folder).unwrap();
        let live = LIVE.get().unwrap();
        let size = first.info().size_of_image as usize;
        // An address in either image, as the original's offset.
        let plain = |v: u64| {
            let v = v as usize;
            match (v.wrapping_sub(first.base()), v.wrapping_sub(second.base())) {
                (rva, _) if rva < size => 0x7777_0000_0000_0000 | rva as u64,
                (_, rva) if rva < size * 4 => 0x7777_0000_0000_0000 | u64::from(live.map.to_old(rva as u32)),
                _ => v as u64,
            }
        };
        let writable = |at: usize| {
            let mut about = MEMORY_BASIC_INFORMATION::default();
            // SAFETY: a plain question.
            unsafe { VirtualQuery(at as *const _, &mut about, size_of_val(&about)) };
            at.wrapping_sub(first.base()) < size && matches!(about.Protect, PAGE_READWRITE | windows_sys::Win32::System::Memory::PAGE_WRITECOPY)
        };
        // SAFETY: memory of its own.
        let room = unsafe { VirtualAlloc(std::ptr::null(), ROOM, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) } as usize;
        assert_ne!(room, 0);
        // SAFETY: that memory, used by nothing else while this is read.
        let memory = || unsafe { std::slice::from_raw_parts_mut(room as *mut u64, ROOM / 8) };
        // SAFETY: our handler; it minds only the runs below.
        unsafe { AddVectoredExceptionHandler(1, Some(caught)) };
        // SAFETY: no arguments.
        let thread = unsafe { GetCurrentThreadId() } as usize;

        let mut dice = Dice(7);
        // Three kinds of memory: pointers into itself, small numbers, floats
        // and any bits between.
        let pointer = |roll: u64| (room + ROOM / 4 + (roll as usize % (ROOM / 32) * 16)) as u64;
        let value = |roll: u64, pick: u64| match pick % 8 {
            0..=3 => pointer(roll),
            4 => roll % 5,
            5 => u64::from(((roll as i32 as f32) / 65536.0).to_bits()) | u64::from(((roll >> 32) as i32 as f32 / 1e9).to_bits()) << 32,
            6 => 0,
            _ => roll,
        };
        let templates: Vec<Vec<u64>> = (0..3)
            .map(|kind| {
                let one = |_| {
                    let (roll, pick) = (dice.roll(), dice.roll());
                    match kind {
                        0 => pointer(roll),
                        1 => value(roll, 4 + pick % 4),
                        _ => value(roll, pick),
                    }
                };
                (0..ROOM / 8).map(one).collect()
            })
            .collect();

        let mut not_alone: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
        let (mut ran, mut same_runs, mut never) = (0, 0u64, Vec::new());
        let mut wrong = Vec::new();
        let mut lists: std::collections::BTreeMap<&str, Vec<String>> = std::collections::BTreeMap::new();
        let only: Option<Vec<u32>> =
            std::env::var("LARP_TEST_UNITS").ok().map(|l| l.split(',').map(|a| u32::from_str_radix(a, 16).unwrap()).collect());
        let wanted = |m: &&Moved| m.other.is_some() && only.as_ref().is_none_or(|only| only.contains(&m.old));
        for m in live.map.moved.iter().filter(wanted) {
            let (a, b) = (first.base() + m.old as usize, second.base() + m.new as usize);
            let places = match (runs_alone(a, m.len as usize), runs_alone(b, m.new_len() as usize)) {
                (Ok(places), Ok(_)) => places,
                (Err(why), _) | (_, Err(why)) => {
                    *not_alone.entry(why).or_default() += 1;
                    continue;
                }
            };
            ran += 1;
            if std::env::var_os("LARP_TEST_NAMES").is_some() {
                eprintln!("{:x}", m.old);
            }
            let mut globals: Vec<usize> = places.into_iter().filter(|&at| writable(at)).map(|at| (at - first.base()) & !7).collect();
            globals.sort_unstable();
            globals.dedup();
            // Bits that differ, bits that are rubbish in the original, by
            // register: rax, then both halves of xmm0 to xmm3.
            let (mut differ, mut rubbish) = ([0u64; 9], [0u64; 9]);
            let (mut whole, mut samples, mut floats) = (0, 0, [0u64; 2]);
            let words = |halves: &[u64]| halves.iter().flat_map(|h| [*h as u32, (*h >> 32) as u32]).collect::<Vec<_>>();
            for round in 0..rounds {
                let template = &templates[round as usize % 3];
                let mut given = Given(std::array::from_fn(|_| value(dice.roll(), dice.roll())));
                // Floats and vectors where they are passed.
                for at in 8..16 {
                    given.0[at] = value(dice.roll(), 4 + dice.roll() % 4);
                }
                let seeds: Vec<[u64; 4]> = globals.iter().map(|_| std::array::from_fn(|_| value(dice.roll(), dice.roll()))).collect();
                let go = |base: usize, at: usize, given: &Given| {
                    memory().copy_from_slice(template);
                    let place = |rva: usize| (base + rva) as *mut [u64; 4];
                    // SAFETY: data of the mapped images nobody else uses, put
                    // back as it was; a unit that calls nothing, whose faults
                    // end here.
                    unsafe {
                        let kept: Vec<[u64; 4]> = globals.iter().map(|&g| place(g).read_unaligned()).collect();
                        if round % 4 != 0 {
                            globals.iter().zip(&seeds).for_each(|(&g, s)| place(g).write_unaligned(*s));
                        }
                        let mut left = Left([0; 38]);
                        FAULT[0].store(0, Ordering::SeqCst);
                        FAULT[1].store(0, Ordering::SeqCst);
                        RUNNING.store(thread, Ordering::SeqCst);
                        run_whole(at, given, &mut left);
                        RUNNING.store(0, Ordering::SeqCst);
                        let fault = (FAULT[0].load(Ordering::SeqCst), plain(FAULT[1].load(Ordering::SeqCst) as u64));
                        let after: Vec<[u64; 4]> = globals.iter().map(|&g| place(g).read_unaligned().map(plain)).collect();
                        globals.iter().zip(&kept).rev().for_each(|(&g, k)| place(g).write_unaligned(*k));
                        let wrote: Vec<(usize, u64)> =
                            memory().iter().zip(template).enumerate().filter(|(_, (a, b))| a != b).map(|(i, (a, _))| (i, plain(*a))).collect();
                        left.0 = left.0.map(plain);
                        (left, fault, after, wrote)
                    }
                };
                let x = go(first.base(), a, &given);
                let y = go(second.base(), b, &given);
                if x.1.0 != 0 && x.1.0 == y.1.0 {
                    // Both at the same kind: which of two bad addresses comes
                    // first, and what was written before, says nothing.
                    continue;
                }
                let kept = x.0.0[10..] == y.0.0[10..];
                if x.1.0 != y.1.0 || x.2 != y.2 || x.3 != y.3 || !kept {
                    let what = match () {
                        _ if x.1.0 != y.1.0 => format!("faults {:x?} and {:x?}", x.1, y.1),
                        _ if !kept => "registers it has to keep".into(),
                        _ if x.2 != y.2 => format!("variables {:x?} and {:x?} of {globals:x?}", x.2, y.2),
                        _ => format!("bytes written {:x?} and {:x?}, given {:x?}", x.3, y.3, &given.0[..8]),
                    };
                    wrong.push(format!("title+{:#x}: {what}", m.old));
                    break;
                }
                whole += 1;
                let mut other = given;
                other.0[4] = !given.0[4];
                let z = go(first.base(), a, &other);
                // Floats of xmm0 that differ: none of the two a number, which
                // the order of a product's factors decides, or else.
                let nan = |f: u32| f32::from_bits(f).is_nan();
                for (f, g) in words(&x.0.0[2..4]).into_iter().zip(words(&y.0.0[2..4])).filter(|(f, g)| f != g) {
                    floats[usize::from(!(nan(f) && nan(g)))] += 1;
                }
                if samples < 2 && x.0.0[2..4] != y.0.0[2..4] {
                    samples += 1;
                    println!("title+{:#x}: xmm0 {:08x?} and {:08x?}", m.old, words(&x.0.0[2..4]), words(&y.0.0[2..4]));
                }
                for r in 0..9 {
                    let at = if r == 0 { 0 } else { r + 1 };
                    differ[r] |= x.0.0[at] ^ y.0.0[at];
                    rubbish[r] |= x.0.0[at] ^ z.0.0[at];
                }
            }
            same_runs += whole;
            if whole == 0 {
                never.push(format!("{:x}", m.old));
            }
            let bits = |d: &[u64]| d.iter().map(|d| format!("{d:x}")).collect::<Vec<_>>().join(":");
            if differ[0] & !rubbish[0] != 0 {
                lists.entry("rax").or_default().push(format!("{:x}({})", m.old, bits(&[differ[0] & !rubbish[0]])));
            } else if differ[0] != 0 {
                lists.entry("rax, rubbish in the original too").or_default().push(format!("{:x}", m.old));
            }
            if differ[1..3] != [0, 0] {
                let [nans, other] = floats;
                lists.entry("xmm0").or_default().push(format!("{:x}({}; {nans} floats NaN in both, {other} not)", m.old, bits(&differ[1..3])));
            }
            if differ[0] & !rubbish[0] != 0 && differ[1..3] != [0, 0] {
                lists.entry("BOTH rax and xmm0").or_default().push(format!("{:x}", m.old));
            }
            for (r, name) in [(3, "xmm1"), (5, "xmm2"), (7, "xmm3")] {
                if differ[r..r + 2] != [0, 0] {
                    lists.entry(name).or_default().push(format!("{:x}", m.old));
                }
            }
        }
        let all = live.map.moved.iter().filter(|m| m.other.is_some()).count();
        println!("{all} units with other code, {ran} run alone, {same_runs} runs to the end in both; not alone: {not_alone:?}");
        println!("never to the end: {} {}", never.len(), never.join(" "));
        for (what, which) in &lists {
            println!("another {what}: {} {}", which.len(), which.join(" "));
        }
        println!("WRONG: {} {wrong:#?}", wrong.len());
        assert!(ran != 0 && wrong.is_empty());
    }

    static DETOURED: AtomicUsize = AtomicUsize::new(0);
    static SEEN: AtomicUsize = AtomicUsize::new(0);
    extern "system" fn around(a: u64, b: u64, c: u64, d: u64) -> u64 {
        SEEN.fetch_add(1, Ordering::Relaxed);
        // SAFETY: the function the detour was placed in.
        let original: extern "system" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(DETOURED.load(Ordering::Relaxed)) };
        !original(a, b, c, d)
    }

    /// What each way to a function of ours costs a call of the engine's: the
    /// hook (a jump over the function's begin, and one through a page of
    /// ours), the slot's entry, and a call through the slot.
    #[test]
    #[ignore = "a measurement"]
    fn what_the_ways_to_our_function_cost() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, VirtualAlloc};
        const AWAY: usize = 0x1000;
        const CALLS: usize = 1 << 16;
        // SAFETY: memory of its own, written before it runs.
        let code = unsafe { VirtualAlloc(std::ptr::null(), 4 << 20, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) } as usize;
        assert_ne!(code, 0);
        let put = |at: usize, bytes: &[u8]| {
            // SAFETY: inside that memory.
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), (code + at) as *mut u8, bytes.len()) };
        };
        let near = |op: &[u8], at: usize, to: usize| {
            put(at, op);
            put(at + op.len(), &(to.wrapping_sub(at + op.len() + 4) as u32).to_le_bytes());
        };
        // 64 functions of ours, the ways to them, each on pages of its own.
        const MANY: usize = 64;
        for i in 0..MANY {
            let (ours, slot) = (0x1_0000 + i * 64, 0x2_0000 + i * 8);
            put(ours, &[0x48, 0xFF, 0xC0, 0xC3]);
            put(slot, &(code + ours).to_le_bytes());
            near(&[0xFF, 0x25], 0x3_0000 + i * 8, slot);
            let relay = 0x4_0000 + i * 48;
            near(&[0xE9], 0x10_0000 + i * AWAY * 4, relay);
            put(relay, &JUMP);
            put(relay + 6, &(code + ours).to_le_bytes());
        }
        // sub rsp, 28h; 256 calls; add rsp, 28h; ret.
        let caller = |at: usize, op: &[u8], to: &dyn Fn(usize) -> usize| {
            put(at, &[0x48, 0x83, 0xEC, 0x28]);
            let mut next = at + 4;
            for i in 0..256 {
                near(op, next, to(i * 37 % MANY));
                next += op.len() + 4;
            }
            put(next, &[0x48, 0x83, 0xC4, 0x28, 0xC3]);
        };
        caller(0x8000, &[0xE8], &|i| 0x10_0000 + i * AWAY * 4);
        caller(0x9000, &[0xE8], &|i| 0x3_0000 + i * 8);
        caller(0xA000, &[0xFF, 0x15], &|i| 0x2_0000 + i * 8);
        caller(0xB000, &[0xE8], &|i| 0x1_0000 + i * 64);
        for (what, at) in [("hook", 0x8000), ("entry and slot", 0x9000), ("call through the slot", 0xA000), ("direct", 0xB000)] {
            // SAFETY: the code just written.
            let run: extern "system" fn() = unsafe { std::mem::transmute(code + at) };
            let round = || {
                let start = std::time::Instant::now();
                (0..CALLS / 256).for_each(|_| run());
                start.elapsed()
            };
            let best = (0..2000).map(|_| round()).min().unwrap();
            println!("{what}: {:.2} ns a call", best.as_nanos() as f64 / CALLS as f64);
        }
    }

    /// `LARP_TEST_IMAGE=<the title's program> LARP_REBUILT_IMAGE=<rebuilt>
    /// cargo test -p larp-loader --lib -- rebuilt --ignored --nocapture`.
    #[test]
    #[ignore = "needs LARP_TEST_IMAGE and LARP_REBUILT_IMAGE"]
    fn the_engines_functions_give_the_same_from_their_new_places() {
        let call = |at: usize, with: [u64; 4]| {
            let mut out = [0u64; 3];
            // SAFETY: a function that only computes.
            unsafe { run(at, &with, &mut out) };
            out
        };
        let read = |name: &str| std::fs::read(std::env::var_os(name).expect(name)).unwrap();
        let file = read("LARP_TEST_IMAGE");
        let original = crate::prepare(&file).unwrap();
        let rebuilt = prepare_rebuilt(&read("LARP_REBUILT_IMAGE"), original.original_hash).unwrap();
        let folder = std::env::temp_dir().join("larp-rebuilt-test");
        let first = crate::load(&original, &folder).unwrap();
        let second = crate::load(&rebuilt, &folder).unwrap();
        assert_ne!(first.base(), second.base());
        let live = LIVE.get().unwrap();
        assert_eq!(live.base, second.base());

        let data = first.info().sections.iter().find(|s| s.name.starts_with(".rdata")).unwrap();
        let constants = first.base() + data.rva as usize..first.base() + (data.rva + data.virtual_size) as usize;
        let found: Vec<(Moved, bool)> = live
            .map
            .moved
            .iter()
            .filter_map(|&m| only_computes(first.base() + m.old as usize, m.len as usize, &constants).map(|c| (m, c)))
            .collect();
        let others = found.iter().filter(|f| f.0.other.is_some()).count();
        println!("{} functions that only compute, {} of them with constants, {others} with other code now", found.len(), found.iter().filter(|f| f.1).count());
        assert!(found.len() > 100);

        // One with a hook of ours, one with its first bytes replaced by a
        // constant, as the app does it: at the addresses of the original.
        let long = |m: &Moved| {
            // SAFETY: a unit of the mapped image.
            let bytes = unsafe { std::slice::from_raw_parts((first.base() + m.old as usize) as *const u8, m.len as usize) };
            let mut d = Decoder::with_ip(64, bytes, 0, DecoderOptions::NONE);
            let mut len = 0;
            while len < 5 && d.can_decode() {
                let i = d.decode();
                // One that sets all of rax first: a hook of ours leaves
                // something else there than the caller here.
                let sets = matches!(i.mnemonic(), iced_x86::Mnemonic::Mov | iced_x86::Mnemonic::Movzx | iced_x86::Mnemonic::Lea)
                    && matches!(i.op0_register(), iced_x86::Register::EAX | iced_x86::Register::RAX);
                if len == 0 && !sets {
                    return None;
                }
                if i.is_ip_rel_memory_operand() || i.op0_kind() == OpKind::NearBranch64 {
                    return None;
                }
                len = d.position();
            }
            (len >= 5 && m.len as usize > len + 8).then(|| bytes[..len].to_vec())
        };
        let linkable = |m: &Moved| live.map.link(m.old, false).is_some();
        let candidates = found.iter().filter(|f| f.0.other.is_none() && long(&f.0).is_some());
        println!("to link for this test: {}", candidates.take(12).map(|f| format!("{:x}", f.0.old)).collect::<Vec<_>>().join(" "));
        // Linked, where the image has a slot for one of them.
        let by_slot = found.iter().filter(|f| linkable(&f.0)).filter_map(|f| long(&f.0).map(|bytes| (f.0, bytes))).next();
        let mut hookable = found.iter().filter(|f| !linkable(&f.0)).filter(|f| f.0.other.is_none()).filter_map(|f| long(&f.0).map(|bytes| (f.0, bytes)));
        let linked = by_slot.is_some();
        let (hooked, entry) = by_slot.or_else(|| hookable.next()).unwrap();
        let (patched, _) = hookable.next().unwrap();
        // SAFETY: mapped code nothing runs, of which the bytes are these.
        unsafe {
            crate::detour(second.base() + hooked.old as usize, &entry, &[], around as *const () as usize, &DETOURED).unwrap();
            if linked {
                let again = crate::replace(second.base() + hooked.old as usize, &entry, around as *const () as usize);
                assert!(matches!(again, Err(crate::DetourError::Linked(_))));
                let code = |base: usize, rva: u32| std::slice::from_raw_parts((base + rva as usize) as *const u8, hooked.len as usize);
                assert_eq!(code(first.base(), hooked.old), code(second.base(), hooked.old));
            }
            // One call sent to ours, by the slot it has for itself.
            if let Some(l) = live.map.links.iter().find(|l| l.call) {
                let at = second.base() + l.old as usize;
                let old = (at as *const [u8; 5]).read_unaligned();
                crate::call_site(at, &old, around as *const () as usize).unwrap();
                assert_eq!((at as *const [u8; 5]).read_unaligned(), old);
                assert!(matches!(crate::call_site(at, &old, 1), Err(crate::DetourError::Linked(_))));
            }
            // Changes the rebuild made: the first number asked for, the first
            // way filled, all others not, and one more written otherwise.
            let there = |c: &Change| std::slice::from_raw_parts((second.base() + c.old as usize) as *const u8, c.was.len()).to_vec();
            let (numbers, ways): (Vec<&Change>, Vec<&Change>) = live.map.changes.iter().partition(|c| c.slot == 0);
            if let ([asked, _, other, ..], [way, ..]) = (&numbers[..], &ways[..]) {
                crate::patch(second.base() + asked.old as usize, &there(asked), &asked.new).unwrap();
                assert_eq!(there(asked), asked.new, "who reads the old code finds the new number");
                let mut new = other.new.clone();
                new[0] ^= 1;
                crate::patch(second.base() + other.old as usize, &there(other), &new).unwrap();
                let (at, old) = (second.base() + way.old as usize, there(way));
                if way.new[0] == 0xE8 {
                    crate::call_stub(at, &old, &[0xC3]).unwrap();
                } else {
                    crate::replace(at, &old, around as *const () as usize).unwrap();
                }
                assert_eq!(there(way), old, "nothing is written for a way");
            }
            let at = second.base() + patched.old as usize;
            let old = std::slice::from_raw_parts(at as *const u8, patched.len as usize).to_vec();
            let mut new = vec![0xB8, 0x39, 0x05, 0, 0, 0xC3];
            new.resize(old.len(), 0xCC);
            crate::patch(at, &old, &new).unwrap();
            carry_over().unwrap();
        }
        let copied = |c: &Change| {
            let unit = live.map.unit(c.old).unwrap();
            let at = second.base() + (unit.new + c.old - unit.old) as usize;
            // SAFETY: the unit's copy in the mapped image.
            unsafe { std::slice::from_raw_parts(at as *const u8, c.was.len()).to_vec() }
        };
        let (mut numbers, mut ways) = (0, 0);
        for c in &live.map.changes {
            let n = if c.slot == 0 { &mut numbers } else { &mut ways };
            let mut want = if *n == 0 { c.new.clone() } else { c.was.clone() };
            if c.slot == 0 && *n == 2 {
                want = c.new.clone();
                want[0] ^= 1;
            }
            assert_eq!(copied(c), want, "{}", c.name);
            *n += 1;
        }
        println!("{numbers} numbers and {ways} ways changed by the rebuild: there where asked for, put back where not");

        // Each linked call goes to its entry, and from there to ours or to what
        // the original's calls: a function's entry if that is linked itself.
        let distance = |at: usize| {
            // SAFETY: a call or an entry in the mapped image.
            let distance = unsafe { (at as *const i32).read_unaligned() };
            (at + 4).wrapping_add_signed(distance as isize)
        };
        for (n, l) in live.map.links.iter().filter(|l| l.call).enumerate() {
            let unit = live.map.unit(l.old).unwrap();
            let entry = distance(second.base() + (unit.new + l.old - unit.old) as usize + 1);
            assert_eq!(entry, second.base() + l.entry as usize, "{}", l.name);
            // SAFETY: the slot the entry names.
            let to = unsafe { (distance(entry + 2) as *const usize).read() };
            let callee = distance(first.base() + l.old as usize + 1) - first.base();
            let engine = second.base() + live.map.to_new(callee as u32) as usize;
            assert_eq!(to, if n == 0 { around as *const () as usize } else { engine }, "{}", l.name);
        }
        println!("{} calls linked by themselves", live.map.links.iter().filter(|l| l.call).count());
        if linked {
            assert_eq!(DETOURED.load(Ordering::Relaxed), second.base() + hooked.new as usize);
            let own = call(second.base() + hooked.new as usize, [1, 2, 3, 4]);
            assert_eq!(own, call(first.base() + hooked.old as usize, [1, 2, 3, 4]), "the engine's own");
            println!("title+{:#x} is linked, of {} that can be", hooked.old, live.map.links.len());
        }

        let mut dice = Dice(1);
        let mut calls = 0u64;
        let mut other_rest = std::collections::BTreeSet::new();
        for (m, _) in &found {
            for round in 0..64 {
                // Small numbers for the jump tables, floats, any bits.
                let with: [u64; 4] = std::array::from_fn(|_| match round % 3 {
                    0 => dice.roll() % 40,
                    1 => u64::from(((dice.roll() as i32 as f32) / 65536.0).to_bits()),
                    _ => dice.roll(),
                });
                let x = call(first.base() + m.old as usize, with);
                let y = call(second.base() + live.map.to_new(m.old) as usize, with);
                if *m == hooked {
                    // What a Rust function leaves in xmm0 is its own.
                    assert_eq!(!x[0], y[0], "the hooked function");
                } else if *m == patched {
                    assert_eq!(y[0], 0x539, "the patched function");
                } else if m.other.is_some() && x != y {
                    // Right if no caller takes what differs: for who made it
                    // to show. One of the two registers has the result.
                    let half = x[0] as u32 == y[0] as u32;
                    assert!(half || x[1..] == y[1..], "title+{:#x} of {with:x?}: {x:x?}, {y:x?}", m.old);
                    let what = match (x[0] == y[0], half) {
                        (true, _) => "xmm0",
                        (_, true) if x[1..] == y[1..] => "the upper half of rax",
                        (_, true) => "xmm0 and the upper half of rax",
                        _ => "rax",
                    };
                    other_rest.insert((what, m.old));
                } else {
                    assert_eq!(x, y, "title+{:#x} of {with:x?}", m.old);
                }
                calls += 1;
            }
        }
        assert!(SEEN.load(Ordering::Relaxed) >= 64);
        for what in ["xmm0", "the upper half of rax", "xmm0 and the upper half of rax", "rax"] {
            let which: Vec<_> = other_rest.iter().filter(|o| o.0 == what).map(|o| format!("{:x}", o.1)).collect();
            if !which.is_empty() {
                println!("{} with other code leave something else in {what}: {}", which.len(), which.join(" "));
            }
        }

        // What a call costs over code as spread out as this, in random order:
        // the best of many rounds, for comparing one run with another.
        let mut all: Vec<usize> = found.iter().map(|f| second.base() + live.map.to_new(f.0.old) as usize).collect();
        for i in (1..all.len()).rev() {
            all.swap(i, dice.roll() as usize % (i + 1));
        }
        let mut best = std::time::Duration::MAX;
        for _ in 0..200 {
            let start = std::time::Instant::now();
            for &at in &all {
                std::hint::black_box(call(at, [1, 2, 3, 4]));
            }
            best = best.min(start.elapsed());
        }
        println!("{:.1} ns a call at best", best.as_nanos() as f64 / all.len() as f64);

        // What something outside reaches has its jump already; what a call
        // costs by way of it.
        let reached: Vec<_> = found.iter().map(|f| f.0).filter(|m| m.reached && *m != hooked && *m != patched).collect();
        if !reached.is_empty() {
            let before = FAULTS.load(Ordering::Relaxed);
            for m in &reached {
                let with = [1, 2, 3, 4];
                assert_eq!(call(first.base() + m.old as usize, with), call(second.base() + m.old as usize, with));
            }
            assert_eq!(FAULTS.load(Ordering::Relaxed), before);
            let time = |by: &dyn Fn(&Moved) -> u32| {
                // Often enough for the clock.
                let places = reached.iter().cycle().take(10_000);
                let all: Vec<usize> = places.map(|m| second.base() + by(m) as usize).collect();
                let rounds = (0..500).map(|_| {
                    let start = std::time::Instant::now();
                    for &at in &all {
                        std::hint::black_box(call(at, [1, 2, 3, 4]));
                    }
                    start.elapsed()
                });
                rounds.min().unwrap().as_nanos() as f64 / all.len() as f64
            };
            let (direct, jump) = (time(&|m| m.new), time(&|m| m.old));
            println!("{} reached from outside: no fault, {direct:.2} ns a call, {jump:.2} ns by the jump", reached.len());
        }

        // What our code patched can be read in the old code, whatever runs.
        // SAFETY: the old code stays readable.
        assert_eq!(unsafe { ((second.base() + patched.old as usize + 1) as *const u32).read_unaligned() }, 0x539);

        // On large pages, if asked for: the code where the image would have
        // it, not to be written, and known to Windows for unwinding.
        if crate::largepages::wanted() {
            use windows_sys::Win32::System::Diagnostics::Debug::RtlLookupFunctionEntry;
            use windows_sys::Win32::System::Memory::{MEM_MAPPED, MEMORY_BASIC_INFORMATION, VirtualQuery};
            let code = crate::largepages::placed().expect("the code is on large pages");
            assert_eq!(code.start, (second.base() + live.map.back[0].new as usize) & !0x1F_FFFF);
            let mut known = 0;
            for m in live.map.moved.iter().step_by(1009) {
                let (mut base, at) = (0, second.base() + m.new as usize);
                assert!(code.contains(&at));
                let mut about = MEMORY_BASIC_INFORMATION::default();
                // SAFETY: plain questions about mapped code.
                let entry = unsafe {
                    VirtualQuery(at as *const _, &mut about, size_of_val(&about));
                    RtlLookupFunctionEntry(at as u64, &mut base, std::ptr::null_mut())
                };
                assert_eq!((about.Type, about.Protect), (MEM_MAPPED, PAGE_EXECUTE_READ));
                if !entry.is_null() {
                    // SAFETY: the entry found.
                    assert_eq!((base as usize, unsafe { (*entry).BeginAddress }), (second.base(), m.new));
                    known += 1;
                }
            }
            assert!(known > 200, "{known}");
            println!("on {} large pages, {known} functions known to Windows", code.len() >> 21);
        }

        // By the old address: one fault a place, then jumps.
        let sample: Vec<_> = found.iter().step_by(found.len() / 50).filter(|f| f.0 != hooked && f.0 != patched && !f.0.reached).collect();
        for round in 0..2 {
            let before = FAULTS.load(Ordering::Relaxed);
            for (m, _) in &sample {
                let with = [1, 2, 3, 4];
                assert_eq!(call(first.base() + m.old as usize, with), call(second.base() + m.old as usize, with));
            }
            let faults = FAULTS.load(Ordering::Relaxed) - before;
            println!("{} calls by old addresses: {faults} faults", sample.len());
            assert_eq!(faults as usize, if round == 0 { sample.len() } else { 0 });
        }
        println!("{calls} calls gave the same from both places");

        // Behind the first instruction of some: a jump each, then no fault.
        let inside: Vec<_> = sample
            .iter()
            .filter_map(|(m, _)| {
                // SAFETY: a unit of the mapped image.
                let bytes = unsafe { std::slice::from_raw_parts((first.base() + m.old as usize) as *const u8, m.len as usize) };
                let len = Decoder::with_ip(64, bytes, 0, DecoderOptions::NONE).decode().len() as u32;
                (m.other.is_none() && len >= 5 && m.len >= len + 5).then_some(m.old + len)
            })
            .collect();
        assert!(!inside.is_empty());
        let before = FAULTS.load(Ordering::Relaxed);
        for _ in 0..3 {
            for &rva in &inside {
                let with = [1, 2, 3, 4];
                assert_eq!(call(first.base() + rva as usize, with), call(second.base() + rva as usize, with));
            }
        }
        assert_eq!(FAULTS.load(Ordering::Relaxed) - before, inside.len() as u64);
        let entries = &ENTRIES[..ENTRY_COUNT.load(Ordering::Relaxed)];
        assert_eq!(entries.len(), sample.len() + inside.len());
        assert!(entries.iter().all(|e| e.2.load(Ordering::Relaxed)));
        for entry in entries {
            assert_eq!(entered_by(live, entry.1.load(Ordering::Relaxed)).0, "our code");
        }
        // The engine's own callers, by where they return to.
        let code = |m: &Moved| (second.base() + m.new as usize, m.len as usize);
        let mut kinds = std::collections::BTreeMap::new();
        for m in live.map.moved.iter().step_by(997) {
            let (at, len) = code(m);
            // SAFETY: a unit of the mapped image.
            let bytes = unsafe { std::slice::from_raw_parts(at as *const u8, len) };
            for i in &mut Decoder::with_ip(64, bytes, at as u64, DecoderOptions::NONE) {
                let want = match i.flow_control() {
                    iced_x86::FlowControl::IndirectCall => "the engine, through a pointer",
                    iced_x86::FlowControl::Call => "the engine, directly",
                    _ => continue,
                };
                let found = entered_by(live, i.next_ip() as usize).0;
                *kinds.entry((want, found)).or_insert(0) += 1;
            }
        }
        println!("{kinds:?}");
        let wrong: i32 = kinds.iter().filter(|k| k.0.0 != k.0.1).map(|k| k.1).sum();
        assert!(wrong * 50 < kinds.values().sum::<i32>(), "{kinds:?}");
        println!("{} places inside units: one fault each", inside.len());
        let name = crate::locate(second.base() + hooked.new as usize);
        assert!(name.ends_with(&format!("+{:#x} [moved code, now +{:#x}]", hooked.old, hooked.new)), "{name}");
        let name = crate::locate(second.base() + data.rva as usize);
        assert!(name.ends_with(&format!("+{:#x} [data]", data.rva)), "{name}");
    }
}
