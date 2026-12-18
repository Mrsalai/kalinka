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
    /// Any other, by its name here, with its arguments or the bytes of what
    /// they point at.
    Other(&'static str, Vec<u64>),
}

/// `count` things at `items` as words, the last filled up with zeros.
///
/// # Safety
/// Plain data of that count, or none.
pub unsafe fn words<T>(items: *const T, count: usize) -> Vec<u64> {
    let bytes = if items.is_null() { 0 } else { count * size_of::<T>() };
    let mut out = vec![0u64; bytes.div_ceil(8)];
    if bytes != 0 {
        // SAFETY: the caller's items; room for them.
        unsafe { std::ptr::copy_nonoverlapping(items.cast::<u8>(), out.as_mut_ptr().cast(), bytes) };
    }
    out
}

thread_local! {
    /// What each comparison under way keeps, the innermost last: a call goes
    /// to that one alone.
    static KEPT: RefCell<Vec<Vec<Call>>> = const { RefCell::new(Vec::new()) };
}
static ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn begin() {
    ON.store(true, std::sync::atomic::Ordering::Relaxed);
    KEPT.with_borrow_mut(|k| k.push(Vec::new()));
}

pub fn end() -> Vec<Call> {
    KEPT.with_borrow_mut(Vec::pop).unwrap_or_default()
}

#[inline]
pub(crate) fn made(call: impl FnOnce() -> Call) {
    if ON.load(std::sync::atomic::Ordering::Relaxed) {
        KEPT.with_borrow_mut(|k| {
            if let Some(k) = k.last_mut() {
                k.push(call());
            }
        });
    }
}
