//! The vertex shader that draws what a mesh program run as compute left in its
//! buffer (`super::translate_mesh_compute`), for a host without mesh shaders.
//! The draw is a triangle list without vertex or index buffers: three vertices
//! per primitive slot of every group (`DrawInstanced(groups * max_primitives *
//! 3, 1, 0, 0)`), each reading its primitive's vertex number and from there the
//! outputs the pixel shader takes. Slots the program left culled have three
//! equal numbers and draw nothing.
//!
//! shortcut: a pixel shader's `SV_PrimitiveID` is the host's (the slot's number
//! in the draw), not one the mesh program wrote. Take it from the primitive's
//! record, as a flat output of its own, if materials come out wrong.

use super::HostShader;
use super::bitcode::{Attr, Bin, Cast, Term, V, pred};
use super::container::SigElement;
use super::shader::{Mesh, MeshBytes, SLOT_MESH, Shader};
use crate::dxbc::{Container, FourCC};
use crate::{HwStage, ShaderError};

/// [`mesh_emulation_vs`]'s result.
pub struct MeshVs {
    /// The vertex shader and what the host binds for it (the buffer alone).
    pub shader: HostShader,
    /// Primitive slots per group: three vertices of the draw each.
    pub max_primitives: u32,
    /// The bytes of the buffer each group takes.
    pub group_bytes: u32,
}

/// Where an output of the vertex shader comes from: a record of the vertex or
/// of the primitive, and its place there.
#[derive(Clone, Copy)]
struct Source {
    primitive: bool,
    row: u32,
    col: u8,
    cols: u8,
}

/// The vertex shader for the mesh program whose translation as a mesh shader is
/// `ms` (its signatures say what the program writes where), feeding the
/// translated pixel shader `ps`, if the pipeline has one.
pub fn mesh_emulation_vs(ms: &[u8], ps: Option<&[u8]>) -> Result<MeshVs, ShaderError> {
    let unsupported = |what| ShaderError::Unsupported { offset: 0, what };
    let sig = |dxil: &[u8], fourcc| -> Result<Vec<SigElement>, ShaderError> {
        let c = Container::parse(dxil)?;
        match c.part(fourcc) {
            Some(part) => super::signature(part.data),
            None => Ok(Vec::new()),
        }
    };
    let outputs = sig(ms, FourCC::OSG1)?;
    let prims = sig(ms, FourCC::PSG1)?;
    let wanted = match ps {
        Some(ps) => sig(ps, FourCC::ISG1)?,
        None => Vec::new(),
    };
    let c = Container::parse(ms)?;
    // (`PSV0`: the info's size, then the info; the maxima at its bytes 12 and 14)
    let psv = c.part(FourCC::PSV0).and_then(|p| p.data.get(16..20));
    let psv = psv.ok_or(ShaderError::Malformed("a mesh shader without its maxima"))?;
    let mesh = Mesh {
        max_vertices: u32::from(u16::from_le_bytes([psv[0], psv[1]])),
        max_primitives: u32::from(u16::from_le_bytes([psv[2], psv[3]])),
        topology: 2,
    };
    if !MeshBytes::valid(mesh, &outputs, &prims) {
        return Err(unsupported("invalid mesh output layout"));
    }
    if outputs
        .iter()
        .chain(&prims)
        .any(|e| matches!(e.kind, 4 | 5))
    {
        return Err(unsupported(
            "an emulated mesh shader choosing a render target slice or viewport",
        ));
    }
    let layout = MeshBytes::of(mesh, &outputs, &prims);

    let source = |list: &[SigElement], primitive: bool, e: &SigElement| {
        list.iter()
            .find(|o| {
                o.row.is_some()
                    && o.kind == e.kind
                    && (e.kind == 3 || o.index == e.index)
                    && (e.kind != 0 || o.name.eq_ignore_ascii_case(&e.name))
            })
            .map(|o| Source {
                primitive,
                row: o.row.unwrap_or(0),
                col: o.col,
                cols: o.cols,
            })
    };
    let find = |e: &SigElement| source(&outputs, false, e).or_else(|| source(&prims, true, e));

    // The pixel shader's inputs, register for register.
    let mut taken: Vec<(SigElement, Option<Source>)> = Vec::new();
    for e in &wanted {
        if e.row.is_some_and(|r| r >= 32) || !(1..=4).contains(&e.cols) || e.col > 4 - e.cols {
            return Err(unsupported("invalid pixel input layout"));
        }
        // (primitive id, sample index, front face and barycentrics: the host's own)
        if e.row.is_none() || matches!(e.kind, 10 | 12 | 13 | 28) {
            continue;
        }
        if !matches!(e.kind, 0 | 3 | 6 | 7) {
            return Err(unsupported(
                "a pixel input an emulated mesh shader cannot feed",
            ));
        }
        taken.push((e.clone(), find(e)));
    }
    // What the rasterizer needs, where the pixel shader does not ask for it.
    let mut free = wanted
        .iter()
        .filter_map(|e| e.row)
        .map(|r| r + 1)
        .max()
        .unwrap_or(0);
    for o in &outputs {
        let needed = matches!(o.kind, 3 | 6 | 7)
            && !taken
                .iter()
                .any(|(t, _)| t.kind == o.kind && (o.kind == 3 || t.index == o.index));
        if !needed {
            continue;
        }
        if free >= 32 {
            return Err(unsupported("no output register for the rasterizer"));
        }
        let mut e = o.clone();
        e.row = Some(free);
        free += 1;
        let from = find(o);
        taken.push((e, from));
    }
    if !taken.iter().any(|(e, s)| e.kind == 3 && s.is_some()) {
        return Err(unsupported("an emulated mesh shader without a position"));
    }
    taken.sort_by_key(|(e, _)| (e.row, e.col));

    // One interpolation mode a register: constant as soon as it holds integers.
    let integers: Vec<u32> = taken
        .iter()
        .filter(|(e, _)| e.comp != 9)
        .filter_map(|(e, _)| e.row)
        .collect();
    for (e, _) in &mut taken {
        e.interp = match e.kind {
            3 => 4,
            _ if e.row.is_some_and(|r| integers.contains(&r)) => 1,
            _ => 2,
        };
        e.usage = (1 << e.cols) - 1;
        e.half = false;
    }

    let mut s = Shader::new(false);
    s.inputs = vec![SigElement {
        name: "SV_VertexID".into(),
        index: 0,
        kind: 1,
        comp: 5,
        interp: 0,
        row: Some(0),
        col: 0,
        cols: 1,
        usage: 1,
        half: false,
    }];
    s.outputs = taken.iter().map(|(e, _)| e.clone()).collect();
    let b = s.entry;
    let i32t = s.t.i32;
    let args = [s.m.i32(0), s.m.i32(0), s.m.i8(0), s.m.undef(i32t)];
    let vertex = s.op(b, "loadInput.i32", Attr::ReadNone, i32t, 4, &args);

    let three = s.m.i32(3);
    let triangle = s.m.bin(b, Bin::UDiv, vertex, three);
    let corner = s.m.bin(b, Bin::URem, vertex, three);
    let per_group = s.m.i32(mesh.max_primitives);
    let group = s.m.bin(b, Bin::UDiv, triangle, per_group);
    let primitive = s.m.bin(b, Bin::URem, triangle, per_group);
    let base = at(&mut s, group, layout.group, None);
    let primitive_at = at(&mut s, primitive, layout.primitive, Some(base));
    let four = s.m.i32(4);
    let corner_at = s.m.bin(b, Bin::Mul, corner, four);
    let corner_at = s.m.bin(b, Bin::Add, primitive_at, corner_at);

    let handle = s.root_srv_handle(SLOT_MESH);
    let number = load(&mut s, handle, corner_at);
    let number = s.m.cast(b, Cast::Bitcast, number, i32t);
    // (a number past the maximum would read outside the group)
    let maximum = s.m.i32(mesh.max_vertices);
    let within = s.m.cmp(b, pred::IULT, number, maximum);
    let zero = s.m.i32(0);
    let number = s.m.select(b, within, number, zero);
    let vertices = s.m.i32(layout.vertices_at);
    let vertices = s.m.bin(b, Bin::Add, base, vertices);
    let vertex_at = at(&mut s, number, layout.vertex, Some(vertices));

    for (id, (element, from)) in taken.iter().enumerate() {
        for col in 0..element.cols {
            let value = match from.filter(|f| col < f.cols) {
                Some(f) => {
                    // (per-primitive outputs follow the record's 16 bytes of numbers)
                    let (record, skip) = if f.primitive {
                        (primitive_at, 16)
                    } else {
                        (vertex_at, 0)
                    };
                    let offset = s.m.i32(skip + 16 * f.row + 4 * u32::from(f.col + col));
                    let offset = s.m.bin(b, Bin::Add, record, offset);
                    load(&mut s, handle, offset)
                }
                None => s.m.f32(0),
            };
            let (name, value) = if element.comp == 9 {
                ("storeOutput.f32", value)
            } else {
                ("storeOutput.i32", s.m.cast(b, Cast::Bitcast, value, i32t))
            };
            let args = [s.m.i32(id as u32), s.m.i32(0), s.m.i8(col), value];
            let void = s.t.void;
            s.op(b, name, Attr::NoUnwind, void, 5, &args);
        }
    }
    s.m.terminate(b, Term::Ret);
    Ok(MeshVs {
        shader: HostShader {
            stage: HwStage::Vs,
            dxil: s.finish(),
            user_data: Vec::new(),
            samplers: Vec::new(),
            static_samplers: Vec::new(),
            root_cbvs: Vec::new(),
            root_srvs: vec![SLOT_MESH],
            root_uavs: Vec::new(),
            root_indexed_views: Vec::new(),
            half_views: Vec::new(),
            uint_views: Vec::new(),
            half_accesses: 0,
            constant_reads: Vec::new(),
            slot_views: Vec::new(),
            lds_meetings: [0; 2],
        },
        max_primitives: mesh.max_primitives,
        group_bytes: layout.group,
    })
}

/// `index * stride`, plus `base`.
fn at(s: &mut Shader, index: V, stride: u32, base: Option<V>) -> V {
    let entry = s.entry;
    let stride = s.m.i32(stride);
    let offset = s.m.bin(entry, Bin::Mul, index, stride);
    match base {
        Some(base) => s.m.bin(entry, Bin::Add, base, offset),
        None => offset,
    }
}

/// The dword `at` bytes into the buffer, as a float.
fn load(s: &mut Shader, handle: V, at: V) -> V {
    let entry = s.entry;
    let (i32t, res) = (s.t.i32, s.t.res_ret);
    let args = [handle, at, s.m.undef(i32t), s.m.i8(1), s.m.i32(4)];
    let loaded = s.op(entry, "rawBufferLoad.f32", Attr::ReadOnly, res, 139, &args);
    s.m.extract(entry, loaded, 0)
}

#[test]
fn mesh_output_layout_includes_padding_and_bounds_each_group() {
    let pos = SigElement {
        name: "SV_Position".into(),
        index: 0,
        kind: 3,
        comp: 9,
        interp: 4,
        row: Some(1),
        col: 0,
        cols: 4,
        usage: 15,
        half: false,
    };
    let mesh = Mesh {
        max_vertices: 128,
        max_primitives: 64,
        topology: 2,
    };
    let primitive = SigElement {
        kind: 0,
        row: Some(2),
        ..pos.clone()
    };
    let outputs = std::slice::from_ref(&pos);
    let prims = std::slice::from_ref(&primitive);
    assert!(MeshBytes::valid(mesh, outputs, prims));
    let layout = MeshBytes::of(mesh, outputs, prims);
    assert_eq!(layout.primitive, 16 + 3 * 16);
    assert_eq!(layout.vertices_at, 64 * layout.primitive);
    assert_eq!(layout.vertex, 2 * 16);
    assert_eq!(layout.group, layout.vertices_at + 128 * layout.vertex);
    assert!(!MeshBytes::valid(mesh, &[], prims));
    for max_vertices in [0, 257] {
        assert!(!MeshBytes::valid(
            Mesh {
                max_vertices,
                ..mesh
            },
            outputs,
            prims
        ));
        assert!(!MeshBytes::valid(
            Mesh {
                max_primitives: max_vertices,
                ..mesh
            },
            outputs,
            prims
        ));
    }
    for (row, col, cols) in [(32, 0, 4), (0, 2, 3), (0, 0, 0), (0, 0, 5)] {
        let bad = SigElement {
            row: Some(row),
            col,
            cols,
            ..primitive.clone()
        };
        assert!(!MeshBytes::valid(mesh, outputs, &[bad]));
    }
}
