//! The engine's storage class, replaced by ours (`LARP_NATIVE_STORAGE=1`).
//!
//! The engine reads its archives through one class, whose methods lie in the
//! table at `062F_C6F0`. Nine functions are all that touch the console's
//! storage library. [`SITES`] names them; each of ours is a plain function
//! with the engine's signature that needs nothing of the code it replaces
//! and asks the runtime's storage (`larp_hle::modules::dstorage::direct`)
//! with no interface between. The path of a read:
//!
//! - A caller has a [`Stream`] (`028C_9460`): a queue and one status entry.
//! - It asks for bytes of an archive (`028C_9730`, to `04FF_D520`) or for
//!   blocks the archive's own table describes (`028C_97C0`, `028C_9680`, to
//!   `028C_9960`). An archive of chunks has a table of them, each packed by
//!   itself. Of a packed one only the whole is ever asked for: the engine
//!   stops at anything else (`04FF_D859` and after).
//! - It submits (`000E_88F0`), upon which the pager makes the pages the reads
//!   go to, and waits (`000E_8960`) or looks from time to time.
//!
//! What unpacks is the runtime's as before. `LARP_NATIVE_STORAGE=check` runs
//! the engine's two functions that ask for reads and compares each request
//! with ours.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Acquire, Ordering::Relaxed};

use larp_hle::modules::dstorage::direct::{self, Words};

use crate::compute::{engine, get, put};

/// A function of the engine's and ours for it.
struct Site {
    name: &'static str,
    at: usize,
    /// Its first instructions, for the hook alone, and where among them an
    /// address relative to them lies.
    entry: &'static [u8],
    relative: &'static [usize],
    ours: *const (),
    /// The engine's, compared with ours; none where a second run would do its
    /// work twice, which the engine tests alone compare.
    compared: *const (),
}

// SAFETY: names, offsets and the addresses of functions, never written.
unsafe impl Sync for Site {}

macro_rules! site {
    ($name:literal, $at:literal, $entry:expr, $relative:expr, $ours:expr) => {
        Site { name: $name, at: $at, entry: $entry, relative: $relative, ours: $ours as *const (), compared: std::ptr::null() }
    };
    ($name:literal, $at:literal, $entry:expr, $ours:expr, compared $compared:expr) => {
        Site { name: $name, at: $at, entry: $entry, relative: &[], ours: $ours as *const (), compared: $compared as *const () }
    };
}

static SITES: [Site; 9] = [
    // push r15, r14, r13, r12
    site!("bytes of an archive asked for", 0x4FF_D520, &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54], range, compared range_compared),
    // push r15, r14, rsi, rdi, rbx
    site!("a packed block asked for", 0x28C_9960, &[0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x53], block, compared block_compared),
    // push r15, r14, r12, rsi, rdi
    site!("a stream made", 0x28C_9460, &[0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57], &[], make),
    // push rsi; sub rsp, 20h
    site!("a stream ended", 0x28C_9610, &[0x56, 0x48, 0x83, 0xEC, 0x20], &[], end),
    // push r14, rsi, rdi, rbx
    site!("reads submitted", 0xE_88F0, &[0x41, 0x56, 0x56, 0x57, 0x53], &[], submit),
    site!("reads waited for", 0xE_8960, &[0x41, 0x56, 0x56, 0x57, 0x53], &[], wait),
    // sub rsp, 28h; lea rax, [the class's table]
    site!("the library begun", 0x1D8_E4D0, &[0x48, 0x83, 0xEC, 0x28, 0x48, 0x8D, 0x05, 0x75, 0xE0, 0x56, 0x04], &[7], begin),
    // push rsi; sub rsp, 230h
    site!("an archive opened", 0x28C_8BE0, &[0x56, 0x48, 0x81, 0xEC, 0x30, 2, 0, 0], &[], open),
    // push r15, r14, r13
    site!("archives opened together", 0x28C_9CD0, &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55], &[], open_all),
];
const RANGE: usize = 0;
const BLOCK: usize = 1;
static ORIGINAL: [AtomicUsize; SITES.len()] = [const { AtomicUsize::new(0) }; SITES.len()];

/// The engine's function at `at`, as one of the signature asked for.
macro_rules! call {
    ($at:expr, fn($($t:ty),*) $(-> $r:ty)?) => {
        std::mem::transmute::<usize, extern "system" fn($($t),*) $(-> $r)?>(engine($at))
    };
}

/// What the class's methods keep of a caller's reads, 0x80 bytes; by offset.
struct Stream;
impl Stream {
    const MARK: usize = 0;
    const PRIORITY: usize = 8;
    const OF_MEMORY: usize = 0xC;
    const OWNER: usize = 0x10;
    const QUEUE: usize = 0x18;
    /// Pages whose reads are under way: where they begin, and the next.
    const PAGES: usize = 0x20;
    const PAGES_END: usize = 0x28;
    const ARRAY: usize = 0x30;
    /// What the pager is to make at the submit: first, next, end.
    const TO_MAKE: usize = 0x38;
    const READS_MOST: usize = 0x60;
    const READS: usize = 0x64;
    /// Ranges of pages held while reads go to them: room, number, where.
    const HELD_MOST: usize = 0x68;
    const HELD: usize = 0x6C;
    const HELD_AT: usize = 0x70;
    const SUBMITTED: usize = 0x78;
    const BYTES: usize = 0x80;
}

const ALLOCATE: usize = 0x4F9_7130;
const ALLOCATE_ALIGNED: usize = 0x4D9_C140;
const FREE: usize = 0x4D9_C130;

/// The pages a destination lies in, if the pager maps them itself: 0 or the
/// place of their numbers (`04FF_D8C0`), and their range as one number.
const PAGES_OF: usize = 0x4FF_D8C0;
const RANGE_OF: usize = 0x4FF_D920;
const TO_PAGES: u64 = 1 << 21;
const FROM_MEMORY: u64 = 1 << 22;
const ZLIB: u64 = 1;

/// A request of the library's ([`Words`]).
fn request(options: u64, to: u64, page_offset: u64, bytes: u32, from: u64, offset: u64, packed: u32) -> Words {
    [options, to, page_offset, u64::from(bytes), from, offset, u64::from(packed), 0, 0]
}

/// A chunk of an archive: where it lies in the file in units of 256 bytes
/// (26 bits), how it is packed (4), its first page of 4 KiB unpacked (22), and
/// the bytes after it up to the next unit (12).
#[derive(Clone, Copy)]
#[repr(transparent)]
struct Chunk(u64);

impl Chunk {
    fn page(self) -> u32 {
        (self.0 >> 30) as u32 & 0x3F_FFFF
    }

    /// The library's options for how it is packed, with `to` the others.
    fn options(self, to: u64) -> u64 {
        let how = self.0 >> 26 & 0xF;
        let options = to | if how >> 3 != 0 { ZLIB } else { how << 1 };
        let with = match how {
            9 => 0x20,
            11 => 0x60,
            12 => 0x40,
            13 => 0x80,
            _ => return options,
        };
        options & 0x20_000F | with
    }

    fn is_packed(self) -> bool {
        self.0 >> 26 & 0xF != 0
    }

    /// Its bytes in the file, up to `next`.
    fn packed(self, next: Chunk) -> u32 {
        ((next.0 as u32).wrapping_sub(self.0 as u32) << 8).wrapping_sub((self.0 >> 52) as u32)
    }

    /// Its bytes unpacked.
    fn bytes(self, next: Chunk) -> u32 {
        ((next.0 >> 30) as u32).wrapping_sub((self.0 >> 30) as u32) << 12
    }
}

/// The chunk that holds byte `offset`: the last of those but the first whose
/// page is not behind it, or the first. (The last of all only ends the one
/// before it.)
fn chunk_at(chunks: &[Chunk], offset: u64) -> usize {
    let page = (offset >> 12) as u32 & 0x3F_FFFF;
    chunks.get(1..).map_or(0, |rest| rest.partition_point(|c| c.page() <= page))
}

/// The most the engine reads at once of an archive with no chunks.
const MOST: u64 = 0x800_0000;

/// The reads for `size` bytes from `offset` on of `file` to `to`.
/// `pages(address)`: [`PAGES_OF`].
fn range_reads(file: u64, chunks: &[Chunk], offset: u64, to: u64, size: u64, pages: impl Fn(u64) -> u64) -> Vec<Words> {
    let (mut offset, mut to, mut left) = (offset, to, size);
    let mut reads = Vec::new();
    let mut at = chunk_at(chunks, offset);
    while left != 0 {
        let n = if chunks.is_empty() {
            let n = left.min(MOST);
            reads.push(request(0, to, 0, n as u32, file, offset, n as u32));
            n
        } else {
            let Some(&[chunk, next]) = chunks.get(at..at + 2) else {
                // (The engine would read on behind its table.)
                tracing::error!("native storage: a read of {left:#x} bytes goes past its archive's last chunk");
                break;
            };
            let n = left.min(chunk.bytes(next).into());
            let begin = (chunk.page() as u64) << 12;
            let from = (offset.wrapping_sub(begin) as u32).wrapping_add((chunk.0 as u32) << 8);
            let packed = if chunk.is_packed() { chunk.packed(next) } else { n as u32 };
            let (options, to, page_offset) = match pages(to) {
                0 => (0, to, 0),
                pages => (TO_PAGES, pages, to & 0xFFFF),
            };
            reads.push(request(chunk.options(options), to, page_offset, n as u32, file, from.into(), packed));
            at += 1;
            n
        };
        offset += n;
        to += n;
        left -= n;
    }
    reads
}

/// The chunks of the engine's archive object: +0 the library's file, +8 its
/// bytes, +0x20 its chunks, +0x28 their number.
unsafe fn plan_range(archive: usize, offset: u64, to: u64, size: u64) -> Vec<Words> {
    // SAFETY: the engine's archive and its table; a function of the engine's
    // that only looks.
    unsafe {
        let (chunks, number) = (get::<usize>(archive + 0x20), get::<u32>(archive + 0x28) as usize);
        let chunks = if chunks == 0 { &[] } else { std::slice::from_raw_parts(chunks as *const Chunk, number) };
        range_reads(get(archive), chunks, offset, to, size, |to| call!(PAGES_OF, fn(u64) -> u64)(to))
    }
}

/// `04FF_D520(archive, stream, offset, to, size) -> the reads made`.
extern "system" fn range(archive: usize, stream: usize, offset: u64, to: u64, size: u64) -> u32 {
    // SAFETY: called as the engine calls its function.
    unsafe {
        // The pages stay as they are until the reads are done.
        let pages = call!(RANGE_OF, fn(u64, u64) -> u32)(to, size);
        if pages >= 0x20_0000 {
            let n = get::<u32>(stream + Stream::HELD);
            put(stream + Stream::HELD, n + 1);
            put(get::<usize>(stream + Stream::HELD_AT) + 4 * n as usize, pages);
        }
        let reads = plan_range(archive, offset, to, size);
        let queue = get(stream + Stream::QUEUE);
        reads.iter().for_each(|read| direct::enqueue(queue, read));
        reads.len() as u32
    }
}

extern "system" fn range_compared(archive: usize, stream: usize, offset: u64, to: u64, size: u64) -> u32 {
    // SAFETY: as above; the function as it was.
    unsafe {
        let original: extern "system" fn(usize, usize, u64, u64, u64) -> u32 = std::mem::transmute(ORIGINAL[RANGE].load(Acquire));
        let ours = plan_range(archive, offset, to, size);
        let mut made = 0;
        let theirs = direct::listen(|| made = original(archive, stream, offset, to, size));
        compare(RANGE, &theirs, &ours);
        made
    }
}

/// `028C_9960`: one block of an archive's own table, which `packed` describes
/// in the way `form` says. From `from` in memory, or `from` is an archive and
/// `offset` in it.
#[allow(clippy::too_many_arguments)]
unsafe fn plan_block(from: usize, offset: u64, to: u64, to_offset: u64, packed: u64, form: u8, of_memory: u32) -> Words {
    /// `(packed, form, &[bytes packed, bytes after them, bytes, both, how])`.
    const DESCRIBED: usize = 0x550_DB40;
    const UNPACKS: u8 = 3;
    // SAFETY: a function of the engine's that writes the 20 bytes; the archive.
    unsafe {
        let mut block = [0u32; 5];
        call!(DESCRIBED, fn(u64, u8, *mut [u32; 5]))(packed, form, &mut block);
        let unpacks = block[4] as u8 == UNPACKS;
        let options = if unpacks { ZLIB } else { 0 };
        let bytes = if unpacks { block[2] } else { block[0] };
        let (options, from, offset) =
            if of_memory != 0 { (options | FROM_MEMORY, from as u64 + offset, 0) } else { (options, get(from), offset) };
        request(options, to.wrapping_add(to_offset), 0, bytes, from, offset, block[0])
    }
}

#[allow(clippy::too_many_arguments)]
extern "system" fn block(stream: usize, from: usize, offset: u64, to: u64, to_offset: u64, packed: u64, form: u8, of_memory: u32) {
    // SAFETY: called as the engine calls its function.
    unsafe { direct::enqueue(get(stream + Stream::QUEUE), &plan_block(from, offset, to, to_offset, packed, form, of_memory)) };
}

#[allow(clippy::too_many_arguments)]
extern "system" fn block_compared(stream: usize, from: usize, offset: u64, to: u64, to_offset: u64, packed: u64, form: u8, of_memory: u32) {
    // SAFETY: as above; the function as it was.
    unsafe {
        let original: extern "system" fn(usize, usize, u64, u64, u64, u64, u8, u32) = std::mem::transmute(ORIGINAL[BLOCK].load(Acquire));
        let theirs = direct::listen(|| original(stream, from, offset, to, to_offset, packed, form, of_memory));
        compare(BLOCK, &theirs, &[plan_block(from, offset, to, to_offset, packed, form, of_memory)]);
    }
}

/// `028C_9460(class, reads at most, whether pages are noted, priority, of
/// memory) -> stream`.
extern "system" fn make(class: usize, most: u32, notes: u8, priority: u32, of_memory: u32) -> usize {
    // SAFETY: called as the engine calls its function.
    unsafe { make_with(class, most, notes, priority, of_memory, direct::array, direct::queue_for) }
}

/// The queue's name, as the engine gives it.
const NAME: usize = 0x678_35D6;

unsafe fn make_with(
    class: usize, most: u32, notes: u8, priority: u32, of_memory: u32,
    array: impl FnOnce(u32) -> usize,
    queue: impl FnOnce(bool, u16, i8, *const std::ffi::c_char) -> usize,
) -> usize {
    // SAFETY: the engine's allocators, and the memory they give.
    unsafe {
        let allocate = call!(ALLOCATE, fn(usize) -> usize);
        let stream = allocate(Stream::BYTES);
        if stream == 0 {
            return 0;
        }
        let words = 4 * most as usize;
        put(stream + Stream::MARK, 0x6D73_6473u64);
        put(stream + Stream::PRIORITY, priority);
        put(stream + Stream::OF_MEMORY, of_memory);
        put(stream + Stream::OWNER, class);
        let to_make = allocate(words);
        put(stream + Stream::TO_MAKE, [to_make, to_make, to_make + words, 0]);
        put(stream + Stream::TO_MAKE + 0x20, 0u32);
        let pages = if notes != 0 { allocate(words) } else { 0 };
        put(stream + Stream::PAGES, [pages; 2]);
        put(stream + Stream::ARRAY, array(1));
        let held = if most == 0 { 0 } else { call!(ALLOCATE_ALIGNED, fn(usize, usize) -> usize)(4, words) };
        put(stream + Stream::HELD_MOST, most);
        put(stream + Stream::HELD, 0u32);
        put(stream + Stream::HELD_AT, held);
        put(stream + Stream::READS_MOST, most);
        put(stream + Stream::READS, 0u32);
        put(stream + Stream::SUBMITTED, 0u8);
        let priority = match (priority, of_memory) {
            (2, _) | (_, 1) => 2,
            (1, _) => 1,
            _ => 0,
        };
        put(stream + Stream::QUEUE, queue(of_memory != 0, (most + 0x3F) as u16, priority, engine(NAME) as *const _));
        stream
    }
}

/// `028C_9610(class, stream)`.
extern "system" fn end(_class: usize, stream: usize) {
    // SAFETY: called as the engine calls its function: a stream nobody uses
    // again, of memory its allocators gave.
    unsafe {
        let free = call!(FREE, fn(usize));
        direct::end(get(stream + Stream::QUEUE), get(stream + Stream::ARRAY));
        for at in [Stream::PAGES, Stream::HELD_AT, Stream::TO_MAKE] {
            let memory = get::<usize>(stream + at);
            if memory != 0 {
                free(memory);
            }
        }
        free(stream);
    }
}

/// `000E_88F0(class, stream)`: the pager makes the pages first, as the reads
/// go to them.
extern "system" fn submit(_class: usize, stream: usize) -> u8 {
    const MAKE_PAGES: usize = 0xF2_C460;
    // SAFETY: called as the engine calls its function.
    unsafe {
        call!(MAKE_PAGES, fn(usize))(stream + Stream::TO_MAKE);
        let reads = get::<u32>(stream + Stream::READS);
        if reads != 0 {
            hold(stream, 1);
            direct::submit_with(get(stream + Stream::QUEUE), get(stream + Stream::ARRAY));
            put(stream + Stream::READS, reads + 1);
        }
        (*((stream + Stream::SUBMITTED) as *const std::sync::atomic::AtomicU8)).store(1, std::sync::atomic::Ordering::Release);
    }
    1
}

/// Holds the stream's ranges of pages, or lets go of them.
unsafe fn hold(stream: usize, on: u8) {
    const HOLD: usize = 0x4F6_5910;
    // SAFETY: the stream's ranges, and the engine's function for one.
    unsafe {
        let ranges = get::<usize>(stream + Stream::HELD_AT);
        for i in 0..get::<u32>(stream + Stream::HELD) as usize {
            call!(HOLD, fn(u32, u8))(get(ranges + 4 * i), on);
        }
    }
}

/// `000E_8960(class, stream)`: until another thread has submitted it and all
/// its reads are done.
extern "system" fn wait(_class: usize, stream: usize) -> u8 {
    const PAGE_READ: usize = 0x4F6_58C0;
    // SAFETY: called as the engine calls its function.
    unsafe {
        let submitted = &*((stream + Stream::SUBMITTED) as *const std::sync::atomic::AtomicU8);
        while submitted.load(Acquire) != 1 || get::<u32>(stream + Stream::READS) != 0 && !direct::done(get(stream + Stream::ARRAY)) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        hold(stream, 0);
        put(stream + Stream::HELD, 0u32);
        let pages = get::<usize>(stream + Stream::PAGES);
        for page in (pages..get(stream + Stream::PAGES_END)).step_by(4) {
            call!(PAGE_READ, fn(u32))(get(page));
        }
        put(stream + Stream::PAGES_END, pages);
        put(stream + Stream::READS, 0u32);
        submitted.store(0, std::sync::atomic::Ordering::Release);
    }
    1
}

/// `01D8_E4D0()`: the class's one object, and the library for who else asks
/// it. Its buffer for unpacking is the runtime's affair.
extern "system" fn begin() {
    const TABLE: usize = 0x62F_C550;
    const CLASS: usize = 0x78F_5E80;
    const LIBRARY: usize = 0x78F_5E78;
    const REST: usize = 0x5A5_AE50;
    // SAFETY: two globals of this image, and what the engine goes on with.
    unsafe {
        put(engine(CLASS), engine(TABLE));
        put(engine(LIBRARY), direct::factory());
        call!(REST, fn())();
    }
}

/// The archive object for the file at the engine's `path`; 0: none.
unsafe fn opened(path: usize) -> usize {
    const WIDE: usize = 0x113_48F0;
    const ARCHIVE: usize = 0xF4_35F0;
    /// The import of `GetFileAttributesW`.
    const ATTRIBUTES: usize = 0x679_3950;
    // SAFETY: the engine's function writes a path of at most 260 characters
    // and its end, as it does into its own 0x200 bytes and more.
    unsafe {
        let mut wide = [0u16; 0x108];
        call!(WIDE, fn(*mut u16, usize))(wide.as_mut_ptr(), path);
        let attributes: extern "system" fn(*const u16) -> u32 = std::mem::transmute(get::<usize>(engine(ATTRIBUTES)));
        if attributes(wide.as_ptr()) == u32::MAX {
            return 0;
        }
        match direct::open(wide.as_ptr()) {
            0 => 0,
            file => call!(ARCHIVE, fn(usize, *const u16) -> usize)(file, wide.as_ptr()),
        }
    }
}

/// `028C_8BE0(class, path)`.
extern "system" fn open(_class: usize, path: usize) -> usize {
    // SAFETY: called as the engine calls its function.
    unsafe { opened(path) }
}

/// `028C_9CD0(job)`: +0x20 paths, +0x28 their number, +0x30 a count of jobs
/// left, +0x38 where in the list at +0x40 their archives go.
extern "system" fn open_all(job: usize) -> u8 {
    const WAKE: usize = 0x5930;
    const LAST_AND_WAITED_FOR: u32 = 0x8000_0001;
    // SAFETY: called as the engine calls its function.
    unsafe {
        let [paths, number, left, first, archives] = get::<[usize; 5]>(job + 0x20);
        for i in 0..number {
            let path = get::<usize>(paths + 8 * i);
            put(archives + 8 * (first + i), if path == 0 { 0 } else { opened(path) });
        }
        let count = &*(left as *const std::sync::atomic::AtomicU32);
        if count.fetch_sub(1, std::sync::atomic::Ordering::SeqCst) == LAST_AND_WAITED_FOR {
            call!(WAKE, fn(usize))(get(left + 8));
        }
    }
    1
}

static COUNTS: [[AtomicU64; 2]; 2] = [const { [const { AtomicU64::new(0) }; 2] }; 2];

fn compare(i: usize, theirs: &[Words], ours: &[Words]) {
    let n = COUNTS[i][0].fetch_add(1, Relaxed) + 1;
    if theirs != ours && COUNTS[i][1].fetch_add(1, Relaxed) < 12 {
        tracing::warn!("native storage: {} otherwise: ours {ours:x?}, the engine's {theirs:x?}", SITES[i].name);
    }
    if n.is_power_of_two() {
        tracing::info!("native storage: {} compared {n}, differ {}", SITES[i].name, COUNTS[i][1].load(Relaxed));
    }
}

/// Replaces them in the image at `base` if the run asked for it. Call before
/// the title runs.
pub fn install(hash: &str, base: usize) {
    let check = match std::env::var("LARP_NATIVE_STORAGE").as_deref().map(str::trim) {
        Ok("1") => false,
        Ok("check") => true,
        _ => return,
    };
    if !hash.eq_ignore_ascii_case(crate::flush::BUILD) {
        tracing::warn!("native storage: the engine's functions stay, another build");
        return;
    }
    crate::compute::based(base);
    let mut placed = 0;
    for (site, original) in SITES.iter().zip(&ORIGINAL) {
        let hook = if check { site.compared } else { site.ours };
        if hook.is_null() {
            continue;
        }
        // SAFETY: offsets of this exact image, whose bytes are compared
        // first; no title code runs yet.
        match unsafe { larp_loader::detour(base + site.at, site.entry, site.relative, hook as usize, original) } {
            Ok(()) => placed += 1,
            // (Each works with the engine's others: all keep one layout.)
            Err(e) => tracing::error!("native storage: {} (title+{:#x}) stays the engine's: {e}", site.name, site.at),
        }
    }
    tracing::info!("native storage: {placed} of {} functions {}", SITES.len(), if check { "compared" } else { "ours" });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::enginetest::{BASE, Dice, World, image, same, say};

    fn chunk(at: u32, how: u64, page: u32, after: u64) -> Chunk {
        Chunk(u64::from(at) | how << 26 | u64::from(page) << 30 | after << 52)
    }

    #[test]
    fn a_range_takes_the_chunks_it_lies_in() {
        let chunks = [chunk(1, 8, 0, 5), chunk(4, 0, 16, 0), chunk(20, 3, 32, 0), chunk(30, 0, 48, 0)];
        assert_eq!([0, 0xFFFF, 0x1_0000, 0x2_FFFF].map(|o| chunk_at(&chunks, o)), [0, 0, 1, 2]);
        let reads = range_reads(9, &chunks, 0, 0x1000, 0x2_8000, |_| 0);
        let words = [
            // Packed: all its bytes in the file, less those after it.
            request(ZLIB, 0x1000, 0, 0x1_0000, 9, 0x100, 0x300 - 5),
            request(0, 0x1_1000, 0, 0x1_0000, 9, 0x400, 0x1_0000),
            request(3 << 1, 0x2_1000, 0, 0x8000, 9, 0x1400, 0xA00),
        ];
        assert_eq!(reads, words);
        assert!(range_reads(9, &chunks, 0, 0, 0, |_| 0).is_empty());
        let pages = range_reads(9, &chunks, 0x1_0000, 0x1_2340, 0x100, |_| 0x77);
        assert_eq!(pages, [request(TO_PAGES, 0x77, 0x2340, 0x100, 9, 0x400, 0x100)]);
    }

    #[test]
    fn an_archive_without_chunks_is_read_in_large_pieces() {
        let reads = range_reads(9, &[], 3, 0x1000, MOST + 7, |_| panic!("pages are not asked for"));
        assert_eq!(reads, [
            request(0, 0x1000, 0, MOST as u32, 9, 3, MOST as u32),
            request(0, 0x1000 + MOST, 0, 7, 9, 3 + MOST, 7),
        ]);
    }

    #[test]
    fn every_function_is_named_once() {
        for (i, s) in SITES.iter().enumerate() {
            assert!(SITES[..i].iter().all(|o| o.at != s.at && o.name != s.name && o.ours != s.ours), "{}", s.name);
            assert!(s.entry.len() >= 5 && s.relative.iter().all(|r| r + 4 <= s.entry.len()));
        }
        assert_eq!((SITES[RANGE].at, SITES[BLOCK].at), (0x4FF_D520, 0x28C_9960));
        assert!(SITES[..2].iter().all(|s| !s.compared.is_null()));
    }

    thread_local! {
        static ASKED: std::cell::RefCell<Vec<Words>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    extern "system" fn asked(_: usize, request: *const Words) {
        // SAFETY: the engine's request.
        ASKED.with_borrow_mut(|a| a.push(unsafe { request.read_unaligned() }));
    }
    extern "system" fn same_number(n: u64) -> u64 {
        n
    }

    unsafe fn jump(at: usize, to: usize) {
        // SAFETY: the image's code, which is ours to change here.
        unsafe {
            put(engine(at), [0x48u8, 0xB8]); // mov rax, to; jmp rax
            put(engine(at + 2), to);
            put(engine(at + 10), [0xFFu8, 0xE0]);
        }
    }

    /// The requests of both functions that ask, in archives with chunks of all
    /// kinds and without, to memory and to pages; and what they leave.
    #[test]
    #[ignore = "needs the title's program (LARP_TEST_IMAGE)"]
    fn reads_are_asked_for_as_the_engines() {
        let Some(()) = image() else { return };
        let (mut w, mut dice) = (World::new(), Dice(0x4FF_D520));
        let mut seen = [0usize; 6];
        const PAGES_NUMBER: usize = 0x4DA_2350;
        // SAFETY: the engine's functions and ours with objects made as they
        // need them; the one function changed is put back.
        unsafe {
            let was = get::<[u8; 12]>(engine(PAGES_NUMBER));
            jump(PAGES_NUMBER, same_number as *const () as usize);
            for case in 0..30_000 {
                w.clear();
                let (archive, stream, held) = (w.make(0x48), w.make(0x80), w.make(0x40));
                let (queue, methods) = (w.make(8), w.make(0x60));
                put(queue, methods);
                put(methods + 0x18, asked as *const () as usize);
                put(stream + Stream::QUEUE, queue);
                put(stream + Stream::HELD, dice.roll(3));
                put(stream + Stream::HELD_AT, held);
                let file = w.make(8) as u64;
                put(archive, file);
                put(archive + 8, u64::MAX);
                // The pages the pager maps: 64 KiB each, some with a number.
                let (window, pages) = (0x10_0000_0000u64, 32u64);
                let (flags, numbers) = (w.make(8 * 64), w.make(8 * 64));
                (0..64).for_each(|i| put(flags + 8 * i, u64::from(dice.roll(2)) << 63));
                let mapped = dice.roll(2) == 0;
                put(engine(0x71B_FAA8), u64::from(mapped));
                put(engine(0x71B_FB08), [flags, numbers]);
                put(engine(0x9E1_DAC0), if mapped { [0, pages << 16, window] } else { [0u64; 3] });
                let to = if dice.roll(2) == 0 { window + u64::from(dice.roll(0x10_0000)) } else { 0x7000_0000_0000 };
                if case % 3 == 2 {
                    let (from, offset, packed) = (w.make(8), u64::from(dice.roll(u32::MAX)), u64::from(dice.roll(u32::MAX)) << 32 | u64::from(dice.roll(u32::MAX)));
                    put(from, file);
                    let (form, of_memory, to_offset) = (dice.roll(6) as u8, dice.roll(2), u64::from(dice.roll(1 << 20)));
                    let f: extern "system" fn(usize, usize, u64, u64, u64, u64, u8, u32) = std::mem::transmute(BASE + SITES[BLOCK].at);
                    let mut ours = [0; 9];
                    same(&mut w, &case, || f(stream, from, offset, to, to_offset, packed, form, of_memory), || ours = plan_block(from, offset, to, to_offset, packed, form, of_memory));
                    assert_eq!(ASKED.take(), [ours], "{case}");
                    seen[0] += 1;
                    seen[1] += usize::from(ours[0] & ZLIB != 0);
                    continue;
                }
                let n = if case % 3 == 0 { 0 } else { 2 + dice.roll(12) as usize };
                if n != 0 {
                    let table = w.make(8 * n);
                    let (mut at, mut page) = (dice.roll(1 << 20), 0);
                    for i in 0..n {
                        put(table + 8 * i, chunk(at, dice.roll(16).into(), page, dice.roll(256).into()).0);
                        at += 1 + dice.roll(0x100);
                        page += 1 + dice.roll(0x40);
                    }
                    put(archive + 0x20, table);
                    put(archive + 0x28, n as u32);
                }
                // (What the engine stops at is not asked: a packed chunk is
                // read whole, and a range that begins within one that is not
                // ends in it.)
                let table = get::<usize>(archive + 0x20);
                let (offset, size) = if n == 0 {
                    (u64::from(dice.roll(u32::MAX)), if dice.roll(8) == 0 { 0 } else { MOST / 2 + u64::from(dice.roll(MOST as u32)) })
                } else {
                    let at = |i: usize| Chunk(get(table + 8 * i));
                    let begin = |i: usize| u64::from(at(i).page()) << 12;
                    let first = dice.roll(n as u32 - 1) as usize;
                    if !at(first).is_packed() && dice.roll(2) == 0 {
                        let within = u64::from(dice.roll(at(first).bytes(at(first + 1))));
                        (begin(first) + within, u64::from(dice.roll((begin(first + 1) - begin(first) - within) as u32 + 1)))
                    } else {
                        let last = first + dice.roll((n - 1 - first) as u32) as usize;
                        let whole = begin(last + 1) - begin(last);
                        let of_last = if at(last).is_packed() { whole } else { 1 + u64::from(dice.roll(whole as u32)) };
                        (begin(first), begin(last) - begin(first) + of_last)
                    }
                };
                let f: extern "system" fn(usize, usize, u64, u64, u64) -> u32 = std::mem::transmute(BASE + SITES[RANGE].at);
                let mut made = [0; 2];
                let [theirs, ours] = &mut made;
                // (Ours asks the queue of the runtime's own, not of this one.)
                let reads = direct::instead(|| {
                    same(&mut w, &(case, offset, size), || *theirs = f(archive, stream, offset, to, size), || *ours = range(archive, stream, offset, to, size));
                });
                assert_eq!(made[0], made[1], "{case}: the number of reads");
                assert_eq!(ASKED.take(), reads, "{case}: {offset:#x} {size:#x}");
                seen[2] += usize::from(n == 0);
                seen[3] += reads.len();
                seen[4] += reads.iter().filter(|r| r[0] & TO_PAGES != 0).count();
                seen[5] += usize::from(get::<u32>(stream + Stream::HELD) > 2);
            }
            jump(PAGES_NUMBER, 0);
            put(engine(PAGES_NUMBER), was);
            put(engine(0x71B_FAA8), 0u64);
            put(engine(0x9E1_DAC0), [0u64; 3]);
        }
        assert!(seen.iter().all(|&n| n > 300), "{seen:?}");
        println!("storage: blocks, of them zlib, ranges with no chunks, reads of ranges, to pages, pages held {seen:?}, all the same");
    }

    /// `028C_9460`, with the library's two objects made here.
    #[test]
    #[ignore = "needs the title's program (LARP_TEST_IMAGE)"]
    fn a_stream_is_made_as_the_engines() {
        let Some(()) = image() else { return };
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        static MADE: AtomicUsize = AtomicUsize::new(0);
        fn piece(bytes: usize) -> usize {
            let at = NEXT.fetch_add(bytes.next_multiple_of(16), Relaxed);
            say(1, vec![bytes as u64]);
            at
        }
        extern "system" fn allocate(bytes: usize) -> usize {
            piece(bytes)
        }
        extern "system" fn aligned(align: usize, bytes: usize) -> usize {
            assert_eq!(align, 4);
            piece(bytes)
        }
        fn array(n: u32) -> usize {
            say(2, vec![n.into()]);
            0x1111
        }
        fn queue(of_memory: bool, capacity: u16, priority: i8, name: *const std::ffi::c_char) -> usize {
            say(3, vec![of_memory.into(), capacity.into(), priority as u64, name as u64]);
            0x2222
        }
        extern "system" fn make_array(_: usize, n: u32, _: usize, _: usize, out: *mut usize) -> i32 {
            // SAFETY: the engine's place for it.
            unsafe { out.write_unaligned(array(n)) };
            0
        }
        extern "system" fn make_queue(_: usize, desc: *const [u64; 4], _: usize, out: *mut usize) -> i32 {
            // SAFETY: the engine's description and place.
            unsafe {
                let [memory, word, name, one] = *desc;
                assert_eq!(one, 1);
                out.write_unaligned(queue(memory != 0, word as u16, (word >> 16) as i8, name as *const _));
            }
            0
        }
        let (mut w, mut dice) = (World::new(), Dice(0x28C_9460));
        // SAFETY: as in the test above.
        unsafe {
            let stubs = [(ALLOCATE, allocate as *const () as usize), (ALLOCATE_ALIGNED, aligned as *const () as usize)];
            let were = stubs.map(|(at, _)| get::<[u8; 12]>(engine(at)));
            stubs.iter().for_each(|&(at, to)| jump(at, to));
            for case in 0..2_000 {
                w.clear();
                let (library, methods) = (w.make(8), w.make(0x80));
                put(library, methods);
                put(methods + 0x28, make_array as *const () as usize);
                put(methods + 0x50, make_queue as *const () as usize);
                put(engine(0x78F_5E78), library);
                let most = dice.roll(40);
                let memory = w.make(0x80 + 3 * 4 * 48 + 64);
                let (notes, priority, of_memory) = (dice.roll(2) as u8, dice.roll(4), dice.roll(2));
                let f: extern "system" fn(usize, u32, u8, u32, u32) -> usize = std::mem::transmute(BASE + 0x28C_9460);
                let mut made = [0; 2];
                let [theirs, ours] = &mut made;
                same(&mut w, &(case, most, notes, priority, of_memory), || { NEXT.store(memory, Relaxed); *theirs = f(0x77, most, notes, priority, of_memory); }, || { NEXT.store(memory, Relaxed); *ours = make_with(0x77, most, notes, priority, of_memory, array, queue); });
                assert_eq!(made[0], made[1]);
                MADE.fetch_add(1, Relaxed);
            }
            for ((at, _), was) in stubs.into_iter().zip(were) {
                put(engine(at), was);
            }
            put(engine(0x78F_5E78), 0usize);
        }
        println!("storage: {} streams made, all the same", MADE.load(Relaxed));
    }
}
