//! The state calls the title makes on this thread's lists between two
//! points, kept to be compared with what a replacement of the function that
//! makes them would state (`LARP_NATIVE_COMPUTE=check`).

use std::cell::RefCell;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Call {
    Pipeline(u64),
    /// Root slot and address.
    Table(u32, u64),
    View(u32, u64),
    /// Root slot and values, from the first on.
    Constants(u32, Vec<u32>),
}

thread_local! {
    static KEPT: RefCell<Option<Vec<Call>>> = const { RefCell::new(None) };
}
static ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn begin() {
    ON.store(true, std::sync::atomic::Ordering::Relaxed);
    KEPT.set(Some(Vec::new()));
}

pub fn end() -> Vec<Call> {
    KEPT.take().unwrap_or_default()
}

#[inline]
pub(crate) fn made(call: impl FnOnce() -> Call) {
    if ON.load(std::sync::atomic::Ordering::Relaxed) {
        KEPT.with_borrow_mut(|k| {
            if let Some(k) = k {
                k.push(call());
            }
        });
    }
}
