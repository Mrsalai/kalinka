//! Shared admission for optional parallel batches and existing service pools.
//! Never wait for capacity: the caller may itself be running a scheduled task.
use std::sync::{
    LazyLock,
    atomic::{AtomicUsize, Ordering},
};

static LIMIT: LazyLock<usize> = LazyLock::new(|| {
    std::thread::available_parallelism().map_or(1, |n| n.get().saturating_sub(2).clamp(1, 8))
});
static BUSY: AtomicUsize = AtomicUsize::new(0);

pub fn enabled() -> bool {
    #[cfg(spm_native)]
    return matches!(crate::spm::MODE.as_str(), "fastflow" | "openmp");
    #[cfg(not(spm_native))]
    false
}
#[must_use]
pub struct Lease(usize, bool);

impl Drop for Lease {
    fn drop(&mut self) {
        if self.1 {
            BUSY.fetch_sub(self.0, Ordering::Relaxed);
        }
    }
}

fn reserve(n: usize) -> Option<Lease> {
    let claim = |used: usize| (n <= LIMIT.saturating_sub(used)).then(|| used + n);
    BUSY.fetch_update(Ordering::Relaxed, Ordering::Relaxed, claim)
        .ok()
        .map(|_| Lease(n, true))
}

/// A service needs at least one thread for progress even on small hosts.
/// Keep its reservation until exit, as long as the dedicated pool lives.
pub fn service(requested: usize) -> usize {
    if !enabled() {
        return requested;
    }
    if requested == 0 {
        return 0;
    }
    let slots = requested.min(LIMIT.div_ceil(4));
    let count = std::mem::ManuallyDrop::new(acquire(slots)).count();
    count.max(1)
}

pub(crate) fn acquire(max: usize) -> Lease {
    (1..=max.min(*LIMIT))
        .rev()
        .find_map(reserve)
        .unwrap_or(Lease(0, false))
}

impl Lease {
    pub fn count(&self) -> usize {
        self.0
    }
}

/// The caller drains pending jobs when no helpers are available.
pub fn helpers(n: usize) -> Lease {
    if enabled() {
        acquire(n)
    } else {
        Lease(n, false)
    }
}

pub fn background(n: usize) -> usize {
    if enabled() { n.min(2).min(*LIMIT) } else { n }
}

/// Each invocation drains an existing atomic work queue until it is empty.
pub fn drain(n: usize, work: impl Fn() + Sync) {
    if n == 0 {
        return;
    }
    #[cfg(spm_native)]
    if enabled() {
        return crate::spm::drain(n, &work);
    }
    std::thread::scope(|s| {
        for _ in 0..n {
            s.spawn(&work);
        }
    });
}
