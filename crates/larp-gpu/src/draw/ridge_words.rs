//! CPU mirror of the compact t252 DXIL rewrite. Independent of D3D12 for testing.
pub(super) fn gather(
    out: &mut [u32],
    words: &[(u8, u32, u8)],
    packed: bool,
    mut read: impl FnMut(u8, usize) -> Option<u32>,
    pack: impl FnOnce(&mut [u32]),
) -> Option<usize> {
    // Pack exactly the selected words, before expanding to pairs/triples. Backward
    // expansion keeps all unread values intact, including arbitrary padding.
    let src = out.get_mut(..words.len())?;
    let mut end = words.len();
    let mut expand = false;
    for (value, &(slot, k, mode)) in src.iter_mut().zip(words) {
        *value = match mode {
            b'-' => {
                expand = true;
                0
            }
            b'r' => read(slot, k as usize)?,
            b'u' if !packed => read(slot, k as usize)?.min(999999),
            b'u' | b'p' if packed => {
                // Preserve the original value until packed view shifts are installed.
                expand = true;
                read(slot, k as usize)?
            }
            b's' | b'n' if !packed => {
                end += if mode == b's' { 2 } else { 1 };
                expand = true;
                read(slot, k as usize)?
            }
            b'b' | b'z' if packed => {
                end += 1;
                expand = true;
                read(slot, k as usize)?
            }
            _ => return None,
        };
    }
    if packed {
        pack(src);
    }
    if !expand {
        return Some(end);
    }
    if end > out.len() {
        return None;
    }
    let mut to = end;
    for (i, &(_, _, mode)) in words.iter().enumerate().rev() {
        let w = out[i];
        match mode {
            b'-' => {
                to -= 1;
                out[to] = 0;
            }
            b'r' => {
                to -= 1;
                out[to] = w;
            }
            b'u' | b'p' => {
                // Plain unsigned descriptor clamps do not interpret bit 31 as a tag.
                to -= 1;
                let value = if mode == b'p' { w & 0xcfff_ffff } else { w };
                out[to] = value.min(999999);
            }
            b's' | b'n' => {
                // Non-packed MS. The t253 table may change after recording.
                // Keep its exact byte address, the original raw tag/offset
                // and the live shader load; never snapshot its contents.
                let tagged = w >> 31 != 0;
                if mode == b's' {
                    to -= 3;
                    out[to + 1] = w;
                    out[to + 2] = w.min(2_097_151) << 2;
                } else {
                    to -= 2;
                    out[to + 1] = if tagged { w << 4 } else { 0 };
                }
                out[to] = if tagged { 606783 } else { w.min(999999) };
            }
            _ => {
                to -= 2;
                let clean = w & 0xcfff_ffff;
                let tagged = clean >> 31 != 0;
                out[to] = if tagged { 606783 } else { clean.min(999999) };
                out[to + 1] = if tagged {
                    clean << 4
                } else if mode == b'b' {
                    (w >> 26) & 12
                } else {
                    0
                };
            }
        }
    }
    Some(end)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compute_clamp_matches_dxil_across_full_payload() {
        let mut out = [0; 128];
        let modes =
            std::array::from_fn::<_, 128, _>(|i| (4, i as u32, [b'p', b'u', b'r', b'-'][i % 4]));
        let mut seed = 43u32;
        for _ in 0..1024 {
            let mut input = [0; 128];
            for (i, word) in input.iter_mut().enumerate() {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                *word = match i / 4 % 4 {
                    0 => seed,
                    1 => seed % 1_000_001,
                    2 => 999_998 + seed % 4,
                    _ => seed % 1_000_001 | ((seed & 3) << 28),
                };
            }
            assert_eq!(
                gather(&mut out, &modes, true, |_, i| Some(input[i]), |_| {}),
                Some(128)
            );
            for (i, (&x, &y)) in input.iter().zip(&out).enumerate() {
                let expected = match i % 4 {
                    0 => (x & !(3 << 28)).min(999999),
                    1 => x.min(999999),
                    2 => x,
                    _ => 0,
                };
                assert_eq!(y, expected);
            }
        }
    }
    #[test]
    fn compute_clamp_preserves_pack_order_and_tag_semantics() {
        let mut out = [0; 8];
        let plain = [(4, 0, b'u'), (4, 1, b'u')];
        let packed = [(4, 0, b'u'), (5, 1, b'p'), (5, 2, b'z'), (5, 3, b'p')];
        let values = [0x8000_0000, 0x3000_0001, 0xffff_ffff, 999999];
        assert_eq!(
            gather(
                &mut out,
                &plain,
                false,
                |_, i| Some(values[i]),
                |_| panic!()
            ),
            Some(2)
        );
        assert_eq!(&out[..2], &[999999, 999999]);
        assert_eq!(
            gather(
                &mut out,
                &packed,
                false,
                |_, i| Some(values[i]),
                |_| panic!()
            ),
            None
        );
        assert_eq!(
            gather(
                &mut out,
                &packed,
                true,
                |_, i| Some(values[i]),
                |words| {
                    assert_eq!(words, values);
                    words[3] = 0x1000_0002;
                }
            ),
            Some(5)
        );
        assert_eq!(&out[..5], &[999999, 1, 606783, 0xffff_fff0, 2]);
    }
    #[test]
    fn mixed_modes_and_offsets() {
        let mut out = [u32::MAX; 64];
        let input = [12, 0x8012_3456, 1000001, 41];
        let words = [
            (8, 0, b'b'),
            (8, 1, b'z'),
            (9, 2, b'z'),
            (0, 0, b'-'),
            (9, 3, b'r'),
        ];
        let len = gather(
            &mut out[32..],
            &words,
            true,
            |s, k| {
                assert_eq!(s, if k < 2 { 8 } else { 9 });
                input.get(k).copied()
            },
            |w| {
                w[0] |= 12 << 26;
                w[2] |= 8 << 26;
                w[3] = 9;
                w[4] |= 4 << 26;
            },
        )
        .unwrap();
        assert_eq!(len, 8);
        assert_eq!(
            &out[32..40],
            &[12, 12, 606783, 0x0123_4560, 999999, 0, 0, 41 | (4 << 26)]
        );
        assert!(out[..32].iter().chain(&out[40..]).all(|&x| x == u32::MAX));
    }
    #[test]
    fn malformed_or_missing_is_not_a_null_resource() {
        let mut out = [0; 1];
        for (mode, packed, value) in [
            (b'r', false, None),
            (b'?', true, Some(0)),
            (b'z', true, Some(0)),
            (b'b', false, Some(0)),
        ] {
            assert_eq!(
                gather(&mut out, &[(0, 1, mode)], packed, |_, _| value, |_| {}),
                None
            );
        }
    }
    #[test]
    fn sampled_packed_dxil_equivalence() {
        let mut out = [0; 64];
        let mut x = 117u32;
        for _ in 0..65536 {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            let mode = if x & 1 != 0 { b'b' } else { b'z' };
            assert_eq!(
                gather(&mut out, &[(0, 1, mode); 32], true, |_, _| Some(x), |_| {}),
                Some(64)
            );
            let slot = if (x as i32) < 0 {
                606783
            } else {
                (x & !(3 << 28)).min(999999)
            };
            let offset = if (x as i32) < 0 {
                x.wrapping_mul(16)
            } else if mode == b'b' {
                ((x >> 28) & 3) * 4
            } else {
                0
            };
            assert!(out.chunks_exact(2).all(|pair| pair == [slot, offset]));
        }
    }
    #[test]
    fn geometry_reads_the_live_t253_index() {
        let mut out = [0; 6];
        let mut seed = 59u32;
        let edge = [
            0,
            1,
            606783,
            999999,
            1000000,
            2097151,
            2097152,
            0x1000_0000,
            0x7fff_ffff,
            0x8000_0000,
            0xffff_ffff,
        ];
        let modes = [(8, 0, b's'), (9, 1, b'n'), (10, 2, b'r')];
        for w in edge.into_iter().chain((0..65536).map(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed
        })) {
            assert_eq!(
                gather(&mut out, &modes, false, |_, _| Some(w), |_| panic!()),
                Some(6)
            );
            let slot = if (w as i32) < 0 {
                606783
            } else {
                w.min(999999)
            };
            let offset = if (w as i32) < 0 {
                w.wrapping_mul(16)
            } else {
                0
            };
            assert_eq!(out, [slot, w, 4 * w.min(2097151), slot, offset, w]);
        }
        assert_eq!(gather(&mut out, &modes, true, |_, _| Some(0), |_| {}), None);
        assert_eq!(
            gather(&mut out[..5], &modes, false, |_, _| Some(0), |_| {}),
            None
        );
    }
}
