//! File ranges read into memory ahead of who needs them, with Microsoft's
//! DirectStorage (`LARP_STORAGE_AHEAD=1`, with `LARP_DIRECTSTORAGE`).
//!
//! The title submits its reads many at a time. All of them go to one queue
//! at once, as the library asks, so the drive sees them together; a thread
//! that comes to a range later finds its bytes or waits for them. Every
//! [`GROUP`] ranges share an event and a status, not one each.
//!
//! The bytes on their way and not yet taken are bounded ([`MOST`]). What is
//! not read ahead, or failed, is read as without this.

use std::ffi::{c_char, c_void};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

use windows::core::GUID;
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};

use super::queue::{Object, Queue};

const GROUP: usize = 16;
const MOST: u64 = 256 << 20;
/// Entries of the status array: groups on their way at most.
const GROUPS: u32 = 1024;

struct Reader {
    queue: Queue,
    statuses: Object,
    free: Mutex<Vec<u32>>,
}

/// Bytes on their way or not taken yet.
static HELD: AtomicU64 = AtomicU64::new(0);
/// Ranges started, taken, taken without a wait, dropped untaken, failed;
/// and the bytes taken.
static COUNTS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];

/// Figures since the last call, as [`COUNTS`].
pub fn counts() -> [u64; 6] {
    COUNTS.each_ref().map(|c| c.swap(0, Relaxed))
}

fn reader() -> Option<&'static Reader> {
    static READER: OnceLock<Option<Reader>> = OnceLock::new();
    READER
        .get_or_init(|| {
            if !std::env::var("LARP_STORAGE_AHEAD").is_ok_and(|v| v.trim() == "1") {
                return None;
            }
            let made = Queue::new(std::ptr::null_mut()).and_then(|queue| {
                let statuses = queue.statuses(GROUPS)?;
                Ok(Reader { queue, statuses, free: Mutex::new((0..GROUPS).collect()) })
            });
            match made {
                Ok(r) => {
                    tracing::info!("storage ahead: the title's file reads go to DirectStorage at its submits");
                    Some(r)
                }
                Err(why) => {
                    tracing::warn!("storage ahead: off: {why}");
                    None
                }
            }
        })
        .as_ref()
}

/// Whether reads are started ahead in this run.
pub fn on() -> bool {
    reader().is_some()
}

/// A file opened with the library.
pub struct Source(Object);

impl Source {
    pub fn open(path: &std::path::Path) -> Option<Source> {
        match reader()?.queue.open(path) {
            Ok(file) => Some(Source(file)),
            Err(why) => {
                tracing::warn!(path = %path.display(), "storage ahead: a file is read as before: {why}");
                None
            }
        }
    }
}

struct Group {
    event: *mut c_void,
    status: u32,
}
// SAFETY: an event's handle.
unsafe impl Send for Group {}
// SAFETY: as above.
unsafe impl Sync for Group {}

impl Group {
    /// Once all its ranges are done: whether none failed.
    fn wait(&self) -> bool {
        type Result = unsafe extern "system" fn(*mut c_void, u32) -> i32;
        let Some(r) = reader() else { return false };
        // SAFETY: our event; `IDStorageStatusArray::GetHResult`.
        unsafe { WaitForSingleObject(self.event, INFINITE) == 0 && r.statuses.f::<Result>(4)(r.statuses.0, self.status) >= 0 }
    }

    fn done(&self) -> bool {
        // SAFETY: our event.
        unsafe { WaitForSingleObject(self.event, 0) == 0 }
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        // SAFETY: the last holder; every range has waited for the event.
        unsafe { CloseHandle(self.event) };
        if let Some(r) = reader() {
            r.free.lock().unwrap_or_else(|e| e.into_inner()).push(self.status);
        }
    }
}

/// A range on its way into memory of its own.
pub struct Range {
    bytes: Box<[std::mem::MaybeUninit<u8>]>,
    group: Arc<Group>,
    taken: bool,
}

impl Range {
    /// Copies the range to `out`, of its length, once it is there. False if
    /// it could not be read.
    pub fn take(mut self, out: &mut [u8]) -> bool {
        COUNTS[2].fetch_add(u64::from(self.group.done()), Relaxed);
        self.taken = true;
        if out.len() != self.bytes.len() || !self.group.wait() {
            COUNTS[4].fetch_add(1, Relaxed);
            return false;
        }
        // SAFETY: the library wrote all of it.
        unsafe { std::ptr::copy_nonoverlapping(self.bytes.as_ptr().cast(), out.as_mut_ptr(), out.len()) };
        COUNTS[1].fetch_add(1, Relaxed);
        COUNTS[5].fetch_add(out.len() as u64, Relaxed);
        true
    }
}

impl Drop for Range {
    fn drop(&mut self) {
        // The library may still write it.
        self.group.wait();
        HELD.fetch_sub(self.bytes.len() as u64, Relaxed);
        COUNTS[3].fetch_add(u64::from(!self.taken), Relaxed);
    }
}

/// Starts reading `ranges` (a file, an offset and a length inside it). As
/// many as there is room for: none for the others.
pub fn start(ranges: &[(&Source, u64, u32)]) -> Vec<Option<Range>> {
    let mut out: Vec<Option<Range>> = Vec::with_capacity(ranges.len());
    let Some(r) = reader() else {
        out.resize_with(ranges.len(), || None);
        return out;
    };
    for part in ranges.chunks(GROUP) {
        let status = r.free.lock().unwrap_or_else(|e| e.into_inner()).pop();
        // SAFETY: an event of ours, set by hand, not set.
        let event = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        let Some(status) = status.filter(|_| !event.is_null()) else {
            out.resize_with(out.len() + part.len(), || None);
            continue;
        };
        let group = Arc::new(Group { event, status });
        for &(source, offset, len) in part {
            let held = HELD.fetch_add(u64::from(len), Relaxed);
            if len == 0 || held + u64::from(len) > MOST {
                HELD.fetch_sub(u64::from(len), Relaxed);
                out.push(None);
                continue;
            }
            let mut bytes = Box::new_uninit_slice(len as usize);
            r.queue.read_memory(&source.0, offset, len, bytes.as_mut_ptr().cast());
            COUNTS[0].fetch_add(1, Relaxed);
            out.push(Some(Range { bytes, group: group.clone(), taken: false }));
        }
        r.queue.finish(&r.statuses, status, event);
    }
    r.queue.submit();
    out
}

impl Queue {
    fn statuses(&self, entries: u32) -> Result<Object, String> {
        type Create = unsafe extern "system" fn(*mut c_void, u32, *const c_char, *const GUID, *mut *mut c_void) -> i32;
        const ARRAY: GUID = GUID::from_u128(0x82397587_7cd5_453b_a02e_31379bd64656);
        let mut out = std::ptr::null_mut();
        // SAFETY: `IDStorageFactory::CreateStatusArray`.
        let hr = unsafe { self.factory.f::<Create>(5)(self.factory.0, entries, std::ptr::null(), &ARRAY, &mut out) };
        if hr < 0 { Err(format!("status array: {hr:#010x}")) } else { Ok(Object(out)) }
    }

    /// Behind what was enqueued: its result at entry `at`, then `event`.
    fn finish(&self, statuses: &Object, at: u32, event: *mut c_void) {
        type Status = unsafe extern "system" fn(*mut c_void, *mut c_void, u32);
        type SetEvent = unsafe extern "system" fn(*mut c_void, *mut c_void);
        // SAFETY: `IDStorageQueue::EnqueueStatus` and
        // `IDStorageQueue1::EnqueueSetEvent`.
        unsafe {
            self.queue.f::<Status>(4)(self.queue.0, statuses.0, at);
            self.queue.f::<SetEvent>(12)(self.queue.0, event);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `LARP_STORAGE_AHEAD=1 LARP_DIRECTSTORAGE=<folder> cargo test ... -- --ignored ranges_arrive`
    #[test]
    #[ignore = "needs the DirectStorage library"]
    fn ranges_arrive_whole_and_are_given_back() {
        let path = std::env::temp_dir().join(format!("larp-ahead-{}", std::process::id()));
        let data: Vec<u8> = (0..3_000_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
        std::fs::write(&path, &data).unwrap();
        let source = Source::open(&path).unwrap();
        let want: Vec<(u64, u32)> = (0..100u64).map(|i| (i * 29_999 + i, 1 + (i * 37) as u32)).collect();
        let ranges: Vec<_> = want.iter().map(|&(at, len)| (&source, at, len)).collect();
        for (i, (r, &(at, len))) in start(&ranges).into_iter().zip(&want).enumerate() {
            let r = r.unwrap();
            // Every third is never asked for.
            if i % 3 != 0 {
                let mut out = vec![0; len as usize];
                assert!(r.take(&mut out), "{i}");
                assert!(out == data[at as usize..][..len as usize], "{i}");
            }
        }
        assert_eq!(HELD.load(Relaxed), 0);
        assert_eq!(reader().unwrap().free.lock().unwrap().len(), GROUPS as usize);
        // Past the end of the file: refused, and the next one works.
        let bad = start(&[(&source, data.len() as u64 - 10, 100)]).pop().unwrap().unwrap();
        assert!(!bad.take(&mut [0; 100]));
        assert!(start(&[(&source, 5, 10)]).pop().unwrap().unwrap().take(&mut [0; 10]));
        drop(source);
        let _ = std::fs::remove_file(path);
    }
}
