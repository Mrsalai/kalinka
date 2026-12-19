//! The PC side of the engine's platform layer: what the title's resources,
//! views and lists become when they are made for D3D12 from the start
//! (`LARP_NATIVE=<level>`, off by default).
//!
//! Level 1: a buffer the title writes and the card reads gets card memory the
//! CPU maps at its creation (`crate::pieces::make_written`): the title's
//! pointer to it is the mapping, its GPU address a piece's. No lock, unlock
//! or bind has anything left to do for it.
//!
//! Level 2: also the buffers the card writes. Those the title locks as well
//! lie in the same memory; the others in the card's own
//! (`crate::pieces::make_card`), and their CPU pointer is the card's address
//! too, in a range with no memory behind it: the title has no business there,
//! and an access would show at once.
//!
//! Level 3: also the buffers the title has in the CPU's cached memory and
//! those it reads back: the PC's memory, which the card reaches over the bus.
//! What the card wrote is there when its list has run, with no copy.

pub(crate) mod address;
pub(crate) mod args;
pub(crate) mod bundles;
pub mod frameviews;
pub(crate) mod complete;
pub(crate) mod drops;
pub(crate) mod early;
pub(crate) mod needs;
pub(crate) mod ready;
pub(crate) mod tally;
pub(crate) mod wanted;
pub(crate) mod writes;
pub mod texture;
pub mod told;
pub mod view;
pub mod omm;
pub mod rt;

/// Ends a reference to `object`, if it is one.
///
/// # Safety
/// None, or an object of the console's interfaces and a reference to it that
/// is the caller's.
pub unsafe fn let_go(object: usize) {
    if object != 0 {
        // SAFETY: the caller's object.
        unsafe { crate::object::let_go(object as crate::object::This) };
    }
}

/// The function of the layer's behind the method at byte `at` of `object`, a
/// list, a queue, the device, a resource or a fence of ours: for the engine's functions that are ours, which
/// have no need of the console's interface to reach the layer. Of any other
/// object, such as a test's list, what its table says.
///
/// # Safety
/// An object that begins with its function table, with a method there.
#[inline]
pub unsafe fn method(object: usize, at: usize) -> usize {
    // SAFETY: the caller's object.
    unsafe {
        let table = (object as *const *const *const ()).read();
        let own = crate::list::own_method(table, at / 8)
            .or_else(|| crate::queue::own_method(table, at / 8))
            .or_else(|| crate::device::own_method(table, at / 8))
            .or_else(|| crate::resource::own_method(table, at / 8))
            .or_else(|| crate::fence::own_method(table, at / 8));
        match own {
            Some(own) => crate::callmap::behind(own as usize),
            None => table.add(at / 8).read() as usize,
        }
    }
}

/// What the engine's dispatches become.
pub mod compute {
    pub use crate::list::thin::packet::{Packet, Run};
}

/// What the engine's draws become.
pub mod graphics {
    pub use crate::list::thin::packet::{Draw, Fixed, Packet};
}

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

/// Whether what binds still do is counted ([`ready`]): the views' makers are
/// asked for then.
pub fn counts_readiness() -> bool {
    ready::on()
}

pub fn level() -> u32 {
    static LEVEL: OnceLock<u32> = OnceLock::new();
    *LEVEL.get_or_init(|| std::env::var("LARP_NATIVE").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0))
}

/// Where a buffer lies that gets memory of its own.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place {
    /// In card memory the CPU maps.
    Mapped,
    /// In the card's alone.
    Card,
    /// In the PC's, cached by the CPU.
    Cached,
}

/// By the title's flags: `bind` says whether the card writes it, `mem_flags`
/// whether the CPU has it cached (bits 0-1, over 1), reads it back (bit 4) or
/// locks it (bit 3). `None`: as before.
pub fn place(bind: u16, mem_flags: u8, level: u32) -> Option<Place> {
    if level == 0 {
        return None;
    }
    if mem_flags & 3 > 1 || mem_flags & 0x10 != 0 {
        return (level > 2).then_some(Place::Cached);
    }
    let card_writes = bind & 0x80 != 0 || bind == 0x104 || bind == 0x108;
    match (card_writes, mem_flags & 8 != 0) {
        (false, _) => Some(Place::Mapped),
        (true, _) if level < 2 => None,
        (true, true) => Some(Place::Mapped),
        (true, false) => Some(Place::Card),
    }
}

/// Whose memory a buffer was made in.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Memory {
    /// Ours.
    Native,
    /// The streaming arena's, with a piece for the card.
    Streamed,
    /// The pool the passes of a frame share.
    Pool,
    WriteCombined,
    Coherent,
    Other,
}

/// Buffers made and their bytes, by memory, bind, flags and whether the
/// memory is the title's own.
static MADE: Mutex<BTreeMap<(Memory, u16, u8, bool), [u64; 2]>> = Mutex::new(BTreeMap::new());

/// The title made a buffer of `size` bytes at `memory`.
pub fn made(memory: usize, bind: u16, mem_flags: u8, own: bool, size: u64) {
    if level() == 0 {
        return;
    }
    let of = if crate::pieces::written_address(memory).is_some() || crate::pieces::holds(memory as u64, 1) {
        Memory::Native
    } else if crate::pager::in_arena(memory, 1) {
        Memory::Streamed
    } else if crate::regions::pool_at(memory).is_some() {
        Memory::Pool
    } else if crate::regions::in_wc_heap(memory, 0) {
        Memory::WriteCombined
    } else if crate::regions::in_coherent(memory, 0) {
        Memory::Coherent
    } else {
        Memory::Other
    };
    let mut made = MADE.lock().unwrap_or_else(|e| e.into_inner());
    let e = made.entry((of, bind, mem_flags & 0x1B, own)).or_default();
    (e[0], e[1]) = (e[0] + 1, e[1] + size);
}

/// Asks of the card for memory by the CPU's pointer to a native buffer: a
/// place of the title that still takes one for the other.
static BY_POINTER: AtomicU64 = AtomicU64::new(0);

#[cold]
pub(crate) fn asked_by_pointer(address: u64, by: &'static std::panic::Location<'static>) {
    static SAID: Mutex<Vec<(u32, usize)>> = Mutex::new(Vec::new());
    BY_POINTER.fetch_add(1, Relaxed);
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    let here = (by.line(), by.file().as_ptr() as usize);
    if said.len() < 32 && !said.contains(&here) {
        said.push(here);
        tracing::warn!("native: the card is given the CPU's pointer {address:#x} to a buffer ({by}; said once for each place)");
    }
}

/// Called with the frame line, says it every thirty seconds.
pub(crate) fn report() {
    drops::report();
    ready::report();
    complete::report();
    writes::report();
    bundles::report();
    early::report();
    needs::report();
    args::report();
    frameviews::report();
    view::report();
    texture::report();
    rt::report();
    crate::rt::counted::report();
    crate::faults::report();
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    if level() == 0 {
        return;
    }
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.is_some_and(|l| l.elapsed().as_secs() < 30) {
        return;
    }
    *last = Some(std::time::Instant::now());
    let made = MADE.lock().unwrap_or_else(|e| e.into_inner());
    let mut rows: Vec<_> = made.iter().collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.1[1]));
    let line = |native: bool| -> String {
        let of = rows.iter().filter(|r| (r.0.0 <= Memory::Streamed) == native).take(16);
        of.map(|((memory, bind, f, own), [n, b])| {
            let own = if *own { "" } else { " given" };
            format!(" [{memory:?} {bind:#x} cpu {} gpu {}{own}: {n}, {:.1} MB]", f & 3, f >> 3, *b as f64 / 1e6)
        })
        .collect()
    };
    tracing::info!(
        "native buffers made since the start:{}; others:{}; asked by the CPU's pointer {}",
        line(true),
        line(false),
        BY_POINTER.load(Relaxed)
    );
}

#[cfg(test)]
mod tests {
    use super::{Place, place};

    /// The title's own flags, as one run made them.
    #[test]
    fn a_buffer_lies_where_its_writers_and_readers_want_it() {
        for (bind, flags) in [(0x8, 0x9), (0x8, 0x0), (0x9, 0x9), (0x4, 0x9), (0x1, 0x0)] {
            assert_eq!(place(bind, flags, 1), Some(Place::Mapped), "{bind:#x} {flags:#x}");
        }
        for (bind, flags) in [(0x88, 0x1), (0x188, 0x1), (0x108, 0x1), (0x104, 0x0)] {
            assert_eq!((place(bind, flags, 1), place(bind, flags, 2)), (None, Some(Place::Card)), "{bind:#x} {flags:#x}");
        }
        assert_eq!(place(0x188, 0x9, 2), Some(Place::Mapped), "the title locks it too");
        // Read back, and in the CPU's cached memory.
        for (bind, flags) in [(0x300, 0x12), (0x88, 0x11), (0x8, 0xB), (0x9, 0xA)] {
            assert_eq!((place(bind, flags, 2), place(bind, flags, 3)), (None, Some(Place::Cached)), "{bind:#x} {flags:#x}");
        }
        assert_eq!(place(0x8, 0x9, 0), None, "off");
    }
}
