//! Narrow owning Rust facade over the same C++ FrameBuffer used in replay.
use std::{ffi::{c_int, c_void}, ptr::NonNull};
unsafe extern "C" {
    fn fs_create(hz: f64, base: f64, extra: f64, capacity: usize) -> *mut c_void;
    fn fs_destroy(core: *mut c_void);
    fn fs_push(core: *mut c_void, id: u64, content: f64, ready: f64, real: c_int) -> c_int;
    fn fs_present(core: *mut c_void, deadline: f64, cutoff: f64, out: *mut u64) -> c_int;
}

// One owner on the presentation worker; no API can alias the C++ mutable state.
pub(crate) struct Core(NonNull<c_void>);
impl Core {
    pub(crate) fn new(hz: f64, base: f64, extra: f64, capacity: usize) -> Result<Self, String> {
        // SAFETY: value-only ABI; returned allocation belongs to this owner.
        NonNull::new(unsafe { fs_create(hz, base, extra, capacity) })
            .map(Self).ok_or_else(|| "invalid scheduler configuration or allocation failure".into())
    }
    pub(crate) fn push(&mut self, id: u64, content: f64, ready: f64, real: bool) -> bool {
        // SAFETY: unique live owner, primitive value arguments.
        unsafe { fs_push(self.0.as_ptr(), id, content, ready, i32::from(real)) == 1 }
    }
    pub(crate) fn present(&mut self, deadline: f64, cutoff: f64) -> Result<Option<u64>, String> {
        let mut id = 0;
        // SAFETY: valid owner and aligned writable output for this call.
        match unsafe { fs_present(self.0.as_ptr(), deadline, cutoff, &mut id) } {
            0 => Ok(None), 1 => Ok(Some(id)), _ => Err("scheduler rejected nonmonotonic/invalid presentation time".into()),
        }
    }
}
impl Drop for Core {
    fn drop(&mut self) { unsafe { fs_destroy(self.0.as_ptr()); } }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn real_cpp_buffer_is_driven_through_rust() {
        let mut c = Core::new(60.0, 0.0, 0.0, 4).unwrap();
        assert!(c.push(1, 0.0, 8.0, false));
        assert!(c.push(2, 0.0, 8.0, true));
        assert_eq!(c.present(0.0, 0.0).unwrap(), None);
        assert_eq!(c.present(10.0, 10.0).unwrap(), Some(2));
        assert_eq!(c.present(20.0, 20.0).unwrap(), None);
        assert!(c.present(20.0, 20.0).is_err());
        assert!(Core::new(f64::NAN, 0.0, 0.0, 4).is_err());
    }
}
