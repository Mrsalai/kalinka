//! The engine's ordering of work on a list, replaced
//! (`LARP_NATIVE_GRAPHICS=1`): the barriers collected (`000320E0`), a value
//! written behind the work before it (`04ED4670`) and a wait for a value in
//! memory (`02484AD0`).
//!
//! They take the holder of a context's list: +0x48 the list, +0xA0 the
//! groups of barriers collected, +0x1B1A0 their number, +0x1F9C4 the place
//! of the value that says how far the card is.

use std::sync::atomic::AtomicUsize;

use crate::compute::{engine, get, method, open_list, put};

/// `place(number)`: the address of the value of that number.
const PLACE: usize = 0x4ED_46D0;

/// The open list of `holder`, opened if it is not.
unsafe fn list(holder: usize) -> usize {
    // SAFETY: the holder of this thread's context.
    unsafe {
        if get::<usize>(holder + 0x48) == 0 {
            open_list(holder);
        }
        get(holder + 0x48)
    }
}

/// The groups are D3D12's own: passed on in one call, and none are left.
extern "system" fn barriers(holder: usize) {
    // SAFETY: called as the engine calls its function.
    unsafe {
        let list = list(holder);
        method!(list, 0x490, u32, usize)(list, get(holder + 0x1_B1A0), holder + 0xA0);
        put(holder + 0x1_B1A0, [0u64; 3]);
    }
}

extern "system" fn write(holder: usize, value: u32) {
    // SAFETY: as above.
    unsafe {
        let list = list(holder);
        let place: extern "system" fn(u32) -> u64 = std::mem::transmute(engine(PLACE));
        let at = place(get(holder + 0x1_F9C4));
        method!(list, 0x238, u64, u32, u32, u32)(list, at, value, 0, 0);
    }
}

/// Until the value at `address` is `value` or more.
extern "system" fn wait(holder: usize, address: u64, value: u64) {
    const AT_LEAST: u32 = 7;
    // SAFETY: as above.
    unsafe {
        let list = list(holder);
        method!(list, 0x250, u64, u32, u64, u32)(list, address, AT_LEAST, value, 1);
    }
}

/// Replaces them in the image at `base`, the build `crate::graphics` knows.
/// Call before the title runs.
pub fn install(base: usize) {
    static ORIGINAL: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];
    let hooks: [(usize, &'static [u8], usize); 3] = [
        // push rsi; sub rsp, 20h
        (0x3_20E0, &[0x56, 0x48, 0x83, 0xEC, 0x20], barriers as *const () as usize),
        // push rsi, rdi; sub rsp, 28h
        (0x4ED_4670, &[0x56, 0x57, 0x48, 0x83, 0xEC, 0x28], write as *const () as usize),
        // push rsi, rdi, rbx; sub rsp, 30h
        (0x248_4AD0, &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x30], wait as *const () as usize),
    ];
    crate::draws::replace(base, hooks.into_iter().zip(&ORIGINAL));
}
