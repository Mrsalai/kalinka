//! The PC side of the engine's platform layer: what the title's resources,
//! views and lists become when they are made for D3D12 from the start
//! (`LARP_NATIVE=<level>`, off by default).
//!
//! Level 1: a buffer the title writes and the card reads gets card memory the
//! CPU maps at its creation (`crate::pieces::make_written`): the title's
//! pointer to it is the mapping, its GPU address a piece's. No lock, unlock
//! or bind has anything left to do for it.

pub(crate) mod address;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

pub fn level() -> u32 {
    static LEVEL: OnceLock<u32> = OnceLock::new();
    *LEVEL.get_or_init(|| std::env::var("LARP_NATIVE").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0))
}

/// Whether a buffer of these flags that gets memory of its own is written by
/// the title and only read by the card: no bind the card writes by, and no
/// kind of memory the CPU reads back from.
pub fn written(bind: u16, mem_flags: u8) -> bool {
    bind & 0x80 == 0 && bind != 0x104 && bind != 0x108 && mem_flags & 3 <= 1 && mem_flags >> 3 & 2 == 0
}

/// Buffers made and their bytes, by bind, flags, whether the memory is the
/// title's own, and whether they are native.
static MADE: Mutex<BTreeMap<(bool, u16, u8, bool), [u64; 2]>> = Mutex::new(BTreeMap::new());

pub fn made(native: bool, bind: u16, mem_flags: u8, own: bool, size: u64) {
    if level() != 0 {
        let mut made = MADE.lock().unwrap_or_else(|e| e.into_inner());
        let e = made.entry((native, bind, mem_flags & 0x1B, own)).or_default();
        (e[0], e[1]) = (e[0] + 1, e[1] + size);
    }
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
        let of = rows.iter().filter(|r| r.0.0 == native).take(14);
        of.map(|((_, bind, f, own), [n, b])| {
            let own = if *own { "" } else { " given" };
            format!(" [{bind:#x} cpu {} gpu {}{own}: {n}, {:.1} MB]", f & 3, f >> 3, *b as f64 / 1e6)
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
    use super::written;

    /// The title's own flags, as one run made them.
    #[test]
    fn only_what_the_cpu_writes_and_the_card_reads() {
        for (bind, flags) in [(0x8, 0x9), (0x8, 0x0), (0x9, 0x9), (0x4, 0x9), (0x1, 0x0)] {
            assert!(written(bind, flags), "{bind:#x} {flags:#x}");
        }
        // Written by the card; read back; in the CPU's cached memory.
        for (bind, flags) in [(0x88, 0x1), (0x188, 0x9), (0x108, 0x1), (0x104, 0x0), (0x8, 0x12), (0x8, 0xB)] {
            assert!(!written(bind, flags), "{bind:#x} {flags:#x}");
        }
    }
}
