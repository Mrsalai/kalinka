//! Our versions of the engine's functions against the engine's own, without
//! the title: its image is only laid out in this process, at the address it
//! was made for, and single functions of it are called with objects made
//! here. Both run from the same memory; the calls they make of a list that
//! only writes them down, and all the memory they leave, have to be the same.
//!
//! Needs the title's program, so these are ignored by default:
//! `LARP_TEST_IMAGE=<the title's program> cargo test -p larp --bins --
//! enginetest --ignored --test-threads=1`.

use std::cell::RefCell;
use std::ffi::c_void;

use crate::compute::{Side, engine, get, put};

pub(crate) const BASE: usize = 0x1_4000_0000;

/// The image at [`BASE`], once; none without `LARP_TEST_IMAGE`.
pub(crate) fn image() -> Option<()> {
    static MADE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    MADE.get_or_init(|| {
        let Some(path) = std::env::var_os("LARP_TEST_IMAGE") else { return false };
        let file = std::fs::read(path).expect("the title's program");
        assert!(blake3::hash(&file).to_hex().eq_ignore_ascii_case(crate::flush::BUILD), "another build");
        lay_out(&file);
        crate::compute::based(BASE);
        // SAFETY: globals of the image just laid out.
        unsafe { ready() };
        true
    })
    .then_some(())
}

fn lay_out(file: &[u8]) {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn VirtualAlloc(at: *const u8, size: usize, kind: u32, protect: u32) -> *mut u8;
        fn AddVectoredExceptionHandler(first: u32, handler: extern "system" fn(*const [usize; 2]) -> i32) -> usize;
    }
    // Where the engine's code ended, which the test's own report cannot say.
    extern "system" fn fault(info: *const [usize; 2]) -> i32 {
        // SAFETY: the system's exception record and context (+0x78: the
        // registers, +0xF8: the instruction).
        unsafe {
            let [record, context] = *info;
            static ONCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if get::<u32>(record) == 0xC000_0005 && !ONCE.swap(true, std::sync::atomic::Ordering::Relaxed) {
                let at = get::<usize>(context + 0xF8);
                let registers = get::<[usize; 16]>(context + 0x78);
                let callers: Vec<_> = (0..64)
                    .map(|i| get::<usize>(registers[4] + 8 * i).wrapping_sub(BASE))
                    .filter(|r| (0x1000..0x5F4_1000).contains(r))
                    .collect();
                eprintln!("a fault at {:#x}, of address {:#x}, registers {registers:x?}, callers {callers:x?}", at.wrapping_sub(BASE), get::<usize>(record + 0x28));
            }
        }
        0
    }
    // SAFETY: a handler that only looks.
    unsafe { AddVectoredExceptionHandler(1, fault) };
    /// Reserved and committed; may be read, written and run.
    const NEW: u32 = 0x3000;
    const ALL: u32 = 0x40;
    let u16_at = |at: usize| usize::from(u16::from_le_bytes(file[at..at + 2].try_into().unwrap()));
    let u32_at = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
    let pe = u32_at(0x3C);
    let size = u32_at(pe + 24 + 56);
    // SAFETY: new memory at an address this process does not use.
    let at = unsafe { VirtualAlloc(BASE as _, size, NEW, ALL) };
    assert_eq!(at as usize, BASE, "the image's own address is taken");
    let sections = pe + 24 + u16_at(pe + 20);
    for s in (0..u16_at(pe + 6)).map(|i| sections + 40 * i) {
        let (to, bytes, from) = (u32_at(s + 12), u32_at(s + 16).min(u32_at(s + 8)), u32_at(s + 20));
        // SAFETY: a section inside the image's size.
        unsafe { std::ptr::copy_nonoverlapping(file[from..from + bytes].as_ptr(), (BASE + to) as *mut u8, bytes) };
    }
    // SAFETY: the image's import descriptors, each with its names and places.
    unsafe { import(BASE + u32_at(pe + 24 + 112 + 8)) };
}

/// The few imports these functions use: memory, set and copied.
unsafe fn import(mut descriptor: usize) {
    unsafe extern "C" {
        fn memset(to: *mut c_void, value: i32, bytes: usize) -> *mut c_void;
        fn memcpy(to: *mut c_void, from: *const c_void, bytes: usize) -> *mut c_void;
        fn memmove(to: *mut c_void, from: *const c_void, bytes: usize) -> *mut c_void;
    }
    let known = [("memset", memset as *const () as usize), ("memcpy", memcpy as *const () as usize), ("memmove", memmove as *const () as usize)];
    // SAFETY: the caller's image.
    unsafe {
        while get::<u32>(descriptor + 12) != 0 {
            let (names, places) = (BASE + get::<u32>(descriptor) as usize, BASE + get::<u32>(descriptor + 16) as usize);
            for i in 0.. {
                let name = get::<usize>(names + 8 * i);
                if name == 0 {
                    break;
                }
                if name >> 63 != 0 {
                    continue;
                }
                let name = std::ffi::CStr::from_ptr((BASE + name + 2) as *const _);
                if let Some((_, to)) = known.iter().find(|k| name.to_bytes() == k.0.as_bytes()) {
                    put(places + 8 * i, *to);
                }
            }
            descriptor += 20;
        }
    }
}

/// What the engine's start would have set, of what these functions read.
unsafe fn ready() {
    // The numbers kept by a guard each (made at their first use): marked
    // made, as the guards ask for the title's own thread storage.
    const MADE: [(usize, u32); 11] = [
        (0x75E_7E60, 1), (0x75E_7E68, 2), (0x75E_7E70, 8), (0x75E_7E78, 9), (0x75E_7E80, 0xA), (0x75E_7E88, 0xB),
        (0x75E_7E90, 0x13), (0x75E_7E98, 0x14), (0x75E_7EA0, 0x15), (0x75E_7EA8, 0x1F), (0x75E_7EB0, 5),
    ];
    // SAFETY: the caller's image.
    unsafe {
        for (at, value) in MADE {
            put(engine(at), [value, 0x8000_0000]);
        }
        // A list opened: ours, and the reset of what is bound, which is the
        // engine's. (The rest takes lists from pools the title has made.)
        put(engine(0x18_8430), [0x48u8, 0xB8]);
        put(engine(0x18_8432), opened as *const () as usize);
        put(engine(0x18_843A), [0xFFu8, 0xE0]);
        // The waits' shared state, likewise.
        put(engine(0x71C_1398), 0x8000_0000u32);
    }
}

/// Numbers that look random, the same each time.
pub(crate) struct Dice(pub u64);
impl Dice {
    pub(crate) fn roll(&mut self, n: u32) -> u32 {
        self.0 = self.0.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(0x1405_7B7E_F767_814F);
        ((self.0 >> 33) % u64::from(n.max(1))) as u32
    }
}

/// In place of the engine's opening of a list (`00188430`).
extern "system" fn opened(holder: usize) -> u64 {
    say(3, vec![holder as u64]);
    // SAFETY: the holder of a context made here, and the engine's function.
    unsafe {
        put(holder + 0x48, LIST.get());
        let bind_heaps: extern "system" fn(usize) -> u64 = std::mem::transmute(engine(0x4E4_CA80));
        bind_heaps(holder)
    }
}

thread_local! {
    /// The list this test's contexts get.
    static LIST: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static SAID: RefCell<Vec<(usize, Vec<u64>)>> = const { RefCell::new(Vec::new()) };
}
pub(crate) fn said() -> Vec<(usize, Vec<u64>)> {
    SAID.take()
}
pub(crate) fn say(method: usize, words: Vec<u64>) {
    SAID.with_borrow_mut(|s| s.push((method, words)));
}

/// `n` things at `at` as words.
unsafe fn words<T>(at: *const T, n: usize) -> Vec<u64> {
    // SAFETY: the caller's.
    unsafe { larp_hle::listcalls::words(at, n) }
}

fn of(call: larp_hle::listcalls::Call) -> Vec<u64> {
    match call {
        larp_hle::listcalls::Call::Other(_, words) => words,
        call => panic!("{call:?}"),
    }
}

/// A method whose whole numbers are in registers: which, and the first
/// three arguments, so far as `ARGS` says.
extern "system" fn plain<const AT: usize, const ARGS: usize>(_: usize, a: u64, b: u64, c: u64) -> u64 {
    say(AT, [a, b, c][..ARGS].to_vec());
    0
}
extern "system" fn other(_: usize) -> u64 {
    panic!("a method of the list that no test knows");
}

extern "system" fn barrier_groups(_: usize, n: u32, groups: *const [u64; 2]) {
    let mut out = vec![u64::from(n)];
    for i in 0..n as usize {
        // SAFETY: the engine's groups: kind, number, records.
        unsafe {
            let [head, at] = *groups.add(i);
            let (kind, count) = (head as u32, (head >> 32) as usize);
            out.push(head);
            out.extend(words(at as *const u8, count * [16, 64, 40][kind as usize]));
        }
    }
    say(0x490, out);
}
extern "system" fn targets(_: usize, n: u32, handles: *const u64, range: i32, depth: *const u64) {
    // SAFETY: as the method's arguments say, as all below.
    say(0x190, of(unsafe { larp_hle::listcalls::targets(n, handles, range, depth.as_ref().copied().unwrap_or(0)) }));
}
extern "system" fn clear_rtv(_: usize, handle: u64, colour: *const [f32; 4], n: u32, _: usize) {
    say(0x1A0, of(larp_hle::listcalls::clear_rtv(handle, unsafe { *colour }, n)));
}
extern "system" fn clear_dsv(_: usize, handle: u64, flags: u32, depth: f32, stencil: u8, n: u32, _: usize) {
    say(0x198, of(larp_hle::listcalls::clear_dsv(handle, flags, depth, stencil, n)));
}
extern "system" fn bounds(_: usize, from: f32, to: f32) {
    say(0x230, vec![u64::from(from.to_bits()), u64::from(to.to_bits())]);
}
#[allow(clippy::too_many_arguments)]
extern "system" fn texture(_: usize, to: *const [u64; 6], x: u32, y: u32, z: u32, from: *const [u64; 6], part: *const [u32; 6], flags: u32) {
    let mut call = of(unsafe { larp_hle::listcalls::copy_texture(to, [x, y, z], from, part) });
    call.push(u64::from(flags));
    say(0x2A8, call);
}
extern "system" fn buffer(_: usize, to: u64, at: u64, from: u64, first: u64, bytes: u64) {
    say(0x78, vec![to, at, from, first, bytes]);
}
extern "system" fn items<const AT: usize, const BYTES: usize>(_: usize, n: u32, at: *const u8) {
    say(AT, unsafe { words(at, n as usize * BYTES) });
}
extern "system" fn item<const AT: usize, const BYTES: usize>(_: usize, at: *const u8) {
    say(AT, unsafe { words(at, if at.is_null() { 0 } else { BYTES }) });
}
/// A shading rate and its two combiners.
extern "system" fn rate(_: usize, rate: u32, combiners: *const [u32; 2]) {
    let [a, b] = unsafe { *combiners };
    say(0x3F0, vec![u64::from(rate), u64::from(a), u64::from(b)]);
}
extern "system" fn root<const AT: usize>(_: usize, slot: u32, address: u64) {
    say(AT, vec![u64::from(slot), address]);
}
extern "system" fn constants<const AT: usize>(_: usize, slot: u32, n: u32, at: *const u32, _: u32) {
    let values = (0..n as usize).map(|i| u64::from(unsafe { *at.add(i) }));
    say(AT, std::iter::once(u64::from(slot)).chain(values).collect());
}
/// A run: its numbers, each as many bits as the method takes.
extern "system" fn run<const AT: usize, const ARGS: usize>(_: usize, a: u32, b: u32, c: u32, d: u32, e: u32) {
    say(AT, [a, b, c, d, e][..ARGS].iter().map(|&v| u64::from(v)).collect());
}
extern "system" fn record(_: usize, signature: u64, most: u32, from: u64, at: u64, count: u64, count_at: u64) {
    say(0x1E8, vec![signature, u64::from(most), from, at, count, count_at]);
}
extern "system" fn vertex_buffers(_: usize, _: u32, n: u32, at: *const [u64; 2]) {
    say(0x180, unsafe { words(at, n as usize) });
}
extern "system" fn whole(_: usize, to: u64, from: u64, flags: u32) {
    say(0x2B0, vec![to, from, u64::from(flags)]);
}
extern "system" fn query(_: usize, heap: u64, kind: u32, index: u32) {
    say(0xE0, vec![heap, u64::from(kind), u64::from(index)]);
}

/// A list that writes down what it is told.
pub(crate) fn fake_list() -> Vec<u64> {
    let mut table = vec![other as *const () as u64; 160];
    let methods = [
        (0x78, buffer as *const ()),
        (0xA0, plain::<0xA0, 1> as *const ()),
        (0xA8, items::<0xA8, 24> as *const ()),
        (0xB0, items::<0xB0, 16> as *const ()),
        (0xB8, item::<0xB8, 16> as *const ()),
        (0xC0, plain::<0xC0, 1> as *const ()),
        (0xE0, query as *const ()),
        (0x100, items::<0x100, 8> as *const ()),
        (0xC8, plain::<0xC8, 1> as *const ()),
        (0x110, plain::<0x110, 1> as *const ()),
        (0x120, root::<0x120> as *const ()),
        (0x140, constants::<0x140> as *const ()),
        (0x160, root::<0x160> as *const ()),
        (0x170, root::<0x170> as *const ()),
        (0x180, vertex_buffers as *const ()),
        (0x258, plain::<0x258, 1> as *const ()),
        (0x3F0, rate as *const ()),
        (0x60, run::<0x60, 4> as *const ()),
        (0x68, run::<0x68, 5> as *const ()),
        (0x70, run::<0x70, 3> as *const ()),
        (0x408, run::<0x408, 3> as *const ()),
        (0x1E8, record as *const ()),
        (0x108, plain::<0x108, 1> as *const ()),
        (0x118, root::<0x118> as *const ()),
        (0x138, constants::<0x138> as *const ()),
        (0x158, root::<0x158> as *const ()),
        (0x168, root::<0x168> as *const ()),
        (0x178, item::<0x178, 16> as *const ()),
        (0x190, targets as *const ()),
        (0x198, clear_dsv as *const ()),
        (0x1A0, clear_rtv as *const ()),
        (0x230, bounds as *const ()),
        (0x2A8, texture as *const ()),
        (0x2B0, whole as *const ()),
        (0x328, plain::<0x328, 2> as *const ()),
        (0x470, plain::<0x470, 1> as *const ()),
        (0x490, barrier_groups as *const ()),
    ];
    for (at, method) in methods {
        table[at / 8] = method as u64;
    }
    let table = Box::leak(table.into_boxed_slice());
    let mut list = vec![0u64; 512];
    list[0] = table.as_ptr() as u64;
    list
}

/// Memory for everything a case has: a context and what it names.
pub(crate) struct World {
    memory: Vec<u64>,
    /// Words before the context, which lies on 64 bytes.
    before: usize,
    used: usize,
    list: Vec<u64>,
}

/// The context's bytes, and the holder's place in it.
const CONTEXT: usize = 0x6_0000;

impl World {
    pub(crate) fn new() -> Self {
        let memory = vec![0u64; 0x30_0000 / 8 + 8];
        let before = memory.as_ptr().align_offset(64);
        Self { memory, before, used: CONTEXT, list: fake_list() }
    }
    pub(crate) fn context(&self) -> usize {
        self.memory[self.before..].as_ptr() as usize
    }
    pub(crate) fn clear(&mut self) {
        self.memory[self.before..][..self.used.div_ceil(8)].fill(0);
        self.used = CONTEXT;
    }
    /// `bytes` of zeros, on 64.
    pub(crate) fn make(&mut self, bytes: usize) -> usize {
        let at = self.used.next_multiple_of(64);
        self.used = at + bytes;
        assert!(self.used <= 0x30_0000);
        self.context() + at
    }
    /// The context as the engine's start of a list leaves it, with its list
    /// open and `textures` records of layouts to come.
    pub(crate) unsafe fn begin(&mut self, dice: &mut Dice) {
        let c = self.context();
        let table = self.make(0x100);
        let arena = self.make(0x2_0000);
        // SAFETY: the memory made here, and the image's globals.
        unsafe {
            // (The kind of context the engine asks for by this function.)
            put(table + 0x10, engine(0x5EB_2130));
            put(c, table);
            put(c + 0x1_27C8, self.list.as_ptr() as usize);
            LIST.set(self.list.as_ptr() as usize);
            put(c + 0x1_220C, u8::from(dice.roll(8) != 0));
            put(c + 0x1_2295, dice.roll(3) as u8);
            put(c + 0xD, dice.roll(2) as u8);
            put(c + 0x1_2190, 0u32);
            put(c + 0x1_2194, 7u32);
            put(c + 0x1_21B0, arena);
            put(c + 0x1_21B8, 0x2_0000u32);
            put(c + 0x1_2760, c + 0x1_2740);
            put(c + 0x1_2768, c + 0x1_2740);
        }
    }
    pub(crate) fn save(&self) -> Vec<u64> {
        self.memory[self.before..][..self.used.div_ceil(8)].to_vec()
    }
    pub(crate) fn restore(&mut self, to: &[u64]) {
        self.memory[self.before..][..to.len()].copy_from_slice(to);
    }
}

type Calls = Vec<(usize, Vec<u64>)>;

/// Runs `theirs`, then `ours` from the same memory, and compares calls and
/// memory. The calls.
pub(crate) fn same(world: &mut World, what: &dyn std::fmt::Debug, theirs: impl FnOnce(), ours: impl FnOnce()) -> Calls {
    let (calls, calls2) = both(world, what, theirs, ours);
    assert!(calls == calls2, "{what:?}: theirs {calls:x?}\nours {calls2:x?}");
    calls
}

/// [`same`], but the calls of each are for the caller to compare.
pub(crate) fn both(world: &mut World, what: &dyn std::fmt::Debug, theirs: impl FnOnce(), ours: impl FnOnce()) -> (Calls, Calls) {
    let before = world.save();
    said();
    theirs();
    let (calls, after) = (said(), world.save());
    world.restore(&before);
    ours();
    let (calls2, after2) = (said(), world.save());
    let at: Vec<_> = (0..after.len()).filter(|&i| after[i] != after2[i]).map(|i| (i * 8, after[i], after2[i])).take(8).collect();
    assert!(at.is_empty(), "{what:?}: memory differs at {at:x?}");
    (calls, calls2)
}

/// Textures with a record of their layouts each, in lots of parts in
/// all ways: seen in this list, in another, or only some of their parts.
pub(crate) unsafe fn textures(w: &mut World, dice: &mut Dice, n: usize) -> Vec<usize> {
    let records = w.make(8 * n);
    // SAFETY: memory made here, and the image's globals.
    unsafe {
        put(engine(0xA94_3AC0), records);
        put(engine(0xA94_3AB8), n as u16);
    }
    (0..n)
        .map(|i| {
            let (levels, slices) = match dice.roll(3) {
                0 => (1, 1),
                _ => (1 + dice.roll(5), 1 + dice.roll(4)),
            };
            let parts = levels * slices;
            let record = w.make(0x84 + 96 * parts as usize + 32);
            let texture = w.make(0x48);
            // SAFETY: as above.
            unsafe {
                put(records + 8 * i, record);
                put(record + 0x80, parts as u16);
                let value = record + 0x84 + 96 * parts as usize;
                put(value, [0.25f32, 0.5, 1.0, i as f32]);
                put(value + 4, dice.roll(256) as u8);
                let alike = dice.roll(2) == 0;
                let (state, time) = (layout(dice), 6 + dice.roll(2));
                for p in 0..parts as usize {
                    let one = if alike { [state, time] } else { [layout(dice), 6 + dice.roll(2)] };
                    put(record + 0x84 + 8 * p, one);
                }
                put(texture + 8, 1u32);
                put(texture + 0xE, [0x40u16, 0x100, 0x200][dice.roll(3) as usize]);
                put(texture + 0x10, 0x980u16 | (dice.roll(4) as u16) << 3);
                put(texture + 0x12, i as u16 + 1);
                put(texture + 0x20, 0x7000_0000usize + 0x1000 * i);
                put(texture + 0x38, [64u16 << levels, 64 << levels]);
                put(texture + 0x3C, slices as u16);
                put(texture + 0x3E, 1u8);
                put(texture + 0x3F, [0x14u8, 0x76, 0x1C, 0x28][dice.roll(4) as usize]);
                put(texture + 0x42, levels as u8);
            }
            texture
        })
        .collect()
}

/// The frame's memory: two blocks, the first in use by the context.
pub(crate) unsafe fn frame_memory(w: &mut World) {
    let holder = w.context() + 0x1_2780;
    let (pool, records) = (w.make(0x2_0000), w.make(0x58 * 2));
    // SAFETY: memory made here, and the image's globals.
    unsafe {
        put(engine(0x75D_F1B8), pool);
        put(engine(0x75D_F1CC), 0x1_0000u32);
        put(engine(0x75D_F1C0), records);
        put(engine(0x75D_F108), 0x4242_0000usize);
        put(records + 0x20, 1u32);
        put(holder + 0x88, pool);
        put(holder + 0x90, pool + 0xFF00);
        put(holder + 0x98, 0xFF00u32);
    }
}

/// What `program` binds by `side`, in all the ways a flush meets it: tables
/// given, kept or to be filled, root views and constants. Needs
/// [`frame_memory`].
pub(crate) unsafe fn bindings(w: &mut World, dice: &mut Dice, side: &Side, program: usize) {
    let c = w.context();
    // SAFETY: memory made here, and the image's globals.
    unsafe {
        // The records of nothing, by kind.
        for (at, n) in [(0x75E_7540, 5), (0x75E_7570, 5), (0x75E_7598, 1)] {
            for i in 0..n {
                let record = w.make(32);
                put(record, [(at + i) as u64; 4]);
                put(engine(at) + 8 * i, record);
            }
        }
        put(engine(0x75E_7000), 32u32);
        put(engine(0x75E_73B0), 0x10_0000_0000u64);
        if dice.roll(12) == 0 {
            put(program + side.slots, u32::MAX);
        } else {
            for i in 0..4 {
                let layout = w.make(0x40);
                let counts = [dice.roll(3) as u8, dice.roll(3) as u8, dice.roll(3) as u8];
                let all = counts.iter().map(|&n| u32::from(n)).sum::<u32>();
                put(layout + 8, all as u16);
                for (at, n) in [0xB, 0xD, 0xF].into_iter().zip(counts) {
                    put(layout + at, n);
                }
                for k in 0..all {
                    put(layout + 0x18 + 4 * k as usize, dice.roll(64) | dice.roll(4) << 12 | k << 16 | dice.roll(2) << 15);
                }
                put(program + side.slots + i, if dice.roll(3) == 0 { 0xFF } else { i as u8 + 1 });
                put(program + side.layouts + 8 * i, layout);
                put(c + 0x3_2160 + 8 * i, if dice.roll(2) == 0 { 0 } else { 0x3300_0000u64 + i as u64 * 0x80 });
                put(c + side.bound + 8 * i, if dice.roll(2) == 0 { 0 } else { 0x4400_0000u64 + i as u64 * 0x80 });
            }
        }
        for (at, most) in [(side.constant_slot, 8), (side.srv_slots, 4), (side.uav_slots, 4)] {
            put(program + at, [dice.roll(8) as u8, dice.roll(most) as u8]);
        }
        for i in 0..4 {
            put(c + side.srvs + 8 * i, 0x5500_0000u64 + i as u64);
            put(c + side.uavs + 8 * i, 0x6600_0000u64 + i as u64);
            put(c + side.constants + 8 * i, 0x0102_0304_0506_0708u64 * (i as u64 + 1));
        }
    }
}

/// The engine's own hook before a run, which also leaves something to state.
pub(crate) unsafe fn hook(w: &mut World, dice: &mut Dice) {
    extern "system" fn hooked(context: usize, bits: u64, what: u64) {
        say(2, vec![bits, what]);
        // SAFETY: the context of the test.
        unsafe {
            for at in [context + 0x1_2520, context + 0x1_2528] {
                put(at, get::<u64>(at) | 1 << 25 | 2);
            }
            put(context + 0x20, 4u64);
        }
    }
    let (c, busy) = (w.context(), w.make(64));
    // SAFETY: memory made here, and the image's mask of the two kinds' bits.
    unsafe {
        put(engine(0x615_C3A0), [0x3FF_FFFD_FFFFu64, 0x372_0002_F0FF]);
        put(c + 0x1_2198, busy);
        put(c + 0x1_22C0, if dice.roll(2) == 0 { 0 } else { hooked as *const () as usize });
        put(c + 0x1_22C8, 0x77u64);
    }
}

/// Bits of those in `of`, each one or not.
pub(crate) fn some_bits(dice: &mut Dice, of: &[u32]) -> u64 {
    of.iter().fold(0, |bits, bit| bits | u64::from(dice.roll(2)) << bit)
}

/// A layout as the engine writes it down, with its queue's bits.
fn layout(dice: &mut Dice) -> u32 {
    [0x1000_000E, 0x1000_000F, 0x1000_0012, 0x1000_0013, 0x1000_001D, 0x1000_001E, 1, 0xA, 0x2000_000B][dice.roll(9) as usize]
}

/// A view of one of `textures`, of all of it or of one level and slice.
pub(crate) unsafe fn view(w: &mut World, dice: &mut Dice, textures: &[usize]) -> usize {
    let texture = textures[dice.roll(textures.len() as u32) as usize];
    let view = w.make(0x40);
    // SAFETY: memory made here.
    unsafe {
        let (levels, slices) = (u32::from(get::<u8>(texture + 0x42)), u32::from(get::<u16>(texture + 0x3C)));
        put(view + 8, texture);
        put(view + 0x12, (dice.roll(4) << 5) as u8);
        let part = if dice.roll(2) == 0 {
            [0xFFFFu16; 3]
        } else {
            let (l, s) = (dice.roll(levels), dice.roll(slices));
            [(s << 5 | l) as u16, 0x21, (levels << 12 | slices) as u16]
        };
        put(view + 0x18, part);
        put(view + 0x20, 0x5000_0000u64 + u64::from(dice.roll(0x1000)) * 128);
    }
    view
}
