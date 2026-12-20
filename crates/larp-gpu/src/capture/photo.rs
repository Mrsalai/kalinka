//! One-shot photo mode capture. The presenter only supplies a completed
//! readback. Mapping, pixel conversion and PNG compression run on the caller.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

use anyhow::{Result, bail, ensure};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_PLACED_SUBRESOURCE_FOOTPRINT, D3D12_RESOURCE_BARRIER, D3D12_RESOURCE_BARRIER_0,
    D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, D3D12_RESOURCE_BARRIER_FLAG_NONE,
    D3D12_RESOURCE_BARRIER_TYPE_TRANSITION, D3D12_RESOURCE_BARRIER_TYPE_UAV,
    D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
    D3D12_RESOURCE_TRANSITION_BARRIER, D3D12_RESOURCE_UAV_BARRIER, ID3D12Device,
    ID3D12GraphicsCommandList, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::*;

const PRESENT_TIMEOUT: Duration = Duration::from_secs(2);

/// Whether photographer-grade linear float OpenEXR (`.exr`) capture is enabled
/// (`LARP_PHOTO_RAW=1`).
pub fn raw_enabled() -> bool {
    std::env::var_os("LARP_PHOTO_RAW")
        .is_some_and(|v| v != "0" && !v.is_empty() && !v.eq_ignore_ascii_case("false"))
}

/// Whether Capture One / Photoshop–ready auto-metered 16-bit wide-latitude TIFF
/// (`.tif`) capture is enabled (`LARP_PHOTO_TIFF=1`).
pub fn tiff_enabled() -> bool {
    std::env::var_os("LARP_PHOTO_TIFF")
        .is_some_and(|v| v != "0" && !v.is_empty() && !v.eq_ignore_ascii_case("false"))
}

/// Optional photo resolution multiplier (`LARP_PHOTO_SCALE`, clamped to `1.0..=4.0`).
/// Values > 1.0 apply high-precision linear-light Lanczos-3 upscaling to both
/// the `.exr` RAW and `.png` output (e.g. `2` produces 3840x2160 from 1080p).
pub fn photo_scale() -> f32 {
    std::env::var("LARP_PHOTO_SCALE")
        .ok()
        .and_then(|s| s.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite() && *v >= 1.0)
        .map_or(1.0, |v| v.clamp(1.0, 4.0))
}

/// Pre-tonemap linear HDR scene buffer captured directly from the DLSS output
/// before tonemapping and before any UI/HUD/phone overlays.
pub(crate) struct RawSceneReadback {
    pub(crate) buffer: ID3D12Resource,
    pub(crate) footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
    pub(crate) pre_exposure: f32,
}

static RAW_REQUESTED: AtomicBool = AtomicBool::new(false);
static RAW_SLOT: Mutex<Option<RawSceneReadback>> = Mutex::new(None);

/// Held by `HostList::hold(...)` so the readback buffer is only published to
/// `RAW_SLOT` once the GPU has completely finished executing the DLSS command
/// list and `HostList` retires/resets it. Eliminates partial/black scanlines.
pub(crate) struct RawSceneCompletion(Option<RawSceneReadback>);

// SAFETY: `ID3D12Resource` is thread-safe (COM agile / free-threaded).
unsafe impl Send for RawSceneCompletion {}

impl Drop for RawSceneCompletion {
    fn drop(&mut self) {
        if let Some(rb) = self.0.take() {
            let mut slot = RAW_SLOT.lock().unwrap_or_else(|e| e.into_inner());
            *slot = Some(rb);
        }
    }
}

/// Called right after DLSS writes its full-resolution linear HDR output buffer.
/// Fast-path is a single relaxed atomic load (~0 ns when no photo is pending).
/// Returns a completion guard that MUST be passed to `HostList::hold(...)` so
/// the readback buffer is only exposed after the GPU finishes `CopyTextureRegion`.
pub(crate) fn maybe_capture_dlss_output(
    list: &ID3D12GraphicsCommandList,
    out: &ID3D12Resource,
    pre_exposure: f32,
) -> Option<RawSceneCompletion> {
    if !RAW_REQUESTED.load(Relaxed) {
        return None;
    }
    if !RAW_REQUESTED.swap(false, Relaxed) {
        return None;
    }
    let mut device: Option<ID3D12Device> = None;
    // SAFETY: live D3D12 resource; queries owning ID3D12Device.
    if unsafe { out.GetDevice(&mut device) }.is_err() {
        return None;
    }
    let device = device?;
    let uav_flush = D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            UAV: std::mem::ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER {
                pResource: unsafe { std::mem::transmute_copy(out) },
            }),
        },
    };
    let to_copy = D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: unsafe { std::mem::transmute_copy(out) },
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                StateAfter: D3D12_RESOURCE_STATE_COPY_SOURCE,
            }),
        },
    };
    let to_uav = D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: unsafe { std::mem::transmute_copy(out) },
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: D3D12_RESOURCE_STATE_COPY_SOURCE,
                StateAfter: D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            }),
        },
    };
    // SAFETY: open graphics command list and valid resource in UNORDERED_ACCESS state.
    let readback = unsafe {
        list.ResourceBarrier(&[uav_flush, to_copy]);
        let rb = super::read_back(&device, list, out);
        list.ResourceBarrier(&[to_uav]);
        rb
    };
    readback.map(|(buffer, footprint)| {
        RawSceneCompletion(Some(RawSceneReadback {
            buffer,
            footprint,
            pre_exposure,
        }))
    })
}

pub(crate) fn has_raw_scene() -> bool {
    RAW_SLOT.lock().unwrap_or_else(|e| e.into_inner()).is_some()
}

pub(crate) fn take_raw_scene() -> Option<RawSceneReadback> {
    let mut slot = RAW_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    slot.take()
}

pub(crate) struct PhotoFrame {
    pub(crate) buffer: ID3D12Resource,
    pub(crate) footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
    pub(crate) hdr_paper_white: Option<f32>,
    pub(crate) raw_scene: Option<RawSceneReadback>,
}

/// Captured full-resolution photo bundle: always includes a `.png`, plus
/// optional 32-bit float linear OpenEXR (`.exr`, `LARP_PHOTO_RAW=1`) and/or
/// auto-metered 16-bit wide-latitude TIFF (`.tif`, `LARP_PHOTO_TIFF=1`).
pub struct CapturedPhoto {
    pub id: u64,
    pub png: Vec<u8>,
    pub exr: Option<Vec<u8>>,
    pub tiff: Option<Vec<u8>>,
    pub width: u32,
    pub height: u32,
    pub pre_tonemap_hdr: bool,
}

pub(crate) struct PendingPhoto {
    pub(crate) sender: Sender<PhotoFrame>,
    pub(crate) scene_only: bool,
    pub(crate) want_raw: bool,
    pub(crate) skips: u8,
}

struct PhotoRequests {
    pending: AtomicBool,
    next: AtomicU64,
    slot: Mutex<Option<(u64, PendingPhoto)>>,
}

impl PhotoRequests {
    const fn new() -> Self {
        Self {
            pending: AtomicBool::new(false),
            next: AtomicU64::new(0),
            slot: Mutex::new(None),
        }
    }

    fn request(&self, scene_only: bool, want_raw: bool) -> Result<(u64, Receiver<PhotoFrame>)> {
        let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        ensure!(slot.is_none(), "a photo is already waiting for a frame");
        let id = self.next.fetch_add(1, Relaxed);
        let (send, receive) = mpsc::channel();
        *slot = Some((
            id,
            PendingPhoto {
                sender: send,
                scene_only,
                want_raw,
                skips: 0,
            },
        ));
        if want_raw {
            // Clear any stale raw buffer and arm the next DLSS dispatch.
            let _ = take_raw_scene();
            RAW_REQUESTED.store(true, Relaxed);
        }
        self.pending.store(true, Relaxed);
        Ok((id, receive))
    }

    fn wait(
        &self,
        id: u64,
        receive: Receiver<PhotoFrame>,
        timeout: Duration,
    ) -> Result<PhotoFrame> {
        match receive.recv_timeout(timeout) {
            Ok(photo) => Ok(photo),
            Err(RecvTimeoutError::Disconnected) => bail!("could not read back the presented frame"),
            Err(RecvTimeoutError::Timeout) => {
                // The presenter may already own our sender and a retry may be queued.
                drop(self.clear_if(|pending_id| pending_id == id));
                RAW_REQUESTED.store(false, Relaxed);
                bail!(
                    "no photo frame read back within {} seconds",
                    timeout.as_secs()
                );
            }
        }
    }

    fn take(&self) -> Option<PendingPhoto> {
        if !self.pending.load(Relaxed) {
            return None;
        }
        let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, pending)) = slot.as_mut() {
            // Wait up to 8 presents for the DLSS command list to finish executing
            // on the GPU and publish its completed readback via RawSceneCompletion.
            if pending.want_raw && crate::dlss::on() && !has_raw_scene() && pending.skips < 8 {
                pending.skips += 1;
                return None;
            }
        }
        self.pending.store(false, Relaxed);
        slot.take().map(|(_, pending)| pending)
    }

    fn clear_if(&self, matches: impl FnOnce(u64) -> bool) -> Option<PendingPhoto> {
        let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        if slot.as_ref().is_some_and(|(id, _)| matches(*id)) {
            self.pending.store(false, Relaxed);
            return slot.take().map(|(_, pending)| pending);
        }
        None
    }
}

static PHOTOS: PhotoRequests = PhotoRequests::new();

pub(crate) fn claim_pending() -> Option<PendingPhoto> {
    PHOTOS.take()
}

/// Wait up to two seconds for a presented frame, then encode it at full
/// resolution as an SDR PNG. Returns the request number and file bytes.
pub fn capture_png() -> Result<(u64, Vec<u8>)> {
    let captured = capture_photo()?;
    Ok((captured.id, captured.png))
}

/// Captures a Photo Mode frame: returns `.png`, plus optional `.exr`
/// (`LARP_PHOTO_RAW=1`) and/or 16-bit auto-metered `.tif` (`LARP_PHOTO_TIFF=1`),
/// applying `LARP_PHOTO_SCALE` if > 1.0.
pub fn capture_photo() -> Result<CapturedPhoto> {
    let want_exr = raw_enabled();
    let want_tiff = tiff_enabled();
    let want_hdr = want_exr || want_tiff;
    let scale = photo_scale();
    let (id, receive) = PHOTOS.request(false, want_hdr)?;
    let photo = PHOTOS.wait(id, receive, PRESENT_TIMEOUT)?;
    photo.encode_bundle(id, want_exr, want_tiff, scale, false)
}

/// Captures a UI-free scene frame (for in-game Phone Camera and Handheld Camera):
/// prefers the pre-tonemap linear HDR DLSS output, falling back to the UI-free
/// scene plane. Returns `.png` + optional `.exr`/`.tif`, scaled by `LARP_PHOTO_SCALE`.
pub fn capture_raw_scene() -> Result<CapturedPhoto> {
    let want_exr = raw_enabled();
    let want_tiff = tiff_enabled();
    let scale = photo_scale();
    let (id, receive) = PHOTOS.request(true, true)?;
    let photo = PHOTOS.wait(id, receive, PRESENT_TIMEOUT)?;
    photo.encode_bundle(id, want_exr, want_tiff, scale, true)
}

fn pixel_size(format: DXGI_FORMAT) -> Result<usize> {
    match format {
        DXGI_FORMAT_R8G8B8A8_UNORM
        | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB
        | DXGI_FORMAT_B8G8R8A8_UNORM
        | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB
        | DXGI_FORMAT_R10G10B10A2_UNORM => Ok(4),
        DXGI_FORMAT_R16G16B16A16_FLOAT => Ok(8),
        _ => bail!("unsupported screenshot format {}", format.0),
    }
}

impl PhotoFrame {
    fn rows(&self) -> Result<super::PngRows> {
        let format = self.footprint.Footprint.Format;
        let pixel_size = pixel_size(format)?;
        let pq = self.hdr_paper_white.map(pq_table);
        super::with_read_back(
            &self.buffer,
            &self.footprint,
            pixel_size,
            |width, height, pitch, rows| {
                super::png_rows(width, height, pitch, rows, 1, pixel_size, |p| {
                    photo_pixel(format, p, pq.as_ref())
                })
            },
        )
    }

    fn decode_backbuffer_linear(&self) -> Result<(u32, u32, Vec<[f32; 3]>)> {
        let format = self.footprint.Footprint.Format;
        let pixel_size = super::exr::float_pixel_size(format)?;
        let pq = self.hdr_paper_white.map(pq_table);
        super::with_read_back(
            &self.buffer,
            &self.footprint,
            pixel_size,
            |width, height, pitch, rows| {
                let rgb = super::exr::decode_linear_rgb(
                    format,
                    width,
                    height,
                    pitch,
                    rows,
                    pq.as_ref(),
                    1.0,
                )?;
                Ok((width, height, rgb))
            },
        )
    }

    fn decode_raw_scene_linear(&self) -> Option<Result<(u32, u32, Vec<[f32; 3]>)>> {
        let raw = self.raw_scene.as_ref()?;
        let format = raw.footprint.Footprint.Format;
        let pixel_size = match super::exr::float_pixel_size(format) {
            Ok(n) => n,
            Err(e) => return Some(Err(e)),
        };
        let inv_exp = if raw.pre_exposure.is_finite() && raw.pre_exposure > 0.0 {
            1.0 / raw.pre_exposure
        } else {
            1.0
        };
        Some(super::with_read_back(
            &raw.buffer,
            &raw.footprint,
            pixel_size,
            |width, height, pitch, rows| {
                let rgb = super::exr::decode_linear_rgb(
                    format, width, height, pitch, rows, None, inv_exp,
                )?;
                Ok((width, height, rgb))
            },
        ))
    }

    fn encode_bundle(
        &self,
        id: u64,
        want_exr: bool,
        want_tiff: bool,
        scale: f32,
        prefer_raw_for_png: bool,
    ) -> Result<CapturedPhoto> {
        let target_dims = |w: u32, h: u32| -> (u32, u32) {
            if scale > 1.001 {
                (
                    ((w as f32 * scale).round() as u32).max(1),
                    ((h as f32 * scale).round() as u32).max(1),
                )
            } else {
                (w, h)
            }
        };

        let raw_decoded = match self.decode_raw_scene_linear() {
            Some(Ok(v)) => Some(v),
            Some(Err(err)) => {
                tracing::warn!(%err, "photo RAW: failed to decode pre-tonemap DLSS buffer; falling back to backbuffer");
                None
            }
            None => None,
        };
        let pre_tonemap_hdr = raw_decoded.is_some();

        let (exr, tiff, raw_scaled) = if want_exr || want_tiff {
            let (rw, rh, rrgb) = match raw_decoded {
                Some(v) => v,
                None => self.decode_backbuffer_linear()?,
            };
            let (dw, dh) = target_dims(rw, rh);
            let scaled = if dw != rw || dh != rh {
                super::exr::scale_linear_rgb(&rrgb, rw, rh, dw, dh)
            } else {
                rrgb
            };
            let exr_bytes = want_exr
                .then(|| super::exr::encode_exr_f32(dw, dh, &scaled))
                .transpose()?;
            let tiff_bytes = want_tiff
                .then(|| super::exr::encode_tiff16_auto_metered(dw, dh, &scaled))
                .transpose()?;
            (exr_bytes, tiff_bytes, Some((dw, dh, scaled)))
        } else {
            (None, None, raw_decoded)
        };

        let (png, width, height) = if prefer_raw_for_png {
            if let Some((dw, dh, ref rgb)) = raw_scaled {
                let (fw, fh, final_rgb) = {
                    let (tw, th) = target_dims(dw, dh);
                    if tw != dw || th != dh {
                        (tw, th, super::exr::scale_linear_rgb(rgb, dw, dh, tw, th))
                    } else {
                        (dw, dh, rgb.clone())
                    }
                };
                let mut raw = Vec::with_capacity((fw as usize * 3 + 1) * fh as usize);
                for y in 0..fh as usize {
                    raw.push(0);
                    for p in &final_rgb[y * fw as usize..(y + 1) * fw as usize] {
                        raw.extend(super::exr::preview_tonemap_u8(*p));
                    }
                }
                let bytes = super::PngRows { width: fw, height: fh, raw }.encode()?;
                (bytes, fw, fh)
            } else {
                let rows = self.rows()?;
                let (w, h) = (rows.width, rows.height);
                (rows.encode()?, w, h)
            }
        } else if scale > 1.001 {
            let (bw, bh, brgb) = self.decode_backbuffer_linear()?;
            let (dw, dh) = target_dims(bw, bh);
            let scaled = super::exr::scale_linear_rgb(&brgb, bw, bh, dw, dh);
            let mut raw = Vec::with_capacity((dw as usize * 3 + 1) * dh as usize);
            for y in 0..dh as usize {
                raw.push(0);
                for p in &scaled[y * dw as usize..(y + 1) * dw as usize] {
                    raw.extend(p.map(|c| {
                        let c = c.clamp(0.0, 1.0);
                        let s = if c <= 0.003_130_8 {
                            12.92 * c
                        } else {
                            1.055 * c.powf(1.0 / 2.4) - 0.055
                        };
                        quantize(s)
                    }));
                }
            }
            let bytes = super::PngRows { width: dw, height: dh, raw }.encode()?;
            (bytes, dw, dh)
        } else {
            let rows = self.rows()?;
            let (w, h) = (rows.width, rows.height);
            (rows.encode()?, w, h)
        };

        Ok(CapturedPhoto {
            id,
            png,
            exr,
            tiff,
            width,
            height,
            pre_tonemap_hdr,
        })
    }
}

fn photo_pixel(format: DXGI_FORMAT, p: &[u8], pq: Option<&[f32; 1024]>) -> [u8; 3] {
    match format {
        DXGI_FORMAT_R10G10B10A2_UNORM => {
            let word = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
            let rgb = [word & 1023, (word >> 10) & 1023, (word >> 20) & 1023];
            if let Some(pq) = pq {
                return hdr_to_sdr(rgb.map(|code| pq[code as usize]));
            }
            rgb.map(|code| ((code * 255 + 511) / 1023) as u8)
        }
        DXGI_FORMAT_R16G16B16A16_FLOAT => [0, 2, 4].map(|i| {
            quantize(crate::primitive::half_to_f32(u16::from_le_bytes([
                p[i],
                p[i + 1],
            ])))
        }),
        _ => super::rgb8(
            p,
            matches!(
                format,
                DXGI_FORMAT_B8G8R8A8_UNORM | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB
            ),
        ),
    }
}

fn pq_table(paper_white: f32) -> [f32; 1024] {
    std::array::from_fn(|i| {
        let p = (i as f32 / 1023.0).powf(1.0 / 78.84375);
        ((p - 0.8359375).max(0.0) / (18.851_563 - 18.6875 * p)).powf(1.0 / 0.1593017578125)
            * (10_000.0 / paper_white)
    })
}

fn hdr_to_sdr([r, g, b]: [f32; 3]) -> [u8; 3] {
    let rgb = [
        1.660_491 * r - 0.587_641 * g - 0.072_850 * b,
        -0.124_550 * r + 1.132_900 * g - 0.008_349 * b,
        -0.018_151 * r - 0.100_579 * g + 1.118_730 * b,
    ];
    let peak = rgb[0].max(rgb[1]).max(rgb[2]);
    const KNEE: f32 = 0.75;
    let scale = if peak > KNEE {
        (1.0 - (1.0 - KNEE).powi(2) / (peak + 1.0 - 2.0 * KNEE)) / peak
    } else {
        1.0
    };
    rgb.map(|c| {
        let linear = (c * scale).clamp(0.0, 1.0);
        quantize(if linear <= 0.003_130_8 {
            12.92 * linear
        } else {
            1.055 * linear.powf(1.0 / 2.4) - 0.055
        })
    })
}

fn quantize(c: f32) -> u8 {
    (c.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screenshot_png_preserves_full_size_and_ignores_row_padding() {
        let pixels = [
            0, 0, 255, 0, 0, 255, 0, 1, 255, 0, 0, 2, 99, 99, 99, 99, 30, 20, 10, 3, 60, 50, 40, 4,
            90, 80, 70, 5,
        ];
        let pack = |data| {
            super::super::png_rows(3, 2, 16, data, 1, 4, |p| {
                photo_pixel(DXGI_FORMAT_B8G8R8A8_UNORM, p, None)
            })
        };
        let png = pack(&pixels).unwrap().encode().unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(&png[12..29], b"IHDR\0\0\0\x03\0\0\0\x02\x08\x02\0\0\0");
        assert_eq!(&png[37..41], b"IDAT");
        let size = u32::from_be_bytes(png[33..37].try_into().unwrap()) as usize;
        // Decode our non-interlaced RGB8 stream and verify every chunk CRC.
        let mut rest = &png[8..];
        for kind in [b"IHDR", b"IDAT", b"IEND"] {
            let n = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
            assert_eq!(&rest[4..8], kind);
            let crc = zlib_rs::crc32::crc32(0, &rest[4..8 + n]);
            assert_eq!(&rest[8 + n..12 + n], &crc.to_be_bytes());
            rest = &rest[12 + n..];
        }
        assert!(rest.is_empty());
        let mut output = [0; 20];
        let (rgb, rc) =
            zlib_rs::decompress_slice(&mut output, &png[41..41 + size], Default::default());
        assert_eq!(rc, zlib_rs::ReturnCode::Ok);
        assert_eq!(
            rgb,
            &[
                0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 10, 20, 30, 40, 50, 60, 70, 80, 90
            ]
        );
        assert!(pack(&pixels[..27]).is_err());
    }

    #[test]
    fn screenshot_rows_keep_diagnostic_half_size_sampling() {
        let mut pixels = Vec::new();
        for y in 0..5 {
            for x in 0..5 {
                pixels.extend([x, y, x + y, 255]);
            }
            pixels.extend([99; 4]);
        }
        let rows = super::super::png_rows(5, 5, 24, &pixels, 2, 4, |p| {
            photo_pixel(DXGI_FORMAT_R8G8B8A8_UNORM, p, None)
        })
        .unwrap();
        assert_eq!((rows.width, rows.height), (2, 2));
        assert_eq!(rows.raw, [0, 0, 0, 0, 2, 0, 2, 0, 0, 2, 2, 2, 2, 4]);
    }

    #[test]
    fn screenshot_pixel_decodes_sdr_and_hdr_ranges() {
        let rgb10 = (1023_u32 | 512 << 10 | 3 << 30).to_le_bytes();
        assert_eq!(
            photo_pixel(DXGI_FORMAT_R10G10B10A2_UNORM, &rgb10, None),
            [255, 128, 0]
        );
        let half = [0, 0x3c, 0, 0x38, 0, 0, 0, 0x3c];
        assert_eq!(
            photo_pixel(DXGI_FORMAT_R16G16B16A16_FLOAT, &half, None),
            [255, 128, 0]
        );
        let pq = pq_table(100.0);
        // ST 2084 code 520 is 100 nits and 1023 is 10,000 nits.
        assert!((0.99..1.02).contains(&pq[520]));
        assert!((99.99..100.01).contains(&pq[1023]));
        assert_eq!(hdr_to_sdr([pq[0]; 3]), [0; 3]);
        assert_eq!(hdr_to_sdr([pq[520]; 3]), [241; 3]);
        let gray = (520_u32 | 520 << 10 | 520 << 20).to_le_bytes();
        assert_eq!(
            photo_pixel(DXGI_FORMAT_R10G10B10A2_UNORM, &gray, Some(&pq)),
            [241; 3]
        );
    }

    #[test]
    fn invalid_footprints_and_unsupported_formats_are_rejected() {
        use super::super::pixel_span;
        assert_eq!(pixel_span(0, 1, 4, 4), None);
        assert_eq!(pixel_span(1, 0, 4, 4), None);
        assert_eq!(pixel_span(2, 2, 7, 4), None);
        assert_eq!(pixel_span(2, 2, usize::MAX, 4), None);
        assert_eq!(pixel_span(2, 3, usize::MAX, 4), None);
        assert_eq!(pixel_span(2, 2, 256, 8), Some(272));
        assert!(pixel_size(DXGI_FORMAT_UNKNOWN).is_err());
        assert_eq!(pixel_size(DXGI_FORMAT_R16G16B16A16_FLOAT).unwrap(), 8);
        assert_eq!(pixel_size(DXGI_FORMAT_R10G10B10A2_UNORM).unwrap(), 4);
        for (format, expected) in [
            (DXGI_FORMAT_R8G8B8A8_UNORM, [1, 2, 3]),
            (DXGI_FORMAT_R8G8B8A8_UNORM_SRGB, [1, 2, 3]),
            (DXGI_FORMAT_B8G8R8A8_UNORM, [3, 2, 1]),
            (DXGI_FORMAT_B8G8R8A8_UNORM_SRGB, [3, 2, 1]),
        ] {
            assert_eq!(pixel_size(format).unwrap(), 4);
            assert_eq!(photo_pixel(format, &[1, 2, 3, 4], None), expected);
        }
    }

    #[test]
    #[ignore = "requires a D3D12 adapter with enhanced barriers"]
    fn late_readback_is_rejected_and_the_retry_maps_its_own_frame() {
        let host = crate::host::host().unwrap();
        let buffer = host
            .read_back_buffer(crate::hostmem::Pool::Diagnostics, 1024)
            .unwrap();
        let mut footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
        footprint.Offset = 512;
        footprint.Footprint.Width = 1;
        footprint.Footprint.Height = 2;
        footprint.Footprint.Depth = 1;
        footprint.Footprint.RowPitch = 256;
        footprint.Footprint.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
        // SAFETY: the test owns this 1024-byte buffer and no GPU work references it.
        unsafe {
            let mut data = std::ptr::null_mut();
            buffer.Map(0, None, Some(&mut data)).unwrap();
            let bytes = std::slice::from_raw_parts_mut(data.cast::<u8>(), 1024);
            bytes.fill(0);
            bytes[512..516].copy_from_slice(&[1, 2, 3, 255]);
            bytes[768..772].copy_from_slice(&[4, 5, 6, 255]);
            buffer.Unmap(0, None);
        }
        let frame = || PhotoFrame {
            buffer: buffer.clone(),
            footprint,
            hdr_paper_white: None,
            raw_scene: None,
        };
        let requests = PhotoRequests::new();
        let (old, receive) = requests.request(false, false).unwrap();
        let late = requests.take().unwrap();
        assert!(requests.wait(old, receive, Duration::ZERO).is_err());
        let (id, next) = requests.request(false, false).unwrap();
        assert!(late.sender.send(frame()).is_err());
        let sender = requests.take().unwrap();
        std::thread::scope(|scope| {
            let photo = frame();
            scope.spawn(move || assert!(sender.sender.send(photo).is_ok()));
            let mut received = requests.wait(id, next, PRESENT_TIMEOUT).unwrap();
            assert_eq!(received.rows().unwrap().raw, [0, 1, 2, 3, 0, 4, 5, 6]);
            received.footprint.Offset = 1024;
            assert!(received.rows().is_err());
            received.footprint.Offset = u64::MAX;
            assert!(received.rows().is_err());
        });
    }

    #[test]
    fn timeout_before_claim_frees_the_slot_and_disconnect_reports_failure() {
        let requests = PhotoRequests::new();
        let (id, receive) = requests.request(false, false).unwrap();
        assert!(requests.request(false, false).is_err());
        assert!(requests.wait(id, receive, Duration::ZERO).is_err());
        assert!(requests.take().is_none());
        let (retry, receive) = requests.request(false, false).unwrap();
        assert_ne!(id, retry);
        drop(requests.take().unwrap());
        let error = requests.wait(retry, receive, Duration::ZERO).err().unwrap();
        assert!(error.to_string().contains("could not read back"));
    }

    #[test]
    fn timeout_after_claim_cannot_cancel_or_complete_a_retry() {
        let requests = PhotoRequests::new();
        let (old, receive) = requests.request(false, false).unwrap();
        let late = requests.take().unwrap();
        assert!(requests.take().is_none());
        let (retry, next) = requests.request(false, false).unwrap();
        assert_ne!(old, retry);
        assert!(requests.wait(old, receive, Duration::ZERO).is_err());
        drop(late);
        assert!(matches!(next.try_recv(), Err(mpsc::TryRecvError::Empty)));
        assert!(requests.take().is_some());
        assert!(matches!(
            next.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
    }
}
