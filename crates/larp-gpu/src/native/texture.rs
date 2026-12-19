//! The engine's textures: what its own objects say of them, and which can be
//! made for D3D12 from the start.
//!
//! # The texture object
//!
//! Filled by `00164DB0` (which calls `00320090` for the part it shares with
//! buffers), read by the creation `0193DE10`. Offsets, and the instruction that
//! shows each:
//!
//! | At | What | Shown by |
//! |---|---|---|
//! | +0x08 | Number of elements; with the low 12 bits of +0x0C the bytes | `00320090`; `003250EB imul ebx, [rsi+8]` |
//! | +0x0E | What it is bound as: 8 read by shaders, 0x20 target, 0x40 depth, 0x80 written by shaders, 0x200 read back | `0193DE21`; bits 5 to 7 are D3D12's flags (`00C4B0DE bextr`) |
//! | +0x10 | Bits 0-1 the CPU's kind of memory, bit 2 it owns its memory, bits 3-4 the CPU locks it (1) or reads it back (2), bits 7-12 the kind of object (0x980: a texture) | `00320090`; `0193DE87`, `0193E230`, `0193E274`; `0131A275` |
//! | +0x12 | Its number, from 1, in the engine's table of stated layouts (`14A943AC0`), 0 none | `0048D828`; `0193DEAC` |
//! | +0x18 | Memory it was given and has no resource object for, else 0 | `0193DE48`, `0193E01A` |
//! | +0x20 | The resource object | `0193E286` (the out pointer of the device's call) |
//! | +0x28 | Its view of every level, if shaders read it | `00325152`, `0034C063` |
//! | +0x30 | A chain of attributes, the kind in the low 3 bits. Kind 2: memory shared by the passes of a frame, +0x11 whose (0xFF: its own) | `0193E02F` to `0193E050`, `0193E1EC` |
//! | +0x38 | The description, 14 bytes ([`Shape`]) | `0193DEA2`, `00C4B092` on |
//! | +0x46 | References | `04FB0389` |
//! | +0x4B | A second format its views may have | `0501F81A` |
//! | +0x4C | How its channels are swizzled for views | `00164E4A` |
//!
//! The value a target is cleared to lies behind its layouts in the engine's
//! table (`0193E0BE`; four floats, or a depth and a stencil).
//!
//! # What a creation is given
//!
//! `0193DE10(texture, given)`; `given` may be null. +0 the bytes to begin with
//! (`0193DEE2`, `0193E259`), +0x10 memory to lie in and +0x18 its size
//! (`0193DE30`, `0193DE39`), +0x20 not 0: +0x10 is a finished resource
//! (`0193DE4C`).
//!
//! # Who reads the resource and the address afterwards
//!
//! - The resource (+0x20): every view maker (`crate::native::view`), copies
//!   (`004F4276`, `004F42FF`), the lock (`05121690`) and the release
//!   (`04FB0479`). Clears (`050A62A5`) take the target view's descriptor and the
//!   value behind the layouts. (The engine's record of barriers, `04DBD6C0`,
//!   was not followed down to its load.)
//! - The address, always through `04ECC8F0`, which asks the resource for it:
//!   - `0501F530`, `04ECC510`: views of a texture without a resource, and views
//!     in the second format (+0x4B);
//!   - `004F4210`, `05454CA0`, `04FB0460`: to give the memory back, which ends
//!     in `001086B0` for every path;
//!   - `057C10C0`: a smaller target made in the memory of a larger one;
//!   - `056F7FC0`: a resource for a texture that has none;
//!   - `00979650`: the target of a readback, which the CPU reads.
//!
//! So for a texture only the card uses, the address is a name: it is compared
//! and given back, and nothing is read there.
//!
//! # Rules by class
//!
//! In the order they are asked ([`way`]):
//!
//! | Class | Rule |
//! |---|---|
//! | Swap chain images (+0x20 of `given`; bit 3 of the description's byte 12) | A finished resource is handed over, or a committed one made with the list of formats. Stay: the present path owns them |
//! | Textures loaded from disk, and those in memory of another (`given` +0x10) | Contents or sharing come with the memory. Loaded ones have a handle (`crate::mips`). The shared memory of a frame's passes is given so (`02473E20`) and lies in one heap (`crate::poolheap`) |
//! | Textures with bytes to begin with (`given` +0) | The engine tiles them into the memory. Stay until that upload is ours |
//! | Attribute kind 2 | Shares memory with other passes' textures. Stay with `crate::poolheap`, which keeps the engine's sharing |
//! | Locked or read back by the CPU (bits 3-4 of +0x10) | The CPU has a pointer to the texels. Stay |
//! | Tiled by the engine itself, or in rows (bytes 12 and 8) | As the last |
//! | Only read by shaders | Rewritten by the CPU (created by `0034BEB0`) or filled by a copy: the bytes come from the memory at the engine's events (`crate::texevents`). Stay: the writer needs a place to write to |
//! | Depth | May own a reservation of its own, freed by address (`04FB04DD`), and has a colour twin here. Stay for now |
//! | The rest: targets and textures shaders write, volumes among them | **Native** |

/// What a texture is bound as (+0x0E).
const TARGET: u16 = 0x20;
const DEPTH: u16 = 0x40;
const WRITTEN: u16 = 0x80;
const READ: u16 = 8;

/// The engine's description of a texture, at +0x38 of its object.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Shape(pub [u8; 14]);

impl Shape {
    fn word(&self, at: usize) -> u16 {
        u16::from_le_bytes([self.0[at], self.0[at + 1]])
    }
    pub fn width(&self) -> u16 {
        self.word(0)
    }
    pub fn height(&self) -> u16 {
        self.word(2)
    }
    /// Slices, or the depth of a volume.
    pub fn layers(&self) -> u16 {
        self.word(4)
    }
    /// 0 one dimension, 1 two, 2 a cube, 3 a volume.
    pub fn kind(&self) -> u8 {
        self.0[6]
    }
    pub fn format(&self) -> u8 {
        self.0[7]
    }
    /// 0: in rows; 0xFF: the engine chooses.
    pub fn tiling(&self) -> u8 {
        self.0[8]
    }
    pub fn samples(&self) -> u8 {
        self.0[9]
    }
    pub fn levels(&self) -> u8 {
        self.0[10]
    }
}

/// Dwords of the description ([`describe`]).
pub const WORDS: usize = 14;

/// The resource description the engine gives the device for `shape`, bound as
/// `bind`: what `00C4B030(out, shape, 0, bind, 0)` writes, its first 56 bytes.
pub fn describe(shape: &Shape, bind: u16) -> [u32; WORDS] {
    /// `61EDB14`: the power of two of samples, by the engine's number less 1.
    const SAMPLES: [u32; 17] = [1, 2, 3, 4, 0, 0, 1, 1, 2, 0, 1, 2, 3, 1, 2, 3, 4];
    const ROWS: u32 = 0x100;
    let format = u32::from(shape.format());
    let of_depth = matches!(format, 0x14 | 0x28 | 0x37 | 0x76);
    let planes = matches!(format, 0x14 | 0x76);
    let bit = |byte: usize, bit: u8| shape.0[byte] & bit != 0;

    let (mut width, mut height) = (u32::from(shape.width()), u32::from(shape.height()));
    let (dimension, samples) = match shape.kind() {
        0 => {
            height = 1;
            (2, 1)
        }
        3 => (4, 1),
        _ => (3, 1 << SAMPLES.get(usize::from(shape.samples().wrapping_sub(1))).copied().unwrap_or(0)),
    };

    let mut flags = u32::from(bind) >> 5 & 7;
    if bit(13, 1) {
        flags |= 0x40_0000;
    }
    if bit(13, 2) {
        flags |= 0x80_0000;
    }
    if of_depth {
        if !bit(11, 1) && !(planes && bit(12, 1)) {
            flags |= 0x8030_0000;
        } else if !bit(11, 1) {
            flags |= 0x10_0000;
        } else if planes && !bit(12, 1) {
            flags |= 0x400_0000;
        }
    } else if !bit(13, 1) && !bit(11, 1) && shape.samples().wrapping_sub(1) >= 13 {
        flags |= 0x30_0000;
    }

    // Blocks of 4 by 4.
    if matches!(format, 0x46..=0x54 | 0x5E..=0x63 | 0x79..=0x7C) {
        (width, height) = (width.next_multiple_of(4), height.next_multiple_of(4));
    }
    // A depth format shaders read has the typeless one of its family.
    let format = match format {
        0x37 | 0x14 if bind & READ != 0 => format - if format == 0x37 { 2 } else { 1 },
        0x28 if bind & READ != 0 => 0x27,
        _ => format,
    };
    let mut layout = 0;
    if shape.tiling() == 0 {
        layout = ROWS;
        if bind & TARGET != 0 {
            flags = flags & 0xFF2F_FFFF | 0x10_0000;
        }
    } else if bind & 0xE0 == WRITTEN && shape.tiling() == 0xFF && shape.kind() == 1 {
        layout = 0x102;
    }

    let mut out = [0; WORDS];
    out[0] = dimension;
    out[4] = width;
    out[6] = height;
    out[7] = u32::from(shape.layers()) | u32::from(shape.levels()) << 16;
    out[8] = format;
    out[9] = samples;
    out[11] = layout;
    out[12] = flags;
    out
}

/// What the engine's creation is asked for.
#[derive(Clone, Copy, Debug)]
pub struct Asked {
    pub bind: u16,
    pub mem_flags: u16,
    pub shape: Shape,
    /// The chain of attributes has one of kind 2.
    pub shares: bool,
    /// Of what the creation is given: bytes, memory, a finished resource.
    pub bytes: bool,
    pub memory: bool,
    pub finished: bool,
}

/// Why a texture is made as before.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Why {
    Presented,
    Given,
    Filled,
    Shared,
    Locked,
    EngineTiled,
    InRows,
    OnlyRead,
    Depth,
}

impl Why {
    pub fn name(self) -> &'static str {
        match self {
            Why::Presented => "a swap chain's",
            Why::Given => "in memory it is given",
            Why::Filled => "begins with bytes",
            Why::Shared => "shares memory between passes",
            Why::Locked => "the CPU locks or reads it",
            Why::EngineTiled => "tiled by the engine",
            Why::InRows => "in rows",
            Why::OnlyRead => "only read by shaders",
            Why::Depth => "depth",
        }
    }
}

/// Whether a texture can be made natively (the module's table of rules).
pub fn way(a: &Asked) -> Result<(), Why> {
    let byte = |at: usize, bit: u8| a.shape.0[at] & bit != 0;
    let rules = [
        (a.finished || byte(12, 8), Why::Presented),
        (a.memory, Why::Given),
        (a.bytes, Why::Filled),
        (a.shares, Why::Shared),
        (a.mem_flags & 0x18 != 0, Why::Locked),
        (byte(12, 0x10), Why::EngineTiled),
        (a.shape.tiling() == 0, Why::InRows),
        (a.bind & (TARGET | DEPTH | WRITTEN) == 0, Why::OnlyRead),
        (a.bind & DEPTH != 0, Why::Depth),
    ];
    rules.iter().find(|r| r.0).map_or(Ok(()), |r| Err(r.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(size: [u16; 3], kind: u8, format: u8, tiling: u8, samples: u8, levels: u8, flags: [u8; 3]) -> Shape {
        let mut s = [0; 14];
        for (i, v) in size.iter().enumerate() {
            s[2 * i..2 * i + 2].copy_from_slice(&v.to_le_bytes());
        }
        s[6..14].copy_from_slice(&[kind, format, tiling, samples, levels, flags[0], flags[1], flags[2]]);
        Shape(s)
    }

    /// Dimension, size, depth and levels, format, samples, layout, flags.
    fn fields(w: [u32; WORDS]) -> [u32; 8] {
        assert_eq!([w[1], w[2], w[3], w[5], w[10], w[13]], [0; 6]);
        [w[0], w[4], w[6], w[7], w[8], w[9], w[11], w[12]]
    }

    /// Worked out by hand along the instructions of `00C4B030`.
    #[test]
    fn a_description_is_the_engines() {
        let target = shape([1920, 1080, 1], 1, 10, 0xFF, 1, 1, [0; 3]);
        assert_eq!(fields(describe(&target, 0x28)), [3, 1920, 1080, 0x1_0001, 10, 2, 0, 1]);
        assert_eq!(fields(describe(&target, 0x88)), [3, 1920, 1080, 0x1_0001, 10, 2, 0x102, 4]);
        let single = shape([1920, 1080, 1], 1, 10, 0xFF, 0, 1, [0; 3]);
        assert_eq!(fields(describe(&single, 0xA8)), [3, 1920, 1080, 0x1_0001, 10, 1, 0, 0x30_0005]);
        let asked = shape([1920, 1080, 1], 1, 10, 0xFF, 0, 1, [1, 0, 0]);
        assert_eq!(fields(describe(&asked, 0xA8))[7], 5, "compression as it comes");
        let rows = shape([64, 64, 1], 1, 28, 0, 0, 1, [0; 3]);
        assert_eq!(fields(describe(&rows, 0x28)), [3, 64, 64, 0x1_0001, 28, 1, 0x100, 0x30_0001]);
        let volume = shape([160, 90, 64], 3, 10, 0xFF, 3, 1, [1, 0, 0]);
        assert_eq!(fields(describe(&volume, 0x88)), [4, 160, 90, 0x1_0040, 10, 1, 0, 4]);
        let line = shape([256, 7, 2], 0, 10, 0xFF, 0, 1, [1, 0, 0]);
        assert_eq!(fields(describe(&line, 8)), [2, 256, 1, 0x1_0002, 10, 1, 0, 0]);
        let blocks = shape([130, 61, 1], 1, 98, 0xFF, 1, 8, [0; 3]);
        assert_eq!(fields(describe(&blocks, 8))[1..3], [132, 64]);
    }

    #[test]
    fn a_depth_texture_has_the_engines_flags_and_family() {
        let depth = |f, b, c| shape([8, 8, 1], 1, f, 0xFF, 0, 1, [b, c, 0]);
        let of = |s: Shape, bind| (describe(&s, bind)[8], describe(&s, bind)[12]);
        assert_eq!(of(depth(0x28, 0, 0), 0x40), (0x28, 0x8030_0002));
        assert_eq!(of(depth(0x28, 0, 0), 0x48), (0x27, 0x8030_0002));
        assert_eq!(of(depth(0x28, 1, 0), 0x48), (0x27, 2));
        assert_eq!(of(depth(0x14, 1, 0), 0x48), (0x13, 0x400_0002));
        assert_eq!(of(depth(0x14, 1, 1), 0x48), (0x13, 2));
        assert_eq!(of(depth(0x14, 0, 1), 0x48), (0x13, 0x10_0002));
        assert_eq!(of(depth(0x37, 0, 1), 0x48), (0x35, 0x8030_0002));
    }

    #[test]
    fn only_what_the_card_alone_uses_is_native() {
        let plain = Asked {
            bind: 0x28,
            mem_flags: 0x981,
            shape: shape([64, 64, 1], 1, 10, 0xFF, 1, 1, [0; 3]),
            shares: false,
            bytes: false,
            memory: false,
            finished: false,
        };
        assert_eq!(way(&plain), Ok(()));
        assert_eq!(way(&Asked { bind: 0x88, ..plain }), Ok(()));
        assert_eq!(way(&Asked { bind: 8, ..plain }), Err(Why::OnlyRead));
        assert_eq!(way(&Asked { bind: 0x48, ..plain }), Err(Why::Depth));
        assert_eq!(way(&Asked { bind: 0xC8, ..plain }), Err(Why::Depth));
        for bits in [8, 0x10] {
            assert_eq!(way(&Asked { mem_flags: 0x981 | bits, ..plain }), Err(Why::Locked));
        }
        assert_eq!(way(&Asked { shares: true, ..plain }), Err(Why::Shared));
        assert_eq!(way(&Asked { bytes: true, ..plain }), Err(Why::Filled));
        assert_eq!(way(&Asked { memory: true, ..plain }), Err(Why::Given));
        assert_eq!(way(&Asked { finished: true, memory: true, ..plain }), Err(Why::Presented));
        let with = |at: usize, value: u8| {
            let mut s = plain.shape;
            s.0[at] = value;
            way(&Asked { shape: s, ..plain })
        };
        assert_eq!(with(12, 8), Err(Why::Presented));
        assert_eq!(with(12, 0x10), Err(Why::EngineTiled));
        assert_eq!(with(8, 0), Err(Why::InRows));
        assert_eq!(with(6, 3), Ok(()), "a volume is as good");
    }
}
