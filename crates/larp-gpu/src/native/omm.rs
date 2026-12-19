//! Opacity micromaps, the groundwork: what a texture's alpha says of the small
//! triangles a triangle is divided into ([`bake`]), in the order the card
//! takes them, and a test that the card finds the same hits with them. Nothing
//! of the engine's uses them; where its textures and coordinates are is in
//! `super::rt`.
//!
//! **Stopped here, 2026-12-19, for want of anything to win.** On a street at
//! 4K (RTX 5080, `LARP_CARD_TIMES=1` over 260 frames) all 13 programs that trace
//! take 0.363 ms a frame together, the heaviest 0.105. Micromaps, and geometry
//! split into opaque and other, could win a part of that and no more. The
//! builds take 0.353 ms (bottom levels 0.147, top levels 0.176). What costs is
//! around the tracing: 2.143 ms in 325 passes that shade, filter and resolve
//! what the rays found. Look again if a setting traces far more rays:
//! `crate::cardzones::rays` has the times, `scripts/count-rays.py` the
//! candidates, `crate::rt::pairs` which top levels could have micromaps.
//!
//! **Opting in.** The header of the Agility SDK this repository uses (1.620.2,
//! `d3d12.h`) has the flag for programs of Shader Model 6.5 to 6.8:
//! `D3D12_PIPELINE_STATE_FLAG_RAYQUERY_ALLOW_OPACITY_MICROMAPS_ON_PRE_SM69_SHADERS`
//! (0x80), in `Flags` of the description of a pipeline or of a pipeline
//! stream. The replacements are compiled for 6.6 and need nothing else. State
//! objects have their own of the same name (0x800). A program that traces
//! without it and meets a micromap is undefined, so every pipeline with a ray
//! query has to have it before the first micromap is linked. The `windows`
//! crate in use has none of this yet: the numbers are below.
//!
//! **States.** Two bits a small triangle: 0 clear, 1 opaque, 2 and 3 not known,
//! for which the program's own test decides. One is known only if every texel
//! it can meet says the same, so the hits are those of the test alone.
//!
//! **What they take** (an RTX 5080, the test's output): 4^level / 4 bytes of
//! states a triangle, and on the card about 20 more for each; a triangle of
//! level 4 is 84 bytes there, of level 5 276. The same states serve every
//! triangle with the same texture and coordinates. A small quad's structure
//! grew from 2560 to 3328 bytes. At level 5 the test's program was asked for
//! 37% of the rays that met the quad instead of all; how much that is in the
//! title is not known.
//!
//! **Not there yet, for the engine's textures:** its programs filter, and choose
//! a level of detail, so a state has to hold for the neighbouring texels and
//! for every level that can be read; the textures are compressed and stream in.

/// `D3D12_PIPELINE_STATE_FLAG_RAYQUERY_ALLOW_OPACITY_MICROMAPS_ON_PRE_SM69_SHADERS`.
pub const ALLOW_IN_OLDER_PROGRAMS: i32 = 0x80;

const CLEAR: u8 = 0;
const OPAQUE: u8 = 1;
const NOT_KNOWN: u8 = 3;

/// The place of the small triangle that holds the point (u, v) of a triangle
/// divided `level` times, on the curve through all of them.
fn place(u: f32, v: f32, level: u32) -> u32 {
    let side = 1u32 << level;
    let (fu, fv) = (u.clamp(0.0, 1.0) * side as f32, v.clamp(0.0, 1.0) * side as f32);
    let (mut iu, iv) = ((fu as u32).min(side - 1), (fv as u32).min(side - 1));
    let upper = fu.fract() + fv.fract() >= 1.0;
    let sum = iu + iv;
    if sum >= side {
        iu -= sum - side + 1;
    }
    let mut iw = !(iu + iv);
    if upper && sum < side - 1 {
        iw = iw.wrapping_sub(1);
    }
    let low = !(iu ^ iw) & (side - 1);
    let t = (iu ^ iv) & low;
    let mut f = t;
    for by in [1, 2, 4, 8] {
        f ^= f >> by;
    }
    let high = ((f ^ iu) & !low) | t;
    (0..level).map(|i| (low >> i & 1) << (2 * i) | (high >> i & 1) << (2 * i + 1)).sum()
}

/// The bytes of one triangle divided `level` times.
pub fn bytes(level: u32) -> usize {
    (1usize << (2 * level)).div_ceil(4)
}

/// The states of a triangle with the texture coordinates `corners`, by
/// `opaque(x, y)` of a texture of `size` texels read without a filter. Outside
/// it, the texture goes on from the other side.
pub fn bake(corners: [[f32; 2]; 3], size: [u32; 2], level: u32, opaque: impl Fn(u32, u32) -> bool) -> Vec<u8> {
    let side = 1u32 << level;
    let mut out = vec![0u8; bytes(level)];
    let at = |u: f32, v: f32| -> [f32; 2] {
        std::array::from_fn(|i| corners[0][i] + u * (corners[1][i] - corners[0][i]) + v * (corners[2][i] - corners[0][i]))
    };
    let by = 1.0 / side as f32;
    for i in 0..side {
        for j in 0..side - i {
            for upper in [false, true] {
                if upper && i + j + 1 >= side {
                    continue;
                }
                let (u, v) = (i as f32 * by, j as f32 * by);
                let points = if upper { [at(u + by, v + by), at(u, v + by), at(u + by, v)] } else { [at(u, v), at(u + by, v), at(u, v + by)] };
                let third = if upper { 2.0 / 3.0 } else { 1.0 / 3.0 };
                let of = place(u + third * by, v + third * by, level) as usize;
                out[of / 4] |= state(points, size, &opaque) << (2 * (of % 4));
            }
        }
    }
    out
}

/// By every texel of the rectangle around the small triangle, and a little
/// more: the card's place of a hit is rounded.
fn state(points: [[f32; 2]; 3], size: [u32; 2], opaque: &impl Fn(u32, u32) -> bool) -> u8 {
    const MORE: f32 = 1.0 / 64.0;
    let range = |i: usize| {
        let all = points.map(|p| p[i] * size[i] as f32);
        let (low, high) = (all.into_iter().fold(f32::MAX, f32::min), all.into_iter().fold(f32::MIN, f32::max));
        (low - MORE).floor() as i64..=(high + MORE).floor() as i64
    };
    let texel = |x: i64, i: usize| x.rem_euclid(i64::from(size[i])) as u32;
    let mut seen = [false; 2];
    for y in range(1) {
        for x in range(0) {
            seen[usize::from(opaque(texel(x, 0), texel(y, 1)))] = true;
            if seen == [true; 2] {
                return NOT_KNOWN;
            }
        }
    }
    if seen[1] { OPAQUE } else { CLEAR }
}

#[cfg(test)]
mod tests;
