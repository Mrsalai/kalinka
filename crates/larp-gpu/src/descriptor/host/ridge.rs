//! Packed t252 words retain the original table's size and indices.
//! The descriptor's byte shift is in bits 28 and 29. Tagged heap addresses
//! and invalid slots are outside the shift array and remain unchanged.
use std::sync::atomic::{AtomicU8, Ordering};

#[inline]
fn packed(word: u32, shifts: &[AtomicU8]) -> u32 {
    let Some(value) = shifts.get(word as usize) else { return word };
    match value.load(Ordering::Relaxed) {
        d @ (4 | 8 | 12) => word | (u32::from(d) << 26),
        _ => word,
    }
}

/// Append a private copy only if at least one word has a bias. Each
/// shift is sampled once, including at the first differing entry. Never
/// cache this decision across binds: descriptor shifts can be rewritten.
#[inline]
pub(super) fn copy_on_shift(words: &[u32], shifts: &[AtomicU8], out: &mut Vec<u32>) -> bool {
    for (i, &word) in words.iter().enumerate() {
        let v = packed(word, shifts);
        if v != word {
            out.reserve(words.len());
            out.extend_from_slice(&words[..i]);
            out.push(v);
            out.extend(words[i + 1..].iter().map(|&w| packed(w, shifts)));
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unchanged_then_shifted_then_rebound() {
        let shifts = [AtomicU8::new(0), AtomicU8::new(0), AtomicU8::new(0)];
        let words = [0, 0x80000001, 1, 2, 1, 0x40000000, u32::MAX];
        let mut out = vec![44];
        assert!(!copy_on_shift(&words, &shifts, &mut out));
        assert_eq!(out, [44]);
        shifts[1].store(4, Ordering::Relaxed);
        shifts[2].store(12, Ordering::Relaxed);
        assert!(copy_on_shift(&words, &shifts, &mut out));
        assert_eq!(out, [44, 0, 0x80000001, 0x10000001, 0x30000002, 0x10000001, 0x40000000, u32::MAX]);
        shifts[1].store(0, Ordering::Relaxed);
        shifts[2].store(0, Ordering::Relaxed);
        out.clear();
        assert!(!copy_on_shift(&words, &shifts, &mut out));
        assert!(out.is_empty());
    }
    #[test]
    fn all_shift_bytes_match_reference() {
        let shifts: Vec<_> = (0..=255).map(AtomicU8::new).collect();
        let words: Vec<u32> = (0..260).chain([0x8fffffff, 0x40000007, 0xfffffff0]).collect();
        let expected: Vec<_> = words.iter().map(|&w| match w {
            4 | 8 | 12 => w | (w << 26),
            _ => w,
        }).collect();
        let mut out = Vec::new();
        assert!(copy_on_shift(&words, &shifts, &mut out));
        assert_eq!(out, expected);
        out.clear();
        assert!(!copy_on_shift(&[], &shifts, &mut out));
    }
}


#[test]
fn ridge_decode_matches_raw_view_and_heap_addresses() {
    // All supported biases over the full host slot range, including the
    // slot used as a null descriptor. Heap offsets ignore the high nibble.
    for slot in 0..(1u32 << 21) {
        for bias in [0u32, 4, 8, 12] {
            let w = slot | (bias << 26);
            assert_eq!((w & 0xcfff_ffff, (w >> 26) & 12), (slot, bias));
        }
    }
    for units in [0, 1, 0x07ff_ffff, 0x0fff_ffff] {
        let word = 0x8000_0000u32 | units;
        assert_eq!(word & 0xcfff_ffff, word);
        assert_eq!(word << 4, units * 16);
    }
}
