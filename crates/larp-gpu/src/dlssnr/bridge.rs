//! HDR bridge for DLSS 5 NR (`LARP_DLSS_NR_HDR=1`, off by default).
//!
//! With HDR10 on, the title renders its picture itself in PQ / BT.2020
//! (`R10G10B10A2_UNORM`), and NR would read those codes as SDR. The bridge
//! (shader passes `PASS 2` / `PASS 3` in `shaders.rs`):
//! - prep: PQ -> nits (BT.2020) -> BT.709 relative to the bridge's paper white
//!   -> negatives clamped -> [`tone`] (identity to the knee, invertible
//!   shoulder reaching 1 at the display's peak) -> gamma 2.2: the SDR picture
//!   NR already accepts;
//! - resolve: `delta = k * (inv(NR) - inv(in_q))` in linear BT.709, where
//!   `in_q` is the prep value recomputed and rounded as the NR surface stores
//!   it and `inv` is [`tone_inv_soft`] (exact to [`SOFT_CAP`], its tangent
//!   above, so NR brightening a pixel to SDR white does not bring it back at
//!   the display's peak; the tangent keeps any change within `3 - 2 x knee`
//!   times that white), optionally faded to 0 over a range of that white
//!   (`hdr_bridge_fade`), converted to BT.2020 and added to the *unclamped*
//!   original, so colours outside BT.709 are kept.
//!
//! The bridge's paper white and knee ([`DEFAULT_PAPER_WHITE`], [`DEFAULT_KNEE`])
//! put the HDR picture's highlights about where the game's own SDR picture
//! has them, so NR gets sunlit areas with their contrast rather than squeezed
//! next to SDR white (where it can add little and its change came back faded).
//! The shoulder scales all three channels by the brightest one's factor
//! ([`DEFAULT_MAX_RGB`]), so NR gets bright colours with the HDR picture's
//! channel ratios. Per channel, sunlit skin reached NR paler than in HDR, NR
//! added colour back as it does in SDR, and that came back on top of the
//! HDR picture's own colour: the skin turned red.
//!
//! This file is the Rust copy of the HLSL for the tests. Keep both in step:
//! the constants below appear verbatim in `shaders.rs` `SOURCE`
//! (test `hlsl_has_the_same_constants`); the paper white, knee, fade and white
//! point reach the shader as root constants from [`Params`].

// Written as in ST 2084 and the HLSL copy in `shaders.rs`
// (`hlsl_has_the_same_constants`), rather than rounded to f32.
#[allow(clippy::excessive_precision)]
pub(crate) const PQ_M1: f32 = 0.1593017578125;
pub(crate) const PQ_M2: f32 = 78.84375;
pub(crate) const PQ_C1: f32 = 0.8359375;
#[allow(clippy::excessive_precision)]
pub(crate) const PQ_C2: f32 = 18.8515625;
pub(crate) const PQ_C3: f32 = 18.6875;
/// SDR encoding handed to NR (the same 2.2 `planes.rs` assumes for the interface).
pub(crate) const SDR_GAMMA: f32 = 2.2;
/// `hdr_bridge_white`: the HDR level NR's SDR copy is built around, in nits (not the
/// interface's `LARP_HDR_PAPER_WHITE` unless set to `paper`). With [`DEFAULT_KNEE`], a fit of
/// GTA VI's SDR picture against its HDR10 picture of the same daylight scene (percentiles of
/// the brightest channel matched): 64 nits comes out at SDR code 0.62 (the game: 0.60), 260 at
/// 0.88 (0.875) and 500 at 0.94 (0.945) on a 1,000-nit display (0.87 and 0.93 at 1,650 nits),
/// where the first version (paper white 150, knee 0.75) gave 0.68, 0.98 and 0.99.
pub(crate) const DEFAULT_PAPER_WHITE: f32 = 180.0;
/// `hdr_bridge_knee`: linear (x the bridge's paper white) below this, the tone map is the identity.
pub(crate) const DEFAULT_KNEE: f32 = 0.3;
/// `hdr_bridge_curve = maxrgb` by default. Measured in game (daylight dock, 1,650-nit display):
/// per channel, sunlit skin of (254, 110, 57) nits reached NR with its red-to-green ratio at
/// 0.62x the HDR picture's, NR made it redder as it does with the game's SDR picture, and the
/// skin came back at about twice its red-to-green ratio. With the max-RGB shoulder it kept its
/// ratio (within the frame-to-frame noise) and highlights took as much of NR's detail.
pub(crate) const DEFAULT_MAX_RGB: bool = true;
/// The knee is kept inside this range (the shoulder needs room above it, and below it the
/// tangent's bound `3 - 2 x knee` grows).
pub(crate) const KNEE_RANGE: (f32, f32) = (0.1, 0.9);
/// The tone map reaches 1 no lower than this (x paper white), for displays reporting a low peak.
pub(crate) const MIN_WHITE_REL: f32 = 2.5;
/// `hdr_bridge_fade = off`: limits no pixel reaches, so the fade is 1 everywhere.
const FADE_OFF: (f32, f32) = (1.0e30, 2.0e30);
/// The resolve's inverse is exact up to this (x paper white) and follows its tangent above.
pub(crate) const SOFT_CAP: f32 = 1.0;

/// BT.709 -> BT.2020 (linear), as `planes.rs`.
#[allow(clippy::excessive_precision)]
pub(crate) const BT709_TO_2020: [[f32; 3]; 3] = [
    [0.6274039, 0.3292830, 0.0433131],
    [0.0690973, 0.9195404, 0.0113623],
    [0.0163914, 0.0880133, 0.8955953],
];
/// BT.2020 -> BT.709 (linear): the inverse of [`BT709_TO_2020`].
#[allow(clippy::excessive_precision)]
pub(crate) const BT2020_TO_709: [[f32; 3]; 3] = [
    [1.6604910, -0.5876411, -0.0728499],
    [-0.1245505, 1.1328999, -0.0083494],
    [-0.0181507, -0.1005789, 1.1187296],
];

/// The bridge's root constants.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Params {
    /// The bridge's paper white in nits: the HDR picture is divided by it before the tone map.
    pub paper_white: f32,
    /// Where the tone map reaches 1: the display's peak over paper white.
    pub white_rel: f32,
    pub knee: f32,
    /// NR's change is applied in full up to `fade_lo` (max channel, x paper white) and not at
    /// all from `fade_hi` up; with the fade off, both are out of reach.
    pub fade_lo: f32,
    pub fade_hi: f32,
    /// `hdr_bridge_curve = maxrgb` ([`DEFAULT_MAX_RGB`]): the shoulder scales the three
    /// channels by the largest one's curve, so the channel ratios (saturation) are the same in
    /// SDR and HDR. [`Params::new`] leaves it off (per channel), as the first version was.
    pub max_rgb: bool,
}

impl Params {
    /// The bridge's paper white (nits), knee and fade (x that white, `None` for off), and the
    /// display's `max_nits` as `crate::hdr` gives it. The first version was
    /// `new(LARP_HDR_PAPER_WHITE, 0.75, Some((1.0, 2.0)), max_nits)`.
    pub(crate) fn new(
        paper_white: f32,
        knee: f32,
        fade: Option<(f32, f32)>,
        max_nits: f32,
    ) -> Self {
        let paper_white = paper_white.max(1.0);
        let (fade_lo, fade_hi) = fade
            .filter(|&(lo, hi)| lo >= 0.0 && hi > lo)
            .unwrap_or(FADE_OFF);
        let mut white_rel = (max_nits / paper_white).max(MIN_WHITE_REL);
        if fade_hi < FADE_OFF.0 {
            // A white point inside the fade would leave the shoulder no room.
            white_rel = white_rel.max(fade_hi * 1.25);
        }
        Self {
            paper_white,
            white_rel,
            knee: knee.clamp(KNEE_RANGE.0, KNEE_RANGE.1),
            fade_lo,
            fade_hi,
            max_rgb: false,
        }
    }

    pub(crate) fn fade_on(&self) -> bool {
        self.fade_hi < FADE_OFF.0
    }

    /// The most NR can move a channel (x paper white): from black to SDR white through
    /// [`tone_inv_soft`], at most `3 - 2 x knee`.
    pub(crate) fn max_change(&self) -> f32 {
        tone_inv_soft(1.0, self)
    }
}

/// Whether the bridge runs: asked, the swap chain is HDR10 and NR is handed the 10-bit PQ picture.
pub(crate) fn wanted(asked: bool, hdr_active: bool, src_is_r10g10b10a2: bool) -> bool {
    asked && hdr_active && src_is_r10g10b10a2
}

pub(crate) fn pq_to_nits(e: f32) -> f32 {
    let p = e.clamp(0.0, 1.0).powf(1.0 / PQ_M2);
    ((p - PQ_C1).max(0.0) / (PQ_C2 - PQ_C3 * p)).powf(1.0 / PQ_M1) * 10000.0
}

pub(crate) fn nits_to_pq(n: f32) -> f32 {
    let y = (n / 10000.0).clamp(0.0, 1.0).powf(PQ_M1);
    ((PQ_C1 + PQ_C2 * y) / (1.0 + PQ_C3 * y)).powf(PQ_M2)
}

pub(crate) fn mul(m: &[[f32; 3]; 3], c: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| m[i][0] * c[0] + m[i][1] * c[1] + m[i][2] * c[2])
}

/// Identity to the knee, then a Reinhard-extended shoulder reaching 1 at `white_rel` (C1 at the knee).
pub(crate) fn tone(x: f32, p: &Params) -> f32 {
    if x <= p.knee {
        return x;
    }
    let uw = (p.white_rel - p.knee) / (1.0 - p.knee);
    let u = ((x - p.knee) / (1.0 - p.knee)).min(uw);
    p.knee + (1.0 - p.knee) * u * (1.0 + u / (uw * uw)) / (1.0 + u)
}

/// Exact inverse of [`tone`] on `[0, 1]` (the root of its quadratic, in the form that does not cancel).
pub(crate) fn tone_inv(y: f32, p: &Params) -> f32 {
    if y <= p.knee {
        return y;
    }
    let uw = (p.white_rel - p.knee) / (1.0 - p.knee);
    let v = ((y - p.knee) / (1.0 - p.knee)).min(1.0);
    let a = 1.0 - v;
    let u = 2.0 * v / (a + (a * a + 4.0 * v / (uw * uw)).sqrt());
    p.knee + (1.0 - p.knee) * u
}

/// Slope of [`tone`] at `x` (1 up to the knee, falling along the shoulder).
fn tone_slope(x: f32, p: &Params) -> f32 {
    if x <= p.knee {
        return 1.0;
    }
    let uw = (p.white_rel - p.knee) / (1.0 - p.knee);
    let u = ((x - p.knee) / (1.0 - p.knee)).min(uw);
    let iw = 1.0 / (uw * uw);
    iw + (1.0 - iw) / ((1.0 + u) * (1.0 + u))
}

/// [`tone_inv`] up to `tone(SOFT_CAP)`, its tangent line there above. Near SDR white the exact
/// inverse climbs to `white_rel`, so NR brightening a pixel toward white would come back at up
/// to the display's peak. The line is under the exact inverse (which is convex), increasing,
/// and reaches at most `3 - 2 x knee` times paper white at SDR white (1.5 with the knee at 0.75).
pub(crate) fn tone_inv_soft(y: f32, p: &Params) -> f32 {
    let yc = tone(SOFT_CAP, p);
    if y <= yc {
        return tone_inv(y, p);
    }
    SOFT_CAP + (y - yc) / tone_slope(SOFT_CAP, p)
}

/// PQ picture -> the SDR value prep writes (before the surface's rounding).
pub(crate) fn sdr_from_pq(pq: [f32; 3], p: &Params) -> [f32; 3] {
    let rel = rel709_from_pq(pq, p).map(|c| c.max(0.0));
    if p.max_rgb {
        let s = max_rgb_scale(rel, p, tone);
        return rel.map(|c| (c * s).powf(1.0 / SDR_GAMMA));
    }
    rel.map(|c| tone(c, p).powf(1.0 / SDR_GAMMA))
}

/// The factor `curve` gives the largest channel, for all three (1 below the knee).
fn max_rgb_scale(c: [f32; 3], p: &Params, curve: fn(f32, &Params) -> f32) -> f32 {
    let m = c[0].max(c[1]).max(c[2]);
    if m > p.knee { curve(m, p) / m } else { 1.0 }
}

/// Unclamped linear BT.709 relative to paper white.
pub(crate) fn rel709_from_pq(pq: [f32; 3], p: &Params) -> [f32; 3] {
    mul(&BT2020_TO_709, pq.map(pq_to_nits)).map(|c| c / p.paper_white)
}

pub(crate) fn rel_from_sdr(s: f32, p: &Params) -> f32 {
    tone_inv_soft(s.clamp(0.0, 1.0).powf(SDR_GAMMA), p)
}

/// [`rel_from_sdr`] for a pixel: per channel, or by the largest channel with `max_rgb`.
pub(crate) fn rel_from_sdr3(s: [f32; 3], p: &Params) -> [f32; 3] {
    if !p.max_rgb {
        return s.map(|c| rel_from_sdr(c, p));
    }
    let t = s.map(|c| c.clamp(0.0, 1.0).powf(SDR_GAMMA));
    let k = max_rgb_scale(t, p, tone_inv_soft);
    t.map(|c| c * k)
}

/// What the NR surface stores: fp16 (default) or rgba8 (`color_format = rgba8`).
pub(crate) fn as_nr_surface(c: f32, rgba8: bool) -> f32 {
    if rgba8 {
        (c * 255.0).round() / 255.0
    } else {
        round_f16(c)
    }
}

/// f32 rounded to the nearest f16 (ties to even); normal range only, enough for `[0, 1]` above 2^-14.
fn round_f16(c: f32) -> f32 {
    if c.abs() < 6.1035156e-5 {
        // f16 subnormals: a fixed step of 2^-24.
        return (c * 16_777_216.0).round() / 16_777_216.0;
    }
    let bits = c.to_bits();
    let lsb = (bits >> 13) & 1;
    f32::from_bits((bits + 0x0fff + lsb) & !0x1fff)
}

fn smoothstep(lo: f32, hi: f32, x: f32) -> f32 {
    let t = ((x - lo) / (hi - lo)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// `PASS 3` without split screen or HUD: the PQ output for the PQ input
/// `orig`, NR's SDR output `nr` and the blend gain `k` (1 for `direct`).
pub(crate) fn resolve(orig: [f32; 3], nr: [f32; 3], k: f32, rgba8: bool, p: &Params) -> [f32; 3] {
    let orig = orig.map(|c| {
        if c.is_finite() {
            c.clamp(0.0, 1.0)
        } else {
            0.0
        }
    });
    let rel = rel709_from_pq(orig, p);
    let in_q = sdr_from_pq(orig, p).map(|c| as_nr_surface(c, rgba8));
    let nr = nr.map(|c| {
        if c.is_finite() {
            c.clamp(0.0, 1.0)
        } else {
            0.0
        }
    });
    let m = rel[0].max(rel[1]).max(rel[2]);
    let fade = 1.0 - smoothstep(p.fade_lo, p.fade_hi, m);
    let (a, b) = (rel_from_sdr3(nr, p), rel_from_sdr3(in_q, p));
    let d709: [f32; 3] = std::array::from_fn(|i| (a[i] - b[i]) * k * fade);
    let d2020 = mul(&BT709_TO_2020, d709).map(|c| c * p.paper_white);
    if d2020 == [0.0; 3] {
        // No change: the input as it was, not its round trip.
        return orig;
    }
    std::array::from_fn(|i| nits_to_pq((pq_to_nits(orig[i]) + d2020[i]).max(0.0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first version (`LARP_HDR_PAPER_WHITE`, knee 0.75, fade 1-2x), as in the user's
    /// setup then: paper white 203, an OLED of about 1000 nits.
    fn first(paper_white: f32, max_nits: f32) -> Params {
        Params::new(paper_white, 0.75, Some((1.0, 2.0)), max_nits)
    }

    fn defaults(max_nits: f32) -> Params {
        Params {
            max_rgb: DEFAULT_MAX_RGB,
            ..Params::new(DEFAULT_PAPER_WHITE, DEFAULT_KNEE, None, max_nits)
        }
    }

    fn per_channel(p: Params) -> Params {
        Params {
            max_rgb: false,
            ..p
        }
    }

    /// The first version's shape and the defaults, for what holds for any.
    fn shapes(max_nits: f32) -> [Params; 2] {
        [first(203.0, max_nits), defaults(max_nits)]
    }

    fn pq_inputs() -> Vec<[f32; 3]> {
        let mut out = Vec::new();
        // Greys from black to 10000 nits, and saturated BT.2020 colours (outside BT.709).
        for i in 0..=200 {
            let n = 10000.0 * (i as f32 / 200.0).powi(4);
            let g = nits_to_pq(n);
            out.push([g; 3]);
            out.push([g, nits_to_pq(n * 0.05), nits_to_pq(n * 0.01)]);
            out.push([nits_to_pq(n * 0.02), g, nits_to_pq(n * 0.3)]);
            out.push([nits_to_pq(n * 0.1), nits_to_pq(n * 0.2), g]);
        }
        out
    }

    #[test]
    fn hdr_bridge_pq_round_trip() {
        // Worst error measured as 10-bit codes (the swap chain's precision).
        let mut worst = 0.0f32;
        for i in 0..=1023 {
            let e = i as f32 / 1023.0;
            worst = worst.max((nits_to_pq(pq_to_nits(e)) - e).abs() * 1023.0);
        }
        assert!(worst < 0.05, "PQ round trip off by {worst} 10-bit codes");
        // Known points of ST.2084.
        assert!((nits_to_pq(10000.0) - 1.0).abs() < 1e-5);
        assert!((nits_to_pq(100.0) - 0.5081).abs() < 1e-3);
        assert!((pq_to_nits(0.5081) - 100.0).abs() < 0.2);
        assert!((nits_to_pq(1000.0) - 0.7518).abs() < 1e-3);
    }

    #[test]
    fn hdr_bridge_gamut_matrices_are_inverse() {
        for (i, c) in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
            .into_iter()
            .enumerate()
        {
            let back = mul(&BT2020_TO_709, mul(&BT709_TO_2020, c));
            for j in 0..3 {
                let want = if i == j { 1.0 } else { 0.0 };
                assert!(
                    (back[j] - want).abs() < 2e-5,
                    "column {i} row {j}: {}",
                    back[j]
                );
            }
        }
        // White stays white.
        let w = mul(&BT2020_TO_709, [1.0; 3]);
        assert!(w.iter().all(|c| (c - 1.0).abs() < 2e-5), "{w:?}");
    }

    #[test]
    fn hdr_bridge_tone_map_round_trip() {
        for p in shapes(1000.0) {
            assert!((tone(p.white_rel, &p) - 1.0).abs() < 1e-6);
            assert_eq!(tone(0.9 * p.knee, &p), 0.9 * p.knee);
            let mut worst = 0.0f32;
            let mut last = -1.0;
            for i in 0..=10000 {
                let x = p.white_rel * i as f32 / 10000.0;
                let y = tone(x, &p);
                assert!(y > last || x == 0.0, "tone map not increasing at {x}");
                last = y;
                worst = worst.max((tone_inv(y, &p) - x).abs() / x.max(1.0));
            }
            assert!(
                worst < 2e-4,
                "knee {}: tone map round trip relative error {worst}",
                p.knee
            );
            // Continuous at the knee.
            assert!((tone(p.knee + 1e-4, &p) - (p.knee + 1e-4)).abs() < 1e-5);
            // Whole chain: PQ -> SDR -> back through the exact inverse, inside the display range.
            for i in 0..=100 {
                let n = p.paper_white * p.white_rel * i as f32 / 100.0;
                let s = sdr_from_pq([nits_to_pq(n); 3], &p)[0];
                let back = tone_inv(s.powf(SDR_GAMMA), &p) * p.paper_white;
                assert!(
                    (back - n).abs() <= 0.002 * n.max(1.0),
                    "knee {}: {n} nits came back as {back}",
                    p.knee
                );
            }
        }
    }

    /// The resolve's inverse: exact up to `tone(SOFT_CAP)`, then increasing, never above the
    /// exact inverse, and bounded at SDR white by `3 - 2 x knee`, for every white point.
    #[test]
    fn hdr_bridge_soft_inverse_is_bounded_and_increasing() {
        for max_nits in [200.0, 450.0, 1000.0, 4000.0, 10000.0] {
            let lowest_knee = Params::new(203.0, KNEE_RANGE.0, None, max_nits);
            for p in [first(203.0, max_nits), defaults(max_nits), lowest_knee] {
                let yc = tone(SOFT_CAP, &p);
                let mut last = -1.0;
                for i in 0..=10000 {
                    let y = i as f32 / 10000.0;
                    let x = tone_inv_soft(y, &p);
                    assert!(x >= last, "max {max_nits}: not increasing at {y}");
                    last = x;
                    assert!(
                        x <= tone_inv(y, &p) + 1e-5,
                        "max {max_nits}: above the exact inverse at {y}"
                    );
                    if y <= yc {
                        assert_eq!(x, tone_inv(y, &p));
                    }
                }
                assert!(
                    last <= 3.0 - 2.0 * p.knee + 1e-5,
                    "max {max_nits} knee {}: SDR white comes back as {last} x paper white",
                    p.knee
                );
                assert_eq!(last, p.max_change());
                // No step at the cap.
                assert!((tone_inv_soft(yc + 1e-4, &p) - tone_inv(yc + 1e-4, &p)).abs() < 1e-3);
            }
            assert!(first(203.0, max_nits).max_change() <= 1.5);
        }
    }

    /// NR brightening a pixel all the way to SDR white brings it to at most `max_change` x
    /// paper white from paper white down, not past the fade's end inside the fade, and by at
    /// most `max_change - 1` above without the fade (the exact inverse gave `white_rel`, the
    /// display's peak).
    #[test]
    fn hdr_bridge_nr_push_to_white_stays_bounded() {
        for (max_nits, max_rgb) in [450.0, 1000.0, 3200.0]
            .into_iter()
            .flat_map(|m| [(m, false), (m, true)])
        {
            for shape in shapes(max_nits) {
                let p = Params { max_rgb, ..shape };
                for i in 0..=200 {
                    let n = p.paper_white * p.white_rel * i as f32 / 200.0;
                    let orig = [nits_to_pq(n); 3];
                    let out =
                        pq_to_nits(resolve(orig, [1.0; 3], 1.0, false, &p)[1]) / p.paper_white;
                    let was = n / p.paper_white;
                    let limit = if was <= SOFT_CAP {
                        p.max_change()
                    } else if p.fade_on() {
                        p.fade_hi.max(was)
                    } else {
                        was + p.max_change() - SOFT_CAP
                    };
                    assert!(
                        out <= limit + 2e-3,
                        "max {max_nits} knee {} max_rgb {max_rgb}: {was} x paper white came back as {out}",
                        p.knee
                    );
                }
            }
        }
    }

    /// With `direct`, NR moves each BT.2020 channel by at most `max_change` x paper white
    /// (1.5 for the first version, under 2.4 with the defaults), for coloured pixels and NR
    /// outputs too, and for very high white points: a laptop panel reporting 52,800 nits at
    /// paper white 150 gives `white_rel` 352.
    #[test]
    fn hdr_bridge_nr_change_per_channel_is_bounded() {
        let nr_outputs: Vec<[f32; 3]> = (0..27)
            .map(|i: u8| [i % 3, i / 3 % 3, i / 9].map(|c| f32::from(c) / 2.0))
            .collect();
        for (paper_white, max_nits) in [(203.0, 1000.0), (150.0, 10000.0), (150.0, 52800.0)] {
            for (knee, fade) in [(0.75, Some((1.0, 2.0))), (DEFAULT_KNEE, None)] {
                for max_rgb in [false, true] {
                    let p = Params {
                        max_rgb,
                        ..Params::new(paper_white, knee, fade, max_nits)
                    };
                    let limit = p.max_change();
                    assert!(limit <= 3.0 - 2.0 * knee + 1e-5);
                    for orig in pq_inputs() {
                        for &nr in &nr_outputs {
                            let out = resolve(orig, nr, 1.0, false, &p);
                            for c in 0..3 {
                                let was = pq_to_nits(orig[c]);
                                let moved = (pq_to_nits(out[c]) - was).abs() / p.paper_white;
                                // f32 PQ round trips lose up to about 1e-4 of the level near 10,000 nits.
                                let tol = 1e-3 + 1e-4 * was / p.paper_white;
                                assert!(
                                    moved <= limit + tol,
                                    "white_rel {} knee {knee} max_rgb {max_rgb}: {orig:?} with NR {nr:?} moved channel {c} by {moved} x paper white",
                                    p.white_rel
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    /// NR handing back exactly what it was given leaves the picture as it was,
    /// above paper white and outside BT.709 too, for both NR surface formats and any gain.
    #[test]
    fn hdr_bridge_identity_nr_is_exact() {
        for p in shapes(1000.0)
            .into_iter()
            .flat_map(|p| [p, Params { max_rgb: true, ..p }])
        {
            for rgba8 in [false, true] {
                for k in [1.0, 2.0, 5.0] {
                    for orig in pq_inputs() {
                        let nr = sdr_from_pq(orig, &p).map(|c| as_nr_surface(c, rgba8));
                        let out = resolve(orig, nr, k, rgba8, &p);
                        assert_eq!(
                            out, orig,
                            "knee {} max_rgb {} rgba8 {rgba8} k {k}",
                            p.knee, p.max_rgb
                        );
                    }
                }
            }
        }
    }

    /// One 8-bit step of NR's output moves the HDR picture by little, wherever it is
    /// (the tangent above `SOFT_CAP` keeps the steep part of the inverse out), and not at all
    /// above the fade when there is one.
    #[test]
    fn hdr_bridge_small_nr_change_stays_small() {
        for (max_nits, max_rgb) in [450.0, 600.0, 1000.0, 1500.0, 4000.0]
            .into_iter()
            .flat_map(|m| [(m, false), (m, true)])
        {
            for shape in shapes(max_nits) {
                let p = Params { max_rgb, ..shape };
                let mut worst = 0.0f32;
                for i in 0..=2000 {
                    let n = p.paper_white * p.white_rel * i as f32 / 2000.0;
                    let orig = [nits_to_pq(n); 3];
                    let in_q = sdr_from_pq(orig, &p).map(|c| as_nr_surface(c, false));
                    for step in [1.0 / 255.0, -1.0 / 255.0] {
                        let nr = in_q.map(|c| (c + step).clamp(0.0, 1.0));
                        let out = resolve(orig, nr, 1.0, false, &p);
                        let moved =
                            (pq_to_nits(out[1]) - pq_to_nits(orig[1])).abs() / p.paper_white;
                        worst = worst.max(moved);
                        if p.fade_on() && n > p.paper_white * p.fade_hi * 1.001 {
                            assert_eq!(out, orig, "{n} nits is above the fade");
                        }
                    }
                }
                assert!(
                    worst < 0.1,
                    "max {max_nits} knee {}: one step moved {worst} x paper white",
                    p.knee
                );
            }
        }
    }

    /// Below the knee NR's change comes through as in SDR, scaled by the gain.
    #[test]
    fn hdr_bridge_change_below_the_knee_follows_nr() {
        for p in shapes(1000.0) {
            let was = 0.25;
            let orig = [nits_to_pq(was * p.paper_white); 3];
            let in_q = sdr_from_pq(orig, &p).map(|c| as_nr_surface(c, false));
            let nr = in_q.map(|c| c - 0.05);
            let rel = |out: [f32; 3]| pq_to_nits(out[1]) / p.paper_white;
            let one = rel(resolve(orig, nr, 1.0, false, &p));
            let two = rel(resolve(orig, nr, 2.0, false, &p));
            let want = rel_from_sdr(nr[1], &p);
            assert!(
                (one - want).abs() < 2e-3,
                "knee {}: {one} vs {want}",
                p.knee
            );
            assert!(
                ((was - two) - 2.0 * (was - one)).abs() < 2e-3,
                "knee {}: gain 2: {two}",
                p.knee
            );
            // A darker NR gives a darker picture, never a brighter one.
            assert!(one < was && two < one);
        }
    }

    /// With the defaults, NR gets sunlit areas with their contrast: the stop from 300 to 600
    /// nits spans at least 3x the SDR codes the first version gave it (at paper white 150),
    /// and 600 nits stays clear of SDR white.
    #[test]
    fn hdr_bridge_defaults_keep_highlight_contrast_for_nr() {
        let code = |p: &Params, n: f32| sdr_from_pq([nits_to_pq(n); 3], p)[1];
        let span = |p: &Params| code(p, 600.0) - code(p, 300.0);
        for max_nits in [1000.0, 1650.0, 4000.0] {
            let (new, old) = (defaults(max_nits), first(150.0, max_nits));
            assert!(
                span(&new) > 3.0 * span(&old),
                "max {max_nits}: 300-600 nits spans {} (first version {})",
                span(&new),
                span(&old)
            );
            assert!(code(&new, 600.0) < 0.97, "max {max_nits}");
        }
    }

    /// A highlight past the first version's fade (500 nits) takes NR's change, bounded; with
    /// that fade it was left as it was.
    #[test]
    fn hdr_bridge_highlights_take_nrs_change() {
        let orig = [nits_to_pq(500.0); 3];
        for p in [defaults(1000.0), first(150.0, 1000.0), first(203.0, 1000.0)] {
            let in_q = sdr_from_pq(orig, &p).map(|c| as_nr_surface(c, false));
            let darker = resolve(orig, in_q.map(|c| c - 0.02), 1.0, false, &p);
            let brighter = resolve(orig, in_q.map(|c| c + 0.02), 1.0, false, &p);
            if p.fade_on() {
                assert_eq!((darker, brighter), (orig, orig), "first version: faded");
                continue;
            }
            let (d, b) = (pq_to_nits(darker[1]), pq_to_nits(brighter[1]));
            assert!(d < 485.0 && d > 400.0, "NR 0.02 darker: {d} nits");
            assert!(b > 515.0 && b < 600.0, "NR 0.02 brighter: {b} nits");
        }
    }

    /// NR's saturation change, as it made it in SDR, against what reaches the HDR picture.
    /// Bright skin (largest channel 0.8-0.95x paper white, inside the shoulder, before any fade).
    fn saturation_gain(p: &Params, scale: f32) -> f32 {
        let sat = |c: [f32; 3]| {
            (c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])) / c[0].max(c[1]).max(c[2])
        };
        let rel = [1.0, 0.7, 0.4].map(|c| c * scale);
        let orig = mul(&BT709_TO_2020, rel).map(|c| nits_to_pq(c * p.paper_white));
        let in_q = sdr_from_pq(orig, p).map(|c| as_nr_surface(c, false));
        let mean = (in_q[0] + in_q[1] + in_q[2]) / 3.0;
        let nr = in_q.map(|c| mean + (c - mean) * 1.05);
        let sdr_change = sat(nr.map(|c| c.powf(SDR_GAMMA))) - sat(in_q.map(|c| c.powf(SDR_GAMMA)));
        let before = rel709_from_pq(orig, p);
        let after = rel709_from_pq(resolve(orig, nr, 1.0, false, p), p);
        (sat(after) - sat(before)) / sdr_change
    }

    #[test]
    fn hdr_bridge_max_rgb_keeps_nr_saturation_change() {
        for p in [first(203.0, 450.0), defaults(450.0), defaults(1650.0)] {
            for scale in [0.8, 0.9, 0.95] {
                let g = saturation_gain(&Params { max_rgb: true, ..p }, scale);
                assert!(
                    (g - 1.0).abs() < 0.05,
                    "knee {} max_rgb at {scale}: NR's saturation change x{g}",
                    p.knee
                );
            }
        }
        // The per-channel shoulder is what amplifies it (the cause of the oversaturated picture)...
        let g = saturation_gain(&first(203.0, 450.0), 0.9);
        assert!(g > 1.3, "first version per channel at 0.9: x{g}");
        // ...less with the defaults' lower, longer shoulder (but see the next test).
        for max_nits in [450.0, 1650.0] {
            for scale in [0.5, 0.8, 0.9, 1.0, 1.5, 2.0] {
                let g = saturation_gain(&per_channel(defaults(max_nits)), scale);
                assert!(
                    g < 1.2,
                    "defaults ({max_nits}) per channel at {scale}: x{g}"
                );
            }
        }
    }

    /// The default copy gives NR bright colours with the HDR picture's channel ratios. Sunlit
    /// skin as measured in the game's HDR picture: per channel it reaches NR with about 0.6x
    /// its red-to-green ratio (pale), and in game NR then made it redder.
    #[test]
    fn hdr_bridge_default_copy_keeps_bright_colours() {
        let skin = [254.0, 110.0, 57.0];
        let hdr_rg = skin[0] / skin[1];
        let orig = mul(&BT709_TO_2020, skin).map(nits_to_pq);
        let rg = |p: &Params| {
            let lin = sdr_from_pq(orig, p).map(|c| c.powf(SDR_GAMMA));
            lin[0] / lin[1] / hdr_rg
        };
        for max_nits in [1000.0, 1650.0, 4000.0] {
            let p = defaults(max_nits);
            assert!(
                (rg(&p) - 1.0).abs() < 0.01,
                "max {max_nits}: red/green x{}",
                rg(&p)
            );
            let ch = rg(&per_channel(p));
            assert!(ch < 0.7, "max {max_nits} per channel: red/green x{ch}");
        }
    }

    #[test]
    fn hdr_bridge_runs_only_when_asked_with_an_hdr10_picture() {
        assert!(wanted(true, true, true));
        assert!(!wanted(false, true, true), "option off: as before");
        assert!(!wanted(true, false, true), "SDR swap chain");
        assert!(!wanted(true, true, false), "8-bit picture");
    }

    #[test]
    fn hdr_bridge_white_point_leaves_room_for_the_fade() {
        let p = first(203.0, 200.0);
        assert!(p.white_rel > p.fade_hi);
        assert!((first(203.0, 1015.0).white_rel - 5.0).abs() < 1e-5);
        // Without a fade, a display reporting a low peak still leaves the shoulder room.
        assert_eq!(defaults(200.0).white_rel, MIN_WHITE_REL);
        // A fade the wrong way round, or the knee out of range, falls back to safe values.
        let odd = Params::new(180.0, 2.0, Some((2.0, 1.0)), 1000.0);
        assert!(!odd.fade_on());
        assert_eq!(odd.knee, KNEE_RANGE.1);
    }

    #[test]
    fn hdr_bridge_f16_rounding() {
        assert_eq!(round_f16(1.0), 1.0);
        assert_eq!(round_f16(0.5), 0.5);
        // f16 has 10 mantissa bits: 1 + 2^-11 rounds to even (1.0), 1 + 3 * 2^-11 up to 1 + 2^-9.
        assert_eq!(round_f16(1.0 + 1.0 / 2048.0), 1.0);
        assert_eq!(round_f16(1.0 + 3.0 / 2048.0), 1.0 + 1.0 / 512.0);
    }
}
