//! Pieces of the texture heaps that were given back (`crate::texheap`).
//!
//! A piece goes back with the last reference to its texture, and the next
//! texture of its size may take it at once. That is right if nothing on the
//! card can still read the old one. `LARP_PIECE_REST=count` counts the
//! pieces taken again before every submission begun at their return has
//! finished; not each is a fault, as the old texture may have been out of use
//! for long. `LARP_PIECE_REST=<frames>` is the test: a piece rests that many
//! frames, and those submissions, before it can be taken. Faults that stop
//! with it come from readers of a texture let go too soon.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

use super::{Mode, N, Switch, add, mode};

#[derive(Clone, Copy, Debug, PartialEq)]
struct Back {
    /// The allocator's allocation, held back; 0: given back, only noted.
    allocation: usize,
    heap: u64,
    offset: u64,
    size: u64,
    frame: u64,
    /// The last submission begun when it came back.
    submission: u64,
}

impl Back {
    fn covers(&self, heap: u64, offset: u64, size: u64) -> bool {
        self.heap == heap && self.offset < offset + size && offset < self.offset + self.size
    }

    fn rested(&self, frame: u64, finished: u64, rest: u64) -> bool {
        self.submission <= finished && self.frame + rest <= frame
    }
}

/// The most bytes that rest: past them the oldest go first.
const MOST: u64 = 1 << 30;

static BACK: Mutex<VecDeque<Back>> = Mutex::new(VecDeque::new());

fn frames() -> u64 {
    static FRAMES: OnceLock<u64> = OnceLock::new();
    *FRAMES.get_or_init(|| {
        if mode(Switch::PieceRest) != Mode::On {
            return 0;
        }
        std::env::var("LARP_PIECE_REST").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(1)
    })
}

/// Whether the allocator is to tell of pieces coming back.
pub(crate) fn watched() -> bool {
    mode(Switch::PieceRest).counts()
}

/// A piece came back. 1: its allocation is kept here until it has rested.
pub(crate) unsafe extern "C" fn back(allocation: *mut c_void, heap: u64, offset: u64, size: u64) -> i32 {
    let keep = mode(Switch::PieceRest) == Mode::On;
    BACK.lock().unwrap_or_else(|e| e.into_inner()).push_back(Back {
        allocation: if keep { allocation as usize } else { 0 },
        heap,
        offset,
        size,
        frame: crate::frame::current(),
        submission: crate::host::started(),
    });
    i32::from(keep)
}

/// What has rested, or must go for room, off the front of `all`.
fn rested(all: &mut VecDeque<Back>, frame: u64, finished: u64, rest: u64, most: u64) -> Vec<Back> {
    let mut held: u64 = all.iter().filter(|b| b.allocation != 0).map(|b| b.size).sum();
    let mut out = Vec::new();
    while let Some(first) = all.front() {
        let full = first.allocation != 0 && held > most;
        if !full && !first.rested(frame, finished, rest) {
            break;
        }
        if first.allocation != 0 {
            held -= first.size;
        }
        out.extend(all.pop_front());
    }
    out
}

/// Before a texture is placed: what has rested goes back to the allocator.
pub(crate) fn before_placing(let_go: impl Fn(*mut c_void)) {
    if !watched() {
        return;
    }
    let (frame, finished) = (crate::frame::current(), crate::host::finished());
    let out = rested(&mut BACK.lock().unwrap_or_else(|e| e.into_inner()), frame, finished, frames(), MOST);
    for piece in out.iter().filter(|b| b.allocation != 0) {
        if !piece.rested(frame, finished, frames()) {
            add(N::PieceRoused, 1);
        }
        let_go(piece.allocation as *mut c_void);
    }
}

/// A texture took the piece `[offset, offset + size)` of `heap`.
pub(crate) fn placed(heap: u64, offset: u64, size: u64) {
    if heap == 0 {
        return;
    }
    let finished = crate::host::finished();
    let all = BACK.lock().unwrap_or_else(|e| e.into_inner());
    if all.iter().any(|b| b.allocation == 0 && b.submission > finished && b.covers(heap, offset, size)) {
        add(N::PieceTakenEarly, 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(allocation: usize, offset: u64, frame: u64, submission: u64) -> Back {
        Back { allocation, heap: 7, offset, size: 64, frame, submission }
    }

    #[test]
    fn a_piece_rests_its_frames_and_its_submissions() {
        let mut all = VecDeque::from([piece(1, 0, 10, 100), piece(2, 64, 11, 101)]);
        assert!(rested(&mut all, 12, 101, 3, MOST).is_empty(), "too few frames");
        assert!(rested(&mut all, 20, 99, 3, MOST).is_empty(), "its submission runs");
        assert_eq!(rested(&mut all, 13, 101, 3, MOST), [piece(1, 0, 10, 100)]);
        assert_eq!(rested(&mut all, 14, 101, 3, MOST), [piece(2, 64, 11, 101)]);
    }

    #[test]
    fn past_the_room_the_oldest_goes_first() {
        let mut all = VecDeque::from([piece(1, 0, 10, 100), piece(2, 64, 10, 100), piece(3, 128, 10, 100)]);
        let out = rested(&mut all, 10, 0, 3, 128);
        assert_eq!(out, [piece(1, 0, 10, 100)]);
        assert_eq!(all.len(), 2);
    }

    #[test]
    fn only_the_same_bytes_of_the_same_heap_are_taken_again() {
        let b = piece(0, 64, 0, 0);
        assert!(b.covers(7, 0, 65) && b.covers(7, 127, 1) && b.covers(7, 64, 64));
        assert!(!b.covers(7, 0, 64) && !b.covers(7, 128, 64) && !b.covers(8, 64, 64));
    }
}
