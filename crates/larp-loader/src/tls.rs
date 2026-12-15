//! Static TLS of an executable mapped as a DLL.
//!
//! An exe always gets TLS index 0, so title code reaches its thread-local
//! block as `mov r64, gs:[0x58]` (the thread's TLS array) followed by
//! `[r64]`, without reading `_tls_index`. Mapped as a DLL, the image gets
//! another index. Every such load is turned into a call to a thunk that
//! yields `&array[index]` instead, and the image's `_tls_index` (which CRT
//! code does read, and adds to the array pointer) is set to 0.

use std::ffi::c_void;

use anyhow::{Result, bail};
use larp_pe::ImageInfo;
use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_FREE, MEM_RESERVE, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READ,
    PAGE_EXECUTE_READWRITE, PAGE_READWRITE, VirtualAlloc, VirtualProtect, VirtualQuery,
};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

const SCN_MEM_EXECUTE: u32 = 0x2000_0000;
const TLS64_ADDRESS_OF_INDEX: usize = 16;
/// `mov r64, gs:[0x58]` is `65 REX 8B ModRM 25 58 00 00 00`.
const LOAD_LEN: usize = 9;
const THUNK_SIZE: usize = 32;

/// The TLS index the OS gave the title's image (`u32::MAX`: none yet).
static TITLE_INDEX: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(u32::MAX);

/// The slot of the thread's TLS array that holds the title's static TLS
/// block (`gs:[0x58]` then `[index]`): what the title's `[gs:58h][0]`
/// reads once its loads are redirected. `None` before the image is mapped,
/// or if it has no static TLS.
pub fn title_tls_index() -> Option<u32> {
    let index = TITLE_INDEX.load(std::sync::atomic::Ordering::Relaxed);
    (index != u32::MAX).then_some(index)
}

/// Redirects the image's TLS-array loads if the OS gave it an index other
/// than 0. Returns the number of loads patched.
///
/// # Safety
/// `base` is the image `info` describes, mapped and not yet running.
pub(crate) unsafe fn redirect(base: usize, info: &ImageInfo) -> Result<usize> {
    let Some(tls) = &info.tls else { return Ok(0) };
    // SAFETY: the TLS directory and the index it points to are in the image;
    // the OS relocated the pointer and wrote the index.
    let index_at = unsafe {
        ((base + tls.directory_rva as usize + TLS64_ADDRESS_OF_INDEX) as *const usize).read()
    } as *mut u32;
    // SAFETY: as above.
    let index = unsafe { index_at.read() };
    TITLE_INDEX.store(index, std::sync::atomic::Ordering::Relaxed);
    if index == 0 {
        return Ok(0);
    }
    let thunks = thunks(near(base, info.size_of_image as usize)?, index)?;
    let mut patched = 0;
    for section in info
        .sections
        .iter()
        .filter(|s| s.characteristics & SCN_MEM_EXECUTE != 0)
    {
        let start = base + section.rva as usize;
        let len = section.virtual_size as usize;
        let mut old = 0;
        // SAFETY: the section is part of the mapped image.
        if unsafe { VirtualProtect(start as _, len, PAGE_EXECUTE_READWRITE, &mut old) } == 0 {
            bail!(
                "VirtualProtect(code) failed: {}",
                std::io::Error::last_os_error()
            );
        }
        // SAFETY: writable now, and no title code runs yet.
        let code = unsafe { std::slice::from_raw_parts_mut(start as *mut u8, len) };
        patched += patch(code, start, thunks);
        // SAFETY: restoring the protection we changed; flushing our own code.
        unsafe {
            VirtualProtect(start as _, len, old, &mut old);
            FlushInstructionCache(GetCurrentProcess(), start as _, len);
        }
    }
    // SAFETY: see `index_at`; `.data` is writable.
    unsafe { index_at.write(0) };
    tracing::debug!(index, patched, "static TLS: redirected");
    Ok(patched)
}

/// Rewrites each `mov r64, gs:[0x58]` in `code` (at address `at`) as
/// `call thunks[r]; nop4`. `thunks` must be within 2 GiB of `code`.
fn patch(code: &mut [u8], at: usize, thunks: usize) -> usize {
    let mut count = 0;
    let mut i = 0;
    while i + LOAD_LEN <= code.len() {
        let c = &code[i..i + LOAD_LEN];
        let rex = c[1];
        let reg = usize::from((c[3] >> 3) & 7) | if rex & 4 != 0 { 8 } else { 0 };
        // shortcut: a byte match, not a decode. In the title all
        // 53,246 hits are instruction starts and none is missed (checked
        // against a full disassembly); decode .text if a title shows one.
        if c[0] == 0x65
            && (rex == 0x48 || rex == 0x4C)
            && c[2] == 0x8B
            && c[3] & 0xC7 == 0x04
            && c[4..] == [0x25, 0x58, 0, 0, 0]
            && reg != 4
        {
            let rel = (thunks + reg * THUNK_SIZE) as i64 - (at + i + 5) as i64;
            code[i] = 0xE8;
            code[i + 1..i + 5].copy_from_slice(&(rel as i32).to_le_bytes());
            code[i + 5..i + 9].copy_from_slice(&[0x0F, 0x1F, 0x40, 0x00]);
            count += 1;
            i += LOAD_LEN;
        } else {
            i += 1;
        }
    }
    count
}

/// Fills `block` with one thunk per register: `mov r, gs:[0x58];
/// lea r, [r + index * 8]; ret` (flags untouched, like the load it replaces).
fn thunks(block: *mut u8, index: u32) -> Result<usize> {
    let disp = (index * 8).to_le_bytes();
    for reg in 0..16u8 {
        let (r, low) = (reg >> 3, reg & 7);
        let mut code = vec![0x65, 0x48 | r << 2, 0x8B, low << 3 | 4, 0x25, 0x58, 0, 0, 0];
        code.extend([0x48 | r << 2 | r, 0x8D, 0x80 | low << 3 | low]);
        if low == 4 {
            code.push(0x24); // SIB: [r12 + disp32]
        }
        code.extend(disp);
        code.push(0xC3);
        // SAFETY: `block` holds 16 thunks and is still writable.
        unsafe {
            std::ptr::copy_nonoverlapping(
                code.as_ptr(),
                block.add(usize::from(reg) * THUNK_SIZE),
                code.len(),
            )
        };
    }
    let mut old = 0;
    // SAFETY: `block` is our allocation of one page.
    if unsafe { VirtualProtect(block as _, 4096, PAGE_EXECUTE_READ, &mut old) } == 0 {
        bail!(
            "VirtualProtect(TLS thunks) failed: {}",
            std::io::Error::last_os_error()
        );
    }
    Ok(block as usize)
}

/// One writable page within `rel32` reach of `[base, base + size)`. Leaked:
/// title code calls into it for the life of the process (these thunks, and
/// the blocks of `crate::detour`).
pub(crate) fn near(base: usize, size: usize) -> Result<*mut u8> {
    near_block(base, size, 4096)
}

/// `len` writable, zeroed bytes within `rel32` reach of `[base, base +
/// size)`, leaked like [`near`]'s page.
///
/// Walks the virtual address space outward from `[base, base + size)` using
/// `VirtualQuery`, so large occupied reservations (such as mimalloc arenas or
/// heap regions when the image is mapped in lower user VA space) are skipped in
/// a single query and the full ±2 GiB `rel32` window is searched closest-first.
pub(crate) fn near_block(base: usize, size: usize, len: usize) -> Result<*mut u8> {
    const GRANULE: usize = 0x1_0000;
    // Leave 1 MiB margin below 2 GiB (0x8000_0000) for instruction length / RIP+next.
    const MAX_REL32: usize = 0x7FF0_0000;

    let alloc_len = len.max(1);
    let span = alloc_len.next_multiple_of(GRANULE);
    if size.saturating_add(span) >= MAX_REL32 {
        bail!("image too large for a page of ours within rel32 reach");
    }

    let min_start = base
        .saturating_add(size)
        .saturating_sub(MAX_REL32)
        .next_multiple_of(GRANULE)
        .max(GRANULE);
    let max_start = base.saturating_add(MAX_REL32).saturating_sub(span);

    let mut lo = base
        .checked_sub(span)
        .map(|a| a & !(GRANULE - 1))
        .filter(|&a| a >= min_start);
    let mut hi = Some(base.saturating_add(size).next_multiple_of(GRANULE))
        .filter(|&a| a <= max_start);

    while lo.is_some() || hi.is_some() {
        let dist_lo = lo.map_or(usize::MAX, |a| base.saturating_sub(a + span));
        let dist_hi = hi.map_or(usize::MAX, |a| a.saturating_sub(base.saturating_add(size)));
        if dist_lo <= dist_hi {
            let cursor = lo.take().expect("lo is Some when dist_lo <= dist_hi");
            let Some(mbi) = query_region(cursor) else {
                continue;
            };
            let region_base = mbi.BaseAddress as usize;
            let region_end = region_base.saturating_add(mbi.RegionSize);
            if mbi.State == MEM_FREE {
                if let Some(cand) = region_end
                    .checked_sub(span)
                    .map(|e| (e & !(GRANULE - 1)).min(cursor))
                    .filter(|&c| c >= region_base && c >= min_start)
                {
                    if let Some(p) = try_alloc(cand, alloc_len) {
                        return Ok(p);
                    }
                    lo = cand.checked_sub(GRANULE).filter(|&a| a >= min_start);
                    continue;
                }
            }
            lo = region_base
                .checked_sub(span)
                .map(|a| a & !(GRANULE - 1))
                .filter(|&a| a >= min_start);
        } else {
            let cursor = hi.take().expect("hi is Some when dist_hi < dist_lo");
            let Some(mbi) = query_region(cursor) else {
                continue;
            };
            let region_base = mbi.BaseAddress as usize;
            let region_end = region_base.saturating_add(mbi.RegionSize);
            if mbi.State == MEM_FREE {
                let cand = cursor.next_multiple_of(GRANULE);
                if cand <= max_start && cand.saturating_add(span) <= region_end {
                    if let Some(p) = try_alloc(cand, alloc_len) {
                        return Ok(p);
                    }
                    hi = cand.checked_add(GRANULE).filter(|&a| a <= max_start);
                    continue;
                }
            }
            let next = region_end
                .max(cursor.saturating_add(GRANULE))
                .next_multiple_of(GRANULE);
            hi = (next > cursor && next <= max_start).then_some(next);
        }
    }
    bail!("no free page near the image")
}

fn query_region(addr: usize) -> Option<MEMORY_BASIC_INFORMATION> {
    // SAFETY: zeroed MEMORY_BASIC_INFORMATION is valid; VirtualQuery fills it.
    let mut mbi: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    let n = unsafe { VirtualQuery(addr as *const c_void, &mut mbi, std::mem::size_of_val(&mbi)) };
    (n != 0).then_some(mbi)
}

fn try_alloc(hint: usize, len: usize) -> Option<*mut u8> {
    // SAFETY: a fresh allocation at a free address, or null.
    let p = unsafe {
        VirtualAlloc(
            hint as *const c_void,
            len,
            MEM_COMMIT | MEM_RESERVE,
            PAGE_READWRITE,
        )
    };
    (!p.is_null()).then(|| p.cast())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{MEM_RELEASE, VirtualFree};

    #[test]
    fn near_block_finds_free_space_beyond_1_gib_when_surrounded() {
        // Reserve a 2.5 GiB contiguous region and pick a target in its middle,
        // leaving >1 GiB occupied on both sides (so the old ±1 GiB loop would fail),
        // while staying well inside ±2 GiB rel32 reach.
        const RESERVE: usize = 0xA000_0000; // 2.5 GiB
        // SAFETY: reserving a test VA span with no commit cost.
        let slab = unsafe { VirtualAlloc(std::ptr::null(), RESERVE, MEM_RESERVE, PAGE_READWRITE) };
        if slab.is_null() {
            return;
        }
        let target = slab as usize + RESERVE / 2; // 1.25 GiB from each edge
        let found = near_block(target, 0, 4096);
        // SAFETY: releasing the test reservation.
        unsafe { VirtualFree(slab, 0, MEM_RELEASE) };
        let ptr = found.expect("near_block should find a free page within ±2 GiB");
        let dist = (ptr as usize).abs_diff(target);
        assert!(dist > (1usize << 30), "expected allocation beyond 1 GiB, got {dist:#x}");
        assert!(dist < 0x8000_0000, "allocation {dist:#x} exceeded rel32 reach");
        // SAFETY: releasing the test allocation.
        unsafe { VirtualFree(ptr.cast(), 0, MEM_RELEASE) };
    }
}
