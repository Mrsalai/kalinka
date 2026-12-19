//! The change of render targets in the engine's draw state `00032520`: the
//! layouts each bound view is to be in, asked of the engine's own record
//! (`crate::copies::request`), the barriers that came of it, and the views
//! set on the list.

use larp_hle::listcalls;

use crate::compute::{SEND_BARRIERS, engine, get, list_of, method, put};
use crate::copies::{COLOURS, COUNT, DEPTH, request};
use crate::drawstate::Out;

/// The bits of a context that say its targets changed: how they are used,
/// and which they are.
pub(crate) const CHANGED: u64 = 0x50_0000;
pub(crate) const OTHERS: u64 = 0x40_0000;

const COLOUR_LAYOUT: u16 = 0x10E;

/// The layout of a depth view, by its flags (0x20: depth, 0x40: stencil is
/// only read) and whether the draws also read it.
fn depth_layout(flags: u8, read: u8) -> u16 {
    if flags >> 6 & 1 & read != 0 {
        return 0x113;
    }
    0x100 + match (flags >> 5 & 3, read != 0) {
        (0, false) => 0xF,
        (0 | 1, true) => 0x14,
        (3, _) => 0x10,
        (1, false) => 0x11,
        _ => 0x12,
    }
}

/// The targets bound in `context` from here on.
pub(crate) unsafe fn set(context: usize, bits: u64, out: &mut Out) {
    let live = out.noted.is_none();
    // SAFETY: this thread's context, its views, and the list's method.
    unsafe {
        let count = get::<u32>(context + COUNT);
        let mut handles = [0u64; 8];
        for (i, handle) in handles.iter_mut().enumerate().take(count as usize) {
            let view = get::<usize>(context + COLOURS + 8 * i);
            if view == 0 {
                break;
            }
            *handle = get(view + 0x20);
            if live {
                request(context, view, COLOUR_LAYOUT);
            }
        }
        let view = get::<usize>(context + DEPTH);
        let depth = (view != 0).then(|| get::<u64>(view + 0x20));
        if live && view != 0 {
            request(context, view, depth_layout(get(view + 0x12), get(context + 0x1_2688)));
        }
        if live {
            let barriers: extern "system" fn(usize) -> u64 = std::mem::transmute(engine(SEND_BARRIERS));
            barriers(context + 0x1_2780);
        }
        if bits & OTHERS != 0 {
            match &mut out.noted {
                Some(n) => n.push(listcalls::targets(count, handles.as_ptr(), 0, depth.unwrap_or(0))),
                None => {
                    let list = list_of(context);
                    let depth = depth.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
                    method!(list, 0x190, u32, *const u64, i32, *const u64)(list, count, handles.as_ptr(), 0, depth);
                }
            }
        }
        put(context + 0x1_23EE, get::<u16>(context + 0x1_236E));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_depth_view_is_in_the_layout_of_its_use() {
        let all = |read| [0u8, 0x20, 0x40, 0x60].map(|flags| depth_layout(flags, read));
        assert_eq!(all(0), [0x10F, 0x111, 0x112, 0x110]);
        assert_eq!(all(1), [0x114, 0x114, 0x113, 0x113]);
    }
}
