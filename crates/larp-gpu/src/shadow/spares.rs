//! Cache only committed GPU_UPLOAD copies, never placed heaps or live Shadows.
//! The last Arc (including submissions and upload work) has gone at Shadow::drop.
//! A new owner gets new hazard marks and an obligatory full first upload.
use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicU64, Ordering::Relaxed},
};
use windows::Win32::Graphics::Direct3D12::ID3D12Resource;
const CAP: u64 = 64 << 20;
const PER_CLASS: usize = 32;
struct Entry {
    bytes: u64,
    buffer: ID3D12Resource,
    mapped: usize,
}
static FREE: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
static HITS: AtomicU64 = AtomicU64::new(0);
static MISSES: AtomicU64 = AtomicU64::new(0);
fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_COPY_SPARES").as_deref() == Ok("1"))
}
fn fits(bytes: u64, total: u64, class: usize) -> bool {
    bytes > 0 && bytes <= 8 << 20 && total <= CAP - bytes && class < PER_CLASS
}
pub(super) fn take(bytes: u64) -> Option<(ID3D12Resource, *mut u8)> {
    if !enabled() || !fits(bytes, 0, 0) {
        return None;
    }
    let mut free = FREE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(i) = free.iter().rposition(|v| v.bytes == bytes) else {
        MISSES.fetch_add(1, Relaxed);
        return None;
    };
    let v = free.swap_remove(i);
    HITS.fetch_add(1, Relaxed);
    Some((v.buffer, v.mapped as *mut u8))
}
pub(super) fn put(bytes: u64, buffer: &ID3D12Resource, mapped: usize) {
    if !enabled() || !fits(bytes, 0, 0) || mapped == 0 {
        return;
    }
    let mut free = FREE.lock().unwrap_or_else(|e| e.into_inner());
    let total = free.iter().map(|x| x.bytes).sum();
    let count = free.iter().filter(|x| x.bytes == bytes).count();
    if fits(bytes, total, count) {
        free.push(Entry {
            bytes,
            buffer: buffer.clone(),
            mapped,
        });
    }
}
pub(super) fn line() {
    let hits = HITS.swap(0, Relaxed);
    let misses = MISSES.swap(0, Relaxed);
    if hits + misses > 0 {
        let bytes: u64 = FREE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|v| v.bytes)
            .sum();
        tracing::info!(hits, misses, bytes, "ridge object pool");
    }
}
#[test]
fn bounded_by_class_and_resident_bytes() {
    assert!(fits(65536, CAP - 65536, 31));
    assert!(!fits(65536, CAP - 65535, 0));
    assert!(!fits(65536, 0, 32));
    assert!(!fits(u64::MAX, 0, 0));
}

#[test]
#[ignore = "isolated D3D12 device and LARP_COPY_SPARES=1"]
fn ridge_mapped_pool_hw() {
    use std::time::Instant;
    assert!(enabled());
    let host = crate::host::offline_host().unwrap();
    assert!(host.card_mapped_supported());
    for bytes in [65536u64, 262144, 1048576] {
        let fresh = || {
            host.card_mapped_buffer_as(crate::hostmem::Pool::Copies, bytes, true)
                .unwrap()
        };
        let (b, p) = fresh();
        assert!(!p.is_null());
        put(bytes, &b, p as usize);
        drop(b);
        let mut us = [Vec::new(), Vec::new()];
        for pass in 0..12 {
            for mode in [pass % 2, 1 - pass % 2] {
                let t = Instant::now();
                for _ in 0..64 {
                    if mode == 0 {
                        let (buffer, address) = fresh();
                        assert!(!address.is_null());
                        drop(buffer);
                    } else {
                        let (buffer, address) = take(bytes).unwrap();
                        assert_eq!(address, p);
                        put(bytes, &buffer, address as usize);
                    }
                }
                us[mode].push(t.elapsed().as_nanos() / 64);
            }
        }
        for u in &mut us {
            u.sort_unstable()
        }
        eprintln!(
            "ridge mapped bytes={bytes} fresh_ns={} reused_ns={}",
            us[0][6], us[1][6]
        );
    }
}
