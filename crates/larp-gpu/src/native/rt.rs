//! Ray tracing from the engine's own records (`LARP_NATIVE_RT=1|check`): what
//! the engine says of a structure's triangles and instances, as the PC takes
//! it, with no build description of the console's between the two.
//!
//! # The engine's path
//!
//! Offsets are of Series X 1.0.2.1; each names the instruction that shows it.
//!
//! **Row of a geometry**, 48 bytes. `04EE0430(row, geometry, opaque, formats)`
//! writes those of drawables, `05C0C3B0` those of the unit box and quad:
//!
//! | At | What | Shown by |
//! |---|---|---|
//! | +0, bit 0 | triangles, else boxes | `0007_5661` |
//! | +0, bit 1 | opaque: D3D12's flag 1 | `0007_5654` |
//! | +0, bit 2 | corners 0 and 2 change places (bit 15 of the console's stride). `0029_2F0F` sets it on the second of two rows with the same triangles | `0007_56E5` |
//! | +8 | vertex buffer, as the CPU has it | `0007_5744` |
//! | +0x10 | index buffer; for boxes a count (u32) and at +0x14 a stride | `0007_5711`, `0007_5698` |
//! | +0x18 | DXGI format of a position (u8) | `0007_56F5` |
//! | +0x19 | DXGI format of an index (u8): 57, 42, 0, or 53 for the packed form | `0007_56C0` |
//! | +0x1A | stride (u16, 15 bits) | `0007_56D5` |
//! | +0x1C, +0x20 | vertices, indices (u32 each) | `0007_56FF` |
//! | +0x24 | where in the vertex buffer the positions begin (u32) | `0007_573F` |
//! | +0x28 | null, or a matrix of four columns of four floats | `0007_5672`, `055A_CE30` |
//!
//! **Row of an instance**, 96 bytes, written by `04E93BD0` into a scene (+0x28
//! the rows, +0x24 their number, +0x20 the room):
//!
//! | At | What | Shown by |
//! |---|---|---|
//! | +0 | a matrix as above | `0007_583E` |
//! | +0x40 | 24 bits of number, 8 of mask | `0007_5843` |
//! | +0x48 | bits 0-23 the first material row; 24-58 the scenes it is in; 59-63 flags | `0007_5824`, `0007_5848` |
//! | +0x50 | the structure: the owner's +0x20, else its +0x18 | `04E9_3D2A` |
//!
//! The flags (`055A_CEB0`): 1 opaque, 2 not opaque, 4 both faces, 8 front is
//! counter-clockwise, 0x10 two bits that D3D12 has not.
//!
//! **Request** for a record: +0 the rows, +8 the buffer for a top level's
//! instances, +0x10 the number (26 bits) and above it: 26-27 the preference (0
//! build fast, 2 trace fast), 28 top level, 29 updates to come, 30 to be
//! compacted, 31 lives for a frame; +0x18 which scenes' instances are wanted;
//! +0x20 an earlier record to write over.
//!
//! **Record**, made by `0007_5480`, and by `00AC_FB80` for prebuilt structures
//! (always flags 0x14 and no sizes):
//!
//! | At | What | Shown by |
//! |---|---|---|
//! | +0, +8, +0x10 | bytes of the result, of scratch, of an update's scratch (0 unless asked for) | `0007_5976`, `0007_5994` |
//! | +0x18 | the number; bit 31: lives for a frame | `0007_5982` |
//! | +0x20 | a buffer the compacted size is read back from, or null | `0007_561A` |
//! | +0x28 | the console's 24 bytes: kind, flags, number, layout, descriptions | `0249_0390` |
//! | +0x40 | its 56 bytes a geometry, then 48 a transform | `0007_561E` |
//!
//! A record is not final when it is made. `04EE_1870(from, to)` copies one and
//! moves its pointers; `0503_CAA0` and `0503_CBF0` put another vertex or index
//! buffer into a geometry (skinned and card-filled ones). What is kept of the
//! rows has to follow all three.
//!
//! **Batch**: `0249_0110(holder, records, places, updates, number, scratch,
//! scratch bytes, bottom levels)`. Arrays of pointers, card addresses and
//! bytes; `updates` is not read for top levels (`0249_053A`). Each build takes
//! the scratch its record states, on 256 bytes, from where the one before ended
//! (`0249_0426`), and from the start again behind a barrier when the buffer is
//! used up (`0249_0278`). A build that may be compacted and is no update asks
//! for its compacted size (`0249_03C2`); the sizes go to one buffer (global
//! `075E_7628`) and from there to each record's +0x20 (`0249_073F`).
//! `00FE_4E50` is the same for a compute context.
//!
//! `0249_0A20(holder, sources, places, records, number)` unpacks prebuilt
//! structures, 16 a call, those whose console header says they are packed
//! (`0249_0AED`). `0249_08F0(holder, sources, places, sizes, number)` compacts, and does
//! not look at the sizes.
//!
//! **What the engine reads back**: the sizes of a record, before it allocates
//! (`04EE_2A00` asks for them with no record), and the compacted size two
//! frames on (`0007_5265`, `0051_AAB0`). The addresses are its own: it gives
//! the place, and nothing about the structure comes back.
//!
//! **Order** (`0326_0DB0`, one list): skinning, compaction, bottom levels,
//! unpacking, top levels. Each of the three functions ends in a barrier over
//! all unordered access (`0249_07A5`, `0249_081F`, `0249_09F7`, `0249_0C81`),
//! which is what orders a build against the traversals behind it.
//!
//! # The PC's side
//!
//! Checked against the DXR specification v1.52 of 2026-12-08
//! (<https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html>):
//!
//! - With legacy barriers, structures are ordered by UAV barriers alone, and
//!   their buffers never change state. `crate::rt` works that way. With
//!   enhanced barriers (v1.51, 2026-12-01) a barrier that names such a buffer
//!   may not have `COMMON` or a write other than the structure's own as its
//!   access after.
//! - Scratch lies on 256 bytes, in unordered access; what it held before and
//!   holds after means nothing. Sizes read back go outside structure buffers.
//! - An update keeps the count, the formats, the flags (but for
//!   `PERFORM_UPDATE`) and which transforms are null; its result takes the
//!   source's bytes. `crate::rt` builds anew where that does not hold.

use windows::Win32::Graphics::Direct3D12::D3D12_RAYTRACING_INSTANCE_DESC;

/// What an index buffer holds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Index {
    None,
    Short,
    Long,
    /// The engine's packed form (`crate::bvh::packed_indices`).
    Packed,
    /// A DXGI format none of these is.
    Other(u32),
}

impl Index {
    pub(crate) fn of(format: u32) -> Index {
        match format {
            0 => Index::None,
            57 => Index::Short,
            42 => Index::Long,
            53 => Index::Packed,
            other => Index::Other(other),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Transform {
    None,
    /// Three rows of four floats, as their bits.
    Rows([u32; 12]),
    /// The same in the title's memory, not read yet.
    At(u64),
}

/// A geometry of triangles.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Triangles {
    /// D3D12's geometry flags.
    pub flags: u32,
    pub transform: Transform,
    pub index: Index,
    /// DXGI's number; 16 is the engine's quantised position.
    pub vertex_format: u32,
    pub indices: u32,
    pub vertices: u32,
    pub index_buffer: u64,
    pub vertex_buffer: u64,
    pub stride: u32,
    /// Corners 0 and 2 of each triangle change places.
    pub swapped: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Geometry {
    Triangles(Triangles),
    /// Boxes, which `crate::rt` does not build.
    Boxes,
}

/// A row of a geometry, and one of an instance.
pub type Row = [u64; 6];
pub type InstanceRow = [u64; 12];

fn halves(v: u64) -> (u32, u32) {
    (v as u32, (v >> 32) as u32)
}

/// Four columns of four floats as three rows.
fn rows_of(columns: &[u64; 8]) -> [u32; 12] {
    let at = |i: usize| if i.is_multiple_of(2) { halves(columns[i / 2]).0 } else { halves(columns[i / 2]).1 };
    std::array::from_fn(|i| at(i % 4 * 4 + i / 4))
}

/// The geometry `row` describes. `address(buffer, offset)` is the card's
/// address of a byte of a buffer, `matrix` reads what the row points to.
pub fn geometry(row: &Row, address: impl Fn(u64, u32) -> u64, matrix: impl Fn(u64) -> [u64; 8]) -> Geometry {
    let (what, _) = halves(row[0]);
    if what & 1 == 0 {
        return Geometry::Boxes;
    }
    let (formats, vertices) = halves(row[3]);
    let (indices, begin) = halves(row[4]);
    Geometry::Triangles(Triangles {
        flags: what >> 1 & 1,
        transform: if row[5] == 0 { Transform::None } else { Transform::Rows(rows_of(&matrix(row[5]))) },
        index: Index::of(formats >> 8 & 0xFF),
        vertex_format: formats & 0xFF,
        indices,
        vertices,
        index_buffer: address(row[2], 0),
        vertex_buffer: address(row[1], begin),
        stride: formats >> 16 & 0x7FFF,
        swapped: what & 4 != 0,
    })
}

/// D3D12's flags of an instance, of the engine's five.
fn instance_flags(engine: u32) -> u32 {
    let faces = if engine & 4 != 0 { 1 } else { engine >> 2 & 2 };
    faces | if engine & 1 != 0 { 4 } else { engine << 2 & 8 }
}

/// The instance `row` describes, if it is in one of the scenes `wanted`. Its
/// structure is the engine's name for it, as in `crate::rt`'s records.
pub fn instance(row: &InstanceRow, wanted: u64) -> Option<D3D12_RAYTRACING_INSTANCE_DESC> {
    let word = row[9];
    if word >> 24 & wanted & 0x7_FFFF_FFFF == 0 {
        return None;
    }
    let columns: &[u64; 8] = row[..8].try_into().expect("eight of twelve");
    Some(D3D12_RAYTRACING_INSTANCE_DESC {
        Transform: rows_of(columns).map(f32::from_bits),
        _bitfield1: halves(row[8]).0,
        _bitfield2: word as u32 & 0xFF_FFFF | instance_flags((word >> 59) as u32) << 24,
        AccelerationStructure: row[10],
    })
}

/// D3D12's build flags for a request's word at +0x10.
pub fn build_flags(request: u32) -> u32 {
    const TOP: u32 = 1 << 28;
    let prefer = match request >> 26 & 3 {
        0 => 8,
        2 => 4,
        _ => 0,
    };
    // (Of a top level the engine states the preference alone.)
    if request & TOP != 0 { prefer } else { prefer | request >> 29 & 3 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The engine's columns 0..15, as a matrix in memory.
    fn counted() -> [u64; 8] {
        std::array::from_fn(|i| (2 * i as u64) | (2 * i as u64 + 1) << 32)
    }

    #[test]
    fn a_row_is_read_as_the_engine_writes_it() {
        // Opaque, swapped; position format 6, packed indices, stride 12 with
        // the bit above the fifteen set, 7 vertices, 9 indices, from byte 32.
        let row: Row = [0xFFFF_FF07, 0x1000, 0x2000, 7 << 32 | 0x800C_3506, 32 << 32 | 9, 0x3000];
        let read = |at| {
            assert_eq!(at, 0x3000);
            counted()
        };
        let Geometry::Triangles(t) = geometry(&row, |b, o| 0x10_0000 + b + u64::from(o), read) else { panic!("triangles") };
        let expected = Triangles {
            flags: 1,
            transform: Transform::Rows([0, 4, 8, 12, 1, 5, 9, 13, 2, 6, 10, 14]),
            index: Index::Packed,
            vertex_format: 6,
            indices: 9,
            vertices: 7,
            index_buffer: 0x10_2000,
            vertex_buffer: 0x10_1020,
            stride: 12,
            swapped: true,
        };
        assert_eq!(t, expected);
        let plain: Row = [1, 0, 0, 0, 0, 0];
        let Geometry::Triangles(t) = geometry(&plain, |b, _| b, |_| panic!("no matrix")) else { panic!("triangles") };
        assert_eq!((t.flags, t.swapped, t.index, t.transform), (0, false, Index::None, Transform::None));
        assert_eq!(geometry(&[0, 1, 2, 3, 4, 5], |b, _| b, |_| panic!("boxes")), Geometry::Boxes);
    }

    #[test]
    fn an_instance_is_taken_for_its_scenes_only() {
        let mut row: InstanceRow = [0; 12];
        row[..8].copy_from_slice(&counted());
        (row[8], row[9], row[10]) = (0xAB00_0123, 0b00101 << 59 | 0b10 << 24 | 0x456, 0x7000);
        assert!(instance(&row, 0b01).is_none());
        let i = instance(&row, 0b11).unwrap();
        assert_eq!(i.Transform.map(f32::to_bits), [0, 4, 8, 12, 1, 5, 9, 13, 2, 6, 10, 14]);
        assert_eq!((i._bitfield1, i._bitfield2, i.AccelerationStructure), (0xAB00_0123, 0x0500_0456, 0x7000));
        // The flags above the scenes are none of them.
        row[9] = 0b11111 << 59;
        assert!(instance(&row, u64::MAX).is_none());
    }

    #[test]
    fn instance_flags_are_the_engines() {
        // By 055ACEB0: opaque wins over not opaque, both faces over the
        // front's side; the fifth is no flag of D3D12's.
        for (engine, d3d12) in [(0, 0), (1, 4), (2, 8), (3, 4), (4, 1), (8, 2), (12, 1), (5, 5), (10, 10), (0x10, 0), (0x1B, 6)] {
            assert_eq!(instance_flags(engine), d3d12, "{engine:#x}");
        }
    }

    #[test]
    fn build_flags_are_the_engines_table() {
        let of = |prefer: u32, above: u32| build_flags(prefer << 26 | above | 5);
        assert_eq!([0, 1, 2, 3].map(|p| of(p, 0)), [8, 0, 4, 0]);
        assert_eq!(of(2, 1 << 29), 5, "updates to come");
        assert_eq!(of(0, 3 << 29), 11, "and compaction");
        assert_eq!(of(2, 7 << 28), 4, "a top level");
    }
}
