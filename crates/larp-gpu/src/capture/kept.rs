//! The last frames shown, kept for who sees something wrong in them
//! (`LARP_KEEP_FRAMES=<n>` with `LARP_CAPTURE=<folder>`): a fault that shows
//! for one frame is over before a key is pressed.
//!
//! Each frame is copied from the back buffer into memory the CPU reads, one of
//! `n` buffers in turn. F9 saves what they hold as `frame-<number>.png`, on a
//! thread of its own, with the frame the key was seen at in the log. The frames
//! shown are the title's: none are generated between them meanwhile.

use std::sync::Mutex;
use std::sync::OnceLock;

use windows::Win32::Graphics::Direct3D12::{
    D3D12_PLACED_SUBRESOURCE_FOOTPRINT, ID3D12Device, ID3D12GraphicsCommandList, ID3D12Resource,
};

/// Frames after which a copy is done for certain: more than are ever on
/// their way to the card.
const LANDED: u64 = 6;

fn most() -> usize {
    static MOST: OnceLock<usize> = OnceLock::new();
    *MOST.get_or_init(|| {
        let n = std::env::var("LARP_KEEP_FRAMES").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0);
        if n == 0 || super::folder().is_none() {
            return 0;
        }
        let n = usize::clamp(n, 2 * LANDED as usize, 120);
        tracing::info!(frames = n, "capture: the last frames are kept, F9 saves them");
        n
    })
}

pub(crate) fn on() -> bool {
    most() != 0
}

struct Kept<T> {
    frame: u64,
    what: T,
}

/// Places used in turn, and the frame a key asked at.
struct Ring<T> {
    places: Vec<Option<Kept<T>>>,
    asked: Option<u64>,
}

impl<T> Ring<T> {
    const fn new() -> Ring<T> {
        Ring { places: Vec::new(), asked: None }
    }

    /// The place of `frame`, with what lay there: more than `most` frames old.
    fn place(&mut self, frame: u64, most: usize) -> &mut Option<Kept<T>> {
        if self.places.len() != most {
            self.places.resize_with(most, || None);
        }
        &mut self.places[(frame % most as u64) as usize]
    }

    /// At `frame`, whose own copy is recorded: everything up to the frame the
    /// key was pressed at, in order, once all of it has landed.
    fn take(&mut self, frame: u64, pressed: bool) -> Vec<Kept<T>> {
        if pressed && self.asked.is_none() {
            self.asked = Some(frame);
        }
        let Some(asked) = self.asked.filter(|asked| frame >= asked + LANDED) else { return Vec::new() };
        self.asked = None;
        let mut out: Vec<_> =
            self.places.iter_mut().filter_map(|p| p.take_if(|k| k.frame <= asked)).collect();
        out.sort_by_key(|k| k.frame);
        out
    }
}

type Copied = (ID3D12Resource, D3D12_PLACED_SUBRESOURCE_FOOTPRINT);
static RING: Mutex<Ring<Copied>> = Mutex::new(Ring::new());

/// F9, pressed since the last ask while a window of this process is in front.
fn pressed() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_F9};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    static HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    // SAFETY: plain queries.
    let down = unsafe {
        let mut process = 0;
        GetWindowThreadProcessId(GetForegroundWindow(), &mut process);
        process == std::process::id() && GetAsyncKeyState(i32::from(VK_F9)) < 0
    };
    !HELD.swap(down, std::sync::atomic::Ordering::Relaxed) && down
}

/// Records the copy of `back` (in the copy-source state), frame `frame`, and
/// saves what is kept if it was asked for.
pub(crate) fn record(device: &ID3D12Device, list: &ID3D12GraphicsCommandList, back: &ID3D12Resource, frame: u64) {
    let mut ring = RING.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: a live resource.
    let desc = unsafe { back.GetDesc() };
    let place = ring.place(frame, most());
    let fits = |f: &D3D12_PLACED_SUBRESOURCE_FOOTPRINT| {
        (u64::from(f.Footprint.Width), f.Footprint.Height, f.Footprint.Format) == (desc.Width, desc.Height, desc.Format)
    };
    let what = match place.take() {
        Some(Kept { what: (buffer, footprint), .. }) if fits(&footprint) => {
            // SAFETY: an open list; the ring holds the buffer past its run, and
            // the copy into it before is long done.
            unsafe { super::copy_into(list, back, 0, &buffer, footprint) };
            Some((buffer, footprint))
        }
        _ => super::read_back(device, list, back),
    };
    *place = what.map(|what| Kept { frame, what });
    let frames = ring.take(frame, pressed());
    drop(ring);
    let Some(last) = frames.last().map(|k| k.frame) else { return };
    tracing::info!(last, count = frames.len(), "capture: F9, the frames kept are saved");
    let save = move || {
        for Kept { frame, what: (buffer, footprint) } in frames {
            super::save_read_back(frame, &buffer, &footprint);
        }
        tracing::info!(last, "capture: the frames are saved");
    };
    if let Err(error) = std::thread::Builder::new().name("larp-kept-frames".into()).spawn(save) {
        tracing::warn!(%error, "capture: the kept frames are not saved");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_gets_the_frames_before_it_once_they_have_landed() {
        let mut ring = Ring::new();
        let mut got = Vec::new();
        for frame in 100..160u64 {
            *ring.place(frame, 24) = Some(Kept { frame, what: frame });
            let out = ring.take(frame, frame == 140);
            if !out.is_empty() {
                got.push((frame, out.iter().map(|k| k.what).collect::<Vec<_>>()));
            }
        }
        // (The six after the key have taken the places of the oldest.)
        assert_eq!(got, [(146, (123..=140).collect::<Vec<u64>>())]);
        // Asked again at once: what has been kept since.
        assert!(ring.take(160, true).is_empty());
        *ring.place(166, 24) = Some(Kept { frame: 166, what: 166 });
        let out: Vec<u64> = ring.take(166, false).iter().map(|k| k.what).collect();
        assert_eq!((out.first(), out.last()), (Some(&141), Some(&159)));
    }
}
