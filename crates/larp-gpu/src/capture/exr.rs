//! Photographer-grade linear floating-point OpenEXR (.exr) encoder and
//! linear-light Lanczos-3 resolution scaler for Photo Mode, Phone Camera,
//! and Handheld Camera captures.
//!
//! Writes spec-compliant OpenEXR 2.0 uncompressed 32-bit `FLOAT` RGB scanline
//! files (channels `B`, `G`, `R` in alphabetical order) that open natively in
//! Adobe Photoshop, Adobe Camera Raw, Lightroom, Affinity Photo, DaVinci
//! Resolve, and Blender with full unclipped HDR highlight/shadow latitude.

use anyhow::{Context, Result, bail};
use windows::Win32::Graphics::Dxgi::Common::*;

/// Decodes a packed DXGI_FORMAT_R11G11B10_FLOAT texel (11-bit R, 11-bit G,
/// 10-bit B unsigned float) to linear `[f32; 3]`.
#[inline]
pub(crate) fn r11g11b10_to_f32(word: u32) -> [f32; 3] {
    [
        ufloat_to_f32(word & 0x7ff, 6),
        ufloat_to_f32((word >> 11) & 0x7ff, 6),
        ufloat_to_f32((word >> 22) & 0x3ff, 5),
    ]
}

#[inline]
fn ufloat_to_f32(bits: u32, mantissa_bits: u32) -> f32 {
    let mant_mask = (1u32 << mantissa_bits) - 1;
    let exp = (bits >> mantissa_bits) & 0x1f;
    let mant = bits & mant_mask;
    if exp == 0 {
        if mant == 0 {
            return 0.0;
        }
        // Subnormal: 2^-14 * (mant / 2^mantissa_bits)
        (mant as f32) * (2.0_f32).powi(-14 - mantissa_bits as i32)
    } else if exp == 31 {
        // Clamp Inf/NaN to 0 so invalid texels never poison Photoshop EXR import.
        0.0
    } else {
        let f32_exp = (exp + (127 - 15)) << 23;
        let f32_mant = mant << (23 - mantissa_bits);
        f32::from_bits(f32_exp | f32_mant)
    }
}

#[inline]
fn srgb_to_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
fn linear_to_srgb_u8(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Clean filmic ACES-fitted preview tonemapper for generating an SDR `.png`
/// preview from a pre-tonemap linear HDR scene buffer.
#[inline]
pub(crate) fn preview_tonemap_u8(rgb: [f32; 3]) -> [u8; 3] {
    rgb.map(|x| {
        let x = x.max(0.0);
        // Narkowicz 2015 ACES filmic approximation (preserves highlight rolloff).
        let mapped = (x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14);
        linear_to_srgb_u8(mapped)
    })
}

/// Bytes per pixel for formats supported by linear EXR / float readback.
/// Includes `*_TYPELESS` variants because RAGE allocates aliased HDR targets
/// as typeless resources with typed float/unorm views bound over them.
pub(crate) fn float_pixel_size(format: DXGI_FORMAT) -> Result<usize> {
    match format {
        DXGI_FORMAT_R8G8B8A8_TYPELESS
        | DXGI_FORMAT_R8G8B8A8_UNORM
        | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB
        | DXGI_FORMAT_B8G8R8A8_TYPELESS
        | DXGI_FORMAT_B8G8R8A8_UNORM
        | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB
        | DXGI_FORMAT_R10G10B10A2_TYPELESS
        | DXGI_FORMAT_R10G10B10A2_UNORM
        | DXGI_FORMAT_R11G11B10_FLOAT => Ok(4),
        DXGI_FORMAT_R16G16B16A16_TYPELESS | DXGI_FORMAT_R16G16B16A16_FLOAT => Ok(8),
        DXGI_FORMAT_R32G32B32A32_TYPELESS | DXGI_FORMAT_R32G32B32A32_FLOAT => Ok(16),
        _ => bail!("unsupported RAW capture format {}", format.0),
    }
}

fn sanitize(v: f32) -> f32 {
    if v.is_finite() { v.max(0.0) } else { 0.0 }
}

/// Decodes a readback buffer into tightly-packed linear `[f32; 3]` RGB pixels.
/// For pre-tonemap HDR buffers, `inv_exposure` divides out DLSS `pre_exposure`.
pub(crate) fn decode_linear_rgb(
    format: DXGI_FORMAT,
    width: u32,
    height: u32,
    pitch: usize,
    rows: &[u8],
    pq: Option<&[f32; 1024]>,
    inv_exposure: f32,
) -> Result<Vec<[f32; 3]>> {
    let pixel_size = float_pixel_size(format)?;
    let w = width as usize;
    let h = height as usize;
    let need = h
        .checked_sub(1)
        .and_then(|r| r.checked_mul(pitch))
        .and_then(|o| o.checked_add(w.checked_mul(pixel_size)?))
        .filter(|&n| n <= rows.len())
        .context("invalid RAW readback buffer span")?;
    let mut out = Vec::with_capacity(w * h);
    let scale = if inv_exposure.is_finite() && inv_exposure > 0.0 {
        inv_exposure
    } else {
        1.0
    };

    for row in rows[..need].chunks(pitch).take(h) {
        for p in row.chunks_exact(pixel_size).take(w) {
            let rgb = match format {
                DXGI_FORMAT_R16G16B16A16_TYPELESS | DXGI_FORMAT_R16G16B16A16_FLOAT => [0, 2, 4].map(|i| {
                    sanitize(crate::primitive::half_to_f32(u16::from_le_bytes([p[i], p[i + 1]])) * scale)
                }),
                DXGI_FORMAT_R32G32B32A32_TYPELESS | DXGI_FORMAT_R32G32B32A32_FLOAT => [0, 4, 8].map(|i| {
                    sanitize(f32::from_le_bytes([p[i], p[i + 1], p[i + 2], p[i + 3]]) * scale)
                }),
                DXGI_FORMAT_R11G11B10_FLOAT => {
                    let word = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
                    r11g11b10_to_f32(word).map(|c| sanitize(c * scale))
                }
                DXGI_FORMAT_R10G10B10A2_TYPELESS | DXGI_FORMAT_R10G10B10A2_UNORM => {
                    let word = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
                    let c = [word & 1023, (word >> 10) & 1023, (word >> 20) & 1023];
                    if let Some(pq) = pq {
                        // Rec.2020 linear -> Rec.709 linear (preserving full HDR > 1.0!)
                        let [r, g, b] = c.map(|v| pq[v as usize]);
                        [
                            sanitize(1.660_491 * r - 0.587_641 * g - 0.072_850 * b),
                            sanitize(-0.124_550 * r + 1.132_900 * g - 0.008_349 * b),
                            sanitize(-0.018_151 * r - 0.100_579 * g + 1.118_730 * b),
                        ]
                    } else {
                        c.map(|v| srgb_to_linear(v as f32 / 1023.0))
                    }
                }
                DXGI_FORMAT_B8G8R8A8_TYPELESS
                | DXGI_FORMAT_B8G8R8A8_UNORM
                | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB => [
                    srgb_to_linear(p[2] as f32 / 255.0),
                    srgb_to_linear(p[1] as f32 / 255.0),
                    srgb_to_linear(p[0] as f32 / 255.0),
                ],
                _ => [
                    srgb_to_linear(p[0] as f32 / 255.0),
                    srgb_to_linear(p[1] as f32 / 255.0),
                    srgb_to_linear(p[2] as f32 / 255.0),
                ],
            };
            out.push(rgb);
        }
    }
    Ok(out)
}

#[inline]
fn lanczos3(x: f32) -> f32 {
    let x = x.abs();
    if x < 1e-6 {
        1.0
    } else if x >= 3.0 {
        0.0
    } else {
        let px = std::f32::consts::PI * x;
        let px3 = px / 3.0;
        (px.sin() / px) * (px3.sin() / px3)
    }
}

/// High-precision separable Lanczos-3 resampler in linear floating-point light space.
/// Used when `LARP_PHOTO_SCALE` > 1.0 (e.g. `2.0` for 4K exports from 1080p).
pub(crate) fn scale_linear_rgb(
    src: &[[f32; 3]],
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
) -> Vec<[f32; 3]> {
    if src_w == dst_w && src_h == dst_h {
        return src.to_vec();
    }
    let sw = src_w as usize;
    let sh = src_h as usize;
    let dw = dst_w as usize;
    let dh = dst_h as usize;

    // Horizontal pass: sw x sh -> dw x sh
    let mut horiz = vec![[0.0f32; 3]; dw * sh];
    let scale_x = sw as f32 / dw as f32;
    let support_x = 3.0 * scale_x.max(1.0);
    let mut x_taps: Vec<(usize, usize, Vec<(usize, f32)>)> = Vec::with_capacity(dw);
    for dx in 0..dw {
        let center = (dx as f32 + 0.5) * scale_x - 0.5;
        let left = (center - support_x).floor() as isize;
        let right = (center + support_x).ceil() as isize;
        let mut taps = Vec::with_capacity((right - left + 1).max(1) as usize);
        let mut sum = 0.0f32;
        for sx in left..=right {
            let clamped = sx.clamp(0, sw as isize - 1) as usize;
            let w = lanczos3((sx as f32 - center) / scale_x.max(1.0));
            if w != 0.0 {
                taps.push((clamped, w));
                sum += w;
            }
        }
        let inv = if sum.abs() > 1e-6 { 1.0 / sum } else { 1.0 };
        for (_, w) in &mut taps {
            *w *= inv;
        }
        x_taps.push((dx, taps.len(), taps));
    }

    for y in 0..sh {
        let srow = &src[y * sw..(y + 1) * sw];
        let drow = &mut horiz[y * dw..(y + 1) * dw];
        for (dx, _, taps) in &x_taps {
            let mut acc = [0.0f32; 3];
            for &(sx, w) in taps {
                let p = srow[sx];
                acc[0] += p[0] * w;
                acc[1] += p[1] * w;
                acc[2] += p[2] * w;
            }
            drow[*dx] = [acc[0].max(0.0), acc[1].max(0.0), acc[2].max(0.0)];
        }
    }

    // Vertical pass: dw x sh -> dw x dh
    let mut out = vec![[0.0f32; 3]; dw * dh];
    let scale_y = sh as f32 / dh as f32;
    let support_y = 3.0 * scale_y.max(1.0);
    for dy in 0..dh {
        let center = (dy as f32 + 0.5) * scale_y - 0.5;
        let top = (center - support_y).floor() as isize;
        let bottom = (center + support_y).ceil() as isize;
        let mut taps = Vec::with_capacity((bottom - top + 1).max(1) as usize);
        let mut sum = 0.0f32;
        for sy in top..=bottom {
            let clamped = sy.clamp(0, sh as isize - 1) as usize;
            let w = lanczos3((sy as f32 - center) / scale_y.max(1.0));
            if w != 0.0 {
                taps.push((clamped, w));
                sum += w;
            }
        }
        let inv = if sum.abs() > 1e-6 { 1.0 / sum } else { 1.0 };
        for (_, w) in &mut taps {
            *w *= inv;
        }
        let drow = &mut out[dy * dw..(dy + 1) * dw];
        for &(sy, w) in &taps {
            let hrow = &horiz[sy * dw..(sy + 1) * dw];
            for dx in 0..dw {
                let p = hrow[dx];
                drow[dx][0] += p[0] * w;
                drow[dx][1] += p[1] * w;
                drow[dx][2] += p[2] * w;
            }
        }
        for p in drow.iter_mut() {
            p[0] = p[0].max(0.0);
            p[1] = p[1].max(0.0);
            p[2] = p[2].max(0.0);
        }
    }

    out
}

/// Encodes linear `[f32; 3]` RGB pixels as an uncompressed OpenEXR 2.0
/// 32-bit `FLOAT` scanline image (`B`, `G`, `R` planar channels).
pub(crate) fn encode_exr_f32(width: u32, height: u32, rgb: &[[f32; 3]]) -> Result<Vec<u8>> {
    let w = width as usize;
    let h = height as usize;
    anyhow::ensure!(
        w > 0 && h > 0 && rgb.len() == w * h,
        "EXR buffer size mismatch"
    );

    let mut out = Vec::with_capacity(512 + h * 8 + h * (8 + w * 12));

    // OpenEXR magic number + version 2 (single-part scanline)
    out.extend_from_slice(&[0x76, 0x2F, 0x31, 0x01]);
    out.extend_from_slice(&2u32.to_le_bytes());

    let push_attr = |buf: &mut Vec<u8>, name: &str, ty: &str, val: &[u8]| {
        buf.extend_from_slice(name.as_bytes());
        buf.push(0);
        buf.extend_from_slice(ty.as_bytes());
        buf.push(0);
        buf.extend_from_slice(&(val.len() as u32).to_le_bytes());
        buf.extend_from_slice(val);
    };

    // `channels` (alphabetical: B, G, R; pixel_type = 2 (FLOAT), pLinear = 0)
    let mut chlist = Vec::new();
    for ch in [b"B\0", b"G\0", b"R\0"] {
        chlist.extend_from_slice(ch);
        chlist.extend_from_slice(&2i32.to_le_bytes()); // FLOAT
        chlist.extend_from_slice(&[0u8; 4]); // pLinear + 3 reserved
        chlist.extend_from_slice(&1i32.to_le_bytes()); // xSampling
        chlist.extend_from_slice(&1i32.to_le_bytes()); // ySampling
    }
    chlist.push(0); // end of chlist
    push_attr(&mut out, "channels", "chlist", &chlist);

    // `compression` = 0 (NO_COMPRESSION)
    push_attr(&mut out, "compression", "compression", &[0u8]);

    // `dataWindow` & `displayWindow` (box2i: xMin, yMin, xMax, yMax)
    let mut box2i = [0u8; 16];
    box2i[0..4].copy_from_slice(&0i32.to_le_bytes());
    box2i[4..8].copy_from_slice(&0i32.to_le_bytes());
    box2i[8..12].copy_from_slice(&((width as i32) - 1).to_le_bytes());
    box2i[12..16].copy_from_slice(&((height as i32) - 1).to_le_bytes());
    push_attr(&mut out, "dataWindow", "box2i", &box2i);
    push_attr(&mut out, "displayWindow", "box2i", &box2i);

    // `lineOrder` = 0 (INCREASING_Y)
    push_attr(&mut out, "lineOrder", "lineOrder", &[0u8]);

    // `pixelAspectRatio` = 1.0
    push_attr(&mut out, "pixelAspectRatio", "float", &1.0f32.to_le_bytes());

    // `screenWindowCenter` = (0.0, 0.0)
    let mut v2f = [0u8; 8];
    v2f[0..4].copy_from_slice(&0.0f32.to_le_bytes());
    v2f[4..8].copy_from_slice(&0.0f32.to_le_bytes());
    push_attr(&mut out, "screenWindowCenter", "v2f", &v2f);

    // `screenWindowWidth` = 1.0
    push_attr(&mut out, "screenWindowWidth", "float", &1.0f32.to_le_bytes());

    // End of header
    out.push(0);

    // Scanline offset table
    let line_data_bytes = w * 12; // 3 channels * 4 bytes/float
    let line_chunk_bytes = 8 + line_data_bytes;
    let first_line_offset = (out.len() + h * 8) as u64;
    for y in 0..h {
        let off = first_line_offset + (y as u64) * (line_chunk_bytes as u64);
        out.extend_from_slice(&off.to_le_bytes());
    }

    // Scanlines: y (i32), pixel_data_size (i32), planar B row, G row, R row
    for y in 0..h {
        let row = &rgb[y * w..(y + 1) * w];
        out.extend_from_slice(&(y as i32).to_le_bytes());
        out.extend_from_slice(&(line_data_bytes as i32).to_le_bytes());
        for p in row {
            out.extend_from_slice(&p[2].to_le_bytes()); // B
        }
        for p in row {
            out.extend_from_slice(&p[1].to_le_bytes()); // G
        }
        for p in row {
            out.extend_from_slice(&p[0].to_le_bytes()); // R
        }
    }

    Ok(out)
}

#[inline]
fn linear_to_srgb_u16(c: f32) -> u16 {
    if c <= 0.0 {
        return 0;
    }
    if c >= 1.0 {
        return 65535;
    }
    let s = if c <= 0.003_130_8 {
        12.92 * c as f64
    } else {
        1.055 * (c as f64).powf(1.0 / 2.4) - 0.055
    };
    (s * 65535.0).round().clamp(0.0, 65535.0) as u16
}

/// Encodes linear HDR `[f32; 3]` RGB pixels as a Capture One / Photoshop–ready
/// uncompressed 16-bit unsigned integer RGB TIFF (`BitsPerSample = [16,16,16]`).
///
/// Automatically meters the scene's geometric mean luminance to 18% middle gray
/// (`0.18` linear) and applies a hue-preserving wide-latitude highlight shoulder
/// above `0.65` (preserving 6+ stops of HDR highlight headroom in 16-bit).
pub(crate) fn encode_tiff16_auto_metered(
    width: u32,
    height: u32,
    rgb: &[[f32; 3]],
) -> Result<Vec<u8>> {
    let w = width as usize;
    let h = height as usize;
    anyhow::ensure!(
        w > 0 && h > 0 && rgb.len() == w * h,
        "TIFF16 buffer size mismatch"
    );

    // Pass 1: Geometric mean scene luminance for photographic auto-metering.
    let mut log_sum = 0.0f64;
    let mut log_count = 0u64;
    for p in rgb {
        let r = sanitize(p[0]);
        let g = sanitize(p[1]);
        let b = sanitize(p[2]);
        let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        if lum > 1e-5 {
            log_sum += (lum as f64).ln();
            log_count += 1;
        }
    }
    let geom_mean = if log_count > 0 {
        (log_sum / log_count as f64).exp()
    } else {
        0.18
    };
    let exp_mul = (0.18 / geom_mean.max(1e-5)) as f32;

    // Pass 2: Hue-preserving soft highlight shoulder + sRGB 16-bit packing.
    const KNEE: f32 = 0.65;
    const HEADROOM: f32 = 1.0 - KNEE;
    let pixel_bytes = w * h * 6;
    const NUM_ENTRIES: u16 = 11;
    let ifd_offset: u32 = 8;
    let bps_offset: u32 = ifd_offset + 2 + u32::from(NUM_ENTRIES) * 12 + 4;
    let sf_offset: u32 = bps_offset + 6;
    let pixel_offset: u32 = (sf_offset + 6 + 15) & !15;

    let mut out = Vec::with_capacity(pixel_offset as usize + pixel_bytes);
    out.extend_from_slice(b"II");
    out.extend_from_slice(&42u16.to_le_bytes());
    out.extend_from_slice(&ifd_offset.to_le_bytes());
    out.extend_from_slice(&NUM_ENTRIES.to_le_bytes());

    let push_tag = |buf: &mut Vec<u8>, tag: u16, ty: u16, count: u32, val: u32| {
        buf.extend_from_slice(&tag.to_le_bytes());
        buf.extend_from_slice(&ty.to_le_bytes());
        buf.extend_from_slice(&count.to_le_bytes());
        buf.extend_from_slice(&val.to_le_bytes());
    };
    push_tag(&mut out, 256, 4, 1, width); // ImageWidth
    push_tag(&mut out, 257, 4, 1, height); // ImageLength
    push_tag(&mut out, 258, 3, 3, bps_offset); // BitsPerSample = [16, 16, 16]
    push_tag(&mut out, 259, 3, 1, 1); // Compression = None
    push_tag(&mut out, 262, 3, 1, 2); // PhotometricInterpretation = RGB
    push_tag(&mut out, 273, 4, 1, pixel_offset); // StripOffsets
    push_tag(&mut out, 277, 3, 1, 3); // SamplesPerPixel = 3
    push_tag(&mut out, 278, 4, 1, height); // RowsPerStrip
    push_tag(&mut out, 279, 4, 1, pixel_bytes as u32); // StripByteCounts
    push_tag(&mut out, 284, 3, 1, 1); // PlanarConfiguration = Chunky
    push_tag(&mut out, 339, 3, 3, sf_offset); // SampleFormat = [1, 1, 1] (uint)
    out.extend_from_slice(&0u32.to_le_bytes()); // Next IFD = 0

    for _ in 0..3 {
        out.extend_from_slice(&16u16.to_le_bytes());
    }
    for _ in 0..3 {
        out.extend_from_slice(&1u16.to_le_bytes());
    }
    while out.len() < pixel_offset as usize {
        out.push(0);
    }

    for p in rgb {
        let mut r = sanitize(p[0]) * exp_mul;
        let mut g = sanitize(p[1]) * exp_mul;
        let mut b = sanitize(p[2]) * exp_mul;
        let peak = r.max(g).max(b);
        if peak > KNEE {
            let over = peak - KNEE;
            let mapped = KNEE + HEADROOM * (over / (over + HEADROOM * 2.5));
            let sc = mapped / peak;
            r *= sc;
            g *= sc;
            b *= sc;
        }
        out.extend_from_slice(&linear_to_srgb_u16(r).to_le_bytes());
        out.extend_from_slice(&linear_to_srgb_u16(g).to_le_bytes());
        out.extend_from_slice(&linear_to_srgb_u16(b).to_le_bytes());
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_valid_openexr_preserving_hdr_values() {
        let pixels = [
            [12.5, 0.5, 0.0005],
            [0.0, 1.0, 2.25],
            [0.25, 0.75, 4.0],
            [0.01, 0.02, 0.03],
        ];
        let exr = encode_exr_f32(2, 2, &pixels).unwrap();
        assert_eq!(&exr[..4], &[0x76, 0x2F, 0x31, 0x01]);
        assert_eq!(u32::from_le_bytes(exr[4..8].try_into().unwrap()), 2);

        // Locate end of header (double NUL after last attr value? No, single NUL after last attr)
        // Verify first scanline offset points to y=0, data_size=24, B=[0.0005, 2.25], G=[0.5, 1.0], R=[12.5, 0.0].
        let expected_line0_len = 24i32.to_le_bytes();
        let tail_start = exr.len() - 2 * (8 + 24);
        assert_eq!(&exr[tail_start..tail_start + 4], &0i32.to_le_bytes());
        assert_eq!(&exr[tail_start + 4..tail_start + 8], &expected_line0_len);
        let b0 = f32::from_le_bytes(exr[tail_start + 8..tail_start + 12].try_into().unwrap());
        let g0 = f32::from_le_bytes(exr[tail_start + 16..tail_start + 20].try_into().unwrap());
        let r0 = f32::from_le_bytes(exr[tail_start + 24..tail_start + 28].try_into().unwrap());
        assert_eq!((r0, g0, b0), (12.5, 0.5, 0.0005));
    }

    #[test]
    fn decodes_r11g11b10_float_correctly() {
        // 1.0 in 11-bit ufloat = exp 15 << 6 = 0x3C0; in 10-bit ufloat = exp 15 << 5 = 0x1E0
        // 2.0 in 11-bit ufloat = exp 16 << 6 = 0x400
        let word = 0x3C0u32 | (0x400u32 << 11) | (0x1E0u32 << 22);
        assert_eq!(r11g11b10_to_f32(word), [1.0, 2.0, 1.0]);
        assert_eq!(r11g11b10_to_f32(0), [0.0, 0.0, 0.0]);
    }

    #[test]
    fn lanczos3_2x_preserves_dimensions_and_constant_hdr_color() {
        let src = vec![[3.5, 0.25, 0.05]; 4 * 3];
        let dst = scale_linear_rgb(&src, 4, 3, 8, 6);
        assert_eq!(dst.len(), 8 * 6);
        for p in dst {
            assert!((p[0] - 3.5).abs() < 1e-4);
            assert!((p[1] - 0.25).abs() < 1e-4);
            assert!((p[2] - 0.05).abs() < 1e-4);
        }
    }

    #[test]
    fn encodes_auto_metered_16bit_tiff_for_capture_one() {
        // Bright daytime scene (linear ~2.4) should auto-meter to middle gray (~0.18 linear -> ~0.46 sRGB -> ~30200 u16).
        let pixels = [[2.4, 2.4, 2.4]; 4];
        let tif = encode_tiff16_auto_metered(2, 2, &pixels).unwrap();
        assert_eq!(&tif[..4], b"II\x2a\x00");
        let pixel_start = tif.len() - 4 * 6;
        let r16 = u16::from_le_bytes([tif[pixel_start], tif[pixel_start + 1]]);
        assert!((29_000..=31_500).contains(&r16), "unexpected metered u16: {r16}");
    }
}
