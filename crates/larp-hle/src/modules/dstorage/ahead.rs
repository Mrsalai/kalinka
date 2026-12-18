//! The file reads of a submit started at once with Microsoft's DirectStorage
//! (`larp_gpu::dstor::ahead`), before a worker comes to any of them.
//!
//! A worker takes the bytes where it would read the file ([`take`]);
//! everything else stays: the order, unpacking, the status entries. Packed
//! textures are left out, as their results mostly come from a pack or the
//! store. A read that a cache answers was made in vain, and is dropped with
//! its request ([`forget`]).

use std::collections::HashMap;
use std::os::windows::io::AsRawHandle;
use std::sync::Mutex;

use larp_gpu::dstor::ahead::{self, Range, Source};

use super::{BCPACK, Command, File, Instance, Request};

/// File object, offset and length.
type Key = (usize, u64, u32);
static RANGES: Mutex<Option<HashMap<Key, Range>>> = Mutex::new(None);

fn key(request: &Request) -> Key {
    (request.source as usize, request.offset, request.source_size)
}

fn path_of(file: &std::fs::File) -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::Storage::FileSystem::GetFinalPathNameByHandleW;
    let mut name = [0u16; 1024];
    // SAFETY: our file's handle and room for the name.
    let n = unsafe { GetFinalPathNameByHandleW(file.as_raw_handle(), name.as_mut_ptr(), 1024, 0) } as usize;
    (1..1024).contains(&n).then(|| std::ffi::OsString::from_wide(&name[..n]).into())
}

fn direct(file: &File) -> Option<&Source> {
    file.direct.get_or_init(|| Source::open(&path_of(&file.file)?)).as_ref()
}

/// Starts the file reads among `commands`.
pub(super) fn start(commands: &[Command]) {
    if !ahead::on() {
        return;
    }
    let mut keys = Vec::new();
    let mut ranges = Vec::new();
    for command in commands {
        let Command::Read(request, _) = command else { continue };
        let Some(file) = request.file_source().filter(|_| request.options & BCPACK == 0) else { continue };
        // SAFETY: the request holds the file object.
        let state = &unsafe { &*file.cast_const().cast::<Instance<File>>() }.state;
        let end = request.offset.checked_add(u64::from(request.source_size));
        if super::inflate_cache::holds(request) {
            continue;
        }
        if request.source_size == 0 || end.is_none_or(|e| state.length.is_none_or(|len| e > len)) {
            continue;
        }
        if let Some(source) = direct(state) {
            keys.push(key(request));
            ranges.push((source, request.offset, request.source_size));
        }
    }
    if ranges.is_empty() {
        return;
    }
    report();
    let started = ahead::start(&ranges);
    let twice: Vec<Range> = {
        let mut held = RANGES.lock().unwrap_or_else(|e| e.into_inner());
        let held = held.get_or_insert_default();
        keys.into_iter().zip(started).filter_map(|(k, r)| held.insert(k, r?)).collect()
    };
    // (Their end may have to be waited for: not under the lock.)
    drop(twice);
}

/// Fills `out` with the bytes of `request` if they were read ahead.
pub(super) fn take(request: &Request, out: &mut [u8]) -> bool {
    let range = remove(request);
    range.is_some_and(|r| r.take(out))
}

/// The request is over: what was read ahead for it and not taken goes.
pub(super) fn forget(request: &Request) {
    drop(remove(request));
}

fn remove(request: &Request) -> Option<Range> {
    if !ahead::on() {
        return None;
    }
    RANGES.lock().unwrap_or_else(|e| e.into_inner()).as_mut()?.remove(&key(request))
}

/// What reading ahead did, every ten seconds with reads.
fn report() {
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.is_some_and(|l| l.elapsed().as_secs() < 10) {
        return;
    }
    *last = Some(std::time::Instant::now());
    drop(last);
    let [started, taken, at_once, unused, failed, bytes] = ahead::counts();
    if started + taken != 0 {
        tracing::info!(started, taken, at_once, unused, failed, mb = bytes >> 20, "storage ahead");
    }
}
