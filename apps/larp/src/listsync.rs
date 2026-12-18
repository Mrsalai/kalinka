//! The engine's ordering of work on a list, replaced
//! (`LARP_NATIVE_GRAPHICS=1`): the barriers collected (`000320E0`), a value
//! written behind the work before it (`04ED4670`) and a wait for a value in
//! memory (`02484AD0`); a list opened (`02474CC0`) and closed (`00007270`).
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

fn succeeded(hr: i32) {
    /// `check(result)`: the engine's own report of a failure.
    const CHECK: usize = 0x4E9_B660;
    // SAFETY: the engine's function of one argument.
    let check: extern "system" fn(i32) -> u64 = unsafe { std::mem::transmute(engine(CHECK)) };
    check(hr);
}

extern "system" fn open(list: usize, allocator: usize) {
    // SAFETY: the engine's list and allocator.
    succeeded(unsafe { method!(list, 0x458, usize, usize, u32)(list, allocator, 0, 0) } as i32);
}

/// Closes the holder's list, and puts the memory blocks of its recording
/// (+0x68) at the end of the chain at +0x58.
extern "system" fn close(holder: usize) {
    const OUT_OF_MEMORY: i32 = 0x8007_000E_u32 as i32;
    const STATE_OF: usize = 0x55A_C620;
    const GIVE_BACK: usize = 0x4DA_9F50;
    // SAFETY: called as the engine calls its function; its own chain of
    // blocks, each naming the next at +0x70.
    unsafe {
        if get::<u32>(holder + 0x1_B1A0) != 0 {
            barriers(holder);
        }
        let list = get::<usize>(holder + 0x48);
        if list == 0 {
            return;
        }
        let state_of: extern "system" fn(usize) -> usize = std::mem::transmute(engine(STATE_OF));
        let state = state_of(get(holder + 0x58));
        let hr = method!(list, 0x48,)(list) as i32;
        if hr < 0 {
            if hr != OUT_OF_MEMORY {
                succeeded(hr);
            }
            put(state, 1u8);
            put(state + 0x20, u64::MAX);
        }
        put(holder + 0x48, 0usize);
        let mut block = get::<usize>(holder + 0x68);
        while block != 0 {
            let end = get::<usize>(holder + 0x58);
            put(holder + 0x60, end);
            put(end, block);
            put(holder + 0x58, block + 0x70);
            block = get(block + 0x70);
        }
        put(holder + 0x68, 0usize);
        put(holder + 0x70, holder + 0x68);
        let memory = get::<usize>(holder + 0x18);
        if memory != 0 {
            let give_back: extern "system" fn(usize, usize) -> u64 = std::mem::transmute(engine(GIVE_BACK));
            give_back(holder - 0x1_2780, memory);
            put(holder + 0x18, 0usize);
        }
    }
}

/// Replaces them in the image at `base`, the build `crate::graphics` knows.
/// Call before the title runs.
pub fn install(base: usize) {
    static ORIGINAL: [AtomicUsize; 5] = [const { AtomicUsize::new(0) }; 5];
    let hooks: [(usize, &'static [u8], usize); 5] = [
        // push rsi; sub rsp, 20h
        (0x3_20E0, &[0x56, 0x48, 0x83, 0xEC, 0x20], barriers as *const () as usize),
        // push rsi, rdi; sub rsp, 28h
        (0x4ED_4670, &[0x56, 0x57, 0x48, 0x83, 0xEC, 0x28], write as *const () as usize),
        // push rsi, rdi, rbx; sub rsp, 30h
        (0x248_4AD0, &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x30], wait as *const () as usize),
        // push rsi; sub rsp, 20h
        (0x247_4CC0, &[0x56, 0x48, 0x83, 0xEC, 0x20], open as *const () as usize),
        // push rsi, rdi, rbx; sub rsp, 20h
        (0x7270, &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20], close as *const () as usize),
    ];
    crate::draws::replace(base, hooks.into_iter().zip(&ORIGINAL));
}
