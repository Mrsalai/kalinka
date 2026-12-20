//! Opt-in, one-way D3D12 presentation for a pair of NVIDIA GPUs.
//! The game's queues stay on the render adapter. The display queue waits
//! for colour and guides, runs optional openNR and frame generation, then presents locally.
//! The transferred image includes the HUD and overlay, so it is not a HUD-less tag.
//! No native DXGI indices or LUIDs are assumed stable across boots.
use super::*;
use crate::{dlss::nr, dlssfg::NrInputs, resource::HostTexture};
use std::sync::Arc;
use windows::Win32::Foundation::{CloseHandle, GENERIC_ALL, WAIT_OBJECT_0};
use windows::core::{Error, Result as WinResult};

pub(super) fn requested() -> bool {
    static ASKED: OnceLock<bool> = OnceLock::new();
    *ASKED.get_or_init(|| std::env::var("VODKA_DUAL_GPU").as_deref() == Ok("1"))
}

fn unsupported(why: &str) -> Error {
    Error::new(DXGI_ERROR_UNSUPPORTED, why)
}

fn explicit_pair(cards: &[(u32, bool)], (render, display): (u32, u32)) -> Option<(usize, usize)> {
    if render == display {
        return None;
    }
    let unique = |target| {
        let mut matches = cards
            .iter()
            .enumerate()
            .filter(|(_, card)| **card == target);
        let (index, _) = matches.next()?;
        matches.next().is_none().then_some(index)
    };
    Some((unique((render, false))?, unique((display, true))?))
}

type Adapter = (IDXGIAdapter1, DXGI_ADAPTER_DESC1);

pub(super) fn pair() -> WinResult<(Adapter, Adapter)> {
    let cards = dual_detect::enumerate().map_err(|e| unsupported(&e))?;
    for card in &cards {
        tracing::info!(pci=%card.pci, name=%card.name, outputs=?card.outputs, "dual GPU: DXGI adapter");
        #[cfg(test)]
        eprintln!("{} {} {:?}", card.pci, card.name, card.outputs);
    }
    let (a, b) = if let Some(pci) = std::env::var_os("VODKA_GPU_PCI") {
        let pair = pci
            .to_str()
            .and_then(|s| s.split_once(','))
            .ok_or_else(|| unsupported("Expected render,display PCI addresses"))?;
        dual_detect::select(&cards, Some(pair)).map_err(|e| unsupported(&e))?
    } else if let Some(pair) = std::env::var_os("VODKA_GPU_SUBSYSTEMS") {
        let ids = pair
            .to_str()
            .and_then(|s| s.split_once(','))
            .and_then(|(a, b)| {
                Some((
                    u32::from_str_radix(a, 16).ok()?,
                    u32::from_str_radix(b, 16).ok()?,
                ))
            })
            .ok_or_else(|| unsupported("Expected hexadecimal render,display subsystem IDs"))?;
        let actual: Vec<_> = cards
            .iter()
            .map(|c| (c.subsystem, !c.outputs.is_empty()))
            .collect();
        explicit_pair(&actual, ids)
            .ok_or_else(|| unsupported("Missing or ambiguous GPU subsystem pair"))?
    } else {
        dual_detect::select(&cards, None).map_err(|e| unsupported(&e))?
    };
    if cards[a].luid == cards[b].luid {
        return Err(unsupported("identical LUIDs"));
    }
    // SAFETY: resolve only the adapters identified in this enumeration.
    unsafe {
        let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
        let resolve = |card: &dual_detect::Card| -> WinResult<Adapter> {
            let adapter: IDXGIAdapter1 = factory.EnumAdapterByLuid(card.luid)?;
            let desc = adapter.GetDesc1()?;
            Ok((adapter, desc))
        };
        Ok((resolve(&cards[a])?, resolve(&cards[b])?))
    }
}

pub(super) struct Output {
    pub(super) device: ID3D12Device,
    pub(super) queue: ID3D12CommandQueue,
    pub(super) desc: DXGI_ADAPTER_DESC1,
    pub(super) adapter: IDXGIAdapter3,
}

// NR sessions and their device have process lifetime, just like the render host.
pub(super) static OUTPUT: OnceLock<Output> = OnceLock::new();

impl Output {
    pub(super) fn get(render: &ID3D12Device) -> WinResult<&'static Self> {
        if OUTPUT.get().is_none() {
            OUTPUT
                .set(Self::new(render)?)
                .map_err(|_| unsupported("concurrent display initialization"))?;
        }
        Ok(OUTPUT.get().unwrap())
    }

    fn new(render: &ID3D12Device) -> WinResult<Self> {
        let ((_, r), (a, desc)) = pair()?;
        // SAFETY: both adapters were enumerated by DXGI. Verify the devices
        // themselves in case a graphics layer redirected device creation.
        unsafe {
            if render.GetAdapterLuid() != r.AdapterLuid {
                return Err(unsupported("render adapter changed"));
            }
            let mut d: Option<ID3D12Device> = None;
            D3D12CreateDevice(&a, D3D_FEATURE_LEVEL_12_0, &mut d)?;
            let device = d.ok_or_else(Error::empty)?;
            if device.GetAdapterLuid() != desc.AdapterLuid {
                return Err(unsupported("display adapter mismatch"));
            }
            let queue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                ..Default::default()
            })?;
            tracing::info!(render=%adapter_luid(&r), display=%adapter_luid(&desc),"dual GPU: render and display devices");
            Ok(Self {
                device,
                queue,
                adapter: a.cast()?,
                desc,
            })
        }
    }
}

fn share<T: Interface>(from: &ID3D12Device, to: &ID3D12Device, object: &T) -> WinResult<T> {
    let child: ID3D12DeviceChild = object.cast()?;
    // SAFETY: unnamed handle, same process. Opening adds an independent
    // reference, so the NT handle is closed on both success and failure.
    unsafe {
        let h = from.CreateSharedHandle(&child, None, GENERIC_ALL.0, PCWSTR::null())?;
        let mut opened = None;
        let result = to.OpenSharedHandle(h, &mut opened);
        let _ = CloseHandle(h);
        result?;
        opened.ok_or_else(Error::empty)
    }
}

fn resource(
    d: &ID3D12Device,
    desc: &D3D12_RESOURCE_DESC,
    rest: D3D12_RESOURCE_STATES,
) -> WinResult<ID3D12Resource> {
    let props = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        CreationNodeMask: 1,
        VisibleNodeMask: 1,
        ..Default::default()
    };
    let flags = D3D12_HEAP_FLAG_NONE;
    let mut r = None;
    // SAFETY: descriptor and result live through creation.
    unsafe {
        d.CreateCommittedResource(&props, flags, desc, rest, None, &mut r)?;
    }
    r.ok_or_else(Error::empty)
}

fn image(w: u32, h: u32, format: DXGI_FORMAT) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: w.into(),
        Height: h,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        ..Default::default()
    }
}

struct Lane {
    tx: ID3D12Resource,
    rx: ID3D12Resource,
    _heaps: [ID3D12Heap; 2],
    local: ID3D12Resource,
    layout: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
    rest: D3D12_RESOURCE_STATES,
}

fn location(
    r: &ID3D12Resource,
    footprint: Option<D3D12_PLACED_SUBRESOURCE_FOOTPRINT>,
) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: borrowed for CopyTextureRegion only. The slot holds the
        // owning references until completion on the display GPU.
        pResource: unsafe { std::mem::transmute_copy(r) },
        Type: if footprint.is_some() {
            D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT
        } else {
            D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX
        },
        Anonymous: match footprint {
            Some(f) => D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: f },
            None => D3D12_TEXTURE_COPY_LOCATION_0 {
                SubresourceIndex: 0,
            },
        },
    }
}

impl Lane {
    fn new(
        src: &ID3D12Device,
        dst: &ID3D12Device,
        desc: &D3D12_RESOURCE_DESC,
        rest: D3D12_RESOURCE_STATES,
    ) -> WinResult<Self> {
        if desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D
            || desc.MipLevels != 1
            || desc.DepthOrArraySize != 1
            || desc.SampleDesc.Count != 1
        {
            return Err(unsupported("dual GPU requires plain 2D textures"));
        }
        let plain = image(desc.Width as u32, desc.Height, desc.Format);
        let mut layout = Default::default();
        let mut bytes = 0;
        // SAFETY: exactly one subresource and one output footprint.
        unsafe {
            src.GetCopyableFootprints(
                &plain,
                0,
                1,
                0,
                Some(&mut layout),
                None,
                None,
                Some(&mut bytes),
            );
        }
        if bytes == 0 || bytes == u64::MAX {
            return Err(unsupported("invalid transfer layout"));
        }
        let buffer = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: bytes,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_CROSS_ADAPTER,
            ..Default::default()
        };
        let alignment = u64::from(D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT);
        let desc = D3D12_HEAP_DESC {
            SizeInBytes: bytes.next_multiple_of(alignment),
            Properties: D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_DEFAULT,
                CreationNodeMask: 1,
                VisibleNodeMask: 1,
                ..Default::default()
            },
            // Let D3D12 choose alignment. Restricting this shared heap to
            // buffers causes CreateHeap to reject it on the RTX 3090 pair.
            Alignment: 0,
            Flags: D3D12_HEAP_FLAG_SHARED | D3D12_HEAP_FLAG_SHARED_CROSS_ADAPTER,
        };
        let mut heap: Option<ID3D12Heap> = None;
        // SAFETY: identical row-major buffers at offset zero on both devices.
        unsafe {
            src.CreateHeap(&desc, &mut heap)?;
        }
        let a = heap.ok_or_else(Error::empty)?;
        let b = share(src, dst, &a)?;
        let placed = |device: &ID3D12Device, heap: &ID3D12Heap| -> WinResult<ID3D12Resource> {
            let mut r = None;
            // SAFETY: buffer fits the aligned heap, retained for this lane's lifetime.
            unsafe {
                device.CreatePlacedResource(
                    heap,
                    0,
                    &buffer,
                    D3D12_RESOURCE_STATE_COMMON,
                    None,
                    &mut r,
                )?;
            }
            r.ok_or_else(Error::empty)
        };
        let tx = placed(src, &a)?;
        let rx = placed(dst, &b)?;
        let local = resource(dst, &plain, rest)?;
        Ok(Self {
            tx,
            rx,
            _heaps: [a, b],
            local,
            layout,
            rest,
        })
    }

    fn send(&self, l: &ID3D12GraphicsCommandList, source: &ID3D12Resource) {
        // SAFETY: the slot has exclusive use. Shared buffers implicitly
        // promote from COMMON and decay at the ExecuteCommandLists boundary.
        unsafe {
            l.ResourceBarrier(&[transition(
                source,
                self.rest,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            )]);
            l.CopyTextureRegion(
                &location(&self.tx, Some(self.layout)),
                0,
                0,
                0,
                &location(source, None),
                None,
            );
            l.ResourceBarrier(&[transition(
                source,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
                self.rest,
            )]);
        }
    }

    fn receive(&self, l: &ID3D12GraphicsCommandList) {
        // SAFETY: the display queue waits for this slot's producer signal.
        unsafe {
            l.ResourceBarrier(&[transition(
                &self.local,
                self.rest,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )]);
            l.CopyTextureRegion(
                &location(&self.local, None),
                0,
                0,
                0,
                &location(&self.rx, Some(self.layout)),
                None,
            );
            l.ResourceBarrier(&[transition(
                &self.local,
                D3D12_RESOURCE_STATE_COPY_DEST,
                self.rest,
            )]);
        }
    }
}

struct Commands {
    alloc: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
}

impl Commands {
    fn new(device: &ID3D12Device) -> WinResult<Self> {
        // SAFETY: own direct allocator for this list and slot.
        unsafe {
            let alloc: ID3D12CommandAllocator =
                device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
            let list: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None)?;
            list.Close()?;
            Ok(Self { alloc, list })
        }
    }
    fn record(&self, f: impl FnOnce(&ID3D12GraphicsCommandList)) -> WinResult<()> {
        // SAFETY: reset only after the slot's final fence.
        unsafe {
            self.alloc.Reset()?;
            self.list.Reset(&self.alloc, None)?;
            f(&self.list);
            self.list.Close()
        }
    }
    fn submit(&self, q: &ID3D12CommandQueue) -> WinResult<()> {
        // SAFETY: a closed direct list from this queue's device.
        unsafe {
            q.ExecuteCommandLists(&[Some(self.list.cast()?)]);
        }
        Ok(())
    }
}

fn wait(f: &ID3D12Fence, n: u64) -> WinResult<()> {
    // SAFETY: never free a slot on timeout or on device removal.
    unsafe {
        let v = f.GetCompletedValue();
        if v == u64::MAX {
            return Err(unsupported("display GPU removed"));
        }
        if v >= n {
            return Ok(());
        }
        let event = CreateEventW(None, false, false, None)?;
        let r = f.SetEventOnCompletion(n, event);
        let ok = r.is_ok() && WaitForSingleObject(event, 15000) == WAIT_OBJECT_0;
        let _ = CloseHandle(event);
        r?;
        if !ok || f.GetCompletedValue() == u64::MAX {
            return Err(unsupported("display fence timeout or device removed"));
        }
        Ok(())
    }
}

struct Slot {
    stage: ID3D12Resource,
    colour: Lane,
    guides: Option<[Lane; 2]>,
    send: Commands,
    receive: Commands,
    finish: Commands,
    sent: u64,
    held: Option<Box<dyn std::any::Any + Send>>,
    result: Option<Arc<HostTexture>>,
}

impl Slot {
    fn new(src: &ID3D12Device, dst: &ID3D12Device, desc: &D3D12_RESOURCE_DESC) -> WinResult<Self> {
        let target = D3D12_RESOURCE_DESC {
            Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
            ..*desc
        };
        Ok(Self {
            stage: resource(src, &target, D3D12_RESOURCE_STATE_COMMON)?,
            colour: Lane::new(src, dst, desc, D3D12_RESOURCE_STATE_COMMON)?,
            guides: None,
            send: Commands::new(src)?,
            receive: Commands::new(dst)?,
            finish: Commands::new(dst)?,
            sent: 0,
            held: None,
            result: None,
        })
    }

    fn prepare(&mut self, src: &ID3D12Device, dst: &ID3D12Device, i: &NrInputs) -> WinResult<()> {
        // SAFETY: held pool copies, not the game's depth/stencil resource.
        let desc = unsafe { [i.depth.GetDesc(), i.vectors.GetDesc()] };
        if self.guides.as_ref().is_some_and(|g| {
            g.iter().zip(desc).all(|(lane, d)| {
                let f = lane.layout.Footprint;
                (f.Width as u64, f.Height, f.Format) == (d.Width, d.Height, d.Format)
            })
        }) {
            return Ok(());
        }
        let rest = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
        self.guides = Some([
            Lane::new(src, dst, &desc[0], rest)?,
            Lane::new(src, dst, &desc[1], rest)?,
        ]);
        Ok(())
    }
}

pub(super) struct Bridge {
    pub(super) output: &'static Output,
    ready: ID3D12Fence,
    incoming: ID3D12Fence,
    done: ID3D12Fence,
    slots: Vec<Slot>,
    serial: u64,
}

impl Bridge {
    pub(super) fn new(host: &Host, w: u32, h: u32, format: DXGI_FORMAT) -> WinResult<Self> {
        let output = Output::get(&host.device)?;
        // SAFETY: the ready fence crosses adapters. Completion is polled
        // locally only when a slot is reused or the window resizes.
        let ready: ID3D12Fence = unsafe {
            host.device.CreateFence(
                0,
                D3D12_FENCE_FLAG_SHARED | D3D12_FENCE_FLAG_SHARED_CROSS_ADAPTER,
            )?
        };
        let incoming = share(&host.device, &output.device, &ready)?;
        let done = unsafe { output.device.CreateFence(0, D3D12_FENCE_FLAG_NONE)? };
        let mut b = Self {
            output,
            ready,
            incoming,
            done,
            slots: Vec::new(),
            serial: 0,
        };
        b.resize(host, w, h, format)?;
        Ok(b)
    }
    pub(super) fn drain(&self) -> WinResult<()> {
        wait(&self.done, self.serial)
    }
    pub(super) fn resize(
        &mut self,
        host: &Host,
        w: u32,
        h: u32,
        format: DXGI_FORMAT,
    ) -> WinResult<()> {
        self.drain()?;
        let d = image(w, h, format);
        self.slots = (0..3)
            .map(|_| Slot::new(&host.device, &self.output.device, &d))
            .collect::<WinResult<_>>()?;
        Ok(())
    }

    pub(super) fn target(&mut self) -> WinResult<ID3D12Resource> {
        let slot = &mut self.slots[(self.serial % 3) as usize];
        wait(&self.done, slot.sent)?;
        slot.held = None;
        slot.result = None;
        Ok(slot.stage.clone())
    }

    pub(super) fn forward(
        &mut self,
        host: &Host,
        swap_chain: &IDXGISwapChain3,
        size: [u32; 2],
        format: DXGI_FORMAT,
        plain: bool,
    ) -> WinResult<bool> {
        let out = self.output;
        let slot = &mut self.slots[(self.serial % 3) as usize];
        let serial = self.serial + 1;
        let epoch = nr::epoch();
        let inputs = if epoch != 0 || crate::dlssfg::generated_each() != 0 {
            crate::dlssfg::peek_for_nr(epoch)
        } else {
            None
        };
        let inputs = inputs.filter(|i| {
            if let Err(e) = slot.prepare(&host.device, &out.device, i) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    tracing::warn!(%e, "dual GPU: guide transfer unavailable, presenting original")
                });
                false
            } else {
                true
            }
        });
        slot.send.record(|l| {
            slot.colour.send(l, &slot.stage);
            if let (Some(i), Some(g)) = (&inputs, &slot.guides) {
                g[0].send(l, &i.depth);
                g[1].send(l, &i.vectors);
            }
        })?;
        slot.receive.record(|l| {
            slot.colour.receive(l);
            if let (Some(_), Some(g)) = (&inputs, &slot.guides) {
                g[0].receive(l);
                g[1].receive(l);
            }
        })?;
        let remote = inputs.map(|mut i| {
            let g = slot.guides.as_ref().unwrap();
            let depth = std::mem::replace(&mut i.depth, g[0].local.clone());
            let vectors = std::mem::replace(&mut i.vectors, g[1].local.clone());
            slot.held = Some(Box::new((
                std::mem::replace(&mut i.hold, Box::new(())),
                depth,
                vectors,
            )));
            i
        });
        host.run_own_over_picture(&slot.send.list, &self.ready, serial)?;
        // SAFETY: never submit a wait before the corresponding signal.
        unsafe {
            out.queue.Wait(&self.incoming, serial)?;
        }
        slot.receive.submit(&out.queue)?;
        let picture = HostTexture::own(
            slot.colour.local.clone(),
            D3D12_RESOURCE_STATE_COMMON.0 as u32,
        );
        let guides = remote
            .as_ref()
            .map(|i| (i.serial, i.depth.clone(), i.vectors.clone()));
        slot.result = nr::present(host, &picture, size, format, Some((epoch, remote)));
        let shown = slot.result.as_deref().unwrap_or(&picture);
        let handled = crate::dlssfg::present(
            host,
            swap_chain,
            shown,
            &[],
            size,
            size,
            format,
            plain,
            guides,
        );
        if !handled {
            // Catching up a paced real frame can change the current buffer.
            let back = unsafe {
                swap_chain.GetBuffer::<ID3D12Resource>(swap_chain.GetCurrentBackBufferIndex())?
            };
            let source = &shown.texture;
            let back = &back;
            slot.finish.record(|l| {
                // SAFETY: both resources belong to the display GPU. The result
                // and the unenhanced colour rest in COMMON between submissions.
                unsafe {
                    l.ResourceBarrier(&[
                        transition(
                            back,
                            D3D12_RESOURCE_STATE_PRESENT,
                            D3D12_RESOURCE_STATE_COPY_DEST,
                        ),
                        transition(
                            source,
                            D3D12_RESOURCE_STATE_COMMON,
                            D3D12_RESOURCE_STATE_COPY_SOURCE,
                        ),
                    ]);
                    l.CopyResource(back, source);
                    l.ResourceBarrier(&[
                        transition(
                            source,
                            D3D12_RESOURCE_STATE_COPY_SOURCE,
                            D3D12_RESOURCE_STATE_COMMON,
                        ),
                        transition(
                            back,
                            D3D12_RESOURCE_STATE_COPY_DEST,
                            D3D12_RESOURCE_STATE_PRESENT,
                        ),
                    ]);
                }
            })?;
            slot.finish.submit(&out.queue)?;
        }
        // SAFETY: all consumers of this slot are on this queue.
        unsafe {
            out.queue.Signal(&self.done, serial)?;
        }
        slot.sent = serial;
        self.serial = serial;
        if serial == 1 || serial % 300 == 0 {
            tracing::info!(
                serial,
                guides = slot.held.is_some(),
                neural = slot.result.is_some(),
                ?size,
                "dual GPU: submitted frame to display"
            );
        }
        Ok(handled)
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        if let Err(error) = self.drain() {
            // On device failure retain pending slots until process exit.
            tracing::warn!(%error,"dual GPU: could not drain display");
            std::mem::forget(std::mem::take(&mut self.slots));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn linear(device: &ID3D12Device, bytes: u64, upload: bool) -> WinResult<ID3D12Resource> {
        let heap = D3D12_HEAP_PROPERTIES {
            Type: if upload {
                D3D12_HEAP_TYPE_UPLOAD
            } else {
                D3D12_HEAP_TYPE_READBACK
            },
            CreationNodeMask: 1,
            VisibleNodeMask: 1,
            ..Default::default()
        };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: bytes,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let state = if upload {
            D3D12_RESOURCE_STATE_GENERIC_READ
        } else {
            D3D12_RESOURCE_STATE_COPY_DEST
        };
        let mut r = None;
        // SAFETY: plain staging buffer on this device.
        unsafe {
            device.CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &desc,
                state,
                None,
                &mut r,
            )?;
        }
        r.ok_or_else(Error::empty)
    }

    #[test]
    #[ignore = "run alone with the dual GPU INT8 test profile and Streamline runtimes"]
    fn dual_gpu_int8_display() -> WinResult<()> {
        assert!(crate::streamline::display_int8_fg());
        let ((adapter, _), _) = pair()?;
        crate::streamline::load_dlss_int8();
        let mut render = None;
        // SAFETY: the selected adapter and factory remain live throughout the test.
        unsafe { D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut render)? };
        let output = Output::get(&render.ok_or_else(Error::empty)?)?;
        crate::streamline::init(&output.device);
        assert!(
            crate::streamline::active(),
            "{:?}",
            crate::streamline::status()
        );
        let factory = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))? };
        let _proxy = crate::streamline::upgrade_factory(&factory).expect("display DXGI proxy");
        let (_, _, most) = crate::streamline::dlssg_state().expect("DLSS-G state");
        eprintln!(
            "display {}: up to {most} generated frames",
            adapter_luid(&output.desc)
        );
        assert!(most >= 1);
        Ok(())
    }

    #[test]
    #[ignore = "requires two NVIDIA adapters with a selected display"]
    fn dual_gpu_pixels() -> WinResult<()> {
        let ((render, desc), _) = pair()?;
        // SAFETY: all resource owners survive both queues' completion.
        unsafe {
            let mut src: Option<ID3D12Device> = None;
            D3D12CreateDevice(&render, D3D_FEATURE_LEVEL_12_0, &mut src)?;
            let src = src.ok_or_else(Error::empty)?;
            let dst = Output::new(&src)?;
            let queue: ID3D12CommandQueue = src.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                ..Default::default()
            })?;
            let ready: ID3D12Fence = src.CreateFence(
                0,
                D3D12_FENCE_FLAG_SHARED | D3D12_FENCE_FLAG_SHARED_CROSS_ADAPTER,
            )?;
            let incoming = share(&src, &dst.device, &ready)?;
            let done: ID3D12Fence = dst.device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
            eprintln!(
                "headless {} -> desktop {}",
                adapter_luid(&desc),
                adapter_luid(&dst.desc)
            );
            let mut serial = 0;
            for (w, h, fmt) in [
                (3440, 1440, DXGI_FORMAT_R10G10B10A2_UNORM),
                (2288, 960, DXGI_FORMAT_R32_FLOAT),
                (1728, 720, DXGI_FORMAT_R16G16_FLOAT),
                (127, 65, DXGI_FORMAT_R8G8B8A8_UNORM),
            ] {
                let desc = image(w, h, fmt);
                let rest = if fmt == DXGI_FORMAT_R32_FLOAT || fmt == DXGI_FORMAT_R16G16_FLOAT {
                    D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE
                } else {
                    D3D12_RESOURCE_STATE_COMMON
                };
                let texture = resource(&src, &desc, rest)?;
                let lane = Lane::new(&src, &dst.device, &desc, rest)?;
                let pitch = lane.layout.Footprint.RowPitch as usize;
                let bytes = pitch * h as usize;
                let upload = linear(&src, bytes as u64, true)?;
                let readback = linear(&dst.device, bytes as u64, false)?;
                let tx = Commands::new(&src)?;
                let rx = Commands::new(&dst.device)?;
                for pass in 0..3 {
                    serial += 1;
                    let mut ptr = std::ptr::null_mut();
                    upload.Map(0, None, Some(&mut ptr))?;
                    let pattern = |row: usize| (row * 37 + pass * 71 + 3) as u8;
                    for row in 0..h as usize {
                        std::ptr::write_bytes(
                            ptr.cast::<u8>().add(row * pitch),
                            pattern(row),
                            pitch,
                        );
                    }
                    upload.Unmap(0, None);
                    tx.record(|l| {
                        l.ResourceBarrier(&[transition(
                            &texture,
                            rest,
                            D3D12_RESOURCE_STATE_COPY_DEST,
                        )]);
                        l.CopyTextureRegion(
                            &location(&texture, None),
                            0,
                            0,
                            0,
                            &location(&upload, Some(lane.layout)),
                            None,
                        );
                        l.ResourceBarrier(&[transition(
                            &texture,
                            D3D12_RESOURCE_STATE_COPY_DEST,
                            rest,
                        )]);
                        lane.send(l, &texture);
                    })?;
                    rx.record(|l| {
                        lane.receive(l);
                        l.ResourceBarrier(&[transition(
                            &lane.local,
                            rest,
                            D3D12_RESOURCE_STATE_COPY_SOURCE,
                        )]);
                        l.CopyTextureRegion(
                            &location(&readback, Some(lane.layout)),
                            0,
                            0,
                            0,
                            &location(&lane.local, None),
                            None,
                        );
                        l.ResourceBarrier(&[transition(
                            &lane.local,
                            D3D12_RESOURCE_STATE_COPY_SOURCE,
                            rest,
                        )]);
                    })?;
                    tx.submit(&queue)?;
                    queue.Signal(&ready, serial)?;
                    dst.queue.Wait(&incoming, serial)?;
                    rx.submit(&dst.queue)?;
                    dst.queue.Signal(&done, serial)?;
                    wait(&done, serial)?;
                    readback.Map(0, None, Some(&mut ptr))?;
                    let data = std::slice::from_raw_parts(ptr.cast::<u8>(), bytes);
                    let ok = data.chunks_exact(pitch).enumerate().all(|(row, line)| {
                        line[..w as usize * 4].iter().all(|&b| b == pattern(row))
                    });
                    readback.Unmap(0, None);
                    assert!(ok, "pixel mismatch for {w}x{h} frame {pass}");
                }
                eprintln!("verified {w}x{h} format {} stride {pitch} x3", fmt.0);
            }
        }
        Ok(())
    }

    #[test]
    fn roles_ignore_enumeration_order_and_reject_ambiguity() {
        let (r, d, alias) = ((1, false), (2, true), (2, false));
        assert_eq!(explicit_pair(&[d, r, alias], (1, 2)), Some((1, 0)));
        assert_eq!(explicit_pair(&[alias, r, d], (1, 2)), Some((1, 2)));
        assert_eq!(explicit_pair(&[r, d, r], (1, 2)), None);
        assert_eq!(explicit_pair(&[r, d, d], (1, 2)), None);
        assert_eq!(explicit_pair(&[r, d], (2, 1)), None);
        assert_eq!(explicit_pair(&[r, d], (1, 1)), None);
        assert_eq!(explicit_pair(&[r, d], (1, 3)), None);
    }
}
