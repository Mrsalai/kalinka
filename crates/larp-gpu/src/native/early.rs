//! Views made when the engine makes them (`LARP_NATIVE_EARLY=1`): the host view a
//! bind goes by (`crate::descriptor::stage`) is there before the first table is
//! filled with it, so the fill has its number and no bind makes one.
//!
//! The engine's makers end in the device's methods (`00164EE0` and `0501F530`
//! for textures, `04EC5BB0` for buffers from files, `04ECC800` and `04ECC510` for
//! streamed ones), and those in a record written into a descriptor's slot. Right
//! behind that, or behind the making of the slot's own host view where that waits
//! for something, is the place:
//! - a view of a texture whose host texture is there: at its record;
//! - of one that has none yet: when it gets one (`crate::descriptor`
//!   `make_waiting`, ahead of the next submission);
//! - of a streamed texture: when its new levels are on their way and its slot is
//!   made again (`remake_batch`), as before that it would show the old ones.
//!
//! Left to a bind are a texture nothing has used before (its first use makes it:
//! `crate::native::texture` makes the engine's own at their creation) and views of
//! per-frame memory, which their maker or the fill knows by address.
//! `LARP_NATIVE_READY=1` counts what is still made late, and by whom.

use std::sync::OnceLock;

use crate::descriptor::{DecodedRecord, View, stage};

#[inline]
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = super::args::mode() != super::args::Mode::Off && std::env::var("LARP_NATIVE_EARLY").is_ok_and(|v| v.trim() == "1");
        if on {
            tracing::info!("native views: made with the engine's, not at a bind");
        }
        on
    })
}

// Views looked at; made here; that wait for their texture.
super::tally::tally!(COUNTS, add, 3);

/// Whether a view can be made now.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Now {
    Make,
    /// It gets its texture later, and is looked at then.
    Waits,
    /// Known by its address, or nothing a bind makes a view of.
    No,
}

fn now(view: &View, heap: impl Fn(u64, u64) -> bool, waits: impl Fn(usize) -> bool) -> Now {
    if crate::descriptor::host::buffer_range(view).is_some_and(|(at, len)| heap(at, len)) {
        return Now::No;
    }
    match view {
        View::Shader(resource, _) | View::Unordered(resource, ..) => {
            if *resource != 0 && waits(*resource) { Now::Waits } else { Now::Make }
        }
        View::Placed(..) => Now::Make,
        _ => Now::No,
    }
}

/// The record at `handle`, of a view, is written, or its slot's host view is
/// made. Not with a lock of the descriptors held.
#[inline]
pub(crate) fn made(handle: u64) {
    if on() && handle != 0 {
        make(handle);
    }
}

fn make(handle: u64) {
    let Some(DecodedRecord::Staged(r)) = crate::descriptor::record_from_words(crate::descriptor::record_words(handle)) else { return };
    if stage::carried_bytes(&r).is_some() || stage::quick(&r).is_some() {
        return;
    }
    let Some(view) = crate::descriptor::view_of_record(&r) else { return };
    add(0, 1);
    match now(&view, crate::heapfeed::holds, |r| crate::resource::host_waits(r as crate::object::This)) {
        Now::Make => {
            if stage::make_for_all(&r) {
                add(1, 1);
            }
        }
        Now::Waits => add(2, 1),
        Now::No => {}
    }
}

/// Called with the frame line, says it every thirty seconds.
pub(crate) fn report() {
    static LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    if !on() {
        return;
    }
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.is_some_and(|l| l.elapsed().as_secs() < 30) {
        return;
    }
    *last = Some(std::time::Instant::now());
    let [looked, made, wait] = COUNTS.each_ref().map(super::tally::take);
    tracing::info!("native views made with the engine's: {made} of {looked}; {wait} wait for their texture");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_view_is_made_once_there_is_something_to_show() {
        let none = |_: u64, _: u64| false;
        assert_eq!(now(&View::Shader(64, None), none, |_| true), Now::Waits);
        assert_eq!(now(&View::Unordered(64, 0, None), none, |_| true), Now::Waits);
        assert_eq!(now(&View::Shader(64, None), none, |r| r != 64), Now::Make);
        assert_eq!(now(&View::Shader(0, None), none, |_| true), Now::Make, "a view of nothing waits for nothing");
        assert_eq!(now(&View::Constant(64, 64), none, |_| false), Now::No);
        let mut desc = [0u32; 16];
        (desc[0], desc[1], desc[6], desc[10]) = (0x2A, 1, 16, 0x5AAF_0000);
        let placed = View::Placed(false, [1, 0, 0, 0, 64, 0, 1, 1, 0, 1, 0, 1, 0, 0], desc);
        assert!(crate::descriptor::host::buffer_range(&placed).is_some());
        assert_eq!(now(&placed, |_, _| true, |_| false), Now::No, "per-frame memory");
        assert_eq!(now(&placed, none, |_| false), Now::Make);
    }
}
