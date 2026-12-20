//! Recovery for a job callback on a destroyed object (Series X 1.0.2.1).
//!
//! A title worker takes the lock of a job's subject, skips the subject when
//! its state is 3, and otherwise calls the subject's method through its
//! vtable. The subject can be destroyed while its job is still queued: its
//! vtable word then reads 0 or an unlocked lock word (`0xffffffff00000000`).
//! Two failures follow from it:
//!
//! - its lock word is garbage, so taking the lock can spin or sleep for good
//!   and the title's 30 s watchdog ends the game;
//! - if the lock is taken, the virtual call faults.
//!
//! The guard checks the subject before its lock is taken ([`lock_or_skip`])
//! and skips the job when its vtable word is outside the title's `.rdata`.
//! A subject destroyed in the short window after that check still reaches
//! the call: [`recover`] takes the title's own skip branch for that fault,
//! so the worker unlocks and goes on. Other exceptions continue through the
//! ordinary crash diagnostics. On unless `LARP_STALE_JOB_GUARD=0`.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use windows_sys::Win32::Foundation::EXCEPTION_ACCESS_VIOLATION;
use windows_sys::Win32::System::Diagnostics::Debug::{CONTEXT, EXCEPTION_RECORD, ReadProcessMemory};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

const TITLE_HASH: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
/// `cmp dword [r15+0xc], 3`: the title's skip test.
const TEST_RVA: usize = 0x27efb1;
/// `call [rax+8]`: the faulting virtual call.
const FAULT_RVA: usize = 0x27efbe;
/// After the call: the unlock, also the target of the skip branch.
const RESUME_RVA: usize = 0x27efc1;
/// `cmp dword [r15+0xc],3 ; je +9 ; mov rax,[r15] ; mov rcx,r15 ; call [rax+8]`
const SITE_CODE: [u8; 16] = [
    0x41, 0x83, 0x7f, 0x0c, 0x03, 0x74, 0x09, 0x49, 0x8b, 0x07, 0x4c, 0x89, 0xf9, 0xff, 0x50, 0x08,
];
/// The title's `.rdata`, where every vtable lies.
const RDATA_RVA: usize = 0x5f41000;
const RDATA_BYTES: usize = 0x8a0c0c;

/// The image, if the guard is on.
static GUARD_BASE: AtomicUsize = AtomicUsize::new(0);
static SKIPPED: AtomicU64 = AtomicU64::new(0);

/// Enables the recovery for one mapped Series X 1.0.2.1 image.
/// Call before running title code, with the original title hash and mapped base.
pub fn enable_stale_job_guard(hash: &str, base: usize) -> bool {
    let enabled = hash == TITLE_HASH && matches_image(base);
    GUARD_BASE.store(if enabled { base } else { 0 }, Ordering::Relaxed);
    if enabled {
        check_before_lock(base);
    }
    enabled
}

/// `call` the subject's lock, `mov rcx, r13` before it: the worker's first
/// touch of the subject.
const LOCK_CALL_RVA: usize = 0x27efac;
const LOCK_CALL: [u8; 5] = [0xe8, 0x8f, 0x5b, 0xd8, 0xff];
/// The title's lock function the call names.
const LOCK_FN_RVA: usize = 0x4b40;
/// After the unlock: where a skipped job goes on, holding no subject lock.
const AFTER_UNLOCK_RVA: usize = 0x27efc9;

// Read by `lock_or_skip`; set once, before the title runs.
static mut RDATA_LO: u64 = 0;
static mut RDATA_LEN: u64 = RDATA_BYTES as u64;
static mut LOCK_FN: u64 = 0;
static mut AFTER_UNLOCK: u64 = 0;
static LOCK_SKIPS: AtomicU64 = AtomicU64::new(0);

/// Stands in for the worker's `call lock(&subject->lock)`. A subject whose
/// vtable word is outside `.rdata` has been destroyed: its lock word is
/// garbage, so taking it can spin or sleep for good (the title's 30 s
/// watchdog then ends the game). The job is skipped as if done: the return
/// goes past the unlock. A live subject's lock is taken as before.
#[unsafe(naked)]
extern "system" fn lock_or_skip(_lock: usize) {
    core::arch::naked_asm!(
        "mov rax, [rcx - 0x10]",
        "sub rax, [rip + {lo}]",
        "cmp rax, [rip + {len}]",
        "jb 2f",
        "lock inc qword ptr [rip + {skips}]",
        "mov rax, [rip + {after}]",
        "mov [rsp], rax",
        "ret",
        "2:",
        "jmp qword ptr [rip + {lock}]",
        lo = sym RDATA_LO,
        len = sym RDATA_LEN,
        skips = sym LOCK_SKIPS,
        after = sym AFTER_UNLOCK,
        lock = sym LOCK_FN,
    )
}

fn check_before_lock(base: usize) {
    // SAFETY: written once here, before any title thread runs the hook.
    unsafe {
        RDATA_LO = (base + RDATA_RVA) as u64;
        RDATA_LEN = RDATA_BYTES as u64;
        LOCK_FN = (base + LOCK_FN_RVA) as u64;
        AFTER_UNLOCK = (base + AFTER_UNLOCK_RVA) as u64;
    }
    // SAFETY: the site was matched with the image (`matches_image`) and the
    // call's bytes are compared; the title has not started.
    match unsafe { crate::detour::call_site(base + LOCK_CALL_RVA, &LOCK_CALL, lock_or_skip as *const () as usize) } {
        Ok(()) => {
            tracing::info!("stale job guard: a job's subject is checked before its lock is taken");
            std::thread::Builder::new()
                .name("stale-job-report".into())
                .spawn(|| {
                    let mut said = 0;
                    loop {
                        std::thread::sleep(std::time::Duration::from_secs(5));
                        let now = LOCK_SKIPS.load(Ordering::Relaxed);
                        if now != said {
                            tracing::warn!(
                                skipped = now,
                                "stale job guard: jobs on destroyed objects skipped before their lock"
                            );
                            said = now;
                        }
                    }
                })
                .ok();
        }
        Err(e) => tracing::warn!("stale job guard: the check before the lock is not in place: {e}"),
    }
}

fn matches_image(base: usize) -> bool {
    base != 0 && base.checked_add(TEST_RVA).and_then(read) == Some(SITE_CODE)
}

fn read<const N: usize>(address: usize) -> Option<[u8; N]> {
    let mut bytes = [0; N];
    let mut copied = 0;
    // SAFETY: the OS checks the source range. The destination is a live N-byte array.
    let ok = unsafe {
        ReadProcessMemory(GetCurrentProcess(), address as *const _, bytes.as_mut_ptr().cast(), N, &mut copied)
    };
    (ok != 0 && copied == N).then_some(bytes)
}

pub(crate) fn recover(fault: &EXCEPTION_RECORD, ctx: &mut CONTEXT) -> bool {
    let base = GUARD_BASE.load(Ordering::Relaxed);
    if base == 0 {
        return false;
    }
    recover_for(base, fault, ctx)
}

fn recover_for(base: usize, fault: &EXCEPTION_RECORD, ctx: &mut CONTEXT) -> bool {
    let vtable = ctx.Rax as usize;
    let in_rdata = vtable.wrapping_sub(base + RDATA_RVA) < RDATA_BYTES;
    if fault.ExceptionCode != EXCEPTION_ACCESS_VIOLATION
        || fault.ExceptionFlags != 0
        || fault.NumberParameters != 2
        || fault.ExceptionInformation[0] != 0
        || fault.ExceptionInformation[1] != vtable.wrapping_add(8)
        || base.checked_add(FAULT_RVA) != Some(ctx.Rip as usize)
        || fault.ExceptionAddress as usize != ctx.Rip as usize
        || ctx.Rcx != ctx.R15
        || in_rdata
        || !matches_image(base)
    {
        return false;
    }
    // The skip branch's state: the call never ran, so no return address was
    // pushed and the stack is as the branch leaves it.
    ctx.Rip = (base + RESUME_RVA) as u64;
    let n = SKIPPED.fetch_add(1, Ordering::Relaxed) + 1;
    if n <= 20 || n.is_power_of_two() {
        use std::io::Write;
        let _ = writeln!(
            crate::crash::SehStderr,
            "larp: stale job guard: skipped a job's call on a destroyed object {:#x} (vtable word {vtable:#x}), \
             number {n} (LARP_STALE_JOB_GUARD=0 turns this off)",
            ctx.R15,
        );
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Calls `lock_or_skip` as the worker does: 1 if it returned normally
    /// (through the lock), 2 if it went on after the unlock.
    #[unsafe(naked)]
    extern "system" fn worker(_lock: usize) -> u32 {
        core::arch::naked_asm!(
            "sub rsp, 0x28",
            "call {hook}",
            "mov eax, 1",
            "add rsp, 0x28",
            "ret",
            hook = sym lock_or_skip,
        )
    }

    /// The code after the unlock, in `worker`'s frame.
    #[unsafe(naked)]
    extern "system" fn after_unlock() {
        core::arch::naked_asm!("mov eax, 2", "add rsp, 0x28", "ret")
    }

    #[unsafe(naked)]
    extern "system" fn lock(_lock: usize) {
        core::arch::naked_asm!("lock inc qword ptr [rcx + 8]", "ret")
    }

    #[test]
    fn a_destroyed_subject_is_skipped_before_its_lock() {
        let rdata = [0u64; 4];
        let live_vtable = rdata.as_ptr() as u64 + 8;
        // SAFETY: only this test sets the hook's addresses.
        unsafe {
            RDATA_LO = rdata.as_ptr() as u64;
            RDATA_LEN = 32;
            LOCK_FN = lock as *const () as u64;
            AFTER_UNLOCK = after_unlock as *const () as u64;
        }
        // vtable word, state, then the lock at +0x10 (its +8 counts lock calls here).
        for (vtable, expected, locks) in [(live_vtable, 1, 1), (0, 2, 0), (0xffff_ffff_0000_0000, 2, 0)] {
            let mut subject = [vtable, 0, 0, 0];
            let before = LOCK_SKIPS.load(Ordering::Relaxed);
            assert_eq!(worker(subject.as_mut_ptr() as usize + 0x10), expected);
            // SAFETY: the array is live; the hook's lock wrote it behind the compiler's back.
            assert_eq!(unsafe { std::ptr::read_volatile(&subject[3]) }, locks);
            assert_eq!(LOCK_SKIPS.load(Ordering::Relaxed) - before, 1 - locks);
        }
    }

    #[test]
    fn recovers_only_the_destroyed_subject_call() {
        let mut image = vec![0u8; RDATA_RVA + 16];
        image[TEST_RVA..TEST_RVA + SITE_CODE.len()].copy_from_slice(&SITE_CODE);
        let base = image.as_ptr() as usize;
        assert!(!enable_stale_job_guard("other image", base));
        assert!(matches_image(base));

        // SAFETY: the Windows structs contain integral fields, pointers and byte arrays.
        let mut ctx: CONTEXT = unsafe { std::mem::zeroed() };
        let mut fault: EXCEPTION_RECORD = unsafe { std::mem::zeroed() };
        let reset = |ctx: &mut CONTEXT, fault: &mut EXCEPTION_RECORD, vtable: u64| {
            ctx.Rip = (base + FAULT_RVA) as u64;
            ctx.Rax = vtable;
            ctx.Rcx = 0x1475_62750;
            ctx.R15 = 0x1475_62750;
            fault.ExceptionCode = EXCEPTION_ACCESS_VIOLATION;
            fault.ExceptionFlags = 0;
            fault.ExceptionAddress = ctx.Rip as *mut _;
            fault.NumberParameters = 2;
            fault.ExceptionInformation[0] = 0;
            fault.ExceptionInformation[1] = vtable.wrapping_add(8) as usize;
        };

        for vtable in [0, 0xffff_ffff_0000_0000] {
            reset(&mut ctx, &mut fault, vtable);
            assert!(recover_for(base, &fault, &mut ctx));
            assert_eq!(ctx.Rip as usize, base + RESUME_RVA);
        }

        // A vtable in .rdata is a live object: not ours to skip.
        reset(&mut ctx, &mut fault, (base + RDATA_RVA + 8) as u64);
        assert!(!recover_for(base, &fault, &mut ctx));
        // Elsewhere in the title.
        reset(&mut ctx, &mut fault, 0);
        ctx.Rip += 1;
        fault.ExceptionAddress = ctx.Rip as *mut _;
        assert!(!recover_for(base, &fault, &mut ctx));
        // A write, or a fault at another address than the vtable slot.
        reset(&mut ctx, &mut fault, 0);
        fault.ExceptionInformation[0] = 1;
        assert!(!recover_for(base, &fault, &mut ctx));
        reset(&mut ctx, &mut fault, 0);
        fault.ExceptionInformation[1] = 0x20;
        assert!(!recover_for(base, &fault, &mut ctx));
        // The receiver is not the subject.
        reset(&mut ctx, &mut fault, 0);
        ctx.Rcx = 1;
        assert!(!recover_for(base, &fault, &mut ctx));
        // Other code at the site.
        reset(&mut ctx, &mut fault, 0);
        image[TEST_RVA] ^= 1;
        assert!(!recover_for(base, &fault, &mut ctx));
    }
}
