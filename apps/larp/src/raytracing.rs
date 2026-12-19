//! The engine's ray tracing functions, at the place where what they are given
//! is the engine's own and not the console builder's yet (`LARP_NATIVE=1`).
//!
//! `00075480` makes the description of a structure from a list of the
//! engine's geometries. On the console it turns their vertex and index
//! buffers from where the CPU has them into where the GPU does, for the one
//! pool in which the two differ. With native buffers they differ for more
//! (`larp_gpu::pieces::make_written`), so the list it gets names the card's
//! addresses already.
//!
//! With `LARP_NATIVE_RT=1` the structures themselves are made from here. What
//! the engine's rows say is kept as each record is made from them ([`keep`];
//! the map of rows and records is `larp_gpu::native::rt`'s), and the three
//! functions that hand work to the console's builder are ours: `0249_0110`
//! builds a batch, `0249_08F0` compacts, `0249_0A20` has prebuilt structures
//! unpacked, which here are built from their triangles. Contexts for compute
//! have a copy of each: `00FE_4E50`, `00BD_96A0` and `00EA_6C60`, the same but
//! for where the holder lies and four functions they call ([`Side`]).
//!
//! [`SITES`] names them all. Each of ours is a plain function with the
//! engine's signature that needs nothing of the code it replaces, so it can be
//! linked in its place as well as hooked. The engine's is called by its
//! `_compared` twin alone, with `LARP_NATIVE_RT=check`, which runs it and
//! compares what it makes and hands over.
//!
//! With `=1` a bottom level's record no longer gets the console's description
//! ([`make_record`]), and `04EE_2A00` is answered without one. Who would read
//! it: the functions the engine loads a record in (at an owner's or a scene's
//! +0x28) read the head alone, its sizes, number and +0x20; the geometries
//! behind it are addressed by `04EE_1870` (a copy), `04EE_28B0` (compares one
//! by its counts and opaque bit), `0503_CAA0` and `0503_CBF0` (change one) and
//! the batches, and those are all ours. (Looked for in every function that
//! names the owners' tables, the scenes or the records' memory, and among all
//! functions that step by 56 bytes and mask a number as a record's.)
//!
//! A top level's record is made here too ([`make_top`]), and its instances are
//! written where and as the engine does, to the bit: a pass of the engine's
//! reads them after the build (`016E_FFE5`, `0326_DBFC`).
//!
//! The compacted sizes go straight to where the CPU reads them (a record's
//! +0x20). The buffer they went through, global `075E_7628`, is named by the
//! two batches, and where it is made and ended (`05BB_D8F0`, `0248_B570`).

use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use larp_hle::native::rt::{self, Build, Mode, Structure};

use crate::compute::{arguments_of, engine, get, method, put};

/// A geometry of the engine's: 48 bytes; bit 0 of the first says triangles,
/// +8 the vertices, +0x10 the indices.
type Geometry = [u64; 6];

/// The list with the card's addresses, if one of `geometries` needs it.
fn on_the_card(geometries: &[Geometry], address: impl Fn(u64) -> Option<u64>) -> Option<Vec<Geometry>> {
    let moved = |g: &Geometry| if g[0] & 1 != 0 { (address(g[1]), address(g[2])) } else { (None, None) };
    if geometries.iter().all(|g| moved(g) == (None, None)) {
        return None;
    }
    let with = |g: &Geometry| {
        let (vertices, indices) = moved(g);
        let mut g = *g;
        (g[1], g[2]) = (vertices.unwrap_or(g[1]), indices.unwrap_or(g[2]));
        g
    };
    Some(geometries.iter().map(with).collect())
}

/// `0007_5480(request) -> record`. The request: +0 the rows, +0x10 their number
/// in the low 26 bits, and bit 28 for a structure of instances, whose rows are
/// others.
extern "system" fn describe(request: usize) -> usize {
    // SAFETY: the engine's request.
    unsafe { if get::<u32>(request + 0x10) & TOP == 0 { make_record(request, false) } else { make_top(request, rt::sizes) } }
}

extern "system" fn describe_compared(request: usize) -> usize {
    let record = describe_moved(request);
    // SAFETY: the engine's request and the record it made from it.
    unsafe {
        keep(request, record, None);
        let word = get::<u32>(request + 0x10);
        if word & TOP != 0 && record != 0 && rt::takes() {
            let theirs = get::<[u64; 8]>(record);
            let structure = said(request, None);
            let ours = top_head(rt::sizes(&structure), &structure, word, theirs[7]);
            rt::compared_answer("the record of a top level", ours, theirs);
        }
    }
    record
}

/// The engine's own, given the card's addresses.
extern "system" fn describe_moved(given: usize) -> usize {
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize) -> usize = unsafe { std::mem::transmute(ORIGINAL[0].load(Relaxed)) };
    // SAFETY: the engine's record and its list, alive for this call; the
    // function reads the list and keeps nothing of it.
    unsafe {
        let list = given as *mut usize;
        let word = ((given + 0x10) as *const u32).read_unaligned();
        let (own, count) = (list.read_unaligned(), (word & 0x3FF_FFFF) as usize);
        if word & TOP == 0 && own != 0 && count != 0 {
            let geometries = std::slice::from_raw_parts(own as *const Geometry, count);
            if let Some(moved) = on_the_card(geometries, |p| larp_hle::pieces::written_address(p as usize)) {
                list.write_unaligned(moved.as_ptr() as usize);
                let result = original(given);
                list.write_unaligned(own);
                return result;
            }
        }
    }
    original(given)
}

/// The card's address of byte `offset` of a buffer the engine has at
/// `buffer`. One pool has two addresses: where the CPU has it, its bytes, and
/// where the card has it.
fn address(buffer: u64, offset: u32) -> u64 {
    let at = larp_hle::pieces::written_address(buffer as usize).unwrap_or(buffer).wrapping_add(u64::from(offset));
    // SAFETY: three globals of this image.
    in_pool(at, unsafe { get(engine(POOL)) })
}
const POOL: usize = 0x9E1_DAC0;

fn in_pool(at: u64, [cpu, bytes, card]: [u64; 3]) -> u64 {
    let from = at.wrapping_sub(cpu);
    if from < bytes { card.wrapping_add(from) } else { at }
}

/// Keeps what the rows of `request` say by the record made from them. `flags`:
/// those of a function that does not take them from the request.
///
/// # Safety
/// The engine's request with its rows, and the record.
unsafe fn keep(request: usize, record: usize, flags: Option<u32>) {
    if record != 0 {
        // SAFETY: by contract.
        rt::made(record, unsafe { said(request, flags) });
    }
}

const TOP: u32 = 1 << 28;

/// What the rows of `request` say.
///
/// # Safety
/// The engine's request with its rows.
unsafe fn said(request: usize, flags: Option<u32>) -> Structure {
    // SAFETY: by contract.
    unsafe {
        let (rows, word) = (get::<usize>(request), get::<u32>(request + 0x10));
        let count = if rows == 0 { 0 } else { (word & 0x3FF_FFFF) as usize };
        let flags = flags.unwrap_or_else(|| rt::build_flags(word));
        if word & TOP != 0 {
            let wanted = get::<u64>(request + 0x18);
            let rows = (0..count).map(|i| get::<rt::InstanceRow>(rows + i * size_of::<rt::InstanceRow>()));
            let mut top = Structure::of_instances(flags, rows.filter_map(|row| rt::instance(&row, wanted)).collect());
            top.scene = scene_of(get(request)).map(|scene| (scene, wanted.trailing_zeros()));
            top
        } else {
            let rows = (0..count).map(|i| get::<rt::Row>(rows + i * size_of::<rt::Row>()));
            Structure::of_geometries(flags, rows.map(|row| rt::geometry(&row, address, |at| get(at as usize))).collect())
        }
    }
}

/// The place in the engine's table of the scene whose instance rows lie at
/// `rows`: global `0840_A4F4` their number, `0840_A500` the first, 0x460 bytes
/// each, the rows at its +0x28 (`016E_FA6B` to `016E_FB0E`).
fn scene_of(rows: usize) -> Option<u32> {
    const NUMBER: usize = 0x840_A4F4;
    const SCENES: usize = 0x840_A500;
    const EACH: usize = 0x460;
    // SAFETY: globals of this image; the table is as long as it says.
    let number = unsafe { get::<u32>(engine(NUMBER)) }.min(64);
    // SAFETY: as above.
    (0..number).find(|&i| rows != 0 && unsafe { get::<usize>(engine(SCENES) + i as usize * EACH + 0x28) } == rows)
}

/// The records' memory for a frame: two pieces in turn, which the top levels'
/// batch changes.
const PIECES: usize = 0x75A_4800;
const USED: usize = 0x75A_4810;
const THERE: usize = 0x75A_4820;
const CURRENT: usize = 0x75A_4824;

/// The bytes of a record of `n` geometries, as the engine has them.
fn record_bytes(n: u64) -> u64 {
    0x40 + (n * 0x38).next_multiple_of(16) + n * 0x30
}

/// The end of a record of `bytes` behind `used` in a frame's piece, if it fits.
fn frame_end(used: u64, bytes: u64, there: bool) -> Option<u64> {
    const ROOM: u64 = 0x1A_8000;
    let end = used + bytes.next_multiple_of(16);
    (there && end <= ROOM).then_some(end)
}

const FOR_A_FRAME: u32 = 1 << 31;
const COMPACTED: u32 = 1 << 30;
const UPDATED: u32 = 1 << 29;

/// Memory for a record of `bytes`, as `0007_5480` finds it: `given` by the
/// caller, or of the frame's piece if it is `for_a_frame` and fits, or the
/// engine's allocator's; and [`FOR_A_FRAME`] for one counted in the piece.
unsafe fn room(bytes: u64, given: usize, for_a_frame: bool) -> (usize, u32) {
    // SAFETY: globals of this image, changed as the engine's function does.
    unsafe {
        let current = get::<u32>(engine(CURRENT)) as usize;
        let used = engine(USED) + 8 * current;
        let begin = get::<u64>(used);
        let end = frame_end(begin, bytes, get::<u8>(engine(THERE)) != 0).filter(|_| for_a_frame);
        if let Some(end) = end {
            put(used, end);
        }
        let record = match (given, end) {
            (0, Some(_)) => get::<usize>(engine(PIECES) + 8 * current) + begin as usize,
            (0, None) => {
                let allocate: extern "system" fn(u64, u64) -> usize = std::mem::transmute(engine(ALLOCATE));
                allocate(16, bytes)
            }
            (given, _) => given,
        };
        (record, if end.is_some() { FOR_A_FRAME } else { 0 })
    }
}
const ALLOCATE: usize = 0x4D9_C140;

/// A buffer the engine has locked for writing: +0 where, +8 its bytes twice,
/// +0x30 the one of the buffers that is this frame's, +0x3C how it is locked.
type Lock = [u64; 8];
const LOCK: usize = 0x4DB_7900;
const UNLOCK: usize = 0x4E8_ABD0;

/// The head of a top level's record.
fn top_head(sizes: [u64; 3], structure: &Structure, word: u32, instances: u64) -> [u64; 8] {
    let count = u64::from(structure.count());
    let update = if word & UPDATED == 0 { 0 } else { sizes[2] };
    // (No buffer for a compacted size; kind 0; the instances lie in a row.)
    [sizes[0], sizes[1], update, count, 0, u64::from(structure.flags) << 32, count, instances]
}

/// Makes the record of a top level and writes its instances for the card.
/// (The engine's has the console's builder take longer codes meanwhile, which
/// asks nothing of the host's.)
///
/// # Safety
/// The engine's request for a top level: +8 the buffers for the instances, one
/// of them in turn.
unsafe fn make_top(request: usize, sizes: impl Fn(&Structure) -> [u64; 3]) -> usize {
    // SAFETY: the request, and the engine's functions for a buffer it writes.
    unsafe {
        let word = get::<u32>(request + 0x10);
        // (The frame's piece is for bottom levels, whatever bit 31 says:
        // `0007_54BF`.)
        let (record, _) = room(0x40, get(request + 0x20), false);
        if record == 0 {
            return 0;
        }
        put(request + 0x28, 0u64);
        let mut structure = said(request, None);
        let buffers = get::<usize>(request + 8);
        let lock: extern "system" fn(usize, *mut Lock) -> u8 = std::mem::transmute(engine(LOCK));
        let mut locked: Lock = [0, 0, 0, 0, 0, 0, 0, 1 << 32];
        let instances = if lock(buffers, &mut locked) != 0 {
            let buffer = get::<usize>(buffers);
            let bytes = (u32::from(get::<u16>(buffer + 0xC)) & 0xFFF).wrapping_mul(get(buffer + 8));
            locked[1] = u64::from(bytes) | u64::from(bytes) << 32;
            let mut to = locked[0] as *mut rt::Instance;
            for instance in written_instances(request) {
                to.write_unaligned(instance);
                to = to.add(1);
            }
            let unlock: extern "system" fn(*mut Lock) = std::mem::transmute(engine(UNLOCK));
            unlock(&mut locked);
            get::<u64>(locked[6] as usize + 0x38)
        } else {
            let scene = structure.scene;
            structure = Structure::of_instances(structure.flags, Vec::new());
            structure.scene = scene;
            0
        };
        put(record, top_head(sizes(&structure), &structure, word, instances));
        rt::made(record, structure);
        record
    }
}

/// The instances of `request` as the engine writes them: [`rt::instance`]'s,
/// and two bits beside D3D12's flags that are the console's own.
///
/// # Safety
/// The engine's request for a top level.
unsafe fn written_instances(request: usize) -> impl Iterator<Item = rt::Instance> {
    // SAFETY: by contract.
    let (rows, word, wanted) = unsafe { (get::<usize>(request), get::<u32>(request + 0x10), get::<u64>(request + 0x18)) };
    let count = if rows == 0 { 0 } else { (word & 0x3FF_FFFF) as usize };
    (0..count).filter_map(move |i| {
        // SAFETY: by contract.
        let row = unsafe { get::<rt::InstanceRow>(rows + i * size_of::<rt::InstanceRow>()) };
        let mut instance = rt::instance(&row, wanted)?;
        instance[13] |= (row[9] >> 63) as u32 * 0xC000_0000;
        Some(instance)
    })
}

/// Makes the record of a bottom level as `0007_5480` does, or `00AC_FB80` for a
/// `prebuilt` one: the same memory, and of what is in it the head. The rows
/// are kept beside it.
///
/// # Safety
/// The engine's request for a bottom level.
unsafe fn make_record(request: usize, prebuilt: bool) -> usize {
    const BOTTOM: u64 = 1;
    // SAFETY: the request, and memory the engine's own functions give, as long
    // as they are asked for.
    unsafe {
        let word = get::<u32>(request + 0x10);
        let structure = said(request, prebuilt.then_some(PREBUILT_FLAGS));
        let bytes = record_bytes(u64::from(word & 0x3FF_FFFF));
        let given = if prebuilt { 0 } else { get::<usize>(request + 0x20) };
        let (record, for_a_frame) = room(bytes, given, prebuilt || word & FOR_A_FRAME != 0);
        if record == 0 {
            return 0;
        }
        // (Of a prebuilt one no sizes are asked.)
        let mut sizes = if prebuilt { [0; 3] } else { rt::sizes(&structure) };
        if word & UPDATED == 0 {
            sizes[2] = 0;
        }
        let read_back = if !prebuilt && word & COMPACTED != 0 { make_read_back() } else { 0 };
        if !prebuilt {
            put(request + 0x28, read_back);
        }
        let number = structure.count() | for_a_frame;
        // The kind, the number of nothing described, and where that would be.
        let head = [
            sizes[0], sizes[1], sizes[2], u64::from(number), read_back as u64,
            BOTTOM | u64::from(structure.flags) << 32, 0, record as u64 + 0x40,
        ];
        put(record, head);
        rt::made(record, structure);
        record
    }
}

/// The buffer a compacted size is read from, 8 bytes of 0 at first.
unsafe fn make_read_back() -> usize {
    const MAKE: usize = 0x247_7FE0;
    const LIKE: usize = 0x75E_7630;
    let zeros = [0u64; 1];
    let begin: [u64; 6] = [zeros.as_ptr() as u64, 8, 0, 0, 0, 0];
    // SAFETY: the engine's function with the arguments `0007_5480` gives it.
    unsafe {
        let make: extern "system" fn(usize, u32, u32, *const [u64; 6]) -> usize = std::mem::transmute(engine(MAKE));
        make(get(engine(LIKE)), 2, 0x200, &begin)
    }
}

/// `04EE_2A00(rows, request's word, result, scratch)`: the sizes of a bottom
/// level that has no record yet.
extern "system" fn sizes(rows: usize, word: u32, result: *mut u64, scratch: *mut u64) {
    // SAFETY: the engine's rows and the places for the answer.
    unsafe {
        let rows = (0..(word & 0x3FF_FFFF) as usize).map(|i| get::<rt::Row>(rows + i * size_of::<rt::Row>()));
        // (No address counts, nor what a matrix holds.)
        let rows = rows.map(|row| rt::geometry(&row, |_, _| 0, |_| [0; 8])).collect();
        let sizes = rt::sizes(&Structure::of_geometries(rt::build_flags(word & !TOP), rows));
        result.write_unaligned(sizes[0]);
        scratch.write_unaligned(sizes[1]);
    }
}

extern "system" fn sizes_compared(rows: usize, word: u32, result: *mut u64, scratch: *mut u64) {
    // SAFETY: the function as it was, and its arguments.
    unsafe {
        let original: extern "system" fn(usize, u32, *mut u64, *mut u64) = std::mem::transmute(ORIGINAL[SIZES].load(Relaxed));
        original(rows, word, result, scratch);
        if rt::takes() {
            let mut ours = [0u64; 2];
            let [a, b] = &mut ours;
            sizes(rows, word, a, b);
            rt::compared_answer("sizes of a structure with no record", ours, [result.read_unaligned(), scratch.read_unaligned()]);
        }
    }
}

/// `04EE_28B0(record, i, vertices, indices, opaque)`.
extern "system" fn likeness(record: usize, i: u32, vertices: *mut u32, indices: *mut u32, opaque: *mut u8) {
    let of = rt::likeness(record, i);
    // SAFETY: the places for the answer.
    unsafe {
        vertices.write_unaligned(of.0);
        indices.write_unaligned(of.1);
        opaque.write_unaligned(u8::from(of.2));
    }
}

extern "system" fn likeness_compared(record: usize, i: u32, vertices: *mut u32, indices: *mut u32, opaque: *mut u8) {
    // SAFETY: the function as it was, and its arguments.
    unsafe {
        let original: extern "system" fn(usize, u32, *mut u32, *mut u32, *mut u8) = std::mem::transmute(ORIGINAL[LIKENESS].load(Relaxed));
        original(record, i, vertices, indices, opaque);
        let theirs = (vertices.read_unaligned(), indices.read_unaligned(), opaque.read_unaligned() != 0);
        rt::compared_answer("likeness of a geometry", rt::likeness(record, i), theirs);
    }
}

/// `00AC_FB80(request)`: the record of a prebuilt structure.
extern "system" fn describe_prebuilt(request: usize) -> usize {
    // SAFETY: the engine's request.
    unsafe { make_record(request, true) }
}
/// The only flags it states: trace fast, little memory.
const PREBUILT_FLAGS: u32 = 0x14;

extern "system" fn describe_prebuilt_compared(request: usize) -> usize {
    // SAFETY: the function as it was; the engine's request and its record.
    unsafe {
        let original: extern "system" fn(usize) -> usize = std::mem::transmute(ORIGINAL[PREBUILT].load(Relaxed));
        let record = original(request);
        keep(request, record, Some(PREBUILT_FLAGS));
        record
    }
}

/// `04EE_1870(from, to)`: copies a record. Of one of ours there is the head
/// alone; its rows are known by it.
extern "system" fn move_record(from: usize, to: usize) {
    // SAFETY: a record's head, and memory for one as large.
    unsafe {
        let mut head = get::<[u64; 8]>(from);
        head[7] = to as u64 + 0x40;
        put(to, head);
    }
    rt::moved(from, to);
}

extern "system" fn move_record_compared(from: usize, to: usize) {
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize, usize) = unsafe { std::mem::transmute(ORIGINAL[MOVE].load(Relaxed)) };
    original(from, to);
    rt::moved(from, to);
}

/// `0503_CAA0`: a record's geometry gets other vertices.
extern "system" fn set_vertices(record: usize, i: u32, buffer: u64, stride: u32, count: u32) {
    rt::vertices_set(record, i, address(buffer, 0), stride, count);
}

extern "system" fn set_vertices_compared(record: usize, i: u32, buffer: u64, stride: u32, count: u32) {
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize, u32, u64, u32, u32) =
        unsafe { std::mem::transmute(ORIGINAL[VERTICES].load(Relaxed)) };
    original(record, i, buffer, stride, count);
    set_vertices(record, i, buffer, stride, count);
}

/// `0503_CBF0`: and other indices.
extern "system" fn set_indices(record: usize, i: u32, buffer: u64, size: u32, count: u32) {
    rt::indices_set(record, i, address(buffer, 0), size, count);
}

extern "system" fn set_indices_compared(record: usize, i: u32, buffer: u64, size: u32, count: u32) {
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize, u32, u64, u32, u32) =
        unsafe { std::mem::transmute(ORIGINAL[INDICES].load(Relaxed)) };
    original(record, i, buffer, size, count);
    set_indices(record, i, buffer, size, count);
}

/// What differs between contexts for graphics and for compute.
struct Side {
    /// The holder of the list in the context.
    holder: usize,
    /// Back from the holder: the count of the work under way.
    busy: usize,
    open: usize,
    send_barriers: usize,
    is_full: usize,
    hand_over: usize,
    /// The engine's batch, copy and unpacking in [`ORIGINAL`].
    engines: [usize; 3],
}

const SIDES: [Side; 2] = [
    Side {
        holder: 0x1_2780,
        busy: 0x5E8,
        open: 0x18_8430,
        send_barriers: 0x4E3_4010,
        is_full: 0x4E8_8F60,
        hand_over: 0x5_6CB0,
        engines: [5, 6, 7],
    },
    Side {
        holder: 0x1_2300,
        busy: 0x168,
        open: 0x247_4A90,
        send_barriers: 0x4DA_6190,
        is_full: 0x4F2_5D00,
        hand_over: 0x56A_4940,
        engines: [8, 9, 10],
    },
];
const GRAPHICS: usize = 0;
const COMPUTE: usize = 1;

/// The open list of `holder`, opened if it is not.
unsafe fn list(side: &Side, holder: usize) -> usize {
    // SAFETY: the holder of this thread's context.
    unsafe {
        if get::<usize>(holder + 0x48) == 0 {
            let open: extern "system" fn(usize) -> u64 = std::mem::transmute(engine(side.open));
            open(holder);
        }
        get(holder + 0x48)
    }
}

/// A barrier over all unordered access.
unsafe fn wait_for_all(side: &Side, holder: usize) {
    const UNORDERED: [u64; 4] = [2, 0, 0, 0];
    // SAFETY: the list's `ResourceBarrier`.
    unsafe {
        let list = list(side, holder);
        method!(list, 0xD0, u32, usize)(list, 1, UNORDERED.as_ptr() as usize);
    }
}

/// What the engine does after each call of the builder: gives the list away
/// and goes on with another, once its memory is nearly used up and the work
/// counted ([`Side::busy`]) is done.
unsafe fn hand_over_if_full(side: &Side, holder: usize) {
    const HELP: usize = 0x3_7A50;
    let context = holder - side.holder;
    // SAFETY: the engine's own functions with their arguments.
    unsafe {
        let busy = get::<usize>(holder - side.busy);
        let state = || (busy as *const u32).read_volatile();
        let is_full: extern "system" fn(usize) -> u8 = std::mem::transmute(engine(side.is_full));
        if state() & 0xC00_0000 != 0 || is_full(context) == 0 {
            return;
        }
        let help: extern "system" fn(usize, u8, u8) -> u64 = std::mem::transmute(engine(HELP));
        while state() & 0xE00_0000 != 0x200_0000 {
            help(busy, 0, 1);
        }
        let hand_over: extern "system" fn(usize) -> u64 = std::mem::transmute(engine(side.hand_over));
        hand_over(context);
    }
}

/// Where each build's scratch begins, by the bytes it needs, and whether the
/// buffer is begun again before it: when the `room` is used up. (`None`: the
/// engine does not look.)
fn scratch_places(needs: impl IntoIterator<Item = u64>, room: Option<u64>) -> Vec<(u64, bool)> {
    let mut at = 0u64;
    let place = |need: u64| {
        let need = need.next_multiple_of(256);
        let again = room.is_some_and(|room| at + need > room);
        let here = if again { 0 } else { at };
        at = here + need;
        (here, again)
    };
    needs.into_iter().map(place).collect()
}

/// The buffer the engine's batch has the compacted sizes written to: its object.
const STAGING: usize = 0x75E_7628;
const ALLOW_COMPACTION: u32 = 2;

/// A batch as the engine's function would hand it over, and whether the
/// scratch is begun again before each build. With ours in place the sizes go
/// where the CPU reads them.
unsafe fn batch(records: usize, places: usize, updates: usize, number: usize, scratch: u64, room: Option<u64>) -> (Vec<Build>, Vec<bool>) {
    // SAFETY: the arrays the engine passes, `number` long, and its records.
    unsafe {
        let bottoms = room.is_some();
        let record = |i: usize| get::<usize>(records + 8 * i);
        // 0 or 1, and only there for bottom levels.
        let update = |i: usize| if bottoms { usize::from(get::<u8>(updates + i)) } else { 0 };
        // +8 the bytes a build needs, +0x10 an update.
        let at = scratch_places((0..number).map(|i| get::<u64>(record(i) + 8 + 8 * update(i))), room);
        let staging = get::<usize>(engine(STAGING));
        let mut asked = 0;
        let builds = (0..number).map(|i| {
            let flags = || rt::flags_of(record(i)).unwrap_or_else(|| get(record(i) + 0x2C));
            let sized = bottoms && update(i) == 0 && flags() & ALLOW_COMPACTION != 0;
            let size_to = match sized.then(rt::mode) {
                None => 0,
                Some(Mode::Check) => get::<u64>(staging + 0x18) + asked * u64::from(get::<u16>(staging + 0xC) & 0xFFF),
                Some(_) => match get::<usize>(record(i) + 0x20) {
                    0 => 0,
                    buffer => {
                        let (resource, offset) = arguments_of(buffer, 0);
                        rt::read_back(resource, offset)
                    }
                },
            };
            asked += u64::from(sized);
            Build { record: record(i), place: get(places + 8 * i), update: update(i) != 0, scratch: scratch + at[i].0, size_to }
        });
        (builds.collect(), at.iter().map(|a| a.1).collect())
    }
}

type BuildBatch = extern "system" fn(usize, usize, usize, usize, u32, u64, u64, u8);

/// `bottoms`: the batch is of bottom levels.
#[allow(clippy::too_many_arguments)]
extern "system" fn build_batch<const SIDE: usize>(
    holder: usize, records: usize, places: usize, updates: usize, number: u32, scratch: u64, room: u64, bottoms: u8,
) {
    if number == 0 {
        return;
    }
    let side = &SIDES[SIDE];
    // SAFETY: called as the engine calls its function.
    unsafe {
        let (builds, again) = batch(records, places, updates, number as usize, scratch, (bottoms != 0).then_some(room));
        send_barriers(side, holder);
        if bottoms != 0 {
            wait_for_all(side, holder);
        } else {
            begin_frame_records();
        }
        let mut from = 0;
        while from < builds.len() {
            let more = again[from + 1..].iter().position(|&again| again).map_or(builds.len(), |n| from + 1 + n);
            let to = more.min(from + MOST);
            if again[from] {
                wait_for_all(side, holder);
            }
            rt::build(list(side, holder), &builds[from..to]);
            hand_over_if_full(side, holder);
            from = to;
        }
        wait_for_all(side, holder);
    }
}

#[allow(clippy::too_many_arguments)]
extern "system" fn build_batch_compared<const SIDE: usize>(
    holder: usize, records: usize, places: usize, updates: usize, number: u32, scratch: u64, room: u64, bottoms: u8,
) {
    // SAFETY: called as the engine calls its function, which is as it was.
    unsafe {
        let engines: BuildBatch = std::mem::transmute(ORIGINAL[SIDES[SIDE].engines[0]].load(Relaxed));
        let original = || engines(holder, records, places, updates, number, scratch, room, bottoms);
        if number == 0 || !rt::takes() {
            return original();
        }
        let (builds, _) = batch(records, places, updates, number as usize, scratch, (bottoms != 0).then_some(room));
        rt::expecting(&builds, original);
    }
}

/// Builds recorded at once, between two looks at how full the list is.
const MOST: usize = 128;

unsafe fn send_barriers(side: &Side, holder: usize) {
    // SAFETY: the engine's function, or ours in its place.
    unsafe {
        let send: extern "system" fn(usize) -> u64 = std::mem::transmute(engine(side.send_barriers));
        send(holder);
    }
}

/// The records of a frame are made in two pieces of memory in turn: the top
/// levels' batch is the last to read one, and begins the other.
unsafe fn begin_frame_records() {
    // SAFETY: globals of this image, changed as the engine's function does.
    unsafe {
        let other = !get::<u32>(engine(CURRENT)) & 1;
        put(engine(CURRENT), other);
        put(engine(USED) + 8 * other as usize, 0u64);
    }
}

extern "system" fn compact<const SIDE: usize>(holder: usize, sources: usize, places: usize, number: u32) {
    if number == 0 {
        return;
    }
    let side = &SIDES[SIDE];
    // SAFETY: called as the engine calls its function.
    unsafe {
        for i in 0..number as usize {
            rt::compact(list(side, holder), get(sources + 8 * i), get(places + 8 * i));
            hand_over_if_full(side, holder);
        }
        wait_for_all(side, holder);
    }
}

extern "system" fn compact_compared<const SIDE: usize>(holder: usize, sources: usize, places: usize, number: u32) {
    // SAFETY: called as the engine calls its function, which is as it was.
    unsafe {
        let engines: extern "system" fn(usize, usize, usize, u32) = std::mem::transmute(ORIGINAL[SIDES[SIDE].engines[1]].load(Relaxed));
        let original = || engines(holder, sources, places, number);
        if number == 0 || !rt::takes() {
            return original();
        }
        let of = |i: usize| Build { record: get(sources + 8 * i), place: get(places + 8 * i), update: false, scratch: 0, size_to: 0 };
        rt::expecting(&(0..number as usize).map(of).collect::<Vec<_>>(), original);
    }
}

/// Whether the prebuilt structure at `source` still is as it was on the disk,
/// by the engine's own test (`0249_0AB6` to `0249_0AED`): +0x20 less +0x28 is
/// where its second head lies (0x38 should that be below 0), whose byte 3 has
/// bit 0 set. One that is not packed is not handed over, so it is not built
/// here either.
unsafe fn is_packed(source: u64) -> bool {
    // SAFETY: a prebuilt structure the engine looks at in the same way, at the
    // place the CPU has it if it lies in the pool.
    unsafe {
        let [cpu, bytes, card] = get::<[u64; 3]>(engine(POOL));
        let at = in_pool(source, [card, bytes, cpu]);
        let head = second_head(get(at as usize + 0x20), get(at as usize + 0x28));
        get::<u8>(at.wrapping_add(head) as usize + 3) & 1 != 0
    }
}

fn second_head(end: u64, after: u64) -> u64 {
    end.checked_sub(after).unwrap_or(0x38)
}

/// The records and places of those prebuilt structures that are to be built.
unsafe fn unpacked(sources: usize, places: usize, records: usize, number: u32) -> Vec<(usize, u64)> {
    // SAFETY: the arrays the engine passes, `number` long.
    unsafe {
        let there = (0..number as usize).filter(|i| {
            let source = get::<u64>(sources + 8 * i);
            source != 0 && get::<u64>(places + 8 * i) != 0 && is_packed(source)
        });
        there.map(|i| (get(records + 8 * i), get(places + 8 * i))).collect()
    }
}

extern "system" fn unpack<const SIDE: usize>(holder: usize, sources: usize, places: usize, records: usize, number: u32) {
    let side = &SIDES[SIDE];
    // SAFETY: called as the engine calls its function.
    unsafe {
        let wanted = unpacked(sources, places, records, number);
        for some in wanted.chunks(16) {
            rt::unpack(list(side, holder), some);
            hand_over_if_full(side, holder);
        }
        if !wanted.is_empty() {
            wait_for_all(side, holder);
        }
    }
}

extern "system" fn unpack_compared<const SIDE: usize>(holder: usize, sources: usize, places: usize, records: usize, number: u32) {
    // SAFETY: called as the engine calls its function, which is as it was.
    unsafe {
        let engines: extern "system" fn(usize, usize, usize, usize, u32) =
            std::mem::transmute(ORIGINAL[SIDES[SIDE].engines[2]].load(Relaxed));
        let original = || engines(holder, sources, places, records, number);
        if number == 0 || !rt::takes() {
            return original();
        }
        let wanted = unpacked(sources, places, records, number);
        let of = |&(record, place): &(usize, u64)| Build { record, place, update: false, scratch: 0, size_to: 0 };
        rt::expecting(&wanted.iter().map(of).collect::<Vec<_>>(), original);
    }
}

// Places in [`SITES`] (5 to 10: [`SIDES`]).
const PREBUILT: usize = 1;
const MOVE: usize = 2;
const VERTICES: usize = 3;
const INDICES: usize = 4;
const LIKENESS: usize = 11;
const SIZES: usize = 12;

/// push r15, r14, r13, r12, rsi, rdi, rbp, rbx
const ENTRY: [u8; 12] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53];

/// push rbp, r15, r14, r13, r12, rsi, rdi, rbx
const BATCH: [u8; 12] = [0x55, 0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x53];

/// A function of the engine's and ours for it.
struct Site {
    at: usize,
    /// Its first instructions, for the hook alone.
    entry: &'static [u8],
    ours: *const (),
    /// The engine's, compared with ours.
    compared: *const (),
}

// SAFETY: offsets and the addresses of functions, never written.
unsafe impl Sync for Site {}

macro_rules! site {
    ($at:literal, $entry:expr, $ours:expr, $compared:expr) => {
        Site { at: $at, entry: $entry, ours: $ours as *const (), compared: $compared as *const () }
    };
}

static SITES: [Site; 13] = [
    site!(0x7_5480, &ENTRY, describe, describe_compared),
    site!(0xAC_FB80, &ENTRY, describe_prebuilt, describe_prebuilt_compared),
    // push r14, rsi, rdi, rbx; sub rsp, 28h
    site!(0x4EE_1870, &[0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x28], move_record, move_record_compared),
    // mov edx, edx; mov eax, [rsp+28h]
    site!(0x503_CAA0, &[0x89, 0xD2, 0x8B, 0x44, 0x24, 0x28], set_vertices, set_vertices_compared),
    // mov eax, edx; mov edx, [rsp+28h]
    site!(0x503_CBF0, &[0x89, 0xD0, 0x8B, 0x54, 0x24, 0x28], set_indices, set_indices_compared),
    site!(0x249_0110, &BATCH, build_batch::<GRAPHICS>, build_batch_compared::<GRAPHICS>),
    site!(0x249_08F0, &ENTRY, compact::<GRAPHICS>, compact_compared::<GRAPHICS>),
    site!(0x249_0A20, &ENTRY, unpack::<GRAPHICS>, unpack_compared::<GRAPHICS>),
    site!(0xFE_4E50, &BATCH, build_batch::<COMPUTE>, build_batch_compared::<COMPUTE>),
    site!(0xBD_96A0, &ENTRY, compact::<COMPUTE>, compact_compared::<COMPUTE>),
    site!(0xEA_6C60, &ENTRY, unpack::<COMPUTE>, unpack_compared::<COMPUTE>),
    // mov eax, edx; mov rdx, [rsp+28h]
    site!(0x4EE_28B0, &[0x89, 0xD0, 0x48, 0x8B, 0x54, 0x24, 0x28], likeness, likeness_compared),
    // push rbp, rsi, rdi, rbx; sub rsp, 38h
    site!(0x4EE_2A00, &[0x55, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x38], sizes, sizes_compared),
];
static ORIGINAL: [AtomicUsize; SITES.len()] = [const { AtomicUsize::new(0) }; SITES.len()];

/// Places the hooks. Call before the title runs.
pub fn install(hash: &str, base: usize) {
    if larp_hle::native::level() == 0 && rt::mode() == Mode::Off {
        return;
    }
    if !hash.eq_ignore_ascii_case(crate::flush::BUILD) {
        tracing::warn!("native: another build, ray tracing's functions are as they were");
        return;
    }
    crate::compute::based(base);
    // (Without ours the first alone, whose engine's is given the card's
    // addresses.)
    let sites = if rt::mode() == Mode::Off { &SITES[..1] } else { &SITES[..] };
    for (site, original) in sites.iter().zip(&ORIGINAL) {
        let hook = match rt::mode() {
            Mode::Off => describe_moved as *const (),
            Mode::On => site.ours,
            Mode::Check => site.compared,
        };
        // SAFETY: offsets of this exact image, whose bytes are compared
        // first; no title code runs yet.
        if let Err(e) = unsafe { larp_loader::detour(base + site.at, site.entry, &[], hook as usize, original) } {
            // (The build is this one, so its bytes are as known. The engine's
            // others cannot read a record of ours.)
            tracing::error!("native ray tracing: title+{:#x} not hooked: {e}; structures will be wrong", site.at);
        }
    }
    match rt::mode() {
        Mode::Off => tracing::info!("native: title+{:#x} is given the card's addresses", SITES[0].at),
        Mode::On => tracing::info!("native ray tracing: {} functions of the engine's are replaced", SITES.len()),
        Mode::Check => tracing::info!("native ray tracing: {} functions of the engine's are compared", SITES.len()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::enginetest::{BASE, Dice, World, image, same, say};

    static TURN: AtomicUsize = AtomicUsize::new(0);
    static LOCKS: AtomicUsize = AtomicUsize::new(0);
    static GIVES: AtomicUsize = AtomicUsize::new(0);

    extern "system" fn lock(buffers: usize, locked: *mut Lock) -> u8 {
        // SAFETY: the buffers made below, and the caller's 64 bytes.
        unsafe {
            say(1, vec![buffers as u64, (*locked)[7] >> 32 & 0xFF, (*locked)[7] as u32 as u64]);
            if LOCKS.load(Relaxed) == 0 {
                return 0;
            }
            let buffer = get::<usize>(buffers + 8 * TURN.load(Relaxed));
            (*locked)[0] = get(buffer + 0x28);
            (*locked)[6] = buffer as u64;
            1
        }
    }
    extern "system" fn unlock(locked: *const Lock) {
        // SAFETY: what was locked above.
        let locked = unsafe { *locked };
        say(2, vec![locked[0], locked[1], locked[6]]);
    }
    extern "system" fn current(_: usize) -> u32 {
        TURN.load(Relaxed) as u32
    }
    extern "system" fn allocate(align: u64, bytes: u64) -> usize {
        say(3, vec![align, bytes]);
        GIVES.load(Relaxed)
    }
    fn sizes_for(count: u32, flags: u32) -> [u64; 3] {
        [0x1000 + 64 * u64::from(count), 0x2000 + u64::from(flags), 0x300]
    }
    /// The builder's: the kind, flags and number, then the instances.
    extern "system" fn asked(_: usize, inputs: *const [u32; 6], stream: usize, info: *mut [u64; 3]) {
        // SAFETY: the engine's description and its place for the answer.
        unsafe {
            let [kind, flags, count, layout, ..] = *inputs;
            assert_eq!((kind, layout, stream), (0, 0, 0));
            *info = sizes_for(count, flags);
        }
    }
    extern "system" fn longer_codes(_: usize, _: u8) {}

    /// `0007_5480` for top levels: the record, the instances to the bit, what
    /// is locked, and how much of the frame's piece is used.
    #[test]
    #[ignore = "needs the title's program (LARP_TEST_IMAGE)"]
    fn a_top_levels_record_is_the_engines() {
        let Some(()) = image() else { return };
        const BUILDER: [usize; 2] = [0x679_3F98, 0x679_3FA8];
        let stubs = [
            (LOCK, lock as *const () as usize),
            (UNLOCK, unlock as *const () as usize),
            (0x4E6_CF90, current as *const () as usize),
            (ALLOCATE, allocate as *const () as usize),
        ];
        let (mut w, mut dice) = (World::new(), Dice(0x75480));
        let mut seen = [0usize; 6];
        // SAFETY: the image is ours to change; its functions are put back.
        unsafe {
            let were = stubs.map(|(at, _)| get::<[u8; 12]>(engine(at)));
            for (at, to) in stubs {
                put(engine(at), [0x48u8, 0xB8]); // mov rax, to; jmp rax
                put(engine(at + 2), to);
                put(engine(at + 10), [0xFFu8, 0xE0]);
            }
            put(engine(BUILDER[0]), asked as *const () as usize);
            put(engine(BUILDER[1]), longer_codes as *const () as usize);
            for case in 0..20_000 {
                w.clear();
                let n = dice.roll(6) as usize;
                let rows = w.make(96 * n.max(1));
                for i in 0..24 * n {
                    put(rows + 4 * i, dice.roll(u32::MAX));
                }
                let request = w.make(0x30);
                let wanted = [1u64, 1 << 34, 1 << 35, 0x7_FFFF_FFFF, 0][dice.roll(5) as usize] | u64::from(dice.roll(2)) << 63;
                let flags = [0, FOR_A_FRAME][dice.roll(2) as usize] | [0, UPDATED][dice.roll(2) as usize] | dice.roll(4) << 26;
                let buffers = w.make(0x30);
                for turn in 0..3 {
                    let buffer = w.make(0x48);
                    put(buffer + 8, 512u32);
                    put(buffer + 0xC, 64u16 | (dice.roll(16) as u16) << 12);
                    put(buffer + 0x28, w.make(64 * 6));
                    put(buffer + 0x38, 0x5000_0000u64 + 0x1_0000 * turn);
                    put(buffers + 8 * turn as usize, buffer);
                }
                put(request, rows);
                put(request + 8, buffers);
                put(request + 0x10, flags | TOP | n as u32);
                put(request + 0x18, wanted);
                put(request + 0x20, if dice.roll(3) == 0 { w.make(0x40) } else { 0 });
                put(request + 0x28, 0x1234u64);
                TURN.store(dice.roll(3) as usize, Relaxed);
                LOCKS.store(usize::from(dice.roll(8) != 0), Relaxed);
                GIVES.store(w.make(0x40), Relaxed);
                // (The last that fits, the first that does not, and others.)
                let used = [0u64, 0x1A_7FC0, 0x1A_7FD0, 0x100][dice.roll(4) as usize];
                let (which, there) = (dice.roll(2), dice.roll(8) != 0);
                let piece = w.make(0x80).wrapping_sub(used as usize);
                let frame = || {
                    put(engine(PIECES), [piece; 2]);
                    put(engine(USED), [used; 2]);
                    put(engine(THERE), u8::from(there));
                    put(engine(CURRENT), which);
                };
                let mut made = [(0usize, [0u64; 2]); 2];
                let [theirs, ours] = &mut made;
                let f: extern "system" fn(usize) -> usize = std::mem::transmute(BASE + SITES[0].at);
                let answer = |s: &Structure| sizes_for(s.count(), s.flags);
                same(&mut w, &(case, n, flags, wanted), || { frame(); *theirs = (f(request), get(engine(USED))); }, || { frame(); *ours = (make_top(request, answer), get(engine(USED))); });
                assert_eq!(made[0], made[1], "{case}: the record's place and the frame's piece");
                let head = get::<[u64; 8]>(made[1].0);
                seen[0] += n;
                seen[1] += head[6] as usize;
                assert_eq!((head[3], made[1].1), (head[6], [used; 2]), "{case}: nothing of the frame's piece");
                seen[2] += usize::from(flags & FOR_A_FRAME != 0);
                seen[3] += usize::from(LOCKS.load(Relaxed) == 0);
                seen[4] += usize::from(made[1].0 == GIVES.load(Relaxed));
                seen[5] += usize::from(head[2] != 0);
            }
            for ((at, _), was) in stubs.into_iter().zip(were) {
                put(engine(at), was);
            }
        }
        assert!(seen.iter().all(|&n| n > 500), "{seen:?}");
        println!("top levels: rows, of them instances, asked for a frame, not locked, allocated, for updates {seen:?}, all the same");
    }

    #[test]
    fn every_function_is_named_once() {
        for (i, site) in SITES.iter().enumerate() {
            assert!(SITES[..i].iter().all(|s| s.at != site.at && s.ours != site.ours), "{:#x}", site.at);
            assert!(site.ours != site.compared && site.entry.len() >= 5);
        }
        // The compared ones find the engine's by these.
        let at = |i: usize| SITES[i].at;
        assert_eq!([at(PREBUILT), at(MOVE), at(VERTICES), at(INDICES), at(LIKENESS), at(SIZES)], [0xAC_FB80, 0x4EE_1870, 0x503_CAA0, 0x503_CBF0, 0x4EE_28B0, 0x4EE_2A00]);
        assert_eq!(SIDES[GRAPHICS].engines.map(at), [0x249_0110, 0x249_08F0, 0x249_0A20]);
        assert_eq!(SIDES[COMPUTE].engines.map(at), [0xFE_4E50, 0xBD_96A0, 0xEA_6C60]);
    }

    #[test]
    fn scratch_is_begun_again_when_it_is_used_up() {
        let needs = [100, 256, 300, 1, 700];
        let at = [(0, false), (256, false), (512, false), (0, true), (256, false)];
        assert_eq!(scratch_places(needs, Some(1024)), at);
        let end_to_end = [(0, false), (256, false), (512, false), (1024, false), (1280, false)];
        assert_eq!(scratch_places(needs, None), end_to_end, "top levels");
        assert_eq!(scratch_places([4096, 1], Some(1024)), [(0, true), (0, true)], "one that never fits");
    }

    /// A prebuilt structure in memory of ours, outside any pool.
    #[test]
    fn a_structure_is_packed_by_the_bit_of_its_second_head() {
        static NO_POOL: [u64; 3] = [0; 3];
        crate::compute::based((NO_POOL.as_ptr() as usize).wrapping_sub(POOL));
        let mut blob = [0u64; 16];
        let packed = |blob: &[u64; 16]| unsafe { is_packed(std::hint::black_box(blob).as_ptr() as u64) };
        (blob[4], blob[5]) = (0x50, 0x10);
        assert!(!packed(&blob));
        blob[8] = 1 << 24;
        assert!(packed(&blob), "the head is at 0x40");
        blob[5] = 0x51;
        assert!(!packed(&blob), "below 0: at 0x38");
        blob[7] = 1 << 24;
        assert!(packed(&blob));
    }

    /// By `0007_549F` to `0007_5508`.
    #[test]
    fn a_record_takes_the_engines_room() {
        assert_eq!([0, 1, 2, 3].map(record_bytes), [0x40, 0x40 + 0x40 + 0x30, 0x40 + 0x70 + 0x60, 0x40 + 0xB0 + 0x90]);
        assert_eq!(frame_end(0x100, 0xB0, true), Some(0x1B0));
        assert_eq!((frame_end(0x1A_7F50, 0xB0, true), frame_end(0x1A_7F60, 0xB0, true)), (Some(0x1A_8000), None));
        assert_eq!(frame_end(0, 0x40, false), None, "no piece yet");
    }

    #[test]
    fn only_the_pool_has_two_addresses() {
        let pool = [0x1000, 0x100, 0x9000];
        assert_eq!([0xFFF, 0x1000, 0x10FF, 0x1100].map(|at| in_pool(at, pool)), [0xFFF, 0x9000, 0x90FF, 0x1100]);
        assert_eq!(in_pool(5, [0; 3]), 5, "no pool yet");
        assert_eq!(in_pool(0x9010, [0x9000, 0x100, 0x1000]), 0x1010, "and back");
    }

    #[test]
    fn only_triangles_of_native_buffers_are_moved() {
        let address = |p: u64| (p >= 100 && p < 200).then(|| p + 1000);
        let (plain, boxes) = ([1, 5, 6, 0, 0, 9], [0, 150, 150, 0, 0, 0]);
        assert_eq!(on_the_card(&[plain, boxes], address), None);
        let native = [0xFF, 150, 7, 3, 4, 5];
        assert_eq!(on_the_card(&[plain, native], address), Some(vec![plain, [0xFF, 1150, 7, 3, 4, 5]]));
    }
}
