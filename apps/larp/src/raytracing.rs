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
//! for where the holder lies and four functions they call ([`Side`]). `check`
//! runs the engine's and compares what they hand over.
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
//! A top level's record is the engine's still: the instances that `0007_5480`
//! writes are in D3D12's own form, and a pass of the engine's reads them after
//! the build (`016E_FFE5`, `0326_DBFC`).
//!
//! The compacted sizes go straight to where the CPU reads them (a record's
//! +0x20). The buffer they went through, global `075E_7628`, is named by the
//! two batches, and where it is made and ended (`05BB_D8F0`, `0248_B570`).

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

use larp_hle::native::rt::{self, Build, Mode, Structure};

use crate::compute::{arguments_of, engine, get, method, put};

const DESCRIBE: usize = 0x7_5480;
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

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

/// `given`: +0 the geometries, +0x10 their number in the low 26 bits, and
/// bit 28 for a structure of instances, whose list is another.
extern "system" fn describe(given: usize, a: u64, b: u64, c: u64) -> u64 {
    // SAFETY: the engine's request.
    if own_records() && unsafe { get::<u32>(given + 0x10) } & TOP == 0 {
        // SAFETY: as above.
        return unsafe { make_record(given, false) } as u64;
    }
    let record = describe_moved(given, a, b, c);
    if rt::mode() != Mode::Off {
        // SAFETY: the engine's request and the record it made from it.
        unsafe { keep(given, record as usize, None) };
    }
    record
}

fn describe_moved(given: usize, a: u64, b: u64, c: u64) -> u64 {
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ORIGINAL.load(Relaxed)) };
    // SAFETY: the engine's record and its list, alive for this call; the
    // function reads the list and keeps nothing of it.
    unsafe {
        let list = given as *mut usize;
        let word = ((given + 0x10) as *const u32).read_unaligned();
        let (own, count) = (list.read_unaligned(), (word & 0x3FF_FFFF) as usize);
        if word & 1 << 28 == 0 && own != 0 && count != 0 {
            let geometries = std::slice::from_raw_parts(own as *const Geometry, count);
            if let Some(moved) = on_the_card(geometries, |p| larp_hle::pieces::written_address(p as usize)) {
                list.write_unaligned(moved.as_ptr() as usize);
                let result = original(given, a, b, c);
                list.write_unaligned(own);
                return result;
            }
        }
    }
    original(given, a, b, c)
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

/// Set once every reader of a bottom level's record is ours.
static ALL_OURS: AtomicBool = AtomicBool::new(false);

/// Whether records are made without the console's description.
fn own_records() -> bool {
    ALL_OURS.load(Relaxed) && rt::takes()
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

/// Makes the record of a bottom level as `0007_5480` does, or `00AC_FB80` for a
/// `prebuilt` one: the same memory, and of what is in it the head. The rows
/// are kept beside it.
///
/// # Safety
/// The engine's request for a bottom level.
unsafe fn make_record(request: usize, prebuilt: bool) -> usize {
    const FOR_A_FRAME: u32 = 1 << 31;
    const COMPACTED: u32 = 1 << 30;
    const UPDATED: u32 = 1 << 29;
    const BOTTOM: u64 = 1;
    // SAFETY: the request, globals of this image and memory the engine's own
    // functions give, as long as they are asked for.
    unsafe {
        let word = get::<u32>(request + 0x10);
        let structure = said(request, prebuilt.then_some(PREBUILT_FLAGS));
        let bytes = record_bytes(u64::from(word & 0x3FF_FFFF));
        let given = if prebuilt { 0 } else { get::<usize>(request + 0x20) };
        let current = get::<u32>(engine(CURRENT)) as usize;
        let used = engine(USED) + 8 * current;
        let begin = get::<u64>(used);
        let frames = prebuilt || word & FOR_A_FRAME != 0;
        let end = frame_end(begin, bytes, get::<u8>(engine(THERE)) != 0).filter(|_| frames);
        if let Some(end) = end {
            put(used, end);
        }
        let record = match (given, end) {
            (0, Some(_)) => get::<usize>(engine(PIECES) + 8 * current) + begin as usize,
            (0, None) => {
                const ALLOCATE: usize = 0x4D9_C140;
                let allocate: extern "system" fn(u64, u64) -> usize = std::mem::transmute(engine(ALLOCATE));
                allocate(16, bytes)
            }
            (given, _) => given,
        };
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
        let number = structure.count() | if end.is_some() { FOR_A_FRAME } else { 0 };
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
extern "system" fn sizes(rows: usize, word: u32, result: *mut u64, scratch: *mut u64) -> u64 {
    // SAFETY: the function as it was; the rows and the places for the answer.
    unsafe {
        if !own_records() {
            let original: extern "system" fn(usize, u32, *mut u64, *mut u64) -> u64 =
                std::mem::transmute(OURS[SIZES].load(Relaxed));
            return original(rows, word, result, scratch);
        }
        let rows = (0..(word & 0x3FF_FFFF) as usize).map(|i| get::<rt::Row>(rows + i * size_of::<rt::Row>()));
        // (No address counts, nor what a matrix holds.)
        let rows = rows.map(|row| rt::geometry(&row, |_, _| 0, |_| [0; 8])).collect();
        let sizes = rt::sizes(&Structure::of_geometries(rt::build_flags(word & !TOP), rows));
        result.write_unaligned(sizes[0]);
        scratch.write_unaligned(sizes[1]);
        sizes[1]
    }
}

/// `04EE_28B0(record, i, vertices, indices, opaque)`.
extern "system" fn likeness(record: usize, i: u32, vertices: *mut u32, indices: *mut u32, opaque: *mut u8) -> u64 {
    // SAFETY: the function as it was; the places for the answer.
    unsafe {
        if !own_records() {
            let original: extern "system" fn(usize, u32, *mut u32, *mut u32, *mut u8) -> u64 =
                std::mem::transmute(OURS[LIKENESS].load(Relaxed));
            return original(record, i, vertices, indices, opaque);
        }
        let of = rt::likeness(record, i);
        vertices.write_unaligned(of.0);
        indices.write_unaligned(of.1);
        opaque.write_unaligned(u8::from(of.2));
        0
    }
}

/// `00AC_FB80(request)`: the record of a prebuilt structure.
extern "system" fn describe_prebuilt(request: usize) -> usize {
    // SAFETY: the function as it was; the engine's request and its record.
    unsafe {
        if own_records() {
            return make_record(request, true);
        }
        let original: extern "system" fn(usize) -> usize = std::mem::transmute(OURS[PREBUILT].load(Relaxed));
        let record = original(request);
        keep(request, record, Some(PREBUILT_FLAGS));
        record
    }
}
/// The only flags it states: trace fast, little memory.
const PREBUILT_FLAGS: u32 = 0x14;

extern "system" fn move_record(from: usize, to: usize) -> u64 {
    if own_records() {
        // SAFETY: a record's head, and memory for one as large.
        unsafe {
            let mut head = get::<[u64; 8]>(from);
            head[7] = to as u64 + 0x40;
            put(to, head);
        }
        rt::moved(from, to);
        return 0;
    }
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize, usize) -> u64 = unsafe { std::mem::transmute(OURS[MOVE].load(Relaxed)) };
    let result = original(from, to);
    rt::moved(from, to);
    result
}

extern "system" fn set_vertices(record: usize, i: u32, buffer: u64, stride: u32, count: u32) -> u64 {
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize, u32, u64, u32, u32) -> u64 =
        unsafe { std::mem::transmute(OURS[VERTICES].load(Relaxed)) };
    let result = if own_records() { 0 } else { original(record, i, buffer, stride, count) };
    rt::vertices_set(record, i, address(buffer, 0), stride, count);
    result
}

extern "system" fn set_indices(record: usize, i: u32, buffer: u64, size: u32, count: u32) -> u64 {
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize, u32, u64, u32, u32) -> u64 =
        unsafe { std::mem::transmute(OURS[INDICES].load(Relaxed)) };
    let result = if own_records() { 0 } else { original(record, i, buffer, size, count) };
    rt::indices_set(record, i, address(buffer, 0), size, count);
    result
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
    /// The engine's batch, copy and unpacking in [`OURS`].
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
        engines: [4, 5, 6],
    },
    Side {
        holder: 0x1_2300,
        busy: 0x168,
        open: 0x247_4A90,
        send_barriers: 0x4DA_6190,
        is_full: 0x4F2_5D00,
        hand_over: 0x56A_4940,
        engines: [7, 8, 9],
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

type BuildBatch = extern "system" fn(usize, usize, usize, usize, u32, u64, u64, u8) -> u64;

/// `bottoms`: the batch is of bottom levels.
#[allow(clippy::too_many_arguments)]
extern "system" fn build_batch<const SIDE: usize>(
    holder: usize, records: usize, places: usize, updates: usize, number: u32, scratch: u64, room: u64, bottoms: u8,
) -> u64 {
    let side = &SIDES[SIDE];
    // SAFETY: called as the engine calls its function.
    unsafe {
        let engines: BuildBatch = std::mem::transmute(OURS[side.engines[0]].load(Relaxed));
        let original = || engines(holder, records, places, updates, number, scratch, room, bottoms);
        if number == 0 || !rt::takes() {
            return original();
        }
        let (builds, again) = batch(records, places, updates, number as usize, scratch, (bottoms != 0).then_some(room));
        if rt::mode() == Mode::Check {
            return rt::expecting(&builds, original);
        }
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
        0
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

extern "system" fn compact<const SIDE: usize>(holder: usize, sources: usize, places: usize, number: u32) -> u64 {
    let side = &SIDES[SIDE];
    // SAFETY: called as the engine calls its function.
    unsafe {
        let engines: extern "system" fn(usize, usize, usize, u32) -> u64 = std::mem::transmute(OURS[side.engines[1]].load(Relaxed));
        let original = || engines(holder, sources, places, number);
        if number == 0 || !rt::takes() {
            return original();
        }
        let pairs: Vec<(u64, u64)> = (0..number as usize).map(|i| (get(sources + 8 * i), get(places + 8 * i))).collect();
        if rt::mode() == Mode::Check {
            let of = |&(source, place): &(u64, u64)| Build { record: source as usize, place, update: false, scratch: 0, size_to: 0 };
            return rt::expecting(&pairs.iter().map(of).collect::<Vec<_>>(), original);
        }
        for (source, place) in pairs {
            rt::compact(list(side, holder), source, place);
            hand_over_if_full(side, holder);
        }
        wait_for_all(side, holder);
        0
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

extern "system" fn unpack<const SIDE: usize>(
    holder: usize, sources: usize, places: usize, records: usize, number: u32,
) -> u64 {
    let side = &SIDES[SIDE];
    // SAFETY: called as the engine calls its function.
    unsafe {
        let engines: extern "system" fn(usize, usize, usize, usize, u32) -> u64 =
            std::mem::transmute(OURS[side.engines[2]].load(Relaxed));
        let original = || engines(holder, sources, places, records, number);
        if number == 0 || !rt::takes() {
            return original();
        }
        let there = (0..number as usize).filter(|i| {
            let source = get::<u64>(sources + 8 * i);
            source != 0 && get::<u64>(places + 8 * i) != 0 && is_packed(source)
        });
        let wanted: Vec<(usize, u64)> = there.map(|i| (get(records + 8 * i), get(places + 8 * i))).collect();
        if rt::mode() == Mode::Check {
            let of = |&(record, place): &(usize, u64)| Build { record, place, update: false, scratch: 0, size_to: 0 };
            return rt::expecting(&wanted.iter().map(of).collect::<Vec<_>>(), original);
        }
        for some in wanted.chunks(16) {
            rt::unpack(list(side, holder), some);
            hand_over_if_full(side, holder);
        }
        if !wanted.is_empty() {
            wait_for_all(side, holder);
        }
        0
    }
}

static OURS: [AtomicUsize; 12] = [const { AtomicUsize::new(0) }; 12];
const PREBUILT: usize = 0;
const MOVE: usize = 1;
const VERTICES: usize = 2;
const INDICES: usize = 3;
// (4 to 9: [`SIDES`].)
const LIKENESS: usize = 10;
const SIZES: usize = 11;

/// push r15, r14, r13, r12, rsi, rdi, rbp, rbx
const ENTRY: [u8; 12] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53];

/// The records' makers and changers first: should one not be as known, the
/// builds stay the engine's.
fn install_builds(base: usize) {
    // push rbp, r15, r14, r13, r12, rsi, rdi, rbx
    const BATCH: [u8; 12] = [0x55, 0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x53];
    let hooks: [(usize, &[u8], usize); 12] = [
        (0xAC_FB80, &ENTRY, describe_prebuilt as *const () as usize),
        // push r14, rsi, rdi, rbx; sub rsp, 28h
        (0x4EE_1870, &[0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x28], move_record as *const () as usize),
        // mov edx, edx; mov eax, [rsp+28h]
        (0x503_CAA0, &[0x89, 0xD2, 0x8B, 0x44, 0x24, 0x28], set_vertices as *const () as usize),
        // mov eax, edx; mov edx, [rsp+28h]
        (0x503_CBF0, &[0x89, 0xD0, 0x8B, 0x54, 0x24, 0x28], set_indices as *const () as usize),
        (0x249_0110, &BATCH, build_batch::<GRAPHICS> as *const () as usize),
        (0x249_08F0, &ENTRY, compact::<GRAPHICS> as *const () as usize),
        (0x249_0A20, &ENTRY, unpack::<GRAPHICS> as *const () as usize),
        (0xFE_4E50, &BATCH, build_batch::<COMPUTE> as *const () as usize),
        (0xBD_96A0, &ENTRY, compact::<COMPUTE> as *const () as usize),
        (0xEA_6C60, &ENTRY, unpack::<COMPUTE> as *const () as usize),
        // mov eax, edx; mov rdx, [rsp+28h]
        (0x4EE_28B0, &[0x89, 0xD0, 0x48, 0x8B, 0x54, 0x24, 0x28], likeness as *const () as usize),
        // push rbp, rsi, rdi, rbx; sub rsp, 38h
        (0x4EE_2A00, &[0x55, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x38], sizes as *const () as usize),
    ];
    let what = if rt::mode() == Mode::Check { "compared" } else { "replaced" };
    for ((at, entry, hook), original) in hooks.into_iter().zip(&OURS) {
        // SAFETY: offsets of this exact image, whose bytes are compared
        // first; no title code runs yet.
        if let Err(e) = unsafe { larp_loader::detour(base + at, entry, &[], hook, original) } {
            tracing::error!("native ray tracing: title+{at:#x} not hooked: {e}; those after it stay the engine's");
            return;
        }
    }
    ALL_OURS.store(rt::mode() == Mode::On, Relaxed);
    tracing::info!("native ray tracing: the engine's builds, compactions and prebuilt structures are {what}");
}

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
    // SAFETY: an offset of this exact image, whose bytes are compared first;
    // no title code runs yet.
    match unsafe { larp_loader::detour(base + DESCRIBE, &ENTRY, &[], describe as *const () as usize, &ORIGINAL) } {
        Ok(()) => {
            tracing::info!("native: title+{DESCRIBE:#x} is given the card's addresses");
            if rt::mode() != Mode::Off {
                install_builds(base);
            }
        }
        Err(e) => tracing::error!("native: title+{DESCRIBE:#x} not hooked: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
