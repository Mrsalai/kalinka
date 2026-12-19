//! Every call from the title into the console's graphics interfaces
//! (`LARP_CALL_MAP=<folder>`): all of them, with no sampling, by method and by
//! the engine's function that made it, in the world and at loading apart.
//!
//! The title reaches our objects (device, lists, queues, fences, heaps and
//! the rest) only through their function tables, and the libraries around
//! them (`d3d12_xs`, `xg_xs`, `xmem`, the structure builder, pages of memory)
//! only through its imports. With the map on, every entry of those tables and
//! each of those imports is replaced at the start by a small piece of code
//! that notes the method and the address it returns to, and goes on to the
//! method. Normal runs have the tables as they are written in the source.
//!
//! The address noted is that of the call. A function that ends in a jump to a
//! method is found where it was called by name, and is the one counted; where
//! it was called by a pointer its caller is. Return address 0: not the title
//! (the layer itself, or another library).
//!
//! In the world: while frames draw at least 500 times, as the rest of the
//! layer tells it. `calls.tsv` is written every ten seconds with everything
//! so far, a line for the log every thirty with those thirty alone.

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// A function table: its name, where it is, its entries.
pub type TableAt = (&'static str, *const *const (), usize);

/// The most entries of one table; an id is `table * STRIDE + slot`.
const STRIDE: usize = 256;
const TABLES: usize = 32;
/// The imports', as one table.
const IMPORTS: usize = TABLES - 1;
/// Bytes of the code in front of one method.
const CODE: usize = 24;

static IMAGE: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static NAMES: Mutex<[&str; TABLES]> = Mutex::new([""; TABLES]);
static FUNCTIONS: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// The methods themselves, by id.
static METHODS: [AtomicUsize; TABLES * STRIDE] = [const { AtomicUsize::new(0) }; TABLES * STRIDE];

/// The frame, whether it is of the world, and the frames at loading and of
/// the world so far.
static FRAME: AtomicU64 = AtomicU64::new(1);
static WORLD: AtomicBool = AtomicBool::new(false);
static FRAMES: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// The calls of one method from one place.
struct Note {
    /// `(id + 1) << 32 | return address`; 0: free.
    key: AtomicU64,
    /// At loading, and in the world.
    calls: [AtomicU64; 2],
    /// Frames of the world with one, and the last such.
    frames: AtomicU64,
    last: AtomicU64,
}
const NOTES: usize = 4096;
/// A thread's, which it alone writes.
struct Notes([Note; NOTES]);

/// All that were made, and those whose thread has ended (the next one's).
static ALL: Mutex<Vec<&'static Notes>> = Mutex::new(Vec::new());
static SPARE: Mutex<Vec<&'static Notes>> = Mutex::new(Vec::new());
/// Calls for which a thread had no place left.
static LOST: AtomicU64 = AtomicU64::new(0);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Gives a thread's notes on at its end.
struct Mine(&'static Notes);
impl Drop for Mine {
    fn drop(&mut self) {
        NOW.set(None);
        lock(&SPARE).push(self.0);
    }
}

thread_local! {
    static NOW: Cell<Option<&'static Notes>> = const { Cell::new(None) };
    static MINE: Mine = {
        let spare = lock(&SPARE).pop();
        Mine(spare.unwrap_or_else(|| {
            // SAFETY: zero is a free note throughout. (Made in place: too
            // large for a stack.)
            let new: &'static Notes = Box::leak(unsafe { Box::<Notes>::new_zeroed().assume_init() });
            lock(&ALL).push(new);
            new
        }))
    };
}

impl Notes {
    fn add(&self, key: u64, world: bool, frame: u64) {
        let mut i = (key.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 52) as usize;
        for _ in 0..64 {
            let note = &self.0[i % NOTES];
            let there = note.key.load(Relaxed);
            if there == 0 {
                note.key.store(key, Relaxed);
            } else if there != key {
                i += 1;
                continue;
            }
            let more = |n: &AtomicU64| n.store(n.load(Relaxed) + 1, Relaxed);
            more(&note.calls[usize::from(world)]);
            if world && note.last.load(Relaxed) != frame {
                note.last.store(frame, Relaxed);
                more(&note.frames);
            }
            return;
        }
        LOST.fetch_add(1, Relaxed);
    }
}

/// Notes a call of method `id` that returns to `to`; the method.
extern "system" fn note(id: u32, to: usize) -> usize {
    let at = to.wrapping_sub(IMAGE[0].load(Relaxed));
    let at = if at < IMAGE[1].load(Relaxed) { at as u64 } else { 0 };
    // (A thread at its end has no place left to note in.)
    if let Some(mine) = NOW.get().or_else(|| {
        let mine = MINE.try_with(|m| m.0).ok();
        NOW.set(mine);
        mine
    }) {
        mine.add((u64::from(id) + 1) << 32 | at, WORLD.load(Relaxed), FRAME.load(Relaxed));
    }
    METHODS[id as usize].load(Relaxed)
}

/// Reached with a method's id in `eax` and the call otherwise as the title
/// made it: notes it and goes on to the method.
#[unsafe(naked)]
unsafe extern "system" fn noted() {
    core::arch::naked_asm!(
        "push rcx",
        "push rdx",
        "push r8",
        "push r9",
        "sub rsp, 0x68",
        "movups [rsp + 0x20], xmm0",
        "movups [rsp + 0x30], xmm1",
        "movups [rsp + 0x40], xmm2",
        "movups [rsp + 0x50], xmm3",
        "mov ecx, eax",
        "mov rdx, [rsp + 0x88]",
        "call {note}",
        "movups xmm0, [rsp + 0x20]",
        "movups xmm1, [rsp + 0x30]",
        "movups xmm2, [rsp + 0x40]",
        "movups xmm3, [rsp + 0x50]",
        "add rsp, 0x68",
        "pop r9",
        "pop r8",
        "pop rdx",
        "pop rcx",
        "jmp rax",
        note = sym note,
    )
}

/// Where the code in front of the methods lies (0: no room for it).
static ROOM: OnceLock<usize> = OnceLock::new();

/// The method itself, if `code` is what the map put in front of one: for calls
/// of ours that do not go by an object's table. (The table they are looked up
/// in is one constant with the title's, so the map's notes are in both.)
#[inline]
pub(crate) fn behind(code: usize) -> usize {
    match ROOM.get() {
        Some(&room) if room != 0 && code.wrapping_sub(room) < TABLES * STRIDE * CODE => METHODS[(code - room) / CODE].load(Relaxed),
        _ => code,
    }
}

/// The code that notes a call of `id` and goes on to `method`.
fn in_front_of(id: usize, method: usize) -> Option<usize> {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};
    // SAFETY: a plain allocation.
    let room = *ROOM.get_or_init(|| unsafe {
        VirtualAlloc(std::ptr::null(), TABLES * STRIDE * CODE, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize
    });
    if room == 0 {
        return None;
    }
    METHODS[id].store(method, Relaxed);
    // mov eax, id; mov r11, noted; jmp r11
    let mut bytes = [0xCCu8; CODE];
    bytes[0] = 0xB8;
    bytes[1..5].copy_from_slice(&(id as u32).to_le_bytes());
    bytes[5..7].copy_from_slice(&[0x49, 0xBB]);
    bytes[7..15].copy_from_slice(&(noted as *const () as usize).to_le_bytes());
    bytes[15..18].copy_from_slice(&[0x41, 0xFF, 0xE3]);
    let at = room + id * CODE;
    // SAFETY: inside the allocation, as sized above; nobody runs it yet.
    unsafe { (at as *mut u8).copy_from_nonoverlapping(bytes.as_ptr(), CODE) };
    Some(at)
}

fn folder() -> Option<&'static PathBuf> {
    static FOLDER: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOLDER.get_or_init(|| std::env::var_os("LARP_CALL_MAP").filter(|v| !v.is_empty()).map(PathBuf::from)).as_ref()
}

/// What the title is to import for `function`, called `name`: itself, or with
/// the map on the code that notes its calls.
pub fn import(name: &str, function: usize) -> usize {
    if folder().is_none() { function } else { import_noted(name, function) }
}

fn import_noted(name: &str, function: usize) -> usize {
    let mut functions = lock(&FUNCTIONS);
    if functions.len() == STRIDE {
        return function;
    }
    let id = IMPORTS * STRIDE + functions.len();
    let Some(code) = in_front_of(id, function) else { return function };
    functions.push(name.into());
    code
}

/// Puts the notes in front of every method of `tables`.
fn install(tables: &[TableAt]) -> Result<(), String> {
    use windows_sys::Win32::System::Memory::{PAGE_READWRITE, VirtualProtect};
    assert!(tables.len() <= IMPORTS);
    for (t, &(name, at, len)) in tables.iter().enumerate() {
        lock(&NAMES)[t] = name;
        let mut old = 0;
        // SAFETY: the table's own pages, which nothing reads yet.
        if unsafe { VirtualProtect(at.cast(), len * size_of::<usize>(), PAGE_READWRITE, &mut old) } == 0 {
            return Err(format!("the {name} table cannot be written"));
        }
        for slot in 0..len.min(STRIDE) {
            // SAFETY: an entry of a table of ours.
            unsafe {
                let entry = at.cast_mut().add(slot);
                let method = entry.read() as usize;
                if method == 0 {
                    continue;
                }
                let code = in_front_of(t * STRIDE + slot, method).ok_or("no memory for the notes")?;
                entry.write(code as *const ());
            }
        }
        // SAFETY: as above.
        unsafe { VirtualProtect(at.cast(), len * size_of::<usize>(), old, &mut old) };
    }
    Ok(())
}

/// Turns the map on if the run asked for it, with the tables of other crates
/// in `more`. Call before the title runs; its image is at `base`, `size` long.
pub fn start(base: usize, size: usize, more: &[TableAt]) {
    let Some(folder) = folder() else { return };
    if let Err(error) = std::fs::create_dir_all(folder) {
        tracing::error!(%error, "call map: off, its folder cannot be made");
        return;
    }
    IMAGE[0].store(base, Relaxed);
    IMAGE[1].store(size, Relaxed);
    let tables = [
        crate::device::map_tables(), crate::list::map_tables(), crate::queue::map_tables(), crate::fence::map_tables(),
        crate::descriptor::map_tables(), crate::dxgi::map_tables(), crate::pipeline::map_tables(), crate::query::map_tables(),
        crate::resource::map_tables(), crate::root::map_tables(), crate::signature::map_tables(), more.to_vec(),
    ]
    .concat();
    match install(&tables) {
        Ok(()) => tracing::info!(folder = %folder.display(), "call map: on, for {} tables and {} imports", tables.len(), lock(&FUNCTIONS).len()),
        Err(why) => tracing::error!("call map: {why}; what is missing is not counted"),
    }
}

/// The title begins a frame.
pub(crate) fn frame() {
    if folder().is_none() {
        return;
    }
    let world = crate::draw::world_drawn_for().is_some();
    WORLD.store(world, Relaxed);
    FRAME.fetch_add(1, Relaxed);
    FRAMES[usize::from(world)].fetch_add(1, Relaxed);
    static LAST: Mutex<Option<(Instant, u32)>> = Mutex::new(None);
    let mut last = lock(&LAST);
    let (at, n) = last.get_or_insert_with(|| (Instant::now(), 0));
    if at.elapsed() < Duration::from_secs(10) {
        return;
    }
    (*at, *n) = (Instant::now(), *n + 1);
    let line = (*n).is_multiple_of(3);
    let _ = std::thread::Builder::new().name("call map".into()).spawn(move || report(line));
}

/// The title's image, to tell functions by.
struct Image {
    base: usize,
    size: usize,
    /// Its function table: where, and its entries.
    functions: (usize, usize),
}

impl Image {
    /// # Safety
    /// A mapped image at `base`, `size` bytes, or nothing with a size of 0.
    unsafe fn at(base: usize, size: usize) -> Self {
        let mut image = Image { base, size, functions: (0, 0) };
        if size > 0x1000 {
            // The exception directory, the fourth of the optional header's.
            let directory = image.word(0x3C) + 0x18 + 0x70 + 3 * 8;
            image.functions = (image.word(directory), image.word(directory + 4) / 12);
        }
        image
    }

    fn bytes<const N: usize>(&self, at: usize) -> [u8; N] {
        if at.checked_add(N).is_none_or(|end| end > self.size) {
            return [0; N];
        }
        // SAFETY: inside the image, checked above; its headers, code and
        // function table are readable.
        unsafe { ((self.base + at) as *const [u8; N]).read_unaligned() }
    }

    fn word(&self, at: usize) -> usize {
        u32::from_le_bytes(self.bytes(at)) as usize
    }

    /// Where the function begins that has code at `at` (a part cut off from
    /// its function leads to it), or `at` itself.
    fn function(&self, at: usize) -> usize {
        let (table, n) = self.functions;
        let entry = |i: usize| [0, 4, 8].map(|o| self.word(table + i * 12 + o));
        let (mut low, mut high) = (0, n);
        while low < high {
            let mid = (low + high) / 2;
            if entry(mid)[0] <= at { low = mid + 1 } else { high = mid }
        }
        if low == 0 || at >= entry(low - 1)[1] {
            return at;
        }
        let [mut begin, _, mut unwind] = entry(low - 1);
        for _ in 0..8 {
            let [flags, _, codes, _] = self.bytes::<4>(unwind);
            if flags >> 3 & 4 == 0 {
                break;
            }
            let chained = unwind + 4 + (usize::from(codes) + 1 & !1) * 2;
            (begin, unwind) = (self.word(chained), self.word(chained + 8));
        }
        begin
    }

    /// Which function called a method that returns to `to`.
    fn caller(&self, to: usize) -> usize {
        let Some(call) = to.checked_sub(5) else { return 0 };
        if self.bytes::<1>(call) == [0xE8] {
            let mut target = to.wrapping_add_signed(self.word(call + 1) as u32 as i32 as isize);
            for _ in 0..4 {
                match self.bytes::<5>(target) {
                    [0xE9, ..] => target = (target + 5).wrapping_add_signed(self.word(target + 1) as u32 as i32 as isize),
                    // An import's jump is no function of the title's.
                    [0xFF, 0x25, ..] | [0x48, 0xFF, 0x25, ..] => return self.function(call),
                    _ => break,
                }
            }
            if target < self.size {
                return target;
            }
        }
        self.function(call)
    }
}

#[derive(Default, Clone, Copy)]
struct Sum {
    calls: [u64; 2],
    frames: u64,
}

/// Every call so far, by method and return address.
fn sums() -> BTreeMap<(usize, usize), Sum> {
    let mut sums: BTreeMap<(usize, usize), Sum> = BTreeMap::new();
    for notes in lock(&ALL).iter() {
        for n in &notes.0 {
            let key = n.key.load(Relaxed);
            if key != 0 {
                let sum = sums.entry(((key >> 32) as usize - 1, key as u32 as usize)).or_default();
                (0..2).for_each(|k| sum.calls[k] += n.calls[k].load(Relaxed));
                sum.frames += n.frames.load(Relaxed);
            }
        }
    }
    sums
}

fn report(line: bool) {
    static BEFORE: Mutex<(u64, BTreeMap<(usize, usize), Sum>)> = Mutex::new((0, BTreeMap::new()));
    static CALLERS: Mutex<Option<HashMap<usize, usize>>> = Mutex::new(None);
    let Some(folder) = folder() else { return };
    let frames = [&FRAMES[0], &FRAMES[1]].map(|f| f.load(Relaxed));
    let (sums, lost) = (sums(), LOST.load(Relaxed));
    // SAFETY: as `start` was told; it is never unmapped.
    let image = unsafe { Image::at(IMAGE[0].load(Relaxed), IMAGE[1].load(Relaxed)) };
    let mut callers = lock(&CALLERS);
    let callers = callers.get_or_insert_default();
    let mut caller = |at: usize| if at == 0 { 0 } else { *callers.entry(at).or_insert_with(|| image.caller(at)) };
    let (names, functions) = (*lock(&NAMES), lock(&FUNCTIONS).clone());
    let mut rows = format!(
        "table\tslot\treturns_to\tfunction\tloading\tworld\tworld_frames\tframes_loading={}\tframes_world={}\tlost={lost}\n",
        frames[0], frames[1]
    );
    for (&(id, at), s) in &sums {
        let (table, slot) = (id / STRIDE, id % STRIDE);
        let _ = match functions.get(slot).filter(|_| table == IMPORTS) {
            Some(name) => write!(rows, "import\t{name}"),
            None => write!(rows, "{}\t{slot}", names[table]),
        };
        let _ = writeln!(rows, "\t{at:08X}\t{:08X}\t{}\t{}\t{}", caller(at), s.calls[0], s.calls[1], s.frames.min(frames[1]));
    }
    // (Whole or not at all: the run may end while it is written.)
    let new = folder.join("calls.tmp");
    if let Err(error) = std::fs::write(&new, rows).and_then(|()| std::fs::rename(&new, folder.join("calls.tsv"))) {
        tracing::warn!(%error, "call map: not written");
    }
    if !line {
        return;
    }
    let mut before = lock(&BEFORE);
    let since = frames[1] - before.0;
    if since != 0 {
        let (mut ours, mut title) = (0, 0);
        let (mut tables, mut by): (BTreeMap<&str, u64>, HashMap<usize, u64>) = Default::default();
        for (key, s) in &sums {
            let n = s.calls[1] - before.1.get(key).map_or(0, |b| b.calls[1]);
            if key.1 == 0 {
                ours += n;
            } else if n != 0 {
                title += n;
                *tables.entry(if key.0 / STRIDE == IMPORTS { "import" } else { names[key.0 / STRIDE] }).or_default() += n;
                *by.entry(caller(key.1)).or_default() += n;
            }
        }
        let each = |n: u64| n as f64 / since as f64;
        let mut by: Vec<_> = by.into_iter().collect();
        by.sort_unstable_by_key(|&(f, n)| (std::cmp::Reverse(n), f));
        let tables: String = tables.iter().map(|(t, &n)| format!(" {t} {:.1}", each(n))).collect();
        let first: String = by.iter().take(12).map(|&(f, n)| format!(" {f:08X} {:.1}", each(n))).collect();
        tracing::info!(
            "call map, a frame of the world over {since}: {:.1} calls from {} functions of the title, {:.1} not from it, {lost} not noted; by interface:{tables}; by function:{first}",
            each(title), by.len(), each(ours)
        );
    }
    *before = (frames[1], sums);
}

#[cfg(test)]
mod tests {
    use super::*;

    extern "system" fn method(a: u64, b: f64, c: u64, d: f32, e: u64, f: u64) -> f64 {
        a as f64 + b + c as f64 + f64::from(d) + (e * f) as f64
    }
    type Method = extern "system" fn(u64, f64, u64, f32, u64, u64) -> f64;

    #[test]
    fn a_noted_call_reaches_its_method_with_its_arguments() {
        static TABLE: crate::object::Table<4> =
            crate::object::Table([std::ptr::null(), std::ptr::null(), std::ptr::null(), method as *const ()]);
        let at = TABLE.0.as_ptr();
        install(&[("test", at, 4)]).unwrap();
        // SAFETY: the entry as replaced, and a function, of the method's type.
        let (f, g): (Method, Method) =
            unsafe { (std::mem::transmute(at.add(3).read_volatile()), std::mem::transmute(import_noted("method", method as *const () as usize))) };
        assert_ne!(f as usize, method as *const () as usize);
        for _ in 0..3 {
            assert_eq!((f(1, 2.5, 3, 4.25, 5, 6), g(1, 2.5, 3, 4.25, 5, 6)), (40.75, 40.75));
        }
        let sums = sums();
        let of = |id: usize| sums.iter().filter(|(k, _)| k.0 == id).map(|(_, s)| s.calls[0]).sum::<u64>();
        assert_eq!((of(3), of(IMPORTS * STRIDE)), (3, 3));
        assert_eq!([behind(f as usize), behind(method as *const () as usize)], [method as *const () as usize; 2]);
    }

    #[test]
    fn calls_are_kept_by_place_and_frame_and_a_full_thread_says_so() {
        // SAFETY: as in `MINE`.
        let notes = unsafe { Box::<Notes>::new_zeroed().assume_init() };
        for frame in [5, 5, 6] {
            notes.add(7, true, frame);
        }
        notes.add(7, false, 7);
        let n = notes.0.iter().find(|n| n.key.load(Relaxed) == 7).unwrap();
        assert_eq!([&n.calls[0], &n.calls[1], &n.frames].map(|n| n.load(Relaxed)), [1, 3, 2]);
        let lost = LOST.load(Relaxed);
        (0..NOTES as u64 * 2).for_each(|k| notes.add((k + 1) << 32, false, 1));
        assert!(LOST.load(Relaxed) - lost >= NOTES as u64);
    }

    /// Code at 0x1000 called in four ways from a function at 0x2000, whose
    /// second part lies at 0x3000.
    #[test]
    fn a_call_is_the_functions_that_made_it() {
        let mut image = vec![0u8; 0x5000];
        let mut put = |at: usize, bytes: &[u8]| image[at..at + bytes.len()].copy_from_slice(bytes);
        let words = |w: &[u32]| w.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>();
        put(0x3C, &words(&[0x80]));
        put(0x80 + 0x18 + 0x70 + 24, &words(&[0x4000, 24]));
        put(0x4000, &words(&[0x2000, 0x2100, 0x4100, 0x3000, 0x3100, 0x4110]));
        put(0x4100, &[1, 0, 0, 0]);
        // Chained, behind one code and its filling.
        put(0x4110, &[1 | 4 << 3, 0, 1, 0, 0, 0, 0, 0]);
        put(0x4118, &words(&[0x2000, 0x2100, 0x4100]));
        let call = |at: u32, to: u32| [&[0xE8][..], &to.wrapping_sub(at + 5).to_le_bytes()].concat();
        put(0x2010, &call(0x2010, 0x1000)); // a function that jumps to the method
        put(0x2020, &call(0x2020, 0x1100)); // an import's jump
        put(0x2030, &call(0x2030, 0x1200)); // a jump to a function
        put(0x1100, &[0xFF, 0x25, 0, 0, 0, 0]);
        put(0x1200, &[&[0xE9][..], &(0x1000u32.wrapping_sub(0x1205)).to_le_bytes()].concat());
        // SAFETY: the bytes above, which outlive it.
        let image = unsafe { Image::at(image.as_ptr() as usize, image.len()) };
        assert_eq!([0x2015, 0x2025, 0x2035, 0x2046, 0x3010].map(|to| image.caller(to)), [0x1000, 0x2000, 0x1000, 0x2000, 0x2000]);
        assert_eq!(image.caller(0x3800), 0x37FB, "no function is known there");
    }
}
