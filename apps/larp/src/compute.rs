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
const SEND_BARRIERS: usize = 0x4E3_4010;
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
/// 1: ours; 2: the engine's, compared.
static WAY: AtomicU8 = AtomicU8::new(0);

/// # Safety
/// `at` is readable for `T`.
unsafe fn get<T: Copy>(at: usize) -> T {
    unsafe { (at as *const T).read_unaligned() }
}
/// # Safety
/// `at` is writable for `T`.
unsafe fn put<T>(at: usize, value: T) {
    unsafe { (at as *mut T).write_unaligned(value) }
}

fn engine(rva: usize) -> usize {
    BASE.load(Relaxed) + rva
}

/// The open list of `context`, opened if it is not.
unsafe fn list_of(context: usize) -> usize {
    // SAFETY: the caller's context.
    unsafe {
        let list = get::<usize>(context + 0x1_27C8);
        if list != 0 {
            return list;
        }
        let open: extern "system" fn(usize) -> u64 = std::mem::transmute(engine(OPEN_LIST));
        open(context + 0x1_2780);
        get(context + 0x1_27C8)
    }
}

/// The list's method at byte `at` of its table.
macro_rules! method {
    ($list:expr, $at:expr, $($t:ty),*) => {{
        let f: extern "system" fn(usize $(, $t)*) -> u64 = std::mem::transmute(get::<usize>(get::<usize>($list) + $at));
        f
    }};
}

const TABLES: u64 = 0x1011;
const AGAIN: u64 = 1 << 17;
const SRVS: u64 = 1 << 36;
const UAVS: u64 = 1 << 37;
const CONSTANTS: u64 = 1 << 38;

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
    /// By index: the root slot and the table.
    tables: [Option<(u8, Table)>; 4],
    bits: u64,
}

/// What the flush of `context` has to state now. Only reads.
unsafe fn plan(context: usize) -> Plan {
    // SAFETY: the context and its program, alive for the flush.
    unsafe {
        let program = get::<usize>(context + 0x10);
        let pipeline = get::<usize>(program + 0x120);
        let signature = get::<usize>(program + 0x118);
        let changed = get::<usize>(context + 0x3_2148) != pipeline && get::<u64>(program + 0x50) >> 56 & 3 != 2;
        let mut plan = Plan { pipeline: changed.then_some(pipeline), bits: get(context + 0x1_2528), ..Plan::default() };
        if get::<usize>(context + 0x3_2150) != signature {
            plan.root_signature = Some(signature);
            // (The byte at +0x1252C.)
            plan.bits |= 0x70 << 32;
        }
        if get::<u32>(program + 0x108) != u32::MAX {
            for i in 0..4 {
                let slot = get::<u8>(program + 0x108 + i);
                if slot == 0xFF {
                    continue;
                }
                let given = get::<u64>(context + 0x3_2160 + 8 * i);
                let bound = get::<u64>(context + 0x4_79E0 + 8 * i);
                plan.tables[i] = table(plan.bits >> i, given, bound, plan.bits & AGAIN != 0).map(|t| (slot, t));
            }
        }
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
        for (i, t) in plan.tables.iter().enumerate() {
            let Some((slot, t)) = *t else { continue };
            let handle = match t {
                Table::At { handle, .. } => handle,
                Table::Filled => {
                    let layout = get::<usize>(program + 0xE8 + 8 * i);
                    let memory: extern "system" fn(usize, *mut [u64; 4], u32) -> u64 = std::mem::transmute(engine(TABLE_MEMORY));
                    let fill: extern "system" fn(usize, usize, u64) -> u64 = std::mem::transmute(engine(TABLE_FILL));
                    let mut at = [0u64; 4];
                    memory(context + 0x1_2780, &mut at, u32::from(get::<u16>(layout + 8)));
                    fill(context, layout, at[0]);
                    at[0].wrapping_add(get::<u64>(engine(TABLE_WINDOW)))
                }
            };
            put(context + 0x4_79E0 + 8 * i, handle);
            method!(list, 0x118, u32, u64)(list, u32::from(slot), handle);
        }
        for (bit, from, views, at) in [(SRVS, 0x110, 0xDAC0, 0x158), (UAVS, 0x112, 0xDB00, 0x168)] {
            if plan.bits & bit == 0 {
                continue;
            }
            let (first, count) = (get::<u8>(program + from), get::<u8>(program + from + 1));
            for k in 0..usize::from(count) {
                method!(list, at, u32, u64)(list, u32::from(first) + k as u32, get(context + views + 8 * k));
            }
        }
        let (slot, count) = (get::<u8>(program + 0x10E), get::<u8>(program + 0x10F));
        if plan.bits & CONSTANTS != 0 && count != 0 {
            let values = context + 0x4_75A0;
            method!(list, 0x138, u32, u32, usize, u32)(list, u32::from(slot), u32::from(count), values, 0);
        }
        put(context + 0x1_2528, 0u64);
    }
}

extern "system" fn flush(context: usize) -> u64 {
    // SAFETY: called as the engine calls its function.
    unsafe {
        if WAY.load(Relaxed) == 1 {
            flush_native(context);
            return 0;
        }
        let expected = calls(context, &plan(context));
        larp_hle::listcalls::begin();
        let original: extern "system" fn(usize) -> u64 = std::mem::transmute(ORIGINAL[0].load(Acquire));
        let result = original(context);
        compare(&expected, &larp_hle::listcalls::end());
        result
    }
}

use larp_hle::listcalls::Call;

/// A filled table's address, not known before.
const NEW: u64 = u64::MAX;

/// The calls that state `plan`.
unsafe fn calls(context: usize, plan: &Plan) -> Vec<Call> {
    let mut out = Vec::new();
    out.extend(plan.pipeline.map(|p| Call::Pipeline(p as u64)));
    out.extend(plan.tables.iter().flatten().map(|&(slot, t)| {
        Call::Table(u32::from(slot), if let Table::At { handle, .. } = t { handle } else { NEW })
    }));
    // SAFETY: as in `flush_native`.
    unsafe {
        let program = get::<usize>(context + 0x10);
        for (bit, from, views) in [(SRVS, 0x110, 0xDAC0), (UAVS, 0x112, 0xDB00)] {
            if plan.bits & bit != 0 {
                let (first, count) = (get::<u8>(program + from), get::<u8>(program + from + 1));
                out.extend((0..usize::from(count)).map(|k| Call::View(u32::from(first) + k as u32, get(context + views + 8 * k))));
            }
        }
        let (slot, count) = (get::<u8>(program + 0x10E), get::<u8>(program + 0x10F));
        if plan.bits & CONSTANTS != 0 && count != 0 {
            let values = (0..usize::from(count)).map(|k| get::<u32>(context + 0x4_75A0 + 4 * k)).collect();
            out.push(Call::Constants(u32::from(slot), values));
        }
    }
    out
}

static CHECKED: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

fn same(a: &Call, b: &Call) -> bool {
    a == b || matches!((a, b), (Call::Table(s, NEW), Call::Table(t, _)) if s == t)
}

fn compare(expected: &[Call], made: &[Call]) {
    let good = expected.len() == made.len() && expected.iter().zip(made).all(|(a, b)| same(a, b));
    let n = CHECKED[0].fetch_add(1, Relaxed) + 1;
    CHECKED[1].fetch_add(made.len() as u64, Relaxed);
    if !good && CHECKED[2].fetch_add(1, Relaxed) < 12 {
        tracing::warn!("native compute: a flush differs: planned {expected:x?}, made {made:x?}");
    }
    if n.is_power_of_two() || n.is_multiple_of(500_000) {
        tracing::info!(flushes = n, calls = CHECKED[1].load(Relaxed), differ = CHECKED[2].load(Relaxed), "native compute: compared");
    }
}

/// Before a dispatch of `context`: the bits collected, the engine's own hook,
/// the flush. The open list.
unsafe fn prepare(context: usize) -> usize {
    // SAFETY: the context of this thread, its fields and its hook.
    unsafe {
        let list = list_of(context);
        // The bits collected at +0x20 join, what the mask leaves of them.
        let mask = get::<[u64; 2]>(engine(DISPATCH_BITS));
        let more = get::<u64>(context + 0x20);
        let bits = get::<[u64; 2]>(context + 0x1_2520);
        let bits = [bits[0] | more & mask[0], bits[1] | more & mask[1]];
        put(context + 0x1_2520, bits);
        put(context + 0x20, 0u64);
        let hook = get::<usize>(context + 0x1_22C0);
        if bits[1] & 0x300_0000_0000 != 0 && hook != 0 {
            let busy = &*(get::<usize>(context + 0x1_2198) as *const AtomicU32);
            busy.fetch_add(0x400_0000, std::sync::atomic::Ordering::SeqCst);
            let f: extern "system" fn(usize, u64, u64) -> u64 = std::mem::transmute(hook);
            f(context, bits[1], get(context + 0x1_22C8));
            busy.fetch_sub(0x400_0000, std::sync::atomic::Ordering::SeqCst);
        }
        if get::<u64>(context + 0x1_2528) != 0 {
            flush_native(context);
        }
        const BOTH: u64 = 0x70_0000_F0FF;
        if bits[1] & BOTH != 0 {
            put(context + 0x1_2520, get::<u64>(context + 0x1_2520) | BOTH);
        }
        list
    }
}

extern "system" fn dispatch(context: usize, x: u32, y: u32, z: u32) -> u64 {
    // SAFETY: called as the engine calls its function.
    unsafe {
        let list = prepare(context);
        method!(list, 0x70, u32, u32, u32)(list, x, y, z)
    }
}

/// One dispatch with its groups at `offset` of `arguments`, no count.
unsafe fn execute(list: usize, arguments: usize, offset: u64) -> u64 {
    // SAFETY: the list's `ExecuteIndirect` with the engine's signature.
    unsafe { method!(list, 0x1E8, usize, u32, usize, u64, usize, u64)(list, get(engine(SIGNATURE)), 1, arguments, offset, 0, 0) }
}

/// `buffer`: +0x10 flags, +0x14 where it begins in its resource if one of
/// 0x2040 is set, +0x20 the resource.
extern "system" fn indirect(context: usize, buffer: usize, offset: u32) -> u64 {
    // SAFETY: as above, and the buffer object passed.
    unsafe {
        let list = prepare(context);
        let from = if get::<u16>(buffer + 0x10) & 0x2040 != 0 { get::<u32>(buffer + 0x14) } else { 0 };
        execute(list, get(buffer + 0x20), u64::from(from.wrapping_add(offset)))
    }
}

extern "system" fn indirect_at(context: usize, address: u64, offset: u32) -> u64 {
    // SAFETY: as above.
    unsafe {
        let list = prepare(context);
        let at = address.wrapping_add(u64::from(offset)).wrapping_sub(get(engine(FRAME_START)));
        execute(list, get(engine(FRAME_BUFFER)), at)
    }
}

/// Replaces all in the image at `base` if the run asked for it. Call before
/// the title runs.
pub fn install(hash: &str, base: usize) {
    let way = match std::env::var("LARP_NATIVE_COMPUTE").as_deref().map(str::trim) {
        Ok("1") => 1,
        Ok("check") => 2,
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
    for (i, (at, hook)) in hooks.into_iter().enumerate().take(if way == 1 { 4 } else { 1 }) {
        // SAFETY: offsets of this exact image, whose bytes are compared
        // first; no title code runs yet.
        match unsafe { larp_loader::detour(base + at, &ENTRY, &[], hook, &ORIGINAL[i]) } {
            Ok(()) => tracing::info!("native compute: title+{at:#x} is {}", if way == 1 { "replaced" } else { "compared" }),
            Err(e) => tracing::error!("native compute: title+{at:#x} not replaced: {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
