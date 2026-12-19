//! Archivo, the launcher's typeface: measuring, wrapping and drawing.

mod rtl;

use crate::canvas::Canvas;
use crate::geometry::Point;
use crate::theme::Rgb;
use ab_glyph::{Font, FontRef, GlyphId, point};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::sync::LazyLock;

/// The instances of Archivo the overlays use (weight, width).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Face {
    /// 500, 100%: running text.
    Regular,
    /// 600, 100%: values.
    SemiBold,
    /// 700, 100%: group titles.
    Bold,
    /// 800, 108%: headings.
    Heading,
    /// Italic 800, 112%: tabs and units.
    ItalicBold,
    /// Italic 900, 118%: the mark and the large figures.
    ItalicBlack,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextStyle {
    pub face: Face,
    /// The em size, in design units.
    pub size: f32,
}

impl TextStyle {
    pub const fn new(face: Face, size: f32) -> Self {
        Self { face, size }
    }
}

// Verified against every instance by make-fonts.py.
const EM: f32 = 1000.0;
const CAP_HEIGHT: f32 = 686.0;

impl Face {
    fn font(self) -> &'static FontRef<'static> {
        static FONTS: LazyLock<[FontRef<'static>; 6]> = LazyLock::new(|| {
            let files: [&[u8]; 6] = [
                include_bytes!("../assets/Regular.ttf"),
                include_bytes!("../assets/SemiBold.ttf"),
                include_bytes!("../assets/Bold.ttf"),
                include_bytes!("../assets/Heading.ttf"),
                include_bytes!("../assets/ItalicBold.ttf"),
                include_bytes!("../assets/ItalicBlack.ttf"),
            ];
            files.map(|bytes| FontRef::try_from_slice(bytes).expect("embedded overlay font"))
        });
        &FONTS[self as usize]
    }
}


// Keep one backing buffer per file. All faces in a TTC borrow the same bytes.
struct FontFile {
    data: Vec<u8>,
    indices: &'static [u32],
}

impl FontFile {
    fn faces(&self) -> impl Iterator<Item = FontRef<'_>> {
        self.indices.iter().filter_map(|&index| {
            FontRef::try_from_slice_and_index(&self.data, index).ok()
        })
    }
}

fn fallback_fonts() -> &'static [FontRef<'static>] {
    static FILES: LazyLock<Vec<FontFile>> = LazyLock::new(|| {
        let mut files = Vec::new();
        let mut try_file = |path: &str, indices: &'static [u32]| {
            if let Ok(data) = std::fs::read(path) {
                files.push(FontFile { data, indices });
            }
        };
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".to_owned());
        let fonts_dir = std::path::Path::new(&windir).join("Fonts");
        let p = |name: &str| fonts_dir.join(name).to_string_lossy().into_owned();
        // Latin extended / Cyrillic first; Chinese after.
        try_file(&p("segoeui.ttf"), &[0]);
        try_file(&p("tahoma.ttf"), &[0]);
        try_file(&p("malgun.ttf"), &[0]);
        try_file(&p("YuGothM.ttc"), &[0]);
        try_file(&p("meiryo.ttc"), &[0]);
        try_file(&p("msgothic.ttc"), &[0]);
        try_file(&p("msyh.ttc"), &[0, 1]);
        try_file(&p("simsun.ttc"), &[0]);
        try_file(&p("arial.ttf"), &[0]);
        for path in [
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansArabic-Regular.ttf",
        ] {
            try_file(path, &[0]);
        }
        for path in [
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        ] {
            try_file(path, &[0, 1, 2, 3]);
        }
        files
    });
    static FONTS: LazyLock<Vec<FontRef<'static>>> =
        LazyLock::new(|| FILES.iter().flat_map(FontFile::faces).collect());
    &FONTS
}

#[test]
fn fallback_faces_share_bytes_and_skip_invalid_indices() {
    let file = FontFile {
        data: include_bytes!("../assets/Regular.ttf").to_vec(),
        indices: &[0, 1, 0],
    };
    let faces: Vec<_> = file.faces().collect();
    assert_eq!(faces.len(), 2);
    for face in faces {
        assert_eq!(face.font_data().as_ptr(), file.data.as_ptr());
    }
}

fn font_for(face: Face, slot: u8) -> &'static FontRef<'static> {
    if slot == 0 {
        return face.font();
    }
    fallback_fonts().get((slot - 1) as usize).unwrap_or_else(|| face.font())
}

/// Finds a font for `c`: the primary face, else the first fallback with the
/// glyph, else the primary face's replacement.
fn find_glyph(face: Face, c: char) -> (u8, GlyphId) {
    let primary = face.font();
    let gid = primary.glyph_id(c);
    if gid.0 != 0 {
        return (0, gid);
    }
    for (i, f) in fallback_fonts().iter().enumerate() {
        let id = f.glyph_id(c);
        if id.0 != 0 {
            return ((i + 1) as u8, id);
        }
    }
    (0, primary.glyph_id('?'))
}

enum Mark {
    Glyph { font: u8, glyph: GlyphId },
    Arrow { left: bool },
}

// Accumulate advances in font units. Rounding to output pixels only happens
// at paint time, so changing the output scale cannot change a line break.
#[derive(Clone, Copy)]
struct Pen {
    face: Face,
    unit: f32,
    tracking: f32,
    previous: Option<(u8, GlyphId)>,
    advance: f32,
}

impl Pen {
    fn new(style: TextStyle) -> Self {
        Self {
            face: style.face,
            unit: style.size.max(0.0) / EM,
            tracking: if style.face == Face::ItalicBlack { -0.01 * EM } else { 0.0 },
            previous: None,
            advance: 0.0,
        }
    }

    fn width(&self) -> f32 {
        self.advance * self.unit
    }

    fn push(&mut self, c: char) -> (Mark, f32) {
        if matches!(c, '←' | '→') {
            let x = self.width();
            self.previous = None;
            self.advance += EM;
            return (Mark::Arrow { left: c == '←' }, x);
        }
        let (slot, id) = find_glyph(self.face, c);
        if let Some((prev_slot, prev)) = self.previous.replace((slot, id)) {
            if prev_slot == slot {
                self.advance += font_for(self.face, slot).kern_unscaled(prev, id) + self.tracking;
            }
        }
        let x = self.width();
        let f = font_for(self.face, slot);
        // Normalise fallback advances to the 1000-unit em the design uses.
        let em_scale = if slot == 0 { 1.0 } else { EM / f.units_per_em().unwrap_or(EM) };
        self.advance += f.h_advance_unscaled(id) * em_scale;
        (Mark::Glyph { font: slot, glyph: id }, x)
    }
}

/// The width `text` takes, in design units. Digits are all equally wide,
/// so a changing figure does not move what stands beside it.
pub fn measure(text: &str, style: TextStyle) -> f32 {
    let text = larp_core::i18n::ui(text);
    if rtl::arabic(text) {
        return rtl::layout(text, style, |_, _, _| {});
    }
    let mut pen = Pen::new(style);
    for c in text.chars() {
        pen.push(c);
    }
    pen.width()
}

/// `text` in lines no wider than `width`, broken at spaces. At most
/// `most` lines; the last ends in an ellipsis when text is left over.
fn console_name_space(s: &str, i: usize) -> bool {
    s[..i].ends_with("Series") && (s[i..].starts_with(" S") || s[i..].starts_with(" X"))
}

pub fn wrap(text: &str, style: TextStyle, width: f32, most: usize) -> Vec<String> {
    let text = larp_core::i18n::ui(text);
    let mut lines = Vec::new();
    let mut rest = text.trim();
    while !rest.is_empty() && lines.len() < most && width > 0.0 {
        if lines.len() + 1 == most {
            let line = fit(rest, style, width);
            if !line.is_empty() {
                lines.push(line);
            }
            break;
        }

        if rtl::arabic(rest) {
            let mut end = rtl::prefix(rest, style, width, false);
            if end == 0 { break; }
            if end < rest.len() && (!rest[end..].starts_with(char::is_whitespace) || console_name_space(rest, end)) {
                end = rest[..end].char_indices().rev()
                    .find(|&(i, c)| c.is_whitespace() && !console_name_space(rest, i))
                    .map_or(end, |(i, _)| i);
            }
            lines.push(rest[..end].trim_end().to_owned());
            rest = rest[end..].trim_start();
            continue;
        }
        let mut pen = Pen::new(style);
        let mut end = rest.len();
        let mut space = None;
        for (i, c) in rest.char_indices() {
            // Keep the console name together. CJK text can wrap between characters.
            if c.is_whitespace() && !console_name_space(rest, i) {
                space = Some(i);
            } else if matches!(c, '\u{3040}'..='\u{30ff}' | '\u{4e00}'..='\u{9fff}') && i > 0 {
                space = Some(i);
            }
            pen.push(c);
            if pen.width() > width {
                if console_name_space(rest, i) && i > 6 {
                    space = Some(i - 6);
                }
                // A single long word can span lines. Never split a UTF-8 character.
                end = space.unwrap_or(i);
                break;
            }
        }
        if end == 0 {
            if measure("…", style) <= width {
                lines.push("…".to_owned());
            }
            break;
        }
        lines.push(rest[..end].trim_end().to_owned());
        rest = rest[end..].trim_start();
    }
    lines
}

/// `text`, cut with an ellipsis to fit `width`.
pub fn fit(text: &str, style: TextStyle, width: f32) -> String {
    let text = larp_core::i18n::ui(text);
    if measure(text, style) <= width {
        return text.to_owned();
    }
    let mut pen = Pen::new(style);
    if rtl::arabic(text) {
        if measure("…", style) > width { return String::new(); }
        let cut = rtl::prefix(text, style, width, true);
        return format!("{}…", text[..cut].trim_end());
    }
    let mut cut = None;
    for (i, c) in text.char_indices() {
        let mut ending = pen;
        ending.push('…');
        if ending.width() > width {
            break;
        }
        cut = Some(i);
        pen.push(c);
    }
    cut.map(|end| format!("{}…", text[..end].trim_end())).unwrap_or_default()
}

/// The baseline that centres capitals and digits of `style` on `middle`.
pub fn baseline(middle: f32, style: TextStyle) -> f32 {
    middle + style.size * (CAP_HEIGHT / EM * 0.5)
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    face: Face,
    font: u8,
    size_bits: u32,
    glyph: GlyphId,
    quarter: u8,
}

#[derive(Default)]
struct Mask {
    left: i32,
    top: i32,
    width: usize,
    coverage: Vec<u8>,
}

impl Mask {
    fn rasterize(key: Key) -> Self {
        let font = font_for(key.face, key.font);
        // ab_glyph's scale is the font's line height, not the em size.
        let em = if key.font == 0 { EM } else { font.units_per_em().unwrap_or(EM) };
        let scale = f32::from_bits(key.size_bits) * font.height_unscaled() / em;
        let glyph = key.glyph.with_scale_and_position(scale, point(f32::from(key.quarter) * 0.25, 0.0));
        let Some(outline) = font.outline_glyph(glyph) else {
            return Self::default(); // Spaces.
        };
        let bounds = outline.px_bounds();
        let width = bounds.width() as usize;
        let mut coverage = vec![0; width * bounds.height() as usize];
        outline.draw(|x, y, alpha| {
            coverage[y as usize * width + x as usize] = (alpha * 255.0).round() as u8;
        });
        Self { left: bounds.min.x as i32, top: bounds.min.y as i32, width, coverage }
    }

    fn paint(&self, canvas: &mut Canvas, x: i32, y: i32, colour: Rgb) {
        if self.width == 0 {
            return;
        }
        if canvas.translucent() {
            for (dy, row) in self.coverage.chunks_exact(self.width).enumerate() {
                let row_y = y.saturating_add(self.top + dy as i32);
                for (dx, &alpha) in row.iter().enumerate() {
                    if alpha != 0 {
                        canvas.back_glyph(x + self.left + dx as i32, row_y, alpha);
                    }
                }
            }
        }
        for (dy, row) in self.coverage.chunks_exact(self.width).enumerate() {
            let row_y = y.saturating_add(self.top + dy as i32);
            for (dx, &alpha) in row.iter().enumerate() {
                if alpha != 0 {
                    canvas.blend(x + self.left + dx as i32, row_y, colour, f32::from(alpha) / 255.0);
                }
            }
        }
    }
}

// The drawing worker reuses masks across panels and colours. Bound both
// memory at high resolutions and the number of tiny masks after resizes.
#[derive(Default)]
struct Cache {
    masks: HashMap<Key, Mask>,
    order: VecDeque<Key>,
    bytes: usize,
}

impl Cache {
    fn paint(&mut self, key: Key, canvas: &mut Canvas, x: i32, y: i32, colour: Rgb) {
        if let Some(mask) = self.masks.get(&key) {
            mask.paint(canvas, x, y, colour);
            return;
        }
        let mask = Mask::rasterize(key);
        mask.paint(canvas, x, y, colour);
        while self.order.len() >= 4096 || self.bytes + mask.coverage.len() > 4 * 1024 * 1024 {
            let Some(old) = self.order.pop_front() else { return };
            self.bytes -= self.masks.remove(&old).unwrap().coverage.len();
        }
        self.bytes += mask.coverage.len();
        self.order.push_back(key);
        self.masks.insert(key, mask);
    }
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::default();
}

// Archivo Latin has ↑ and ↓ only. Match their shaft and flared tip.
fn arrow(canvas: &mut Canvas, at: Point, size: f32, left: bool, colour: Rgb) {
    let shape = [(0.04, -0.04), (0.77, -0.04), (0.71, -0.18), (0.76, -0.18),
                 (0.96, 0.0), (0.76, 0.18), (0.71, 0.18), (0.77, 0.04), (0.04, 0.04)];
    let points = shape.map(|(x, y)| {
        let x = if left { 1.0 - x } else { x };
        Point::new(at.x + x * size, at.y + (y - CAP_HEIGHT / EM * 0.5) * size)
    });
    canvas.polygon(&points, colour);
}

/// Draws `text` with its baseline's left end at `at`; its width.
pub(crate) fn draw(canvas: &mut Canvas, at: Point, text: &str, style: TextStyle, colour: Rgb) -> f32 {
    let text = larp_core::i18n::ui(text);
    let scale = canvas.scale();
    let pixels = style.size * scale;
    // Reject invalid sizes before allocating raster buffers.
    if !(pixels > 0.0 && pixels <= 1024.0 && at.x.is_finite() && at.y.is_finite()) {
        return measure(text, style);
    }
    let y = (at.y * scale).round() as i32;
    CACHE.with_borrow_mut(|cache| {
        let mut paint = |mark, offset: f32, dy: f32| {
            let y = y + (dy * scale).round() as i32;
            let x = at.x + offset;
            match mark {
                Mark::Glyph { font, glyph } => {
                    let quarters = (x * scale * 4.0).round() as i32;
                    let key = Key {
                        face: style.face,
                        font,
                        size_bits: pixels.to_bits(),
                        glyph,
                        quarter: quarters.rem_euclid(4) as u8,
                    };
                    cache.paint(key, canvas, quarters.div_euclid(4), y, colour);
                }
                Mark::Arrow { left } => arrow(canvas, Point::new(x, at.y), style.size, left, colour),
            }
        };
        if rtl::arabic(text) {
            return rtl::layout(text, style, paint);
        }
        let mut pen = Pen::new(style);
        for c in text.chars() {
            let (mark, offset) = pen.push(c);
            paint(mark, offset, 0.0);
        }
        pen.width()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Size;
    use Face::*;

    const FACES: [Face; 6] = [Regular, SemiBold, Bold, Heading, ItalicBold, ItalicBlack];
    const BODY: TextStyle = TextStyle::new(Regular, 14.5);
    const WHITE: Rgb = Rgb([255; 3]);

    #[test]
    fn numbers_stay_put_and_letters_kern() {
        for face in FACES {
            let style = TextStyle::new(face, 15.5);
            for digit in 0..=9 {
                assert_eq!(measure(&format!("1{digit}.7 ms"), style), measure("10.7 ms", style));
            }
            assert!(measure("To", style) < measure("T", style) + measure("o", style));
            for c in "×°…’“”–↑↓".chars() {
                assert_ne!(face.font().glyph_id(c).0, 0);
            }
        }
    }

    #[test]
    fn draw_keeps_design_advances_at_every_scale() {
        let sample = "AV 61 FPS ↑↓←→ 1280×720 65° café…";
        for scale in [0.82, 1.0, 1.375, 3.0] {
            let mut canvas = Canvas::new(Size::new(320.0, 64.0), scale, Rgb::default());
            for face in FACES {
                for size in [0.25, 13.5, 50.0, 128.0] {
                    let style = TextStyle::new(face, size);
                    let at = Point::new(-0.25, baseline(24.0, style));
                    assert_eq!(canvas.text(at, sample, style, WHITE), measure(sample, style));
                }
            }
        }
    }

    #[test]
    fn capitals_and_digits_centre_on_the_requested_row() {
        for face in FACES {
            let style = TextStyle::new(face, 32.0);
            let mut canvas = Canvas::new(Size::new(80.0, 48.0), 1.0, Rgb::default());
            canvas.text(Point::new(5.0, baseline(24.0, style)), "H0", style, WHITE);
            let picture = canvas.finish(0.0);
            let mut ink = picture.pixels.chunks_exact(80).enumerate()
                .filter(|(_, row)| row.iter().any(|p| p[0] > 127));
            let top = ink.next().unwrap().0;
            let bottom = ink.next_back().unwrap().0 + 1;
            assert!((top + bottom).abs_diff(48) <= 2);
        }
    }

    #[test]
    fn wrap_and_fit_respect_both_limits() {
        let japanese = "Series Sは品質、Series Xは性能が既定です。";
        let lines = wrap(japanese, BODY, measure("Series Sは品質", BODY) + 1.0, 10);
        assert!(lines[0].starts_with("Series S"));
        assert!(!lines.iter().any(|line| line.ends_with("Series")));
        let width = measure("GPU in use", BODY);
        assert_eq!(wrap("GPU in use now", BODY, width, 2), ["GPU in use", "now"]);
        let lines = wrap("GPU in use with frame generation enabled", BODY, width, 2);
        assert_eq!(lines.len(), 2);
        assert!(lines[1].ends_with('…'));
        assert!(lines.iter().all(|line| measure(line, BODY) <= width));
        let word = "résolution×résolution";
        let lines = wrap(word, BODY, width, 10);
        assert_eq!(lines.concat(), word);
        assert!(lines.iter().all(|line| measure(line, BODY) <= width));
        assert_eq!(fit("café now", BODY, measure("café…", BODY)), "café…");
        assert_eq!(fit(word, BODY, measure("…", BODY)), "…");
        assert_eq!(fit("GPU", BODY, 0.5), "");
        assert!(wrap("GPU", BODY, width, 0).is_empty());
    }

    #[test]
    fn empty_text_and_visible_fallbacks() {
        assert_eq!(measure("", BODY), 0.0);
        assert!(fit("", BODY, 20.0).is_empty());
        assert!(wrap("", BODY, 20.0, 1).is_empty());
        let render = |text| {
            let mut canvas = Canvas::new(Size::new(30.0, 30.0), 1.0, Rgb::default());
            canvas.text(Point::new(5.0, 20.0), text, BODY, WHITE);
            canvas.finish(0.0).pixels
        };
        assert_eq!(render("🐈"), render("?"));
        assert_ne!(render("🐈"), render(""));
        assert_ne!(render("←"), render("→"));
        assert_ne!(render("→"), render("?"));
    }
}
