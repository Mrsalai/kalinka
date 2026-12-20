//! The reflection rays' hit distance for Ray Reconstruction (#4000), copied
//! where the title's temporal resolve (`CS_TemporalResolve2_Opaque`,
//! `71883e40620a567a`) reads it: table 1, dword 16, distance in red, of which
//! the rays fill the top-left traced size (table 0, dword 1032). The title
//! releases and reuses that memory before the DLSS evaluate, so the texture
//! itself cannot be handed over later. A ring of copies keeps a list still
//! on the card reading one while the next frame writes another.

use std::sync::Mutex;

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::host::HostList;
use crate::object::This;

const RING: usize = 4;
const REST: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_ALL_SHADER_RESOURCE;

/// The format of the copy of a source in `format`: the typed format of a
/// float distance (a typeless source is copied into its typed sibling), or
/// none for a format that cannot hold one.
pub(super) fn copy_format(format: u32) -> Option<u32> {
    match format {
        // R16G16B16A16_TYPELESS / _FLOAT
        9 | 10 => Some(10),
        // R32_TYPELESS / R32_FLOAT
        39 | 41 => Some(41),
        // R16_TYPELESS / R16_FLOAT
        53 | 54 => Some(54),
        _ => None,
    }
}

/// The traced size from the resolve's constants (two floats), inside a
/// texture of `texture`: none where the constants are absent or not a size.
pub(super) fn traced_size(words: &[u32], texture: [u32; 2]) -> Option<[u32; 2]> {
    let [w, h] = [*words.first()?, *words.get(1)?].map(f32::from_bits);
    if !(w.is_finite() && h.is_finite() && w >= 1.0 && h >= 1.0) {
        return None;
    }
    let size = [(w.round() as u32).min(texture[0]), (h.round() as u32).min(texture[1])];
    (size[0] > 0 && size[1] > 0).then_some(size)
}

/// The ring slot of frame `frame`.
fn slot(frame: u64) -> usize {
    (frame % RING as u64) as usize
}

/// The copy noted last, if its frame is in `fresh`.
fn latest_in(noted: Option<(usize, u64)>, fresh: &std::ops::RangeInclusive<u64>) -> Option<usize> {
    noted.filter(|(_, frame)| fresh.contains(frame)).map(|(slot, _)| slot)
}

struct Copies {
    size: [u32; 2],
    format: u32,
    textures: [Option<ID3D12Resource>; RING],
    noted: Option<(usize, u64)>,
}

struct Held(Option<Copies>);
// SAFETY: D3D12 resources are free-threaded; reached under `COPIES`' lock.
unsafe impl Send for Held {}
static COPIES: Mutex<Held> = Mutex::new(Held(None));

fn create(device: &ID3D12Device, size: [u32; 2], format: u32) -> windows::core::Result<ID3D12Resource> {
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let mut texture: Option<ID3D12Resource> = None;
    // SAFETY: a committed texture of the layer's own.
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: u64::from(size[0]),
                Height: size[1],
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: DXGI_FORMAT(format as i32),
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                ..Default::default()
            },
            REST,
            None,
            &mut texture,
        )?;
    }
    let texture = texture.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;
    crate::hostmem::committed(crate::hostmem::Pool::RayReconstruction, &heap, &texture);
    Ok(texture)
}

/// The copy for frame `frame` of `size` and `format`: the ring made again
/// where the size or format changed (lists that name the old ones keep them).
fn target(device: &ID3D12Device, size: [u32; 2], format: u32, frame: u64) -> Option<(usize, ID3D12Resource)> {
    let mut held = COPIES.lock().unwrap_or_else(|e| e.into_inner());
    let copies = match held.0.take().filter(|c| c.size == size && c.format == format) {
        Some(c) => held.0.insert(c),
        None => held.0.insert(Copies { size, format, textures: Default::default(), noted: None }),
    };
    let i = slot(frame);
    if copies.textures[i].is_none() {
        match create(device, size, format) {
            Ok(t) => {
                tracing::info!(?size, format, slot = i, "Ray Reconstruction: hit distance copy made");
                copies.textures[i] = Some(t);
            }
            Err(e) => {
                tracing::warn!(?size, format, "Ray Reconstruction: hit distance copy not made: {e}");
                return None;
            }
        }
    }
    copies.textures[i].clone().map(|t| (i, t))
}

fn note(slot: usize, frame: u64) {
    if let Some(c) = COPIES.lock().unwrap_or_else(|e| e.into_inner()).0.as_mut() {
        c.noted = Some((slot, frame));
    }
}

/// Copies the traced part of title texture `resource` (read by the dispatch
/// recorded next on `list`) into this frame's copy. `words`: the resolve's
/// constants at table 0, dword 1032.
pub(crate) fn copy(list: &HostList, resource: usize, words: &[u32]) {
    use crate::barriers::{ACCESS_COPY_SOURCE, ACCESS_SHADER_RESOURCE, around, holds, record_textures};
    let this = resource as This;
    let Some(source) = crate::resource::host_copy(this) else { return };
    let Some(host) = crate::host::host() else { return };
    // SAFETY: a live resource.
    let desc = unsafe { source.texture.GetDesc() };
    let Some(format) = copy_format(desc.Format.0 as u32) else {
        static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
            tracing::warn!(format = desc.Format.0, "Ray Reconstruction: hit distance source has an unexpected format; not copied");
        }
        return;
    };
    let Ok(width) = u32::try_from(desc.Width) else { return };
    let Some(size) = traced_size(words, [width, desc.Height]) else { return };
    let frame = crate::queue::presented() + 1;
    let Some((slot, copy)) = target(&host.device, size, format, frame) else { return };
    // A texture the layer holds in a legacy state is moved by `uses`; the
    // title's own (enhanced layouts) around the copy, where its layout now
    // does not allow the read.
    let (mut read, mut restore) = (Vec::new(), Vec::new());
    if source.rest().is_none() {
        let Some(layout) = list.layout_of_now(&source, 0) else { return };
        if !holds(layout, ACCESS_COPY_SOURCE) {
            let [mut to, mut back] = around(&source.texture, [0, 0, 0, 0, 0, 0], layout, ACCESS_COPY_SOURCE);
            if holds(layout, ACCESS_SHADER_RESOURCE) {
                to.access[0] = ACCESS_SHADER_RESOURCE;
                back.access[1] = ACCESS_SHADER_RESOURCE;
            }
            read.push(to);
            restore.push(back);
        }
    }
    list.note_gpu_work();
    list.uses(this, &source, ACCESS_COPY_SOURCE);
    list.flush_pending_barriers();
    record_textures(&list.list, &read);
    let to = D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: a borrowed pointer; the location never releases it.
        pResource: unsafe { std::mem::transmute_copy(&copy) },
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
    };
    let from = D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: as above.
        pResource: unsafe { std::mem::transmute_copy(&source.texture) },
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
    };
    let region = D3D12_BOX { left: 0, top: 0, front: 0, right: size[0], bottom: size[1], back: 1 };
    // SAFETY: the source is copy-readable here, the copy rests in `REST`
    // and goes back to it; both are kept by the list.
    unsafe {
        list.list.ResourceBarrier(&[crate::host::transition(&copy, REST, D3D12_RESOURCE_STATE_COPY_DEST)]);
        list.list.CopyTextureRegion(&to, 0, 0, 0, &from, Some(&region));
        list.list.ResourceBarrier(&[crate::host::transition(&copy, D3D12_RESOURCE_STATE_COPY_DEST, REST)]);
    }
    record_textures(&list.list, &restore);
    // The dispatch recorded next reads it through a shader view, as bound.
    const SHADER_READ: u32 = 0x40 | 0x80;
    list.uses(this, &source, SHADER_READ);
    list.flush_pending_barriers();
    list.keep(&copy);
    note(slot, frame);
    static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
        tracing::info!(?size, format, "Ray Reconstruction: copying the reflection hit distance at the temporal resolve");
    }
}

/// The copy noted last, if it was made in a frame of `fresh`.
pub(super) fn latest(fresh: &std::ops::RangeInclusive<u64>) -> Option<ID3D12Resource> {
    let held = COPIES.lock().unwrap_or_else(|e| e.into_inner());
    let copies = held.0.as_ref()?;
    latest_in(copies.noted, fresh).and_then(|i| copies.textures[i].clone())
}

/// Forgets the noted copy unless it was made in frame `keep_frame`.
pub(super) fn reset(keep_frame: Option<u64>) {
    if let Some(c) = COPIES.lock().unwrap_or_else(|e| e.into_inner()).0.as_mut() {
        let _ = c.noted.take_if(|(_, frame)| Some(*frame) != keep_frame);
    }
}

/// Drops the copies (lists that still name them keep them).
pub(super) fn release() {
    let held = COPIES.lock().unwrap_or_else(|e| e.into_inner()).0.take();
    drop(held);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(w: f32, h: f32) -> [u32; 2] {
        [w.to_bits(), h.to_bits()]
    }

    #[test]
    fn traced_size_is_read_from_the_constants_inside_the_texture() {
        // Medium/High GI: the rays fill the top-left quarter.
        assert_eq!(traced_size(&words(960.0, 540.0), [1920, 1080]), Some([960, 540]));
        assert_eq!(traced_size(&words(1920.0, 1080.0), [1920, 1080]), Some([1920, 1080]));
        assert_eq!(traced_size(&words(4000.0, 540.0), [1920, 1080]), Some([1920, 540]));
        assert_eq!(traced_size(&words(959.6, 540.2), [1920, 1080]), Some([960, 540]));
    }

    #[test]
    fn no_traced_size_from_absent_or_bad_constants() {
        assert_eq!(traced_size(&[], [1920, 1080]), None);
        assert_eq!(traced_size(&[960.0f32.to_bits()], [1920, 1080]), None);
        assert_eq!(traced_size(&words(0.0, 540.0), [1920, 1080]), None);
        assert_eq!(traced_size(&words(f32::NAN, 540.0), [1920, 1080]), None);
        assert_eq!(traced_size(&words(960.0, f32::INFINITY), [1920, 1080]), None);
        assert_eq!(traced_size(&words(-960.0, 540.0), [1920, 1080]), None);
    }

    #[test]
    fn copies_are_typed_float_formats() {
        assert_eq!(copy_format(9), Some(10));
        assert_eq!(copy_format(10), Some(10));
        assert_eq!(copy_format(39), Some(41));
        assert_eq!(copy_format(41), Some(41));
        assert_eq!(copy_format(53), Some(54));
        assert_eq!(copy_format(54), Some(54));
        // R11G11B10, R8G8B8A8_UNORM, D32_FLOAT: not a distance.
        for other in [26, 28, 40] {
            assert_eq!(copy_format(other), None);
        }
    }

    #[test]
    fn a_frame_reads_the_copy_of_its_own_frame_while_fresh() {
        assert_ne!(slot(10), slot(11));
        assert_eq!(slot(10), slot(10 + RING as u64));
        let fresh = 6..=10;
        assert_eq!(latest_in(Some((slot(10), 10)), &fresh), Some(slot(10)));
        assert_eq!(latest_in(Some((slot(6), 6)), &fresh), Some(slot(6)));
        assert_eq!(latest_in(Some((slot(5), 5)), &fresh), None, "a copy older than the window is not used");
        assert_eq!(latest_in(None, &fresh), None);
    }
}
