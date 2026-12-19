//! The moved code of a rebuilt image on large pages (`LARP_LARGE_PAGES=1`).
//!
//! One entry of the processor's address cache then covers 2 MB of code and
//! not 4 KB. Windows maps no image and no file that way, only memory of the
//! program's own, made in one go, and only for an account with the right to
//! lock pages in memory, which nobody has at first
//! (<https://learn.microsoft.com/windows/win32/memory/large-page-support>).
//! To get it: "Local Security Policy", Local Policies, User Rights
//! Assignment, "Lock pages in memory", add the account, sign out and in. The
//! memory is never paged out.
//!
//! The rebuild puts the moved code last and at a multiple of 2 MB. So the
//! image can be mapped without it, and the code put at the very address it
//! would have had: nothing in it has to change. It lies in a section of
//! shared memory with two views, one to write it by, until the title starts,
//! and one to run it, which cannot be written. (The protection of such memory
//! cannot be changed later.)
//!
//! Without the right, or the room, the image is mapped whole as ever, and the
//! log says so once.

use std::ffi::c_void;
use std::ops::Range;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{Context, Result, ensure};
use larp_pe::ImageInfo;
use larp_pe::layout::{self, dir, dll_flags};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, INVALID_HANDLE_VALUE, SetLastError};
use windows_sys::Win32::Security::{
    AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows_sys::Win32::System::Diagnostics::Debug::RtlAddFunctionTable;
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_EXECUTE, FILE_MAP_LARGE_PAGES, FILE_MAP_READ, FILE_MAP_WRITE,
    GetLargePageMinimum, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFileEx, PAGE_EXECUTE_READWRITE,
    SEC_COMMIT, SEC_LARGE_PAGES, UnmapViewOfFile,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::core::w;

const SECTION: &str = ".text2";

/// The last section of an image, taken out of it.
#[derive(Debug, Clone)]
pub struct Apart {
    /// Where it belongs, counted from the image's base.
    pub rva: u32,
    /// Its bytes in the file.
    file: Range<usize>,
    pub(crate) size: usize,
}

impl Apart {
    /// The moved code of a rebuilt image that can be put on large pages.
    pub(crate) fn of(file: &[u8], info: &ImageInfo) -> Option<Self> {
        let last = info.sections.iter().max_by_key(|s| s.rva)?;
        let large = last.rva.is_multiple_of(2 << 20) && last.name.trim_end_matches('\0') == SECTION;
        let from = last.file_offset as usize;
        let bytes = from..from + last.virtual_size.min(last.file_size) as usize;
        (large && bytes.end <= file.len()).then_some(Self {
            rva: last.rva,
            file: bytes,
            size: last.virtual_size as usize,
        })
    }

    /// `image` without this section, and asking for its own address, which
    /// is a multiple of 2 MB where the address Windows picks need not be.
    /// The section's bytes come with it.
    pub(crate) fn without(&self, image: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
        let mut out = image.to_vec();
        let fh = layout::file_header_offset(image).context("no file header")?;
        let opt = layout::optional_header_offset(image).context("no optional header")?;
        let u16_at = |at: usize| u16::from_le_bytes([image[at], image[at + 1]]);
        let sections = u16_at(fh + 2);
        ensure!(sections > 1, "one section alone");
        let last = opt + usize::from(u16_at(fh + 16)) + 40 * (usize::from(sections) - 1);
        ensure!(layout::read_u32(image, last + 12) == Some(self.rva), "the code is not the last section");
        out[fh + 2..fh + 4].copy_from_slice(&(sections - 1).to_le_bytes());
        out[last..last + 40].fill(0);
        out[opt + 56..opt + 60].copy_from_slice(&self.rva.to_le_bytes());
        let flags = opt + layout::OPT_DLL_CHARACTERISTICS;
        let fixed = u16_at(flags) & !(dll_flags::DYNAMIC_BASE | dll_flags::HIGH_ENTROPY_VA);
        out[flags..flags + 2].copy_from_slice(&fixed.to_le_bytes());
        let code = image[self.file.clone()].to_vec();
        Ok((out, code))
    }
}

/// Whether the run asks for it.
pub fn wanted() -> bool {
    std::env::var("LARP_LARGE_PAGES").is_ok_and(|v| v.trim() == "1")
}

struct Placed {
    /// Where the code runs, and how long it is.
    code: usize,
    size: usize,
    /// The view to write it by; 0 once the title starts.
    write: AtomicUsize,
}

static PLACED: OnceLock<Placed> = OnceLock::new();

/// Turns on the right to lock pages, if the account has it.
fn allow() -> Result<()> {
    let failed = |what: &str| format!("{what}: {}", std::io::Error::last_os_error());
    // SAFETY: plain calls on this process's own token, with memory of ours.
    unsafe {
        let mut token = std::ptr::null_mut();
        let opened = OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token);
        ensure!(opened != 0, failed("OpenProcessToken"));
        let mut wanted = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Attributes: SE_PRIVILEGE_ENABLED,
                ..Default::default()
            }],
        };
        let known = LookupPrivilegeValueW(std::ptr::null(), w!("SeLockMemoryPrivilege"), &mut wanted.Privileges[0].Luid);
        // It answers "done" also where the account has no such right.
        SetLastError(0);
        let asked = known != 0 && AdjustTokenPrivileges(token, 0, &wanted, 0, std::ptr::null_mut(), std::ptr::null_mut()) != 0;
        let error = GetLastError();
        CloseHandle(token);
        ensure!(asked, failed("AdjustTokenPrivileges"));
        ensure!(
            error == 0,
            "this account has no right to lock pages in memory (Local Security Policy, User Rights Assignment, \"Lock pages in memory\"; then sign out and in)"
        );
    }
    Ok(())
}

/// Puts `code` at `at` on large pages, with zeros up to `size`.
pub(crate) fn place(at: usize, code: &[u8], size: usize) -> Result<()> {
    allow()?;
    // SAFETY: no arguments.
    let page = unsafe { GetLargePageMinimum() };
    ensure!(page != 0, "this processor has no large pages");
    ensure!(at.is_multiple_of(page), "the image was mapped at an address no large page begins at");
    let whole = size.next_multiple_of(page);
    let failed = |what: &str| format!("{what}: {}", std::io::Error::last_os_error());
    // SAFETY: a new section of shared memory and two views of it; the second
    // at an address Windows refuses if anything is there.
    unsafe {
        let section = CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            std::ptr::null(),
            PAGE_EXECUTE_READWRITE | SEC_COMMIT | SEC_LARGE_PAGES,
            (whole as u64 >> 32) as u32,
            whole as u32,
            std::ptr::null(),
        );
        ensure!(!section.is_null(), failed("no large pages to be had"));
        let write = MapViewOfFileEx(section, FILE_MAP_WRITE | FILE_MAP_LARGE_PAGES, 0, 0, 0, std::ptr::null());
        let run = FILE_MAP_READ | FILE_MAP_EXECUTE | FILE_MAP_LARGE_PAGES;
        let view = MapViewOfFileEx(section, run, 0, 0, 0, at as *const c_void);
        let error = failed("mapping the code");
        CloseHandle(section);
        if write.Value.is_null() || view.Value.is_null() {
            for v in [write, view] {
                if !v.Value.is_null() {
                    UnmapViewOfFile(v);
                }
            }
            anyhow::bail!(error);
        }
        std::ptr::copy_nonoverlapping(code.as_ptr(), write.Value.cast(), code.len());
        let placed = Placed {
            code: at,
            size: whole,
            write: AtomicUsize::new(write.Value as usize),
        };
        ensure!(PLACED.set(placed).is_ok(), "placed already");
    }
    tracing::info!(
        at = format_args!("{at:#x}"),
        large_pages = whole / page,
        mb = whole >> 20,
        "rebuilt image: code on large pages"
    );
    Ok(())
}

/// Says why the code is where it would be without the switch.
pub(crate) fn not_placed(why: &anyhow::Error) {
    println!("large pages    not used: {why:#}");
    tracing::warn!("rebuilt image: code not on large pages: {why:#}");
}

/// Tells Windows of the functions in the code, which lies outside the image
/// as it is mapped: without it nothing could unwind through them.
///
/// # Safety
/// `base` is the mapped image, whose function table names the code by its
/// distance from it and stays mapped.
pub(crate) unsafe fn unwind(base: usize, pdata: Range<u32>, code: u32) -> Result<()> {
    // SAFETY: the image's function table, by contract.
    let table = unsafe { std::slice::from_raw_parts((base + pdata.start as usize) as *const [u32; 3], pdata.len() / 12) };
    let ours = crate::rebuilt::entries_from(table, code);
    ensure!(!ours.is_empty(), "no functions in the code");
    // SAFETY: entries of the form Windows asks for, sorted.
    let added = unsafe { RtlAddFunctionTable(ours.as_ptr().cast(), ours.len() as u32, base as u64) };
    ensure!(added, "RtlAddFunctionTable failed");
    Ok(())
}

/// The image's function table: where, by its headers.
pub(crate) fn function_table(image: &[u8]) -> Option<Range<u32>> {
    let at = layout::data_directory_offset(image, dir::EXCEPTION)?;
    let (rva, size) = (layout::read_u32(image, at)?, layout::read_u32(image, at + 4)?);
    Some(rva..rva.checked_add(size)?)
}

/// The code that begins at `at`, to be written, if it lies on large pages and
/// the title does not run yet.
pub(crate) fn view(at: usize) -> Option<&'static mut [u8]> {
    let placed = PLACED.get().filter(|p| p.code == at)?;
    let write = placed.write.load(Ordering::Acquire);
    // SAFETY: the view to write by, as long as the code; one caller at a
    // time uses it while the image is being loaded.
    (write != 0).then(|| unsafe { std::slice::from_raw_parts_mut(write as *mut u8, placed.size) })
}

/// Writes `bytes` at `to` if that lies on large pages. Whether it did.
///
/// # Safety
/// No thread runs the bytes there.
pub(crate) unsafe fn write(to: usize, bytes: &[u8]) -> bool {
    let Some(placed) = PLACED.get() else { return false };
    let Some(at) = to.checked_sub(placed.code).filter(|at| at + bytes.len() <= placed.size) else { return false };
    let write = placed.write.load(Ordering::Acquire);
    if write == 0 {
        return false;
    }
    // SAFETY: inside the view to write by.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), (write + at) as *mut u8, bytes.len()) };
    true
}

/// Where the code lies on large pages, if it does.
#[cfg(test)]
pub(crate) fn placed() -> Option<Range<usize>> {
    PLACED.get().map(|p| p.code..p.code + p.size)
}

/// All is written: the view to write by goes.
pub(crate) fn written() {
    if let Some(placed) = PLACED.get() {
        let write = placed.write.swap(0, Ordering::AcqRel);
        if write != 0 {
            // SAFETY: mapped by `place`, and used no more.
            unsafe { UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: write as *mut c_void }) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An image of two sections, the last of them the moved code at 4 MB.
    fn image(rva: u32) -> Vec<u8> {
        let mut b = vec![0u8; 0xA00];
        let mut put = |at: usize, v: &[u8]| b[at..at + v.len()].copy_from_slice(v);
        put(0, b"MZ");
        put(0x3C, &0x40u32.to_le_bytes());
        put(0x40, b"PE\0\0");
        put(0x44, &0x8664u16.to_le_bytes());
        put(0x46, &2u16.to_le_bytes());
        put(0x54, &0xF0u16.to_le_bytes());
        put(0x58, &0x20Bu16.to_le_bytes());
        put(0x58 + 24, &0x1_4000_0000u64.to_le_bytes());
        put(0x58 + 56, &(rva + 0x1000).to_le_bytes());
        put(0x58 + 70, &0x8160u16.to_le_bytes());
        put(0x58 + 108, &16u32.to_le_bytes());
        for (i, name, rva, file) in [(0, &b".data"[..], 0x1000, 0x400u32), (1, &b".text2"[..], rva, 0x600)] {
            let at = 0x58 + 0xF0 + 40 * i;
            put(at, name);
            for (field, v) in [(8, 0x300u32), (12, rva), (16, 0x200), (20, file)] {
                put(at + field, &v.to_le_bytes());
            }
        }
        put(0x600, &[0xC3; 0x200]);
        b
    }

    #[test]
    fn the_code_comes_out_of_the_image_and_the_rest_keeps_its_place() {
        let whole = image(0x40_0000);
        let info = ImageInfo::parse(&whole).unwrap();
        let apart = Apart::of(&whole, &info).unwrap();
        assert_eq!((apart.rva, apart.size), (0x40_0000, 0x300));
        let (rest, code) = apart.without(&whole).unwrap();
        assert_eq!(code, [0xC3; 0x200]);
        let rest = ImageInfo::parse(&rest).unwrap();
        assert_eq!((rest.sections.len(), rest.size_of_image), (1, 0x40_0000));
        assert_eq!(rest.dll_characteristics, 0x8100);
    }

    #[test]
    fn code_that_begins_on_no_large_page_stays_in_the_image() {
        let whole = image(0x40_1000);
        assert!(Apart::of(&whole, &ImageInfo::parse(&whole).unwrap()).is_none());
    }
}
