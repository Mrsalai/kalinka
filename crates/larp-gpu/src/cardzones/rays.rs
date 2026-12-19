//! Ray tracing's part of the card's time (`LARP_CARD_TIMES`): the programs
//! that trace, the passes around them that can be told by name, and the builds,
//! with what is built. A line of its own, as most of it is too light for the
//! heaviest forty.

use super::{times, pipeline};
use crate::pipeline::host::HostPipeline;
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// The layer's work for the builds, by its marks.
pub(crate) const DECODE: &str = "layer: indices and positions decoded for the builds";
pub(crate) const INSTANCES: &str = "layer: instances for the top levels";
pub(crate) const POSITIONS: &str = "layer: position copies for the builds";
pub(crate) const BOTTOMS: &str = "layer: bottom-level builds";
pub(crate) const TOPS: &str = "layer: top-level builds";
const BUILDS: [&str; 5] = [DECODE, INSTANCES, POSITIONS, BOTTOMS, TOPS];

/// What a program is here.
#[derive(Clone, PartialEq, Eq, Debug)]
enum Kind {
    /// It has a structure bound, or picks one from the view heap.
    Traces,
    /// Its name says it prepares rays or works on what they found.
    Around,
}

struct Program {
    kind: Kind,
    /// The name its container carries.
    name: String,
    dispatches: u64,
}

/// By the name of the mark. Those that are none of both are not here.
static PROGRAMS: Mutex<Option<HashMap<&'static str, Program>>> = Mutex::new(None);

/// Parts of the names of passes around the tracing.
const AROUND: [&str; 14] = [
    "RayBin", "RayTile", "RayBudget", "RayMiss", "RayRequest", "Raytrac", "Denois", "ScreenProbe", "IrradianceCache",
    "VBuffer", "RTShadow", "RTDistant", "ShadowTrace", "PreProjection",
];

fn kind(traces: bool, name: &str) -> Option<Kind> {
    if traces {
        Some(Kind::Traces)
    } else {
        AROUND.iter().any(|part| name.contains(part)).then_some(Kind::Around)
    }
}

/// `p`'s work goes under `mark` from now on.
pub(super) fn named(p: &HostPipeline, mark: &'static str) {
    if !times() || !p.compute {
        return;
    }
    let name = p.stages.iter().find_map(|s| s.shader.program_name()).unwrap_or("?").to_owned();
    if let Some(kind) = kind(traces(p), &name) {
        let mut programs = PROGRAMS.lock().unwrap_or_else(|e| e.into_inner());
        programs.get_or_insert_default().entry(mark).or_insert(Program { kind, name, dispatches: 0 });
    }
}

fn traces(p: &HostPipeline) -> bool {
    p.stages.iter().any(|s| s.plan.structures || s.heap_structures)
}

/// A dispatch of `p` is recorded. (Several behind one another are one stretch
/// between timestamps.)
#[inline]
pub(crate) fn dispatched(p: &HostPipeline) {
    if times() && traces(p) {
        let mark = pipeline(p);
        let mut programs = PROGRAMS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(program) = programs.as_mut().and_then(|all| all.get_mut(mark.as_ref())) {
            program.dispatches += 1;
        }
    }
}

const UPDATE: u32 = 0x20;
/// D3D12's build flags counted, and what the counts are called.
const FLAGS: [(u32, &str); 5] =
    [(0x4, "trace fast"), (0x8, "build fast"), (0x1, "updates to come"), (0x2, "to be compacted"), (0x10, "little memory")];

/// Builds of one level.
struct Level {
    builds: AtomicU64,
    updates: AtomicU64,
    by_flag: [AtomicU64; FLAGS.len()],
    /// Geometries or instances: all, and the most of one build.
    parts: AtomicU64,
    most: AtomicU64,
    triangles: AtomicU64,
}

/// Bottom levels, prebuilt ones built from their triangles, top levels.
static LEVELS: [Level; 3] = [const {
    Level {
        builds: AtomicU64::new(0),
        updates: AtomicU64::new(0),
        by_flag: [const { AtomicU64::new(0) }; FLAGS.len()],
        parts: AtomicU64::new(0),
        most: AtomicU64::new(0),
        triangles: AtomicU64::new(0),
    }
}; 3];
/// Records of the engine's that live for a frame, of those built.
static FOR_A_FRAME: AtomicU64 = AtomicU64::new(0);

/// A build is recorded, with D3D12's `flags`.
pub(crate) fn built(top: bool, prebuilt: bool, flags: u32, parts: u32, triangles: u64) {
    if !times() {
        return;
    }
    let level = &LEVELS[if top { 2 } else { usize::from(prebuilt) }];
    level.builds.fetch_add(1, Relaxed);
    level.updates.fetch_add(u64::from(flags & UPDATE != 0), Relaxed);
    for ((bit, _), n) in FLAGS.iter().zip(&level.by_flag) {
        n.fetch_add(u64::from(flags & bit != 0), Relaxed);
    }
    level.parts.fetch_add(u64::from(parts), Relaxed);
    level.most.fetch_max(u64::from(parts), Relaxed);
    level.triangles.fetch_add(triangles, Relaxed);
}

/// A record that lives for a frame is built (`LARP_NATIVE_RT=1` alone knows).
pub(crate) fn for_a_frame() {
    if times() {
        FOR_A_FRAME.fetch_add(1, Relaxed);
    }
}

fn level(level: &Level, name: &str, parts: &str, frames: f64) -> String {
    let take = |n: &AtomicU64| n.swap(0, Relaxed) as f64;
    let (builds, most) = (take(&level.builds), take(&level.most));
    let flags: Vec<String> = FLAGS
        .iter()
        .zip(&level.by_flag)
        .map(|((_, name), n)| (name, take(n) / frames))
        .filter(|(_, n)| *n > 0.0)
        .map(|(name, n)| format!("{name} {n:.2}"))
        .collect();
    format!(
        "{name} {:.2} (updates {:.2}; {}), {parts} {:.0} each on average, {most:.0} at most{}",
        builds / frames,
        take(&level.updates) / frames,
        if flags.is_empty() { "no flags".to_owned() } else { flags.join(", ") },
        take(&level.parts) / builds.max(1.0),
        match take(&level.triangles) {
            0.0 => String::new(),
            n => format!(", {:.0} triangles a frame", n / frames),
        }
    )
}

/// One kind of work of the report: ms a frame, stretches a frame, the longest,
/// its mark with the queue behind it.
pub(super) type Row = (f64, f64, f64, String);

/// The rows whose mark is `mark`, on either queue: ms and stretches a frame.
fn of(rows: &[Row], mark: &str) -> (f64, f64) {
    let is = |name: &str| name.strip_prefix(mark).is_some_and(|rest| rest.is_empty() || rest == " (compute queue)");
    rows.iter().filter(|r| is(&r.3)).fold((0.0, 0.0), |sum, r| (sum.0 + r.0, sum.1 + r.1))
}

/// What ran of `programs`, the heaviest first, and their sum in ms.
fn lines(rows: &[Row], programs: &mut HashMap<&'static str, Program>, which: &Kind, frames: f64) -> (f64, usize, String) {
    let mut ran: Vec<(f64, String)> = Vec::new();
    for (mark, p) in programs.iter_mut().filter(|(_, p)| p.kind == *which) {
        let (ms, stretches) = of(rows, mark);
        let dispatches = std::mem::take(&mut p.dispatches) as f64 / frames;
        if stretches > 0.0 {
            let times = if p.kind == Kind::Traces { format!("{dispatches:.1} dispatches") } else { format!("{stretches:.1} stretches") };
            ran.push((ms, format!("{} [{mark}] {ms:.3} in {times}", p.name)));
        }
    }
    ran.sort_by(|a, b| b.0.total_cmp(&a.0));
    let text: Vec<String> = ran.iter().map(|r| r.1.clone()).collect();
    (ran.iter().map(|r| r.0).sum(), ran.len(), if text.is_empty() { "none".into() } else { text.join("; ") })
}

pub(super) fn report(rows: &[Row], frames: f64) {
    let builds: Vec<String> = BUILDS
        .iter()
        .map(|mark| (mark, of(rows, mark)))
        .filter(|(_, (_, stretches))| *stretches > 0.0)
        .map(|(mark, (ms, stretches))| format!("{} {ms:.3} ({stretches:.1})", mark.trim_start_matches("layer: ")))
        .collect();
    let building: f64 = BUILDS.iter().map(|mark| of(rows, mark).0).sum();
    let mut programs = PROGRAMS.lock().unwrap_or_else(|e| e.into_inner());
    let programs = programs.get_or_insert_default();
    let (tracing_ms, n, tracing) = lines(rows, programs, &Kind::Traces, frames);
    let (around_ms, m, around) = lines(rows, programs, &Kind::Around, frames);
    tracing::info!(
        "ray tracing on the card (LARP_CARD_TIMES), ms a frame over {frames:.0} frames: {n} programs that trace \
         {tracing_ms:.3}; builds {building:.3}; {m} passes around them by name {around_ms:.3}. Tracing: {tracing}. Builds, ms \
         (stretches): {}. Around: {around}",
        if builds.is_empty() { "none".to_owned() } else { builds.join("; ") },
    );
    tracing::info!(
        "ray tracing structures built a frame: {}; {}; {}; of the engine's records for one frame {:.2}",
        level(&LEVELS[0], "bottom levels", "geometries", frames),
        level(&LEVELS[1], "prebuilt ones", "geometries", frames),
        level(&LEVELS[2], "top levels", "instances", frames),
        FOR_A_FRAME.swap(0, Relaxed) as f64 / frames,
    );
    crate::rt::pairs::report(frames);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_is_known_by_its_structure_or_its_name() {
        assert_eq!(kind(true, "CS_Anything"), Some(Kind::Traces));
        for name in ["scattering:CS_ClearRayBins", "CS_DenoiseShadowMaskLDSPacked", "CS_ScreenProbes_Inject", "CS_SortRayTiles"] {
            assert_eq!(kind(false, name), Some(Kind::Around), "{name}");
        }
        assert_eq!(kind(false, "CS_HistogramGather"), None);
    }

    #[test]
    fn rows_are_summed_over_both_queues_and_sorted() {
        let row = |ms: f64, n: f64, name: &str| (ms, n, 0.0, name.to_owned());
        let rows = [row(0.5, 1.0, "compute ab"), row(0.25, 2.0, "compute ab (compute queue)"), row(9.0, 9.0, "compute abc"), row(2.0, 1.0, "compute d")];
        assert_eq!(of(&rows, "compute ab"), (0.75, 3.0));
        let program = |name: &str, dispatches| Program { kind: Kind::Traces, name: name.into(), dispatches };
        let mut programs = HashMap::from([("compute ab", program("A", 20)), ("compute d", program("D", 10)), ("compute e", program("E", 0))]);
        let (ms, n, text) = lines(&rows, &mut programs, &Kind::Traces, 10.0);
        assert_eq!((ms, n), (2.75, 2));
        assert_eq!(text, "D [compute d] 2.000 in 1.0 dispatches; A [compute ab] 0.750 in 2.0 dispatches");
        assert_eq!(lines(&rows, &mut programs, &Kind::Around, 10.0).2, "none");
    }
}
