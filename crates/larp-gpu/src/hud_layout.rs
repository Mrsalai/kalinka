//! HUD placement (F10 → Picture). VODKA's ultrawide patches already lay
//! the HUD out at the screen edges, so this only adds the dynamic modes:
//! while the F9 performance panel shows in the top-left corner, the
//! top-left stats are drawn below it (down) or beside it (right). Nothing
//! else of the HUD moves.
//!
//! Each HUD widget's draws begin with a stencil quad whose UI transform
//! says where the widget is (`draw` `State::hud_shift`). The groups begun
//! by quads at the top left are the stats' rows; their draws are drawn with
//! the viewport and scissors moved by the panel's size, in the target's
//! pixels. Ported from Larp 1.3.1 v12 (`hud_layout`), moved per draw: in
//! VODKA the title draws its HUD into its own picture, with no interface
//! plane laid over it to move the stats in.
use std::collections::HashSet;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

/// The placement chosen: 2 dynamic screen edges down, 3 dynamic screen edges right, 4 down with the simple
/// F9 panel and right with the full one (the default), 5 the other way
/// round (the setting's values).
static MODE: AtomicU8 = AtomicU8::new(4);
/// The F9 panel's right and bottom edges as shares of the output (two
/// f32s; 0 while it is hidden or not in the top-left corner).
static FPS_PANEL: AtomicU64 = AtomicU64::new(0);

/// The HUD placement setting's value (the settings give the default,
/// Dyn FPS 1 Down/FPS 2 Right, when none is chosen).
pub fn ask_placement(value: f64) {
    MODE.store(mode_of(value), Ordering::Relaxed);
}

fn mode_of(value: f64) -> u8 {
    match value {
        v if v == 2.0 => 2,
        v if v == 3.0 => 3,
        v if v == 5.0 => 5,
        _ => 4,
    }
}

/// The F9 panel was drawn at `(x, y, w, h)` on an output `(width, height)`.
/// Only a panel in the top-left quarter can cover the stats.
pub(crate) fn note_fps_panel((x, y, w, h): (u32, u32, u32, u32), (width, height): (u32, u32)) {
    FPS_PANEL.store(fps_panel_value((x, y, w, h), (width, height)), Ordering::Relaxed);
}

/// The F9 panel is hidden.
pub(crate) fn clear_fps_panel() {
    FPS_PANEL.store(0, Ordering::Relaxed);
}

fn fps_panel_value((x, y, w, h): (u32, u32, u32, u32), (width, height): (u32, u32)) -> u64 {
    if width == 0 || height == 0 || x >= width / 2 || y >= height / 2 {
        return 0;
    }
    let right = ((x + w) as f32 / width as f32).min(1.0);
    let bottom = ((y + h) as f32 / height as f32).min(1.0);
    u64::from(right.to_bits()) | u64::from(bottom.to_bits()) << 32
}

fn fps_panel() -> Option<(f32, f32)> {
    let value = FPS_PANEL.load(Ordering::Relaxed);
    (value != 0).then(|| (f32::from_bits(value as u32), f32::from_bits((value >> 32) as u32)))
}

/// How far the stats move, as shares of the target's width and height:
/// `None` unless a dynamic mode is chosen and the F9 panel shows in the
/// top-left corner (then the HUD draws are looked at; otherwise not at all).
/// They start where the panel ends; their own margin from the screen's
/// edge becomes the gap to the panel.
pub(crate) fn stats_shift() -> Option<(f32, f32)> {
    let mode = MODE.load(Ordering::Relaxed);
    if mode < 2 {
        return None;
    }
    let full = crate::overlay::perf::size() == crate::overlay::perf::Size::Full;
    shift_for(mode, full, fps_panel())
}

/// The move for `mode` with the F9 panel at its full size (`full`) or its
/// simple one: FPS 1 is the simple panel (the first press of F9), FPS 2 the
/// full one (the second).
fn shift_for(mode: u8, full: bool, panel: Option<(f32, f32)>) -> Option<(f32, f32)> {
    let (right, bottom) = panel?;
    let down = match mode {
        2 => true,
        3 => false,
        4 => !full,
        5 => full,
        _ => return None,
    };
    Some(if down { (0.0, bottom) } else { (right, 0.0) })
}

/// How far out (in the UI target's NDC x, -1 left to 1 right) a widget's
/// translation must be to count as a corner widget.
const EDGE_TRANSLATION: f32 = 0.66;

/// Whether a translation (NDC, 1 at the top) is in the top quarter.
fn is_top(y: f32) -> bool {
    y.is_finite() && (0.5..=1.5).contains(&y)
}

/// Whether a HUD widget's stencil quad at UI translation `(x, y)` begins
/// one of the top-left stats' rows (the trace of VODKA 0.7.5 at 3440x1440:
/// three quads at x -1.01 to -1.07, y 0.96, 0.90 and 0.84).
fn is_stats((x, y): (f32, f32)) -> bool {
    x.is_finite() && x <= -EDGE_TRANSLATION && x >= -1.5 && is_top(y)
}

/// Whether a HUD draw that is not a stencil quad is at the stats by its own
/// UI transform: a stats row's place, but not the whole-screen transform
/// (-1, 1) that full-screen elements (fades, overlays) are drawn with.
pub(crate) fn is_stats_draw((x, y): (f32, f32)) -> bool {
    let whole_screen = (x + 1.0).abs() < 0.002 && (y - 1.0).abs() < 0.002;
    is_stats((x, y)) && !whole_screen && y < 0.995
}

/// A widget quad's place as one number: the corner of the screen it is in
/// (1 to 4; 0 is the start of a command list), not its exact translation. A widget that slides while it
/// shows (the workout panel at the bottom right, x 0.66 to 0.67 from frame
/// to frame) keeps its key, so the first stats icon's place after it is
/// still known (the lightning, alone at the squat rack).
pub(crate) fn quad_key((x, y): (f32, f32)) -> u32 {
    1 + u32::from(x >= 0.0) + 2 * u32::from(y >= 0.0)
}

/// Where the first stats row's icon has recently been drawn: the widget
/// quad it followed (its key) and its index among that quad's draws, plus
/// one (0: empty). Several are kept: the place changes when the HUD starts
/// to fade (run 8: index 9 and 5 by turns), and with only the last one the
/// heart was drawn unmoved for a frame at each change. Shared by all lists.
const PLACES: usize = 8;
static ICON_PLACES: [AtomicU64; PLACES] = [const { AtomicU64::new(0) }; PLACES];
static NEXT_PLACE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn place_value(key: u32, index: u32) -> u64 {
    u64::from(key) << 32 | u64::from(index.saturating_add(1))
}

/// The first stats row's icon was the `index`th draw after the quad `key`.
pub(crate) fn learn_icon_place(key: u32, index: u32) {
    let value = place_value(key, index);
    if ICON_PLACES.iter().any(|p| p.load(Ordering::Relaxed) == value) {
        return;
    }
    let slot = NEXT_PLACE.fetch_add(1, Ordering::Relaxed) % PLACES;
    ICON_PLACES[slot].store(value, Ordering::Relaxed);
    if trace_enabled() {
        tracing::info!(quad = key, index, "HUD: first stats icon place learned");
    }
}

/// Whether the `index`th draw after the quad `key` is a place where the
/// first stats row's icon has recently been drawn.
pub(crate) fn is_icon_place(key: u32, index: u32) -> bool {
    let value = place_value(key, index);
    ICON_PLACES.iter().any(|p| p.load(Ordering::Relaxed) == value)
}

/// Whether the `index`th draw after the quad `key` is the circle behind the
/// first stats row's icon: the draw just before the icon (run 8: the heart's
/// circle stayed behind when only its icon moved).
pub(crate) fn is_icon_circle_place(key: u32, index: u32) -> bool {
    is_icon_place(key, index.saturating_add(1))
}


/// A stencil quad was drawn at UI translation `(x, y)`: whether it begins
/// one of the stats' rows.
pub(crate) fn note_stencil(translation: (f32, f32)) -> bool {
    let stats = is_stats(translation);
    if trace_enabled() {
        trace(translation, stats);
    }
    stats
}

/// `LARP_HUD_TRACE=1`: a stencil quad whose UI transform could not be read
/// (logged a few times).
pub(crate) fn note_stencil_unread() {
    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if trace_enabled() && COUNT.fetch_add(1, Ordering::Relaxed) < 5 {
        tracing::info!("HUD: stencil quad drawn, its UI transform could not be read");
    }
}

/// `LARP_HUD_TRACE=1`: log each HUD widget's stencil quad translation once,
/// with whether it begins a stats row, and each move made of the stats.
pub(crate) fn tracing() -> bool {
    trace_enabled()
}

/// `LARP_HUD_TRACE=1`, while the stats move: each kind of HUD draw once
/// (its shaders, its root parameters, its UI translation to two decimals,
/// its texture, whether it is a stencil quad, in a stats group, or moved on
/// its own as a stats icon), in the
/// order first seen, to find a draw that stays behind.
pub(crate) fn trace_draw(
    shaders: &str,
    layout: &str,
    translation: Option<(f32, f32)>,
    source: Option<usize>,
    stencil: bool,
    group: bool,
    icon: bool,
) {
    static SEEN: std::sync::Mutex<Option<HashSet<String>>> = std::sync::Mutex::new(None);
    let t = translation.map(|(x, y)| ((x * 100.0).round() / 100.0, (y * 100.0).round() / 100.0));
    let source = source.map(|s| format!("{s:#x}")).unwrap_or_default();
    let key = format!("{shaders} {layout} {t:?} {source} {stencil} {group} {icon}");
    let Ok(mut seen) = SEEN.lock() else { return };
    let seen = seen.get_or_insert_with(Default::default);
    if seen.len() < 3000 && seen.insert(key) {
        tracing::info!(shaders, roots = layout, translation = ?t, source = %source, stencil, stats_group = group, moved_alone = icon, "HUD: draw");
    }
}

/// `LARP_HUD_TRACE=1`: every draw into the HUD's target, in order, for a
/// few frames (no line left out), from 3 seconds after the first stats
/// move: list, thread, shaders, root parameters, translation, texture, and
/// whether it was moved. To read the exact order a frame draws its HUD in.
pub(crate) fn record_draw(
    list: usize,
    target: usize,
    shaders: &str,
    layout: &str,
    translation: Option<(f32, f32)>,
    source: Option<usize>,
    moved: bool,
) {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    static LEFT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1500);
    static SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let _ = target;
    let start = *START.get_or_init(std::time::Instant::now);
    if start.elapsed().as_secs() < 3 {
        return;
    }
    if LEFT.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1)).is_err() {
        return;
    }
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let t = translation.map(|(x, y)| ((x * 100.0).round() / 100.0, (y * 100.0).round() / 100.0));
    let source = source.map(|s| format!("{s:#x}")).unwrap_or_default();
    let thread = format!("{:?}", std::thread::current().id());
    tracing::info!(
        seq,
        list = %format!("{list:#x}"),
        thread = %thread,
        shaders,
        roots = layout,
        translation = ?t,
        source = %source,
        moved,
        "HUD: frame draw"
    );
}

fn trace_enabled() -> bool {
    static TRACE: OnceLock<bool> = OnceLock::new();
    *TRACE.get_or_init(|| std::env::var("LARP_HUD_TRACE").is_ok_and(|v| v.trim() == "1"))
}

fn trace((x, y): (f32, f32), stats: bool) {
    static SEEN: std::sync::Mutex<Option<HashSet<(i32, i32)>>> = std::sync::Mutex::new(None);
    let key = ((x * 100.0).round() as i32, (y * 100.0).round() as i32);
    let Ok(mut seen) = SEEN.lock() else { return };
    let seen = seen.get_or_insert_with(Default::default);
    if seen.len() < 2000 && seen.insert(key) {
        tracing::info!(x, y, stats, "HUD: stencil quad");
    }
}

/// `LARP_HUD_TRACE=1`: a stats draw was moved `shift` pixels on a target of
/// `size` (logged when the move changes).
pub(crate) fn trace_shift(size: (u32, u32), shift: (f32, f32)) {
    if !trace_enabled() {
        return;
    }
    static LAST: std::sync::Mutex<Option<(u32, u32, i32, i32)>> = std::sync::Mutex::new(None);
    let now = (size.0, size.1, shift.0.round() as i32, shift.1.round() as i32);
    let Ok(mut last) = LAST.lock() else { return };
    if *last != Some(now) {
        tracing::info!(target_w = size.0, target_h = size.1, dx = now.2, dy = now.3, "HUD: stats moved");
        *last = Some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel(rect: (u32, u32, u32, u32), out: (u32, u32)) -> Option<(f32, f32)> {
        let v = fps_panel_value(rect, out);
        (v != 0).then(|| (f32::from_bits(v as u32), f32::from_bits((v >> 32) as u32)))
    }

    #[test]
    fn the_setting_values_choose_the_modes() {
        assert_eq!(mode_of(0.0), 4); // the old "centered": the default now
        assert_eq!(mode_of(1.0), 4); // the old "screen edges": the default now
        assert_eq!(mode_of(2.0), 2);
        assert_eq!(mode_of(3.0), 3);
        assert_eq!(mode_of(4.0), 4);
        assert_eq!(mode_of(5.0), 5);
        assert_eq!(mode_of(f64::NAN), 4);
    }

    #[test]
    fn only_a_top_left_panel_moves_the_stats() {
        assert!(panel((2820, 20, 600, 300), (3440, 1440)).is_none());
        assert!(panel((20, 1120, 600, 300), (3440, 1440)).is_none());
        assert!(panel((20, 20, 600, 300), (0, 0)).is_none());
        assert!(panel((20, 20, 600, 300), (3440, 1440)).is_some());
    }

    /// A 600x300 panel 20 px in on 3440x1440: down moves the stats by its
    /// bottom edge, right by its right edge; the other modes and no panel
    /// do nothing.
    #[test]
    fn the_stats_start_where_the_panel_ends() {
        let p = panel((20, 20, 600, 300), (3440, 1440));
        let down = (0.0, 320.0 / 1440.0);
        let right = (620.0 / 3440.0, 0.0);
        let near = |a: Option<(f32, f32)>, b: (f32, f32)| a.is_some_and(|a| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6);
        for full in [false, true] {
            assert!(near(shift_for(2, full, p), down));
            assert!(near(shift_for(3, full, p), right));
            assert_eq!(shift_for(0, full, p), None);
            assert_eq!(shift_for(1, full, p), None);
            assert_eq!(shift_for(2, full, None), None);
        }
        // FPS 1 (simple) down, FPS 2 (full) right; and the other way round.
        assert!(near(shift_for(4, false, p), down));
        assert!(near(shift_for(4, true, p), right));
        assert!(near(shift_for(5, false, p), right));
        assert!(near(shift_for(5, true, p), down));
    }

    /// The quads of the VODKA 0.7.5 trace: the three stats rows count,
    /// the money (top right) and the radar (bottom left) do not.
    #[test]
    fn a_draw_at_the_stats_moves_but_not_a_whole_screen_one() {
        assert!(is_stats_draw((-1.005, 0.955)));
        assert!(is_stats_draw((-1.07, 0.84)));
        assert!(!is_stats_draw((-1.0, 1.0)));
        assert!(!is_stats_draw((-1.0005, 0.9995)));
        assert!(!is_stats_draw((0.95, 0.95)));
        assert!(!is_stats_draw((-0.98, -0.63)));
    }

    /// The frame of the VODKA trace (run 7): the radar quad, then nine of
    /// its draws, then the heart's icon (its 10th, index 9), then the first
    /// stats quad. The icon's place is learned; other places are not icons.
    #[test]
    fn the_first_stats_icon_place_is_learned_from_the_radar_group() {
        let radar = quad_key((-0.978_395, -0.629_629_6));
        assert_ne!(radar, quad_key((-1.005, 0.955)));
        learn_icon_place(radar, 9);
        assert!(is_icon_place(radar, 9));
        // The place while the HUD fades: both are kept, so neither frame
        // draws the heart unmoved.
        learn_icon_place(radar, 5);
        assert!(is_icon_place(radar, 9) && is_icon_place(radar, 5));
        learn_icon_place(radar, 9);
        assert!(!is_icon_place(radar, 1)); // the radar map
        assert!(!is_icon_place(radar, 8));
        assert!(!is_icon_place(quad_key((0.946, 0.885)), 9)); // the money's quad
        // A sliding widget keeps its key; widgets in other corners do not share it.
        assert_eq!(quad_key((0.6636, -0.7704)), quad_key((0.6737, -0.7778)));
        assert_ne!(quad_key((0.6636, -0.7704)), radar);
        assert_ne!(quad_key((0.6636, -0.7704)), quad_key((0.946, 0.885)));
        // The start of a list (key 0): the lightning alone at the squat rack,
        // its circle and icon the list's first draws, before its quad.
        learn_icon_place(0, 1);
        assert!(is_icon_place(0, 1) && is_icon_circle_place(0, 0));
        assert!(!is_icon_place(radar, 1));
        assert!(is_icon_circle_place(radar, 8)); // the circle, just before the icon
        assert!(!is_icon_circle_place(radar, 9));
        assert!(!is_icon_circle_place(radar, 7));
    }

    #[test]
    fn only_the_top_left_rows_are_the_stats() {
        assert!(is_stats((-1.005_246_9, 0.955_555_56)));
        assert!(is_stats((-1.046_913_6, 0.9)));
        assert!(is_stats((-1.071_913_6, 0.844_444_45)));
        assert!(!is_stats((0.946_373_46, 0.955_555_56)));
        assert!(!is_stats((0.946_373_46, 0.885_185_2)));
        assert!(!is_stats((-0.978_395, -0.629_629_6)));
        assert!(!is_stats((-0.5, 0.95)));
        assert!(!is_stats((f32::NAN, 0.95)));
        assert!(!is_stats((-7.0, 0.95)));
    }
}
