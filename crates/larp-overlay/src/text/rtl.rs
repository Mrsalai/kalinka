//! Shape Arabic in logical order, then place bidi runs in visual order.
//! Measurements and the glyph-mask painter consume the same positions.
use super::*;
use rustybuzz::{Direction, UnicodeBuffer};
use unicode_bidi::{BidiInfo, Level};

pub(super) fn arabic(s: &str) -> bool {
    !s.is_ascii()
        && s.chars()
            .any(|c| matches!(c, '\u{0600}'..='\u{06ff}' | '\u{0750}'..='\u{077f}'))
}

fn font() -> Option<&'static (u8, rustybuzz::Face<'static>)> {
    static FONT: LazyLock<Option<(u8, rustybuzz::Face<'static>)>> = LazyLock::new(|| {
        fallback_fonts().iter().enumerate().find_map(|(i, f)| {
            if f.glyph_id('ع').0 == 0 {
                return None;
            }
            let face = rustybuzz::Face::from_slice(f.font_data(), 0)?;
            face.glyph_index('ع')?;
            Some(((i + 1) as u8, face))
        })
    });
    FONT.as_ref()
}

pub(super) fn layout(text: &str, style: TextStyle, mut emit: impl FnMut(Mark, f32, f32)) -> f32 {
    // Anchor numeric runs to the left-to-right units that follow them.
    // The directional marks are layout hints, never painted glyphs.
    let mut marked = String::with_capacity(text.len());
    let mut number = false;
    for c in text.chars() {
        if c.is_ascii_digit() && !number {
            marked.push('\u{200e}');
        }
        number = c.is_ascii_digit() || (number && matches!(c, '.' | ','));
        marked.push(c);
    }
    let text = marked.as_str();
    let bidi = BidiInfo::new(text, Some(Level::rtl()));
    let mut x = 0.0;
    for para in &bidi.paragraphs {
        let (levels, runs) = bidi.visual_runs(para, para.range.clone());
        for run in runs {
            let rtl = levels[run.start].is_rtl();
            let part = &text[run];
            if let (true, Some((slot, face))) = (rtl, font()) {
                let mut buf = UnicodeBuffer::new();
                buf.push_str(part);
                buf.set_direction(Direction::RightToLeft);
                buf.set_script(rustybuzz::script::ARABIC);
                let result = rustybuzz::shape(face, &[], buf);
                let scale = style.size / face.units_per_em() as f32;
                for (id, pos) in result.glyph_infos().iter().zip(result.glyph_positions()) {
                    let mark = Mark::Glyph {
                        font: *slot,
                        glyph: GlyphId(id.glyph_id as u16),
                    };
                    emit(
                        mark,
                        x + pos.x_offset as f32 * scale,
                        -pos.y_offset as f32 * scale,
                    );
                    x += pos.x_advance as f32 * scale;
                }
            } else {
                let mut pen = Pen::new(style);
                let mut push = |c| {
                    if c == '\u{200e}' {
                        return;
                    }
                    let (mark, dx) = pen.push(c);
                    emit(mark, x + dx, 0.0);
                };
                if rtl {
                    part.chars().rev().for_each(&mut push);
                } else {
                    part.chars().for_each(&mut push);
                }
                x += pen.width();
            }
        }
    }
    x
}

// Break logical text before bidi reordering. Prefer word boundaries and
// re-shape each candidate because joining changes the final glyph's width.
pub(super) fn prefix(s: &str, style: TextStyle, width: f32, dots: bool) -> usize {
    let ends: Vec<_> = s.char_indices().map(|(i, _)| i).chain([s.len()]).collect();
    let mut lo = 0;
    let mut hi = ends.len();
    while lo + 1 < hi {
        let mid = (lo + hi) / 2;
        let part = s[..ends[mid]].trim_end();
        let size = if dots {
            measure(&format!("{part}…"), style)
        } else {
            measure(part, style)
        };
        if size <= width {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    ends[lo]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mixed_text_preserves_digits_and_shapes_arabic() {
        let style = TextStyle::new(Face::Regular, 16.0);
        let mut ids = Vec::new();
        let text = "عرض DLSS 2.5x على الشاشة";
        let w = layout(text, style, |mark, _, _| {
            if let Mark::Glyph { font: 0, glyph } = mark {
                ids.push(glyph);
            }
        });
        let word: Vec<_> = "DLSS 2.5x"
            .chars()
            .map(|c| style.face.font().glyph_id(c))
            .collect();
        assert!(ids.windows(word.len()).any(|x| x == word));
        assert_eq!(w, measure(text, style));
        for unit in ["1.6 GB", "0.1%", "DLSS 2.5x"] {
            let mut actual = Vec::new();
            layout(
                &format!("المتبقي {unit} فقط"),
                style,
                |mark, _, _| {
                    if let Mark::Glyph { font: 0, glyph } = mark {
                        actual.push(glyph);
                    }
                },
            );
            let expected: Vec<_> = unit
                .chars()
                .map(|c| style.face.font().glyph_id(c))
                .collect();
            assert!(
                actual.windows(expected.len()).any(|run| run == expected),
                "{unit}"
            );
        }
        if let Some((slot, _)) = font() {
            let mut glyphs = Vec::new();
            layout("بب", style, |mark, _, _| {
                if let Mark::Glyph { font, glyph } = mark {
                    assert_eq!(font, *slot);
                    glyphs.push(glyph.0);
                }
            });
            assert_eq!(glyphs.len(), 2);
            assert_ne!(glyphs[0], glyphs[1]);
        }
        let lines = wrap(text, style, w * 0.55, 4);
        assert!(lines.len() > 1 && lines.iter().all(|l| measure(l, style) <= w * 0.55));
    }
}
