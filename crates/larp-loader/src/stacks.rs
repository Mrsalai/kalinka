//! Where every thread is: `LARP_STACKS=<seconds>[,<seconds>...]` prints
//! each thread's unwound stack as `module+rva` that many seconds after
//! [`dump_stacks_on_schedule`], to find what a title waits on.

use std::ffi::c_void;
use std::io::Write;

use windows_sys::Wdk::System::Threading::{
    NtQueryInformationThread, ThreadBasicInformation, ThreadQuerySetWin32StartAddress,
};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, LocalFree};
use windows_sys::Win32::System::Diagnostics::Debug::{
    CONTEXT, CONTEXT_FULL_AMD64, GetThreadContext,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcessId, GetCurrentThreadId, GetThreadDescription, OpenThread, ResumeThread,
    SuspendThread, THREAD_GET_CONTEXT, THREAD_QUERY_INFORMATION, THREAD_SUSPEND_RESUME,
};

use crate::crash::{MAX_FRAMES, locate, unwind_into};

/// Reads `LARP_STACKS` and, if set, starts a thread that prints every
/// thread's stack at each listed time (seconds from now).
pub fn dump_stacks_on_schedule() {
    let Ok(list) = std::env::var("LARP_STACKS") else {
        return;
    };
    let mut times: Vec<f64> = list
        .split(',')
        .filter_map(|t| t.trim().parse().ok())
        .collect();
    times.sort_by(f64::total_cmp);
    let start = std::time::Instant::now();
    std::thread::spawn(move || {
        for t in times {
            let at = std::time::Duration::from_secs_f64(t.max(0.0));
            std::thread::sleep(at.saturating_sub(start.elapsed()));
            dump_stacks();
        }
    });
}

/// `THREAD_BASIC_INFORMATION` (ntddk).
#[repr(C)]
struct BasicInfo {
    exit_status: i32,
    teb: *const usize,
    client_id: [usize; 2],
    affinity: usize,
    priority: i32,
    base_priority: i32,
}

/// `GetThreadContext` wants a 16-byte aligned context.
#[repr(C, align(16))]
struct Aligned(CONTEXT);

/// Prints every other thread's stack to stderr. Each thread is suspended
/// only while its context is read and unwound into a buffer allocated
/// beforehand (it may hold the heap lock).
pub fn dump_stacks() {
    // SAFETY: plain queries and a snapshot of this process's threads.
    let (me, process, snapshot) = unsafe {
        (
            GetCurrentThreadId(),
            GetCurrentProcessId(),
            CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0),
        )
    };
    if snapshot == INVALID_HANDLE_VALUE {
        let error = std::io::Error::last_os_error();
        let _ = snapshot_failure(&mut std::io::stderr(), error);
        return;
    }
    let mut ids = Vec::new();
    // SAFETY: zeroed is a valid THREADENTRY32; its size is set before use.
    let mut entry: THREADENTRY32 = unsafe { std::mem::zeroed() };
    entry.dwSize = size_of::<THREADENTRY32>() as u32;
    // SAFETY: `snapshot` is open; `entry` is sized.
    let mut more = unsafe {
        windows_sys::Win32::Foundation::SetLastError(0);
        Thread32First(snapshot, &mut entry)
    } != 0;
    while more {
        if entry.th32OwnerProcessID == process && entry.th32ThreadID != me {
            ids.push(entry.th32ThreadID);
        }
        // SAFETY: as above.
        more = unsafe {
            windows_sys::Win32::Foundation::SetLastError(0);
            Thread32Next(snapshot, &mut entry)
        } != 0;
    }
    // Thread32Next normally ends with ERROR_NO_MORE_FILES. Save the
    // status before closing the snapshot can change last-error.
    let error = std::io::Error::last_os_error();
    // SAFETY: we opened it.
    unsafe { CloseHandle(snapshot) };
    let _ = enumeration_status(&mut std::io::stderr(), error);
    let mut stderr = std::io::stderr();
    let _ = writeln!(stderr, "larp: stacks of {} threads", ids.len());
    let mut counts = StackCounts::default();
    for id in ids {
        // SAFETY: opens a thread of our own process.
        let thread = unsafe {
            OpenThread(
                THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION,
                0,
                id,
            )
        };
        if thread.is_null() {
            counts.unavailable += 1;
            continue;
        }
        let (frames, (priority, base)) = frames_of(thread);
        counts.record(frames.len());
        let _ = writeln!(
            stderr,
            "  thread {id} \"{}\" start {} priority {priority} (base {base})",
            name_of(thread),
            locate(start_of(thread))
        );
        for (i, pc) in frames.into_iter().enumerate() {
            let _ = writeln!(stderr, "    #{i:<2} {}", locate(pc as usize));
        }
        // SAFETY: we opened it.
        unsafe { CloseHandle(thread) };
    }
    let _ = counts.finish(&mut stderr);
}

fn snapshot_failure(out: &mut impl Write, error: std::io::Error) -> std::io::Result<()> {
    writeln!(out, "larp: stack snapshot failed: {error}")
}

fn enumeration_status(out: &mut impl Write, error: std::io::Error) -> std::io::Result<()> {
    // A compatibility layer might leave the cleared last-error untouched.
    // Do not turn that into an assertion that enumeration failed.
    match error.raw_os_error() {
        Some(0) => Ok(()),
        Some(code) if code == windows_sys::Win32::Foundation::ERROR_NO_MORE_FILES as i32 => Ok(()),
        _ => writeln!(out, "larp: stack enumeration returned: {error}"),
    }
}

#[test]
fn stack_walk_reports_only_explicit_enumeration_errors() {
    use std::io::Error;
    let mut log = Vec::new();
    for code in [0, windows_sys::Win32::Foundation::ERROR_NO_MORE_FILES as i32] {
        enumeration_status(&mut log, Error::from_raw_os_error(code)).unwrap();
    }
    assert!(log.is_empty());
    enumeration_status(&mut log, Error::from_raw_os_error(5)).unwrap();
    assert!(log.starts_with(b"larp: stack enumeration returned: "));
    log.clear();
    snapshot_failure(&mut log, Error::from_raw_os_error(5)).unwrap();
    assert!(log.starts_with(b"larp: stack snapshot failed: "));
}

// A header announces the attempt. Only the footer confirms the walk returned.
// Count after frames_of, never while a thread is paused.
#[derive(Default)]
struct StackCounts {
    captured: usize,
    empty: usize,
    unavailable: usize,
}

impl StackCounts {
    fn record(&mut self, frames: usize) {
        if frames == 0 {
            self.empty += 1;
        } else {
            self.captured += 1;
        }
    }

    fn finish(&self, out: &mut impl Write) -> std::io::Result<()> {
        writeln!(
            out,
            "larp: stack walk finished: captured={} empty={} unavailable={}",
            self.captured, self.empty, self.unavailable
        )
    }
}

#[test]
fn stack_footer_separates_empty_walks_from_unavailable_threads() {
    let mut counts = StackCounts::default();
    let mut output = Vec::new();
    counts.finish(&mut output).unwrap();
    assert_eq!(output, b"larp: stack walk finished: captured=0 empty=0 unavailable=0\n");
    output.clear();
    counts.record(3);
    counts.record(0);
    counts.record(1);
    counts.unavailable += 1;
    counts.finish(&mut output).unwrap();
    assert_eq!(output, b"larp: stack walk finished: captured=2 empty=1 unavailable=1\n");
}

/// The thread's frames and its current and base scheduling priority (0-31).
fn frames_of(thread: HANDLE) -> (Vec<u64>, (i32, i32)) {
    let mut frames = Vec::with_capacity(MAX_FRAMES);
    let mut info: BasicInfo = BasicInfo {
        exit_status: 0,
        teb: std::ptr::null(),
        client_id: [0; 2],
        affinity: 0,
        priority: 0,
        base_priority: 0,
    };
    // SAFETY: writes `info`, whose layout and size are the system's.
    let status = unsafe {
        NtQueryInformationThread(
            thread,
            ThreadBasicInformation,
            (&raw mut info).cast(),
            size_of::<BasicInfo>() as u32,
            std::ptr::null_mut(),
        )
    };
    if status != 0 || info.teb.is_null() {
        return (frames, (0, 0));
    }
    // SAFETY: the TEB of a live thread of this process: its NT_TIB holds
    // the stack base at +8 and the stack limit at +0x10.
    let (high, low) = unsafe { (info.teb.add(1).read(), info.teb.add(2).read()) };
    // SAFETY: zeroed is a valid CONTEXT.
    let mut context = Aligned(unsafe { std::mem::zeroed() });
    context.0.ContextFlags = CONTEXT_FULL_AMD64;
    // SAFETY: suspends, reads and resumes a thread that is not this one;
    // nothing between suspend and resume allocates or takes a lock the
    // thread could hold besides the unwinder's own.
    unsafe {
        if SuspendThread(thread) == u32::MAX {
            return (frames, (info.priority, info.base_priority));
        }
        if GetThreadContext(thread, &mut context.0) != 0 {
            unwind_into(context.0, low, high, &mut frames);
        }
        ResumeThread(thread);
    }
    (frames, (info.priority, info.base_priority))
}

fn start_of(thread: HANDLE) -> usize {
    let mut start = 0usize;
    // SAFETY: writes one pointer-sized start address.
    unsafe {
        NtQueryInformationThread(
            thread,
            ThreadQuerySetWin32StartAddress,
            (&raw mut start).cast(),
            size_of::<usize>() as u32,
            std::ptr::null_mut(),
        )
    };
    start
}

fn name_of(thread: HANDLE) -> String {
    let mut name = std::ptr::null_mut();
    // SAFETY: the system allocates the string; we free it with LocalFree.
    unsafe {
        if GetThreadDescription(thread, &mut name) < 0 || name.is_null() {
            return String::new();
        }
        let len = (0..).take_while(|&i| *name.add(i) != 0).count();
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(name, len));
        LocalFree(name.cast::<c_void>());
        text
    }
}
