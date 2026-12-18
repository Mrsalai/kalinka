//! Which code of the title calls which method of the graphics interface
//! (`LARP_CALL_MAP=<folder>`): all of them, with no sampling.
//!
//! The title reaches the device, the lists, the queues and the fences only
//! through their function tables. With the map on, every entry of those
//! tables is replaced at the start by a small piece of code that notes the
//! method and the address it returns to, and goes on to the method. The
//! tables of normal runs are as they are written in the source.
//!
//! A title function that ends in a jump to a method is not seen: the address
//! noted is its caller's. `calls.tsv` is written with each report of the
//! flush log: table, slot, return address in the title's image (0: code of
//! ours), calls, and the frames so far. Runs with it say nothing about speed.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// A function table: its name, where it is, its entries.
pub(crate) type TableAt = (&'static str, *const *const (), usize);

/// The most entries of one table; an id is `table * STRIDE + slot`.
const STRIDE: usize = 256;

static IMAGE: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static FOLDER: OnceLock<PathBuf> = OnceLock::new();
static NAMES: OnceLock<Vec<&'static str>> = OnceLock::new();
/// The methods themselves, by id.
static METHODS: OnceLock<Vec<usize>> = OnceLock::new();
static CALLS: Mutex<Option<HashMap<(u32, u32), u64>>> = Mutex::new(None);

struct Mine {
    calls: HashMap<(u32, u32), u64>,
    told: Instant,
}

thread_local! {
    static MINE: RefCell<Option<Mine>> = const { RefCell::new(None) };
}

/// Notes a call of method `id` that returns to `to`; the method.
extern "system" fn note(id: u32, to: usize) -> usize {
    let at = to.wrapping_sub(IMAGE[0].load(Relaxed));
    let at = if at < IMAGE[1].load(Relaxed) { at as u32 } else { 0 };
    // (A thread at its end has no place left to note in.)
    let _ = MINE.try_with(|mine| {
        let Ok(mut mine) = mine.try_borrow_mut() else { return };
        let mine = mine.get_or_insert_with(|| Mine { calls: HashMap::new(), told: Instant::now() });
        *mine.calls.entry((id, at)).or_default() += 1;
        if mine.told.elapsed() >= Duration::from_millis(500) {
            mine.told = Instant::now();
            let mut all = CALLS.lock().unwrap_or_else(|e| e.into_inner());
            let all = all.get_or_insert_default();
            mine.calls.drain().for_each(|(k, n)| *all.entry(k).or_default() += n);
        }
    });
    METHODS.get().map_or(0, |m| m[id as usize])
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

/// Puts the notes in front of every method of `tables`. Call before the
/// title runs; its image is at `base`, `size` bytes.
fn install(base: usize, size: usize, tables: Vec<TableAt>) -> Result<(), String> {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, PAGE_READWRITE, VirtualAlloc, VirtualProtect,
    };
    // mov eax, id; mov r11, noted; jmp r11
    const CODE: usize = 24;
    IMAGE[0].store(base, Relaxed);
    IMAGE[1].store(size, Relaxed);
    let mut methods = vec![0usize; tables.len() * STRIDE];
    for (t, &(_, at, len)) in tables.iter().enumerate() {
        for slot in 0..len.min(STRIDE) {
            // SAFETY: an entry of a table of ours.
            methods[t * STRIDE + slot] = unsafe { at.add(slot).read() } as usize;
        }
    }
    // SAFETY: a plain allocation.
    let code = unsafe {
        VirtualAlloc(std::ptr::null(), methods.len() * CODE, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE)
    };
    if code.is_null() {
        return Err("no memory for the notes".into());
    }
    let _ = NAMES.set(tables.iter().map(|t| t.0).collect());
    let _ = METHODS.set(methods.clone());
    for (t, &(name, at, len)) in tables.iter().enumerate() {
        let mut old = 0;
        // SAFETY: the table's own pages, which nothing reads yet.
        if unsafe { VirtualProtect(at.cast(), len * size_of::<usize>(), PAGE_READWRITE, &mut old) } == 0 {
            return Err(format!("the {name} table cannot be written"));
        }
        for slot in 0..len.min(STRIDE) {
            let id = t * STRIDE + slot;
            // (The first three are asked of by anyone who holds an object.)
            if methods[id] == 0 || slot < 3 {
                continue;
            }
            let mut bytes = [0xCCu8; CODE];
            bytes[0] = 0xB8;
            bytes[1..5].copy_from_slice(&(id as u32).to_le_bytes());
            bytes[5..7].copy_from_slice(&[0x49, 0xBB]);
            bytes[7..15].copy_from_slice(&(noted as *const () as usize).to_le_bytes());
            bytes[15..18].copy_from_slice(&[0x41, 0xFF, 0xE3]);
            // SAFETY: inside the allocation and the table, as sized above.
            unsafe {
                let to = code.cast::<u8>().add(id * CODE);
                to.copy_from_nonoverlapping(bytes.as_ptr(), CODE);
                at.cast_mut().add(slot).write(to.cast::<()>().cast_const());
            }
        }
        // SAFETY: as above.
        unsafe { VirtualProtect(at.cast(), len * size_of::<usize>(), old, &mut old) };
    }
    Ok(())
}

/// Turns the map on if the run asked for it. Call before the title runs.
pub fn start(base: usize, size: usize) {
    let Some(folder) = std::env::var_os("LARP_CALL_MAP").filter(|v| !v.is_empty()).map(PathBuf::from) else { return };
    if let Err(error) = std::fs::create_dir_all(&folder) {
        tracing::error!(%error, "call map: off, its folder cannot be made");
        return;
    }
    let tables =
        [crate::device::map_tables(), crate::list::map_tables(), crate::queue::map_tables(), crate::fence::map_tables()];
    match install(base, size, tables.concat()) {
        Ok(()) => {
            tracing::info!(folder = %folder.display(), "call map: on, this run's timings mean nothing");
            let _ = FOLDER.set(folder);
        }
        Err(why) => tracing::error!("call map: off: {why}"),
    }
}

/// Writes every call seen so far.
pub(crate) fn report(frames: u64) {
    static FRAMES: AtomicU64 = AtomicU64::new(0);
    let (Some(folder), Some(names)) = (FOLDER.get(), NAMES.get()) else { return };
    let frames = FRAMES.fetch_add(frames, Relaxed) + frames;
    let mut rows = format!("table\tslot\treturns_to\tcalls\tframes={frames}\n");
    {
        let calls = CALLS.lock().unwrap_or_else(|e| e.into_inner());
        let mut calls: Vec<_> = calls.iter().flatten().map(|(&k, &n)| (k, n)).collect();
        calls.sort_unstable();
        for ((id, at), n) in calls {
            let _ = writeln!(rows, "{}\t{}\t{at:08X}\t{n}", names[id as usize / STRIDE], id as usize % STRIDE);
        }
    }
    if let Err(error) = std::fs::write(folder.join("calls.tsv"), rows) {
        tracing::warn!(%error, "call map: not written");
    }
}

#[test]
fn a_noted_call_reaches_its_method_with_its_arguments() {
    extern "system" fn method(a: u64, b: f64, c: u64, d: f32, e: u64, f: u64) -> f64 {
        a as f64 + b + c as f64 + f64::from(d) + (e * f) as f64
    }
    static TABLE: crate::object::Table<4> =
        crate::object::Table([std::ptr::null(), std::ptr::null(), std::ptr::null(), method as *const ()]);
    let at = TABLE.0.as_ptr();
    install(1, usize::MAX >> 1, vec![("test", at, 4)]).unwrap();
    // SAFETY: the entry as replaced, of the method's type.
    let f: extern "system" fn(u64, f64, u64, f32, u64, u64) -> f64 = unsafe { std::mem::transmute(at.add(3).read_volatile()) };
    assert_ne!(f as usize, method as *const () as usize);
    for _ in 0..3 {
        assert_eq!(f(1, 2.5, 3, 4.25, 5, 6), 40.75);
    }
    let seen: u64 = MINE.with_borrow(|m| m.as_ref().map_or(0, |m| m.calls.values().sum()));
    assert_eq!(seen, 3);
}
