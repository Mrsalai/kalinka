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

/// Render targets set: `count` handles, or the first of views 128 bytes
/// apart, and the depth view's (0: none).
///
/// # Safety
/// `count` handles at `handles` (one with `one_range`), or null.
pub unsafe fn targets(count: u32, handles: *const u64, one_range: i32, depth: u64) -> Call {
    let count = if handles.is_null() { 0 } else { count.min(8) as usize };
    let mut out = vec![count as u64, depth];
    // SAFETY: the caller's handles.
    out.extend((0..count).map(|i| unsafe { if one_range != 0 { *handles + 128 * i as u64 } else { *handles.add(i) } }));
    Call::Other("targets", out)
}

pub fn clear_rtv(handle: u64, colour: [f32; 4], rects: u32) -> Call {
    let [r, g, b, a] = colour.map(|c| u64::from(c.to_bits()));
    Call::Other("clear_rtv", vec![handle, r, g, b, a, u64::from(rects)])
}

pub fn clear_dsv(handle: u64, flags: u32, depth: f32, stencil: u8, rects: u32) -> Call {
    Call::Other("clear_dsv", vec![handle, u64::from(flags), u64::from(depth.to_bits()), u64::from(stencil), u64::from(rects)])
}

/// A copy between two `D3D12_TEXTURE_COPY_LOCATION`, of which only what
/// their kind uses is kept: a subresource, or a footprint (1).
///
/// # Safety
/// Two such locations and a box, or null for none.
pub unsafe fn copy_texture(dst: *const [u64; 6], at: [u32; 3], src: *const [u64; 6], source_box: *const [u32; 6]) -> Call {
    // SAFETY: the caller's locations, each at least 24 bytes, 48 with a footprint.
    let location = |l: *const [u64; 6]| unsafe {
        let l = l.cast::<u64>();
        let kind = *l.add(1) as u32;
        let mut out = vec![*l, u64::from(kind)];
        if kind == 1 { out.extend([*l.add(2), *l.add(3), *l.add(4), u64::from(*l.add(5) as u32)]) } else { out.push(u64::from(*l.add(2) as u32)) }
        out
    };
    let mut out = location(dst);
    out.extend(at.map(u64::from));
    out.extend(location(src));
    // SAFETY: the caller's box.
    out.extend(unsafe { words(source_box, usize::from(!source_box.is_null())) });
    Call::Other("copy_texture", out)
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
