//! Functions of the engine's platform layer that do little but tell the
//! device one thing, replaced by ours (`LARP_NATIVE_SEAM=1`), so that no call
//! of theirs reaches the console's interface. Which ones are left is what
//! `LARP_CALL_MAP` counts.
//!
//! [`SITES`] is the one place that names them. Each of ours is a plain
//! function with the engine's signature that works out what there is to tell
//! ([`Told`]) and does it. It needs nothing of the code it replaces, so it can
//! be linked in its place as well as hooked; the original is called only by
//! `LARP_NATIVE_SEAM=check`, which runs it and compares what it told the
//! device with what ours would have.
//!
//! Left to call the console in the world, each with its reason. They make
//! something that then stays, and a census of 5,941 frames had all three in
//! fewer than 12 of them:
//!
//! | Function | What it makes, and when | Reason |
//! |---|---|---|
//! | `02479760` | A pipeline, when a draw needs a state that no draw had before (`00B5A5D0`, from the draw state). 81,503 at loading, 4 in the world | A pipeline can only be made by asking the device, once. The layer makes it from the same description and keeps it |
//! | `00CC2960` | The view of a colour target, when a target is made or takes another size. 583 at loading, 8 in the world | Made with the target, not with a frame that draws to it |
//! | `05121980` | Nothing on the card: the layout of a tiled texture, asked of `xg` when the CPU locks one (`05121690`). 15 at loading, 4 in the world | Not D3D12. It ends with textures the CPU reads being linear |
//!
//! `00075480` (ray tracing) is no exception: it is replaced where that is.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Acquire, Ordering::Relaxed, Ordering::SeqCst};

use larp_hle::native::told::{self, Told};

use crate::compute::{engine, get, list_of, method, put};

/// A function of the engine's and ours for it.
struct Site {
    name: &'static str,
    at: usize,
    /// Its first instructions, for the hook alone.
    entry: &'static [u8],
    ours: *const (),
    /// The engine's, compared with ours; none where a second run would do its
    /// work twice, which the engine tests alone compare.
    compared: *const (),
}

// SAFETY: names, offsets and the addresses of functions, never written.
unsafe impl Sync for Site {}

static SITES: [Site; 21] = [
    Site {
        name: "unordered views of frame memory",
        at: 0xA7_1DE0,
        // push r15, r14, rsi, rdi, rbp, rbx; sub rsp, 98h
        entry: &[0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xEC, 0x98, 0, 0, 0],
        ours: unordered as *const (),
        compared: unordered_compared as *const (),
    },
    Site {
        name: "constants put in a global table",
        at: 0x4E3_1BB0,
        // push r14, rsi, rdi, rbx; sub rsp, A8h
        entry: &[0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x81, 0xEC, 0xA8, 0, 0, 0],
        ours: global_constants as *const (),
        compared: global_constants_compared as *const (),
    },
    Site {
        name: "shader views at an address",
        at: 0x4EC_C800,
        // push rsi; sub rsp, 20h; mov rsi, r8
        entry: &[0x56, 0x48, 0x83, 0xEC, 0x20, 0x4C, 0x89, 0xC6],
        ours: shader as *const (),
        compared: shader_compared as *const (),
    },
    Site {
        name: "records published",
        at: 0x4EC_C830,
        // sub rsp, 28h; mov r9, rcx; test edx, edx
        entry: &[0x48, 0x83, 0xEC, 0x28, 0x49, 0x89, 0xC9, 0x85, 0xD2],
        ours: publish as *const (),
        compared: publish_compared as *const (),
    },
    Site {
        name: "shader views put in a global table",
        at: 0x4FD_2B50,
        // sub rsp, 28h; test r8, r8
        entry: &[0x48, 0x83, 0xEC, 0x28, 0x4D, 0x85, 0xC0],
        ours: put_shader as *const (),
        compared: put_shader_compared as *const (),
    },
    Site {
        name: "constants' views put in a global table",
        at: 0x4FD_2BF0,
        // sub rsp, 28h; lea rax, [r8 + 38h]
        entry: &[0x48, 0x83, 0xEC, 0x28, 0x49, 0x8D, 0x40, 0x38],
        ours: put_constants as *const (),
        compared: put_constants_compared as *const (),
    },
    Site {
        name: "unordered views put in a global table",
        at: 0x4FD_2C60,
        // As the first.
        entry: &[0x48, 0x83, 0xEC, 0x28, 0x4D, 0x85, 0xC0],
        ours: put_unordered as *const (),
        compared: put_unordered_compared as *const (),
    },
    Site {
        name: "global tables filled",
        at: FILL,
        // push r15, r14, r12, rsi, rdi
        entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57],
        ours: fill as *const (),
        compared: fill_compared as *const (),
    },
    Site {
        name: "texels read",
        at: 0x51D_E620,
        // push rsi; sub rsp, 40h; mov r9, [rcx]
        entry: &[0x56, 0x48, 0x83, 0xEC, 0x40, 0x4C, 0x8B, 0x09],
        ours: texel as *const (),
        compared: texel_compared as *const (),
    },
    Site {
        name: "lists opened",
        at: 0x18_8430,
        // push r14, rsi, rdi, rbx; sub rsp, 28h
        entry: &[0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x28],
        ours: open as *const (),
        compared: std::ptr::null(),
    },
    Site {
        name: "allocators taken back",
        at: 0x4E9_B530,
        // push r15, r14, rsi, rdi, rbx; sub rsp, 20h
        entry: &[0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20],
        ours: take_back as *const (),
        compared: std::ptr::null(),
    },
    Site {
        name: "a fence's value",
        at: 0x4DA_D090,
        // push rsi; sub rsp, 20h; mov rax, [rcx]
        entry: &[0x56, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0x01],
        ours: reached as *const (),
        compared: std::ptr::null(),
    },
    Site {
        name: "caches written back",
        at: 0x156_0960,
        // push rsi; sub rsp, 30h; mov rsi, rcx
        entry: &[0x56, 0x48, 0x83, 0xEC, 0x30, 0x48, 0x89, 0xCE],
        ours: write_back as *const (),
        compared: std::ptr::null(),
    },
    Site {
        name: "frames' statistics",
        at: 0x248_26A0,
        // push rsi, rdi, rbx; sub rsp, 180h
        entry: &[0x56, 0x57, 0x53, 0x48, 0x81, 0xEC, 0x80, 0x01, 0, 0],
        ours: statistics as *const (),
        compared: std::ptr::null(),
    },
    Site {
        name: "textures' sizes",
        at: 0x34_3E80,
        // push r15, r14, r13, r12, rsi, rdi
        entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57],
        ours: size_of_texture::<false> as *const (),
        compared: std::ptr::null(),
    },
    Site {
        name: "textures' sizes, newer descriptions",
        at: 0xAB_FAE0,
        // push r15, r14, r13, r12, rsi, rdi
        entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57],
        ours: size_of_texture::<true> as *const (),
        compared: std::ptr::null(),
    },
    Site {
        name: "frames' times begun",
        at: 0x248_4180,
        // push rsi, rdi, rbx; sub rsp, 30h
        entry: &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x30],
        ours: times as *const (),
        compared: std::ptr::null(),
    },
    Site {
        name: "queries read",
        at: 0xBA_3770,
        // push rsi, rdi, rbx; sub rsp, 60h
        entry: &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x60],
        ours: read_queries as *const (),
        compared: std::ptr::null(),
    },
    Site {
        name: "a texture's smallest level",
        at: 0x555_EB70,
        // push rsi; sub rsp, 30h; mov eax, edx
        entry: &[0x56, 0x48, 0x83, 0xEC, 0x30, 0x89, 0xD0],
        ours: smallest_level as *const (),
        compared: std::ptr::null(),
    },
    Site {
        name: "textures created",
        at: CREATION,
        // push r15, r14, r12, rsi, rdi, rbp, rbx
        entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53],
        ours: crate::creation::create as *const (),
        compared: std::ptr::null(),
    },
    Site {
        name: "objects released",
        at: 0x10_8660,
        // The whole function: none for none, else a jump to the method.
        entry: &[0x48, 0x85, 0xC9, 0x74, 0x07, 0x48, 0x8B, 0x01, 0x48, 0xFF, 0x60, 0x10, 0xC3],
        ours: release as *const (),
        compared: std::ptr::null(),
    },
];
const FILL: usize = 0x4FD_29E0;
/// `crate::textures` stands there itself if it is on, and falls back to ours.
const CREATION: usize = 0x193_DE10;
static ORIGINAL: [AtomicUsize; SITES.len()] = [const { AtomicUsize::new(0) }; SITES.len()];
/// Calls compared and calls that differ.
static COUNTS: [[AtomicU64; 2]; SITES.len()] = [const { [const { AtomicU64::new(0) }; 2] }; SITES.len()];

/// Ours for the engine's function `SITES[$i]`, and that one compared with it.
/// `$plan` says what to tell the device, and leaves the context as the
/// engine's function does (again, behind that one).
macro_rules! ours {
    ($i:expr, $ours:ident, $compared:ident, ($($a:ident: $t:ty),*), $plan:expr) => {
        pub(crate) extern "system" fn $ours($($a: $t),*) {
            // SAFETY: called as the engine calls its function.
            unsafe { $plan }.into_iter().flatten().for_each(Told::run);
        }
        extern "system" fn $compared($($a: $t),*) {
            // SAFETY: as above; the function as it was has the same arguments.
            unsafe {
                let original: extern "system" fn($($t),*) = std::mem::transmute(ORIGINAL[$i].load(Acquire));
                let theirs = told::listen(|| original($($a),*));
                compare($i, &theirs, $plan);
            }
        }
    };
}

/// At most two things told.
type Plan = [Option<Told>; 2];

fn compare(i: usize, theirs: &[Told], ours: Plan) {
    compare_all(i, theirs, &ours.into_iter().flatten().collect::<Vec<_>>());
}

fn compare_all(i: usize, theirs: &[Told], ours: &[Told]) {
    /// Each thing told, with the record it copies.
    fn whole(all: &[Told]) -> String {
        let one = |t: &Told| match t {
            Told::Copied { from, .. } => format!("\n    {t:x?} of {:x?}", told::record(*from)),
            Told::Placed { slot, .. } => format!("\n    {t:x?}, there now {:x?}", told::record(*slot)),
        };
        all.iter().map(one).collect()
    }
    counted(i, Told::same(theirs, ours), || format!("ours:{}\n  the engine's:{}", whole(ours), whole(theirs)));
}

/// The return addresses in the title's image above this call, nearest first.
fn callers() -> String {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn RtlCaptureStackBackTrace(skip: u32, most: u32, frames: *mut usize, hash: *mut u32) -> u16;
    }
    /// Less than the image's size; what lies above is ours.
    const IMAGE: usize = 0xC00_0000;
    let mut frames = [0usize; 24];
    // SAFETY: room for as many frames.
    let n = unsafe { RtlCaptureStackBackTrace(1, frames.len() as u32, frames.as_mut_ptr(), std::ptr::null_mut()) };
    let title = frames[..usize::from(n)].iter().map(|f| f.wrapping_sub(engine(0))).filter(|&f| f < IMAGE);
    title.take(5).map(|f| format!("title+{f:x} ")).collect()
}

fn counted(i: usize, same: bool, what: impl FnOnce() -> String) {
    let n = COUNTS[i][0].fetch_add(1, Relaxed) + 1;
    if !same && COUNTS[i][1].fetch_add(1, Relaxed) < 3 {
        tracing::warn!("native seam: {} otherwise, called from {}: {}", SITES[i].name, callers(), what());
    }
    if n.is_power_of_two() || n.is_multiple_of(1 << 20) {
        tracing::info!("native seam: {} compared {n}, differ {}", SITES[i].name, COUNTS[i][1].load(Relaxed));
    }
}

/// The console's description of a buffer of `bytes`.
pub(crate) fn buffer(bytes: u64, flags: u32) -> [u32; 14] {
    [1, 0, 0, 0, bytes as u32, (bytes >> 32) as u32, 1, 0x1_0001, 0, 1, 0, 1, flags, 0]
}

/// From a context's holder to what it keeps of unordered views: an object of
/// its own for every slot, the slots' pointers, and what changed.
const VIEWS: usize = 0x2_E020;
const VIEW_SLOTS: usize = 0xEDC0;
const CHANGED: usize = 0x1_2760;

unsafe fn unordered_plan(holder: usize, slot: u32, address: u64, bytes: u64, stride: u64, format: u8) -> Plan {
    const RAW: u8 = 0x27;
    // SAFETY: the holder of this thread's context, with the objects and slots
    // it has for every number.
    unsafe {
        let each = if stride != 0 { stride as u32 } else { crate::frameviews::bits(format) >> 3 };
        let elements = if each == 0 { 1 } else { (bytes / u64::from(each)) as u32 };
        let number = (slot & 0xFFFF) as usize >> 2;
        let object = holder + VIEWS + 32 * number;
        put(holder + 8 * number - VIEW_SLOTS, object);
        put(holder - CHANGED, get::<u64>(holder - CHANGED) | 0x10 << (slot & 3));
        let mut view = [0u32; 16];
        (view[0], view[1]) = (u32::from(format), 1);
        (view[4], view[5], view[8]) = (elements, stride as u32, u32::from(format == RAW && stride == 0));
        (view[10], view[11]) = (address as u32, (address >> 32) as u32);
        // (A buffer that unordered views may show.)
        [Some(Told::Placed { unordered: true, resource: buffer(bytes, 0x2_0004), view, slot: get(object + 0x18) }), None]
    }
}
ours!(0, unordered, unordered_compared, (holder: usize, slot: u32, address: u64, bytes: u64, stride: u64, format: u8),
    unordered_plan(holder, slot, address, bytes, stride, format));

/// The bytes of a record in a heap, and from a view's record to the one of
/// the sampler heap the card reads.
const RECORD: usize = 0x75E_7000;
const TO_SAMPLERS: usize = 0x75E_7010;
/// A slot for each thread to make a view in. (An array that is MOVED.)
const SCRATCH: usize = 0x75E_75A0; // MOVED
fn scratch() -> usize {
    crate::subrender::home(engine(0), SCRATCH)
}

/// `block`: the thread's, of the title's own storage.
unsafe fn global_constants_plan(block: usize, table: usize, entry: usize, address: u64) -> Plan {
    /// The bytes of the constants every shader has.
    const BYTES: u32 = 0x7FC;
    // SAFETY: a table object and an entry of its layout, as the engine has them.
    unsafe {
        let thread = usize::from(get::<u8>(block + 0x1294)) + (get::<u32>(block + 0x12D8) >> 2 & 1) as usize;
        let scratch: u64 = get(scratch() + 8 * thread);
        let address = crate::frameviews::on_card(address);
        let mut view = [0u32; 16];
        (view[1], view[2], view[6], view[7]) = (1, 0x1688, 1, BYTES);
        (view[10], view[11]) = (address as u32, (address >> 32) as u32);
        let place = u32::from(get::<u16>(entry + 2) & 0x3FF).wrapping_mul(get(engine(RECORD)));
        [
            Some(Told::Placed { unordered: false, resource: buffer(u64::from(BYTES), 0), view, slot: scratch }),
            Some(Told::Copied { to: get::<u64>(table + 0x10).wrapping_add(u64::from(place)), from: scratch, kind: 0 }),
        ]
    }
}
ours!(1, global_constants, global_constants_compared, (table: usize, entry: usize, address: u64),
    global_constants_plan(crate::hooks::title_tls_block(), table, entry, address));

// (Behind it the engine writes the record out of the CPU's cache, by the next
// function; the layer has no card that reads the console's records.)
ours!(2, shader, shader_compared, (resource: *const [u32; 14], view: *const [u32; 16], slot: u64),
    [Some(Told::Placed { unordered: false, resource: *resource, view: *view, slot }), None] as Plan);

unsafe fn publish_plan(slot: u64, sampler: u32) -> Plan {
    // SAFETY: a global of this image.
    let to = || slot.wrapping_add(unsafe { get(engine(TO_SAMPLERS)) });
    [(sampler != 0).then(|| Told::Copied { to: to(), from: slot, kind: 1 }), None]
}
ours!(3, publish, publish_compared, (slot: u64, sampler: u32), publish_plan(slot, sampler));

/// What an entry of a table shows where its slot has no view, by kind:
/// shader views and unordered ones by what the shader declares, constants.
const NOTHING: [usize; 3] = [0x75E_7540, 0x75E_7570, 0x75E_7598];
/// Where a view object of each kind keeps its record's place.
const SLOT_AT: [usize; 3] = [0x18, 0x18, 0x38];

/// The record for `entry` of a layout (its number, what the shader declares
/// and, above, its place in the table), which shows the view object `view`.
unsafe fn source(kind: usize, entry: u32, view: usize) -> u64 {
    // SAFETY: a view object of the engine's or none, and its globals.
    unsafe {
        if view != 0 {
            return get(view + SLOT_AT[kind]);
        }
        let declared = match kind {
            2 => 0,
            _ if entry & 0x8000 != 0 => 4,
            _ => entry as usize >> 12 & 3,
        };
        get(engine(NOTHING[kind]) + 8 * declared)
    }
}

unsafe fn pair(kind: usize, table: u64, entry: u32, view: usize) -> [u64; 2] {
    // SAFETY: as `source`.
    unsafe { [table.wrapping_add(u64::from((entry >> 16 & 0x3FF).wrapping_mul(get(engine(RECORD))))), source(kind, entry, view)] }
}
fn put_over([to, from]: [u64; 2]) -> Plan {
    [Some(Told::Copied { to, from, kind: 0 }), None]
}
ours!(4, put_shader, put_shader_compared, (object: usize, entry: usize, view: usize),
    put_over(pair(0, get(object + 0x10), get(entry), view)));
ours!(5, put_constants, put_constants_compared, (table: u64, entry: u32, view: usize), put_over(pair(2, table, entry, view)));
ours!(6, put_unordered, put_unordered_compared, (object: usize, entry: usize, view: usize),
    put_over(pair(1, get(object + 0x10), get(entry), view)));

/// Where a context keeps its slots' view objects, by kind.
const SLOTS: [usize; 3] = [0x40, 0x39C0, 0x5540];
/// The bytes given to a slot and not sent yet, and what sends them and
/// returns the view of them: `send(context, number, from, bytes)`.
const GIVEN: [Option<(usize, usize)>; 3] = [Some((0x6200, 0x4D9_F1F0)), None, Some((0x70C0, 0x4D9_F500))];

/// What the table of `object` shows by the slots of `context`, in order.
unsafe fn fill_pairs(context: usize, object: usize, pairs: &mut Vec<[u64; 2]>) {
    // SAFETY: the context of this thread and a table object of the engine's:
    // +8 its layout (with two bits of its own), +10h its table.
    unsafe {
        let (layout, table) = (get::<usize>(object + 8) & !3, get::<u64>(object + 0x10));
        let count = |at: usize| usize::from(get::<u8>(layout + at));
        let mut entries = layout + 0x18;
        for (kind, n) in [count(0xA) + count(0xB), count(0xC) + count(0xD), count(0xF)].into_iter().enumerate() {
            for _ in 0..n {
                let entry: u32 = get(entries);
                entries += 4;
                let number = (entry & 0x7FF) as usize;
                let slot = context + SLOTS[kind] + 8 * number;
                let mut view: usize = get(slot);
                if let Some((given, send)) = GIVEN[kind] {
                    let given = context + given + 2 * number;
                    let bytes: u16 = get(given);
                    if bytes != 0 {
                        put(given, 0u16);
                        let send: extern "system" fn(usize, usize, usize, usize) -> usize = std::mem::transmute(engine(send));
                        view = send(context, number, view, usize::from(bytes));
                        put(slot, view);
                    }
                }
                pairs.push(pair(kind, table, entry, view));
            }
        }
    }
}

/// Fills the table of a global block from the context's slots: the engine's
/// tells the device each entry, some 4,100 a frame, ours the table at once.
extern "system" fn fill(context: usize, object: usize) {
    thread_local! {
        static PAIRS: std::cell::RefCell<Vec<[u64; 2]>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    // SAFETY: called as the engine calls its function.
    unsafe {
        PAIRS.with_borrow_mut(|pairs| {
            pairs.clear();
            fill_pairs(context, object, pairs);
            told::copy_table(pairs);
        });
        larp_hle::slotwords::global_filled(Some(context as u64), object as u64);
    }
}

extern "system" fn fill_compared(context: usize, object: usize) {
    // SAFETY: as above.
    unsafe {
        let original: extern "system" fn(usize, usize) = std::mem::transmute(ORIGINAL[7].load(Acquire));
        // (The views of what it sends on the way are told too, and
        // `crate::frameviews`'s to compare.)
        let mut theirs = told::listen(|| original(context, object));
        theirs.retain(|t| matches!(t, Told::Copied { .. }));
        let mut ours = Vec::new();
        fill_pairs(context, object, &mut ours);
        compare_all(7, &theirs, &ours.into_iter().flat_map(put_over).flatten().collect::<Vec<_>>());
        larp_hle::slotwords::global_filled(Some(context as u64), object as u64);
    }
}

/// Of a texture the CPU reads, its texture computer, the level and the slice.
const READ: [usize; 3] = [8, 0x14, 0x1C];
/// The function that asks the computer, and by the engine's own test is not
/// called but done on the spot.
const ASKS: usize = 0x55A_CDD0;

/// The number at texel `at` (y above x) of `texture`, whose memory is at
/// `data`: the title reads a map of heights so, some 2,100 times a frame.
extern "system" fn texel(texture: usize, data: usize, at: u64) -> f32 {
    let (x, y) = (at as u32, (at >> 32) as u32);
    // SAFETY: called as the engine calls its function, with its texture.
    unsafe {
        let place: usize = get(get::<usize>(texture) + 0x10);
        let offset = if place == engine(ASKS) {
            larp_hle::modules::xg::texel(get(texture + READ[0]), get(texture + READ[1]), x, y, get(texture + READ[2]))
        } else {
            let place: extern "system" fn(usize, u32, u32, u32, u32) -> u64 = std::mem::transmute(place);
            place(texture, x, y, 0, 0)
        };
        get(data + offset as usize)
    }
}

extern "system" fn texel_compared(texture: usize, data: usize, at: u64) -> f32 {
    // SAFETY: as above.
    let original: extern "system" fn(usize, usize, u64) -> f32 = unsafe { std::mem::transmute(ORIGINAL[8].load(Acquire)) };
    let (theirs, ours) = (original(texture, data, at), texel(texture, data, at));
    counted(8, theirs.to_bits() == ours.to_bits(), || format!("ours {ours}, the engine's {theirs}, at {at:x}"));
    theirs
}

/// Calls the engine's function at an offset.
macro_rules! call {
    ($at:expr, $($t:ty),* => $r:ty) => {{
        let f: extern "system" fn($($t),*) -> $r = std::mem::transmute(engine($at));
        f
    }};
}

/// Lists' allocators not in use: where they stand, 30h each, and the first
/// (its number, above it a count of the changes). An allocator: the object,
/// +8 its uses, +0Ch the frame it is free from, +10h its lock, +28h which
/// such chain it belongs to, +2Ch the next.
const ALLOCATORS: usize = 0x75D_F220;
const ALLOCATOR: usize = 0x30;
const COUNT: u64 = 1 << 32;

unsafe fn chain(which: usize) -> &'static AtomicU64 {
    // SAFETY: the engine's word, which it changes as a whole too.
    unsafe { &*((engine(ALLOCATORS) + 16 * which + 8) as *const AtomicU64) }
}

/// Opens a list for `holder` (+48h the list, +50h its place, +8 the allocator
/// for the frame's lists, +10h the block of frame memory that keeps it), as
/// `00188430`, which tells the allocator a function to call for memory: the
/// layer's has no memory of its own to ask for.
extern "system" fn open(holder: usize) -> u64 {
    const FRAME_MEMORY: usize = 0x4D9_F400;
    const BLOCKS: usize = 0x75D_F1C0;
    const FIRST: usize = 0x75D_F1B8;
    const BLOCK_BYTES: usize = 0x75D_F1CC;
    const LISTS: usize = 0x75E_7360;
    const ONE_OF: usize = 0x247_4BE0;
    const ONE_MORE: usize = 0x247_4C50;
    const RECORD: usize = 0x4F2_02C0;
    const BEGIN: usize = 0x5_75F0;
    let context = holder - 0x1_2780;
    // SAFETY: called as the engine calls its function, with the holder of
    // this thread's context; the engine's functions and globals.
    unsafe {
        let mut allocator: usize = get(holder + 8);
        if allocator == 0 {
            let note = call!(FRAME_MEMORY, usize, u32, u32 => usize)(context, 0x18, 8);
            let index = (note as u64).wrapping_sub(get(engine(FIRST))) / u64::from(get::<u32>(engine(BLOCK_BYTES)));
            let block = get::<usize>(engine(BLOCKS)) + index as u32 as usize * 0x58;
            put(holder + 0x10, block);
            put(note, get::<usize>(block + 0x48));
            put(block + 0x48, note);
            let chain = chain(0);
            let mut first = chain.load(Acquire);
            loop {
                allocator = get::<usize>(engine(ALLOCATORS)) + first as u32 as usize * ALLOCATOR;
                let next = (u64::from(get::<u32>(allocator + 0x2C)) | first & !(COUNT - 1)).wrapping_add(COUNT);
                match chain.compare_exchange(first, next, SeqCst, Acquire) {
                    Ok(_) => break,
                    Err(now) => first = now,
                }
            }
            put(note + 8, allocator);
            put(note + 0x10, get::<u32>(allocator + 8));
            put(holder + 8, allocator);
        }
        let mut from: usize = get(engine(LISTS));
        let mut place = call!(ONE_OF, usize, usize => usize)(from, allocator);
        if place == 0 {
            from = holder + 0x20;
            place = call!(ONE_MORE, usize, usize, usize => usize)(from, context, allocator);
        }
        let list: usize = get(place);
        put(holder + 0x50, place);
        put(holder + 0x48, list);
        let record = call!(RECORD, usize => usize)(holder);
        put(record, 0u8);
        put(record + 8, list);
        put(record + 0x18, from);
        put(record + 0x10, place);
        put(record + 0x28, 0u8);
        call!(BEGIN, usize => u64)(context)
    }
}

/// Puts an allocator back once the frames are done that it was used in, if
/// nobody did for `frame` yet, as `04E9B530`. (The engine resets it first;
/// the layer's holds nothing.)
extern "system" fn take_back(allocator: usize, frame: u32) {
    /// The card is lost: nobody goes on.
    const LOST: usize = 0x75E_7620;
    const SLEEP: usize = 0x92_ECA0;
    const LOCK: usize = 0x4E9_B640;
    const UNLOCK: usize = 0x4E9_B630;
    // SAFETY: called as the engine calls its function.
    unsafe {
        while get::<u8>(engine(LOST)) & 1 != 0 {
            call!(SLEEP, u32 => u64)(1);
        }
        let due = || frame.wrapping_sub(get(allocator + 0xC)) as i32 > 0;
        if !due() {
            return;
        }
        call!(LOCK, usize => u64)(allocator + 0x10);
        if due() {
            put(allocator + 0xC, frame);
            put(allocator + 8, get::<u32>(allocator + 8).wrapping_add(1));
            let which = get::<i32>(allocator + 0x28) as usize;
            let number = (allocator - get::<usize>(engine(ALLOCATORS) + 16 * which)) / ALLOCATOR;
            let chain = chain(which);
            let mut first = chain.load(Acquire);
            loop {
                put(allocator + 0x2C, first as u32);
                match chain.compare_exchange(first, (first & !(COUNT - 1)).wrapping_add(number as u64), SeqCst, Acquire) {
                    Ok(_) => break,
                    Err(now) => first = now,
                }
            }
        }
        call!(UNLOCK, usize => u64)(allocator + 0x10);
    }
}

/// How far the card has signalled `fence`.
extern "system" fn reached(fence: usize) -> u64 {
    const CARD_LOST: usize = 0x247_4870;
    // SAFETY: the engine's fence.
    unsafe {
        let value = method!(fence, 0x40,)(fence);
        if value == u64::MAX {
            call!(CARD_LOST, => u64)();
        }
        value
    }
}

/// A list's caches of all memory written back and emptied.
extern "system" fn write_back(context: usize) {
    const WHAT: u32 = 0xC280;
    const HOW: u32 = 0x2_0000;
    const ALL: u64 = 0xFFFF_FFFF_FF00;
    // SAFETY: called as the engine calls its function, with this thread's context.
    unsafe {
        let list = list_of(context);
        method!(list, 0x418, u32, u32, u64, u64)(list, WHAT, HOW, 0, ALL);
    }
}

/// The token and number of a frame sent; what became of the one four before
/// it is noted: when its work began (0x1000) and when it was shown (0x10000).
extern "system" fn statistics(token: u64, number: u64) {
    const DEVICE: usize = 0x875_9D00;
    const TOKENS: usize = 0x75D_F270;
    const NUMBERS: usize = 0x689_19E0;
    const NEXT: usize = 0x75D_F290;
    const NOTE: usize = 0xA1_C290;
    const ASKED: u32 = 0x1_1100;
    const MOST: usize = 6;
    const WORDS: usize = 7;
    // SAFETY: called as the engine calls its function, on the thread that
    // sends; its rings of four and the device's method, with room for six
    // records of 38h bytes.
    unsafe {
        let at: u32 = get(engine(NEXT));
        let (tokens, numbers) = (engine(TOKENS) + 8 * at as usize, engine(NUMBERS) + 8 * at as usize);
        let (earlier, its): (u64, u64) = (get(tokens), get(numbers));
        put(numbers, number);
        put(tokens, token);
        put(engine(NEXT), at + 1 & 3);
        if earlier == 0 {
            return;
        }
        let mut n = MOST as u32;
        let mut records = [[0u64; WORDS]; MOST];
        let device: usize = get(engine(DEVICE));
        let hr = method!(device, 0x288, u64, u32, *mut u32, *mut [u64; WORDS])(device, earlier, ASKED, &mut n, records.as_mut_ptr());
        if hr as i32 != 0 {
            return;
        }
        for r in records.iter().take(n as usize) {
            let what = match r[0] as u32 {
                0x1_0000 => 10,
                0x1000 => 9,
                _ => continue,
            };
            if r[1] as u8 == 0 {
                call!(NOTE, u64, u8, u64 => u64)(its, what, r[3]);
            }
        }
    }
}

/// Asks how fast the card's clock runs and sets up the times a new frame
/// notes, then tells [`statistics`] of the frame sent last.
extern "system" fn times() {
    // SAFETY: called as the engine calls its function, on its render thread.
    unsafe { times_in(crate::hooks::title_tls_block()) };
}

/// `block`: the thread's, of the title's own storage.
unsafe fn times_in(block: usize) {
    const QUEUE: usize = 0x875_9FF8;
    const FRAME: usize = 0xA94_37AC;
    const CHECK: usize = 0x4E9_B660;
    /// What a second is divided by, and the length of a tick by it.
    const SECOND: usize = 0x615_9C28;
    const TICK: usize = 0xA94_3A08;
    const FORGET: usize = 0x248_4470;
    /// Two blocks of sixteen times, by turns, and the one in use.
    const TIMES: usize = 0x75E_7640;
    const IN_USE: usize = 0x75E_6EF0;
    const CLEAR: usize = 0x55A_CD00;
    const CLEARED: usize = 0x75E_7088;
    const SEND: usize = 0x4E8_A350;
    const WRITE: usize = 0x4ED_4660;
    const SCREEN: usize = 0x1F7_7F70;
    const NOTE: usize = 0xA1_C290;
    const SENT: usize = 0x6CE_E308;
    const ALWAYS: usize = 0x75E_0E93;
    /// The frames sent, 90h each, with their token at +8.
    const FRAMES: usize = 0x75D_E4B0;
    const GO_ON: usize = 0x248_44D0;
    const STATISTICS: usize = 0x248_26A0;
    // SAFETY: the caller's thread; the engine's functions and globals.
    unsafe {
        let (queue, frame): (usize, u32) = (get(engine(QUEUE)), get(engine(FRAME)));
        let mut each = 0u64;
        let hr = method!(queue, 0x90, *mut u64)(queue, &mut each) as i32;
        call!(CHECK, i32 => u64)(hr);
        if hr >= 0 && each != 0 {
            put(engine(TICK), get::<f32>(engine(SECOND)) / each as f32);
        }
        call!(FORGET, => u64)();
        let noted = engine(TIMES) + ((frame & 1) << 7) as usize;
        put(noted, [u64::MAX; 16]);
        put(engine(IN_USE), noted);
        call!(CLEAR, usize, usize => u64)(get(engine(CLEARED)), noted);
        let context: usize = get(block + 0x12A8);
        call!(SEND, usize, u64 => u64)(context, get(context + 0x1_2198));
        // (The value is written with nothing said of who waits for it.)
        let place = context + 0x3_2144;
        let before: u32 = get(place);
        put(place, 0u32);
        call!(WRITE, usize, u32 => u64)(context, frame);
        put(place, before);
        call!(SCREEN, => u64)();
        call!(NOTE, u64, u8, u64 => u64)(get(engine(SENT)), 7, 0);
        let sent: u64 = get(engine(SENT));
        let token = if sent == u64::MAX { 0 } else { get(engine(FRAMES) + 0x90 * (sent & 15) as usize + 8) };
        if token != 0 || get::<u8>(engine(ALWAYS)) != 0 {
            call!(STATISTICS, u64, u64 => u64)(token, get(engine(SENT)));
        }
        call!(GO_ON, u64 => u64)(token);
    }
}

/// Takes the answers of `queries` (as `crate::listsync` has them) out of the
/// buffer the card wrote, `most` at the most.
extern "system" fn read_queries(queries: usize, most: u32) {
    const CHECK: usize = 0x4E9_B660;
    /// `take(pool, queries, most, how)`: each query's answer by how to read
    /// one, which names the mapped memory and three functions.
    const TAKE: usize = 0x548_8500;
    const HOW: [usize; 3] = [0x248_4530, 0x11_67B0, 0x4380];
    // SAFETY: called as the engine calls its function; the buffer is a
    // readback one, mapped for the copy.
    unsafe {
        if get::<u8>(queries + 0x3A) == 2 {
            return;
        }
        let bytes = u32::from(get::<u16>(queries + 0xC) & 0xFFF).wrapping_mul(get(queries + 8));
        let buffer: usize = get(queries + 0x60);
        let mut data = 0usize;
        let hr = method!(buffer, 0x40, u32, *const [u64; 2], *mut usize)(buffer, 0, &[0, bytes.into()], &mut data) as i32;
        call!(CHECK, i32 => u64)(hr);
        if hr < 0 {
            return;
        }
        let pool: usize = get(queries + 0x40);
        if pool == 0 {
            std::ptr::copy_nonoverlapping(data as *const u8, get::<usize>(queries + 0x50) as *mut u8, bytes as usize);
        } else {
            let how = [std::ptr::from_ref(&data) as usize, engine(HOW[0]), engine(HOW[1]), engine(HOW[2])];
            call!(TAKE, usize, usize, u32, *const [usize; 4] => u64)(pool, queries, most, &how);
        }
        method!(buffer, 0x48, u32, usize)(buffer, 0, 0);
    }
}

/// `texture`'s own view begins at a level; one that has no memory shows
/// nothing instead, by what its shaders declare.
extern "system" fn smallest_level(texture: usize, a: u32, b: u32) -> u64 {
    const VIEW: usize = 0x4EC_C510;
    // SAFETY: called as the engine calls its function.
    unsafe {
        let view: usize = get(texture + 0x28);
        if get::<u32>(texture + 8) != 0 {
            return call!(VIEW, usize, u32, u32 => u64)(view, b, a);
        }
        let nothing = get(engine(NOTHING[0]) + 8 * usize::from(get::<u8>(texture + 0x3E)));
        put_over([get(view + 0x18), nothing]).into_iter().flatten().for_each(Told::run);
        0
    }
}

/// Whether a format's elements are blocks of four by four texels.
fn in_blocks(format: u8) -> bool {
    matches!(format, 0x46..=0x54 | 0x5E..=0x63 | 0x79..=0x7C)
}

/// The texels of a texture as 4 KB pieces hold it: `width` and `height`
/// already in whole blocks, `layers` the slices or the depth; counted as the
/// engine does, in 32 bits from the pieces on.
fn texels(dimension: u32, format: u8, bits: u32, width: u64, height: u32, layers: u16) -> u64 {
    let up = |n: u32, to: u32| n.wrapping_add(to - 1) & to.wrapping_neg();
    let layers = u32::from(layers);
    let (piece, deep) = match dimension {
        3 => (
            match bits {
                4 => [128, 64],
                8 => [64, 64],
                16 => [64, 32],
                32 => [32, 32],
                64 => [32, 16],
                128 => [16, 16],
                _ => [0x400, 0x400],
            },
            layers,
        ),
        4 => {
            let [w, h, d] = match (format, bits) {
                (0x46..=0x48 | 0x4F..=0x51, _) => [32, 32, 8],
                (0x49..=0x54 | 0x5E..=0x63, _) => [32, 32, 4],
                (_, 8) => [16, 16, 16],
                (_, 16) => [16, 16, 8],
                (_, 32) => [16, 8, 8],
                (_, 64) => [8, 8, 8],
                (_, 128) => [8, 8, 4],
                _ => [0x200, 0x200, 0x100],
            };
            ([w, h], up(layers, d))
        }
        _ => unreachable!("asked for textures of two and three dimensions"),
    };
    u64::from(up(width as u32, piece[0]).wrapping_mul(up(height, piece[1])).wrapping_mul(deep))
}

/// What a texture needs: its size and alignment, by the description at
/// `texture` (D3D12's, and the `NEWER` one for the device's newer method). One
/// that fits is asked for in pieces of 4 KB first.
extern "system" fn size_of_texture<const NEWER: bool>(out: usize, texture: usize) {
    const DEVICES: [usize; 2] = [0x875_9D00, 0x75D_F030];
    const MOST: u64 = 0x8_0007;
    const SMALL: u64 = 0x1000;
    /// Four texels of a pixel: a swizzle the engine gives volumes with none.
    const VOLUME: u32 = 0x105;
    // SAFETY: called as the engine calls its functions, with a description and
    // room for the two numbers.
    unsafe {
        let device: usize = get(engine(DEVICES[usize::from(NEWER)]));
        let ask = || {
            let mut info = [0u64; 2];
            let mut each = [0u64; 3];
            if NEWER {
                let f = method!(device, 0x360, usize, u32, u32, usize, *mut [u64; 3]);
                f(info.as_mut_ptr() as usize, device, 1, 1, texture, &mut each);
            } else {
                let f = method!(device, 0xC8, usize, u32, u32, usize);
                f(info.as_mut_ptr() as usize, device, 1, 1, texture);
            }
            put(out, info);
            info[1]
        };
        let format: u8 = get(texture + 0x20);
        let (width, height, layers): (u64, u32, u16) = (get(texture + 0x10), get(texture + 0x18), get(texture + 0x1C));
        let (mut whole, mut rows) = (width, height);
        if in_blocks(format) {
            (whole, rows) = (width.wrapping_add(3) & !3, height.wrapping_add(3) & !3);
            put(texture + 0x10, whole);
            put(texture + 0x18, rows);
        }
        let dimension: u32 = get(texture);
        let bits = crate::frameviews::bits(format);
        let texels = match dimension {
            3 | 4 => texels(dimension, format, bits, whole, rows, layers),
            _ => width.wrapping_mul(u64::from(height)).wrapping_mul(u64::from(layers)),
        };
        if dimension == 4 && get::<u32>(texture + 0x2C) == 0 {
            put(texture + 0x2C, VOLUME);
        }
        // (A target's takes no such pieces.)
        if get::<u8>(texture + 0x30) & 3 == 0 && texels.wrapping_mul(u64::from(bits)) <= MOST {
            put(texture + 8, SMALL);
            if ask() == SMALL {
                return;
            }
            put(texture + 8, 0u64);
        }
        ask();
    }
}

/// Ends a reference to an object of the console's, if it is one.
extern "system" fn release(object: usize) {
    // SAFETY: the engine's own reference.
    unsafe { larp_hle::native::let_go(object) };
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Way {
    Off,
    Ours,
    Compared,
}

/// What the run asked for.
pub fn way() -> Way {
    static WAY: std::sync::OnceLock<Way> = std::sync::OnceLock::new();
    *WAY.get_or_init(|| match std::env::var("LARP_NATIVE_SEAM").as_deref().map(str::trim) {
        Ok("1") => Way::Ours,
        Ok("check") => Way::Compared,
        _ => Way::Off,
    })
}

const RET: u8 = 0xC3;

/// Code of `len` bytes that goes on at `to`.
#[cfg(test)]
fn jump(len: usize, to: usize) -> Vec<u8> {
    let mut code = vec![0x48, 0xB8]; // mov rax, to; jmp rax
    code.extend((to as u64).to_le_bytes());
    code.extend([0xFF, 0xE0]);
    code.resize(len, 0xCC);
    code
}

/// Replaces them in the image at `base` if the run asked for it. Call before
/// the title runs.
pub fn install(hash: &str, base: usize) {
    let check = match way() {
        Way::Off => return,
        way => way == Way::Compared,
    };
    if !hash.eq_ignore_ascii_case(crate::flush::BUILD) {
        tracing::warn!("native seam: the engine's functions stay, another build");
        return;
    }
    crate::compute::based(base);
    let hooks = SITES.iter().zip(&ORIGINAL).filter(|(s, _)| s.at != CREATION || !crate::textures::creates());
    let hooks = hooks.map(|(s, original)| ((s.at, s.entry, if check { s.compared } else { s.ours } as usize), original));
    let (whole, hooked): (Vec<_>, Vec<_>) = hooks.filter(|h| h.0.2 != 0).partition(|h| h.0.1.ends_with(&[RET]));
    crate::draws::replace(base, hooked.into_iter());
    // (Too short for its start to be kept elsewhere; nothing asks for it.)
    for ((at, entry, ours), _) in whole {
        // SAFETY: a whole function of this exact image, compared first; no
        // title code runs yet.
        match unsafe { larp_loader::replace(base + at, entry, ours) } {
            Ok(()) => tracing::info!("native seam: title+{at:#x} is replaced"),
            Err(e) => tracing::error!("native seam: title+{at:#x} not replaced: {e}"),
        }
    }
    tracing::info!("native seam: {} functions, {}", SITES.len(), if check { "compared" } else { "ours" });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::enginetest::{BASE, Dice, World, image, same};

    extern "system" fn placed<const UNORDERED: bool>(_: usize, resource: *const [u32; 14], view: *const [u32; 16], slot: u64) {
        // SAFETY: the engine's two descriptions.
        let (resource, view) = unsafe { (*resource, *view) };
        say_told(Told::Placed { unordered: UNORDERED, resource, view, slot });
    }
    extern "system" fn copied(_: usize, n: u32, to: u64, from: u64, kind: u32) {
        assert_eq!(n, 1);
        say_told(Told::Copied { to, from, kind });
    }
    thread_local! {
        static TOLD: std::cell::RefCell<Vec<Told>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    fn say_told(told: Told) {
        // (The engine's code runs with a thread's storage made here.)
        let before = storage(REAL.load(Relaxed));
        std::hint::black_box(|| TOLD.with_borrow_mut(|t| t.push(told)))();
        storage(before);
    }
    pub(crate) static REAL: AtomicUsize = AtomicUsize::new(0);
    /// Gives the thread the storage array at `to`; the one it had.
    #[inline(never)]
    pub(crate) fn storage(to: usize) -> usize {
        let was: usize;
        // SAFETY: the pointer to the calling thread's storage array, which is
        // the thread's own or a copy with the first block ours.
        unsafe { std::arch::asm!("mov {0}, gs:[0x58]", "mov gs:[0x58], {1}", out(reg) was, in(reg) to, options(nostack)) };
        was
    }

    #[test]
    #[ignore = "needs the title's program (LARP_TEST_IMAGE)"]
    fn what_the_device_is_told_is_the_engines() {
        let Some(()) = image() else { return };
        let (mut w, mut dice) = (World::new(), Dice(9));
        let mut seen = [0u32; 5];
        for case in 0..40_000 {
            w.clear();
            // SAFETY: the engine's functions and ours with objects made as they need them.
            unsafe {
                w.begin(&mut dice);
                let holder = w.context() + 0x1_2780;
                let (device, methods) = (w.make(0x40), w.make(0x400));
                put(device, methods);
                put(device + 0x18, 1u8);
                put(methods + 0x230, placed::<false> as *const () as usize);
                put(methods + 0x238, placed::<true> as *const () as usize);
                put(methods + 0xC0, copied as *const () as usize);
                put(engine(0x875_9D00), device);
                put(engine(RECORD), 32u32);
                put(engine(TO_SAMPLERS), 0x100_0000u64);
                let address = 0x10_0000 + 16 * u64::from(dice.roll(0x1_0000));
                let which = case % 4;
                let (theirs, ours): (Box<dyn Fn()>, Box<dyn Fn() -> Plan>) = match which {
                    0 => {
                        // (Numbers whose objects lie in the memory made here.)
                        let number = dice.roll(0x80);
                        let slot = number << 2 | dice.roll(4) | dice.roll(2) << 16;
                        put(holder + VIEWS + 32 * number as usize + 0x18, 0x5000_0000u64 + u64::from(number));
                        put(holder - CHANGED, u64::from(dice.roll(1 << 20)));
                        let bytes = 1 + u64::from(dice.roll(0x1_0000));
                        let stride = if dice.roll(2) == 0 { 0 } else { u64::from(1 + dice.roll(64)) };
                        let format = [0x27, 0, 1, 0x1C, 0x2A, 0x3D, 0x90][dice.roll(7) as usize];
                        seen[usize::from(stride != 0)] += 1;
                        let f: extern "system" fn(usize, u32, u64, u64, u64, u8) = std::mem::transmute(BASE + SITES[0].at);
                        (Box::new(move || f(holder, slot, address, bytes, stride, format)), Box::new(move || unordered_plan(holder, slot, address, bytes, stride, format)))
                    }
                    1 => {
                        let (table, entry, block) = (w.make(0x20), w.make(8), w.make(0x1400));
                        // (Made for this thread already, as the guard asks.)
                        let array = w.make(0x400);
                        let guard = w.make(0x10);
                        put(guard + 8, 1u8);
                        put(array, block);
                        let index: u32 = 0x20;
                        put(engine(0x6E0_8B2C), index);
                        put(array + 8 * index as usize, guard);
                        put(block + 0x1294, dice.roll(6) as u8);
                        put(block + 0x12D8, dice.roll(16));
                        (0..8).for_each(|i| put(scratch() + 8 * i, 0x6000_0000u64 + 32 * i as u64));
                        put(table + 0x10, 0x6100_0000u64);
                        put(entry, dice.roll(u32::MAX));
                        put(engine(0x9E1_DAC0), if dice.roll(2) == 0 { [0x10_0000u64, 0x8_0000, 0x60_0000_0000] } else { [0; 3] });
                        seen[2] += 1;
                        let f: extern "system" fn(usize, usize, u64) = std::mem::transmute(BASE + SITES[1].at);
                        (
                            Box::new(move || {
                                REAL.store(storage(array), Relaxed);
                                f(table, entry, address);
                                storage(REAL.load(Relaxed));
                            }),
                            Box::new(move || global_constants_plan(block, table, entry, address)),
                        )
                    }
                    2 => {
                        let (resource, view) = (w.make(56), w.make(64));
                        (0..14).for_each(|i| put(resource + 4 * i, dice.roll(u32::MAX)));
                        (0..16).for_each(|i| put(view + 4 * i, dice.roll(u32::MAX)));
                        // A record in memory, as the engine writes it out of the cache.
                        let slot = w.make(64) as u64;
                        seen[3] += 1;
                        let f: extern "system" fn(usize, usize, u64) = std::mem::transmute(BASE + SITES[2].at);
                        (
                            Box::new(move || f(resource, view, slot)),
                            Box::new(move || [Some(Told::Placed { unordered: false, resource: get(resource), view: get(view), slot }), None]),
                        )
                    }
                    _ => {
                        let (slot, sampler) = (w.make(64) as u64, dice.roll(3));
                        seen[4] += 1;
                        let f: extern "system" fn(u64, u32) = std::mem::transmute(BASE + SITES[3].at);
                        (Box::new(move || f(slot, sampler)), Box::new(move || publish_plan(slot, sampler)))
                    }
                };
                if which != 1 {
                    REAL.store(real(), Relaxed);
                }
                let mut told = [Vec::new(), Vec::new()];
                let [a, b] = &mut told;
                same(&mut w, &(case, which), || { theirs(); *a = TOLD.take() }, || *b = ours().into_iter().flatten().collect());
                assert!(Told::same(&told[0], &told[1]), "{case} {which}: theirs {:x?}\nours {:x?}", told[0], told[1]);
                assert_eq!(told[0].len(), match which { 1 => 2, 3 => told[1].len(), _ => 1 });
            }
        }
        println!("seam: unordered views by format and by stride, global constants, shader views, records {seen:?}, all the same");
    }
    fn real() -> usize {
        let at: usize;
        // SAFETY: reads the pointer alone.
        unsafe { std::arch::asm!("mov {}, gs:[0x58]", out(reg) at, options(nostack, readonly, preserves_flags)) };
        at
    }

    #[test]
    #[ignore = "needs the title's program (LARP_TEST_IMAGE)"]
    fn global_tables_are_the_engines() {
        let Some(()) = image() else { return };
        let (mut w, mut dice) = (World::new(), Dice(11));
        let mut seen = [0usize; 5];
        for case in 0..10_000 {
            w.clear();
            // SAFETY: the engine's functions and ours with objects made as they need them.
            unsafe {
                w.begin(&mut dice);
                let context = w.context();
                let (device, methods) = (w.make(0x40), w.make(0x400));
                put(device, methods);
                put(device + 0x18, 1u8);
                put(methods + 0x230, placed::<false> as *const () as usize);
                put(methods + 0x88, constants as *const () as usize);
                put(methods + 0xC0, copied as *const () as usize);
                put(engine(0x875_9D00), device);
                put(engine(RECORD), 32u32);
                crate::enginetest::frame_memory(&mut w);
                put(engine(0x75D_F138), get::<u64>(engine(0x75D_F1B8)));
                put(engine(0x9E1_DAC0), [0u64; 3]);
                for (kind, n) in [(0, 5), (1, 5), (2, 1)] {
                    (0..n).for_each(|i| put(engine(NOTHING[kind]) + 8 * i, 0x6200_0000 + 0x1000 * kind as u64 + 32 * i as u64));
                }
                let (object, layout, from) = (w.make(0x20), w.make(0x18 + 4 * 256), w.make(0x400));
                put(object + 8, layout | dice.roll(4) as usize);
                put(object + 0x10, 0x6100_0000u64);
                let runs = [dice.roll(20), dice.roll(6), dice.roll(5), dice.roll(5), dice.roll(6)];
                for (at, n) in [0xA, 0xB, 0xC, 0xD, 0xF].into_iter().zip(runs) {
                    put(layout + at, n as u8);
                }
                let numbers = [runs[0] + runs[1], runs[2] + runs[3], runs[4]];
                let mut at = layout + 0x18;
                for (kind, n) in numbers.into_iter().enumerate() {
                    for _ in 0..n {
                        let number = dice.roll([0x730, 0x370, 0x198][kind]);
                        put(at, number | dice.roll(0x20) << 11 | dice.roll(0x400) << 16);
                        at += 4;
                        let slot = context + SLOTS[kind] + 8 * number as usize;
                        // (Some numbers' own view objects do not lie in the memory made here.)
                        let sent = GIVEN[kind].filter(|_| number < 0x80 && dice.roll(2) == 0);
                        if let Some((given, _)) = sent {
                            put(slot, from);
                            put(context + given + 2 * number as usize, 1 + dice.roll(0x100) as u16);
                            seen[3] += 1;
                        } else if dice.roll(4) != 0 && get::<u16>(context + GIVEN[kind].map_or(0x7F00, |g| g.0) + 2 * number as usize) == 0 {
                            let view = w.make(0x40);
                            put(view + SLOT_AT[kind], 0x6000_0000u64 + u64::from(dice.roll(1 << 16)) * 32);
                            put(slot, view);
                        }
                        seen[kind] += 1;
                    }
                }
                let mut told = [Vec::new(), Vec::new()];
                let [a, b] = &mut told;
                REAL.store(real(), Relaxed);
                let f: extern "system" fn(usize, usize) = std::mem::transmute(BASE + FILL);
                same(&mut w, &case, || { f(context, object); *a = TOLD.take() }, || {
                    let mut pairs = Vec::new();
                    fill_pairs(context, object, &mut pairs);
                    *b = TOLD.take();
                    b.extend(pairs.into_iter().flat_map(put_over).flatten());
                });
                // (Ours says the copies behind all that is sent.)
                a.sort_by_key(|t| matches!(t, Told::Copied { .. }));
                assert!(Told::same(a, b), "{case}: theirs {a:x?}\nours {b:x?}");
                assert_eq!(a.iter().filter(|t| matches!(t, Told::Copied { .. })).count(), numbers.iter().sum::<u32>() as usize);
                // Each alone.
                for (site, kind) in [(4, 0), (6, 1), (5, 2)] {
                    let (entry, view) = (w.make(4), if dice.roll(2) == 0 { 0 } else { from });
                    let word = dice.roll(u32::MAX);
                    put(entry, word);
                    put(from + SLOT_AT[kind], 0x6000_0000u64 + u64::from(dice.roll(64)));
                    if site == 5 {
                        let f: extern "system" fn(u64, u32, usize) = std::mem::transmute(BASE + SITES[site].at);
                        f(0x6100_0000, word, view);
                    } else {
                        let f: extern "system" fn(usize, usize, usize) = std::mem::transmute(BASE + SITES[site].at);
                        f(object, entry, view);
                    }
                    let ours: Vec<_> = put_over(pair(kind, 0x6100_0000, word, view)).into_iter().flatten().collect();
                    assert_eq!(TOLD.take(), ours);
                    seen[4] += 1;
                }
            }
        }
        println!("global tables: shader views, unordered, constants, sent on the way, put alone {seen:?}, all the same");
    }
    extern "system" fn constants(_: usize, view: *const [u64; 2], slot: u64) {
        // SAFETY: address and size.
        let [address, size] = unsafe { *view };
        crate::enginetest::say(0, vec![address, size as u32 as u64, slot]);
    }

    #[test]
    #[ignore = "needs the title's program (LARP_TEST_IMAGE)"]
    fn texels_are_asked_for_as_the_engines() {
        let Some(()) = image() else { return };
        extern "system" fn offset(this: usize, plane: u32, mip: u32, x: u64, y: u32, z: u32, sample: u32, bit: usize) -> u64 {
            crate::enginetest::say(1, vec![this as u64, plane.into(), mip.into(), x, y.into(), z.into(), sample.into(), bit as u64]);
            4 * u64::from(y)
        }
        extern "system" fn other(this: usize, x: u32, y: u32, a: u32, b: u32) -> u64 {
            crate::enginetest::say(2, vec![this as u64, x.into(), y.into(), a.into(), b.into()]);
            4 * u64::from(y)
        }
        let (mut w, mut dice) = (World::new(), Dice(12));
        for case in 0..2_000 {
            w.clear();
            // SAFETY: the engine's function with objects made as it needs them.
            unsafe {
                let (texture, class, computer, methods, data) = (w.make(0x20), w.make(0x20), w.make(8), w.make(0x68), w.make(0x100));
                let own = case % 4 == 0;
                put(texture, class);
                put(class + 0x10, if own { other as *const () as usize } else { engine(ASKS) });
                put(texture + 8, computer);
                put(texture + 0x14, dice.roll(8));
                put(texture + 0x1C, dice.roll(8));
                put(computer, methods);
                put(methods + 0x30, offset as *const () as usize);
                (0..64).for_each(|i| put(data + 4 * i, i as f32 + 0.5));
                let (x, y) = (dice.roll(u32::MAX), dice.roll(64));
                let at = u64::from(y) << 32 | u64::from(x);
                let f: extern "system" fn(usize, usize, u64) -> f32 = std::mem::transmute(BASE + SITES[8].at);
                let theirs = f(texture, data, at);
                let calls = crate::enginetest::said();
                if own {
                    assert_eq!(theirs, texel(texture, data, at));
                    assert_eq!(calls, crate::enginetest::said());
                } else {
                    // (Ours asks the layer, with the same numbers and nothing else.)
                    let [mip, z] = [READ[1], READ[2]].map(|o| u64::from(get::<u32>(texture + o)));
                    assert_eq!(calls, [(1, vec![get(texture + READ[0]), 0, mip, x.into(), y.into(), z, 0, 0])]);
                    assert_eq!(theirs, y as f32 + 0.5);
                }
            }
        }
        println!("texels: 2,000 read, all asked for the same");
    }

    /// Puts a function of ours in place of one of the image's; what was there.
    pub(crate) unsafe fn instead(at: usize, f: *const ()) -> (usize, [u8; 12]) {
        // SAFETY: code of the image laid out here, which may be written.
        unsafe {
            let old = get::<[u8; 12]>(engine(at));
            put(engine(at), <[u8; 12]>::try_from(jump(12, f as usize)).unwrap());
            (at, old)
        }
    }

    #[test]
    #[ignore = "needs the title's program (LARP_TEST_IMAGE)"]
    fn lists_are_opened_and_allocators_taken_back_as_the_engines() {
        use crate::enginetest::say;
        let Some(()) = image() else { return };
        thread_local! {
            static GOT: std::cell::Cell<[usize; 3]> = const { std::cell::Cell::new([0; 3]) };
        }
        extern "system" fn one_of(lists: usize, allocator: usize) -> usize {
            say(1, vec![lists as u64, allocator as u64]);
            GOT.get()[0]
        }
        extern "system" fn one_more(from: usize, context: usize, allocator: usize) -> usize {
            say(2, vec![from as u64, context as u64, allocator as u64]);
            GOT.get()[1]
        }
        extern "system" fn record(holder: usize) -> usize {
            say(4, vec![holder as u64]);
            GOT.get()[2]
        }
        extern "system" fn begin(context: usize) -> u64 {
            say(5, vec![context as u64]);
            0x77
        }
        extern "system" fn nothing(_: usize) -> i32 {
            0
        }
        let (mut w, mut dice) = (World::new(), Dice(13));
        const OPEN: usize = 0x18_8430;
        // SAFETY: the engine's functions and ours with objects made as they need them.
        unsafe {
            let laid = get::<[u8; 12]>(engine(OPEN));
            put(engine(OPEN), [0x41u8, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x28, 0x4C, 0x8B, 0x71]);
            let old = [
                instead(0x247_4BE0, one_of as *const ()),
                instead(0x247_4C50, one_more as *const ()),
                instead(0x4F2_02C0, record as *const ()),
                instead(0x5_75F0, begin as *const ()),
            ];
            let mut seen = [0; 4];
            for case in 0..10_000 {
                w.clear();
                w.begin(&mut dice);
                let holder = w.context() + 0x1_2780;
                crate::enginetest::frame_memory(&mut w);
                // (The words the engine changes lie in the image, so in none of what is compared: by hand.)
                let (allocators, object, methods) = (w.make(ALLOCATOR * 16), w.make(8), w.make(0x60));
                put(object, methods);
                put(methods + 0x40, nothing as *const () as usize);
                put(methods + 0x48, nothing as *const () as usize);
                for i in 0..16 {
                    let a = allocators + ALLOCATOR * i;
                    put(a, object);
                    put(a + 8, dice.roll(1000));
                    put(a + 0xC, dice.roll(100));
                    put(a + 0x2C, dice.roll(16));
                }
                put(engine(ALLOCATORS), allocators);
                let first = u64::from(dice.roll(1000)) << 32 | u64::from(dice.roll(16));
                let mut run = |what: &dyn std::fmt::Debug, theirs: &dyn Fn() -> u64, ours: &dyn Fn() -> u64| {
                    let mut got = [(0, 0); 2];
                    let [a, b] = &mut got;
                    let ran = |f: &dyn Fn() -> u64, out: &mut (u64, u64)| {
                        chain(0).store(first, Relaxed);
                        *out = (f(), chain(0).load(Relaxed));
                    };
                    same(&mut w, what, || ran(theirs, a), || ran(ours, b));
                    assert_eq!(got[0], got[1], "{what:?}");
                    got[0].1 != first
                };
                if case % 2 == 0 {
                    let (places, kept) = (allocators + 0x100, dice.roll(3) == 0);
                    let place = [w_place(places, 0), w_place(places, 1), w_place(places, 2)];
                    GOT.set([if dice.roll(2) == 0 { 0 } else { place[0] }, place[1], place[2]]);
                    put(holder + 8, if kept { allocators } else { 0 });
                    let f: extern "system" fn(usize) -> u64 = std::mem::transmute(engine(OPEN));
                    let changed = run(&(case, kept), &|| f(holder), &|| open(holder));
                    assert_eq!(changed, !kept);
                    seen[usize::from(kept)] += 1;
                } else {
                    let (allocator, frame) = (allocators + ALLOCATOR * dice.roll(16) as usize, dice.roll(200));
                    let due = frame > get::<u32>(allocator + 0xC);
                    let f: extern "system" fn(usize, u32) = std::mem::transmute(engine(0x4E9_B530));
                    run(&(case, frame), &|| { f(allocator, frame); 0 }, &|| { take_back(allocator, frame); 0 });
                    seen[2 + usize::from(due)] += 1;
                }
            }
            for (at, code) in old {
                put(engine(at), code);
            }
            put(engine(OPEN), laid);
            println!("lists opened with an allocator taken, with one there, allocators not due, taken back {seen:?}, all the same");
        }
    }
    /// The place of a list, in memory no function changes.
    fn w_place(at: usize, i: usize) -> usize {
        at + 0x40 * i
    }

    #[test]
    #[ignore = "needs the title's program (LARP_TEST_IMAGE)"]
    fn statistics_fences_and_releases_are_the_engines() {
        use crate::enginetest::say;
        let Some(()) = image() else { return };
        thread_local! {
            static RECORDS: std::cell::Cell<(u64, u32, [[u64; 7]; 6])> = const { std::cell::Cell::new((0, 0, [[0; 7]; 6])) };
        }
        extern "system" fn asked(_: usize, token: u64, what: u32, n: *mut u32, records: *mut [[u64; 7]; 6]) -> u64 {
            let (hr, count, all) = RECORDS.get();
            // SAFETY: room for as many as it says.
            unsafe {
                say(1, vec![token, what.into(), (*n).into()]);
                *n = count;
                records.write_unaligned(all);
            }
            hr
        }
        extern "system" fn noted(number: u64, what: u8, time: u64) -> u64 {
            say(2, vec![number, what.into(), time]);
            0
        }
        extern "system" fn value(this: usize) -> u64 {
            say(3, vec![this as u64]);
            0x1234_5678_9ABC
        }
        extern "system" fn freed(this: usize) -> u32 {
            say(4, vec![this as u64]);
            0
        }
        extern "system" fn synced(_: usize, what: u32, how: u32, from: u64, bytes: u64) {
            say(5, vec![what.into(), how.into(), from, bytes]);
        }
        let (mut w, mut dice) = (World::new(), Dice(14));
        // SAFETY: as above.
        unsafe {
            let old = instead(0xA1_C290, noted as *const ());
            let rings = [(0x75D_F270, 4), (0x689_19E0, 4), (0x75D_F290, 1)];
            let mut notes = 0;
            for case in 0..4_000 {
                w.clear();
                w.begin(&mut dice);
                let context = w.context();
                let (device, methods) = (w.make(8), w.make(0x420));
                put(device, methods);
                put(methods + 0x288, asked as *const () as usize);
                put(methods + 0x40, value as *const () as usize);
                put(methods + 0x10, freed as *const () as usize);
                put(methods + 0x418, synced as *const () as usize);
                put(engine(0x875_9D00), device);
                let start: Vec<u64> = (0..9).map(|_| u64::from(dice.roll(3))).collect();
                let set = || {
                    put(engine(rings[0].0), <[u64; 4]>::try_from(&start[..4]).unwrap());
                    put(engine(rings[1].0), <[u64; 4]>::try_from(&start[4..8]).unwrap());
                    put(engine(rings[2].0), start[8] as u32);
                };
                let left = || (get::<[u64; 4]>(engine(rings[0].0)), get::<[u64; 4]>(engine(rings[1].0)), get::<u32>(engine(rings[2].0)));
                let mut records = [[0u64; 7]; 6];
                for r in &mut records {
                    *r = [[0x1_0000, 0x1000, 0x100][dice.roll(3) as usize], u64::from(dice.roll(2)), 0, u64::from(dice.roll(u32::MAX)), 0, 0, 0];
                }
                RECORDS.set((u64::from(dice.roll(8) == 0), dice.roll(7), records));
                let (token, number) = (u64::from(dice.roll(9)), u64::from(dice.roll(99)));
                let f: extern "system" fn(u64, u64) = std::mem::transmute(engine(0x248_26A0));
                let mut after = [None, None];
                let [a, b] = &mut after;
                let calls = same(&mut w, &case, || { set(); f(token, number); *a = Some(left()) }, || { set(); statistics(token, number); *b = Some(left()) });
                assert_eq!(after[0], after[1]);
                notes += calls.iter().filter(|c| c.0 == 2).count();
                let (f, g): (extern "system" fn(usize) -> u64, extern "system" fn(usize)) =
                    (std::mem::transmute(engine(0x4DA_D090)), std::mem::transmute(engine(0x10_8660)));
                let object = if case % 3 == 0 { 0 } else { device };
                same(&mut w, &case, || { assert_eq!(f(device), 0x1234_5678_9ABC); g(object) }, || { assert_eq!(reached(device), 0x1234_5678_9ABC); release(object) });
                put(context + 0x1_27C8, device);
                let f: extern "system" fn(usize) = std::mem::transmute(engine(0x156_0960));
                assert_eq!(same(&mut w, &case, || f(context), || write_back(context)).len(), 1);
            }
            put(engine(old.0), old.1);
            println!("statistics of 4,000 frames with {notes} times noted, fences, releases, caches, all the same");
        }
    }

    #[test]
    #[ignore = "needs the title's program (LARP_TEST_IMAGE)"]
    fn textures_are_sized_as_the_engines() {
        use crate::enginetest::say;
        let Some(()) = image() else { return };
        fn answer(out: *mut [u64; 2], texture: *const [u32; 14], n: [u32; 2]) -> usize {
            // SAFETY: room for the answer, and the description.
            unsafe {
                let t = *texture;
                say(1, t.iter().chain(&n).map(|&w| w.into()).collect());
                let small = t[2] == 0x1000 && t[4] % 3 != 0;
                *out = [u64::from(t[4]) * 7, if small { 0x1000 } else { 0x1_0000 }];
            }
            out as usize
        }
        extern "system" fn info(out: *mut [u64; 2], _: usize, a: u32, n: u32, texture: *const [u32; 14]) -> usize {
            answer(out, texture, [a, n])
        }
        extern "system" fn info2(out: *mut [u64; 2], _: usize, a: u32, n: u32, texture: *const [u32; 14], each: *mut [u64; 3]) -> usize {
            assert!(!each.is_null());
            answer(out, texture, [a, n])
        }
        let (mut w, mut dice) = (World::new(), Dice(15));
        let mut seen = [0; 4];
        for case in 0..60_000 {
            w.clear();
            // SAFETY: as above.
            unsafe {
                let (device, methods, texture, out) = (w.make(8), w.make(0x400), w.make(72), w.make(16));
                put(device, methods);
                put(methods + 0xC8, info as *const () as usize);
                put(methods + 0x360, info2 as *const () as usize);
                [0x875_9D00, 0x75D_F030].into_iter().for_each(|d| put(engine(d), device));
                let side = [8, 64, 700, 5000][dice.roll(4) as usize];
                let dimension = 1 + dice.roll(4);
                let format = dice.roll(0x80) as u8;
                // (Blocks with a target's use stop the engine.)
                let flags = if in_blocks(format) { 0 } else { [0, 0, 1, 2, 4][dice.roll(5) as usize] };
                put(texture, dimension);
                put(texture + 0x10, u64::from(dice.roll(side)));
                put(texture + 0x18, dice.roll(side));
                put(texture + 0x1C, dice.roll(12) as u16);
                put(texture + 0x1E, dice.roll(5) as u16);
                put(texture + 0x20, format);
                put(texture + 0x2C, dice.roll(3));
                put(texture + 0x30, flags);
                let newer = case % 2 == 1;
                let f: extern "system" fn(usize, usize) = std::mem::transmute(engine(if newer { 0xAB_FAE0 } else { 0x34_3E80 }));
                let ours = if newer { size_of_texture::<true> } else { size_of_texture::<false> };
                let calls = same(&mut w, &(case, dimension, format), || f(out, texture), || ours(out, texture));
                seen[(calls.len() - 1) * 2 + usize::from(calls[0].1[2] == 0x1000)] += 1;
            }
        }
        println!("textures' sizes: asked once, at once in small pieces, -, small pieces refused {seen:?}, all the same");
    }

    #[test]
    #[ignore = "needs the title's program (LARP_TEST_IMAGE)"]
    fn queries_are_read_as_the_engines() {
        use crate::enginetest::say;
        let Some(()) = image() else { return };
        thread_local! {
            static MAPPED: std::cell::Cell<(u64, usize)> = const { std::cell::Cell::new((0, 0)) };
        }
        extern "system" fn map(_: usize, part: u32, range: *const [u64; 2], data: *mut usize) -> u64 {
            let (hr, at) = MAPPED.get();
            // SAFETY: the range and room for the address.
            unsafe {
                say(1, vec![part.into(), (*range)[0], (*range)[1]]);
                *data = at;
            }
            hr
        }
        extern "system" fn unmap(_: usize, part: u32, range: usize) {
            say(2, vec![part.into(), range as u64]);
        }
        extern "system" fn take(pool: usize, queries: usize, most: u32, how: *const [usize; 4]) -> u64 {
            // SAFETY: as the engine's function reads them.
            unsafe {
                let how = *how;
                say(3, vec![pool as u64, queries as u64, most.into(), get(how[0]), how[1] as u64, how[2] as u64, how[3] as u64]);
            }
            0
        }
        extern "system" fn checked(hr: i32) -> u64 {
            say(4, vec![hr as u64]);
            0
        }
        let (mut w, mut dice) = (World::new(), Dice(16));
        // SAFETY: as above.
        unsafe {
            let old = [instead(0x548_8500, take as *const ()), instead(0x4E9_B660, checked as *const ())];
            let mut seen = [0; 4];
            for case in 0..4_000 {
                w.clear();
                let (queries, buffer, methods, from, to) = (w.make(0x70), w.make(8), w.make(0x60), w.make(0x400), w.make(0x400));
                put(buffer, methods);
                put(methods + 0x40, map as *const () as usize);
                put(methods + 0x48, unmap as *const () as usize);
                (0..0x80).for_each(|i| put(from + 8 * i, dice.0.wrapping_mul(i as u64 | 1)));
                put(queries + 8, dice.roll(32));
                put(queries + 0xC, (dice.roll(16) << 12 | 8 * (1 + dice.roll(3))) as u16);
                put(queries + 0x3A, dice.roll(4) as u8);
                let pool = if dice.roll(2) == 0 { 0 } else { w.make(0x40) };
                put(queries + 0x40, pool);
                put(queries + 0x50, to);
                put(queries + 0x60, buffer);
                MAPPED.set((if dice.roll(8) == 0 { 0x8007_000E } else { 0 }, from));
                let most = dice.roll(40);
                let f: extern "system" fn(usize, u32) = std::mem::transmute(engine(0xBA_3770));
                let calls = same(&mut w, &case, || f(queries, most), || read_queries(queries, most));
                seen[calls.len().saturating_sub(1)] += 1;
            }
            old.into_iter().for_each(|(at, code)| put(engine(at), code));
            println!("queries: not read, refused, copied, taken by a pool {seen:?}, all the same");
        }
    }

    #[test]
    #[ignore = "needs the title's program (LARP_TEST_IMAGE)"]
    fn a_frames_times_are_begun_as_the_engines() {
        use crate::enginetest::say;
        let Some(()) = image() else { return };
        // (The engine's code runs with a thread's storage made here, and what
        // it calls with the thread's own.)
        fn heard(which: usize, words: &[u64]) {
            let before = storage(REAL.load(Relaxed));
            std::hint::black_box(|| say(which, words.to_vec()))();
            storage(before);
        }
        static EACH: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
        extern "system" fn frequency(_: usize, out: *mut u64) -> u64 {
            heard(1, &[]);
            // SAFETY: room for the number.
            unsafe { *out = EACH[0].load(Relaxed) };
            EACH[1].load(Relaxed)
        }
        extern "system" fn other<const WHICH: usize, const ARGS: usize>(a: u64, b: u64, c: u64) -> u64 {
            heard(WHICH, &[a, b, c][..ARGS]);
            0
        }
        extern "system" fn writes(context: usize, value: u32) -> u64 {
            // SAFETY: the context made here.
            heard(20, &[context as u64, value.into(), unsafe { get::<u32>(context + 0x3_2144) }.into()]);
            0
        }
        extern "system" fn noted(number: u64, what: u8, time: u64) -> u64 {
            heard(21, &[number, what.into(), time]);
            0
        }
        extern "system" fn checked(hr: i32) -> u64 {
            heard(22, &[hr as u64]);
            0
        }
        let (mut w, mut dice) = (World::new(), Dice(17));
        // SAFETY: as above.
        unsafe {
            let old = [
                instead(0x4E9_B660, checked as *const ()),
                instead(0x248_4470, other::<2, 0> as *const ()),
                instead(0x55A_CD00, other::<3, 2> as *const ()),
                instead(0x4E8_A350, other::<4, 2> as *const ()),
                instead(0x4ED_4660, writes as *const ()),
                instead(0x1F7_7F70, other::<6, 0> as *const ()),
                instead(0xA1_C290, noted as *const ()),
                instead(0x248_26A0, other::<8, 2> as *const ()),
                instead(0x248_44D0, other::<9, 1> as *const ()),
            ];
            let mut seen = [0; 2];
            for case in 0..4_000 {
                w.clear();
                w.begin(&mut dice);
                let context = w.context();
                let (queue, methods, array, block) = (w.make(8), w.make(0xA0), w.make(8), w.make(0x1_2B00));
                put(queue, methods);
                put(methods + 0x90, frequency as *const () as usize);
                put(array, block);
                put(block + 0x12A8, context);
                put(context + 0x1_2198, u64::from(dice.roll(99)));
                put(context + 0x3_2144, dice.roll(99));
                put(engine(0x875_9FF8), queue);
                put(engine(0xA94_37AC), dice.roll(99));
                put(engine(0x75E_7088), 0x4444_0000u64);
                put(engine(0x6CE_E308), if dice.roll(4) == 0 { u64::MAX } else { u64::from(dice.roll(99)) });
                (0..16).for_each(|i| put(engine(0x75D_E4B0) + 0x90 * i + 8, u64::from(dice.roll(3))));
                // (Asked to tell always, the engine stops where there is no token.)
                let sent: u64 = get(engine(0x6CE_E308));
                let told = sent != u64::MAX && get::<u64>(engine(0x75D_E4B0) + 0x90 * (sent & 15) as usize + 8) != 0;
                put(engine(0x75E_0E93), u8::from(told && dice.roll(2) == 0));
                EACH[0].store([0, 100_000_000, u64::MAX - 7, 12_345_678_901][dice.roll(4) as usize], Relaxed);
                EACH[1].store(if dice.roll(8) == 0 { 0x8000_4005 } else { 0 }, Relaxed);
                let reset = || {
                    put(engine(0xA94_3A08), 7.5f32);
                    put(engine(0x75E_7640), [0u64; 32]);
                    put(engine(0x75E_6EF0), 0u64);
                };
                let left = || (get::<u32>(engine(0xA94_3A08)), get::<[u64; 32]>(engine(0x75E_7640)), get::<u64>(engine(0x75E_6EF0)));
                let mut after = [None, None];
                let [a, b] = &mut after;
                let f: extern "system" fn() = std::mem::transmute(engine(0x248_4180));
                let calls = same(&mut w, &case, || {
                    reset();
                    REAL.store(storage(array), Relaxed);
                    f();
                    storage(REAL.load(Relaxed));
                    *a = Some(left());
                }, || {
                    reset();
                    times_in(block);
                    *b = Some(left());
                });
                assert_eq!(after[0], after[1], "{case}");
                seen[usize::from(calls.iter().any(|c| c.0 == 8))] += 1;
            }
            old.into_iter().for_each(|(at, code)| put(engine(at), code));
            println!("a frame's times: with none sent before, with one {seen:?}, all the same");
        }
    }

    #[test]
    #[ignore = "needs the title's program (LARP_TEST_IMAGE)"]
    fn a_smallest_level_is_shown_as_the_engines() {
        use crate::enginetest::say;
        let Some(()) = image() else { return };
        extern "system" fn shown(view: usize, a: u32, b: u32) -> u64 {
            say(1, vec![view as u64, a.into(), b.into()]);
            5
        }
        let (mut w, mut dice) = (World::new(), Dice(18));
        // SAFETY: as above.
        unsafe {
            let old = instead(0x4EC_C510, shown as *const ());
            for case in 0..2_000 {
                w.clear();
                let (device, methods, texture, view, slot) = (w.make(0x40), w.make(0x400), w.make(0x48), w.make(0x20), w.make(64));
                put(device, methods);
                put(device + 0x18, 1u8);
                put(methods + 0xC0, copied as *const () as usize);
                put(engine(0x875_9D00), device);
                (0..5).for_each(|i| put(engine(NOTHING[0]) + 8 * i, 0x6200_0000u64 + 32 * i as u64));
                put(texture + 8, dice.roll(2));
                put(texture + 0x28, view);
                put(texture + 0x3E, dice.roll(5) as u8);
                put(view + 0x18, slot);
                REAL.store(real(), Relaxed);
                let (a, b) = (dice.roll(9), dice.roll(9));
                let f: extern "system" fn(usize, u32, u32) -> u64 = std::mem::transmute(engine(0x555_EB70));
                let has: bool = get::<u32>(texture + 8) != 0;
                if has {
                    same(&mut w, &case, || assert_eq!(f(texture, a, b), 5), || assert_eq!(smallest_level(texture, a, b), 5));
                } else {
                    f(texture, a, b);
                    let nothing = get(engine(NOTHING[0]) + 8 * usize::from(get::<u8>(texture + 0x3E)));
                    assert_eq!(TOLD.take(), [Told::Copied { to: slot as u64, from: nothing, kind: 0 }], "what ours says");
                }
            }
            put(engine(old.0), old.1);
            println!("smallest levels: 2,000, all the same");
        }
    }

    #[test]
    fn a_short_function_is_replaced_whole() {
        assert_eq!(jump(13, 0x1122_3344_5566_7788), [0x48, 0xB8, 0x88, 0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11, 0xFF, 0xE0, 0xCC]);
        let whole: Vec<_> = SITES.iter().filter(|s| s.entry.ends_with(&[RET])).collect();
        assert!(whole.len() == 1 && whole.iter().all(|s| s.entry.len() >= 12));
    }

    #[test]
    fn every_site_is_named_once() {
        let mut at: Vec<_> = SITES.iter().map(|s| s.at).collect();
        at.sort_unstable();
        at.dedup();
        assert_eq!(at.len(), SITES.len());
        assert!(SITES.iter().all(|s| s.entry.len() >= 5 && s.ours != s.compared));
    }
}
