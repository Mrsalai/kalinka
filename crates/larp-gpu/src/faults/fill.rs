//! A new texture filled with one loud colour before anything uses it
//! (`LARP_TEXTURE_FILL=1`).
//!
//! A texture lies in a piece of a heap that is not zeroed
//! (`crate::texheap`), so until its own bytes land it shows the texture that
//! lay there before: noise, if that one had another format. Whatever reads a
//! piece too soon, or still reads the texture whose piece was given to
//! another, then shows magenta in place of noise. Noise that stays noise
//! comes from somewhere else.
//!
//! The fill runs on a queue of its own and is waited for, so it is always
//! behind the last and ahead of the first use. That costs time with every
//! streamed texture: for finding faults, not for playing.

use std::sync::{Mutex, OnceLock};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC};

/// Sixteen bytes that repeat to magenta in `format`: one block, two, or
/// whole texels. `None`: a format that is not filled.
fn pattern(format: DXGI_FORMAT) -> Option<[u8; 16]> {
    let twice = |b: [u8; 8]| std::array::from_fn(|i| b[i % 8]);
    let four = |b: [u8; 4]| std::array::from_fn(|i| b[i % 4]);
    // Both end colours are red and blue at full, every texel the first.
    let color = [0x1F, 0xF8, 0x1F, 0xF8, 0, 0, 0, 0];
    let full = [0xFF, 0xFF, 0, 0, 0, 0, 0, 0];
    let full_signed = [0x7F, 0x7F, 0, 0, 0, 0, 0, 0];
    Some(match format.0 {
        // BC1; BC2 with its alpha as bits, BC3 with two ends.
        70..=72 => twice(color),
        73..=75 => std::array::from_fn(|i| if i < 8 { 0xFF } else { color[i - 8] }),
        76..=78 => std::array::from_fn(|i| if i < 8 { full[i] } else { color[i - 8] }),
        // BC4 and BC5.
        79 | 80 | 82 | 83 => twice(full),
        81 | 84 => twice(full_signed),
        // BC6H, mode 11 (five bits, then ends of ten): no first subset's
        // difference, so both ends are written whole.
        94..=96 => bits(&[(3, 5), (0x1E0, 10), (0, 10), (0x1E0, 10), (0x1E0, 10), (0, 10), (0x1E0, 10)]),
        // BC7, mode 6: ends of seven bits and one shared low bit each.
        97..=99 => bits(&[
            (1 << 6, 7),
            (127, 7), (127, 7), (0, 7), (0, 7), (127, 7), (127, 7), (127, 7), (127, 7),
            (1, 1), (1, 1),
        ]),
        27..=32 | 87 | 88 | 90..=93 => four([0xFF, 0, 0xFF, 0xFF]),
        // R16G16B16A16_FLOAT, R11G11B10_FLOAT.
        10 => twice([0, 0x3C, 0, 0, 0, 0x3C, 0, 0x3C]),
        26 => four((0x3C0u32 | 0x1E0 << 22).to_le_bytes()),
        48..=50 => four([0xFF, 0, 0xFF, 0]),
        60..=62 | 65 => [0xFF; 16],
        _ => return None,
    })
}

/// `fields` as (value, width), from the lowest bit on.
fn bits(fields: &[(u128, u32)]) -> [u8; 16] {
    let (mut all, mut at) = (0u128, 0);
    for &(value, width) in fields {
        all |= value << at;
        at += width;
    }
    all.to_le_bytes()
}

/// The queue the fills run on.
struct Filler {
    queue: ID3D12CommandQueue,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    value: u64,
    /// Upload memory full of one pattern, by pattern, with its size.
    sources: Vec<([u8; 16], ID3D12Resource, u64)>,
}
// SAFETY: D3D12 objects are free-threaded, and the lists are used under the
// lock around the whole.
unsafe impl Send for Filler {}

fn barrier(texture: &ID3D12Resource, from: D3D12_RESOURCE_STATES, to: D3D12_RESOURCE_STATES) -> D3D12_RESOURCE_BARRIER {
    crate::host::transition(texture, from, to)
}

impl Filler {
    fn new(device: &ID3D12Device) -> windows::core::Result<Self> {
        // (A queue that may use a texture in any state it was made in.)
        let desc = D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() };
        // SAFETY: plain object creation on a live device.
        unsafe {
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
            let list: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)?;
            list.Close()?;
            Ok(Self {
                queue: device.CreateCommandQueue(&desc)?,
                allocator,
                list,
                fence: device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?,
                value: 0,
                sources: Vec::new(),
            })
        }
    }

    /// Upload memory with `pattern` all over, `bytes` of it at least.
    fn source(&mut self, device: &ID3D12Device, pattern: [u8; 16], bytes: u64) -> windows::core::Result<ID3D12Resource> {
        if let Some((_, buffer, _)) = self.sources.iter().find(|(p, _, size)| *p == pattern && *size >= bytes) {
            return Ok(buffer.clone());
        }
        let size = bytes.next_multiple_of(1 << 20);
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: size,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_UPLOAD, ..Default::default() };
        let mut made: Option<ID3D12Resource> = None;
        let mut data = std::ptr::null_mut();
        // SAFETY: a live device; the buffer is mapped whole and written
        // within its size.
        unsafe {
            device.CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &desc,
                D3D12_RESOURCE_STATE_GENERIC_READ,
                None,
                &mut made,
            )?;
            let made = made.as_ref().ok_or_else(windows::core::Error::empty)?;
            made.Map(0, None, Some(&mut data))?;
            for at in (0..size as usize).step_by(16) {
                data.cast::<u8>().add(at).cast::<[u8; 16]>().write_unaligned(pattern);
            }
            made.Unmap(0, None);
        }
        let made = made.ok_or_else(windows::core::Error::empty)?;
        self.sources.retain(|(p, ..)| *p != pattern);
        self.sources.push((pattern, made.clone(), size));
        Ok(made)
    }

    /// Every level and slice of `texture`, which is in `state` and stays so.
    fn fill(
        &mut self,
        device: &ID3D12Device,
        texture: &ID3D12Resource,
        state: D3D12_RESOURCE_STATES,
        pattern: [u8; 16],
    ) -> windows::core::Result<()> {
        // SAFETY: a live texture.
        let desc = unsafe { texture.GetDesc() };
        let slices = if desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D { 1 } else { u32::from(desc.DepthOrArraySize) };
        let count = u32::from(desc.MipLevels) * slices;
        let footprints: Vec<_> = (0..count)
            .map(|sub| {
                let (mut at, mut bytes) = (D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(), 0);
                // SAFETY: outputs for one subresource.
                unsafe { device.GetCopyableFootprints(&desc, sub, 1, 0, Some(&mut at), None, None, Some(&mut bytes)) };
                (at, bytes)
            })
            .collect();
        let most = footprints.iter().map(|(_, bytes)| *bytes).filter(|&b| b != u64::MAX).max().unwrap_or(0);
        if most == 0 {
            return Err(windows::core::Error::empty());
        }
        let source = self.source(device, pattern, most)?;
        // SAFETY: the list is ours and closed, its last run waited for; the
        // copies lie in the source, which lives until they are done.
        unsafe {
            self.allocator.Reset()?;
            self.list.Reset(&self.allocator, None)?;
            let moves = state != D3D12_RESOURCE_STATE_COPY_DEST;
            if moves {
                self.list.ResourceBarrier(&[barrier(texture, state, D3D12_RESOURCE_STATE_COPY_DEST)]);
            }
            for (sub, (footprint, _)) in (0..).zip(&footprints) {
                let to = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(texture),
                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: sub },
                };
                let from = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&source),
                    Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: *footprint },
                };
                self.list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
            }
            if moves {
                self.list.ResourceBarrier(&[barrier(texture, D3D12_RESOURCE_STATE_COPY_DEST, state)]);
            }
            self.list.Close()?;
            self.queue.ExecuteCommandLists(&[Some(windows::core::Interface::cast(&self.list)?)]);
            self.value += 1;
            self.queue.Signal(&self.fence, self.value)?;
            // (With no event the call returns once the value has passed.)
            self.fence.SetEventOnCompletion(self.value, HANDLE::default())
        }
    }
}

/// Whether a texture of `desc` is one to fill, and with what.
fn taken(desc: &D3D12_RESOURCE_DESC) -> Option<[u8; 16]> {
    let drawn = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET.0 | D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL.0;
    (desc.Flags.0 & drawn == 0 && desc.SampleDesc.Count == 1).then(|| pattern(desc.Format)).flatten()
}

/// `texture` was just placed in a heap, in `state`, and nothing names it yet.
pub(crate) fn fresh(device: &ID3D12Device, texture: &ID3D12Resource, state: D3D12_RESOURCE_STATES) {
    if super::mode(super::Switch::TextureFill) != super::Mode::On {
        return;
    }
    static FILLER: OnceLock<Option<Mutex<Filler>>> = OnceLock::new();
    // SAFETY: a live texture.
    let desc = unsafe { texture.GetDesc() };
    let filler = FILLER.get_or_init(|| match Filler::new(device) {
        Ok(filler) => Some(Mutex::new(filler)),
        Err(error) => {
            tracing::error!(%error, "picture faults: new textures are not filled");
            None
        }
    });
    let filled = match (filler, taken(&desc)) {
        (Some(filler), Some(pattern)) => {
            filler.lock().unwrap_or_else(|e| e.into_inner()).fill(device, texture, state, pattern).is_ok()
        }
        _ => false,
    };
    super::add(if filled { super::N::Filled } else { super::N::NotFilled }, 1);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(block: [u8; 16], at: u32, width: u32) -> u128 {
        u128::from_le_bytes(block) >> at & ((1 << width) - 1)
    }

    #[test]
    fn the_blocks_say_magenta() {
        let bc7 = pattern(DXGI_FORMAT(98)).unwrap();
        assert_eq!(field(bc7, 0, 7), 1 << 6, "mode 6: six zeros, then a one");
        let ends: Vec<_> = (0..8).map(|i| field(bc7, 7 + i * 7, 7)).collect();
        assert_eq!(ends, [127, 127, 0, 0, 127, 127, 127, 127], "r, g, b, a, two of each");
        assert_eq!(field(bc7, 65, 63), 0, "every texel the first end");
        let bc6 = pattern(DXGI_FORMAT(95)).unwrap();
        assert_eq!(field(bc6, 0, 5), 3, "mode 11");
        let ends: Vec<_> = (0..6).map(|i| field(bc6, 5 + i * 10, 10)).collect();
        assert_eq!(ends, [0x1E0, 0, 0x1E0, 0x1E0, 0, 0x1E0]);
        let bc1 = pattern(DXGI_FORMAT(71)).unwrap();
        assert_eq!(bc1[..8], bc1[8..], "two blocks");
        assert_eq!(u16::from_le_bytes([bc1[0], bc1[1]]), 31 << 11 | 31);
    }

    #[test]
    fn targets_and_unknown_formats_are_left_alone() {
        let mut desc = D3D12_RESOURCE_DESC {
            Format: DXGI_FORMAT(98),
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        assert!(taken(&desc).is_some());
        desc.Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
        assert!(taken(&desc).is_none());
        desc.Flags = D3D12_RESOURCE_FLAG_NONE;
        desc.Format = DXGI_FORMAT(41);
        assert!(taken(&desc).is_none());
    }

    /// On the card: every level and slice holds the pattern, read back by
    /// the filler's own queue, in the state the streamed textures have.
    #[test]
    #[ignore = "needs a D3D12 device"]
    fn a_texture_is_filled_on_the_card() {
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: D3D12 calls on objects of this test.
        unsafe {
            D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device).expect("D3D12 device");
            let device = device.unwrap();
            let mut filler = Filler::new(&device).unwrap();
            let buffer = |kind, size: u64, state| {
                let desc = D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                    Width: size,
                    Height: 1,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                    ..Default::default()
                };
                let heap = D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() };
                let mut made: Option<ID3D12Resource> = None;
                device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut made).unwrap();
                made.unwrap()
            };
            for (format, state) in
                [(98, D3D12_RESOURCE_STATE_COMMON), (71, D3D12_RESOURCE_STATE_COPY_DEST), (95, D3D12_RESOURCE_STATE_COMMON), (28, D3D12_RESOURCE_STATE_COPY_DEST)]
            {
                let desc = D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                    Width: 256,
                    Height: 128,
                    DepthOrArraySize: 2,
                    MipLevels: 9,
                    Format: DXGI_FORMAT(format),
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    ..Default::default()
                };
                let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
                let mut texture: Option<ID3D12Resource> = None;
                device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut texture).unwrap();
                let texture = texture.unwrap();
                let pattern = taken(&desc).unwrap();
                filler.fill(&device, &texture, state, pattern).unwrap();
                for sub in [0, 3, 8, 17] {
                    let (mut at, mut rows, mut row, mut bytes) = (D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(), 0, 0, 0);
                    device.GetCopyableFootprints(&desc, sub, 1, 0, Some(&mut at), Some(&mut rows), Some(&mut row), Some(&mut bytes));
                    let back = buffer(D3D12_HEAP_TYPE_READBACK, bytes, D3D12_RESOURCE_STATE_COPY_DEST);
                    filler.allocator.Reset().unwrap();
                    filler.list.Reset(&filler.allocator, None).unwrap();
                    filler.list.ResourceBarrier(&[barrier(&texture, state, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
                    let from = D3D12_TEXTURE_COPY_LOCATION {
                        pResource: std::mem::transmute_copy(&texture),
                        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: sub },
                    };
                    let to = D3D12_TEXTURE_COPY_LOCATION {
                        pResource: std::mem::transmute_copy(&back),
                        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: at },
                    };
                    filler.list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
                    filler.list.ResourceBarrier(&[barrier(&texture, D3D12_RESOURCE_STATE_COPY_SOURCE, state)]);
                    filler.list.Close().unwrap();
                    filler.queue.ExecuteCommandLists(&[Some(windows::core::Interface::cast(&filler.list).unwrap())]);
                    filler.value += 1;
                    filler.queue.Signal(&filler.fence, filler.value).unwrap();
                    filler.fence.SetEventOnCompletion(filler.value, HANDLE::default()).unwrap();
                    let mut data = std::ptr::null_mut();
                    back.Map(0, None, Some(&mut data)).unwrap();
                    for y in 0..rows as usize {
                        let line = std::slice::from_raw_parts(data.cast::<u8>().add(y * at.Footprint.RowPitch as usize), row as usize);
                        assert!(line.iter().enumerate().all(|(i, b)| *b == pattern[i % 16]), "format {format} sub {sub} row {y}");
                    }
                    back.Unmap(0, None);
                }
            }
        }
    }
}
