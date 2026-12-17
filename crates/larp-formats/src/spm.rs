use std::ffi::c_void;
use std::sync::LazyLock;

pub(crate) static MODE: LazyLock<String> =
    LazyLock::new(|| std::env::var("VODKA_SPM").unwrap_or_default());

unsafe extern "C" {
    fn spm_bands(count: i32, job: extern "C" fn(*mut c_void, i32), ctx: *mut c_void, fast: i32);
}

#[repr(align(64))]
struct Slot<F>(Option<F>, std::thread::Result<()>);

extern "C" fn execute<F: FnOnce() + Send>(ctx: *mut c_void, index: i32) {
    // SAFETY: Each index is issued once, with disjoint output slices. No unwind across C.
    let slot = unsafe { &mut *ctx.cast::<Slot<F>>().add(index as usize) };
    slot.1 = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| slot.0.take().unwrap()()));
}

fn dispatch<F: FnOnce() + Send>(jobs: impl ExactSizeIterator<Item = F>) {
    let count = jobs.len();
    assert!((1..=8).contains(&count));
    let mut slots = jobs.map(|job| Slot(Some(job), Ok(())));
    let mut batch: [_; 8] = std::array::from_fn(|_| slots.next().unwrap_or(Slot(None, Ok(()))));
    // SAFETY: Both backends join before returning. Stack storage stays live through the barrier.
    unsafe {
        spm_bands(
            count as i32,
            execute::<F>,
            batch.as_mut_ptr().cast(),
            i32::from(*MODE == "fastflow"),
        )
    };
    for Slot(_, result) in batch {
        if let Err(payload) = result {
            std::panic::resume_unwind(payload);
        }
    }
}

use std::sync::Mutex;

// The FastFlow pool accepts one synchronous batch at a time.
static ACTIVE: Mutex<()> = Mutex::new(());

pub(super) fn texture(jobs: impl ExactSizeIterator<Item = impl FnOnce() + Send>) {
    let count = jobs.len();
    let Ok(_guard) = ACTIVE.try_lock() else {
        return jobs.for_each(|job| job());
    };
    timed(count, |_| dispatch(jobs));
}

pub(crate) fn drain(n: usize, work: &(impl Fn() + Sync)) {
    admitted(n, |count| {
        if count < 2 {
            work()
        } else {
            dispatch((0..count).map(|_| work))
        }
    });
}

fn admitted(n: usize, run: impl FnOnce(usize)) {
    if n < 2 {
        return run(1);
    }
    let Ok(_guard) = ACTIVE.try_lock() else {
        return run(1);
    };
    let lease = crate::runtime::acquire(n);
    timed(lease.count().max(1), run);
}

fn timed(n: usize, run: impl FnOnce(usize)) {
    static TRACE: LazyLock<bool> = LazyLock::new(|| std::env::var_os("VODKA_SPM_TRACE").is_some());
    let start = TRACE.then(std::time::Instant::now);
    run(n);
    if let Some(t) = start {
        eprintln!("SPM {}: {n} workers, {:?}", *MODE, t.elapsed());
    }
}
