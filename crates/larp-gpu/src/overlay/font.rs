//! The overlay's font: our own glyphs for the printable ASCII characters,
//! five pixels wide and nine high (seven above the baseline, two below
//! it), drawn here by hand. `#` is a pixel set; rows top to bottom, split
//! by `/`. [`glyph`] smooths them to ten by eighteen (Scale2x), which
//! rounds the diagonals.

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

/// The glyph of `c` as rows of bits (bit 4 the left column), a box for
/// what the font does not have.
fn rows(c: char) -> [u8; HEIGHT] {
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

/// The glyph of `c` smoothed to twice its size: `2 * HEIGHT` rows of
/// `2 * WIDTH` pixels, 64 where set, matching GDI grayscale coverage.
pub(crate) fn glyph(c: char) -> [[u8; 2 * WIDTH]; 2 * HEIGHT] {
    let rows = rows(c);
    let at = |x: isize, y: isize| {
        (0..WIDTH as isize).contains(&x)
            && (0..HEIGHT as isize).contains(&y)
            && rows[y as usize] >> (WIDTH as isize - 1 - x) & 1 != 0
    };
    let mut out = [[0; 2 * WIDTH]; 2 * HEIGHT];
    for y in 0..HEIGHT as isize {
        for x in 0..WIDTH as isize {
            // Scale2x: each pixel becomes four, a corner taking the colour
            // of the two neighbours beside it when those agree and the two
            // across disagree.
            let p = at(x, y);
            let (up, left, right, down) = (at(x, y - 1), at(x - 1, y), at(x + 1, y), at(x, y + 1));
            let e0 = if left == up && left != down && up != right {
                up
            } else {
                p
            };
            let e1 = if up == right && up != left && right != down {
                right
            } else {
                p
            };
            let e2 = if down == left && down != right && left != up {
                left
            } else {
                p
            };
            let e3 = if right == down && right != up && down != left {
                down
            } else {
                p
            };
            let (ox, oy) = (2 * x as usize, 2 * y as usize);
            out[oy][ox] = u8::from(e0) * 64;
            out[oy][ox + 1] = u8::from(e1) * 64;
            out[oy + 1][ox] = u8::from(e2) * 64;
            out[oy + 1][ox + 1] = u8::from(e3) * 64;
        }
    }
    out
}

type WideGlyph = [[u8; 18]; 18];

#[cfg(not(windows))]
pub(super) fn chinese(_: char) -> Option<WideGlyph> {
    None
}

// F9 and F10 can draw on different threads. Each lazily creates one DC
// and font, reuses them for cache misses and releases both on thread exit.
#[cfg(windows)]
pub(super) fn chinese(c: char) -> Option<WideGlyph> {
    use std::cell::RefCell;
    use std::collections::HashMap;
    thread_local! {
        static FONT: Option<gdi::Font> = gdi::Font::new();
        static GLYPHS: RefCell<HashMap<char, Option<WideGlyph>>> = RefCell::new(HashMap::new());
    }
    GLYPHS.with_borrow_mut(|cache| {
        *cache
            .entry(c)
            .or_insert_with(|| FONT.with(|font| font.as_ref()?.raster(c)))
    })
}

#[cfg(windows)]
mod gdi {
    use super::WideGlyph;
    use std::ptr::null_mut;
    use windows_sys::Win32::Graphics::Gdi::*;

    pub(super) struct Font {
        dc: HDC,
        font: HFONT,
        old: HGDIOBJ,
    }

    impl Font {
        pub(super) fn new() -> Option<Self> {
            // SAFETY: private memory DC. Drop restores the previous selection.
            unsafe {
                let dc = CreateCompatibleDC(null_mut());
                if dc.is_null() {
                    return None;
                }
                let font = CreateFontW(
                    -17,
                    0,
                    0,
                    0,
                    400,
                    0,
                    0,
                    0,
                    GB2312_CHARSET.into(),
                    0,
                    0,
                    0,
                    0,
                    windows_sys::w!("Microsoft YaHei UI"),
                );
                if font.is_null() {
                    DeleteDC(dc);
                    return None;
                }
                let old = SelectObject(dc, font);
                if old.is_null() {
                    DeleteObject(font);
                    DeleteDC(dc);
                    return None;
                }
                Some(Self { dc, font, old })
            }
        }

        pub(super) fn raster(&self, c: char) -> Option<WideGlyph> {
            let code = u16::try_from(c as u32).ok()?;
            let one = FIXED { value: 1, fract: 0 };
            let transform = MAT2 {
                eM11: one,
                eM22: one,
                ..Default::default()
            };
            let mut metrics = GLYPHMETRICS::default();
            // GGO_GRAY8_BITMAP uses one byte (0..=64) per pixel, with
            // each scanline padded to a DWORD boundary.
            let mut bits = [0u32; 5 * 18];
            let mut index = 0;
            // SAFETY: the DC lives for the call, and the byte count matches
            // the aligned output buffer. Only read validated rows below.
            let size = unsafe {
                if GetGlyphIndicesW(self.dc, &code, 1, &mut index, GGI_MARK_NONEXISTING_GLYPHS) != 1
                    || index == u16::MAX
                {
                    return None;
                }
                GetGlyphOutlineW(
                    self.dc,
                    code.into(),
                    GGO_GRAY8_BITMAP,
                    &mut metrics,
                    std::mem::size_of_val(&bits) as u32,
                    bits.as_mut_ptr().cast(),
                    &transform,
                )
            };
            let (w, h) = (metrics.gmBlackBoxX as usize, metrics.gmBlackBoxY as usize);
            if w == 0 || h == 0 || w > 18 || h > 18 || size as usize != w.next_multiple_of(4) * h {
                return None;
            }
            let x = metrics.gmptGlyphOrigin.x.clamp(0, (18 - w) as i32) as usize;
            let y = (15 - metrics.gmptGlyphOrigin.y).clamp(0, (18 - h) as i32) as usize;
            let mut glyph = [[0; 18]; 18];
            for row in 0..h {
                for col in 0..w {
                    let word = bits[row * w.div_ceil(4) + col / 4];
                    glyph[y + row][x + col] = word.to_ne_bytes()[col % 4];
                }
            }
            Some(glyph)
        }
    }

    impl Drop for Font {
        fn drop(&mut self) {
            // SAFETY: these handles are owned by this thread's Font.
            unsafe {
                SelectObject(self.dc, self.old);
                DeleteObject(self.font);
                DeleteDC(self.dc);
            }
        }
    }
}

#[cfg(all(test, windows))]
#[test]
fn cached_glyph_matches_windows_when_chinese_is_available() {
    let Some(expected) = gdi::Font::new().and_then(|font| font.raster('中')) else {
        return;
    };
    assert_eq!(chinese('中'), Some(expected));
    assert_eq!(chinese('中'), Some(expected));
    assert!(expected.iter().flatten().any(|&v| v > 0));
    assert!(expected.iter().flatten().all(|&v| v <= 64));
}
