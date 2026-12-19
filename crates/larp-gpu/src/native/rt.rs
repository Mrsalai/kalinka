//! Ray tracing from the engine's own records (`LARP_NATIVE_RT=1|check`): what
//! the engine says of a structure's triangles and instances, as the PC takes
//! it, with no build description of the console's between the two.
//!
//! The rows are there when a record is made, the builds come later and name the
//! record. So what the rows say is kept by the record's address ([`made`]),
//! follows it where the engine copies or changes it, and is what
//! [`build`] gives to `crate::rt`, whose batches, scratch, compaction and pools
//! are as they were. A record whose rows were not seen is built from the
//! description in it, and counted.
//!
//! `LARP_NATIVE_RT=check` builds as before and compares each description the
//! console's builder is given, field by field, with what is kept.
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
//! buffer into a geometry (skinned and card-filled ones). All three are
//! followed ([`moved`], [`vertices_set`], [`indices_set`]).
//!
//! **Batch**: `0249_0110(holder, records, places, updates, number, scratch,
//! scratch bytes, bottom levels)`. Arrays of pointers, card addresses and
//! bytes; `updates` is not read for top levels (`0249_053A`). Each build takes
//! the scratch its record states, on 256 bytes, from where the one before ended
//! (`0249_0426`), and from the start again behind a barrier when the buffer is
//! used up (`0249_0278`). A build that may be compacted and is no update asks
//! for its compacted size (`0249_03C2`); the sizes go to one buffer (global
//! `075E_7628`) and from there to each record's +0x20 (`0249_073F`).
//!
//! `0249_0A20(holder, sources, places, records, number)` unpacks prebuilt
//! structures, 16 a call, those whose console header says they are packed
//! (`0249_0AED`). `0249_08F0(holder, sources, places, number)` compacts.
//!
//! Contexts for compute have their own: `00FE_4E50`, `00EA_6C60` and
//! `00BD_96A0`, the same instruction for instruction but for the holder's place
//! and the functions called. No other code of the engine's holds the builder
//! (global `075D_F0A8`) and gives it work: the rest asks it for sizes
//! (`0007_5480`, `04EE_2A00`, `056A_C100`), or makes and ends it.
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
//!
//! # Opacity micromaps: where the texture and its coordinates are
//!
//! The geometry's row has neither. Both are there one level above, at every
//! function that writes rows: next to its call of `04EE_0430` each also calls
//! `04EE_0570(geometry and material, material row, ..)`, with the same geometry
//! (`006A_8870`, `0326_6D10`, `0326_8D30`, `0326_9CD0`, `04ED_F6C0`, `0515_F6E0`,
//! `0536_D5F0`, `0557_58B0`; `0029_1A00` for prebuilt structures). In
//! `04ED_F6C0` the geometry is `[[drawable + 8] + 8 i]` (`04ED_FB93`) and the
//! material `[[..+0x10] + 8 x]` with x from the drawable's list at +0x20
//! (`04ED_FAFE`, `04ED_FB1C`).
//!
//! **Which are cut out.** A geometry whose row lacks the opaque bit: `04ED_FD2E`
//! passes what `04EE_01D0` found in the material's word at +0x3C.
//!
//! **Triangles, coordinates and texture**, in the 116-byte material row, as
//! `04EE_0570` writes it and the traced alpha test of program
//! `0fa0a1fcb90a8d21` reads it:
//!
//! | At | What | Written | CPU side |
//! |---|---|---|---|
//! | +4, bit 6 | corners 0 and 2 change places | `04EE_0615` | bit 2 of the geometry's row; `0029_2816` sets it |
//! | +0xC | slot of the index buffer's view | `04EE_06B4` | geometry +0x40 |
//! | +0x10 | slot of the vertex buffer's view | `04EE_06C7` | geometry +8, its view at +0x28 |
//! | +0x34 | slot of the texture | `04EE_07D6` | `04EE_12A0([material + 0x10], n)`, n from the program's parameter that the table at `0842_0A48` names (48 bytes a program, +8) |
//! | +0x44 | scale and offset of the coordinates, four floats | `04EE_082C`, `04EE_0E4A` | 1, 1, 0, 0 or the material's parameter |
//!
//! The coordinates are in the vertex buffer itself, whose word at +12 says how:
//! bits 0-3 the form (2: two floats, else two signed 16-bit fractions times
//! the float at +124), `word >> 3 & 60` the stride, `word >> 7 & 0x1FF_FFFC`
//! where they begin. The program lets a candidate count where the texture's
//! alpha is 0.1 or more.
//!
//! **What joins them.** The owner's word at +2 is its first material row
//! (`04ED_FF6B`), which the instance's row carries (+0x48); geometry `i` of the
//! structure has the row `i` behind it. So at a build the rows of a record and
//! the material rows have the same order, and the CPU has both.
//!
//! **Open.** The alpha is read with the query's own level of detail and 0.1; a
//! second group of programs (`17829ac71aab4e8d`) tests another texture by
//! position, with a threshold at +0x54, and wants its own look. A material may
//! change its texture or the scale without a new structure, which would need
//! `ALLOW_OMM_LINKAGE_UPDATE` or a rebuild; who does so was not looked for. How
//! many geometries are cut out was not counted.
//!
//! **The programs.** A ray query has to say that it takes micromaps; one that
//! does not and meets one is undefined. That is a flag of the query from
//! Shader Model 6.9 on, or, since v1.47 of the specification (2026-08-26), a
//! flag of the pipeline for programs of 6.5 to 6.8
//! (`RAYQUERY_ALLOW_OPACITY_MICROMAPS_ON_PRE_SM69_SHADERS`). So every program
//! that traces has to opt in with the first micromap, but none has to be
//! compiled for 6.9. The Agility SDK in use has that flag (`super::omm`).

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Off,
    On,
    Check,
}

pub fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("LARP_NATIVE_RT").as_deref().map(str::trim) {
        Ok("1") => Mode::On,
        Ok("check") => Mode::Check,
        _ => Mode::Off,
    })
}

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

    #[cfg(feature = "diagnostics")]
    pub(crate) fn format(self) -> u32 {
        match self {
            Index::None => 0,
            Index::Short => 57,
            Index::Long => 42,
            Index::Packed => 53,
            Index::Other(format) => format,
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

/// `D3D12_RAYTRACING_INSTANCE_DESC`, as the card reads it: three rows of four
/// floats; number and mask; first material row and flags; the structure.
pub type Instance = [u32; 16];

/// What a structure is built from.
#[derive(Clone, Debug)]
pub struct Structure {
    /// D3D12's build flags, without the one for an update.
    pub flags: u32,
    /// Of a top level: its scene's place in the engine's table, and the bit
    /// that chose its instances.
    pub scene: Option<(u32, u32)>,
    parts: Parts,
}

#[derive(Clone, Debug)]
enum Parts {
    Geometries(Vec<Geometry>),
    Instances(Vec<Instance>),
}

impl Structure {
    pub fn of_geometries(flags: u32, geometries: Vec<Geometry>) -> Structure {
        Structure { flags, scene: None, parts: Parts::Geometries(geometries) }
    }

    pub fn of_instances(flags: u32, instances: Vec<Instance>) -> Structure {
        Structure { flags, scene: None, parts: Parts::Instances(instances) }
    }

    pub fn top(&self) -> bool {
        matches!(self.parts, Parts::Instances(_))
    }

    pub fn count(&self) -> u32 {
        match &self.parts {
            Parts::Geometries(g) => g.len() as u32,
            Parts::Instances(i) => i.len() as u32,
        }
    }

    /// Geometry `i`, if it is one of triangles.
    pub(crate) fn geometry(&self, i: usize) -> Option<Triangles> {
        match &self.parts {
            Parts::Geometries(g) => g.get(i).and_then(|g| if let Geometry::Triangles(t) = g { Some(*t) } else { None }),
            Parts::Instances(_) => None,
        }
    }

    fn geometry_mut(&mut self, i: usize) -> Option<&mut Triangles> {
        match &mut self.parts {
            Parts::Geometries(g) => g.get_mut(i).and_then(|g| if let Geometry::Triangles(t) = g { Some(t) } else { None }),
            Parts::Instances(_) => None,
        }
    }

    pub(crate) fn instance_words(&self) -> &[Instance] {
        match &self.parts {
            Parts::Geometries(_) => &[],
            Parts::Instances(i) => i,
        }
    }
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
pub fn instance(row: &InstanceRow, wanted: u64) -> Option<Instance> {
    let word = row[9];
    if word >> 24 & wanted & 0x7_FFFF_FFFF == 0 {
        return None;
    }
    let columns: &[u64; 8] = row[..8].try_into().expect("eight of twelve");
    let mut out = [0; 16];
    out[..12].copy_from_slice(&rows_of(columns));
    out[12] = halves(row[8]).0;
    out[13] = word as u32 & 0xFF_FFFF | instance_flags((word >> 59) as u32) << 24;
    (out[14], out[15]) = halves(row[10]);
    Some(out)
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

/// What the rows said, by the record made from them.
struct Kept {
    by_record: Option<HashMap<usize, Arc<Structure>>>,
    /// Records of memory given back are looked for above this many.
    sweep_at: usize,
}

static KEPT: Mutex<Kept> = Mutex::new(Kept { by_record: None, sweep_at: SWEEP });
const SWEEP: usize = 8192;

fn kept() -> MutexGuard<'static, Kept> {
    KEPT.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether the record at `record` still is one of `structure`'s kind and
/// number: +0x18 the number, +0x28 the kind (0: top level), +0x38 a bottom
/// level's pointer to what follows the record's head.
fn stands(record: usize, structure: &Structure) -> bool {
    let Some(words) = crate::rt::read::<[u64; 8]>(record as u64) else { return false };
    let (number, kind) = (words[3] as u32 & 0x7FFF_FFFF, words[5] as u32);
    number == structure.count()
        && (kind == 0) == structure.top()
        && (structure.top() || words[7] == record as u64 + 0x40)
}

impl Kept {
    fn put(&mut self, record: usize, structure: Arc<Structure>, stands: impl Fn(usize, &Structure) -> bool) {
        let all = self.by_record.get_or_insert_default();
        all.insert(record, structure);
        if all.len() > self.sweep_at {
            all.retain(|&at, s| stands(at, s));
            self.sweep_at = SWEEP.max(all.len() * 2);
        }
    }

    fn change(&mut self, record: usize, i: u32, f: impl FnOnce(&mut Triangles)) {
        if let Some(s) = self.by_record.as_mut().and_then(|all| all.get_mut(&record)) {
            // (A build that took it has its own.)
            if let Some(t) = Arc::make_mut(s).geometry_mut(i as usize) {
                f(t);
            }
        }
    }
}

/// The engine made the record at `record` from rows that say `structure`.
pub fn made(record: usize, structure: Structure) {
    kept().put(record, Arc::new(structure), stands);
}

/// The engine copied the record at `from` to `to`.
pub fn moved(from: usize, to: usize) {
    let mut kept = kept();
    match kept.by_record.as_ref().and_then(|all| all.get(&from)).cloned() {
        Some(s) => kept.put(to, s, stands),
        // What was kept of another record there is not this one's.
        None => drop(kept.by_record.as_mut().and_then(|all| all.remove(&to))),
    }
}

/// The engine gave geometry `i` of a record other vertices, positions of three
/// floats each.
pub fn vertices_set(record: usize, i: u32, buffer: u64, stride: u32, vertices: u32) {
    const THREE_FLOATS: u32 = 6;
    kept().change(record, i, |t| {
        (t.vertex_buffer, t.stride, t.vertices, t.vertex_format) = (buffer, stride & 0x7FFF, vertices, THREE_FLOATS);
    });
}

/// The engine gave geometry `i` of a record other indices of `size` bytes.
pub fn indices_set(record: usize, i: u32, buffer: u64, size: u32, indices: u32) {
    let index = if size == 2 { Index::Short } else { Index::Long };
    kept().change(record, i, |t| (t.index_buffer, t.index, t.indices) = (buffer, index, indices));
}

/// Names the top levels among `builds` for who traces them.
fn name_tops(builds: &[Build]) {
    if !crate::cardzones::times() {
        return;
    }
    for b in builds {
        if let Some(s) = known(b.record).filter(|s| s.top()) {
            crate::rt::pairs::built(b.place, s.scene, s.count());
        }
    }
}

fn known(record: usize) -> Option<Arc<Structure>> {
    let s = kept().by_record.as_ref()?.get(&record)?.clone();
    stands(record, &s).then_some(s)
}

/// The build flags of a record whose rows are kept.
pub fn flags_of(record: usize) -> Option<u32> {
    known(record).map(|s| s.flags)
}

/// Whether the host builds structures, and so takes them from here.
pub fn takes() -> bool {
    crate::rt::builds()
}

/// A build the engine asks for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Build {
    pub record: usize,
    pub place: u64,
    pub update: bool,
    pub scratch: u64,
    /// Where the compacted size goes; 0: not asked for. With ours in place it
    /// is where the CPU reads it ([`read_back`]).
    pub size_to: u64,
}

const BUILT: usize = 0;
const UNPACKED: usize = 1;
const COPIED: usize = 2;
const UNKNOWN: usize = 3;
/// By the console's builder, from a function of the engine's that is not ours.
const OTHERS: usize = 4;
static COUNTS: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

fn count(what: usize, n: usize) {
    COUNTS[what].fetch_add(n as u64, Relaxed);
}

/// Where a record keeps the console's description.
const DESCRIPTION: usize = 0x28;

fn inputs(record: usize) -> crate::rt::Inputs {
    match known(record) {
        Some(s) => crate::rt::Inputs::Typed(s),
        None => {
            count(UNKNOWN, 1);
            crate::rt::Inputs::Console((record + DESCRIPTION) as u64)
        }
    }
}

/// Records `builds` on the title's list `list`.
pub fn build(list: usize, builds: &[Build]) {
    if !takes() {
        // Nothing is built. The engine waits for a size other than 0.
        for b in builds.iter().filter(|b| b.size_to != 0) {
            // SAFETY: the engine's own 8 bytes for it ([`read_back`]).
            unsafe { (b.size_to as *mut u64).write_unaligned(crate::rt::OFF_SIZE) };
        }
        return;
    }
    count(BUILT, builds.len());
    name_tops(builds);
    if crate::cardzones::times() {
        // (Bit 31 of a record's number: it lives for a frame.)
        let frames = builds.iter().filter_map(|b| crate::rt::read::<u32>(b.record as u64 + 0x18)).filter(|n| n >> 31 != 0);
        frames.for_each(|_| crate::cardzones::rays::for_a_frame());
    }
    let order = |b: &Build| crate::rt::Order {
        dest: b.place,
        scratch: b.scratch,
        posts: if b.size_to == 0 { Vec::new() } else { vec![b.size_to] },
        read_back: true,
        inputs: inputs(b.record),
        update: b.update,
    };
    crate::rt::build(list, builds.iter().map(order).collect());
}

/// Where the CPU finds the 8 bytes at `offset` of the engine's buffer
/// `resource`; 0 if they are not there.
/// (A buffer of `LARP_NATIVE` is named by the card's address, where the CPU
/// has nothing: it maps the bytes elsewhere.)
pub fn read_back(resource: usize, offset: u64) -> u64 {
    if resource == 0 {
        return 0;
    }
    let at = crate::list::buffer_range(resource as crate::object::This, offset, 8).map_or(0, |at| at as u64);
    if crate::pieces::holds(at, 8) { crate::pieces::cpu_side(at).map_or(0, |cpu| cpu as u64) } else { at }
}

/// The bytes the host needs: the result, its scratch, an update's scratch. All
/// 0 for what it does not build.
///
/// Where nothing is built at all the engine still has to be told sizes: it
/// makes memory by them, and takes 0 for no structure.
pub fn sizes(structure: &Structure) -> [u64; 3] {
    if takes() { crate::rt::sizes_typed(structure).unwrap_or_default() } else { [crate::rt::OFF_SIZE; 3] }
}

/// With the check: `what` the engine asked for, our answer and its own.
pub fn compared_answer<T: PartialEq + std::fmt::Debug>(what: &'static str, ours: T, theirs: T) {
    COMPARED.fetch_add(1, Relaxed);
    if ours != theirs {
        wrong(what, || format!("ours {ours:x?}, the engine's {theirs:x?}"));
    }
}

/// What the engine asks of geometry `i` of a record, to see whether another
/// is like it: vertices, indices, opaque. All 0 if there is none.
pub fn likeness(record: usize, i: u32) -> (u32, u32, bool) {
    known(record).and_then(|s| s.geometry(i as usize)).map_or((0, 0, false), |t| (t.vertices, t.indices, t.flags == 1))
}

/// Builds the structures the engine would unpack, each a record and its place.
pub fn unpack(list: usize, structures: &[(usize, u64)]) {
    if !takes() {
        return;
    }
    count(UNPACKED, structures.len());
    crate::rt::rehydrate_typed(list, structures.iter().map(|&(record, place)| (place, inputs(record))).collect());
}

/// Compacts the structure at `source` to `place`.
pub fn compact(list: usize, source: u64, place: u64) {
    if !takes() {
        return;
    }
    count(COPIED, 1);
    crate::rt::copied(list, place, source, COMPACT);
}
/// D3D12's copy mode.
const COMPACT: u32 = 1;

/// What the engine's own function is about to give the console's builder.
struct Expected {
    build: Build,
    structure: Option<Arc<Structure>>,
}

thread_local! {
    static EXPECTED: std::cell::RefCell<VecDeque<Expected>> = const { std::cell::RefCell::new(VecDeque::new()) };
}

static COMPARED: AtomicU64 = AtomicU64::new(0);
static INSTANCES: AtomicU64 = AtomicU64::new(0);

/// Which memory an address of the title's lies in.
fn memory_of(at: u64) -> &'static str {
    let a = at as usize;
    if crate::pieces::cpu_side(at).is_some() {
        "a native buffer the CPU maps"
    } else if crate::pieces::own(at) {
        "a native buffer of the card's alone"
    } else if crate::pieces::holds(at, 1) {
        "a piece"
    } else if crate::heapfeed::holds(at, 1) {
        "the fed graphics heap"
    } else if crate::regions::owned(a, 1) {
        "memory the card owns"
    } else if crate::regions::in_wc_heap(a, 1) {
        "the write-combined heap"
    } else if crate::regions::in_coherent(a, 1) {
        "the coherent heap"
    } else {
        "other memory"
    }
}
/// Descriptions by what is wrong with them.
static WRONG: Mutex<BTreeMap<&'static str, u64>> = Mutex::new(BTreeMap::new());

fn wrong(what: &'static str, say: impl FnOnce() -> String) {
    let mut wrong = WRONG.lock().unwrap_or_else(|e| e.into_inner());
    let n = wrong.entry(what).or_default();
    *n += 1;
    if *n <= 4 {
        tracing::warn!("native ray tracing: {what}: {} (the first 4 are said)", say());
    }
}

/// With the check: `f` runs the engine's function, which is expected to hand
/// over `builds`.
pub fn expecting<R>(builds: &[Build], f: impl FnOnce() -> R) -> R {
    name_tops(builds);
    EXPECTED.with_borrow_mut(|e| e.extend(builds.iter().map(|&build| Expected { build, structure: known(build.record) })));
    let result = f();
    let left = EXPECTED.with_borrow_mut(std::mem::take);
    for e in left {
        wrong("expected, but not handed over", || format!("{:x?}", e.build));
    }
    result
}

/// The expected build at `place`, next or behind others the engine left out.
fn next_at(expected: &mut VecDeque<Expected>, place: u64) -> Option<(usize, Expected)> {
    let at = expected.iter().position(|e| e.build.place == place)?;
    let found = expected.remove(at);
    expected.drain(..at);
    found.map(|e| (at, e))
}

/// Whether the console's builder's work is compared. With ours in place, what
/// still reaches it is counted.
fn checked(number: u32) -> bool {
    if mode() == Mode::On {
        count(OTHERS, number as usize);
    }
    mode() == Mode::Check
}

/// With the check: the console's builder was given `number` descriptions of
/// `size` bytes at `descriptions` (80: builds, 48: structures to unpack).
pub(crate) fn compare(descriptions: u64, number: u32, size: u64) {
    if !checked(number) {
        return;
    }
    for i in 0..u64::from(number) {
        let d = descriptions + i * size;
        let Some([place, a, b, _, source, scratch]) = crate::rt::read::<[u64; 6]>(d) else { continue };
        if place == 0 {
            continue;
        }
        COMPARED.fetch_add(1, Relaxed);
        let Some((left_out, e)) = EXPECTED.with_borrow_mut(|e| next_at(e, place)) else {
            wrong("handed over, but not expected", || format!("{place:#x}"));
            continue;
        };
        if left_out != 0 {
            wrong("left out by the engine", || format!("{left_out} before {place:#x}"));
        }
        let update = halves(a).1 & 0x20 != 0;
        if update != e.build.update {
            wrong("an update or not", || format!("{update}, expected {:x?}", e.build));
        }
        if size == 80 {
            if scratch != e.build.scratch {
                wrong("scratch", || format!("{scratch:#x}, expected {:x?}", e.build));
            }
            if source != if update { place } else { 0 } {
                wrong("source of an update", || format!("{source:#x}, expected {:x?}", e.build));
            }
            let asked = crate::rt::read::<[u64; 2]>(d + 0x30).filter(|p| p[0] as u32 != 0);
            let to = asked.and_then(|p| crate::rt::read::<u64>(p[1])).unwrap_or(0);
            if to != e.build.size_to {
                wrong("where the size goes", || format!("{to:#x}, expected {:x?}", e.build));
            }
        }
        let Some(ours) = e.structure else {
            wrong("a record whose rows were not seen", || format!("{:#x}, {} of them", e.build.record, b as u32));
            continue;
        };
        // Of the top levels one in eight by its instances too.
        static TOPS: AtomicU64 = AtomicU64::new(0);
        let instances = !ours.top() || TOPS.fetch_add(1, Relaxed).is_multiple_of(8);
        let theirs = match crate::rt::console_structure(d + 8, instances) {
            Ok(theirs) => theirs,
            Err(u) => {
                let name = match (u.what, u.not_built) {
                    ("its instances", false) => "instances the CPU cannot read",
                    ("its instances", true) => "instances without a copy, NOT BUILT the old way",
                    ("a transform", _) => "a transform not readable, NOT BUILT the old way",
                    ("a geometry", _) => "a geometry refused, NOT BUILT the old way",
                    _ => "a head not readable, NOT BUILT the old way",
                };
                wrong(name, || format!("{} at {:#x} ({}): {}; record {:#x}", u.what, u.at, memory_of(u.at), u.why, e.build.record));
                continue;
            }
        };
        if ours.top() && !instances {
            let number = halves(b).0;
            if (ours.flags, ours.count()) != (theirs.flags, number) {
                wrong("a top level's flags or number", || format!("{:x?}, {:x?}", (ours.flags, ours.count()), (theirs.flags, number)));
            }
            continue;
        }
        INSTANCES.fetch_add(ours.instance_words().len() as u64, Relaxed);
        for (what, ours, theirs) in differences(&ours, &theirs) {
            wrong(what, || format!("ours {ours}, the console's {theirs}, record {:#x}", e.build.record));
        }
    }
}

/// With the check: the console's builder was told to compact.
pub(crate) fn compare_copy(place: u64, source: u64, mode_given: u32) {
    if !checked(1) {
        return;
    }
    COMPARED.fetch_add(1, Relaxed);
    // (An expected copy has its source for its record.)
    match EXPECTED.with_borrow_mut(|e| next_at(e, place)) {
        Some((0, e)) if e.build.record as u64 == source && mode_given == COMPACT => {}
        _ => wrong("a copy", || format!("{source:#x} to {place:#x}, mode {mode_given}")),
    }
}

/// The fields two descriptions differ in, each once, with the first values.
fn differences(ours: &Structure, theirs: &Structure) -> Vec<(&'static str, String, String)> {
    let mut out: Vec<(&'static str, String, String)> = Vec::new();
    let mut see = |what: &'static str, a: &dyn std::fmt::Debug, b: &dyn std::fmt::Debug| {
        let (a, b) = (format!("{a:x?}"), format!("{b:x?}"));
        if a != b && out.iter().all(|o| o.0 != what) {
            out.push((what, a, b));
        }
    };
    see("level", &ours.top(), &theirs.top());
    // (The update is compared with the build.)
    see("build flags", &(ours.flags & !0x20), &(theirs.flags & !0x20));
    see("number", &ours.count(), &theirs.count());
    match (&ours.parts, &theirs.parts) {
        (Parts::Geometries(ours), Parts::Geometries(theirs)) => {
            for (a, b) in ours.iter().zip(theirs) {
                if a == b {
                    continue;
                }
                let (Geometry::Triangles(a), Geometry::Triangles(b)) = (a, b) else {
                    see("kind of geometry", a, b);
                    continue;
                };
                see("geometry flags", &a.flags, &b.flags);
                see("transform", &a.transform, &b.transform);
                see("index format", &a.index, &b.index);
                see("vertex format", &a.vertex_format, &b.vertex_format);
                see("indices", &a.indices, &b.indices);
                see("vertices", &a.vertices, &b.vertices);
                see("index buffer", &a.index_buffer, &b.index_buffer);
                see("vertex buffer", &a.vertex_buffer, &b.vertex_buffer);
                see("stride", &a.stride, &b.stride);
                see("order of corners", &a.swapped, &b.swapped);
            }
        }
        (Parts::Instances(ours), Parts::Instances(theirs)) => {
            for (a, b) in ours.iter().zip(theirs) {
                // (Two bits of the console's are no flags of D3D12's.)
                let of_row = |i: &Instance| i[13] & 0x0FFF_FFFF;
                if a[..13] == b[..13] && of_row(a) == of_row(b) && a[14..] == b[14..] {
                    continue;
                }
                see("instance's transform", &&a[..12], &&b[..12]);
                see("instance's number and mask", &a[12], &b[12]);
                see("instance's material row and flags", &of_row(a), &of_row(b));
                see("instance's structure", &&a[14..], &&b[14..]);
            }
        }
        _ => {}
    }
    out
}

/// Every thirty seconds, called with the frame line.
pub(crate) fn report() {
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    if mode() == Mode::Off {
        return;
    }
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.is_some_and(|l| l.elapsed().as_secs() < 30) {
        return;
    }
    *last = Some(std::time::Instant::now());
    let records = kept().by_record.as_ref().map_or(0, HashMap::len);
    if mode() == Mode::Check {
        let wrong = WRONG.lock().unwrap_or_else(|e| e.into_inner());
        let fields: String = wrong.iter().map(|(what, n)| format!(" [{what}: {n}]")).collect();
        tracing::info!(
            "native ray tracing, compared since the start: {} descriptions, {} instances; differ:{}; records kept {records}",
            COMPARED.load(Relaxed),
            INSTANCES.load(Relaxed),
            if fields.is_empty() { " none" } else { &fields },
        );
        return;
    }
    let [built, unpacked, copied, unknown, others] = COUNTS.each_ref().map(|c| c.load(Relaxed));
    tracing::info!(
        "native ray tracing since the start: {built} built, {unpacked} prebuilt ones built, {copied} compacted; \
         {unknown} from the console's description, their rows not seen; {others} by way of the console's builder; \
         records kept {records}"
    );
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
        assert_eq!(i[..12], [0, 4, 8, 12, 1, 5, 9, 13, 2, 6, 10, 14]);
        assert_eq!(i[12..], [0xAB00_0123, 0x0500_0456, 0x7000, 0]);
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

    fn triangles(vertices: u32) -> Triangles {
        Triangles {
            flags: 1,
            transform: Transform::None,
            index: Index::Short,
            vertex_format: 6,
            indices: 9,
            vertices,
            index_buffer: 0x2000,
            vertex_buffer: 0x1000,
            stride: 12,
            swapped: false,
        }
    }

    fn of(all: &[Triangles]) -> Structure {
        Structure::of_geometries(4, all.iter().copied().map(Geometry::Triangles).collect())
    }

    #[test]
    fn a_record_keeps_its_rows_through_copies_and_changes() {
        let mut kept = Kept { by_record: None, sweep_at: 2 };
        let first = Arc::new(of(&[triangles(1), triangles(2)]));
        kept.put(0x100, first.clone(), |_, _| true);
        kept.put(0x200, first.clone(), |_, _| true);
        kept.change(0x200, 1, |t| t.vertices = 77);
        kept.change(0x200, 2, |_| panic!("no such geometry"));
        kept.change(0x300, 0, |_| panic!("no such record"));
        let vertices = |kept: &Kept, at: usize| kept.by_record.as_ref().unwrap()[&at].geometry(1).unwrap().vertices;
        assert_eq!((vertices(&kept, 0x100), vertices(&kept, 0x200)), (2, 77), "the copy alone is changed");
        assert_eq!(first.geometry(1).unwrap().vertices, 2, "nor what a build took");
        // One too many: those that no longer stand go.
        kept.put(0x300, first, |at, _| at != 0x100);
        let mut left: Vec<_> = kept.by_record.as_ref().unwrap().keys().copied().collect();
        left.sort_unstable();
        assert_eq!((left, kept.sweep_at), (vec![0x200, 0x300], SWEEP));
    }

    /// A record as the engine lays it out, in memory of ours.
    #[test]
    fn a_record_of_another_kind_or_number_is_not_taken() {
        let mut record = [0u64; 8];
        let at = record.as_ptr() as usize;
        (record[3], record[5], record[7]) = (0x8000_0002, 1, at as u64 + 0x40);
        let (two, one) = (of(&[triangles(1), triangles(2)]), of(&[triangles(1)]));
        std::hint::black_box(&mut record);
        assert!(stands(at, &two) && !stands(at, &one) && !stands(0, &two));
        assert!(!stands(at, &Structure::of_instances(4, vec![[0; 16]; 2])));
        record[7] = 0;
        std::hint::black_box(&mut record);
        assert!(!stands(at, &two), "its memory holds something else");
    }

    #[test]
    fn a_difference_is_named_by_its_field() {
        let names = |a: &Structure, b: &Structure| differences(a, b).into_iter().map(|d| d.0).collect::<Vec<_>>();
        let ours = of(&[triangles(1), triangles(2)]);
        assert_eq!(names(&ours, &ours.clone()), [""; 0]);
        let mut other = triangles(3);
        (other.stride, other.swapped, other.transform) = (16, true, Transform::Rows([1; 12]));
        assert_eq!(names(&ours, &of(&[triangles(1), other])), ["transform", "vertices", "stride", "order of corners"]);
        assert_eq!(names(&ours, &of(&[triangles(1)])), ["number"]);
        let mut theirs = ours.clone();
        theirs.flags |= 0x20;
        assert_eq!(names(&ours, &theirs), [""; 0], "an update is the build's");
        let instances = |f: fn(&mut Instance)| {
            let mut i = [7; 16];
            f(&mut i);
            Structure::of_instances(4, vec![i])
        };
        let plain = instances(|_| {});
        assert_eq!(names(&plain, &instances(|i| i[13] |= 0xC000_0000)), [""; 0], "the console's two bits");
        assert_eq!(names(&plain, &instances(|i| (i[3], i[15]) = (0, 0))), ["instance's transform", "instance's structure"]);
        assert_eq!(names(&plain, &ours), ["level", "number"]);
    }

    /// What `0007_5480` writes for a row, read as the console's description,
    /// says the same as the row.
    #[test]
    fn the_row_says_what_the_consoles_description_says() {
        let matrix = counted();
        let rows: [Row; 2] = [
            [0b111, 0x1_0000, 0x2_0000, 7 << 32 | 0x000C_3506, 32 << 32 | 9, matrix.as_ptr() as u64],
            [0b001, 0x3_0000, 0, 3 << 32 | 0x0008_0010, 0, 0],
        ];
        let turned: [u32; 12] = [0, 4, 8, 12, 1, 5, 9, 13, 2, 6, 10, 14];
        let described: [[u32; 14]; 2] = {
            let t = turned.as_ptr() as u64;
            [
                [0, 1, t as u32, (t >> 32) as u32, 53, 6, 9, 7, 0x2_0000, 0, 0x1_0020, 0, 0x800C, 0],
                [0, 0, 0, 0, 0, 16, 0, 3, 0, 0, 0x3_0000, 0, 8, 0],
            ]
        };
        let at = described.as_ptr() as u64;
        let inputs: [u32; 6] = [1, 5 | 0x20, 2, 0, at as u32, (at >> 32) as u32];
        let theirs = crate::rt::console_structure(inputs.as_ptr() as u64, true).ok().unwrap();
        // SAFETY: the matrix above.
        let read = |at: u64| unsafe { *(at as *const [u64; 8]) };
        let ours = rows.iter().map(|row| geometry(row, |b, o| b + u64::from(o), read)).collect();
        let ours = Structure::of_geometries(build_flags(2 << 26 | 1 << 29 | 2), ours);
        assert_eq!(differences(&ours, &theirs), []);
        assert_eq!((ours.count(), ours.geometry(1).unwrap().vertex_format), (2, 16));
        // What cannot be read is named.
        let mut without = described;
        (without[0][2], without[0][3]) = (8, 0);
        let at = without.as_ptr() as u64;
        let inputs: [u32; 6] = [1, 4, 2, 0, at as u32, (at >> 32) as u32];
        let Err(u) = crate::rt::console_structure(std::hint::black_box(&inputs).as_ptr() as u64, true) else { panic!("read") };
        assert_eq!((u.what, u.at, u.not_built), ("a transform", 8, true));
        let top: [u32; 6] = [0, 4, 3, 0, 8, 0];
        let Err(u) = crate::rt::console_structure(std::hint::black_box(&top).as_ptr() as u64, true) else { panic!("read") };
        assert_eq!((u.what, u.at), ("its instances", 8));
        assert!(crate::rt::console_structure(std::hint::black_box(&top).as_ptr() as u64, false).is_ok());
        std::hint::black_box(&without);
        std::hint::black_box((&matrix, &turned, &described));
    }

    #[test]
    fn what_the_engine_leaves_out_is_passed_over() {
        let build = |place| Expected { build: Build { record: 1, place, update: false, scratch: 0, size_to: 0 }, structure: None };
        let mut expected: VecDeque<_> = [10, 20, 30].map(build).into();
        assert!(next_at(&mut expected, 40).is_none());
        assert_eq!(next_at(&mut expected, 20).map(|(n, e)| (n, e.build.place)), Some((1, 20)));
        assert_eq!(expected.len(), 1);
    }
}
