//! The title's lighting-tile coordinate words, widened for renders past its
//! 3840 columns. Adapted from fablinoo/kelvaroq (GPL-3.0-or-later), which runs
//! the same title.
//!
//! The title's lighting-tile programs carry a tile's column and row in one
//! word: `x | (y << 8) | (flags << 16)`, the column in the low 8 bits, whole
//! to 255. A render of the title's own 3840 columns stays inside that; a
//! 5120x2160 render needs its 16-pixel tiles to run to column 319, and every
//! tile past column 255 (pixel 4096, four fifths across the frame) comes back
//! without the sun, the dark band with its view-anchored edge.
//!
//! [`emit::by_hash`]'s WIDE_TILES table rewrites the packing and unpacking
//! sites of the title's lighting-tile programs to a widened word:
//! `x | (y << 9) | ((flags << 16) & 0xFFFE_0000)`, the column in 9 bits, whole
//! to 511, the row above it, the flags' low bit given up (read back as 1; the
//! title's flags carry it at every site the table names). Below column 256 the
//! widened word decodes as the title's own, so the patches are whole at every
//! resolution, not only the wide ones ([`fields`] of [`word`] equals
//! [`old_fields`] of [`old_word`], tested below).
//!
//! The patches hold at every width and there is no switch: below column 256
//! the widened word decodes as the title's own ([`fields`] of [`word`] equals
//! [`old_fields`] of [`old_word`], tested below), so a render the title
//! shipped at is unchanged and the revert path is the stock build. The table
//! is per-program: a kept translation is keyed on the rules that apply to it
//! ([`emit::rules_for`]), so nothing changes the key of a program the patches
//! do not name.

/// The title's word: the column in the low 8 bits, the row in the next 8, the
/// flags above.
pub fn old_word(x: u32, y: u32, flags: u32) -> u32 {
    (y << 8) | x | (flags << 16)
}

/// The title's reading of its word.
pub fn old_fields(word: u32) -> (u32, u32, u32) {
    (word & 0xFF, (word >> 8) & 0xFF, word >> 16)
}

/// The widened word the patches write: the column in 9 bits, the row above it,
/// the flags' low bit given up.
pub fn word(x: u32, y: u32, flags: u32) -> u32 {
    x | (y << 9) | ((flags << 16) & 0xFFFE_0000)
}

/// The reading of the widened word: the flags come back with their low bit
/// set, as the title's carry it at every site the patches name.
pub fn fields(word: u32) -> (u32, u32, u32) {
    (word & 0x1FF, (word >> 9) & 0xFF, (word >> 16) | 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_widened_word_decodes_as_the_titles_below_256_and_whole_up_to_511() {
        // The flag set kelvaroq's wide-tiles checker proves the patches over:
        // every value the title's flags carry at the sites the table names,
        // every one carrying bit 0, the bit the readers put back.
        let flags = [
            0x0001, 0x0003, 0x0005, 0x0009, 0x0011, 0x0021, 0x0041, 0x0081, 0x0101, 0x0201,
            0x0401, 0x0801, 0x1001, 0x2001, 0x4001, 0x8001, 0xFFFF, 0x2005, 0x7FFF, 0xAAAB,
            0x5555, 0x0A41, 0x8E2D, 0x4C07,
        ];
        for y in 0..256 {
            for x in 0..512 {
                for &f in &flags {
                    assert_eq!(fields(word(x, y, f)), (x, y, f), "({x}, {y}, {f:#x})");
                    if x < 256 {
                        assert_eq!(fields(word(x, y, f)), old_fields(old_word(x, y, f)));
                    }
                }
            }
        }
        // The title's own overflow, for the record: column 263 reads back as
        // column 7 on row 5, so the band's edge is a wrapped column.
        assert_eq!(old_fields(old_word(256 + 7, 4, 1)), (7, 5, 1));
    }
}