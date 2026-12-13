//! Screenshots at the player's request (F12, or the pad's chord: see
//! `larp_hle`'s input): the next available frame, at full size and without
//! the layer's own panels (they are drawn after the picture is read), saved
//! as a PNG in the screenshots folder: `LARP_SCREENSHOTS`, else
//! `screenshots` beside the folder of `larp.exe`. A short note at the top
//! of the screen says where it went.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

/// Keep at most one full-sized screenshot in memory. Further button
/// presses during encoding or disk I/O request one more frame.
struct Requests(AtomicU8);

const PENDING: u8 = 1;
const BUSY: u8 = 2;
static REQUESTS: Requests = Requests(AtomicU8::new(0));

/// Held from the decision to read back a frame until the PNG writer
/// finishes. A failed readback or worker launch also releases the slot.
pub(crate) struct Shot<'a>(&'a AtomicU8);

impl Requests {
    fn request(&self) {
        self.0.fetch_or(PENDING, Ordering::Release);
    }

    fn begin(&self) -> Option<Shot<'_>> {
        // An ordinary present only needs a load. Claim the request before
        // allocation so a failure cannot force synchronous copies forever.
        if self.0.load(Ordering::Relaxed) != PENDING {
            return None;
        }
        self.0
            .compare_exchange(PENDING, BUSY, Ordering::Acquire, Ordering::Relaxed)
            .ok()?;
        Some(Shot(&self.0))
    }
}

impl Drop for Shot<'_> {
    fn drop(&mut self) {
        // Preserve any request that arrived after this capture started.
        self.0.fetch_and(!BUSY, Ordering::Release);
    }
}

/// The note's number, so that an older note's timer does not hide a newer one.
static NOTE: AtomicU64 = AtomicU64::new(0);

/// Asks for a screenshot of the next available frame.
pub fn take() {
    REQUESTS.request();
    tracing::info!(folder = %folder().display(), "screenshot: asked for");
}

pub(crate) fn begin() -> Option<Shot<'static>> {
    REQUESTS.begin()
}

pub(crate) fn readback_failed() {
    tracing::warn!("screenshot: frame readback failed");
    note("Screenshot not saved: readback failed".into());
}

/// The folder screenshots go to.
pub fn folder() -> PathBuf {
    if let Some(f) = std::env::var_os("LARP_SCREENSHOTS").filter(|f| !f.is_empty()) {
        return PathBuf::from(f);
    }
    let exe = std::env::current_exe().ok();
    let base = exe
        .as_deref()
        .and_then(|e| e.parent())
        .map(|bin| if bin.file_name().is_some_and(|n| n.eq_ignore_ascii_case("bin")) { bin.parent().unwrap_or(bin) } else { bin })
        .map(PathBuf::from)
        .unwrap_or_default();
    base.join("screenshots")
}

/// The file name for a screenshot taken now, in local time.
fn name() -> String {
    let mut t: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
    // SAFETY: fills a plain structure.
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
    format!(
        "GTA VI {:04}-{:02}-{:02} {:02}-{:02}-{:02}.{:03}.png",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
    )
}

/// Whether the format can be saved, and how: 8-bit RGBA, 8-bit BGRA or
/// 10-bit RGB. The same 10-bit surface may hold SDR or HDR10.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pixels {
    Rgba8,
    Bgra8,
    Rgb10,
    Hdr10,
}

fn pixels(format: DXGI_FORMAT, hdr: bool) -> Option<Pixels> {
    match format {
        DXGI_FORMAT_R8G8B8A8_UNORM | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB | DXGI_FORMAT_R8G8B8A8_TYPELESS => Some(Pixels::Rgba8),
        DXGI_FORMAT_B8G8R8A8_UNORM | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB | DXGI_FORMAT_B8G8R8A8_TYPELESS => Some(Pixels::Bgra8),
        DXGI_FORMAT_R10G10B10A2_UNORM | DXGI_FORMAT_R10G10B10A2_TYPELESS => {
            Some(if hdr { Pixels::Hdr10 } else { Pixels::Rgb10 })
        }
        _ => None,
    }
}

/// Compute the transfer functions once per picture, outside the pixel loop.
struct ToneMap {
    linear: [f32; 1024],
    srgb: [u8; 4096],
}

impl ToneMap {
    fn new(white: f32) -> Self {
        Self {
            linear: std::array::from_fn(|i| crate::hdr::pq_nits(i as u16) / white),
            srgb: std::array::from_fn(|i| {
                let l = i as f32 / 4095.0;
                let s = if l <= 0.0031308 {
                    12.92 * l
                } else {
                    1.055 * l.powf(1.0 / 2.4) - 0.055
                };
                (255.0 * s).round() as u8
            }),
        }
    }

    fn pixel(&self, word: u32) -> [u8; 3] {
        let [r, g, b] = [0, 10, 20].map(|shift| self.linear[((word >> shift) & 1023u32) as usize]);
        // Inverse of hdr::P709_TO_P2020, on linear values relative to paper white.
        let rgb = [
            1.660491 * r - 0.587641 * g - 0.072850 * b,
            -0.124550 * r + 1.132900 * g - 0.008350 * b,
            -0.018151 * r - 0.100579 * g + 1.118730 * b,
        ];
        // Keep shadows linear and roll off highlights smoothly towards one.
        // Scale all channels together so a bright red light stays red.
        let peak = rgb[0].max(rgb[1]).max(rgb[2]);
        let scale = if peak > 0.6 {
            let over = peak - 0.6;
            (0.6 + 0.4 * over / (0.4 + over)) / peak
        } else {
            1.0
        };
        rgb.map(|v| self.srgb[((v * scale).clamp(0.0, 1.0) * 4095.0).round() as usize])
    }
}

/// PNG filter rows (filter byte 0, then 8-bit RGB) of `width` x `height`
/// pixels in `rows`, `pitch` bytes apart.
fn rgb_rows(width: u32, height: u32, pitch: usize, kind: Pixels, rows: &[u8]) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    let hdr = (kind == Pixels::Hdr10).then(|| ToneMap::new(crate::hdr::paper_white()));
    let mut raw = Vec::with_capacity((w * 3 + 1) * h);
    for y in 0..h {
        raw.push(0);
        let row = &rows[y * pitch..][..w * 4];
        for p in row.chunks_exact(4) {
            match kind {
                Pixels::Rgba8 => raw.extend_from_slice(&p[..3]),
                Pixels::Bgra8 => raw.extend([p[2], p[1], p[0]]),
                Pixels::Rgb10 | Pixels::Hdr10 => {
                    let v = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
                    raw.extend(match &hdr {
                        Some(map) => map.pixel(v),
                        None => [(v >> 2) as u8, (v >> 12) as u8, (v >> 22) as u8],
                    });
                }
            }
        }
    }
    raw
}

/// Saves the frame read back into `buffer` (the copy has finished) as a
/// screenshot. Hold the readback until the worker has finished converting
/// the pixels so tone mapping never runs on the present thread.
pub(crate) fn save(
    shot: Shot<'static>,
    buffer: &ID3D12Resource,
    footprint: &D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
) {
    let f = footprint.Footprint;
    let Some(kind) = pixels(f.Format, crate::hdr::hdr_active()) else {
        tracing::warn!(format = f.Format.0, "screenshot: unsupported pixel format");
        note("Screenshot not saved: unsupported pixel format".into());
        return;
    };
    let buffer = buffer.clone();
    let (w, h) = (f.Width, f.Height);
    let folder = folder();
    let path = folder.join(name());
    let write = move || {
        let _shot = shot;
        let Some(raw) = crate::capture::with_color_rows(&buffer, &f, |rows| {
            rgb_rows(w, h, f.RowPitch as usize, kind, rows)
        }) else {
            readback_failed();
            return;
        };
        drop(buffer);
        let png = crate::capture::png(w, h, &raw, 1);
        drop(raw);
        let written = std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(&path, png));
        match written {
            Ok(()) => {
                tracing::info!(path = %path.display(), ?kind, "screenshot: saved");
                let shown = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                note(format!("Screenshot saved: screenshots\\{shown}"));
            }
            Err(e) => {
                tracing::warn!(error = %e, path = %path.display(), "screenshot: not saved");
                note(format!("Screenshot not saved: {e}"));
            }
        }
    };
    if let Err(e) = std::thread::Builder::new().name("screenshot".into()).spawn(write) {
        tracing::warn!(error = %e, "screenshot: not saved; no thread for it");
        note("Screenshot not saved: could not start the writer".into());
    }
}

/// Shows `text` at the top of the screen for a few seconds.
pub fn note(text: String) {
    note_for(text, std::time::Duration::from_millis(2500));
}

/// Shows `text` at the top of the screen for `long`.
pub fn note_for(text: String, long: std::time::Duration) {
    use crate::overlay::{Band, Panel, Row, Span, Tone};
    let number = NOTE.fetch_add(1, Ordering::AcqRel) + 1;
    let columns = (text.chars().count() as u16).saturating_add(2).max(20);
    crate::overlay::show_at_top(Panel {
        columns,
        rows: vec![Row { band: Band::Plain, spans: vec![Span { column: 1, text, tone: Tone::Value }] }],
    });
    let _ = std::thread::Builder::new().name("larp note".into()).spawn(move || {
        std::thread::sleep(long);
        if NOTE.load(Ordering::Acquire) == number {
            crate::overlay::hide_top();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slow_writer_keeps_one_follow_up_without_more_readbacks() {
        let requests = Requests(AtomicU8::new(0));
        assert!(requests.begin().is_none());
        requests.request();
        requests.request();
        let first = requests.begin().unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for _ in 0..1000 {
                    requests.request();
                    assert!(requests.begin().is_none());
                }
            });
        });
        drop(first);
        let follow_up = requests.begin().unwrap();
        assert!(requests.begin().is_none());
        drop(follow_up);
        assert!(requests.begin().is_none());
    }

    #[test]
    fn failed_readback_and_unstarted_writer_release_the_slot_without_retrying() {
        let requests = Requests(AtomicU8::new(0));
        requests.request();
        drop(requests.begin().unwrap());
        assert!(requests.begin().is_none());
        requests.request();
        let shot = requests.begin().unwrap();
        let writer = move || drop(shot);
        drop(writer);
        assert!(requests.begin().is_none());
        requests.request();
        assert!(requests.begin().is_some());
    }

    #[test]
    fn rows_of_each_format() {
        let px = [10u8, 20, 30, 255];
        assert_eq!(rgb_rows(1, 1, 4, Pixels::Rgba8, &px), [0, 10, 20, 30]);
        assert_eq!(rgb_rows(1, 1, 4, Pixels::Bgra8, &px), [0, 30, 20, 10]);
        // 10-bit: r = 1023, g = 512, b = 0.
        let v: u32 = 1023 | (512 << 10);
        assert_eq!(rgb_rows(1, 1, 4, Pixels::Rgb10, &v.to_le_bytes()), [0, 255, 128, 0]);
    }

    #[test]
    fn only_an_active_hdr10_swap_chain_needs_tone_mapping() {
        assert_eq!(pixels(DXGI_FORMAT_R10G10B10A2_UNORM, true), Some(Pixels::Hdr10));
        assert_eq!(pixels(DXGI_FORMAT_R10G10B10A2_UNORM, false), Some(Pixels::Rgb10));
        assert_eq!(pixels(DXGI_FORMAT_R8G8B8A8_UNORM, true), Some(Pixels::Rgba8));
        assert_eq!(pixels(DXGI_FORMAT_UNKNOWN, true), None);
    }

    #[test]
    fn tone_mapping_keeps_neutrals_and_distinguishes_highlights() {
        let map = ToneMap::new(203.0);
        let grey = |code: u32| map.pixel(code | code << 10 | code << 20);
        assert_eq!(grey(0), [0; 3]);
        assert_eq!(grey(1023), [255; 3]);
        assert!(grey(594)[0].abs_diff(231) <= 1); // 203 nits
        assert!(grey(594)[0] < grey(769)[0]); // 1000 nits
        let mut last = 0;
        for code in 0..=1023 {
            let [r, g, b] = grey(code);
            assert!(r.abs_diff(g) <= 1 && r.abs_diff(b) <= 1);
            assert!(r >= last);
            last = r;
        }
    }

    #[test]
    fn hdr_primaries_return_to_srgb_and_ignore_alpha() {
        let map = ToneMap::new(150.0);
        for i in 0..3 {
            let mut primary = [0; 3];
            primary[i] = 255;
            let word = crate::hdr::pq_word(primary, 150.0);
            let rgb = map.pixel(word);
            assert_eq!(rgb, map.pixel(word & 0x3fff_ffff));
            assert!(rgb[i].abs_diff(231) <= 1);
            assert!(rgb[(i + 1) % 3] <= 15 && rgb[(i + 2) % 3] <= 15, "{rgb:?}");
        }
    }

    #[test]
    fn rows_skip_the_pitch_padding() {
        let rows = [1, 2, 3, 4, 9, 9, 9, 9, 5, 6, 7, 8, 9, 9, 9, 9];
        assert_eq!(rgb_rows(1, 2, 8, Pixels::Rgba8, &rows), [0, 1, 2, 3, 0, 5, 6, 7]);
    }

    #[test]
    fn name_is_a_png_in_local_time() {
        let n = name();
        assert!(n.starts_with("GTA VI ") && n.ends_with(".png"), "{n}");
        assert!(!n.contains(':'));
    }
}
