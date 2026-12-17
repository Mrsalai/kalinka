//! A queue of its own for what goes to the screen (`LARP_PRESENT_QUEUE=1`,
//! off by default), so that FSR frame generation ([`crate::dlssfg`]) can show
//! a finished picture while the card still works on the title's next frame.
//!
//! Without it the swap chain is on the graphics queue. The title's own
//! picture, shown half a frame after the generated one, then waits behind
//! whatever of the next frame was sent in between: the presents are called
//! evenly, but with a busy card the pictures reach the screen in pairs
//! (issue #3502).
//!
//! With it every write of the swap chain's buffers, and every present, is on
//! this queue, also for frames shown without frame generation ([`Staging`]):
//! a buffer is never written by one queue and presented by another. It is not
//! made where Streamline or Intel's swap chain presents.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_QUEUE_DESC, D3D12_COMMAND_QUEUE_PRIORITY_HIGH, D3D12_FENCE_FLAG_NONE,
    D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
    D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_PRESENT,
    ID3D12CommandAllocator, ID3D12CommandQueue, ID3D12Device, ID3D12Fence, ID3D12GraphicsCommandList, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC};
use windows::core::Interface;

use crate::host::transition;

/// The queue was made in this run.
static ON: AtomicBool = AtomicBool::new(false);

pub(crate) fn on() -> bool {
    ON.load(Relaxed)
}

fn opted(value: &str) -> bool {
    matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true")
}

/// The queue, where it is asked for and the layer itself presents. Called
/// once, when the device is made (after Streamline's start).
pub(crate) fn make(device: &ID3D12Device) -> Option<ID3D12CommandQueue> {
    if !std::env::var("LARP_PRESENT_QUEUE").is_ok_and(|v| opted(&v)) {
        return None;
    }
    if crate::xefg::on() || crate::streamline::active() {
        tracing::info!("present queue: not made, XeSS frame generation or Streamline presents");
        return None;
    }
    // SAFETY: plain object creation.
    let made = unsafe {
        device.CreateCommandQueue::<ID3D12CommandQueue>(&D3D12_COMMAND_QUEUE_DESC {
            Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
            Priority: D3D12_COMMAND_QUEUE_PRIORITY_HIGH.0,
            ..Default::default()
        })
    };
    match made {
        Ok(queue) => {
            ON.store(true, Relaxed);
            tracing::info!("present queue: on (LARP_PRESENT_QUEUE), the swap chain has a queue of its own");
            Some(queue)
        }
        Err(error) => {
            tracing::warn!(%error, "present queue: not made, the graphics queue presents");
            None
        }
    }
}

struct Recorded {
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    sent: u64,
}

/// Lists of ours on the present queue and the fence behind them.
pub(crate) struct Runner {
    queue: ID3D12CommandQueue,
    fence: ID3D12Fence,
    sent: u64,
    lists: Vec<Recorded>,
    /// What the lists name, each until the fence passes its value.
    holds: Vec<(u64, Box<dyn std::any::Any + Send>)>,
}

impl Runner {
    pub(crate) fn new(device: &ID3D12Device, queue: &ID3D12CommandQueue) -> windows::core::Result<Runner> {
        // SAFETY: plain object creation.
        let fence = unsafe { device.CreateFence::<ID3D12Fence>(0, D3D12_FENCE_FLAG_NONE) }?;
        Ok(Runner { queue: queue.clone(), fence, sent: 0, lists: Vec::new(), holds: Vec::new() })
    }

    /// Lets go of what finished lists named; true if every list has run.
    pub(crate) fn reap(&mut self) -> bool {
        // SAFETY: our fence.
        let finished = unsafe { self.fence.GetCompletedValue() };
        self.holds.retain(|(value, _)| *value > finished);
        finished >= self.sent
    }

    /// Keeps `thing` until the list run last has finished.
    pub(crate) fn hold(&mut self, thing: Box<dyn std::any::Any + Send>) {
        self.holds.push((self.sent, thing));
    }

    /// Puts what runs here next behind `value` of another queue's `fence`.
    /// On an error nothing here may read what that queue writes.
    pub(crate) fn behind(&self, fence: &ID3D12Fence, value: u64) -> bool {
        // SAFETY: our queue and a live fence.
        match unsafe { self.queue.Wait(fence, value) } {
            Ok(()) => true,
            Err(error) => {
                tracing::warn!(%error, "present queue: could not wait for the graphics queue");
                false
            }
        }
    }

    /// Records with `record` into a list whose last run has finished, and
    /// runs it. False if it did not run.
    pub(crate) fn run(&mut self, device: &ID3D12Device, record: impl FnOnce(&ID3D12GraphicsCommandList)) -> bool {
        self.reap();
        // SAFETY: our fence.
        let finished = unsafe { self.fence.GetCompletedValue() };
        let index = match self.lists.iter().position(|l| l.sent <= finished) {
            Some(index) => index,
            None => {
                // SAFETY: plain object creation.
                let made = unsafe {
                    (|| -> windows::core::Result<Recorded> {
                        let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
                        let list: ID3D12GraphicsCommandList =
                            device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)?;
                        list.Close()?;
                        Ok(Recorded { allocator, list, sent: 0 })
                    })()
                };
                match made {
                    Ok(list) => self.lists.push(list),
                    Err(error) => {
                        tracing::warn!(%error, "present queue: no list");
                        return false;
                    }
                }
                self.lists.len() - 1
            }
        };
        let own = &mut self.lists[index];
        // SAFETY: the list's last run has finished; it is closed before it
        // runs, on our queue, with our fence behind it.
        let ran = unsafe {
            (|| -> windows::core::Result<()> {
                own.allocator.Reset()?;
                own.list.Reset(&own.allocator, None)?;
                record(&own.list);
                own.list.Close()?;
                crate::residency::execute(&self.queue, &[Some(own.list.cast()?)]);
                Ok(())
            })()
        };
        if let Err(error) = ran {
            tracing::warn!(%error, "present queue: a list did not record");
            return false;
        }
        // SAFETY: our queue and fence. What the list names cannot be let go
        // of without the signal.
        if let Err(error) = unsafe { self.queue.Signal(&self.fence, self.sent + 1) } {
            crate::host::fail(format_args!("present queue: a submitted list could not be tracked ({error})"));
        }
        self.sent += 1;
        own.sent = self.sent;
        true
    }

    /// Waits until every list has run (bounded: a removed device never
    /// signals).
    pub(crate) fn wait(&mut self) {
        let until = Instant::now() + Duration::from_secs(2);
        while !self.reap() && Instant::now() < until {
            std::thread::sleep(Duration::from_micros(200));
        }
    }
}

/// Where a frame shown without frame generation is put together on the
/// graphics queue, to be copied into the swap chain's buffer on the present
/// queue.
pub(crate) struct Staging {
    runner: Runner,
    /// Signalled on the graphics queue behind a staged frame.
    ready: ID3D12Fence,
    readied: u64,
    /// The textures, each with the runner's value behind its last copy.
    textures: Vec<(ID3D12Resource, u64)>,
    made_for: (u32, u32, i32),
}

/// Staged frames in the air at most.
const STAGED: usize = 4;

impl Staging {
    pub(crate) fn new(device: &ID3D12Device, queue: &ID3D12CommandQueue) -> windows::core::Result<Staging> {
        // SAFETY: plain object creation.
        let ready = unsafe { device.CreateFence::<ID3D12Fence>(0, D3D12_FENCE_FLAG_NONE) }?;
        Ok(Staging {
            runner: Runner::new(device, queue)?,
            ready,
            readied: 0,
            textures: Vec::new(),
            made_for: (0, 0, 0),
        })
    }

    /// A texture no queue still uses, in the state of a swap chain's buffer
    /// between presents, and its place for [`Staging::show`].
    pub(crate) fn texture(&mut self, width: u32, height: u32, format: DXGI_FORMAT) -> Option<(usize, ID3D12Resource)> {
        if self.made_for != (width, height, format.0) {
            self.wait();
            if !self.runner.reap() {
                return None;
            }
            self.textures.clear();
            self.made_for = (width, height, format.0);
        }
        let idle = |s: &Staging| {
            // SAFETY: our fence.
            let finished = unsafe { s.runner.fence.GetCompletedValue() };
            s.textures.iter().position(|(_, shown)| *shown <= finished)
        };
        let mut found = idle(self);
        if found.is_none() && self.textures.len() == STAGED {
            self.wait();
            found = idle(self);
            found?;
        }
        let index = match found {
            Some(index) => index,
            None => {
                let desc = D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                    Width: u64::from(width),
                    Height: height,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    Format: format,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
                    ..Default::default()
                };
                self.textures.push((crate::dlssfg::texture(&desc, D3D12_RESOURCE_STATE_PRESENT)?, 0));
                self.textures.len() - 1
            }
        };
        Some((index, self.textures[index].0.clone()))
    }

    /// Copies the staged frame at `index`, whose list was just sent to the
    /// `graphics` queue, into the swap chain's buffer `back`. The caller
    /// presents next.
    pub(crate) fn show(
        &mut self,
        device: &ID3D12Device,
        graphics: &ID3D12CommandQueue,
        index: usize,
        back: &ID3D12Resource,
    ) -> bool {
        // SAFETY: the host's queue and our fence.
        if let Err(error) = unsafe { graphics.Signal(&self.ready, self.readied + 1) } {
            tracing::warn!(%error, "present queue: the graphics queue could not signal a staged frame");
            return false;
        }
        self.readied += 1;
        if !self.runner.behind(&self.ready, self.readied) {
            return false;
        }
        let staged = self.textures[index].0.clone();
        let ran = self.runner.run(device, |list| {
            // SAFETY: an open list of ours; the staged frame and the buffer
            // are both between uses, in the state of a present, and left so.
            unsafe {
                list.ResourceBarrier(&[
                    transition(&staged, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_COPY_SOURCE),
                    transition(back, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_COPY_DEST),
                ]);
                list.CopyResource(back, &staged);
                list.ResourceBarrier(&[
                    transition(&staged, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_PRESENT),
                    transition(back, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PRESENT),
                ]);
            }
        });
        if ran {
            self.textures[index].1 = self.runner.sent;
        }
        ran
    }

    /// Waits until the present queue has run every copy.
    pub(crate) fn wait(&mut self) {
        self.runner.wait();
    }
}

/// When a picture that is ready goes to the screen, `last` being when the one
/// before it did. The title's own picture is a whole `step` after its
/// generated one. A generated one may come a fifth of a step early, so that
/// the line drains after a late frame instead of staying late.
pub(crate) fn due(last: Option<Instant>, step: Duration, generated: bool) -> Option<Instant> {
    last.map(|last| last + if generated { step * 4 / 5 } else { step })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_titles_picture_is_a_step_behind_the_one_shown_before_it() {
        let shown = Instant::now();
        let step = Duration::from_millis(10);
        assert_eq!(due(Some(shown), step, false), Some(shown + step));
        assert_eq!(due(Some(shown), step, true), Some(shown + Duration::from_millis(8)));
        assert_eq!(due(None, step, true), None);
    }

    #[test]
    fn the_queue_is_made_only_when_asked_for() {
        assert!(opted("1") && opted(" On ") && opted("true"));
        assert!(!opted("") && !opted("0") && !opted("off"));
    }
}
