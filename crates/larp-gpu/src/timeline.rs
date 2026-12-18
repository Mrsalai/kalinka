//! What the title's threads, ours and the card do when, on one clock
//! (`LARP_TIMELINE=<folder>`, with `LARP_CARD_TIMES=1`).
//!
//! Sums say how much time each part takes, not which part the next one waits
//! for. This keeps the events themselves for [`LENGTH`] of the running world:
//! the title's lists opened and closed, their translation, its submissions
//! called, translated, sent and returned, the presents and frames, the fences
//! signalled and reached, and each host list's start and end on the card.
//! `events.tsv`: our clock in ticks (`# hz`), the kind, two numbers, a name.
//! Times on the card are in its own ticks; the `clock` events give pairs of
//! both clocks. `timeline.py` reads it.
//!
//! Lists take one timestamp at their start and one at their end here, not one
//! for each kind of work, so the frames are nearly those of a normal run.

use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const LENGTH: Duration = Duration::from_secs(12);
/// Draws a frame from which on the world runs, and how long it has to have.
const WORLD: u64 = 4500;
const BEFORE: Duration = Duration::from_secs(12);

struct Event {
    at: u64,
    kind: &'static str,
    a: u64,
    b: u64,
    name: Cow<'static, str>,
}

const OFF: u8 = 0;
const WAITS: u8 = 1;
const RUNS: u8 = 2;
const OVER: u8 = 3;
static STATE: AtomicU8 = AtomicU8::new(u8::MAX);
static EVENTS: Mutex<Vec<Event>> = Mutex::new(Vec::new());
static SINCE: Mutex<Option<Instant>> = Mutex::new(None);

fn folder() -> Option<&'static PathBuf> {
    static FOLDER: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOLDER.get_or_init(|| std::env::var_os("LARP_TIMELINE").filter(|v| !v.is_empty()).map(PathBuf::from)).as_ref()
}

#[cold]
fn first() -> u8 {
    let state = if folder().is_some() { WAITS } else { OFF };
    let _ = STATE.compare_exchange(u8::MAX, state, Relaxed, Relaxed);
    STATE.load(Relaxed)
}

fn state() -> u8 {
    match STATE.load(Relaxed) {
        u8::MAX => first(),
        s => s,
    }
}

/// Whether the run was asked for a timeline: lists then take few timestamps.
#[inline]
pub(crate) fn asked() -> bool {
    state() != OFF
}

#[inline]
fn runs() -> bool {
    state() == RUNS
}

fn now() -> u64 {
    let mut t = 0;
    // SAFETY: writes the one number.
    unsafe { windows_sys::Win32::System::Performance::QueryPerformanceCounter(&mut t) };
    t as u64
}

fn put(at: u64, kind: &'static str, a: u64, b: u64, name: Cow<'static, str>) {
    EVENTS.lock().unwrap_or_else(|e| e.into_inner()).push(Event { at, kind, a, b, name });
}

/// Something happens now.
#[inline]
pub(crate) fn event(kind: &'static str, a: u64, b: u64) {
    if runs() {
        put(now(), kind, a, b, Cow::Borrowed(""));
    }
}

/// [`event`] with a render phase, if one is recorded.
#[inline]
pub(crate) fn phase(kind: &'static str, a: u64) {
    if runs() {
        put(now(), kind, a, u64::from(crate::listcost::now()), Cow::Borrowed(""));
    }
}

/// A host list ran on the card from `start` to `end`, its ticks, in
/// submission `submission`.
pub(crate) fn card(start: u64, end: u64, submission: u64, name: &Cow<'static, str>) {
    if runs() {
        let name = if name.as_ref() == crate::cardzones::START { Cow::Borrowed("title") } else { name.clone() };
        put(start, "card", end, submission, name);
    }
}

/// A frame begins, or draws were counted: `draws` a frame. Starts and ends the recording.
pub(crate) fn frame(draws: u64) {
    match state() {
        WAITS if draws >= WORLD => {
            let mut since = SINCE.lock().unwrap_or_else(|e| e.into_inner());
            let at = *since.get_or_insert_with(Instant::now);
            if at.elapsed() >= BEFORE {
                *since = Some(Instant::now());
                EVENTS.lock().unwrap_or_else(|e| e.into_inner()).reserve(1 << 20);
                STATE.store(RUNS, Relaxed);
                tracing::info!("timeline: begins");
            }
        }
        RUNS => {
            event("frame", crate::frame::current(), 0);
            if let Some(host) = crate::host::host()
                && let Some((card, hz)) = host.queue_clock(0)
            {
                put(now(), "clock", card, hz, Cow::Borrowed(""));
            }
            let over = SINCE.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|s| s.elapsed() >= LENGTH);
            if over && STATE.compare_exchange(RUNS, OVER, Relaxed, Relaxed).is_ok() {
                let events = std::mem::take(&mut *EVENTS.lock().unwrap_or_else(|e| e.into_inner()));
                let _ = std::thread::Builder::new().name("timeline".into()).spawn(move || write(&events));
            }
        }
        _ => {}
    }
}

fn write(events: &[Event]) {
    use std::io::Write as _;
    let Some(folder) = folder() else { return };
    let mut hz = 0;
    // SAFETY: writes the one number.
    unsafe { windows_sys::Win32::System::Performance::QueryPerformanceFrequency(&mut hz) };
    let written = std::fs::create_dir_all(folder).and_then(|()| std::fs::File::create(folder.join("events.tsv"))).and_then(|f| {
        let mut out = std::io::BufWriter::new(f);
        writeln!(out, "# hz\t{hz}")?;
        for e in events {
            writeln!(out, "{}\t{}\t{}\t{}\t{}", e.at, e.kind, e.a, e.b, e.name)?;
        }
        out.flush()
    });
    match written {
        Ok(()) => tracing::info!(events = events.len(), "timeline: written"),
        Err(e) => tracing::warn!("timeline: not written: {e}"),
    }
}
