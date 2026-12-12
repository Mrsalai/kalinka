//! The overlay's font: our own glyphs for the printable ASCII characters,
//! five pixels wide and nine high (seven above the baseline, two below
//! it), drawn here by hand. `#` is a pixel set; rows top to bottom, split
//! by `/`. [`glyph`] smooths ASCII glyphs to ten by eighteen (Scale2x),
//! which rounds the diagonals, and rasterizes non-ASCII (e.g. CJK) glyphs
//! on demand via Windows GDI (`Microsoft YaHei UI`).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// Glyphs from 0x20 (space) to 0x7E (tilde).
const GLYPHS: [&str; 95] = [
    "...../...../...../...../...../...../...../...../.....", // space
    "..#../..#../..#../..#../..#../...../..#../...../.....", // !
    ".#.#./.#.#./...../...../...../...../...../...../.....", // "
    ".#.#./.#.#./#####/.#.#./#####/.#.#./.#.#./...../.....", // #
    "..#../.####/#.#../.###./..#.#/####./..#../...../.....", // $
    "##.../##..#/...#./..#../.#.../#..##/...##/...../.....", // %
    ".##../#..#./#.#../.#.../#.#.#/#..#./.##.#/...../.....", // &
    "..#../..#../...../...../...../...../...../...../.....", // '
    "...#./..#../.#.../.#.../.#.../..#../...#./...../.....", // (
    ".#.../..#../...#./...#./...#./..#../.#.../...../.....", // )
    "...../..#../#.#.#/.###./#.#.#/..#../...../...../.....", // *
    "...../..#../..#../#####/..#../..#../...../...../.....", // +
    "...../...../...../...../...../..#../..#../.#.../.....", // ,
    "...../...../...../#####/...../...../...../...../.....", // -
    "...../...../...../...../...../...../..#../...../.....", // .
    "...../....#/...#./..#../.#.../#..../...../...../.....", // /
    ".###./#...#/#..##/#.#.#/##..#/#...#/.###./...../.....", // 0
    "..#../.##../..#../..#../..#../..#../.###./...../.....", // 1
    ".###./#...#/....#/...#./..#../.#.../#####/...../.....", // 2
    "#####/...#./..#../...#./....#/#...#/.###./...../.....", // 3
    "...#./..##./.#.#./#..#./#####/...#./...#./...../.....", // 4
    "#####/#..../####./....#/....#/#...#/.###./...../.....", // 5
    "..##./.#.../#..../####./#...#/#...#/.###./...../.....", // 6
    "#####/....#/...#./..#../.#.../.#.../.#.../...../.....", // 7
    ".###./#...#/#...#/.###./#...#/#...#/.###./...../.....", // 8
    ".###./#...#/#...#/.####/....#/...#./.##../...../.....", // 9
    "...../...../..#../...../...../..#../...../...../.....", // :
    "...../...../..#../...../...../..#../.#.../...../.....", // ;
    "...#./..#../.#.../#..../.#.../..#../...#./...../.....", // <
    "...../...../#####/...../#####/...../...../...../.....", // =
    ".#.../..#../...#./....#/...#./..#../.#.../...../.....", // >
    ".###./#...#/....#/...#./..#../...../..#../...../.....", // ?
    ".###./#...#/....#/.##.#/#.#.#/#.#.#/.###./...../.....", // @
    ".###./#...#/#...#/#####/#...#/#...#/#...#/...../.....", // A
    "####./#...#/#...#/####./#...#/#...#/####./...../.....", // B
    ".###./#...#/#..../#..../#..../#...#/.###./...../.....", // C
    "###../#..#./#...#/#...#/#...#/#..#./###../...../.....", // D
    "#####/#..../#..../####./#..../#..../#####/...../.....", // E
    "#####/#..../#..../####./#..../#..../#..../...../.....", // F
    ".###./#...#/#..../#.###/#...#/#...#/.####/...../.....", // G
    "#...#/#...#/#...#/#####/#...#/#...#/#...#/...../.....", // H
    ".###./..#../..#../..#../..#../..#../.###./...../.....", // I
    "..###/...#./...#./...#./...#./#..#./.##../...../.....", // J
    "#...#/#..#./#.#../##.../#.#../#..#./#...#/...../.....", // K
    "#..../#..../#..../#..../#..../#..../#####/...../.....", // L
    "#...#/##.##/#.#.#/#.#.#/#...#/#...#/#...#/...../.....", // M
    "#...#/#...#/##..#/#.#.#/#..##/#...#/#...#/...../.....", // N
    ".###./#...#/#...#/#...#/#...#/#...#/.###./...../.....", // O
    "####./#...#/#...#/####./#..../#..../#..../...../.....", // P
    ".###./#...#/#...#/#...#/#.#.#/#..#./.##.#/...../.....", // Q
    "####./#...#/#...#/####./#.#../#..#./#...#/...../.....", // R
    ".####/#..../#..../.###./....#/....#/####./...../.....", // S
    "#####/..#../..#../..#../..#../..#../..#../...../.....", // T
    "#...#/#...#/#...#/#...#/#...#/#...#/.###./...../.....", // U
    "#...#/#...#/#...#/#...#/#...#/.#.#./..#../...../.....", // V
    "#...#/#...#/#...#/#.#.#/#.#.#/#.#.#/.#.#./...../.....", // W
    "#...#/#...#/.#.#./..#../.#.#./#...#/#...#/...../.....", // X
    "#...#/#...#/#...#/.#.#./..#../..#../..#../...../.....", // Y
    "#####/....#/...#./..#../.#.../#..../#####/...../.....", // Z
    ".###./.#.../.#.../.#.../.#.../.#.../.###./...../.....", // [
    "...../#..../.#.../..#../...#./....#/...../...../.....", // backslash
    ".###./...#./...#./...#./...#./...#./.###./...../.....", // ]
    "..#../.#.#./#...#/...../...../...../...../...../.....", // ^
    "...../...../...../...../...../...../#####/...../.....", // _
    ".#.../..#../...../...../...../...../...../...../.....", // `
    "...../...../.###./....#/.####/#...#/.####/...../.....", // a
    "#..../#..../#.##./##..#/#...#/#...#/####./...../.....", // b
    "...../...../.###./#..../#..../#...#/.###./...../.....", // c
    "....#/....#/.##.#/#..##/#...#/#...#/.####/...../.....", // d
    "...../...../.###./#...#/#####/#..../.###./...../.....", // e
    "..##./.#..#/.#.../###../.#.../.#.../.#.../...../.....", // f
    "...../...../.####/#...#/#...#/#...#/.####/....#/.###.", // g
    "#..../#..../#.##./##..#/#...#/#...#/#...#/...../.....", // h
    "..#../...../.##../..#../..#../..#../.###./...../.....", // i
    "...#./...../..##./...#./...#./...#./...#./#..#./.##..", // j
    "#..../#..../#..#./#.#../##.../#.#../#..#./...../.....", // k
    ".##../..#../..#../..#../..#../..#../.###./...../.....", // l
    "...../...../##.#./#.#.#/#.#.#/#.#.#/#.#.#/...../.....", // m
    "...../...../#.##./##..#/#...#/#...#/#...#/...../.....", // n
    "...../...../.###./#...#/#...#/#...#/.###./...../.....", // o
    "...../...../####./#...#/#...#/#...#/####./#..../#....", // p
    "...../...../.####/#...#/#...#/#...#/.####/....#/....#", // q
    "...../...../#.##./##..#/#..../#..../#..../...../.....", // r
    "...../...../.###./#..../.###./....#/####./...../.....", // s
    ".#.../.#.../###../.#.../.#.../.#..#/..##./...../.....", // t
    "...../...../#...#/#...#/#...#/#..##/.##.#/...../.....", // u
    "...../...../#...#/#...#/#...#/.#.#./..#../...../.....", // v
    "...../...../#...#/#...#/#.#.#/#.#.#/.#.#./...../.....", // w
    "...../...../#...#/.#.#./..#../.#.#./#...#/...../.....", // x
    "...../...../#...#/#...#/#...#/#...#/.####/....#/.###.", // y
    "...../...../#####/...#./..#../.#.../#####/...../.....", // z
    "...#./..#../..#../.#.../..#../..#../...#./...../.....", // {
    "..#../..#../..#../..#../..#../..#../..#../...../.....", // |
    ".#.../..#../..#../...#./..#../..#../.#.../...../.....", // }
    "...../...../.#.../#.#.#/...#./...../...../...../.....", // ~
];

/// A glyph's size before smoothing.
pub(crate) const WIDTH: usize = 5;
pub(crate) const HEIGHT: usize = 9;
pub(crate) const WIDE_WIDTH: usize = 22;

/// A rasterized glyph (per-pixel coverage `0..=255`): narrow (`10x18`) for
/// half-width characters or wide (`22x18`) for full-width CJK characters.
#[derive(Clone, Copy)]
#[allow(clippy::large_enum_variant)]
pub(crate) enum Glyph {
    Narrow([[u8; 2 * WIDTH]; 2 * HEIGHT]),
    Wide([[u8; WIDE_WIDTH]; 2 * HEIGHT]),
}

impl Glyph {
    pub(crate) fn width(&self) -> usize {
        match self {
            Self::Narrow(_) => 2 * WIDTH,
            Self::Wide(_) => WIDE_WIDTH,
        }
    }

    pub(crate) fn alpha(&self, gy: usize, gx: usize) -> u8 {
        match self {
            Self::Narrow(rows) => rows[gy][gx],
            Self::Wide(rows) => rows[gy][gx],
        }
    }
}

/// Whether `c` occupies two half-width grid columns (East Asian wide / fullwidth).
pub(crate) fn is_wide(c: char) -> bool {
    matches!(
        c as u32,
        0x1100..=0x115F
            | 0x2E80..=0x303E
            | 0x3041..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE19
            | 0xFE30..=0xFE6F
            | 0xFF01..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x20000..=0x2FFFD
            | 0x30000..=0x3FFFD
    )
}

/// Display columns consumed by `c` on the panel grid (`2` for CJK wide, `1` otherwise).
pub(crate) fn char_cols(c: char) -> usize {
    if is_wide(c) { 2 } else { 1 }
}

/// Display width of `text` in half-width grid columns.
pub(crate) fn display_width(text: &str) -> usize {
    text.chars().map(char_cols).sum()
}

/// The glyph of ASCII `c` as rows of bits (bit 4 the left column).
fn ascii_rows(c: char) -> [u8; HEIGHT] {
    let code = c as u32;
    if !(0x20..0x7F).contains(&code) {
        return [0x1F, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1F, 0, 0];
    }
    let mut out = [0u8; HEIGHT];
    for (row, text) in GLYPHS[(code - 0x20) as usize]
        .split('/')
        .enumerate()
        .take(HEIGHT)
    {
        out[row] = text
            .bytes()
            .fold(0, |bits, b| (bits << 1) | u8::from(b == b'#'));
    }
    out
}

fn ascii_glyph(c: char) -> Glyph {
    let rows = ascii_rows(c);
    let at = |x: isize, y: isize| {
        (0..WIDTH as isize).contains(&x)
            && (0..HEIGHT as isize).contains(&y)
            && rows[y as usize] >> (WIDTH as isize - 1 - x) & 1 != 0
    };
    let mut out = [[0u8; 2 * WIDTH]; 2 * HEIGHT];
    for y in 0..HEIGHT as isize {
        for x in 0..WIDTH as isize {
            // Scale2x: each pixel becomes four, a corner taking the colour
            // of the two neighbours beside it when those agree and the two
            // across disagree.
            let p = at(x, y);
            let (up, left, right, down) = (at(x, y - 1), at(x - 1, y), at(x + 1, y), at(x, y + 1));
            let e0 = if left == up && left != down && up != right { up } else { p };
            let e1 = if up == right && up != left && right != down { right } else { p };
            let e2 = if down == left && down != right && left != up { left } else { p };
            let e3 = if right == down && right != up && down != left { down } else { p };
            let (ox, oy) = (2 * x as usize, 2 * y as usize);
            out[oy][ox] = if e0 { 255 } else { 0 };
            out[oy][ox + 1] = if e1 { 255 } else { 0 };
            out[oy + 1][ox] = if e2 { 255 } else { 0 };
            out[oy + 1][ox + 1] = if e3 { 255 } else { 0 };
        }
    }
    Glyph::Narrow(out)
}

fn fallback_box(wide: bool) -> Glyph {
    if wide {
        let mut out = [[0u8; WIDE_WIDTH]; 2 * HEIGHT];
        for x in 2..(WIDE_WIDTH - 2) {
            out[2][x] = 255;
            out[2 * HEIGHT - 3][x] = 255;
        }
        for y in 2..(2 * HEIGHT - 2) {
            out[y][2] = 255;
            out[y][WIDE_WIDTH - 3] = 255;
        }
        Glyph::Wide(out)
    } else {
        ascii_glyph('\x7F')
    }
}

fn rasterize_gdi(c: char, wide: bool) -> Option<Glyph> {
    use windows::Win32::Foundation::{COLORREF, RECT};
    use windows::Win32::Graphics::Gdi::{
        ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLIP_DEFAULT_PRECIS,
        CreateCompatibleDC, CreateDIBSection, CreateFontW, DEFAULT_CHARSET, DIB_RGB_COLORS,
        DT_CENTER, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW,
        FF_DONTCARE, FW_NORMAL, GdiFlush, OUT_DEFAULT_PRECIS, SelectObject, SetBkMode,
        SetTextColor, TRANSPARENT,
    };
    use windows::core::w;

    let w = if wide { WIDE_WIDTH } else { 2 * WIDTH };
    let h = 2 * HEIGHT;

    // SAFETY: owns temporary GDI DC/bitmap/font handles for this call and frees them before returning.
    unsafe {
        let hdc = CreateCompatibleDC(None);
        if hdc.is_invalid() {
            return None;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let Ok(hbmp) = CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(hdc);
            return None;
        };
        if bits.is_null() {
            let _ = DeleteObject(hbmp.into());
            let _ = DeleteDC(hdc);
            return None;
        }
        std::ptr::write_bytes(bits.cast::<u8>(), 0, w * h * 4);
        let old_bmp = SelectObject(hdc, hbmp.into());

        let hfont = CreateFontW(
            -16,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            FF_DONTCARE.0 as u32,
            w!("Microsoft YaHei UI"),
        );
        let old_font = if !hfont.is_invalid() { SelectObject(hdc, hfont.into()) } else { Default::default() };

        let _ = SetBkMode(hdc, TRANSPARENT);
        let _ = SetTextColor(hdc, COLORREF(0x00FF_FFFF));
        let mut utf16 = [0u16; 2];
        let text = c.encode_utf16(&mut utf16);
        let mut rc = RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 };
        let _ = DrawTextW(hdc, text, &mut rc, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        let _ = GdiFlush();

        let pixels = std::slice::from_raw_parts(bits.cast::<u8>(), w * h * 4);
        let glyph = if wide {
            let mut rows = [[0u8; WIDE_WIDTH]; 2 * HEIGHT];
            for y in 0..h {
                for x in 0..w {
                    let p = &pixels[(y * w + x) * 4..];
                    rows[y][x] = p[0].max(p[1]).max(p[2]);
                }
            }
            Glyph::Wide(rows)
        } else {
            let mut rows = [[0u8; 2 * WIDTH]; 2 * HEIGHT];
            for y in 0..h {
                for x in 0..w {
                    let p = &pixels[(y * w + x) * 4..];
                    rows[y][x] = p[0].max(p[1]).max(p[2]);
                }
            }
            Glyph::Narrow(rows)
        };

        if !old_font.is_invalid() {
            SelectObject(hdc, old_font);
        }
        if !hfont.is_invalid() {
            let _ = DeleteObject(hfont.into());
        }
        SelectObject(hdc, old_bmp);
        let _ = DeleteObject(hbmp.into());
        let _ = DeleteDC(hdc);
        Some(glyph)
    }
}

/// The glyph of `c` as alpha coverage rows (`0..=255`): Scale2x for ASCII, cached Windows GDI
/// rasterization (`Microsoft YaHei UI`) for non-ASCII characters.
pub(crate) fn glyph(c: char) -> Glyph {
    if (0x20..0x7F).contains(&(c as u32)) {
        return ascii_glyph(c);
    }
    static CACHE: OnceLock<Mutex<HashMap<char, Glyph>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(&g) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&c) {
        return g;
    }
    let wide = is_wide(c);
    let g = rasterize_gdi(c, wide).unwrap_or_else(|| fallback_box(wide));
    cache.lock().unwrap_or_else(|e| e.into_inner()).insert(c, g);
    g
}

#[cfg(test)]
mod tests {
    use super::{Glyph, WIDE_WIDTH, display_width, glyph};

    #[test]
    fn wide_glyphs_measure_two_columns_and_rasterize_via_gdi() {
        assert_eq!(display_width("画面 A"), 6);
        let g = glyph('画');
        assert_eq!(g.width(), WIDE_WIDTH);
        assert!(matches!(g, Glyph::Wide(_)));
        let non_zero = (0..2 * super::HEIGHT)
            .flat_map(|y| (0..WIDE_WIDTH).map(move |x| g.alpha(y, x)))
            .filter(|&a| a > 0)
            .count();
        assert!(non_zero > 20, "expected rasterized pixels for CJK glyph, got {non_zero}");
    }
}
