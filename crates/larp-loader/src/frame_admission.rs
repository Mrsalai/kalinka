//! Backpressure for the three-context batch allocator in Series X 1.0.2.1.
//!
//! The title tests for empty on both first entry and failed compare-exchange.
//! Only a nonempty tagged head is a candidate for its original atomic pop.
//! Each successful push signals one waiter, before any backing-page cleanup.
//! There is no separate token count, exception handler or resource polling.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{GetLastError, SetLastError};
use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, WaitOnAddress, WakeByAddressSingle,
};

const HASH: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
const EMPTY: u32 = 0x1_fffe;
const HEAD: usize = 0x20;
const STALL: Duration = Duration::from_secs(5);
const TAKE: usize = 0x8f_6612;
const RETURNS: [usize; 3] = [0x8f_67c4, 0xc2_0587, 0x4ec_ae0a];
const EMPTY_CMP: [u8; 5] = [0x3d, 0xfe, 0xff, 0x01, 0x00];
const PAGE_CMP: [u8; 5] = [0x48, 0x83, 0x79, 0x18, 0x00];

fn read<const N: usize>(at: usize) -> Option<[u8; N]> {
    let mut bytes = [0; N];
    let mut copied = 0;
    // SAFETY: the OS validates the source and the destination has N bytes.
    let ok = unsafe {
        ReadProcessMemory(
            GetCurrentProcess(),
            at as *const _,
            bytes.as_mut_ptr().cast(),
            N,
            &mut copied,
        )
    };
    (ok != 0 && copied == N).then_some(bytes)
}

fn matches(base: usize) -> bool {
    // Check both the initial read and the pop's back edge to the same test.
    if base.checked_add(RETURNS[2] + 7).is_none() {
        return false;
    }
    let site = base + TAKE;
    base != 0
        && read(site - 11)
            == Some([
                0x48, 0x8b, 0x0d, 0x2a, 0x47, 0x0b, 0x09, 0x48, 0x8b, 0x41, 0x20,
            ])
        && read(site) == Some(EMPTY_CMP)
        && read(site + 5) == Some([0x0f, 0x84, 0xca, 0x01, 0, 0])
        && read(site + 0x27) == Some([0xf0, 0x4c, 0x0f, 0xb1, 0x59, 0x20, 0x75, 0xd1])
        && read(base + 0x8f_67e7) == Some([0xcc])
        && RETURNS.iter().enumerate().all(|(i, &offset)| {
            let at = base + offset;
            // Publish a returned index, retry on a lost race, then check page metadata.
            let (reg, back) = if i == 0 { (0x51, 0xd7) } else { (0x59, 0xda) };
            read(at - 8) == Some([0xf0, 0x4c, 0x0f, 0xb1, reg, 0x20, 0x75, back])
                && read(at) == Some(PAGE_CMP)
                && read(at + 5) == Some([0x0f, 0x84])
        })
}

/// Install while the private mapped image is still idle, including on dry runs.
/// An error must abort this launch. Never run with only part of the change.
///
/// # Safety
/// `base` is the mapped title identified by its original hash. No thread may
/// run or unload this image during installation.
pub unsafe fn install_frame_admission(hash: &str, base: usize) -> Result<bool, crate::DetourError> {
    if hash != HASH {
        return Ok(false);
    }
    if !matches(base) {
        return Err(crate::DetourError::OtherCode(base));
    }
    // SAFETY: every site was checked above, each replaces one five-byte
    // comparison at an instruction boundary. Install the wait side last.
    unsafe {
        for offset in RETURNS {
            install_cmp(base + offset, &PAGE_CMP, batch_give as *const ())?;
        }
        install_cmp(base + TAKE, &EMPTY_CMP, batch_take as *const ())?;
    }
    Ok(true)
}

// Use the loader's short call facility. The relay is a leaf tail jump, so
// the actual helpers have normal Win64 stack frames and unwind information.
unsafe fn install_cmp(
    at: usize,
    cmp: &[u8; 5],
    routine: *const (),
) -> Result<(), crate::DetourError> {
    let mut relay = [0xff, 0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    relay[6..].copy_from_slice(&(routine as usize).to_le_bytes());
    // SAFETY: the caller checked the site, displaced comparison and ABI.
    unsafe { crate::call_stub(at, cmp, &relay) }
}

// RCX is the stable pool header. RDX/R8/R9 hold live arguments on take.
// R10/R11 are overwritten by the pop, and no volatile vector is live.
// On give preserve RAX too. Return the original comparison flags. Only
// the original title code updates the free list, counters or page state.
std::arch::global_asm!(
    "
    .globl batch_take
batch_take:
    cmp eax, 0x1fffe
    je batch_empty
    ret

    .seh_proc batch_empty
batch_empty:
    sub rsp, 72
    .seh_stackalloc 72
    .seh_endprologue
    mov [rsp+32], rcx
    mov [rsp+40], rdx
    mov [rsp+48], r8
    mov [rsp+56], r9
    mov edx, r8d
    call {wait}
    mov rcx, [rsp+32]
    mov rdx, [rsp+40]
    mov r8, [rsp+48]
    mov r9, [rsp+56]
    add rsp, 72
    cmp eax, 0x1fffe
    ret
    .seh_endproc

    .globl batch_give
    .seh_proc batch_give
batch_give:
    sub rsp, 72
    .seh_stackalloc 72
    .seh_endprologue
    mov [rsp+32], rcx
    mov [rsp+40], rdx
    mov [rsp+48], r8
    mov [rsp+56], r9
    mov [rsp+64], rax
    call {signal}
    mov rcx, [rsp+32]
    mov rdx, [rsp+40]
    mov r8, [rsp+48]
    mov r9, [rsp+56]
    mov rax, [rsp+64]
    add rsp, 72
    cmp qword ptr [rcx+24], 0
    ret
    .seh_endproc
    ",
    wait = sym on_empty,
    signal = sym on_return,
);
unsafe extern "system" {
    fn batch_take();
    fn batch_give();
}

unsafe extern "system" fn on_return(pool: usize) {
    // SAFETY: the successful push has just published this header's head.
    unsafe {
        let saved = GetLastError();
        WakeByAddressSingle((pool + HEAD) as *const _);
        SetLastError(saved);
    }
}

// Capture only on contention. These are best-effort samples, never scheduling
// inputs. Slot memory can be decommitted on return. Use checked OS reads and
// discard a slot whose generation changed while its counters were sampled.
fn owners(pool: usize) -> [Option<(u32, u32, u32)>; 3] {
    const STRIDE: usize = 0x9660;
    fn word(at: usize) -> Option<usize> {
        read(at).map(usize::from_le_bytes)
    }
    fn count(at: usize) -> Option<u32> {
        read(at).map(u32::from_le_bytes)
    }
    if word(pool + 8) != Some((3 << 32) | STRIDE) {
        return [None; 3];
    }
    let (Some(storage), Some(cells)) = (word(pool), word(pool + 40)) else {
        return [None; 3];
    };
    std::array::from_fn(|i| {
        let cell = cells.checked_add(4 * i)?;
        let before = count(cell)?;
        let data = storage.checked_add(i * STRIDE + 0x961a)?;
        let kind = count(data)? & 0x00ff_ffff;
        let remaining = count(data.checked_add(0x2e)?)?;
        let refs = count(data.checked_add(0x32)?)?;
        if refs == 0 || count(cell)? != before {
            return None;
        }
        Some((kind, remaining, refs))
    })
}

unsafe extern "system" fn on_empty(pool: usize, job: u32) -> u64 {
    // SAFETY: this is the aligned 64-bit word the caller just loaded or
    // compared atomically. The pool header outlives all outstanding jobs.
    let head = unsafe { &*((pool + HEAD) as *const AtomicU64) };
    // SAFETY: thread-local last-error state.
    let saved = unsafe { GetLastError() };
    let start = Instant::now();
    static CONTENTIONS: AtomicU64 = AtomicU64::new(0);
    let event = CONTENTIONS.fetch_add(1, Ordering::Relaxed) + 1;
    let mut current = head.load(Ordering::Acquire);
    if current as u32 == EMPTY && (event <= 16 || event.is_power_of_two()) {
        tracing::info!(
            job, event, slots = ?owners(pool),
            "batch pool: waiting (job, remaining items, references)"
        );
        current = head.load(Ordering::Acquire);
    }
    while current as u32 == EMPTY {
        let left = STALL.saturating_sub(start.elapsed());
        if left.is_zero() {
            break;
        }
        // Compare the entire generation and index atomically with sleeping.
        // A return between load and park makes the comparison fail. A stolen
        // return or spurious wake rechecks the predicate with the same deadline.
        let ms = left.as_nanos().div_ceil(1_000_000) as u32;
        // SAFETY: both words remain alive and aligned throughout the wait.
        let result = unsafe {
            WaitOnAddress(
                head.as_ptr().cast(),
                std::ptr::from_ref(&current).cast(),
                8,
                ms,
            )
        };
        current = head.load(Ordering::Acquire);
        if result == 0 {
            break;
        }
    }
    let elapsed_us = start.elapsed().as_micros() as u64;
    if current as u32 == EMPTY {
        tracing::error!(
            job, event, elapsed_us, slots = ?owners(pool),
            "batch pool: still empty, preserving title failure"
        );
    } else if event <= 16 || event.is_power_of_two() || elapsed_us >= 50_000 {
        tracing::info!(
            job,
            event,
            elapsed_us,
            "batch pool: slot available for atomic claim"
        );
    }
    // SAFETY: restore the calling worker's state before resuming the title.
    unsafe { SetLastError(saved) };
    current
}

#[cfg(test)]
mod tests;
