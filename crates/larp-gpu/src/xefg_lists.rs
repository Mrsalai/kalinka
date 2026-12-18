//! XeFG's interpolation on a compute queue (`LARP_XEFG_QUEUE=own` for its own
//! HIGH-priority queue, `host` for the shared host compute queue; unset or
//! `graphics` keeps the legacy graphics queue): the command lists it records
//! there.
//!
//! XeFG records its interpolation (compute passes) on the queue it is made
//! with, but it makes every command allocator and list DIRECT. A list's type
//! must be its queue's, so a DIRECT list sent to a compute queue removes the
//! device (DXGI_ERROR_INVALID_CALL at the first interpolated frame). XeFG
//! also runs DIRECT lists on two direct queues of its own (uploads at its
//! start, and presenting), so not all of them can be made COMPUTE: that
//! removes the device at its first upload.
//!
//! The lists it runs on the queue it is given are made at fixed places in
//! `libxess_fg.dll`. For a build of it whose places are known ([`KNOWN`]),
//! the device's `CreateCommandAllocator`, `CreateCommandList` and
//! `CreateCommandList1` are hooked while XeFG is on a compute queue, and an
//! allocator or list asked for as DIRECT from one of those places is made
//! COMPUTE. Every other caller, and every other place in XeFG, is passed
//! through unchanged. For a build not in the table nothing is hooked and
//! XeFG stays on the graphics queue.

use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMMAND_LIST_FLAGS, D3D12_COMMAND_LIST_TYPE, D3D12_COMMAND_LIST_TYPE_COMPUTE,
    D3D12_COMMAND_LIST_TYPE_DIRECT, ID3D12Device, ID3D12Device4,
};
use windows::core::{GUID, HRESULT, Interface};

/// A build of `libxess_fg.dll` (by its PE header's time stamp and image
/// size) and the places in it, as offsets into its image, that make the
/// allocators and lists it runs on the queue it is given.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Build {
    pub(crate) stamp: u32,
    pub(crate) image: u32,
    pub(crate) name: &'static str,
    pub(crate) sites: &'static [usize],
}

/// Found by logging, with XeFG on the graphics queue, where each of its
/// allocators and lists is made and which queue each list runs on.
pub(crate) const KNOWN: &[Build] = &[Build {
    stamp: 0x69cb_0f4d,
    image: 0x015e_d000,
    name: "libxess_fg.dll 1.3.1.78 (XeSS SDK 3.0.2)",
    // List 0x20a3e8 with allocators 0x20a2e2; list and allocators 0x20fb32.
    sites: &[0x20_a3e8, 0x20_a2e2, 0x20_fb32],
}];

pub(crate) fn known(stamp: u32, image: u32) -> Option<&'static Build> {
    KNOWN.iter().find(|build| build.stamp == stamp && build.image == image)
}

/// The type an allocator or list asked for as `ty` from `site` (an offset
/// into XeFG's image) is made as.
pub(crate) fn retyped(ty: D3D12_COMMAND_LIST_TYPE, site: usize, sites: &[usize]) -> D3D12_COMMAND_LIST_TYPE {
    if ty == D3D12_COMMAND_LIST_TYPE_DIRECT && sites.contains(&site) { D3D12_COMMAND_LIST_TYPE_COMPUTE } else { ty }
}

type MakeAllocator = unsafe extern "system" fn(*mut c_void, D3D12_COMMAND_LIST_TYPE, *const GUID, *mut *mut c_void) -> HRESULT;
type MakeList = unsafe extern "system" fn(
    *mut c_void,
    u32,
    D3D12_COMMAND_LIST_TYPE,
    *mut c_void,
    *mut c_void,
    *const GUID,
    *mut *mut c_void,
) -> HRESULT;
type MakeList1 = unsafe extern "system" fn(
    *mut c_void,
    u32,
    D3D12_COMMAND_LIST_TYPE,
    D3D12_COMMAND_LIST_FLAGS,
    *const GUID,
    *mut *mut c_void,
) -> HRESULT;

static ALLOCATOR: AtomicUsize = AtomicUsize::new(0);
static LIST: AtomicUsize = AtomicUsize::new(0);
static LIST1: AtomicUsize = AtomicUsize::new(0);
/// `libxess_fg.dll`'s image: start and end.
static XESS: (AtomicUsize, AtomicUsize) = (AtomicUsize::new(0), AtomicUsize::new(0));
static SITES: OnceLock<&'static [usize]> = OnceLock::new();
/// Whether lists are being retyped (XeFG is on a compute queue).
static ON: AtomicBool = AtomicBool::new(false);

/// Before XeFG is made on a compute queue (its library loaded): hooks the
/// device's list making once and starts retyping. False, with nothing
/// hooked, when this build of XeFG is not known.
pub(crate) fn start(device: &ID3D12Device) -> bool {
    static HOOKED: OnceLock<bool> = OnceLock::new();
    // SAFETY: the library is loaded; the vtable slots are the live device's.
    let hooked = *HOOKED.get_or_init(|| unsafe { find_xess() && hook(device) });
    ON.store(hooked, Ordering::Release);
    hooked
}

/// XeFG was not made on the compute queue after all: lists pass through.
pub(crate) fn stop() {
    ON.store(false, Ordering::Release);
}

unsafe fn find_xess() -> bool {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    let name: Vec<u16> = "libxess_fg.dll\0".encode_utf16().collect();
    // SAFETY: a NUL-terminated name; no reference is taken.
    let base = unsafe { GetModuleHandleW(name.as_ptr()) } as usize;
    if base == 0 {
        tracing::warn!("XeFG: libxess_fg.dll is not loaded; it stays on the graphics queue");
        return false;
    }
    // SAFETY: a loaded module's PE headers: e_lfanew, then the file
    // header's time stamp and the optional header's image size.
    let (stamp, image) = unsafe {
        let nt = base + *((base + 0x3c) as *const u32) as usize;
        (*((nt + 0x08) as *const u32), *((nt + 0x50) as *const u32))
    };
    let Some(build) = known(stamp, image) else {
        tracing::warn!(
            stamp = format_args!("{stamp:#x}"),
            image = format_args!("{image:#x}"),
            "XeFG: this libxess_fg.dll is not one whose lists are known; it stays on the graphics queue"
        );
        return false;
    };
    XESS.0.store(base, Ordering::Release);
    XESS.1.store(base + image as usize, Ordering::Release);
    let _ = SITES.set(build.sites);
    tracing::info!(build = build.name, "XeFG: its interpolation lists will be made compute ones");
    true
}

unsafe fn hook(device: &ID3D12Device) -> bool {
    let table = device.vtable();
    // SAFETY: slots of the device's live vtable; each hook keeps the original.
    unsafe {
        let device4 = device.cast::<ID3D12Device4>().ok();
        patch(&raw const table.CreateCommandAllocator as *mut usize, allocator as *const () as usize, &ALLOCATOR)
            && patch(&raw const table.CreateCommandList as *mut usize, list as *const () as usize, &LIST)
            && device4.is_none_or(|device4| {
                patch(&raw const device4.vtable().CreateCommandList1 as *mut usize, list1 as *const () as usize, &LIST1)
            })
    }
}

unsafe fn patch(slot: *mut usize, hook: usize, keep: &AtomicUsize) -> bool {
    use windows_sys::Win32::System::Memory::{PAGE_READWRITE, VirtualProtect};
    let mut old = 0;
    // SAFETY: an 8-byte aligned vtable slot of a live COM object; the
    // original is kept before the hook is written, in one aligned store.
    unsafe {
        if VirtualProtect(slot as *const c_void, size_of::<usize>(), PAGE_READWRITE, &mut old) == 0 {
            tracing::warn!("XeFG: a vtable slot could not be made writable; it stays on the graphics queue");
            return false;
        }
        let original = slot.read_volatile();
        if original != hook {
            keep.store(original, Ordering::Release);
            slot.write_volatile(hook);
        }
        VirtualProtect(slot as *const c_void, size_of::<usize>(), old, &mut old);
    }
    true
}

/// Offset into XeFG's image of the first frame on the stack inside it:
/// `start` is the image base, `end` its end. The nearest (innermost) caller
/// in the image names the place that asked for the allocator or list.
fn site_offset(frames: &[usize], start: usize, end: usize) -> Option<usize> {
    if start >= end {
        return None;
    }
    frames.iter().copied().find(|&f| (start..end).contains(&f)).map(|f| f - start)
}

/// The type for a call asking for `ty`: retyped when it comes from one of
/// XeFG's known places (the first frame up inside its image).
fn for_caller(ty: D3D12_COMMAND_LIST_TYPE) -> D3D12_COMMAND_LIST_TYPE {
    use windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace;
    if ty != D3D12_COMMAND_LIST_TYPE_DIRECT || !ON.load(Ordering::Acquire) {
        return ty;
    }
    let (start, end) = (XESS.0.load(Ordering::Acquire), XESS.1.load(Ordering::Acquire));
    let mut frames = [0usize; 16];
    // SAFETY: a buffer of the length given, written as return addresses.
    let n = unsafe {
        RtlCaptureStackBackTrace(1, frames.len() as u32, frames.as_mut_ptr().cast(), null_mut())
    };
    site_offset(&frames[..usize::from(n)], start, end)
        .map_or(ty, |site| retyped(ty, site, SITES.get().copied().unwrap_or_default()))
}

unsafe extern "system" fn allocator(this: *mut c_void, ty: D3D12_COMMAND_LIST_TYPE, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    let ty = for_caller(ty);
    // SAFETY: the original slot value, kept before this hook was written.
    unsafe { std::mem::transmute::<usize, MakeAllocator>(ALLOCATOR.load(Ordering::Acquire))(this, ty, iid, out) }
}

unsafe extern "system" fn list(
    this: *mut c_void,
    mask: u32,
    ty: D3D12_COMMAND_LIST_TYPE,
    alloc: *mut c_void,
    state: *mut c_void,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    let ty = for_caller(ty);
    // SAFETY: as above.
    unsafe { std::mem::transmute::<usize, MakeList>(LIST.load(Ordering::Acquire))(this, mask, ty, alloc, state, iid, out) }
}

unsafe extern "system" fn list1(
    this: *mut c_void,
    mask: u32,
    ty: D3D12_COMMAND_LIST_TYPE,
    flags: D3D12_COMMAND_LIST_FLAGS,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    let ty = for_caller(ty);
    // SAFETY: as above.
    unsafe { std::mem::transmute::<usize, MakeList1>(LIST1.load(Ordering::Acquire))(this, mask, ty, flags, iid, out) }
}

#[cfg(test)]
mod tests {
    use super::{KNOWN, known, retyped, site_offset};
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_COMMAND_LIST_TYPE_COMPUTE, D3D12_COMMAND_LIST_TYPE_COPY, D3D12_COMMAND_LIST_TYPE_DIRECT,
    };

    #[test]
    fn only_direct_lists_from_known_places_become_compute() {
        let sites = KNOWN[0].sites;
        assert_eq!(retyped(D3D12_COMMAND_LIST_TYPE_DIRECT, 0x20_a3e8, sites), D3D12_COMMAND_LIST_TYPE_COMPUTE);
        assert_eq!(retyped(D3D12_COMMAND_LIST_TYPE_DIRECT, 0x20_fb32, sites), D3D12_COMMAND_LIST_TYPE_COMPUTE);
        // Its upload and present lists stay DIRECT: they run on its own direct queues.
        assert_eq!(retyped(D3D12_COMMAND_LIST_TYPE_DIRECT, 0x1d_349f, sites), D3D12_COMMAND_LIST_TYPE_DIRECT);
        assert_eq!(retyped(D3D12_COMMAND_LIST_TYPE_DIRECT, 0x21_e6bf, sites), D3D12_COMMAND_LIST_TYPE_DIRECT);
        assert_eq!(retyped(D3D12_COMMAND_LIST_TYPE_COPY, 0x20_a3e8, sites), D3D12_COMMAND_LIST_TYPE_COPY);
    }

    #[test]
    fn only_a_known_build_is_retyped() {
        assert_eq!(known(0x69cb_0f4d, 0x015e_d000).map(|b| b.sites.len()), Some(3));
        assert!(known(0x69cb_0f4d, 0x015e_e000).is_none());
        assert!(known(0x69cb_0f4e, 0x015e_d000).is_none());
    }

    #[test]
    fn the_nearest_caller_inside_xefgs_image_names_the_site() {
        let start = 0x1000_0000usize;
        let end = start + 0x015e_d000;
        // Callers outside the image come first on the stack; the first frame
        // inside it is the site, whatever deeper XeFG frames follow.
        assert_eq!(site_offset(&[0x7ff0_1000, start + 0x20_a3e8, start + 0x20_0000], start, end), Some(0x20_a3e8));
        assert_eq!(site_offset(&[start + 0x20_fb32, start + 0x20_a3e8], start, end), Some(0x20_fb32));
        // Image start is inside, image end is not.
        assert_eq!(site_offset(&[start], start, end), Some(0));
        assert_eq!(site_offset(&[end], start, end), None);
        // Nothing inside the image, or no frames: no site.
        assert_eq!(site_offset(&[0x7ff0_1000, 0x7ff0_2000], start, end), None);
        assert_eq!(site_offset(&[], start, end), None);
        // An empty range matches nothing (the image base is not known yet).
        assert_eq!(site_offset(&[start], start, start), None);
    }
}
