//! The engine's binding flush of draws `00032130(context, dirty bits)`,
//! replaced (`LARP_NATIVE_GRAPHICS=1`): the view tables, root views and
//! constants, as for compute (`crate::compute`) with the fields of draws.
//! `=check` runs the engine's function and compares its calls; `=packet` gives
//! each draw to the list as one thing ([`Packet`]), with all that changed.

use std::sync::atomic::{AtomicU8, AtomicU64, AtomicUsize, Ordering::Acquire, Ordering::Relaxed};

use larp_hle::native::graphics::Packet;

use crate::compute::{Counts, Side, binds, calls, compare, get, list_of, state, state_packet};

const TABLES: usize = 0x3_2130;
const ENTRY: [u8; 8] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54];
/// The program bound for draws, in the context.
const PROGRAM: usize = 0x1_2328;

pub(crate) const GRAPHICS: Side = Side {
    name: "native graphics",
    bound: 0x3_2180,
    srvs: 0xDA40,
    uavs: 0xDA80,
    constants: 0x4_7A48,
    again: 1 << 16,
    layouts: 0x30,
    slots: 0x50,
    constant_slot: 0x56,
    srv_slots: 0x58,
    uav_slots: 0x5A,
    methods: [0x120, 0x160, 0x170, 0x140],
    skips_empty: true,
};

static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static WAY: AtomicU8 = AtomicU8::new(0);
static CHECKED: Counts = [const { AtomicU64::new(0) }; 3];

thread_local! {
    static HANDED: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}
/// The bits this thread's last bindings were given, taken (with the check).
pub(crate) fn handed() -> Option<u64> {
    HANDED.take()
}

extern "system" fn tables(context: usize, bits: u64) {
    // SAFETY: called as the engine calls its function.
    unsafe {
        let program = get::<usize>(context + PROGRAM);
        let binds = binds(&GRAPHICS, context, program, bits);
        if WAY.load(Relaxed) != 2 {
            state(&GRAPHICS, context, program, list_of(context), &binds);
            return;
        }
        HANDED.set(Some(bits));
        let mut expected = Vec::new();
        calls(&GRAPHICS, context, program, &binds, &mut expected);
        larp_hle::listcalls::begin();
        let original: extern "system" fn(usize, u64) = std::mem::transmute(ORIGINAL.load(Acquire));
        original(context, bits);
        compare(&GRAPHICS, &CHECKED, &expected, &larp_hle::listcalls::end());
    }
}

/// What [`tables`] states, into the packet of a draw.
pub(crate) unsafe fn tables_packet(context: usize, bits: u64, packet: &mut Packet) {
    // SAFETY: the context of this thread and its program.
    unsafe {
        let program = get::<usize>(context + PROGRAM);
        let binds = binds(&GRAPHICS, context, program, bits);
        state_packet(&GRAPHICS, context, program, &binds, packet);
    }
}

/// Replaces it in the image at `base` if the run asked for it. Call before
/// the title runs.
pub fn install(hash: &str, base: usize) {
    let way = match std::env::var("LARP_NATIVE_GRAPHICS").as_deref().map(str::trim) {
        Ok("1") => 1,
        Ok("check") => 2,
        Ok("packet") => 3,
        _ => return,
    };
    if !hash.eq_ignore_ascii_case(crate::flush::BUILD) || larp_hle::flushlog::on() {
        tracing::warn!("native graphics: off, another build or with the flush log");
        return;
    }
    crate::compute::based(base);
    WAY.store(way, Relaxed);
    // SAFETY: an offset of this exact image, whose bytes are compared first;
    // no title code runs yet.
    match unsafe { larp_loader::detour(base + TABLES, &ENTRY, &[], tables as *const () as usize, &ORIGINAL) } {
        Ok(()) => tracing::info!("native graphics: title+{TABLES:#x} is {}", if way == 2 { "compared" } else { "replaced" }),
        Err(e) => tracing::error!("native graphics: title+{TABLES:#x} not replaced: {e}"),
    }
    crate::drawstate::install(base, way);
    crate::copies::install(base, way);
    if way != 2 {
        crate::draws::install(base, way == 3);
        crate::listsync::install(base);
    }
}
