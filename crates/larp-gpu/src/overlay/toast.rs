//! Timed Xbox-style achievement unlock notifications drawn at the bottom
//! center of the output ([`super::Place::Toast`]).
//!
//! Multiple simultaneous unlocks queue and display sequentially so no unlock
//! is lost. While idle, no thread wakes and no panel is shown.

use std::collections::VecDeque;
use std::sync::{Condvar, LazyLock, Mutex, Once};
use std::time::{Duration, Instant};

use super::{Band, Panel, Row, Span, Tone};

/// Columns of the achievement unlock toast card.
const TOAST_COLUMNS: u16 = 54;
/// How long each achievement toast remains on screen.
const DISPLAY_FOR: Duration = Duration::from_secs(5);
/// Short gap between back-to-back toasts so each pop is distinct.
const GAP_BETWEEN: Duration = Duration::from_millis(350);

/// An achievement unlock notification queued for on-screen display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AchievementToast {
    /// Display title of the achievement.
    pub title: String,
    /// Secondary subtitle (e.g. description or Xbox ID / gamerscore).
    pub subtitle: String,
    /// Total achievements unlocked so far (after this unlock).
    pub unlocked_count: usize,
    /// Total known achievements for the title.
    pub total_count: usize,
    /// Optional gamerscore value (shown as `25G` when present).
    pub gamerscore: Option<u32>,
    /// True for the Platinum / 100% completion achievement.
    pub platinum: bool,
}

struct QueueState {
    pending: VecDeque<AchievementToast>,
}

static STATE: LazyLock<(Mutex<QueueState>, Condvar)> = LazyLock::new(|| {
    (
        Mutex::new(QueueState { pending: VecDeque::new() }),
        Condvar::new(),
    )
});

static WORKER: Once = Once::new();

fn start_worker() {
    WORKER.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("vodka-achievement-toast".into())
            .spawn(worker_loop);
    });
}

fn worker_loop() {
    let (lock, cv) = &*STATE;
    loop {
        let next = {
            let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
            while state.pending.is_empty() {
                state = cv.wait(state).unwrap_or_else(|e| e.into_inner());
            }
            state.pending.pop_front()
        };
        let Some(toast) = next else { continue };
        super::show_toast(build_panel(&toast));
        let deadline = Instant::now() + DISPLAY_FOR;
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            std::thread::sleep(left.min(Duration::from_millis(250)));
        }
        super::hide_toast();
        let has_more = !lock.lock().unwrap_or_else(|e| e.into_inner()).pending.is_empty();
        if has_more {
            std::thread::sleep(GAP_BETWEEN);
        }
    }
}

/// Queues an achievement unlock toast for display over the game.
pub fn push(toast: AchievementToast) {
    start_worker();
    let (lock, cv) = &*STATE;
    lock.lock().unwrap_or_else(|e| e.into_inner()).pending.push_back(toast);
    cv.notify_one();
}

/// Truncates `text` to at most `max_chars` characters with an ASCII ellipsis.
fn clip(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_owned();
    }
    if max_chars <= 3 {
        return text.chars().take(max_chars).collect();
    }
    let mut out: String = text.chars().take(max_chars - 3).collect();
    out.push_str("...");
    out
}

/// Builds the overlay panel for an achievement unlock toast.
pub fn build_panel(toast: &AchievementToast) -> Panel {
    let width = usize::from(TOAST_COLUMNS);
    let badge = if toast.platinum { "PLATINUM UNLOCKED" } else { "ACHIEVEMENT UNLOCKED" };
    let mut right = String::new();
    if let Some(g) = toast.gamerscore {
        right.push_str(&format!("{g}G  "));
    }
    if toast.total_count > 0 {
        right.push_str(&format!("{}/{}", toast.unlocked_count, toast.total_count));
    }
    let right_col = TOAST_COLUMNS.saturating_sub(right.chars().count() as u16 + 1);

    let title_spans = {
        let mut s = vec![Span {
            column: 1,
            text: badge.to_owned(),
            tone: if toast.platinum { Tone::Now } else { Tone::Heading },
        }];
        if !right.is_empty() && right_col > (badge.len() as u16 + 2) {
            s.push(Span { column: right_col, text: right, tone: Tone::Value });
        }
        s
    };

    let mut rows = vec![
        Row { band: Band::Title, spans: title_spans },
        Row { band: Band::Rule, spans: Vec::new() },
        Row {
            band: Band::Plain,
            spans: vec![Span {
                column: 1,
                text: clip(&toast.title, width - 2),
                tone: Tone::Value,
            }],
        },
    ];

    if !toast.subtitle.is_empty() {
        rows.push(Row {
            band: Band::Plain,
            spans: vec![Span {
                column: 1,
                text: clip(&toast.subtitle, width - 2),
                tone: Tone::Text,
            }],
        });
    }

    let fill_color = if toast.platinum { [0x4a, 0xde, 0x80] } else { [0xf9, 0x73, 0x16] };
    let ratio = if toast.total_count > 0 {
        ((toast.unlocked_count.min(toast.total_count) as u64 * u64::from(u16::MAX))
            / toast.total_count as u64) as u16
    } else {
        u16::MAX
    };
    rows.push(Row {
        band: Band::Meter { parts: vec![(ratio.max(2048), fill_color)], mark: None, thick: 4 },
        spans: Vec::new(),
    });
    rows.push(Row {
        band: Band::Plain,
        spans: vec![Span {
            column: 1,
            text: "F10 -> Achievements to view all".to_owned(),
            tone: Tone::Dim,
        }],
    });

    Panel { columns: TOAST_COLUMNS, rows }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toast_panel_fits_within_column_budget() {
        let panel = build_panel(&AchievementToast {
            title: "A Very Long Achievement Title That Should Be Cleanly Ellipsized When Too Wide".into(),
            subtitle: "ID #12 · Unlocked in grand theft auto vi".into(),
            unlocked_count: 12,
            total_count: 55,
            gamerscore: Some(25),
            platinum: false,
        });
        assert_eq!(panel.columns, TOAST_COLUMNS);
        for row in &panel.rows {
            for span in &row.spans {
                let end = span.column as usize + span.text.chars().count();
                assert!(end <= panel.columns as usize, "span overflows panel: {span:?}");
            }
        }
    }
}
