//! The engine's ray tracing functions, at the place where what they are given
//! is the engine's own and not the console builder's yet (`LARP_NATIVE=1`).
//!
//! `00075480` makes the description of a structure from a list of the
//! engine's geometries. On the console it turns their vertex and index
//! buffers from where the CPU has them into where the GPU does, for the one
//! pool in which the two differ. With native buffers they differ for more
//! (`larp_gpu::pieces::make_written`), so the list it gets names the card's
//! addresses already.

use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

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

/// Places the hook. Call before the title runs.
pub fn install(hash: &str, base: usize) {
    if larp_hle::native::level() == 0 {
        return;
    }
    if !hash.eq_ignore_ascii_case(crate::flush::BUILD) {
        tracing::warn!("native: another build, ray tracing's functions are as they were");
        return;
    }
    // push r15, r14, r13, r12, rsi, rdi, rbp, rbx
    const ENTRY: [u8; 12] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53];
    // SAFETY: an offset of this exact image, whose bytes are compared first;
    // no title code runs yet.
    match unsafe { larp_loader::detour(base + DESCRIBE, &ENTRY, &[], describe as *const () as usize, &ORIGINAL) } {
        Ok(()) => tracing::info!("native: title+{DESCRIBE:#x} is given the card's addresses"),
        Err(e) => tracing::error!("native: title+{DESCRIBE:#x} not hooked: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_triangles_of_native_buffers_are_moved() {
        let address = |p: u64| (p >= 100 && p < 200).then(|| p + 1000);
        let (plain, boxes) = ([1, 5, 6, 0, 0, 9], [0, 150, 150, 0, 0, 0]);
        assert_eq!(on_the_card(&[plain, boxes], address), None);
        let native = [0xFF, 150, 7, 3, 4, 5];
        assert_eq!(on_the_card(&[plain, native], address), Some(vec![plain, [0xFF, 1150, 7, 3, 4, 5]]));
    }
}
