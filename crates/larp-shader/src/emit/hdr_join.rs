//! Ported from larp-frontier (GPL-3.0-or-later), crates/larp-shader/src/emit/hdr_join.rs;
//! RenoDRT by clshortfuse (RenoDX, MIT).
//!
//! The HDR tone mapping joined into the title's final composites, in place of the
//! replacement shaders `shaders/replace/<hash>.pixel.hdr.hlsl`: the composite is translated
//! from the player's copy as any program, and at its sample of the second grading LUT our
//! function ([`super::join::HDR`], `shaders/hdr/join.hlsl`) takes the values the composite
//! has there and gives what it goes on with.
//!
//! Where the join goes is read from the program's own code ([`find`]), not listed by offset:
//! the composites are variants of one source and each has the same shape there.
//!
//! On with `LARP_HDR_JOIN=1` (or [`set`], which the layer calls where HDR tone mapping is
//! wanted), for the programs of [`PROGRAMS`]; each one's cache key says so
//! (`by_hash::rules_for`, with the digest of the function's text).

use crate::ir::{Inst, Program, Reg, Value};

/// The final composites (`PS_Composite*`), by hash: the programs the HDR tone mapping's
/// replacements were written for.
pub const PROGRAMS: &[u64] = &[
    0x7c64_9c42_2f62_08e4,
    0x0416_2eae_d327_d750,
    0x0d51_6ef9_c316_e80e,
    0x21da_915f_3071_c7a5,
    0x31d2_5b75_128c_30a0,
    0x5970_ee6d_bc47_ec61,
    0x6318_f669_e4f1_7d65,
    0x7a5b_7c59_1df6_8abf,
    0x7e42_3c68_e634_6a24,
    0xbe9c_4e35_19c1_360a,
    0xbfd6_18d6_a92d_6fbd,
    0xedc1_d860_ca8c_db6f,
];

/// The PQ output's blit (`PS_BlitHDRACES`; 76cf2130 is title build 1.0.2.1's, 6c948c6e an
/// earlier build's of the same program): where the tone mapping is on and the title outputs
/// HDR, its highlight shoulder is passed over ([`find_blit`]), as the replacements
/// `<hash>.pixel.hdr.hlsl` did.
pub const BLITS: &[u64] = &[0x76cf_2130_6691_cd0c, 0x6c94_8c6e_5643_0fb7];

static ON: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(2);

/// Turns the join on or off for this process (the layer: on where the HDR tone mapping is
/// wanted). Before any program is translated.
pub fn set(on: bool) {
    ON.store(u8::from(on), std::sync::atomic::Ordering::Relaxed);
}

/// Whether the join is on: as [`set`] said; else `LARP_HDR_JOIN` (`1` on, `0` off); else where
/// the run is one with the HDR tone mapping, as the layer tells it (`LARP_HDR=1` and
/// `LARP_HDR_TONEMAP` not `off`: larp-gpu `tonemap::wanted`), which is where the replacement
/// shaders this stands in for were loaded.
pub fn on() -> bool {
    match ON.load(std::sync::atomic::Ordering::Relaxed) {
        2 => {
            static ENV: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
            *ENV.get_or_init(|| {
                let is = |name: &str, value: &str| {
                    std::env::var(name).is_ok_and(|v| v.trim().eq_ignore_ascii_case(value))
                };
                if is("LARP_HDR_JOIN", "1") {
                    return true;
                }
                if is("LARP_HDR_JOIN", "0") {
                    return false;
                }
                (is("LARP_HDR", "1") || is("LARP_HDR", "on") || is("LARP_HDR", "true"))
                    && !is("LARP_HDR_TONEMAP", "off")
            })
        }
        n => n == 1,
    }
}

/// Whether program `hash` is translated with the join (a composite or the blit): it reads
/// the layer's constants then.
pub fn joined(hash: u64) -> bool {
    on() && (PROGRAMS.contains(&hash) || BLITS.contains(&hash))
}

/// Whether program `hash` is a composite translated with the tone mapping's function.
pub(super) fn composite(hash: u64) -> bool {
    on() && PROGRAMS.contains(&hash)
}

/// Whether program `hash` is the blit translated with its shoulder passed over.
pub(super) fn blit(hash: u64) -> bool {
    on() && BLITS.contains(&hash)
}

/// The composite's vignette: the instruction (block, place) that makes its strength and the
/// register it writes. The join scales it by the layer's vignette setting (`LARP_HDR_VIGNETTE`).
///
/// The shape, as in 7c649c422f6208e4 (0x1274, 0x1294): an `image_sample` of one channel
/// (`dmask:0x8`) of a 1-D texture into a register, and the first `v_mul_legacy_f32 d, sN, d` of
/// that register after it in its block.
pub(super) fn find_vignette(p: &Program) -> Result<(usize, usize, u8), &'static str> {
    let mut found = None;
    for (b, block) in p.blocks.iter().enumerate() {
        let texts: Vec<String> = block
            .insts
            .iter()
            .map(|i| i.machine.text(p.wave64))
            .collect();
        for (i, t) in texts.iter().enumerate() {
            if !(t.starts_with("image_sample ")
                && t.contains("dmask:0x8")
                && t.contains("SQ_RSRC_IMG_1D"))
            {
                continue;
            }
            let d = operands(t)[0].to_string();
            let scaled = texts[i + 1..].iter().position(|n| {
                let o = operands(n);
                n.starts_with("v_mul_legacy_f32 ")
                    && o.len() == 3
                    && o[0] == d
                    && o[2] == d
                    && o[1].starts_with('s')
            });
            if let (Some(k), Some(r)) = (scaled, vreg(&d)) {
                if found.is_some() {
                    return Err("the HDR join: two vignettes of the shape");
                }
                found = Some((b, i + 1 + k, r));
            }
        }
    }
    found.ok_or("the HDR join: no vignette of the shape")
}

/// The composite's other strength that the layer's vignette setting scales (hdr-larp scaled
/// both): the instruction (block, place) that makes it and its register.
///
/// The shape, as in 7c649c422f6208e4 (0x984 to 0x9b0): `v_mul_legacy_f32 d, sN, d`, then three
/// `v_fma_f32 t, c, x, -x` (a colour times a tint, less itself), then three
/// `v_fma_f32 y, t, d, x` or `v_fmac_f32 x, t, d` (that much of the tint, by the strength).
pub(super) fn find_tint(p: &Program) -> Result<(usize, usize, u8), &'static str> {
    let mut found = None;
    for (b, block) in p.blocks.iter().enumerate() {
        let texts: Vec<String> = block
            .insts
            .iter()
            .map(|i| i.machine.text(p.wave64))
            .collect();
        for i in 0..texts.len().saturating_sub(6) {
            let o = operands(&texts[i]);
            if !(texts[i].starts_with("v_mul_legacy_f32 ")
                && o.len() == 3
                && o[0] == o[2]
                && o[1].starts_with('s'))
            {
                continue;
            }
            let d = o[0];
            let tints = (1..=3).all(|k| {
                let a = operands(&texts[i + k]);
                texts[i + k].starts_with("v_fma_f32 ")
                    && a.len() == 4
                    && a[3].strip_prefix('-') == Some(a[2])
            });
            let blends = (4..=6).all(|k| {
                let a = operands(&texts[i + k]);
                // (`v_fma_f32 y, t, d, x`, or in other variants `v_fmac_f32 x, t, d`)
                (texts[i + k].starts_with("v_fma_f32 ") && a.len() == 4 && a[2] == d)
                    || (texts[i + k].starts_with("v_fmac_f32 ") && a.len() == 3 && a[2] == d)
            });
            if tints
                && blends
                && let Some(r) = vreg(d)
            {
                if found.is_some() {
                    return Err("the HDR join: two tints of the shape");
                }
                found = Some((b, i, r));
            }
        }
    }
    found.ok_or("the HDR join: no tint of the shape")
}

/// The blit's shoulder: the instruction (block, place) that makes the factor the picture is
/// scaled by, the register it writes, and the title's transfer mode (0 gamma, 1 sRGB, 2 scRGB,
/// 3 PQ).
///
/// The shape, as in 76cf21306691cd0c: `v_mul_legacy_f32 f, a, b` whose result the next three
/// instructions each multiply a channel by (`v_mul_legacy_f32 x, f, c`), and the mode the
/// first dword of `s_buffer_load_dwordx2 .., .., 0x000058`.
pub(super) fn find_blit(p: &Program) -> Result<(usize, usize, u8, Value), &'static str> {
    let mut mode: Option<Value> = None;
    let mut found: Option<(usize, usize, u8)> = None;
    for (b, block) in p.blocks.iter().enumerate() {
        let texts: Vec<String> = block
            .insts
            .iter()
            .map(|i| i.machine.text(p.wave64))
            .collect();
        for (i, t) in texts.iter().enumerate() {
            let a = operands(t);
            if t.starts_with("s_buffer_load_dwordx2 ") && a.len() == 3 && a[2] == "0x000058" {
                let first = a[0]
                    .strip_prefix("s[")
                    .and_then(|r| r.split(':').next())
                    .and_then(|n| n.parse::<u8>().ok())
                    .ok_or("the HDR blit: the transfer mode's register")?;
                mode = block.insts[i].write(Reg::S(first));
            }
            if !(t.starts_with("v_mul_legacy_f32 ") && a.len() == 3) {
                continue;
            }
            let Some(f) = vreg(a[0]) else { continue };
            let scaled = texts[i + 1..].iter().take(3).filter(|n| {
                let o = operands(n);
                n.starts_with("v_mul_legacy_f32 ") && o.len() == 3 && o[1] == a[0] && o[0] != a[0]
            });
            if scaled.count() == 3 {
                if found.is_some() {
                    return Err("the HDR blit: two factors of the shoulder's shape");
                }
                found = Some((b, i, f));
            }
        }
    }
    let (b, i, f) = found.ok_or("the HDR blit: no factor of the shoulder's shape")?;
    Ok((
        b,
        i,
        f,
        mode.ok_or("the HDR blit: the transfer mode is not loaded")?,
    ))
}

/// Where the join goes in a composite and what it is handed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Site {
    /// The LUT's sample (`image_sample_lz`, 3-D).
    pub sample: usize,
    /// The picture before the grade: red, green, blue.
    pub ungraded: [Value; 3],
    /// The three values scaled by 14 on the way to the LUT's coordinates.
    pub grade_log: [Value; 3],
    /// The coordinate's scale and offset.
    pub lut_scale: Value,
    pub lut_offset: Value,
    /// The composite's own read of its HDR flag (`s_buffer_load_dword`, byte 12 of the
    /// constants at table +0x500): block and place.
    pub hdr_flag: (usize, usize),
}

fn operands(text: &str) -> Vec<&str> {
    text.split_once(' ').map_or_else(Vec::new, |(_, o)| {
        o.split(", ")
            .map(|x| x.split(' ').next().unwrap_or(""))
            .collect()
    })
}

fn vreg(x: &str) -> Option<u8> {
    x.strip_prefix('v').and_then(|n| n.parse().ok())
}

/// The value `inst` reads from VGPR `r`.
fn read(inst: &Inst, r: u8) -> Option<Value> {
    inst.read(Reg::V(r))
}

/// The join's site in `p`, read from its code, or why it is not found.
///
/// The shape, as in 7c649c422f6208e4: three `v_add_f32 d, lit(0x3b4b7e21), s` (the ungraded
/// picture plus a constant: red, blue, green in that order); three
/// `v_mul_legacy_f32 d, lit(0x41600000), s` (times 14); then in the same block the 3-D
/// `image_sample_lz` whose first coordinate was last written by `v_fma_f32 c, scale, t, offset`.
pub(super) fn find(p: &Program) -> Result<Site, &'static str> {
    let all: Vec<(usize, usize, &Inst, String)> = p
        .blocks
        .iter()
        .enumerate()
        .flat_map(|(b, block)| {
            block
                .insts
                .iter()
                .enumerate()
                .map(move |(i, inst)| (b, i, inst))
        })
        .map(|(b, i, inst)| (b, i, inst, inst.machine.text(p.wave64)))
        .collect();
    // The LUT's sample: the 3-D `image_sample_lz` with the three multiplications by 14 before
    // it in its block and no other sample between.
    let mut found: Option<(usize, usize, Vec<Value>)> = None;
    for (k, (b, i, _, text)) in all.iter().enumerate() {
        if !(text.starts_with("image_sample_lz ") && text.contains("SQ_RSRC_IMG_3D")) {
            continue;
        }
        let mut scaled: Vec<Value> = Vec::new();
        for (b2, _, inst, t) in all[..k].iter().rev() {
            if b2 != b || t.starts_with("image_") {
                break;
            }
            let a = operands(t);
            if t.starts_with("v_mul_legacy_f32 ") && a.len() == 3 && a[1] == "lit(0x41600000)" {
                let d = vreg(a[0]).ok_or("the HDR join: a scaled value that is no register")?;
                scaled.push(
                    inst.write(Reg::V(d))
                        .ok_or("the HDR join: a scaled value not written")?,
                );
            }
        }
        if scaled.len() == 3 {
            if found.is_some() {
                return Err("the HDR join: two samples of the grading LUT's shape");
            }
            scaled.reverse();
            found = Some((*b, *i, scaled));
        }
    }
    let (sb, si, scaled) = found.ok_or("the HDR join: no sample of the grading LUT's shape")?;
    let sample = &p.blocks[sb].insts[si];
    let stext = sample.machine.text(p.wave64);
    // (`image_sample_lz v[14:16], v[10:12], ...`: the coordinates' first register)
    let coord = operands(&stext)
        .get(1)
        .and_then(|c| c.strip_prefix("v["))
        .and_then(|c| c.split(':').next())
        .and_then(|n| n.parse::<u8>().ok())
        .ok_or("the HDR join: the LUT's coordinates")?;
    let fma = p.blocks[sb].insts[..si]
        .iter()
        .rev()
        .find(|x| x.write(Reg::V(coord)).is_some())
        .ok_or("the HDR join: the LUT's first coordinate is not made in the sample's block")?;
    let ftext = fma.machine.text(p.wave64);
    let fa = operands(&ftext);
    if !(ftext.starts_with("v_fma_f32 ") && fa.len() == 4) {
        return Err("the HDR join: the LUT's first coordinate is not a multiply-add");
    }
    let lut_scale = vreg(fa[1])
        .and_then(|r| read(fma, r))
        .ok_or("the HDR join: the coordinate's scale")?;
    let lut_offset = vreg(fa[3])
        .and_then(|r| read(fma, r))
        .ok_or("the HDR join: the coordinate's offset")?;
    // The ungraded picture: the adds of 0.003105..., as they come: red, blue, green.
    let mut adds: Vec<Value> = Vec::new();
    for (_, _, inst, t) in &all {
        let a = operands(t);
        if t.starts_with("v_add_f32 ") && a.len() == 3 && a[1] == "lit(0x3b4b7e21)" {
            adds.push(
                vreg(a[2])
                    .and_then(|r| read(inst, r))
                    .ok_or("the HDR join: an ungraded value that is no register")?,
            );
        }
    }
    let [red, blue, green] = adds[..] else {
        return Err("the HDR join: not three ungraded values");
    };
    // The HDR flag: the dword at byte 12 of the constants whose view is loaded from +0x500.
    let view = all
        .iter()
        .find_map(|(_, _, _, t)| {
            (t.starts_with("s_load_dwordx4 ") && t.ends_with(", 0x000500"))
                .then(|| operands(t)[0].to_string())
        })
        .ok_or("the HDR join: the constants at +0x500 are not loaded")?;
    let hdr_flag = all
        .iter()
        .find_map(|(b, i, _, t)| {
            let a = operands(t);
            (t.starts_with("s_buffer_load_dword ")
                && a.len() == 3
                && a[1] == view
                && a[2] == "0x00000c")
                .then_some((*b, *i))
        })
        .ok_or("the HDR join: the composite does not read its HDR flag")?;
    Ok(Site {
        sample: sample.machine.offset,
        ungraded: [red, green, blue],
        grade_log: [scaled[0], scaled[1], scaled[2]],
        lut_scale,
        lut_offset,
        hdr_flag,
    })
}

/// What a joined program's cache key takes: the function's text.
pub(super) fn digest() -> [u8; 32] {
    *blake3::hash(super::join::HDR.as_bytes()).as_bytes()
}
