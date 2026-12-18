//! The overlay's font.
//!
//! Printable ASCII keeps its own glyphs, five pixels wide and nine high
//! (seven above the baseline, two below it), drawn here by hand, smoothed
//! to ten by eighteen (Scale2x). Anything else — Chinese, Japanese, Korean,
//! and the signs of other scripts — comes from the host's own fonts
//! through GDI, at eighteen by eighteen, once per character and kept. That
//! is how the panels show a translated language without a glyph table for
//! every script in the program.
//!
//! A character the host cannot draw at all (no device context, no font) is
//! a box, what this font has always drawn for a character it lacks.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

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

/// A glyph drawn: `width` x `height` pixels before scaling, the cells of
/// the grid it takes (one for a letter, two for a character of a wide
/// script), and how much of each pixel is covered (0 to 255).
pub(crate) struct Drawn {
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) cells: u32,
    /// `width * height` coverages, rows top to bottom.
    pub(crate) mask: Vec<u8>,
}

/// The glyph of `c`: the hand-drawn one for printable ASCII, the host
/// font's for anything else, each made once.
pub(crate) fn glyph(c: char) -> Rc<Drawn> {
    thread_local! {
        static MADE: RefCell<HashMap<char, Rc<Drawn>>> = RefCell::new(HashMap::new());
    }
    MADE.with(|made| made.borrow_mut().entry(c).or_insert_with(|| Rc::new(draw(c))).clone())
}

fn draw(c: char) -> Drawn {
    let code = c as u32;
    if (0x20..0x7F).contains(&code) {
        ascii(c)
    } else {
        wide(c).unwrap_or_else(boxed)
    }
}

/// A letter, smoothed to twice its size.
fn ascii(c: char) -> Drawn {
    let rows = rows(c);
    let mut out = [[false; 2 * WIDTH]; 2 * HEIGHT];
    for y in 0..HEIGHT as isize {
        for x in 0..WIDTH as isize {
            // Scale2x: each pixel becomes four, a corner taking the colour
            // of the two neighbours beside it when those agree and the two
            // across disagree.
            let at = |x: isize, y: isize| {
                (0..WIDTH as isize).contains(&x)
                    && (0..HEIGHT as isize).contains(&y)
                    && rows[y as usize] >> (WIDTH as isize - 1 - x) & 1 != 0
            };
            let p = at(x, y);
            let (up, left, right, down) = (at(x, y - 1), at(x - 1, y), at(x + 1, y), at(x, y + 1));
            let e0 = if left == up && left != down && up != right { up } else { p };
            let e1 = if up == right && up != left && right != down { right } else { p };
            let e2 = if down == left && down != right && left != up { left } else { p };
            let e3 = if right == down && right != up && down != left { down } else { p };
            let (ox, oy) = (2 * x as usize, 2 * y as usize);
            out[oy][ox] = e0;
            out[oy][ox + 1] = e1;
            out[oy + 1][ox] = e2;
            out[oy + 1][ox + 1] = e3;
        }
    }
    let mut mask = Vec::with_capacity(2 * WIDTH * 2 * HEIGHT);
    for row in out {
        mask.extend(row.iter().map(|&on| if on { 255 } else { 0 }));
    }
    Drawn { width: 2 * WIDTH, height: 2 * HEIGHT, cells: 1, mask }
}

/// What this font draws for a character it has no glyph of: a box.
fn boxed() -> Drawn {
    let mut mask = vec![0u8; 18 * 18];
    for y in 0..18 {
        for x in 0..18 {
            let edge = x == 0 || y == 0 || x == 17 || y == 17;
            mask[y * 18 + x] = if edge { 200 } else { 0 };
        }
    }
    Drawn { width: 18, height: 18, cells: 2, mask }
}

/// The glyph of `c` as rows of bits (bit 4 the left column), a box for
/// what the font does not have.
fn rows(c: char) -> [u8; HEIGHT] {
    let code = c as u32;
    if !(0x20..0x7F).contains(&code) {
        return [0x1F, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1F, 0, 0];
    }
    let mut out = [0u8; HEIGHT];
    for (row, text) in GLYPHS[(code - 0x20) as usize].split('/').enumerate().take(HEIGHT) {
        out[row] = text.bytes().fold(0, |bits, b| (bits << 1) | u8::from(b == b'#'));
    }
    out
}

/// The host font's glyph of `c`, `None` when the host has no device
/// context or no font to draw it with.
#[cfg(windows)]
fn wide(c: char) -> Option<Drawn> {
    host::raster(c)
}

#[cfg(not(windows))]
fn wide(_c: char) -> Option<Drawn> {
    None
}

#[cfg(windows)]
mod host {
    //! The host's fonts, drawn into a 32-bit bitmap and read back as
    //! coverage: GDI draws white glyphs on a cleared bitmap, so a pixel's
    //! brightness is how much of it the glyph covers, its anti-aliasing
    //! included.

    use std::cell::RefCell;
    use std::mem::size_of;
    use std::ptr;

    use windows_sys::Win32::Graphics::Gdi::{
        ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLIP_DEFAULT_PRECIS,
        CreateCompatibleDC, CreateDIBSection, CreateFontW, DEFAULT_CHARSET, DEFAULT_PITCH, DeleteDC,
        DeleteObject, DIB_RGB_COLORS, FF_DONTCARE, FW_NORMAL, GetGlyphIndicesW, HBITMAP, HDC, HGDIOBJ,
        HFONT, OUT_TT_PRECIS, SelectObject, SetBkMode, SetTextColor, TRANSPARENT, TextOutW,
    };

    use super::Drawn;

    /// `GetGlyphIndicesW`'s flag: a character the font has no glyph for is
    /// reported as `0xFFFF` rather than drawn as the font's own box.
    const GGI_MARK_NONEXISTING_GLYPHS: u32 = 1;
    /// What that call writes for such a character.
    const NO_GLYPH: u16 = 0xFFFF;

    /// The bitmap's side: room for the tallest character of the faces
    /// asked for.
    const SIDE: i32 = 32;
    /// A drawn glyph's side before scaling, the height of a letter's.
    const CELL: usize = 18;
    /// The height asked of the font: a little under `CELL`, so the
    /// ascender and descender fit.
    const FONT_HEIGHT: i32 = -17;
    /// The faces, in the order tried; the first two ship with Windows.
    const FACES: [&str; 4] = ["Microsoft YaHei UI", "Microsoft YaHei", "SimHei", "Segoe UI"];

    thread_local! {
        static RASTER: RefCell<Option<Raster>> = const { RefCell::new(None) };
    }

    /// The glyph of `c`, `None` when the host draws nothing for it.
    pub(super) fn raster(c: char) -> Option<Drawn> {
        RASTER.with(|slot| {
            let mut slot = slot.borrow_mut();
            slot.get_or_insert_with(Raster::open).draw(c)
        })
    }

    struct Raster {
        dc: HDC,
        font: HFONT,
        bitmap: HBITMAP,
        bits: *mut u8,
        /// What the context had selected before, so `Drop` can put them
        /// back: an object still selected cannot be deleted.
        old_font: HGDIOBJ,
        old_bitmap: HGDIOBJ,
    }

    impl Raster {
        fn open() -> Self {
            // SAFETY: plain GDI set-up; every handle is checked before use
            // and released in `Drop`. The context is a memory one: a
            // screen context would have to be given back, and a glyph is
            // drawn off-screen anyway.
            unsafe {
                let dc = CreateCompatibleDC(ptr::null_mut());
                if dc.is_null() {
                    return Self::broken();
                }
                let mut info = BITMAPINFO::default();
                info.bmiHeader = BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: SIDE,
                    // Top-down: row 0 is the top of the picture.
                    biHeight: -SIDE,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..BITMAPINFOHEADER::default()
                };
                let mut bits: *mut core::ffi::c_void = ptr::null_mut();
                let bitmap =
                    CreateDIBSection(dc, &raw const info, DIB_RGB_COLORS, &raw mut bits, ptr::null_mut(), 0);
                if bitmap.is_null() || bits.is_null() {
                    DeleteDC(dc);
                    return Self::broken();
                }
                let mut font: HFONT = ptr::null_mut();
                for face in FACES {
                    let name: Vec<u16> = face.encode_utf16().chain([0]).collect();
                    let made = CreateFontW(
                        FONT_HEIGHT,
                        0,
                        0,
                        0,
                        FW_NORMAL as i32,
                        0,
                        0,
                        0,
                        u32::from(DEFAULT_CHARSET),
                        u32::from(OUT_TT_PRECIS),
                        u32::from(CLIP_DEFAULT_PRECIS),
                        u32::from(ANTIALIASED_QUALITY),
                        u32::from(DEFAULT_PITCH | FF_DONTCARE),
                        name.as_ptr(),
                    );
                    // `CreateFontW` returns a handle for a name the system
                    // does not have, having substituted one, so asking is
                    // not a check; a face that has no glyph for the
                    // character is caught in `draw` instead.
                    if !made.is_null() {
                        font = made;
                        break;
                    }
                }
                let old_bitmap = SelectObject(dc, bitmap as HGDIOBJ);
                let old_font = if font.is_null() {
                    ptr::null_mut()
                } else {
                    SelectObject(dc, font as HGDIOBJ)
                };
                SetBkMode(dc, TRANSPARENT as i32);
                SetTextColor(dc, 0x00FF_FFFF);
                Self { dc, font, bitmap, bits: bits.cast(), old_font, old_bitmap }
            }
        }

        /// A raster that draws nothing: every glyph is a box.
        fn broken() -> Self {
            Self {
                dc: ptr::null_mut(),
                font: ptr::null_mut(),
                bitmap: ptr::null_mut(),
                bits: ptr::null_mut(),
                old_font: ptr::null_mut(),
                old_bitmap: ptr::null_mut(),
            }
        }

        fn draw(&mut self, c: char) -> Option<Drawn> {
            if self.bits.is_null() || self.dc.is_null() || self.font.is_null() {
                return None;
            }
            // SAFETY: the buffer is `SIDE * SIDE` 4-byte pixels of the
            // bitmap this device context has selected.
            unsafe {
                let mut wide = [0u16; 2];
                let text = c.encode_utf16(&mut wide);
                let asked = text.len() as i32;
                // A face without a glyph for `c` would draw its own box;
                // ask first, so the caller's box is the one that shows.
                let mut indexes = [0u16; 2];
                let got = GetGlyphIndicesW(
                    self.dc,
                    text.as_ptr(),
                    asked,
                    indexes.as_mut_ptr(),
                    GGI_MARK_NONEXISTING_GLYPHS,
                );
                if got != asked as u32 || indexes[..text.len()].contains(&NO_GLYPH) {
                    return None;
                }
                ptr::write_bytes(self.bits, 0, (SIDE * SIDE * 4) as usize);
                if TextOutW(self.dc, 0, 0, text.as_ptr(), asked) == 0 {
                    return None;
                }
            }
            let mut bounds = (SIDE, SIDE, -1i32, -1i32);
            for y in 0..SIDE {
                for x in 0..SIDE {
                    if self.coverage(x, y) > 8 {
                        bounds.0 = bounds.0.min(x);
                        bounds.1 = bounds.1.min(y);
                        bounds.2 = bounds.2.max(x);
                        bounds.3 = bounds.3.max(y);
                    }
                }
            }
            let (min_x, min_y, max_x, max_y) = bounds;
            if max_x < min_x || max_y < min_y {
                return None;
            }
            let (across, down) = (max_x - min_x + 1, max_y - min_y + 1);
            let mut mask = vec![0u8; CELL * CELL];
            let left = ((CELL as i32 - across).max(0) / 2) as usize;
            for y in 0..down.min(CELL as i32) {
                for x in 0..across.min(CELL as i32) {
                    let (at_x, at_y) = (left + x as usize, y as usize);
                    mask[at_y * CELL + at_x] = self.coverage(min_x + x, min_y + y);
                }
            }
            Some(Drawn { width: CELL, height: CELL, cells: 2, mask })
        }

        /// How much of the bitmap's pixel the glyph covers (0 to 255).
        fn coverage(&self, x: i32, y: i32) -> u8 {
            if !(0..SIDE).contains(&x) || !(0..SIDE).contains(&y) || self.bits.is_null() {
                return 0;
            }
            let at = ((y * SIDE + x) * 4) as isize;
            // SAFETY: inside the bitmap's pixels, as checked.
            let pixel = unsafe { std::slice::from_raw_parts(self.bits.offset(at), 3) };
            // Against a black cleared bitmap, white text: the brightest
            // channel is the coverage.
            pixel[0].max(pixel[1]).max(pixel[2])
        }
    }

    impl Drop for Raster {
        fn drop(&mut self) {
            if self.dc.is_null() {
                return;
            }
            // SAFETY: the handles are ours and not used after this. What
            // the context had selected is put back first: deleting an
            // object that is still selected in a context fails, and the
            // handle would leak for the thread's life.
            unsafe {
                if !self.old_bitmap.is_null() {
                    SelectObject(self.dc, self.old_bitmap);
                }
                if !self.old_font.is_null() {
                    SelectObject(self.dc, self.old_font);
                }
                if !self.bitmap.is_null() {
                    DeleteObject(self.bitmap as HGDIOBJ);
                }
                if !self.font.is_null() {
                    DeleteObject(self.font as HGDIOBJ);
                }
                DeleteDC(self.dc);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{boxed, glyph, wide};

    #[test]
    fn a_letter_is_one_cell_and_drawn_by_hand() {
        let a = glyph('A');
        assert_eq!(a.cells, 1);
        assert_eq!((a.width, a.height), (10, 18));
        assert!(a.mask.iter().any(|&v| v > 0));
    }

    #[test]
    fn a_chinese_character_is_two_cells_from_the_host_font() {
        let Some(drawn) = wide('窗') else {
            // No device context here (a bare session): nothing to check.
            return;
        };
        assert_eq!(drawn.cells, 2);
        assert_eq!((drawn.width, drawn.height), (18, 18));
        let ink = drawn.mask.iter().filter(|&&v| v > 0).count();
        assert!(ink > 40, "the host font drew only {ink} pixels of 窗");
        let shades: std::collections::BTreeSet<u8> =
            drawn.mask.iter().copied().filter(|&v| v > 0).collect();
        assert!(shades.len() > 2, "anti-aliasing gives more than one shade: {shades:?}");
    }

    #[test]
    fn the_box_stands_for_what_the_font_lacks() {
        let empty = boxed();
        assert_eq!(empty.cells, 2);
        assert_eq!((empty.width, empty.height), (18, 18));
    }
}
