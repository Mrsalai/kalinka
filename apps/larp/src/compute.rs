//! The engine's compute producers, replaced (`LARP_NATIVE_COMPUTE=1`): the
//! binding flush `0248C2A0(context)` and the three functions that dispatch:
//! `00056A20(context, x, y, z)`, `0248CA90(context, buffer, offset)` with the
//! groups in a buffer object, and `0248CBE0(context, address, offset)` with
//! them in the frame's memory.
//!
//! The flush looks at the context's dirty bits and states what changed:
//! the pipeline, the view tables, the root views and the constants. Ours
//! reads the same fields, in the engine's order ([`plan`]), and records it
//! ([`flush_native`]). Tables with no memory yet are still filled by the
//! engine's own function.
//!
//! `LARP_NATIVE_COMPUTE=check` runs the engine's functions instead and
//! compares each call they make with the plan made just before.
//!
//! `LARP_NATIVE_COMPUTE=packet` gives each dispatch to the list as one thing
//! ([`Packet`]): what changed and what runs, with none of the console's list
//! methods, command signatures or argument resources in between.
//!
//! The context, in bytes: +0x10 the program; +0x12520 bits for graphics,
//! +0x12528 for compute; +0x12780 the list's holder, the list at its +0x48;
//! +0x32148 the pipeline and +0x32150 the root signature bound last;
//! +0x32160 the four tables given, +0x479E0 the four bound; +0xDAC0 and
//! +0xDB00 the root shader resource and unordered access views; +0x475A0 the
//! constants. The program: +0xE8 the four tables' layouts, +0x108 their root
//! slots (0xFF: none), +0x10E first slot and count of the constants, +0x110
//! of the shader resource views, +0x112 of the unordered access views;
//! +0x118 the root signature, +0x120 the pipeline.

use std::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering::Acquire, Ordering::Relaxed};

const FLUSH: usize = 0x248_C2A0;
const DISPATCH: usize = 0x5_6A20;
const INDIRECT: usize = 0x248_CA90;
const INDIRECT_AT: usize = 0x248_CBE0;
/// All begin with eight pushes; the first four (r15, r14, r13, r12).
const ENTRY: [u8; 8] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54];

/// The engine's functions and globals used.
const OPEN_LIST: usize = 0x18_8430;
pub(crate) const SEND_BARRIERS: usize = 0x4E3_4010;
const TABLE_MEMORY: usize = 0x248_4AA0;
const TABLE_FILL: usize = 0x4D9_EFC0;
const TABLE_WINDOW: usize = 0x75E_73B0;
const DISPATCH_BITS: usize = 0x615_C3A0;
/// The signature of one dispatch; the resource over the frame's memory, and
/// the address it begins at.
const SIGNATURE: usize = 0x75E_75F0;
const FRAME_BUFFER: usize = 0x75D_F108;
const FRAME_START: usize = 0x75D_F140;

static BASE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];
/// 1: ours; 2: the engine's, compared; 3: ours, as packets.
static WAY: AtomicU8 = AtomicU8::new(0);

/// # Safety
/// `at` is readable for `T`.
pub(crate) unsafe fn get<T: Copy>(at: usize) -> T {
    unsafe { (at as *const T).read_unaligned() }
}
/// # Safety
/// `at` is writable for `T`.
pub(crate) unsafe fn put<T>(at: usize, value: T) {
    unsafe { (at as *mut T).write_unaligned(value) }
}

/// The image lies at `base`.
pub(crate) fn based(base: usize) {
    BASE.store(base, Relaxed);
}

pub(crate) fn engine(rva: usize) -> usize {
    BASE.load(Relaxed) + rva
}

/// Opens a list for `holder`, at its +0x48.
pub(crate) unsafe fn open_list(holder: usize) {
    // SAFETY: the engine's function with the holder of a context's list.
    unsafe {
        let open: extern "system" fn(usize) -> u64 = std::mem::transmute(engine(OPEN_LIST));
        open(holder);
    }
}

/// The open list of `context`, opened if it is not.
pub(crate) unsafe fn list_of(context: usize) -> usize {
    // SAFETY: the caller's context.
    unsafe {
        let list = get::<usize>(context + 0x1_27C8);
        if list != 0 {
            return list;
        }
        open_list(context + 0x1_2780);
        get(context + 0x1_27C8)
    }
}

/// The method at byte `at` of a list's or queue's table, reached past it
/// where the object is the layer's (`larp_hle::native::method`).
macro_rules! method {
    ($list:expr, $at:expr, $($t:ty),*) => {{
        let f: extern "system" fn(usize $(, $t)*) -> u64 = std::mem::transmute(larp_hle::native::method($list, $at));
        f
    }};
}
pub(crate) use method;

const TABLES: u64 = 0x1011;
const SRVS: u64 = 1 << 36;
const UAVS: u64 = 1 << 37;
const CONSTANTS: u64 = 1 << 38;

/// Where one of the two kinds of binding keeps its state, and the list's
/// methods it states it with. (Offsets in the context, then the program.)
pub(crate) struct Side {
    pub name: &'static str,
    pub bound: usize,
    pub srvs: usize,
    pub uavs: usize,
    pub constants: usize,
    pub again: u64,
    pub layouts: usize,
    pub slots: usize,
    pub constant_slot: usize,
    pub srv_slots: usize,
    pub uav_slots: usize,
    /// Table, shader resource view, unordered access view, constants.
    pub methods: [usize; 4],
    /// A table whose layout has no entry is left unbound.
    pub skips_empty: bool,
}

const COMPUTE: Side = Side {
    name: "native compute",
    bound: 0x4_79E0,
    srvs: 0xDAC0,
    uavs: 0xDB00,
    constants: 0x4_75A0,
    again: 1 << 17,
    layouts: 0xE8,
    slots: 0x108,
    constant_slot: 0x10E,
    srv_slots: 0x110,
    uav_slots: 0x112,
    methods: [0x118, 0x158, 0x168, 0x138],
    skips_empty: false,
};
/// The tables given, for either kind.
const GIVEN: usize = 0x3_2160;

/// What a table's root slot gets.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Table {
    /// Memory of its own, filled with the layout from the context's slots.
    Filled,
    /// The table at this address; `kept`: it was bound before.
    At { handle: u64, kept: bool },
}

/// What a flush states, in the engine's order.
#[derive(Default, Debug)]
struct Plan {
    pipeline: Option<usize>,
    root_signature: Option<usize>,
    binds: Binds,
}

/// The tables by index, each with its root slot, and the bits that say
/// whether the views and constants are stated.
#[derive(Default, Debug)]
pub(crate) struct Binds {
    tables: [Option<(u8, Table)>; 4],
    bits: u64,
}

/// What `bits` of `context` say has to be bound for `program`. Only reads.
pub(crate) unsafe fn binds(side: &Side, context: usize, program: usize, bits: u64) -> Binds {
    let mut out = Binds { bits, ..Binds::default() };
    // SAFETY: the context and its program, alive for the flush.
    unsafe {
        if get::<u32>(program + side.slots) == u32::MAX {
            return out;
        }
        for i in 0..4 {
            let slot = get::<u8>(program + side.slots + i);
            if slot == 0xFF {
                continue;
            }
            let t = table(bits >> i, get(context + GIVEN + 8 * i), get(context + side.bound + 8 * i), bits & side.again != 0);
            let empty = || side.skips_empty && get::<u16>(get::<usize>(program + side.layouts + 8 * i) + 8) == 0;
            out.tables[i] = t.filter(|t| *t != Table::Filled || !empty()).map(|t| (slot, t));
        }
    }
    out
}

/// Memory for table `i` of `program`, filled by the engine from the context's
/// slots; its handle.
unsafe fn fill_table(side: &Side, context: usize, program: usize, i: usize) -> u64 {
    // SAFETY: the engine's own functions with their arguments.
    unsafe {
        let layout = get::<usize>(program + side.layouts + 8 * i);
        let memory: extern "system" fn(usize, *mut [u64; 4], u32) -> u64 = std::mem::transmute(engine(TABLE_MEMORY));
        let fill: extern "system" fn(usize, usize, u64) -> u64 = std::mem::transmute(engine(TABLE_FILL));
        let mut at = [0u64; 4];
        memory(context + 0x1_2780, &mut at, u32::from(get::<u16>(layout + 8)));
        fill(context, layout, at[0]);
        at[0].wrapping_add(get::<u64>(engine(TABLE_WINDOW)))
    }
}

/// States `binds` on `list`.
pub(crate) unsafe fn state(side: &Side, context: usize, program: usize, list: usize, binds: &Binds) {
    // SAFETY: as the engine's function: the context is this thread's, the
    // program's numbers stay inside its arrays, and the methods are the
    // list's own with their arguments.
    unsafe {
        for (i, t) in binds.tables.iter().enumerate() {
            let Some((slot, t)) = *t else { continue };
            let handle = match t {
                Table::At { handle, .. } => handle,
                Table::Filled => fill_table(side, context, program, i),
            };
            put(context + side.bound + 8 * i, handle);
            method!(list, side.methods[0], u32, u64)(list, u32::from(slot), handle);
        }
        for (bit, from, views, at) in
            [(SRVS, side.srv_slots, side.srvs, side.methods[1]), (UAVS, side.uav_slots, side.uavs, side.methods[2])]
        {
            if binds.bits & bit == 0 {
                continue;
            }
            let (first, count) = (get::<u8>(program + from), get::<u8>(program + from + 1));
            for k in 0..usize::from(count) {
                method!(list, at, u32, u64)(list, u32::from(first) + k as u32, get(context + views + 8 * k));
            }
        }
        let (slot, count) = (get::<u8>(program + side.constant_slot), get::<u8>(program + side.constant_slot + 1));
        if binds.bits & CONSTANTS != 0 && count != 0 {
            let values = context + side.constants;
            method!(list, side.methods[3], u32, u32, usize, u32)(list, u32::from(slot), u32::from(count), values, 0);
        }
    }
}

/// What the flush of `context` has to state now. Only reads.
unsafe fn plan(context: usize) -> Plan {
    // SAFETY: the context and its program, alive for the flush.
    unsafe {
        let program = get::<usize>(context + 0x10);
        let pipeline = get::<usize>(program + 0x120);
        let signature = get::<usize>(program + 0x118);
        let changed = get::<usize>(context + 0x3_2148) != pipeline && get::<u64>(program + 0x50) >> 56 & 3 != 2;
        let mut plan = Plan { pipeline: changed.then_some(pipeline), ..Plan::default() };
        let mut bits = get::<u64>(context + 0x1_2528);
        if get::<usize>(context + 0x3_2150) != signature {
            plan.root_signature = Some(signature);
            // (The byte at +0x1252C.)
            bits |= 0x70 << 32;
        }
        plan.binds = binds(&COMPUTE, context, program, bits);
        plan
    }
}

/// `bits`: the dirty bits from this table's on.
fn table(bits: u64, given: u64, bound: u64, again: bool) -> Option<Table> {
    if bits & TABLES == 0 && bound != 0 {
        return again.then_some(Table::At { handle: bound, kept: true });
    }
    Some(if given == 0 { Table::Filled } else { Table::At { handle: given, kept: false } })
}

use larp_hle::native::compute::{Packet, Run};

/// States `binds` in `packet`, as [`state`] does on a list.
pub(crate) unsafe fn state_packet(side: &Side, context: usize, program: usize, binds: &Binds, packet: &mut Packet) {
    // SAFETY: as in `state`.
    unsafe {
        for (i, t) in binds.tables.iter().enumerate() {
            let Some((slot, t)) = *t else { continue };
            let handle = match t {
                Table::At { handle, .. } => handle,
                Table::Filled => fill_table(side, context, program, i),
            };
            put(context + side.bound + 8 * i, handle);
            packet.table(u32::from(slot), handle);
        }
        for (bit, unordered, from, views) in [(SRVS, false, side.srv_slots, side.srvs), (UAVS, true, side.uav_slots, side.uavs)] {
            if binds.bits & bit == 0 {
                continue;
            }
            let (first, count) = (get::<u8>(program + from), get::<u8>(program + from + 1));
            for k in 0..usize::from(count) {
                packet.view(unordered, u32::from(first) + k as u32, get(context + views + 8 * k));
            }
        }
        let (slot, count) = (get::<u8>(program + side.constant_slot), get::<u8>(program + side.constant_slot + 1));
        if binds.bits & CONSTANTS != 0 && count != 0 {
            let values = std::slice::from_raw_parts((context + side.constants) as *const u32, usize::from(count));
            packet.constants(u32::from(slot), values);
        }
    }
}

/// What [`flush_native`] states, into a packet. `list` gets only the barriers
/// collected so far.
unsafe fn flush_packet(context: usize, list: usize, packet: &mut Packet) {
    // SAFETY: as in `flush_native` and `state`.
    unsafe {
        let program = get::<usize>(context + 0x10);
        let plan = plan(context);
        if let Some(pipeline) = plan.pipeline {
            put(context + 0x3_2148, pipeline);
            put(list + 0x544, get::<[u8; 32]>(pipeline + 0x10));
            packet.pipeline(pipeline);
            put(context + 0x1_23B0, 0u64);
            put(context + 0x1_2520, 0x3FF_FFFD_FFFFu64);
        }
        if let Some(signature) = plan.root_signature {
            put(context + 0x3_2150, signature);
        }
        let barriers: extern "system" fn(usize) -> u64 = std::mem::transmute(engine(SEND_BARRIERS));
        barriers(context + 0x1_2780);
        state_packet(&COMPUTE, context, program, &plan.binds, packet);
        put(context + 0x1_2528, 0u64);
    }
}

unsafe fn flush_native(context: usize) {
    // SAFETY: as the engine's function: the context is this thread's, the
    // program's numbers stay inside its arrays, and the methods are the
    // list's own with their arguments.
    unsafe {
        let list = list_of(context);
        let program = get::<usize>(context + 0x10);
        let plan = plan(context);
        if let Some(pipeline) = plan.pipeline {
            put(context + 0x3_2148, pipeline);
            // What the list keeps of its pipeline.
            put(list + 0x544, get::<[u8; 32]>(pipeline + 0x10));
            method!(list, 0xC8, usize)(list, pipeline);
            put(context + 0x1_23B0, 0u64);
            put(context + 0x1_2520, 0x3FF_FFFD_FFFFu64);
        }
        if let Some(signature) = plan.root_signature {
            method!(list, 0x108, usize)(list, signature);
            put(context + 0x3_2150, signature);
        }
        let barriers: extern "system" fn(usize) -> u64 = std::mem::transmute(engine(SEND_BARRIERS));
        barriers(context + 0x1_2780);
        state(&COMPUTE, context, program, list, &plan.binds);
        put(context + 0x1_2528, 0u64);
    }
}

extern "system" fn flush(context: usize) -> u64 {
    // SAFETY: called as the engine calls its function.
    unsafe {
        if WAY.load(Relaxed) != 2 {
            flush_native(context);
            return 0;
        }
        let plan = plan(context);
        let mut expected: Vec<_> = plan.pipeline.map(|p| Call::Pipeline(p as u64)).into_iter().collect();
        calls(&COMPUTE, context, get(context + 0x10), &plan.binds, &mut expected);
        larp_hle::listcalls::begin();
        let original: extern "system" fn(usize) -> u64 = std::mem::transmute(ORIGINAL[0].load(Acquire));
        let result = original(context);
        compare(&COMPUTE, &CHECKED, &expected, &larp_hle::listcalls::end());
        result
    }
}

use larp_hle::listcalls::Call;

/// A filled table's address, not known before.
const NEW: u64 = u64::MAX;

/// Adds the calls that state `binds`.
pub(crate) unsafe fn calls(side: &Side, context: usize, program: usize, binds: &Binds, out: &mut Vec<Call>) {
    out.extend(binds.tables.iter().flatten().map(|&(slot, t)| {
        Call::Table(u32::from(slot), if let Table::At { handle, .. } = t { handle } else { NEW })
    }));
    // SAFETY: as in `state`.
    unsafe {
        for (bit, from, views) in [(SRVS, side.srv_slots, side.srvs), (UAVS, side.uav_slots, side.uavs)] {
            if binds.bits & bit != 0 {
                let (first, count) = (get::<u8>(program + from), get::<u8>(program + from + 1));
                out.extend((0..usize::from(count)).map(|k| Call::View(u32::from(first) + k as u32, get(context + views + 8 * k))));
            }
        }
        let (slot, count) = (get::<u8>(program + side.constant_slot), get::<u8>(program + side.constant_slot + 1));
        if binds.bits & CONSTANTS != 0 && count != 0 {
            let values = (0..usize::from(count)).map(|k| get::<u32>(context + side.constants + 4 * k)).collect();
            out.push(Call::Constants(u32::from(slot), values));
        }
    }
}

pub(crate) type Counts = [AtomicU64; 3];
static CHECKED: Counts = [const { AtomicU64::new(0) }; 3];

fn same(a: &Call, b: &Call) -> bool {
    a == b || matches!((a, b), (Call::Table(s, NEW), Call::Table(t, _)) if s == t)
}

pub(crate) fn compare(side: &Side, counts: &Counts, expected: &[Call], made: &[Call]) {
    let made: &[Call] = &made.iter().filter(|c| !matches!(c, Call::Other(..))).cloned().collect::<Vec<_>>();
    let good = expected.len() == made.len() && expected.iter().zip(made).all(|(a, b)| same(a, b));
    let n = counts[0].fetch_add(1, Relaxed) + 1;
    counts[1].fetch_add(made.len() as u64, Relaxed);
    if !good && counts[2].fetch_add(1, Relaxed) < 12 {
        tracing::warn!("{}: a flush differs: planned {expected:x?}, made {made:x?}", side.name);
    }
    if n.is_power_of_two() || n.is_multiple_of(500_000) {
        tracing::info!(flushes = n, calls = counts[1].load(Relaxed), differ = counts[2].load(Relaxed), "{}: compared", side.name);
    }
}

/// The bits collected at +0x20 of `context` join those of draws (`kind` 0)
/// and compute (1), what the mask leaves of them; then the engine's own hook
/// if those of `kind` ask for it. The bits of `kind` before the hook.
pub(crate) unsafe fn collect(context: usize, kind: usize) -> u64 {
    // SAFETY: the context of this thread, its fields and its hook.
    unsafe {
        let mask = get::<[u64; 2]>(engine(DISPATCH_BITS));
        let more = get::<u64>(context + 0x20);
        let bits = get::<[u64; 2]>(context + 0x1_2520);
        let bits = [bits[0] | more & mask[0], bits[1] | more & mask[1]];
        put(context + 0x1_2520, bits);
        put(context + 0x20, 0u64);
        let hook = get::<usize>(context + 0x1_22C0);
        if bits[kind] & 0x300_0000_0000 != 0 && hook != 0 {
            let busy = &*(get::<usize>(context + 0x1_2198) as *const AtomicU32);
            busy.fetch_add(0x400_0000, std::sync::atomic::Ordering::SeqCst);
            let f: extern "system" fn(usize, u64, u64) -> u64 = std::mem::transmute(hook);
            f(context, bits[kind], get(context + 0x1_22C8));
            busy.fetch_sub(0x400_0000, std::sync::atomic::Ordering::SeqCst);
        }
        bits[kind]
    }
}

/// Before a dispatch of `context`: what [`collect`] does, then the flush.
/// The open list, and what is to be given to it with the run, if it takes
/// packets.
unsafe fn prepare(context: usize) -> (usize, Option<Packet>) {
    // SAFETY: the context of this thread and its fields.
    unsafe {
        let list = list_of(context);
        let mut packet = (WAY.load(Relaxed) == 3 && Packet::taken_by(list)).then(Packet::default);
        let bits = collect(context, 1);
        if get::<u64>(context + 0x1_2528) != 0 {
            match &mut packet {
                Some(packet) => flush_packet(context, list, packet),
                None => flush_native(context),
            }
        }
        const BOTH: u64 = 0x70_0000_F0FF;
        if bits & BOTH != 0 {
            put(context + 0x1_2520, get::<u64>(context + 0x1_2520) | BOTH);
        }
        (list, packet)
    }
}

extern "system" fn dispatch(context: usize, x: u32, y: u32, z: u32) -> u64 {
    // SAFETY: called as the engine calls its function.
    unsafe {
        let (list, packet) = prepare(context);
        if let Some(packet) = packet {
            packet.record(list, Run::Groups([x, y, z]));
            return 0;
        }
        method!(list, 0x70, u32, u32, u32)(list, x, y, z)
    }
}

/// One command of `signature` with its arguments at `offset` of `arguments`,
/// no count.
pub(crate) unsafe fn execute(list: usize, signature: usize, arguments: usize, offset: u64) -> u64 {
    // SAFETY: the list's `ExecuteIndirect` with one of the engine's signatures.
    unsafe { method!(list, 0x1E8, usize, u32, usize, u64, usize, u64)(list, get(engine(signature)), 1, arguments, offset, 0, 0) }
}

/// The dispatch by the record `place` names, a resource and an offset, asked
/// after the engine's own hook has run.
unsafe fn dispatch_record(context: usize, place: impl FnOnce() -> (usize, u64)) -> u64 {
    // SAFETY: the context of this thread; a resource of the engine's.
    unsafe {
        let (list, packet) = prepare(context);
        let (resource, offset) = place();
        if let Some(packet) = packet {
            packet.record(list, Run::Record { resource, offset });
            return 0;
        }
        execute(list, SIGNATURE, resource, offset)
    }
}

/// The resource of a buffer object and `offset` in it: +0x10 flags, +0x14
/// where it begins if one of 0x2040 is set, +0x20 the resource.
pub(crate) unsafe fn arguments_of(buffer: usize, offset: u32) -> (usize, u64) {
    // SAFETY: the buffer object passed by the engine.
    unsafe {
        let from = if get::<u16>(buffer + 0x10) & 0x2040 != 0 { get::<u32>(buffer + 0x14) } else { 0 };
        (get(buffer + 0x20), u64::from(from.wrapping_add(offset)))
    }
}

/// The resource over the frame's memory, and where `address` lies in it.
pub(crate) unsafe fn arguments_at(address: u64) -> (usize, u64) {
    // SAFETY: globals of this image.
    unsafe { (get(engine(FRAME_BUFFER)), address.wrapping_sub(get(engine(FRAME_START)))) }
}

extern "system" fn indirect(context: usize, buffer: usize, offset: u32) -> u64 {
    // SAFETY: called as the engine calls its function.
    unsafe { dispatch_record(context, || arguments_of(buffer, offset)) }
}

extern "system" fn indirect_at(context: usize, address: u64, offset: u32) -> u64 {
    // SAFETY: as above.
    unsafe { dispatch_record(context, || arguments_at(address.wrapping_add(u64::from(offset)))) }
}

/// Replaces all in the image at `base` if the run asked for it. Call before
/// the title runs.
pub fn install(hash: &str, base: usize) {
    let way = match std::env::var("LARP_NATIVE_COMPUTE").as_deref().map(str::trim) {
        Ok("1") => 1,
        Ok("check") => 2,
        Ok("packet") => 3,
        _ => return,
    };
    if !hash.eq_ignore_ascii_case(crate::flush::BUILD) || larp_hle::flushlog::on() {
        tracing::warn!("native compute: off, another build or with the flush log");
        return;
    }
    BASE.store(base, Relaxed);
    WAY.store(way, Relaxed);
    let hooks = [
        (FLUSH, flush as *const () as usize),
        (DISPATCH, dispatch as *const () as usize),
        (INDIRECT, indirect as *const () as usize),
        (INDIRECT_AT, indirect_at as *const () as usize),
    ];
    // (Compared, the engine's dispatches call the flush themselves.)
    for (i, (at, hook)) in hooks.into_iter().enumerate().take(if way == 2 { 1 } else { 4 }) {
        // SAFETY: offsets of this exact image, whose bytes are compared
        // first; no title code runs yet.
        match unsafe { larp_loader::detour(base + at, &ENTRY, &[], hook, &ORIGINAL[i]) } {
            Ok(()) => tracing::info!("native compute: title+{at:#x} is {}", ["replaced", "compared", "replaced, with packets"][usize::from(way) - 1]),
            Err(e) => tracing::error!("native compute: title+{at:#x} not replaced: {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::enginetest::{BASE, Dice, World, bindings, both, frame_memory, hook, image, same, some_bits, textures};

    /// A context with a program for compute, and something to state.
    unsafe fn scene(w: &mut World, dice: &mut Dice) -> usize {
        w.clear();
        // SAFETY: memory made here.
        unsafe {
            w.begin(dice);
            textures(w, dice, 2);
            frame_memory(w);
            let c = w.context();
            let (program, pipeline) = (w.make(0x140), w.make(0x40));
            put(c + 0x10, program);
            put(program + 0x118, 0x8888_0000usize);
            put(program + 0x120, pipeline);
            put(program + 0x50, u64::from(dice.roll(4)) << 56);
            put(c + 0x3_2148, if dice.roll(2) == 0 { pipeline } else { 0 });
            put(c + 0x3_2150, if dice.roll(2) == 0 { 0x8888_0000usize } else { 0 });
            bindings(w, dice, &COMPUTE, program);
            put(c + 0x1_2520, some_bits(dice, &[1, 7, 25]));
            let all = [0, 1, 2, 3, 4, 5, 12, 13, 17, 36, 37, 38, 40, 41];
            put(c + 0x1_2528, if dice.roll(6) == 0 { 0 } else { some_bits(dice, &all) });
            put(c + 0x20, if dice.roll(2) == 0 { 0 } else { some_bits(dice, &[0, 4, 25, 36, 38, 41]) });
            c
        }
    }

    #[test]
    #[ignore = "needs the title's program (LARP_TEST_IMAGE)"]
    fn compute_is_the_engines() {
        let Some(()) = image() else { return };
        let (mut w, mut dice) = (World::new(), Dice(8));
        let mut seen = [0usize; 5];
        for case in 0..40_000 {
            // SAFETY: the engine's functions and ours with objects made as they need them.
            unsafe {
                let c = scene(&mut w, &mut dice);
                // (A packet is only made for a list that is open.)
                if case % 5 != 1 && dice.roll(4) == 0 {
                    put(c + 0x1_27C8, 0usize);
                }
                let calls = match case % 5 {
                    0 => {
                        let f: extern "system" fn(usize) = std::mem::transmute(BASE + FLUSH);
                        same(&mut w, &case, || f(c), || flush_native(c))
                    }
                    1 => {
                        let f: extern "system" fn(usize) = std::mem::transmute(BASE + FLUSH);
                        let mut packet = Packet::default();
                        let list = list_of(c);
                        let (theirs, ours) = both(&mut w, &case, || f(c), || flush_packet(c, list, &mut packet));
                        let (before, stated): (Vec<_>, Vec<_>) =
                            theirs.iter().filter(|c| c.0 != 0x108).cloned().partition(|c| c.0 == 0x490);
                        assert_eq!(ours, before, "{case}: the list, before the packet");
                        let stated: Vec<_> = stated.into_iter().map(|(at, w)| match at {
                            0xC8 => Call::Other("set_pipeline", w),
                            0x118 => Call::Table(w[0] as u32, w[1]),
                            0x158 | 0x168 => Call::View(w[0] as u32, w[1]),
                            0x138 => Call::Constants(w[0] as u32, w[1..].iter().map(|&w| w as u32).collect()),
                            _ => unreachable!("{at:#x}"),
                        }).collect();
                        assert_eq!(packet.calls(), stated, "{case}: the packet");
                        theirs
                    }
                    which => {
                        hook(&mut w, &mut dice);
                        let buffer = w.make(0x40);
                        put(buffer + 0x10, [0x40u16, 0x2000, 1][dice.roll(3) as usize]);
                        put(buffer + 0x14, 0x300u32);
                        put(buffer + 0x20, 0x9900_0000usize);
                        put(engine(SIGNATURE), 0x5151usize);
                        put(engine(FRAME_START), 0x70_0000_0000u64);
                        let n = dice.roll(1000);
                        match which {
                            2 => {
                                let f: extern "system" fn(usize, u32, u32, u32) = std::mem::transmute(BASE + DISPATCH);
                                same(&mut w, &case, || f(c, n, 2, 3), || _ = dispatch(c, n, 2, 3))
                            }
                            3 => {
                                let f: extern "system" fn(usize, usize, u32) = std::mem::transmute(BASE + INDIRECT);
                                same(&mut w, &case, || f(c, buffer, n), || _ = indirect(c, buffer, n))
                            }
                            _ => {
                                let f: extern "system" fn(usize, u64, u32) = std::mem::transmute(BASE + INDIRECT_AT);
                                same(&mut w, &case, || f(c, 0x70_0000_4000, n), || _ = indirect_at(c, 0x70_0000_4000, n))
                            }
                        }
                    }
                };
                for (i, at) in [0x118, 0x138, 0x70, 0x1E8, 2].into_iter().enumerate() {
                    seen[i] += calls.iter().filter(|c| c.0 == at).count();
                }
            }
        }
        assert!(seen.iter().all(|&n| n > 1000), "{seen:?}");
        println!("compute: tables, constants, dispatches, by a record, hooks {seen:?}, all the same");
    }

    #[test]
    fn a_table_is_given_filled_kept_or_left() {
        let at = |handle, kept| Some(Table::At { handle, kept });
        assert_eq!(table(1, 5, 7, false), at(5, false), "marked: the one given");
        assert_eq!(table(1, 0, 7, false), Some(Table::Filled), "marked, none given");
        assert_eq!(table(0, 5, 0, false), at(5, false), "none bound yet");
        assert_eq!(table(0, 5, 7, true), at(7, true), "bound again after another pipeline");
        assert_eq!(table(0, 5, 7, false), None);
        for i in 0..4 {
            assert!(table((0x10 << i) >> i, 0, 7, false).is_some() && table((0x1000u64 << i) >> i, 0, 7, false).is_some());
        }
    }
}
