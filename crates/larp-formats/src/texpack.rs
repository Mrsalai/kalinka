//! Packs of untiled textures, made once from the title's archives
//! ([`crate::ttpf`]) for DirectStorage: a unit holds the levels the title
//! reads together of one slice, laid out as D3D12's
//! `GetCopyableFootprints` gives them, compressed on its own. A request can
//! then name the unit as its source and those levels of the texture as its
//! destination.
//!
//! The file: a header, the units' packed bytes, then the index (the
//! textures by their position in the unpacked archive, then the units).

use crate::texture::{Dimension, Error, format};
use crate::ttpf::{Part, Placed, Record};

const MAGIC: [u8; 8] = *b"VODKATXP";
/// Raised when the packs' contents change.
pub const FORMAT: u32 = 1;
pub const HEADER: usize = 128;
const TEXTURE: usize = 24;
/// A unit's most unpacked bytes: what DirectStorage unpacks in one request
/// with the loader's staging memory. (The largest made is 16 MiB.)
pub const MOST: u32 = 128 << 20;
const UNIT: usize = 24;

/// One level's place in a unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Level {
    pub offset: u64,
    pub row_pitch: u32,
    pub rows: u32,
    pub depth: u32,
    pub row_bytes: u32,
}

/// The places of `levels` and their bytes together, as
/// `GetCopyableFootprints` counts them: rows a multiple of 256 bytes
/// apart, each level at a multiple of 512, the last row not padded.
pub fn places(record: &Record, levels: std::ops::Range<u32>) -> Option<(Vec<Level>, u64)> {
    let f = format(record.format())?;
    let round = |v: u32| v.next_multiple_of(f.block);
    let (width, height) = (round(record.width()), round(record.height()));
    let volume = record.dimension() == Dimension::Tex3d;
    let mut end = 0u64;
    let mut out = Vec::with_capacity(levels.len());
    for level in levels {
        let offset = end.next_multiple_of(512);
        let row_bytes = (width >> level).max(1).div_ceil(f.block) * f.bytes;
        let rows = (height >> level).max(1).div_ceil(f.block);
        let depth = if volume { (record.depth() >> level).max(1) } else { 1 };
        let row_pitch = row_bytes.next_multiple_of(256);
        end = offset + u64::from(row_pitch) * (u64::from(rows) * u64::from(depth) - 1) + u64::from(row_bytes);
        out.push(Level { offset, row_pitch, rows, depth, row_bytes });
    }
    Some((out, end))
}

/// Writes the levels of `part` into `out` as [`places`] lays them out, from
/// the texture's unpacked bytes.
pub fn untile(record: &Record, placed: &Placed, part: &Part, texture: &[u8], out: &mut Vec<u8>) -> Result<(), Error> {
    let (levels, size) = places(record, part.levels.clone()).ok_or(Error::Unsupported)?;
    out.clear();
    out.resize(usize::try_from(size).map_err(|_| Error::Invalid)?, 0);
    let flat;
    let mut layout = placed.layouts.get(part.layout).ok_or(Error::Invalid)?;
    if layout.slices > 1 && layout.desc.dimension != Dimension::Tex3d {
        // One slice's layout: the part says where its slice starts.
        let mut one = *record;
        one.words[1] &= !(0x7FF << 10);
        flat = one.layout(part.first).ok_or(Error::Unsupported)?;
        layout = &flat;
    }
    let image = usize::try_from(part.image).map_err(|_| Error::Invalid)?;
    let tiled = texture.get(image..).ok_or(Error::TooSmall)?;
    for (level, at) in part.levels.clone().zip(&levels) {
        let pitch = at.row_pitch as usize;
        let to = out.get_mut(at.offset as usize..).ok_or(Error::TooSmall)?;
        layout.detile(tiled, level - part.first, 0, to, pitch, pitch * at.rows as usize)?;
    }
    Ok(())
}

/// What a pack was made from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Source {
    pub len: u64,
    pub time: u64,
    /// Of the archive's table and records.
    pub hash: [u8; 32],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unit {
    pub at: u64,
    pub packed: u32,
    pub size: u32,
    /// CRC-32 of the unpacked bytes.
    pub crc: u32,
    pub entry: u8,
    pub slice: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Texture {
    pub record: Record,
    pub first: u32,
    /// 0: not packed, the archive is read for it.
    pub units: u32,
}

/// A pack's index.
#[derive(Clone, Debug, Default)]
pub struct Pack {
    pub source: Source,
    /// By position in the unpacked archive.
    pub textures: Vec<Texture>,
    pub units: Vec<Unit>,
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}
fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

impl Pack {
    /// The index, and the header that names it, for a pack whose units end
    /// at `data_end`. The header is written last.
    pub fn encode(&self, data_end: u64, crc: impl Fn(&[u8]) -> u32) -> (Vec<u8>, [u8; HEADER]) {
        let mut index = Vec::with_capacity(self.textures.len() * TEXTURE + self.units.len() * UNIT);
        for t in &self.textures {
            t.record.words.iter().for_each(|w| index.extend_from_slice(&w.to_le_bytes()));
            index.extend_from_slice(&t.first.to_le_bytes());
            index.extend_from_slice(&t.units.to_le_bytes());
        }
        for u in &self.units {
            index.extend_from_slice(&u.at.to_le_bytes());
            for w in [u.packed, u.size, u.crc, u32::from(u.entry) | u32::from(u.slice) << 8] {
                index.extend_from_slice(&w.to_le_bytes());
            }
        }
        let mut h = [0u8; HEADER];
        h[..8].copy_from_slice(&MAGIC);
        h[8..12].copy_from_slice(&FORMAT.to_le_bytes());
        h[12..16].copy_from_slice(&(self.textures.len() as u32).to_le_bytes());
        h[16..20].copy_from_slice(&(self.units.len() as u32).to_le_bytes());
        h[20..24].copy_from_slice(&crc(&index).to_le_bytes());
        h[24..32].copy_from_slice(&self.source.len.to_le_bytes());
        h[32..40].copy_from_slice(&self.source.time.to_le_bytes());
        h[40..72].copy_from_slice(&self.source.hash);
        h[72..80].copy_from_slice(&data_end.to_le_bytes());
        h[80..88].copy_from_slice(&(data_end + index.len() as u64).to_le_bytes());
        let own = crc(&h[..124]);
        h[124..].copy_from_slice(&own.to_le_bytes());
        (index, h)
    }

    /// What a header says the pack was made from, if it is one of this
    /// format and the file has the length it names.
    pub fn source_of(h: &[u8], file_len: u64, crc: impl Fn(&[u8]) -> u32) -> Option<Source> {
        let whole = h.len() >= HEADER
            && h[..8] == MAGIC
            && u32_at(h, 8)? == FORMAT
            && u64_at(h, 80)? == file_len
            && u32_at(h, 124)? == crc(&h[..124]);
        whole.then_some(Source { len: u64_at(h, 24)?, time: u64_at(h, 32)?, hash: h[40..72].try_into().ok()? })
    }

    /// Where the index of a pack with the header `h` lies.
    pub fn index_of(h: &[u8]) -> Option<(u64, usize)> {
        let (from, to) = (u64_at(h, 72)?, u64_at(h, 80)?);
        Some((from, usize::try_from(to.checked_sub(from)?).ok()?))
    }

    pub fn decode(h: &[u8], index: &[u8], crc: impl Fn(&[u8]) -> u32) -> Option<Pack> {
        let (textures, units) = (u32_at(h, 12)? as usize, u32_at(h, 16)? as usize);
        if index.len() != textures * TEXTURE + units * UNIT || crc(index) != u32_at(h, 20)? {
            return None;
        }
        let (t, u) = index.split_at(textures * TEXTURE);
        let textures = t
            .chunks_exact(TEXTURE)
            .map(|c| {
                let words = [u32_at(c, 0)?, u32_at(c, 4)?, u32_at(c, 8)?, u32_at(c, 12)?];
                Some(Texture { record: Record { words }, first: u32_at(c, 16)?, units: u32_at(c, 20)? })
            })
            .collect::<Option<Vec<_>>>()?;
        let units = u
            .chunks_exact(UNIT)
            .map(|c| {
                let which = u32_at(c, 20)?;
                Some(Unit {
                    at: u64_at(c, 0)?,
                    packed: u32_at(c, 8)?,
                    size: u32_at(c, 12)?,
                    crc: u32_at(c, 16)?,
                    entry: which as u8,
                    slice: (which >> 8) as u16,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        // Every unit lies between the header and the index and is no larger
        // than a loader takes, and every texture's units are among them.
        let end = u64_at(h, 72)?;
        let inside = |u: &Unit| u.size <= MOST && u.at >= HEADER as u64 && u.at.checked_add(u64::from(u.packed)).is_some_and(|e| e <= end);
        let among = |t: &Texture| t.first.checked_add(t.units).is_some_and(|e| e as usize <= units.len());
        if !units.iter().all(inside) || !textures.iter().all(among) {
            return None;
        }
        let source = Source { len: u64_at(h, 24)?, time: u64_at(h, 32)?, hash: h.get(40..72)?.try_into().ok()? };
        Some(Pack { source, textures, units })
    }

    /// The texture whose unpacked bytes hold `position`.
    pub fn texture_at(&self, position: u64) -> Option<&Texture> {
        let after = self.textures.partition_point(|t| t.record.position() <= position);
        self.textures.get(after.checked_sub(1)?)
    }

    pub fn units_of(&self, texture: &Texture) -> &[Unit] {
        let first = texture.first as usize;
        self.units.get(first..first + texture.units as usize).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pack_comes_back_as_written_and_a_changed_byte_is_refused() {
        let crc = |b: &[u8]| b.iter().fold(7u32, |h, &x| (h ^ u32::from(x)).wrapping_mul(0x0100_0193));
        let record = |page| Record { words: [0x60FF_C3FF, 0x0020_031B, page, 0] };
        let pack = Pack {
            source: Source { len: 9, time: 8, hash: [3; 32] },
            textures: vec![
                Texture { record: record(1), first: 0, units: 1 },
                Texture { record: record(5), first: 1, units: 1 },
            ],
            units: vec![
                Unit { at: 128, packed: 10, size: 20, crc: 1, entry: 3, slice: 0 },
                Unit { at: 138, packed: 11, size: 21, crc: 2, entry: 0, slice: 300 },
            ],
        };
        let (mut index, h) = pack.encode(149, crc);
        let len = 149 + index.len() as u64;
        assert_eq!(Pack::source_of(&h, len, crc), Some(pack.source));
        assert_eq!(Pack::source_of(&h, len - 1, crc), None);
        assert_eq!(Pack::index_of(&h), Some((149, index.len())));
        let back = Pack::decode(&h, &index, crc).unwrap();
        assert_eq!((&back.textures, &back.units), (&pack.textures, &pack.units));
        assert!(back.texture_at(0xFFF).is_none());
        assert_eq!(back.texture_at(0x4FFF), Some(&pack.textures[0]));
        assert_eq!(back.units_of(back.texture_at(0x5000).unwrap()), &pack.units[1..]);
        index[30] ^= 1;
        assert!(Pack::decode(&h, &index, crc).is_none());
        // A unit outside the data or too large, or a texture's units past the
        // last one.
        for wrong in 0..5 {
            let mut pack = Pack { source: pack.source, textures: pack.textures.clone(), units: pack.units.clone() };
            match wrong {
                0 => pack.units[0].at = 64,
                1 => pack.units[1].packed = 12,
                2 => pack.units[1].at = u64::MAX - 3,
                3 => pack.units[0].size = MOST + 1,
                _ => pack.textures[1].units = 2,
            }
            let (index, h) = pack.encode(149, crc);
            assert!(Pack::decode(&h, &index, crc).is_none(), "{wrong}");
        }
    }

    /// Each form the title stores textures in, tiled here and untiled again.
    #[test]
    fn every_storage_form_is_untiled_level_by_level() {
        // In place and flat; in place with 3 slices; prefixes; one image a
        // level set with 6 faces. (Records of the title's archives.)
        for words in [
            [0x60FF_C3FF, 0x0020_031B, 0xA9E, 0],
            [0x607F_C1FF, 0x00A0_0A9A, 0x1B63, 0],
            [0x60FF_C3FF, 0x0220_0243, 0xA060_0737, 0x00B0_0106],
            [0x600F_C03F, 0x0A40_1711, 0x28C0_0570, 0],
        ] {
            let r = Record { words };
            let Some(p) = r.parts() else { panic!("no places for {words:x?}") };
            let mut texture = vec![0u8; p.regions.iter().map(|r| (r.0 + r.1) as usize).max().unwrap()];
            let mut want = Vec::new();
            for (n, part) in p.parts.iter().enumerate() {
                let (levels, size) = places(&r, part.levels.clone()).unwrap();
                let mut linear = vec![0u8; size as usize];
                for (k, l) in levels.iter().enumerate() {
                    for row in 0..l.rows as usize {
                        let at = l.offset as usize + row * l.row_pitch as usize;
                        for (x, b) in linear[at..at + l.row_bytes as usize].iter_mut().enumerate() {
                            *b = (x * 7 + row * 13 + k * 31 + n * 97 + x / 251) as u8;
                        }
                    }
                }
                let mut one = r;
                one.words[1] &= !(0x7FF << 10);
                let layout = one.layout(part.first).unwrap();
                for (level, l) in part.levels.clone().zip(&levels) {
                    let pitch = l.row_pitch as usize;
                    let tiled = &mut texture[part.image as usize..];
                    layout.tile(tiled, level - part.first, 0, &linear[l.offset as usize..], pitch, pitch * l.rows as usize).unwrap();
                }
                want.push(linear);
            }
            for (part, want) in p.parts.iter().zip(&want) {
                let mut out = Vec::new();
                untile(&r, &p, part, &texture, &mut out).unwrap();
                assert!(out == *want, "{words:x?} {part:?}");
            }
        }
    }
}
