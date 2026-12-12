//! The count of loaded mods, across the bottom of the picture while the
//! title loads: "Mods loaded", "loaded / found" and a bar, as the pipelines'
//! progress has at the top.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use super::{Band, Panel, Row, Span, Tone};

/// The shortest time the panel is on the screen. Past it, the panel stays
/// until the title gets its input (`crate::pipeline::holding_input`).
const SHOWN_FOR: Duration = Duration::from_secs(12);

/// When the panel was first in a presented picture. Mods load well before
/// there is a window, so its time on the screen counts from here.
static FIRST_PRESENTED: OnceLock<Instant> = OnceLock::new();

pub(super) fn presented() {
    FIRST_PRESENTED.get_or_init(Instant::now);
}

/// Shows how many of `of` mods are loaded until the title has loaded;
/// nothing with no mods. `loaded` is asked again while the panel shows: a
/// plugin host loads its own mods later.
pub fn show(of: usize, loaded: impl Fn() -> usize + Send + 'static) {
    if of == 0 {
        return;
    }
    let spawned = std::thread::Builder::new().name("larp-mods-progress".into()).spawn(move || {
        let mut shown = None;
        loop {
            let now = loaded().min(of);
            if shown != Some(now) {
                shown = Some(now);
                super::show_at_bottom(panel(now, of));
            }
            std::thread::sleep(Duration::from_millis(250));
            let seen = FIRST_PRESENTED.get().is_some_and(|at| at.elapsed() >= SHOWN_FOR);
            if seen && !crate::pipeline::holding_input() {
                super::hide_bottom();
                return;
            }
        }
    });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "mods: no thread to show their count");
    }
}

fn panel(loaded: usize, of: usize) -> Panel {
    const COLUMNS: u16 = 40;
    let count = format!("{loaded} / {of}");
    let filled = (loaded * usize::from(u16::MAX) / of) as u16;
    Panel {
        columns: COLUMNS,
        rows: vec![
            Row {
                band: Band::Plain,
                spans: vec![
                    Span { column: 0, text: "Mods loaded".into(), tone: Tone::Text },
                    Span { column: COLUMNS - count.len() as u16, text: count, tone: Tone::Value },
                ],
            },
            Row {
                band: Band::Meter { parts: vec![(filled, super::accent_rgb())], mark: None, thick: 4 },
                spans: Vec::new(),
            },
        ],
    }
}
