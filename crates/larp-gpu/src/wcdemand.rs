//! The title's write-combined heap, committed as it is used.
//!
//! The title commits the whole heap at start (`xmem_init_memtype_heaps`,
//! the console's size for it) and its allocator hands out ranges of it;
//! an allocation that finds no room stops the title at a break. The
//! allocator keeps its books beside the heap, not in it, and takes and
//! frees through two entries of its class (`xmem_extheap_alloc_vfn`,
//! `xmem_extheap_free_vfn`).
//! Nothing of the title's needs a byte of the heap
//! outside a live allocation, and none relies on an allocation's memory
//! being cleared.
//!
//! So the heap is only reserved here ([`on_demand`], asked by
//! `XMemVirtualAlloc`), at a size no quality option reaches, and the two
//! entries are detoured: an allocation's pages are committed when the
//! allocator hands it out ([`allocated`]), and when it is freed the pages
//! no neighbour shares are given back ([`freeing`]). The process then
//! holds what the title has allocated, not the console's worst case.
//!
//! The pages are given back before the allocator hears of the free: until
//! then no other allocation can be handed their range, and one handed a
//! neighbouring range meanwhile commits its own pages again before its
//! caller has the address.
//!
//! On the console a freed range stays readable. A read or write of the
//! heap outside a live allocation (the title's after a free, or one of
//! ours of a buffer just released) faults here; the handler commits the
//! page and has the instruction run again, and the count is in the memory
//! line ([`figures`]).

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_DECOMMIT, VirtualAlloc, VirtualFree};

/// The host's page.
const PAGE: usize = 4096;

/// The title's allocator object for the heap, 0 until [`arm`].
static ALLOCATOR: AtomicUsize = AtomicUsize::new(0);
/// The heap's reservation and the protection its pages are committed with,
/// zeros until [`reserved`].
static RANGE: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static PROTECT: AtomicUsize = AtomicUsize::new(0);
/// Live allocation recorded in [`LIVE`]: its length and whether
/// [`allocated`] counted its pages in `COUNTS[0]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LiveRange {
    len: usize,
    counted: bool,
}

/// Live allocations by address: their lengths and whether [`allocated`]
/// counted their pages.
static LIVE: Mutex<BTreeMap<usize, LiveRange>> = Mutex::new(BTreeMap::new());
/// Bytes committed now and at most, pages committed by the handler, and
/// commits the host refused; then, since [`figures`] last took them, the
/// commits of [`allocated`], nanoseconds in them, the decommits of
/// [`freeing`] and nanoseconds in them (each under the live allocations'
/// lock, in every build).
static COUNTS: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
const COMMITS: usize = 4;
const COMMIT_NS: usize = 5;
const DECOMMITS: usize = 6;
const DECOMMIT_NS: usize = 7;
/// Frames presented when [`figures`] last took the per-frame counts.
static FIGURES_FRAME: AtomicU64 = AtomicU64::new(0);

/// The detours on the allocator's entries are in place for the allocator
/// object at `allocator`: from now on the heap's reservation is not
/// committed. Call before the title runs.
pub fn arm(allocator: usize) {
    ALLOCATOR.store(allocator, Relaxed);
}

/// Whether a reservation with these arguments of `XMemVirtualAlloc` is the
/// heap's and is to be made without its commit.
pub fn on_demand(kind: u32, flags: u64, protect: u32) -> bool {
    ALLOCATOR.load(Relaxed) != 0 && crate::regions::is_wc_heap(kind, flags, protect)
}

/// The heap was reserved at `[base, base + len)`, its pages to be
/// committed with the host protection `protect`.
pub fn reserved(base: usize, len: usize, protect: u32) {
    PROTECT.store(protect as usize, Relaxed);
    RANGE[1].store(base + len, Relaxed);
    RANGE[0].store(base, Relaxed);
    install();
}

fn in_range(at: usize) -> bool {
    let base = RANGE[0].load(Relaxed);
    base != 0 && base <= at && at < RANGE[1].load(Relaxed)
}

fn live() -> std::sync::MutexGuard<'static, BTreeMap<usize, LiveRange>> {
    LIVE.lock().unwrap_or_else(|e| e.into_inner())
}

fn allocated_with<E>(
    live: &mut BTreeMap<usize, LiveRange>,
    counts: &[AtomicU64; 8],
    at: usize,
    len: usize,
    commit: impl FnOnce(usize, usize) -> Result<(), E>,
) -> Result<(), E> {
    let len = len.max(1);
    let (from, to) = (at & !(PAGE - 1), (at + len).next_multiple_of(PAGE));
    let started = std::time::Instant::now();
    let result = commit(from, to - from);
    counts[COMMIT_NS].fetch_add(started.elapsed().as_nanos() as u64, Relaxed);
    counts[COMMITS].fetch_add(1, Relaxed);
    let counted = result.is_ok();
    live.insert(at, LiveRange { len, counted });
    if counted {
        let now = counts[0].fetch_add((to - from) as u64, Relaxed) + (to - from) as u64;
        counts[1].fetch_max(now, Relaxed);
    } else {
        counts[3].fetch_add(1, Relaxed);
    }
    result
}

fn freeing_with(
    live: &mut BTreeMap<usize, LiveRange>,
    counts: &[AtomicU64; 8],
    at: usize,
    decommit: impl FnOnce(usize, usize),
) {
    let Some(LiveRange { len, counted }) = live.remove(&at) else {
        return;
    };
    let below = live.range(..at).next_back().map_or(0, |(&a, r)| a + r.len);
    let above = live.range(at..).next().map_or(usize::MAX, |(&a, _)| a);
    let from = (at & !(PAGE - 1)).max(below.next_multiple_of(PAGE));
    let to = (at + len).next_multiple_of(PAGE).min(above & !(PAGE - 1));
    // What the commit counted and this does not give back stays counted
    // with the neighbours that share it: the figure is pages, not bytes
    // asked for, and a page two allocations share was counted by each.
    if counted {
        counts[0].fetch_sub(((at + len).next_multiple_of(PAGE) - (at & !(PAGE - 1))) as u64, Relaxed);
    }
    if from < to {
        let started = std::time::Instant::now();
        decommit(from, to - from);
        counts[DECOMMIT_NS].fetch_add(started.elapsed().as_nanos() as u64, Relaxed);
        counts[DECOMMITS].fetch_add(1, Relaxed);
    }
}

fn fault_with<E>(
    counts: &[AtomicU64; 8],
    at: usize,
    commit: impl FnOnce(usize, usize) -> Result<(), E>,
) -> Result<u64, E> {
    let page = at & !(PAGE - 1);
    commit(page, PAGE)?;
    Ok(counts[2].fetch_add(1, Relaxed))
}

/// The allocator object `allocator` handed out `[at, at + len)`: its pages
/// are committed before the caller has the address.
pub fn allocated(allocator: usize, at: usize, len: usize) {
    if at == 0 || allocator != ALLOCATOR.load(Relaxed) || !in_range(at) {
        return;
    }
    let len = len.max(1);
    let mut live = live();
    let result = allocated_with(&mut live, &COUNTS, at, len, |from, size| {
        // SAFETY: pages of the heap's reservation; committing a committed page
        // leaves it as it is.
        let done = unsafe {
            VirtualAlloc(from as *const _, size, MEM_COMMIT, PROTECT.load(Relaxed) as u32)
        };
        if done.is_null() {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(())
        }
    });
    if let Err(error) = result {
        drop(live);
        tracing::error!(
            at = format_args!("{at:#x}"),
            len,
            %error,
            "write-combined heap: an allocation's pages could not be committed"
        );
    }
}

/// The allocator object `allocator` is about to free the allocation at
/// `at`: the pages no live neighbour shares are given back.
pub fn freeing(allocator: usize, at: usize) {
    if at == 0 || allocator != ALLOCATOR.load(Relaxed) || !in_range(at) {
        return;
    }
    let mut live = live();
    freeing_with(&mut live, &COUNTS, at, |from, size| {
        // SAFETY: whole pages of the heap's reservation that no live
        // allocation reaches; the allocator has not freed the range yet,
        // so none is handed it meanwhile.
        unsafe { VirtualFree(from as *mut _, size, MEM_DECOMMIT) };
    });
}

/// Bytes of the heap committed for live allocations now and at most (a
/// page two allocations share counted for each), pages the handler
/// committed for an access outside a live allocation, and commits the host
/// refused; then per frame since the last call, commits, milliseconds in
/// them, decommits and milliseconds in them. `None` while the heap is the
/// title's own commit.
pub(crate) fn figures() -> Option<([u64; 4], [f64; 4])> {
    if RANGE[0].load(Relaxed) == 0 {
        return None;
    }
    let now = crate::queue::presented();
    let frames = now.saturating_sub(FIGURES_FRAME.swap(now, Relaxed)).max(1) as f64;
    let per_frame = [COMMITS, COMMIT_NS, DECOMMITS, DECOMMIT_NS].map(|i| {
        let n = COUNTS[i].swap(0, Relaxed) as f64 / frames;
        if i == COMMIT_NS || i == DECOMMIT_NS { n / 1e6 } else { n }
    });
    Some((std::array::from_fn(|i| COUNTS[i].load(Relaxed)), per_frame))
}

/// Installs the handler for an access of the heap outside a live
/// allocation, once.
fn install() {
    use windows_sys::Win32::Foundation::{EXCEPTION_ACCESS_VIOLATION, NTSTATUS};
    use windows_sys::Win32::System::Diagnostics::Debug::{
        AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS,
    };
    unsafe extern "system" fn outside(info: *mut EXCEPTION_POINTERS) -> i32 {
        // SAFETY: the system passes the exception being dispatched.
        let r = unsafe { &*(*info).ExceptionRecord };
        if r.ExceptionCode != EXCEPTION_ACCESS_VIOLATION as NTSTATUS || r.NumberParameters < 2 {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        let (what, at) = (r.ExceptionInformation[0], r.ExceptionInformation[1]);
        if what > 1 || !in_range(at) {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        let Ok(prev) = fault_with(&COUNTS, at, |page, size| {
            // SAFETY: a page of the heap's reservation. No lock is taken: a
            // free giving the same page back at this moment leaves it to fault
            // once more.
            let done = unsafe {
                VirtualAlloc(page as *const _, size, MEM_COMMIT, PROTECT.load(Relaxed) as u32)
            };
            if done.is_null() { Err(()) } else { Ok(()) }
        }) else {
            return EXCEPTION_CONTINUE_SEARCH;
        };
        if prev < 8 {
            tracing::warn!(
                at = format_args!("{at:#x}"),
                code = format_args!("{:#x}", r.ExceptionAddress as usize),
                write = what == 1,
                "write-combined heap: an access outside a live allocation, its page committed"
            );
        }
        EXCEPTION_CONTINUE_EXECUTION
    }
    static ONCE: std::sync::Once = std::sync::Once::new();
    // SAFETY: a handler that reads the record it is given and commits
    // memory of ours.
    ONCE.call_once(|| unsafe {
        AddVectoredExceptionHandler(1, Some(outside));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{
        MEM_RELEASE, MEM_RESERVE, MEMORY_BASIC_INFORMATION, PAGE_READWRITE, VirtualQuery,
    };

    struct ReservedPages {
        base: usize,
    }

    impl ReservedPages {
        fn new(pages: usize) -> Self {
            // SAFETY: reserves a private test region, released on Drop.
            let ptr = unsafe {
                VirtualAlloc(std::ptr::null(), pages * PAGE, MEM_RESERVE, PAGE_READWRITE)
            };
            assert!(!ptr.is_null(), "VirtualAlloc(MEM_RESERVE) failed");
            Self { base: ptr as usize }
        }
    }

    impl Drop for ReservedPages {
        fn drop(&mut self) {
            // SAFETY: releases the reservation created in `new`.
            unsafe {
                VirtualFree(self.base as *mut _, 0, MEM_RELEASE);
            }
        }
    }

    fn page_state(at: usize) -> u32 {
        let mut info = std::mem::MaybeUninit::<MEMORY_BASIC_INFORMATION>::zeroed();
        // SAFETY: queries a page inside `ReservedPages`.
        let written = unsafe {
            VirtualQuery(
                at as *const _,
                info.as_mut_ptr(),
                std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
            )
        };
        assert_ne!(written, 0, "VirtualQuery failed");
        // SAFETY: `VirtualQuery` initialized `info` when `written != 0`.
        unsafe { info.assume_init() }.State
    }

    fn commit_rw(from: usize, size: usize) -> Result<(), std::io::Error> {
        // SAFETY: commits pages within `ReservedPages`.
        let done = unsafe { VirtualAlloc(from as *const _, size, MEM_COMMIT, PAGE_READWRITE) };
        if done.is_null() {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    fn decommit_rw(from: usize, size: usize) {
        // SAFETY: decommits pages within `ReservedPages`.
        let ok = unsafe { VirtualFree(from as *mut _, size, MEM_DECOMMIT) };
        assert_ne!(ok, 0, "VirtualFree(MEM_DECOMMIT) failed");
    }

    fn zero_counts() -> [AtomicU64; 8] {
        [const { AtomicU64::new(0) }; 8]
    }

    #[test]
    fn failed_commit_retains_uncounted_range_and_does_not_underflow_counts() {
        let mut live = BTreeMap::new();
        let counts = zero_counts();

        assert!(allocated_with(&mut live, &counts, 0x10000, PAGE, |_, _| Err(())).is_err());
        assert_eq!(live.get(&0x10000), Some(&LiveRange { len: PAGE, counted: false }));
        assert_eq!(counts[0].load(Relaxed), 0);
        assert_eq!(counts[1].load(Relaxed), 0);
        assert_eq!(counts[3].load(Relaxed), 1);
        assert_eq!(counts[COMMITS].load(Relaxed), 1);

        let mut decommitted = None;
        freeing_with(&mut live, &counts, 0x10000, |from, size| {
            decommitted = Some((from, size));
        });
        assert_eq!(decommitted, Some((0x10000, PAGE)));
        assert!(live.is_empty());
        assert_eq!(counts[0].load(Relaxed), 0);
        assert_eq!(counts[DECOMMITS].load(Relaxed), 1);
    }

    #[test]
    fn failed_commit_then_fault_and_neighbour_free_preserves_page_until_last_owner_frees() {
        let region = ReservedPages::new(1);
        let base = region.base;
        let mut live = BTreeMap::new();
        let counts = zero_counts();

        assert_eq!(page_state(base), MEM_RESERVE);

        // Allocation in the upper half fails initial commit, but hooks.rs still hands
        // its address to the title, so LIVE keeps it as uncounted.
        let owner = base + PAGE / 2;
        assert!(allocated_with(&mut live, &counts, owner, PAGE / 2, |_, _| Err(())).is_err());
        assert_eq!(live.get(&owner), Some(&LiveRange { len: PAGE / 2, counted: false }));
        assert_eq!(counts[0].load(Relaxed), 0);
        assert_eq!(counts[3].load(Relaxed), 1);
        assert_eq!(page_state(base), MEM_RESERVE);

        // A later fault on the uncounted allocation commits the page, and the title writes to it.
        let write_at = owner + 16;
        let mut fault_range = None;
        assert_eq!(
            fault_with(&counts, write_at, |page, size| {
                fault_range = Some((page, size));
                commit_rw(page, size)
            })
            .unwrap(),
            0
        );
        assert_eq!(fault_range, Some((base, PAGE)));
        assert_eq!(counts[2].load(Relaxed), 1);
        assert_eq!(page_state(base), MEM_COMMIT);

        const SENTINEL: u64 = 0x5AA5_1234_5678_9ABC;
        // SAFETY: `base..base + PAGE` is committed with `PAGE_READWRITE` and aligned for `u64`.
        unsafe { (write_at as *mut u64).write_volatile(SENTINEL) };

        // A counted neighbour shares the same page and is freed first: overlap protection
        // must preserve the page and the title's writes while subtracting the neighbour's bytes.
        assert!(allocated_with(&mut live, &counts, base, PAGE / 2, commit_rw).is_ok());
        assert_eq!(counts[0].load(Relaxed), PAGE as u64);
        assert_eq!(counts[1].load(Relaxed), PAGE as u64);

        let mut decommitted = None;
        freeing_with(&mut live, &counts, base, |from, size| {
            decommitted = Some((from, size));
            decommit_rw(from, size);
        });
        assert_eq!(decommitted, None);
        assert_eq!(counts[0].load(Relaxed), 0);
        assert_eq!(counts[DECOMMITS].load(Relaxed), 0);
        assert_eq!(page_state(base), MEM_COMMIT);
        // SAFETY: the page is still committed; verify the title's write survived.
        assert_eq!(unsafe { (write_at as *const u64).read_volatile() }, SENTINEL);

        // Once the last owner frees its range, the shared page is decommitted without
        // underflowing `counts[0]`.
        freeing_with(&mut live, &counts, owner, |from, size| {
            decommitted = Some((from, size));
            decommit_rw(from, size);
        });
        assert_eq!(decommitted, Some((base, PAGE)));
        assert!(live.is_empty());
        assert_eq!(counts[0].load(Relaxed), 0);
        assert_eq!(counts[DECOMMITS].load(Relaxed), 1);
        assert_eq!(page_state(base), MEM_RESERVE);
    }

    #[test]
    fn uncounted_below_neighbour_also_preserves_shared_page_until_last_owner_frees() {
        let region = ReservedPages::new(2);
        let base = region.base;
        let mut live = BTreeMap::new();
        let counts = zero_counts();

        // Counted neighbour owns the upper half of page 1.
        let neighbour = base + PAGE + PAGE / 2;
        assert!(allocated_with(&mut live, &counts, neighbour, PAGE / 2, commit_rw).is_ok());
        assert_eq!(counts[0].load(Relaxed), PAGE as u64);
        assert_eq!(page_state(base), MEM_RESERVE);
        assert_eq!(page_state(base + PAGE), MEM_COMMIT);

        // Below allocation spans page 0 and the lower half of page 1, failing its initial commit.
        assert!(
            allocated_with(&mut live, &counts, base, PAGE + PAGE / 2, |_, _| Err(())).is_err()
        );
        assert_eq!(counts[0].load(Relaxed), PAGE as u64);
        assert_eq!(counts[3].load(Relaxed), 1);

        // Fault commits page 0; title writes to both page 0 and the shared page 1.
        assert_eq!(fault_with(&counts, base + 8, commit_rw).unwrap(), 0);
        assert_eq!(counts[2].load(Relaxed), 1);
        assert_eq!(page_state(base), MEM_COMMIT);
        const SENTINEL_P0: u64 = 0x1122_3344_5566_7788;
        const SENTINEL_P1: u64 = 0x8877_6655_4433_2211;
        // SAFETY: both pages are committed with `PAGE_READWRITE` and aligned for `u64`.
        unsafe {
            ((base + 8) as *mut u64).write_volatile(SENTINEL_P0);
            ((base + PAGE + 8) as *mut u64).write_volatile(SENTINEL_P1);
        }

        // Freeing the upper neighbour must not decommit shared page 1 (`below` overlap check).
        let mut decommitted = None;
        freeing_with(&mut live, &counts, neighbour, |from, size| {
            decommitted = Some((from, size));
            decommit_rw(from, size);
        });
        assert_eq!(decommitted, None);
        assert_eq!(counts[0].load(Relaxed), 0);
        assert_eq!(counts[DECOMMITS].load(Relaxed), 0);
        assert_eq!(page_state(base + PAGE), MEM_COMMIT);
        // SAFETY: both pages remain committed.
        unsafe {
            assert_eq!(((base + 8) as *const u64).read_volatile(), SENTINEL_P0);
            assert_eq!(((base + PAGE + 8) as *const u64).read_volatile(), SENTINEL_P1);
        }

        // Freeing the last (uncounted) owner decommits both pages without underflowing `counts[0]`.
        freeing_with(&mut live, &counts, base, |from, size| {
            decommitted = Some((from, size));
            decommit_rw(from, size);
        });
        assert_eq!(decommitted, Some((base, 2 * PAGE)));
        assert!(live.is_empty());
        assert_eq!(counts[0].load(Relaxed), 0);
        assert_eq!(counts[DECOMMITS].load(Relaxed), 1);
        assert_eq!(page_state(base), MEM_RESERVE);
        assert_eq!(page_state(base + PAGE), MEM_RESERVE);
    }

    #[test]
    fn live_neighbour_retains_shared_page_until_both_are_freed() {
        let mut live = BTreeMap::new();
        let counts = zero_counts();

        assert!(allocated_with(&mut live, &counts, 0x10000, PAGE / 2, |_, _| Ok::<(), ()>(())).is_ok());
        assert!(allocated_with(
            &mut live,
            &counts,
            0x10000 + PAGE / 2,
            PAGE / 2,
            |_, _| Ok::<(), ()>(()),
        )
        .is_ok());
        assert_eq!(counts[0].load(Relaxed), (PAGE * 2) as u64);
        assert_eq!(counts[1].load(Relaxed), (PAGE * 2) as u64);

        let mut decommitted = None;
        freeing_with(&mut live, &counts, 0x10000, |from, size| {
            decommitted = Some((from, size));
        });
        assert_eq!(decommitted, None);
        assert_eq!(counts[0].load(Relaxed), PAGE as u64);

        freeing_with(&mut live, &counts, 0x10000 + PAGE / 2, |from, size| {
            decommitted = Some((from, size));
        });
        assert_eq!(decommitted, Some((0x10000, PAGE)));
        assert_eq!(counts[0].load(Relaxed), 0);
        assert_eq!(counts[DECOMMITS].load(Relaxed), 1);
    }
}
