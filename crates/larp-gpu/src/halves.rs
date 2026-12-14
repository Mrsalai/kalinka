//! Buffer views a translated program moves 16-bit halves through as
//! unsigned integers (`larp_shader::emit::HostShader::half_views`).
//! The translation reads and writes such a view
//! through an unsigned handle, which an unsigned 16-bit view (the title's
//! `R16G16B16A16_UINT` and `R16_UINT` buffers) carries as it is. A 16-bit
//! float or signed buffer view at such a place is shown to the program as
//! the unsigned format of the same layout ([`twin`], made in a single slot
//! of the stage's list by `crate::draw`, `table_lists`); the title's own
//! slot keeps the title's format for the programs that read it as floats.

#[cfg(feature = "diagnostics")]
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use crate::descriptor::View;

/// D3D12's buffer dimension, in a view description's second word (shader
/// resource and unordered access alike) and in a resource description's
/// first.
const BUFFER: u32 = 1;

/// The format of `view` if it is a typed buffer view.
fn buffer_format(view: &View) -> Option<u32> {
    match view {
        View::Shader(_, Some(desc)) | View::Unordered(_, _, Some(desc)) if desc[1] == BUFFER => {
            Some(desc[0])
        }
        View::Placed(_, resource, desc) if resource[0] == BUFFER && desc[1] == BUFFER => Some(desc[0]),
        _ => None,
    }
    .filter(|&f| f != 0)
}

/// The unsigned integer format with the layout of a 16-bit float or signed
/// integer format of one, two or four channels.
fn unsigned_twin(format: u32) -> Option<u32> {
    match format {
        // R16G16B16A16_FLOAT and _SINT: R16G16B16A16_UINT.
        10 | 14 => Some(12),
        // R16G16_FLOAT and _SINT: R16G16_UINT.
        34 | 38 => Some(36),
        // R16_FLOAT and _SINT: R16_UINT.
        54 | 59 => Some(57),
        _ => None,
    }
}

/// The 16-bit unsigned formats, which carry the integers as they are.
const UNSIGNED: [u32; 3] = [12, 36, 57];

/// `view` as a program that moves halves through it is shown it: a buffer
/// view in a 16-bit float or signed format, in the unsigned format of the
/// same layout (the same elements, every 16-bit pattern read and stored as
/// it is). `None` for every other view.
pub(crate) fn twin(view: &View) -> Option<View> {
    let unsigned = unsigned_twin(buffer_format(view)?)?;
    with_format(view, unsigned)
}

/// A packed fog or water tile is one R32 word. Keep the title's slot intact and
/// reinterpret only its typed R32 view for this stage. A non-raw
/// R32_TYPELESS SRV would otherwise be made R32_FLOAT by typeless_as_float.
pub(crate) fn packed_twin(view: &View) -> Option<View> {
    if !matches!(buffer_format(view)?, 39 | 41 | 43) {
        return None;
    }
    // The D3D12 buffer description's Flags are at word 8 for both kinds.
    // StructureByteStride is at word 7 for an SRV and 5 for a UAV.
    let (words, stride): (&[u32], usize) = match view {
        View::Shader(_, Some(d)) => (d, 7),
        View::Unordered(_, _, Some(d)) => (d, 5),
        View::Placed(uav, _, d) => (d, if *uav { 5 } else { 7 }),
        _ => return None,
    };
    if words[8] & 1 != 0 || words[stride] != 0 {
        return None;
    }
    with_format(view, 42) // R32_UINT
}

fn with_format(view: &View, unsigned: u32) -> Option<View> {
    let mut view = view.clone();
    match &mut view {
        View::Shader(_, Some(desc)) | View::Unordered(_, _, Some(desc)) => desc[0] = unsigned,
        View::Placed(_, _, desc) => desc[0] = unsigned,
        _ => return None,
    }
    Some(view)
}

#[test]
fn packed_tile_twins_only_change_r32_buffer_formats() {
    for format in [39, 41, 43] {
        let desc = [format, BUFFER, 0, 0, 3, 0, 7200, 0, 0, 0];
        let mut want = desc;
        want[0] = 42;
        let srv = View::Shader(11, Some(desc));
        let uav = View::Unordered(12, 13, Some(desc));
        assert_eq!(packed_twin(&srv), Some(View::Shader(11, Some(want))));
        assert_eq!(packed_twin(&uav), Some(View::Unordered(12, 13, Some(want))));
        assert_eq!(buffer_format(&srv), Some(format));
        assert_eq!(buffer_format(&uav), Some(format));
        assert!(twin(&srv).is_none());
        let mut placed = [0; 16];
        placed[..10].copy_from_slice(&desc);
        let mut resource = [0; 14];
        resource[0] = BUFFER;
        let view = View::Placed(false, resource, placed);
        placed[0] = 42;
        assert_eq!(packed_twin(&view), Some(View::Placed(false, resource, placed)));
    }
    for (format, dimension) in [(42, BUFFER), (54, BUFFER), (41, 4)] {
        let desc = [format, dimension, 0, 0, 0, 0, 0, 0, 0, 0];
        assert!(packed_twin(&View::Shader(11, Some(desc))).is_none());
    }
    let raw = [39, BUFFER, 0, 0, 0, 0, 0, 0, 1, 0];
    let structured = [39, BUFFER, 0, 0, 0, 4, 0, 4, 0, 0];
    for desc in [raw, structured] {
        assert!(packed_twin(&View::Shader(11, Some(desc))).is_none());
        assert!(packed_twin(&View::Unordered(12, 13, Some(desc))).is_none());
    }
}

/// What a half place's view is, counted by [`looked`]: a 16-bit unsigned
/// view (used as it is), a view with an unsigned twin, or another view
/// (none at the place, or not a typed buffer view, or of another format:
/// the integers move unconverted, where the console would convert them).
pub(crate) fn looked(view: Option<&View>) -> Option<View> {
    add(N::Looked, 1);
    let format = view.and_then(buffer_format);
    #[cfg(feature = "diagnostics")]
    FORMATS[format.map_or(0, |f| f.min(255)) as usize].fetch_add(1, Relaxed);
    match format {
        Some(f) if UNSIGNED.contains(&f) => None,
        Some(f) => {
            let twin = view.and_then(twin);
            if twin.is_none() {
                add(N::Unhandled, 1);
                once(f);
            }
            twin
        }
        None => {
            if view.is_some() {
                add(N::Unhandled, 1);
                once(0);
            }
            None
        }
    }
}

/// Said once: a program moves halves through a view the integers do not
/// serve as the console's conversion would (`format` 0: not a typed buffer
/// view).
fn once(format: u32) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        tracing::warn!(
            format,
            "16-bit halves: a program moves them as unsigned integers through a view that is no 16-bit float, signed \
             or unsigned buffer view (format 0: not a typed buffer view): they are read and written unconverted, \
             where the console converts them by the view's format"
        );
    });
}

/// A translation that moves halves through table places: said once per
/// program, and counted.
pub(crate) fn translated(hash: &str, stage: &str, host: &larp_shader::emit::HostShader) {
    if host.half_views.is_empty() {
        return;
    }
    add(N::Programs, 1);
    add(N::Places, host.half_views.len() as u64);
    add(N::Accesses, u64::from(host.half_accesses));
    tracing::debug!(
        stage,
        hash,
        places = ?host.half_views,
        accesses = host.half_accesses,
        "16-bit halves: the shader moves them through table views as unsigned integers (places: root parameter, \
         dword)"
    );
}

/// Counts: since the start unless said.
#[derive(Clone, Copy)]
pub(crate) enum N {
    /// Programs translated that name half places, their places, their
    /// accesses lowered as unsigned integers.
    Programs,
    Places,
    Accesses,
    /// Per frame: stage binds of such programs, half places looked at,
    /// unsigned twins made, lists made afresh for them (not kept for other
    /// stages).
    Binds,
    Looked,
    Twins,
    Fresh,
    /// Half places whose view no integer handle serves exactly.
    Unhandled,
}
#[cfg(feature = "diagnostics")]
const COUNTS: usize = 8;
#[cfg(feature = "diagnostics")]
static COUNT: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

#[inline]
pub(crate) fn add(_n: N, _by: u64) {
    #[cfg(feature = "diagnostics")]
    COUNT[_n as usize].fetch_add(_by, Relaxed);
}

/// Half places looked at, by the format of their view (0: none, or not a
/// typed buffer view; 255: 255 and above), since the start.
#[cfg(feature = "diagnostics")]
static FORMATS: [AtomicU64; 256] = [const { AtomicU64::new(0) }; 256];

/// The diagnostics report's line.
#[cfg(feature = "diagnostics")]
pub(crate) fn report(frames: f64) {
    let at = |n: N| COUNT[n as usize].load(Relaxed);
    let per_frame = |n: N| COUNT[n as usize].swap(0, Relaxed) as f64 / frames.max(1.0);
    let formats: Vec<String> = FORMATS
        .iter()
        .enumerate()
        .filter_map(|(f, n)| {
            let n = n.load(Relaxed);
            (n > 0).then(|| format!("{f}: {n}"))
        })
        .collect();
    tracing::debug!(
        "  halves through 16-bit views: programs naming half places {} ({} places, {} accesses as unsigned integers); \
         per frame: binds {:.1}, places looked at {:.1}, unsigned twins made {:.1}, lists made afresh {:.1}; views at \
         half places by format since the start (0: none or not a typed buffer view): {}; not served exactly {}",
        at(N::Programs),
        at(N::Places),
        at(N::Accesses),
        per_frame(N::Binds),
        per_frame(N::Looked),
        per_frame(N::Twins),
        per_frame(N::Fresh),
        if formats.is_empty() { "none".into() } else { formats.join(", ") },
        at(N::Unhandled),
    );
}
