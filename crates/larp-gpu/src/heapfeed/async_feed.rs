//! Only one large transfer outstanding. Under WRITE_ORDER later overlapping
//! stores wait, while disjoint stores and the next CPU snapshot can proceed.
//! The worker never takes the feed lock or WRITE_ORDER.
use std::sync::{
    Condvar, Mutex, OnceLock,
    atomic::{AtomicU64, Ordering::Relaxed},
    mpsc,
};
const MAX: usize = 16 << 20;
struct Job {
    bytes: Vec<u8>,
    dest: usize,
    epoch: u64,
}
struct State {
    pending: Option<(usize, usize)>,
    spare: Vec<u8>,
}
static STATE: Mutex<State> = Mutex::new(State {
    pending: None,
    spare: Vec::new(),
});
static DONE: Condvar = Condvar::new();
static BYTES: AtomicU64 = AtomicU64::new(0);
static WAITS: AtomicU64 = AtomicU64::new(0);
static READY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn threshold() -> usize {
    static T: OnceLock<usize> = OnceLock::new();
    *T.get_or_init(|| {
        std::env::var("LARP_FEED_ASYNC_KB")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|n| (256..=16384).contains(n))
            .map_or(0, |n| n * 1024)
    })
}
fn sender() -> Option<&'static mpsc::SyncSender<Job>> {
    static TX: OnceLock<Option<mpsc::SyncSender<Job>>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<Job>(1);
        std::thread::Builder::new()
            .name("ridge-feed".into())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    finish(job);
                }
            })
            .ok()?;
        Some(tx)
    })
    .as_ref()
}
fn finish(job: Job) {
    // SAFETY: checked against the permanent FED mapping before enqueue.
    // WRITE_ORDER excludes competing stores until pending is cleared.
    unsafe {
        std::ptr::copy_nonoverlapping(job.bytes.as_ptr(), job.dest as *mut u8, job.bytes.len());
    }
    super::direct::written(job.epoch, 1);
    BYTES.fetch_add(job.bytes.len() as u64, Relaxed);
    let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    s.spare = job.bytes;
    s.pending = None;
    READY.store(false, std::sync::atomic::Ordering::Release);
    drop(s);
    DONE.notify_all();
}
fn overlaps(a: usize, n: usize, b: usize, m: usize) -> bool {
    a < b.saturating_add(m) && b < a.saturating_add(n)
}
/// Called only under WRITE_ORDER, with one pre-reserved epoch credit.
pub(super) fn enqueue(src: usize, dst: *mut u8, len: usize, epoch: u64) -> bool {
    let threshold = threshold();
    if threshold == 0 {
        return false;
    }
    let dest = dst as usize;
    let large = len >= threshold && len <= MAX;
    if !large && !READY.load(std::sync::atomic::Ordering::Acquire) {
        return false;
    }
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if state
        .pending
        .is_some_and(|(b, m)| overlaps(dest, len, b, m))
    {
        WAITS.fetch_add(1, Relaxed);
        state = DONE
            .wait_while(state, |s| s.pending.is_some())
            .unwrap_or_else(|e| e.into_inner());
    }
    if !large || state.pending.is_some() {
        return false;
    }
    let Some(shadow) = super::FED.get() else {
        return false;
    };
    let Some(base) = shadow.fed_mapping() else {
        return false;
    };
    if !dest
        .checked_sub(base as usize)
        .and_then(|o| o.checked_add(len))
        .is_some_and(|end| end as u64 <= shadow.span().1)
    {
        return false;
    }
    let Some(tx) = sender() else { return false };
    let mut bytes = std::mem::take(&mut state.spare);
    if bytes.try_reserve(len.saturating_sub(bytes.len())).is_err() {
        return false;
    }
    bytes.resize(len, 0);
    // Source lifetime ends when the announcement returns. Own its bytes now.
    super::take(src, bytes.as_mut_ptr(), len);
    state.pending = Some((dest, len));
    READY.store(true, std::sync::atomic::Ordering::Release);
    drop(state);
    if let Err(e) = tx.send(Job { bytes, dest, epoch }) {
        finish(e.0)
    }
    true
}
pub(super) fn line() {
    let bytes = BYTES.swap(0, Relaxed);
    let waits = WAITS.swap(0, Relaxed);
    if bytes > 0 || waits > 0 {
        tracing::info!(bytes, waits, "ridge async feed");
    }
}
#[test]
fn partial_containment_and_adjacency() {
    for a in 0..16 {
        for b in 0..16 {
            for n in 1..16 {
                for m in 1..16 {
                    assert_eq!(
                        overlaps(a, n, b, m),
                        (a..a + n).any(|p| (b..b + m).contains(&p))
                    );
                }
            }
        }
    }
}

#[test]
#[ignore = "isolated epoch and async feed state"]
fn ridge_feed_epoch() {
    let n = 1 << 20;
    let mut dst = vec![0u8; n];
    let mut src = vec![0u8; n];
    for pass in 1..=64u8 {
        src.fill(pass);
        let epoch = super::direct::writing(1);
        let mut s = STATE.lock().unwrap();
        let mut bytes = std::mem::take(&mut s.spare);
        bytes.resize(n, 0);
        super::take(src.as_ptr() as usize, bytes.as_mut_ptr(), n);
        src.fill(0);
        let dest = dst.as_mut_ptr() as usize;
        s.pending = Some((dest, n));
        READY.store(true, std::sync::atomic::Ordering::Release);
        drop(s);
        sender()
            .unwrap()
            .send(Job { bytes, dest, epoch })
            .ok()
            .unwrap();
        if pass % 2 == 0 {
            assert!(!enqueue(0, dst[16..].as_mut_ptr(), 8, epoch));
        }
        super::direct::wait_written(epoch);
        assert!(dst.iter().all(|v| *v == pass));
    }
}

#[test]
#[ignore = "isolated D3D12 device and async feed state"]
fn ridge_upload_hw() {
    use std::time::Instant;
    let host = crate::host::offline_host().unwrap();
    let tx = sender().unwrap();
    for n in [256usize << 10, 1 << 20, 4 << 20, 8 << 20] {
        let (_resource, dst) = host
            .card_mapped_buffer_as(crate::hostmem::Pool::Copies, n as u64, true)
            .unwrap();
        assert!(!dst.is_null());
        let src = vec![0x67u8; n];
        let mut times = [Vec::new(), Vec::new(), Vec::new()];
        for pass in 0..52 {
            for mode in [pass % 2, 1 - pass % 2] {
                let start = Instant::now();
                let epoch = super::direct::writing(1);
                if mode == 0 {
                    super::take(src.as_ptr() as usize, dst, n);
                    super::direct::written(epoch, 1);
                } else {
                    let mut state = STATE.lock().unwrap();
                    let mut bytes = std::mem::take(&mut state.spare);
                    bytes.resize(n, 0);
                    super::take(src.as_ptr() as usize, bytes.as_mut_ptr(), n);
                    let dest = dst as usize;
                    state.pending = Some((dest, n));
                    READY.store(true, std::sync::atomic::Ordering::Release);
                    drop(state);
                    tx.send(Job { bytes, dest, epoch }).ok().unwrap();
                }
                let submit = start.elapsed().as_nanos();
                super::direct::wait_written(epoch);
                let elapsed = start.elapsed().as_nanos();
                if pass >= 4 {
                    times[mode].push(submit);
                    if mode == 1 {
                        times[2].push(elapsed)
                    }
                }
            }
        }
        for u in &mut times {
            u.sort_unstable()
        }
        eprintln!(
            "ridge transfer bytes={n} direct_ns={} snapshot_ns={} complete_ns={}",
            times[0][24], times[1][24], times[2][24]
        );
    }
}
