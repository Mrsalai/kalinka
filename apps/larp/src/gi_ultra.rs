//! Ultra GI reflection ranges, adapted from aqu1nex (VODKA #533),
//! Nerr/larp-nerr f73e22b and sov87's larp-rt-ultra.
//! Each frame reset computes reciprocals of the three range lengths.
//! The unused Ultra preset ships with three zero denominators.

pub(super) const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
pub(super) const TABLE: u32 = 0x06b4_d760;
const ROW: usize = 0x100;
pub(super) const SIZE: usize = ROW * 4;
const RANGES: [usize; 3] = [0x80, 0x90, 0xa0];
const SHIPPED: [[f32; 4]; 4] = [
    [0.5, 1.0, 0.5, 0.5],
    [0.75, 1.0, 0.75, 0.75],
    [0.0, 0.25, 0.0, 0.0],
    [1.0; 4],
];

// Startup repairs Ultra *before* the first renderer reset. Full must
// recognize that exact prepared layout, including all three other tiers.
fn ranges_match(table: &[u8], ultra: [f32; 4]) -> bool {
    let mut expected_rows = SHIPPED;
    expected_rows[3] = ultra;
    if table.len() != SIZE {
        return false;
    }
    for (row, expected) in expected_rows.iter().enumerate() {
        for range in RANGES {
            for (word, value) in expected.iter().enumerate() {
                let at = row * ROW + range + word * 4;
                if table[at..at + 4] != value.to_le_bytes() {
                    return false;
                }
            }
        }
    }
    true
}

/// Validate all twelve entries before changing the prepared copy. Use the
/// console's Medium ranges without touching Ultra's resolution or ray count.
pub(super) fn repair(table: &mut [u8]) -> bool {
    if !ranges_match(table, SHIPPED[3]) {
        return false;
    }
    for range in RANGES {
        let start = ROW + range;
        table.copy_within(start..start + 16, 3 * ROW + range);
    }
    true
}

/// A shift for each of the three reflection grids. The caller owns the
/// table during the first reset, before the renderer sizes its targets.
pub(super) fn enable_full(table: &mut [u8]) -> bool {
    if !ranges_match(table, SHIPPED[1]) {
        return false;
    }
    let word = |at| u32::from_le_bytes(table[at..at + 4].try_into().unwrap());
    // Check the High trace and atlas fields, Ultra probe/roughness fields,
    // and all twelve original shifts before writing any part of the table.
    let high = 2 * ROW;
    let ultra = 3 * ROW;
    if word(high + 0x40) != 24
        || word(high + 0xf0) != 16
        || word(high + 0x70) != 0.5f32.to_bits()
        || word(high + 0x74) != 0.75f32.to_bits()
        || word(ultra) != 8
        || word(ultra + 4) != 1
        || word(ultra + 0xc) != 4.0f32.to_bits()
        || (0x60..0x80)
            .step_by(4)
            .any(|off| word(ultra + off) != 1.0f32.to_bits())
    {
        return false;
    }
    for tier in 0..4 {
        let shift = u32::from(tier < 3);
        if [0x20, 0x24, 0x28]
            .iter()
            .any(|off| word(tier * ROW + off) != shift)
        {
            return false;
        }
    }
    for row in [ROW, high] {
        table[row + 0x20..row + 0x2c].fill(0);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> [u8; SIZE] {
        let mut table = [0xa5; SIZE];
        for (row, values) in SHIPPED.iter().enumerate() {
            for range in RANGES {
                for (word, value) in values.iter().enumerate() {
                    let at = row * ROW + range + word * 4;
                    table[at..at + 4].copy_from_slice(&value.to_le_bytes());
                }
            }
        }
        table
    }

    #[test]
    fn only_the_three_empty_ultra_ranges_change() {
        let mut table = fixture();
        let old = table;
        assert!(repair(&mut table));
        for offset in 0..SIZE {
            let expected = if (0x380..0x3b0).contains(&offset) {
                old[offset - 2 * ROW]
            } else {
                old[offset]
            };
            assert_eq!(table[offset], expected);
        }
        for range in RANGES {
            let at = 3 * ROW + range;
            let read = |i: usize| f32::from_le_bytes(table[i..i + 4].try_into().unwrap());
            assert_eq!((read(at + 4) - read(at)).recip(), 4.0);
        }
        let repaired = table;
        assert!(!repair(&mut table));
        assert_eq!(table, repaired);
    }

    #[test]
    fn unexpected_or_truncated_tables_remain_intact() {
        let mut table = fixture();
        assert!(!repair(&mut table[..SIZE - 1]));
        assert_eq!(table, fixture());
        for row in 0..4 {
            for range in RANGES {
                let mut table = fixture();
                table[row * ROW + range + 15] ^= 0x80;
                let before = table;
                assert!(!repair(&mut table));
                assert_eq!(table, before);
            }
        }
    }

    fn stock() -> [u8; SIZE] {
        let mut table = fixture();
        for i in 0..4 {
            for at in [0x20, 0x24, 0x28] {
                let at = i * ROW + at;
                table[at..at + 4].copy_from_slice(&u32::from(i < 3).to_le_bytes());
            }
        }
        for (at, word) in [
            (0x240, 24u32),
            (0x2f0, 16),
            (0x270, 0.5f32.to_bits()),
            (0x274, 0.75f32.to_bits()),
            (0x300, 8),
            (0x304, 1),
            (0x30c, 4.0f32.to_bits()),
        ] {
            table[at..at + 4].copy_from_slice(&word.to_le_bytes());
        }
        table[0x360..0x380].copy_from_slice(&1.0f32.to_le_bytes().repeat(8));
        table
    }

    #[test]
    fn full_accepts_the_repaired_table_and_changes_only_medium_and_high_shifts() {
        let mut table = stock();
        assert!(repair(&mut table));
        let mut expected = table;
        expected[0x120..0x12c].fill(0);
        expected[0x220..0x22c].fill(0);
        assert!(enable_full(&mut table));
        assert_eq!(table, expected);
        assert!(!enable_full(&mut table));
        assert_eq!(table, expected);
    }

    #[test]
    fn full_rejects_unprepared_or_unrecognized_layouts_without_partial_writes() {
        let mut table = stock();
        assert!(!enable_full(&mut table));
        assert_eq!(table, stock());
        assert!(repair(&mut table));
        let prepared = table;
        assert!(!enable_full(&mut table[..SIZE - 1]));
        assert_eq!(table, prepared);
        for at in (0..4)
            .flat_map(|i| (0x20..0x2c).chain(0x80..0xb0).map(move |j| i * ROW + j))
            .chain([
                0x240, 0x2f0, 0x270, 0x274, 0x300, 0x304, 0x30c, 0x360, 0x37f,
            ])
        {
            let mut bad = prepared;
            bad[at] ^= 1;
            let before = bad;
            assert!(!enable_full(&mut bad), "accepted change at {at:#x}");
            assert_eq!(bad, before);
        }
    }
}
