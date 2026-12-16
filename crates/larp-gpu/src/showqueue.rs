//! The queue the pictures go to the screen on: a graphics queue of its own
//! that the swap chain is made on, so that a picture of frame generation's
//! ([`crate::dlssfg`]) is not shown behind whatever the title has sent of
//! its next frame by then. On the title's queue, with a card that is a
//! frame behind, the title's own picture came 4 ms after the generated one
//! and 42 ms before the next (measured with the title's pattern of sends,
//! 47 ms a frame); on this one both steps are 24 ms. AMD's own frame
//! generation swap chain shows its pictures the same way.
//!
//! Used only when frame generation is asked for at startup (settings.ini);
//! otherwise, or with `LARP_SHOW_QUEUE=0`, the swap chain is made on the
//! title's graphics queue and the pictures are shown from there, as before. Not used with
//! Streamline or with Intel's swap chain, which show the frames themselves.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::{DXGI_PRESENT, IDXGISwapChain3};
use windows::core::{HRESULT, Interface};

use crate::host::Host;

pub(crate) struct ShowQueue {
    pub(crate) queue: ID3D12CommandQueue,
    /// Signalled on this queue behind each present.
    shown: ID3D12Fence,
    sent: AtomicU64,
    /// Signalled on the graphics queue behind a picture copied there.
    copied: ID3D12Fence,
    copies: AtomicU64,
}

static QUEUE: OnceLock<Option<ShowQueue>> = OnceLock::new();
/// The swap chain was made on it.
static USED: AtomicBool = AtomicBool::new(false);

fn asked() -> bool {
    !std::env::var("LARP_SHOW_QUEUE")
        .is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

/// The queue to make the swap chain on, if one of its own.
pub(crate) fn for_swap_chain(device: &ID3D12Device) -> Option<&'static ID3D12CommandQueue> {
    if !asked() || crate::xefg::on() || crate::streamline::active() {
        tracing::info!("show queue: off, pictures are shown from the title's graphics queue (LARP_SHOW_QUEUE)");
        return None;
    }
    // Only for the layer's own frame generation, asked for in settings.ini
    // before the swap chain is made: without it the title's own presents
    // gain nothing from a queue of their own, and stay as they were.
    if crate::dlssfg::asked() == 0 {
        tracing::info!("show queue: off, no frame generation asked for at startup");
        return None;
    }
    let made = QUEUE.get_or_init(|| {
        // SAFETY: plain object creation.
        let made = unsafe {
            (|| -> windows::core::Result<ShowQueue> {
                Ok(ShowQueue {
                    queue: device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                        Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                        Priority: D3D12_COMMAND_QUEUE_PRIORITY_HIGH.0,
                        ..Default::default()
                    })?,
                    shown: device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?,
                    sent: AtomicU64::new(0),
                    copied: device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?,
                    copies: AtomicU64::new(0),
                })
            })()
        };
        match made {
            Ok(made) => Some(made),
            Err(e) => {
                tracing::warn!(error = %e, "show queue: not made, pictures are shown from the title's graphics queue");
                None
            }
        }
    });
    made.as_ref().map(|s| &s.queue)
}

/// Told each time a swap chain is made: `own` when on the queue of
/// [`for_swap_chain`], else (the title's queue, or Intel's swap chain) the
/// queue is no longer used.
pub(crate) fn taken(own: bool) {
    USED.store(own, Ordering::Release);
    if own {
        tracing::info!("show queue: the swap chain has a queue of its own (LARP_SHOW_QUEUE=0 turns this off)");
    }
}

pub(crate) fn get() -> Option<&'static ShowQueue> {
    if !USED.load(Ordering::Acquire) {
        return None;
    }
    QUEUE.get()?.as_ref()
}

/// A Signal or Wait between the queues failed: said once, not fatal. Such
/// a call fails on a removed device, which the next Present reports and
/// the host's device-removal handling takes from there.
fn must(result: windows::core::Result<()>) {
    if let Err(e) = result {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Ordering::Relaxed) {
            tracing::warn!(error = %e, "show queue: a queue could not be ordered behind the other (said once)");
        }
    }
}

impl ShowQueue {
    /// Runs `list`, a closed list of frame generation's, on this queue,
    /// behind `after` (a fence and its value, whose signal was sent), and
    /// signals `fence` with `value` behind it.
    pub(crate) fn run(
        &self,
        list: &ID3D12GraphicsCommandList,
        after: (&ID3D12Fence, u64),
        fence: &ID3D12Fence,
        value: u64,
    ) -> windows::core::Result<()> {
        // SAFETY: a closed list, our queue and the caller's fences.
        unsafe {
            self.queue.Wait(after.0, after.1)?;
            self.queue.ExecuteCommandLists(&[Some(list.cast()?)]);
            self.queue.Signal(fence, value)
        }
    }

    /// Before a list on the graphics queue writes a swap chain's buffer:
    /// behind the presents made so far, one of which may still read it.
    pub(crate) fn before_copy(&self, host: &Host) {
        let value = self.sent.load(Ordering::Acquire);
        // SAFETY: our fence, whose value's signal is on our queue.
        unsafe {
            if self.shown.GetCompletedValue() < value {
                must(host.graphics_queue().Wait(&self.shown, value));
            }
        }
    }

    /// The graphics queue was sent the list that writes the buffer: the
    /// next present runs behind it.
    pub(crate) fn after_copy(&self, host: &Host) {
        let value = self.copies.fetch_add(1, Ordering::AcqRel) + 1;
        // SAFETY: our queues and fence; the signal is made before the wait.
        unsafe {
            must(host.graphics_queue().Signal(&self.copied, value));
            must(self.queue.Wait(&self.copied, value));
        }
    }

    /// No present made so far still reads a buffer (bounded: a removed
    /// device never signals).
    pub(crate) fn wait(&self) {
        let value = self.sent.load(Ordering::Acquire);
        let until = Instant::now() + Duration::from_secs(2);
        // SAFETY: our fence.
        while unsafe { self.shown.GetCompletedValue() } < value && Instant::now() < until {
            std::thread::sleep(Duration::from_micros(200));
        }
    }
}

/// Waits until `fence` has reached `value`, a tenth of a second at most.
/// For one thread (the pacer).
pub(crate) fn reached(fence: &ID3D12Fence, value: u64) {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
    static EVENT: OnceLock<usize> = OnceLock::new();
    // SAFETY: a plain event of ours, kept for the run. One set by a wait
    // given up before ends this one early: the caller looks again.
    unsafe {
        let event = *EVENT.get_or_init(|| CreateEventW(None, false, false, None).map_or(0, |e| e.0 as usize));
        let handle = HANDLE(event as *mut std::ffi::c_void);
        if event == 0 || fence.SetEventOnCompletion(value, handle).is_err() {
            std::thread::sleep(Duration::from_millis(1));
            return;
        }
        WaitForSingleObject(handle, 100);
    }
}

/// Presents `swap_chain`'s current buffer, and notes it for
/// [`ShowQueue::before_copy`]. One thread presents at a time.
pub(crate) fn present(swap_chain: &IDXGISwapChain3, sync_interval: u32, flags: DXGI_PRESENT) -> HRESULT {
    // SAFETY: our swap chain.
    let result = unsafe { swap_chain.Present(sync_interval, flags) };
    if let Some(show) = get() {
        let value = show.sent.load(Ordering::Acquire) + 1;
        // SAFETY: our queue and fence.
        must(unsafe { show.queue.Signal(&show.shown, value) });
        show.sent.store(value, Ordering::Release);
    }
    result
}
