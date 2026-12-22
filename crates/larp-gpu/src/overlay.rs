//! Host-side panels blended over the completed back buffer, including frame
//! generation presents. While hidden, the present only reads one flag.
//! F9 and F10 share a drawing worker. The small notices fit around the
//! panels actually drawn on this frame.

pub mod advisor;
mod blend;
mod copy;
mod fit;
pub mod perf;
mod places;

pub use perf::settings_stats;
pub use places::{SettingsTransform, hide, settings_point, settings_point_is_current, settings_transform, show_settings};
pub(crate) use copy::record;
pub(crate) use places::{hide_alert, hide_corner, hide_top, show_notice, show_perf, show_progress, shown, top_shown};
pub use places::{hide_board, hide_toast, menu_shown, set_toast_anchor, show_board_painted, show_toast_painted, slide_toast};

/// A picture painted for one output, in place of a panel of text: RGB rows
/// top to bottom, and which of its pixels are drawn (`None`: all of them).
/// A pixel not drawn leaves the frame's own, so a picture can have any
/// shape (a notice with round ends).
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<[u8; 3]>,
    pub mask: Option<Vec<bool>>,
}

/// Paints the picture for an output `width` x `height`; `None` if it does
/// not fit. Called when the picture is shown or the output changes.
pub type Painter = std::sync::Arc<dyn Fn(u32, u32) -> Option<Image> + Send + Sync>;

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

/// The version of the running `vodka.exe`, for the panels. Set once at start.
static VERSION: OnceLock<String> = OnceLock::new();

pub fn set_version(version: &str) {
    let _ = VERSION.set(version.to_owned());
}

pub fn version() -> &'static str {
    VERSION.get().map_or("", String::as_str)
}

static PANEL_PERCENT: AtomicU32 = AtomicU32::new(100);

/// Resize the F9 panel on its next drawing, within 75% to 200%.
pub fn ask_panel_scale(percent: u32) {
    PANEL_PERCENT.store(percent.clamp(75, 200), Ordering::Relaxed);
}

/// The requested F9 size before fitting the panel to the output.
pub fn panel_scale() -> u32 {
    PANEL_PERCENT.load(Ordering::Relaxed)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum PanelPosition {
    #[default]
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl PanelPosition {
    pub fn from_index(index: u32) -> Self {
        match index {
            1 => Self::TopRight,
            2 => Self::BottomLeft,
            3 => Self::BottomRight,
            _ => Self::TopLeft,
        }
    }
}

static POSITION: AtomicU32 = AtomicU32::new(0);
static MENU_PERCENT: AtomicU32 = AtomicU32::new(100);
static OPACITY: AtomicU32 = AtomicU32::new(80);

pub fn ask_panel_position(position: PanelPosition) {
    POSITION.store(position as u32, Ordering::Relaxed);
}

pub fn panel_position() -> PanelPosition {
    PanelPosition::from_index(POSITION.load(Ordering::Relaxed))
}

pub fn ask_menu_scale(percent: u32) {
    MENU_PERCENT.store(percent.clamp(75, 115), Ordering::Relaxed);
}

pub fn menu_scale() -> u32 {
    MENU_PERCENT.load(Ordering::Relaxed)
}

pub fn ask_overlay_opacity(percent: u32) {
    OPACITY.store(percent.clamp(40, 100), Ordering::Relaxed);
}

pub fn overlay_opacity() -> u32 {
    OPACITY.load(Ordering::Relaxed)
}
