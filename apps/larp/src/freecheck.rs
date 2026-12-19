//! The engine's free, given a pointer no memory can have (`LARP_FREE_CHECK`).
//!
//! One run stopped in `00003AB0` with bit 63 set in the pointer, after
//! minutes of play and right behind a picture fault. The pointer came from a
//! list of named values (`03E4A410`, 24 bytes each, the pointer at +0x10).
//! In the dump written moments later the same place holds the pointer
//! without the bit, and its neighbours are whole. So the bit stood there
//! for a moment only, or the load went wrong; nothing of the layer's that
//! sets bit 63 writes title memory. The engine's parameter sets do mark
//! entries so (`00B4A0B0` and its kind: bit 63 of the word at +8 of 16).
//!
//! `LARP_FREE_CHECK=count` says who frees such a pointer, with the calls
//! that led there, and lets the engine stop as it would. With `1` a pointer
//! that is wrong in bit 63 alone is freed without it and play goes on.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::{Acquire, Relaxed}};

use larp_gpu::faults::{self, Mode, N, Switch};

/// `free(pointer)`: three pushes and `sub rsp, 0x30`.
const FREE: (usize, &[u8]) = (0x3AB0, &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x30]);
const MARK: u64 = 1 << 63;

static IMAGE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

/// What to free for `pointer`: itself, or, if `mends`, the pointer without
/// bit 63 where that alone is wrong.
fn mended(pointer: u64, mends: bool) -> u64 {
    let without = pointer & !MARK;
    if mends && pointer != without && without != 0 && without >> 47 == 0 { without } else { pointer }
}

extern "system" fn free(pointer: u64) {
    let pointer = if pointer >> 47 == 0 { pointer } else { odd(pointer) };
    // SAFETY: the function as it was.
    let original: extern "system" fn(u64) = unsafe { std::mem::transmute(ORIGINAL.load(Acquire)) };
    original(pointer);
}

#[cold]
#[inline(never)]
fn odd(pointer: u64) -> u64 {
    static SAID: AtomicU64 = AtomicU64::new(0);
    faults::add(N::OddFree, 1);
    let instead = mended(pointer, faults::mode(Switch::FreeCheck) == Mode::On);
    if SAID.fetch_add(1, Relaxed) < 32 {
        let image = IMAGE.load(Relaxed);
        let calls: Vec<_> = faults::calls().iter().map(|&f| format!("{:#x}", f.wrapping_sub(image))).collect();
        tracing::error!(
            "the engine frees {pointer:#x}, which is no address; {}; calls, from the image's start: {}",
            if instead == pointer { "passed on as it is" } else { "freed without bit 63" },
            calls.join(" ")
        );
    }
    instead
}

/// Puts the check ahead of the engine's free in the image at `base`. Call
/// before the title runs.
pub fn install(hash: &str, base: usize) {
    if !faults::mode(Switch::FreeCheck).counts() || !hash.eq_ignore_ascii_case(crate::flush::BUILD) {
        return;
    }
    IMAGE.store(base, Relaxed);
    // SAFETY: an offset of this exact image, whose bytes are compared first;
    // whole instructions without a branch; no title code runs yet.
    match unsafe { larp_loader::detour(base + FREE.0, FREE.1, &[], free as *const () as usize, &ORIGINAL) } {
        Ok(()) => tracing::info!("the engine's free: pointers are checked (title+{:#x})", FREE.0),
        Err(e) => tracing::error!("the engine's free: title+{:#x} not hooked: {e}", FREE.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_bit_63_alone_is_mended() {
        assert_eq!(mended(0x8000_0001_3655_EAA0, true), 0x1_3655_EAA0);
        assert_eq!(mended(0x8000_0001_3655_EAA0, false), 0x8000_0001_3655_EAA0);
        // Nothing to free, or wrong in more than the one bit.
        for other in [MARK, 0xC000_0001_3655_EAA0, 0x7F80_0000_0000_0000] {
            assert_eq!(mended(other, true), other);
        }
    }
}
