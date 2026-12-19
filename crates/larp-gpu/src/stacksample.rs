//! Stack sampler (`LARP_SAMPLE=<folder>`): where the translation threads
//! and the submitting thread are, a thousand times a second, each with its
//! callers. Every ten seconds the stacks go to `stacks-<n>.txt` with their
//! counts, as offsets in their modules (`stacks.py` names them). The files
//! name the modules with their full paths, so look at them before passing
//! them on, and those of an earlier run in the same folder are written over.
//!
//! A thread is stopped only while its registers and the used part of its
//! stack are copied. Nothing is allocated and no lock is taken in that
//! time, as the stopped thread may hold any of them. The callers are found
//! afterwards, from the copy.

use std::collections::HashMap;
use std::fmt::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle};
use windows_sys::Win32::System::Diagnostics::Debug::{
    CONTEXT, CONTEXT_FULL_AMD64, GetThreadContext, RtlLookupFunctionEntry, RtlVirtualUnwind, UNW_FLAG_NHANDLER,
};
use windows_sys::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW,
    GetModuleHandleExW,
};
use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_READWRITE, VirtualQuery};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThread, GetCurrentThreadStackLimits, ResumeThread, SetThreadPriority, SuspendThread,
    THREAD_PRIORITY_TIME_CRITICAL,
};

/// The threads sampled, by what they do.
pub const TRANSLATE: u8 = 0;
pub const SUBMIT: u8 = 1;
/// The title's threads that record.
pub const ENGINE: u8 = 2;
const GROUPS: [&str; 3] = ["translate", "submit", "engine"];

/// Frames kept of a stack, and the part of it copied.
const DEPTH: usize = 64;
const COPIED: usize = 64 << 10;
/// Room after the copy for what an unwind step may read past it.
const SLACK: usize = 2 << 20;

struct Thread {
    handle: usize,
    group: u8,
    top: usize,
}
static THREADS: Mutex<Vec<Thread>> = Mutex::new(Vec::new());
static BINDS: AtomicU64 = AtomicU64::new(0);

fn folder() -> Option<&'static PathBuf> {
    static FOLDER: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOLDER.get_or_init(|| std::env::var_os("LARP_SAMPLE").filter(|v| !v.is_empty()).map(PathBuf::from)).as_ref()
}

/// A bind was made: tells the world from the menus in the files.
#[inline]
pub fn bound() {
    if folder().is_some() {
        BINDS.fetch_add(1, Relaxed);
    }
}

/// The calling thread is sampled from now on, as one of `group`.
#[inline]
pub fn join(group: u8) {
    thread_local!(static JOINED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    if folder().is_none() || JOINED.replace(true) {
        return;
    }
    let (mut low, mut top, mut handle) = (0usize, 0usize, std::ptr::null_mut());
    // SAFETY: the calling thread's own limits and a handle to it.
    let held = unsafe {
        GetCurrentThreadStackLimits(&mut low, &mut top);
        DuplicateHandle(GetCurrentProcess(), GetCurrentThread(), GetCurrentProcess(), &mut handle, 0, 0, DUPLICATE_SAME_ACCESS)
    };
    if held == 0 {
        return;
    }
    THREADS.lock().unwrap_or_else(|e| e.into_inner()).push(Thread { handle: handle as usize, group, top });
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new().name("stack sampler".into()).spawn(run);
    });
}

#[repr(C, align(16))]
struct Context(CONTEXT);

/// The callers of the thread whose registers and stack were copied:
/// `stack[at..at + used]` is what lay at `from`.
fn unwind(ctx: &mut CONTEXT, from: usize, at: usize, used: usize, frames: &mut Vec<u64>) {
    let moved = |v: &mut u64| {
        if (*v as usize).wrapping_sub(from) < used {
            *v = (*v as usize - from + at) as u64;
        }
    };
    let inside = |v: u64| (v as usize).wrapping_sub(at) < used;
    moved(&mut ctx.Rsp);
    while frames.len() < DEPTH {
        for r in [&mut ctx.Rbp, &mut ctx.Rbx, &mut ctx.Rsi, &mut ctx.Rdi, &mut ctx.R12, &mut ctx.R13, &mut ctx.R14, &mut ctx.R15] {
            moved(r);
        }
        let pc = ctx.Rip;
        if pc == 0 || !inside(ctx.Rsp) {
            return;
        }
        let mut base = 0u64;
        // SAFETY: a plain lookup.
        let entry = unsafe { RtlLookupFunctionEntry(pc, &mut base, std::ptr::null_mut()) };
        if entry.is_null() {
            // Only the innermost function can be a leaf.
            if !frames.is_empty() {
                return;
            }
            frames.push(pc);
            // SAFETY: inside the copy.
            ctx.Rip = unsafe { (ctx.Rsp as *const u64).read_unaligned() };
            ctx.Rsp += 8;
            continue;
        }
        frames.push(pc);
        // A frame register must point into the copy, or the step would read elsewhere.
        // SAFETY: the function's own unwind data.
        let register = unsafe { ((base + u64::from((*entry).Anonymous.UnwindData)) as *const u8).add(3).read() } & 15;
        let frame = match register {
            0 => ctx.Rsp,
            3 => ctx.Rbx,
            5 => ctx.Rbp,
            6 => ctx.Rsi,
            7 => ctx.Rdi,
            12 => ctx.R12,
            13 => ctx.R13,
            14 => ctx.R14,
            15 => ctx.R15,
            _ => return,
        };
        // (It may point up to 240 bytes above the frame's start.)
        if !inside(frame) || (frame as usize) < at + 256 && register != 0 {
            return;
        }
        let (mut data, mut establisher) = (std::ptr::null_mut(), 0u64);
        // SAFETY: a copied context whose stack is the copy, with room after it.
        unsafe { RtlVirtualUnwind(UNW_FLAG_NHANDLER, base, pc, entry, ctx, &mut data, &mut establisher, std::ptr::null_mut()) };
    }
}

fn run() {
    let Some(folder) = folder() else { return };
    tracing::info!(folder = %folder.display(), "stack sampler: on");
    // SAFETY: this thread's own priority: it must not be held up while another is stopped.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };
    let mut stack = vec![0u8; COPIED + SLACK];
    let room = stack.as_mut_ptr() as usize;
    let mut frames = Vec::with_capacity(DEPTH);
    let mut seen: HashMap<(u8, Vec<u64>), u64> = HashMap::new();
    let (mut since, mut samples, mut file) = (Instant::now(), 0u64, 0u32);
    loop {
        std::thread::sleep(Duration::from_millis(1));
        let threads: Vec<(usize, u8, usize)> =
            THREADS.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|t| (t.handle, t.group, t.top)).collect();
        for (handle, group, top) in threads {
            // SAFETY: a zeroed CONTEXT is valid; the call fills what is asked for.
            let mut context: Context = unsafe { std::mem::zeroed() };
            context.0.ContextFlags = CONTEXT_FULL_AMD64;
            let (mut used, mut at, mut from) = (0, 0, 0);
            // SAFETY: the thread is stopped while the live part of its stack is read, and
            // nothing here allocates or takes a lock until it runs again.
            unsafe {
                if SuspendThread(handle as _) == u32::MAX {
                    continue;
                }
                if GetThreadContext(handle as _, &mut context.0) != 0 {
                    from = context.0.Rsp as usize;
                    // (The title runs its jobs on stacks of their own, so the thread's own end may
                    // not be this stack's. The system tells where the readable part ends.)
                    let mut region: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
                    VirtualQuery(from as _, &mut region, size_of::<MEMORY_BASIC_INFORMATION>());
                    let readable = region.State == MEM_COMMIT && region.Protect == PAGE_READWRITE;
                    let top = if readable { top.min(region.BaseAddress as usize + region.RegionSize).max(from) } else { from };
                    let top = if top == from && readable { region.BaseAddress as usize + region.RegionSize } else { top };
                    if from < top && top - from < 64 << 20 {
                        used = (top - from).min(COPIED);
                        at = room + 16 + (from.wrapping_sub(room) & 15);
                        std::ptr::copy_nonoverlapping(from as *const u8, at as *mut u8, used);
                    }
                }
                ResumeThread(handle as _);
            }
            if used == 0 {
                continue;
            }
            frames.clear();
            unwind(&mut context.0, from, at, used, &mut frames);
            samples += 1;
            let key = (group, std::mem::take(&mut frames));
            if let Some(n) = seen.get_mut(&key) {
                *n += 1;
            } else {
                seen.insert((group, key.1.clone()), 1);
            }
            frames = key.1;
        }
        if since.elapsed() >= Duration::from_secs(10) {
            write(folder, file, since.elapsed().as_secs_f64(), samples, &seen);
            seen.clear();
            (since, samples, file) = (Instant::now(), 0, file + 1);
        }
    }
}

fn write(folder: &std::path::Path, n: u32, seconds: f64, samples: u64, seen: &HashMap<(u8, Vec<u64>), u64>) {
    let mut modules: Vec<(u64, String)> = Vec::new();
    let mut known: HashMap<u64, Option<(usize, u64)>> = HashMap::new();
    let mut body = String::new();
    for ((group, frames), count) in seen {
        let _ = write!(body, "{} {count} ", GROUPS[usize::from(*group)]);
        for (i, &pc) in frames.iter().enumerate() {
            let place = *known.entry(pc).or_insert_with(|| {
                let mut module = std::ptr::null_mut();
                let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
                // SAFETY: a lookup by address.
                if unsafe { GetModuleHandleExW(flags, pc as *const u16, &mut module) } == 0 {
                    return None;
                }
                let base = module as u64;
                let at = modules.iter().position(|m| m.0 == base).unwrap_or_else(|| {
                    let mut name = [0u16; 512];
                    // SAFETY: a loaded module and a buffer of the size told.
                    let len = unsafe { GetModuleFileNameW(module, name.as_mut_ptr(), 512) } as usize;
                    modules.push((base, String::from_utf16_lossy(&name[..len])));
                    modules.len() - 1
                });
                Some((at, pc - base))
            });
            let comma = if i == 0 { "" } else { ";" };
            let _ = match place {
                Some((m, offset)) => write!(body, "{comma}{m}+{offset:x}"),
                None => write!(body, "{comma}?+{pc:x}"),
            };
        }
        body.push('\n');
    }
    let mut text = format!("# seconds {seconds:.2} samples {samples} binds {}\n", BINDS.swap(0, Relaxed));
    for (i, (_, name)) in modules.iter().enumerate() {
        let _ = writeln!(text, "M {i} {name}");
    }
    text.push_str(&body);
    if let Err(e) = std::fs::write(folder.join(format!("stacks-{n:03}.txt")), text) {
        tracing::warn!(error = %e, "stack sampler: a file could not be written");
    }
}
