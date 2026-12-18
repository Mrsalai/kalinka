//! The title's texture archives (`.ttpf`): where each texture's blocks lie
//! and what they hold, read from the archive alone.
//!
//! The title addresses a position in the unpacked archive; the table turns
//! it into packed blocks (`04FFD520`). The records after it describe the
//! textures (`03BDD340`, and `051FB680`, which makes a class of a record).

use crate::texture::{Dimension, Layout, Swizzle, Texture, TextureDesc, format};

/// A packed block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
    /// Where its packed bytes lie in the file, and how many.
    pub at: u64,
    pub packed: u32,
    /// Its place in the unpacked archive, and its unpacked bytes.
    pub position: u64,
    pub size: u32,
    /// The storage request's decoding bits: 1 zlib, 2-14 BCPack's format.
    pub options: u32,
}

/// How a texture's bytes lie in the archive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Storage {
    /// Filled in place: per entry, from the smallest levels on, each
    /// slice's tiles of that entry.
    Levels,
    /// Per entry a complete image of the levels from it on, every slice.
    Images,
    /// One image of the whole texture, which every entry's end cuts.
    Prefixes,
}

/// The levels of one entry and slice, in the texture's unpacked bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub entry: u32,
    pub slice: u32,
    pub levels: std::ops::Range<u32>,
    /// Their layout in [`Placed::layouts`], and the level it starts at.
    pub layout: usize,
    pub first: u32,
    /// Where the layout's slice would start (before the texture's bytes,
    /// where only a part of it is stored).
    pub image: i64,
    /// The bytes the part lies in.
    pub from: u64,
    pub to: u64,
}

#[derive(Clone, Debug)]
pub struct Placed {
    pub layouts: Vec<Layout>,
    pub parts: Vec<Part>,
    /// The stretches read together, in the archive's order.
    pub regions: Vec<(u64, u64)>,
}

impl Placed {
    /// Where level `level` of `part` lies: its bytes' start and end.
    pub fn level(&self, part: &Part, level: u32) -> (i64, i64) {
        let l = &self.layouts[part.layout];
        let m = &l.mips[(level - part.first) as usize];
        let len = match m.tail {
            Some(_) => l.alignment,
            None if l.desc.dimension == Dimension::Tex3d => l.size - m.offset,
            None => u64::from(m.pitch) * u64::from(m.rows) * u64::from(l.desc.element_bytes),
        };
        let at = part.image + m.offset as i64;
        (at, at + len as i64)
    }
}

/// Unpacked sizes a record's 5-bit numbers stand for (`065352F0`).
const ENTRY_BYTES: [u64; 32] = [
    0, 0x1000, 0x2000, 0x3000, 0x4000, 0x5000, 0x6000, 0x7000, 0x8000, 0xB000, 0xC000, 0x10000, 0x18000, 0x20000,
    0x30000, 0x40000, 0x80000, 0x100000, 0x200000, 0x400000, 0x16000, 0x12000, 0x50000, 0x60000, 0x90000, 0xC0000,
    0x110000, 0x180000, 0x210000, 0, 0, 0,
];

/// A texture's record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Record {
    pub words: [u32; 4],
}

impl Record {
    pub fn width(&self) -> u32 {
        (self.words[0] & 0x3FFF) + 1
    }
    pub fn height(&self) -> u32 {
        ((self.words[0] >> 14) & 0x3FFF) + 1
    }
    /// The smaller levels read together, and one entry for them.
    fn tail_levels(&self) -> u32 {
        self.words[0] >> 28
    }
    /// Levels with an entry each.
    fn own_levels(&self) -> u32 {
        self.words[1] & 7
    }
    pub fn mips(&self) -> u32 {
        self.tail_levels() + self.own_levels()
    }
    /// How many blocks the title reads the texture in.
    pub fn entries(&self) -> u32 {
        self.own_levels() + u32::from(self.tail_levels() != 0)
    }
    /// Levels in block `entry`: each of the larger ones alone, then the rest.
    pub fn levels_of(&self, entry: u32) -> std::ops::Range<u32> {
        if entry < self.own_levels() { entry..entry + 1 } else { self.own_levels()..self.mips() }
    }
    pub fn format(&self) -> u32 {
        (self.words[1] >> 3) & 0x7F
    }
    /// Slices of an array or a cube, depth of a volume.
    pub fn depth(&self) -> u32 {
        ((self.words[1] >> 10) & 0x7FF) + 1
    }
    pub fn dimension(&self) -> Dimension {
        match (self.words[1] >> 21) & 3 {
            0 => Dimension::Tex1d,
            3 => Dimension::Tex3d,
            _ => Dimension::Tex2d,
        }
    }
    /// The finest levels whose sets the title reads whole.
    pub fn whole_sets(&self) -> u32 {
        (self.words[1] >> 24) & 7
    }
    pub fn position(&self) -> u64 {
        u64::from(self.words[2] & 0x1F_FFFF) << 12
    }
    /// How the texture's bytes lie in the archive.
    pub fn storage(&self) -> Storage {
        if self.words[3] & 0x18_0000 == 0 && self.whole_sets() == 0 {
            Storage::Levels
        } else if self.words[1] & 0x800_0000 != 0 {
            Storage::Images
        } else {
            Storage::Prefixes
        }
    }
    /// The unpacked bytes of block `entry` of a prefix texture, all slices.
    fn entry_bytes(&self, entry: u32) -> u64 {
        let w = (u64::from(self.words[3]) << 32) | u64::from(self.words[2]);
        // (The first index is the smallest levels'.)
        let i = self.entries() - 1 - entry;
        if i < 4 { ENTRY_BYTES[(w >> (21 + 5 * i)) as usize & 31] } else { 0 }
    }
    /// Every level and slice of the texture: where its tiled bytes lie. The
    /// parts of one entry and slice follow each other, finest level first.
    /// `None` for a form the title does not use.
    pub fn parts(&self) -> Option<Placed> {
        let storage = self.storage();
        let full = self.layout(0)?;
        // (A volume is one slice: the library counts its blocks' depths.)
        let volume = self.dimension() == Dimension::Tex3d;
        let (entries, slices) = (self.entries(), if volume { 1 } else { u64::from(full.slices) });
        let mut layouts = vec![full];
        let mut parts = Vec::new();
        let mut regions = Vec::new();
        let page = |v: u64| v.next_multiple_of(4096);
        match storage {
            Storage::Levels => {
                let l = &layouts[0];
                for entry in (0..entries).rev() {
                    let levels = self.levels_of(entry);
                    let start = if levels.end == self.mips() { 0 } else { l.mips[levels.start as usize].offset };
                    let end = if entry == 0 { l.slice_size } else { l.mips[entry as usize - 1].offset };
                    let len = end.checked_sub(start)?;
                    for slice in 0..slices {
                        let at = slices * start + slice * len;
                        regions.push((at, len));
                        parts.push(Part { entry, slice: slice as u32, levels: levels.clone(), layout: 0, first: 0, image: at as i64 - start as i64, from: at, to: at + len });
                    }
                }
            }
            Storage::Images => {
                if self.whole_sets() != entries {
                    return None;
                }
                let mut at = 0;
                for entry in (0..entries).rev() {
                    let first = self.levels_of(entry).start;
                    let l = self.layout(first)?;
                    // (Rounded up to a size the records can name.)
                    let len = self.entry_bytes(entry);
                    if len < l.size {
                        return None;
                    }
                    regions.push((at, len));
                    for slice in 0..slices {
                        let image = at + slice * l.slice_size;
                        // Each image holds every level from `first` on: the
                        // smaller ones are taken from the smaller images.
                        parts.push(Part { entry, slice: slice as u32, levels: self.levels_of(entry), layout: layouts.len(), first, image: image as i64, from: at, to: at + len });
                    }
                    layouts.push(l);
                    at += len;
                }
            }
            Storage::Prefixes => {
                if slices != 1 && entries != 1 {
                    return None;
                }
                let mut at = 0;
                for entry in (0..entries).rev() {
                    let len = if entries == 1 { page(layouts[0].size) } else { self.entry_bytes(entry) };
                    regions.push((at, len));
                    for slice in 0..slices {
                        let image = slice * layouts[0].slice_size;
                        parts.push(Part { entry, slice: slice as u32, levels: self.levels_of(entry), layout: 0, first: 0, image: image as i64, from: at, to: at + len });
                    }
                    at += len;
                }
            }
        }
        Some(Placed { layouts, parts, regions })
    }
    /// As the title describes it to the console (`04ECC940`): tile mode 10
    /// for a texture whose levels are filled in place, else 5.
    pub fn desc(&self) -> TextureDesc {
        TextureDesc {
            dimension: self.dimension(),
            width: self.width(),
            height: self.height(),
            depth_or_array: self.depth(),
            mips: self.mips(),
            format: self.format(),
            samples: 1,
            swizzle: if self.storage() == Storage::Levels { Swizzle::SW_64KB_D } else { Swizzle::SW_4KB_S },
        }
    }
    /// The console's layout of the levels from `first` on.
    pub fn layout(&self, first: u32) -> Option<Layout> {
        let mut d = self.desc();
        if format(d.format)?.block == 4 {
            d.width = d.width.next_multiple_of(4);
            d.height = d.height.next_multiple_of(4);
        }
        d.width = (d.width >> first).max(1);
        d.height = (d.height >> first).max(1);
        d.mips = d.mips.checked_sub(first).filter(|&m| m != 0)?;
        Some(Texture::new(&d).ok()?.planes.swap_remove(0).layout)
    }
}

/// An archive's table and records.
#[derive(Clone, Debug, Default)]
pub struct Archive {
    /// In the order of their positions.
    pub blocks: Vec<Block>,
    /// In the file's order: a texture's index is its place here.
    pub records: Vec<Record>,
    /// Bytes of the unpacked archive.
    pub size: u64,
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

impl Archive {
    /// Reads an archive of `len` bytes through `read(position, bytes)`.
    pub fn read(len: u64, mut read: impl FnMut(u64, &mut [u8]) -> std::io::Result<()>) -> std::io::Result<Archive> {
        let bad = |why: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, why.to_owned());
        let mut head = [0u8; 24];
        read(0, &mut head)?;
        if &head[..4] != b"RDS5" {
            return Err(bad("not a texture archive"));
        }
        let word = |b: &[u8], at| u32_at(b, at).ok_or_else(|| bad("a short table"));
        // (The entries end with one for the archive's end, and the count is
        // one more than that.)
        let count = word(&head, 4)?.saturating_sub(1) as usize;
        let size = (u64::from(word(&head, 12)? & 0xFF_FFFF) << 32) | u64::from(word(&head, 8)?);
        let table = 24 + 8 * count as u64;
        if table + 16 > len {
            return Err(bad("a table past the end"));
        }
        let mut bytes = vec![0u8; 8 * count];
        read(24, &mut bytes)?;
        let raw: Vec<u64> =
            bytes.chunks_exact(8).map(|c| u64::from_le_bytes(c.try_into().unwrap_or_default())).collect();
        let (at, position) = (|e: u64| (e & 0xFF_FFFF) << 8, |e: u64| ((e >> 30) & 0x3F_FFFF) << 12);
        if raw.last().is_none_or(|&e| position(e) != size || at(e) > len) {
            return Err(bad("the table does not end at the archive's end"));
        }
        let mut blocks = Vec::with_capacity(count);
        for pair in raw.windows(2) {
            let (e, next_at, next_position) = (pair[0], at(pair[1]), position(pair[1]));
            let options = ((e >> 29) & 1 | ((e >> 26) & 7) << 1) as u32;
            let unpacked = next_position.checked_sub(position(e)).filter(|&s| s != 0 && s <= 1 << 30);
            let packed = next_at.checked_sub(at(e)).and_then(|s| s.checked_sub(if options == 0 { 0 } else { e >> 52 }));
            let (Some(unpacked), Some(packed)) = (unpacked, packed.filter(|&p| p != 0 && p <= 1 << 30)) else {
                return Err(bad("blocks out of order"));
            };
            blocks.push(Block { at: at(e), packed: packed as u32, position: position(e), size: unpacked as u32, options });
        }
        let records_at = table.next_multiple_of(256);
        let mut head = [0u8; 16];
        read(records_at, &mut head)?;
        if &head[..4] != b"ETPF" {
            return Err(bad("no texture records"));
        }
        let count = word(&head, 8)? as usize;
        if records_at + 16 + 16 * count as u64 > len {
            return Err(bad("records past the end"));
        }
        let mut bytes = vec![0u8; 16 * count];
        read(records_at + 16, &mut bytes)?;
        let records = bytes
            .chunks_exact(16)
            .map(|c| Record { words: std::array::from_fn(|i| u32_at(c, 4 * i).unwrap_or_default()) })
            .collect();
        Ok(Archive { blocks, records, size })
    }

    /// The blocks in `[from, to)` of the unpacked archive.
    pub fn blocks_in(&self, from: u64, to: u64) -> &[Block] {
        let a = self.blocks.partition_point(|b| b.position < from);
        let b = self.blocks.partition_point(|b| b.position < to);
        &self.blocks[a..b.max(a)]
    }
}
