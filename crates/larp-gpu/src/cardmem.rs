//! The card's memory as one budget for the whole layer: what the system
//! allows, what the layer aims to stay under, and what each pool may be
//! asked to give up for it.
//!
//! The system accounts a budget of the card's own memory to the process and
//! does not refuse what goes past it: it moves the excess to the PC's
//! memory, the card then reads it from there, and frames take seconds until
//! the device is removed (two release runs on a card with a budget of
//! 7.1 GB, as a Series S: 11.8 and 13.6 GB in use at the removal). Nothing
//! of the title's sizes itself by the host's card (its budgets are constants
//! by console), so the bound is the layer's to keep. `crate::hostmem` is
//! the account of what each pool holds; this module is what is done with it.
//!
//! **The figures.** The system's budget and use ([`figures`]) are asked once
//! a frame and held: every reader in a frame goes by the same figures, and
//! a copy made on a title thread costs no call into the system. The launch
//! may name a lower budget (`larp run --card-budget`, [`ask`]): for a
//! card other programs share, and for a run on a large card that is to
//! behave as a small one.
//!
//! **The target** is the budget less a margin ([`Figures::target`]): the
//! system's budget moves by hundreds of MB while a title runs, and what no
//! pool names (the runtime's and the driver's own) grows with it. The layer
//! aims to keep the use at or under the target.
//!
//! **The classes.** A pool is of one class ([`Class`]), which says what is
//! done with it when the use nears the target, in this order:
//! - a cache is dropped (the kept mip textures, `crate::mips` `Store::trim`;
//!   free space of the layer's heaps);
//! - what can be placed in the PC's memory instead is placed there
//!   ([`may_place`], asked when a copy is made);
//! - the title's own demand is left to the title, which bounds it by its
//!   stream budget: that budget stepped down while the world ran had the
//!   title retry refused loads tens of thousands of times a frame and shed
//!   slowly, so nothing here moves it; the player can ask for coarser
//!   streamed textures (the texture detail, [`ask_texture_drop`]), and the
//!   streaming pressure ([`Pressure`]) thins far textures first while the
//!   pool refuses or the card reaches its pressure threshold, which the title then
//!   streams by its own level choice;
//! - the rest is required and is never refused.
//!
//! What was given up is counted in every build and said with the account's
//! line ([`line`]).

use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use crate::hostmem::Pool;

pub(crate) mod placeline;

/// What may be done with a pool's memory when the use nears the target
/// (module comment), in the order it is done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Class {
    /// Held to save work, made again from what the title or the layer still
    /// has: dropped first.
    Cache = 0,
    /// On the card for speed, with a variant in the PC's memory.
    Placeable,
    /// What the title streams, bounded by its own stream budget.
    TitleDemand,
    /// What the title's frame cannot do without.
    Required,
}

/// Every class, in [`Class`]'s order, with its name in the line.
pub(crate) const CLASSES: [(Class, &str); 4] = [
    (Class::Cache, "cache"),
    (Class::Placeable, "placeable"),
    (Class::TitleDemand, "the title's streaming"),
    (Class::Required, "required"),
];

/// The class of `pool`'s memory on the card. The streamed textures are two
/// classes in one pool: the kept ones are a cache, counted apart by the
/// caller (`crate::mips::kept_bytes`).
pub(crate) fn class(pool: Pool) -> Class {
    match pool {
        Pool::Streamed | Pool::Geometry => Class::TitleDemand,
        Pool::Copies | Pool::Bind => Class::Placeable,
        Pool::Textures
        | Pool::FedHeap
        | Pool::RayTracing
        | Pool::FrameGen
        | Pool::Sharpen
        | Pool::RayReconstruction
        | Pool::Upload
        | Pool::ReadBack
        | Pool::Diagnostics
        | Pool::AliasPool => Class::Required,
    }
}

/// The budget the launch asked for, in bytes; 0: the system's.
static ASKED: AtomicU64 = AtomicU64::new(0);

/// The launch names a budget of the card's memory (`larp run
/// --card-budget`), in bytes: it takes the place of the system's where it
/// is lower. Call before the title runs.
pub fn ask(budget: Option<u64>) {
    ASKED.store(budget.unwrap_or(0), Relaxed);
    if let Some(b) = budget {
        tracing::info!("card memory: budget {} MB (--card-budget); the lower of it and the system's holds", b >> 20);
    }
}

/// The card's memory as the layer goes by it, in bytes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Figures {
    /// The budget: the system's, or the launch's where that is lower.
    pub(crate) budget: u64,
    /// The system's own budget.
    pub(crate) system: u64,
    /// The card's own memory in use, by the system's count.
    pub(crate) used: u64,
}

impl Figures {
    /// What the layer aims to stay under: the budget less a thirty-second
    /// of it, at least [`MARGIN_LEAST`].
    /// (LarpCity PR #5691.)
    pub(crate) fn target(&self) -> u64 {
        self.budget.saturating_sub((self.budget / 32).max(MARGIN_LEAST))
    }

    /// The free space the streamed textures' heaps are held at while the
    /// use is near the target (`crate::mips` `Store::trim`): what the
    /// textures of the next frames take with no heap made. A sixteenth of
    /// the budget, between [`RESERVE_LEAST`] and [`RESERVE_MOST`].
    pub(crate) fn reserve(&self) -> u64 {
        (self.budget / 16).clamp(RESERVE_LEAST, RESERVE_MOST)
    }
}

/// The least margin between the budget and the target. (A sixteenth of the
/// budget, at least 256 MB, held a 6 GB card at 4.7-4.8 GB of a budget of
/// 5226 MB that never moved, with streamed textures thinned for want of
/// room.)
/// (LarpCity PR #5691.)
const MARGIN_LEAST: u64 = 160 << 20;
/// The bounds of [`Figures::reserve`].
const RESERVE_LEAST: u64 = 256 << 20;
const RESERVE_MOST: u64 = 1 << 30;

/// How long figures are held when no frame begins (a load).
const HELD: Duration = Duration::from_millis(50);

/// The last look at the system: the frame and the time of it, what it
/// gave, and the bytes of the streamed textures' heaps then.
struct Look {
    frame: u64,
    at: Option<Instant>,
    figures: Option<Figures>,
    heaps: u64,
    placed: u64,
}

static LOOK: Mutex<Look> = Mutex::new(Look { frame: 0, at: None, figures: None, heaps: 0, placed: 0 });

/// The figures of this frame and the streamed textures' heaps' bytes at the
/// look that gave them; the system is asked at the first call of a frame
/// (and after [`HELD`] where none begins). `None`: the system reports none.
fn look() -> (Option<Figures>, u64) {
    let mut l = LOOK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    refresh_look(&mut l);
    (l.figures, l.heaps)
}

fn refresh_look(l: &mut Look) {
    let frame = crate::frame::current();
    if l.at.is_some_and(|at| l.frame == frame && at.elapsed() < HELD) {
        return;
    }
    l.figures = fresh_figures();
    l.heaps = crate::texheap::bytes().map_or(0, |[heaps, _]| heaps);
    l.placed = 0;
    (l.frame, l.at) = (frame, Some(Instant::now()));
    add(LOOKS, 1);
    if l.figures.is_some_and(|f| f.used > f.target()) {
        add(LOOKS_OVER, 1);
    }
}

/// Sample after a large allocation without resetting this frame's placement accounting.
pub(crate) fn fresh_figures() -> Option<Figures> {
    let asked = ASKED.load(Relaxed);
    crate::host::host().and_then(|h| h.video_memory()).map(|[system, used, ..]| Figures {
        budget: if asked == 0 { system } else { system.min(asked) },
        system,
        used,
    })
}

/// The card's memory as the layer goes by it this frame; `None`: the
/// system reports no figures.
pub(crate) fn figures() -> Option<Figures> {
    look().0
}

/// The texture detail the player asked for (`larp_game` `settings.rs`
/// `Target::TextureDetail`): how many levels below the title's choice every
/// streamed texture is asked for, 0 to 2. The title's own band choice is
/// replaced whole by one that takes this many bands off its answer
/// (`apps/larp` `hooks.rs` `stream_band`); the title then drops the
/// levels through its own jobs and sets its own views. Textures loaded
/// whole with their resource have no bands and keep every level.
static TEXTURE_DROP: AtomicU64 = AtomicU64::new(0);

/// Whether the title's band choice is the layer's (`stream_band` placed).
static TEXTURE_DROP_PLACED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The player's texture detail: `levels` below the title's choice.
pub fn ask_texture_drop(levels: u32) {
    let levels = levels.min(MOST_TEXTURE_DROP);
    if TEXTURE_DROP.swap(u64::from(levels), Relaxed) != u64::from(levels) {
        tracing::info!("card memory: streamed textures {levels} levels below the title's choice");
    }
}

/// The most levels [`ask_texture_drop`] takes: the bands are four, and the
/// coarsest stays.
const MOST_TEXTURE_DROP: u32 = 2;

/// The levels below the title's choice; read at every band the title
/// chooses.
pub fn texture_drop() -> u32 {
    TEXTURE_DROP.load(Relaxed) as u32
}

/// The levels below the title's choice for a texture the title put in
/// `band` (0 the coarsest, 3 the finest and nearest): the player's texture
/// detail, or the streaming pressure's where that asks for more
/// ([`Pressure`]). Called at every band the title chooses; the pressure is
/// stepped by the frame ([`pressure_tick`]), not here: the title chooses
/// bands only when it looks at a texture again, which may be seldom.
/// (LarpCity PR #5691.)
pub fn band_drop(band: u32) -> u32 {
    BAND_CALLS.fetch_add(1, Relaxed);
    let level = pressure_level();
    let early = level == 3 && stream_margin_pct() != 0;
    streamed_drop(texture_drop(), level, band, early)
}

fn streamed_drop(requested: u32, level: u32, band: u32, early: bool) -> u32 {
    // At one level down (#1236), the extra drop at level 3 on bands 0 and 1
    // is lost to stream_band's saturating subtraction. In the opt-in policy
    // thin the middle band first, leaving the nearest at the player's choice.
    if early && level == 3 && requested == 1 && band == 2 {
        return MOST_TEXTURE_DROP;
    }
    requested.max(adaptive_drop(level, band))
}

/// Bands chosen since the start, for the pressure's periodic line.
static BAND_CALLS: AtomicU64 = AtomicU64::new(0);

/// The levels the streaming pressure `level` takes off a texture in `band`:
/// the farthest bands first, the nearest last, so what is in front of the
/// camera keeps its detail longest.
///
/// | level | bands 0-1 (far) | band 2 | band 3 (near) |
/// |-------|-----------------|--------|---------------|
/// | 0     | 0               | 0      | 0             |
/// | 1     | 1               | 0      | 0             |
/// | 2     | 1               | 1      | 0             |
/// | 3     | 2               | 1      | 1             |
/// | 4     | 2               | 2      | 2             |
/// (LarpCity PR #5691.)
pub(crate) fn adaptive_drop(level: u32, band: u32) -> u32 {
    let far = band <= 1;
    match level {
        0 => 0,
        1 => u32::from(far),
        2 => u32::from(band <= 2),
        3 => 1 + u32::from(far),
        _ => MOST_TEXTURE_DROP,
    }
}

/// The streaming pressure: how far the streamed textures are thinned below
/// the title's choice, by distance ([`adaptive_drop`]), so the title's
/// streamed pool and the card hold what is near and needed now.
///
/// The title's streaming is sized for a console's memory. On a small card
/// its pool fills, and the title then retries the loads refused at the
/// pool's budget without end: tens of millions of refusals a minute, each
/// under its pager's lock, the CPU spent on them and the refused models
/// (roads, faces) and their lighting left out (#3080). Thinning far textures
/// gives that room back to what is near, which the title then streams by its
/// own jobs; its own priorities and prefetch by motion stay its own.
///
/// Rise one level after [`RAISE_FRAMES`] consecutive frames with refusals
/// or below the level requested by [`card_pressure_limit`]. The default
/// card threshold is the normal placement target. An explicit streaming
/// margin can start sooner without changing placement.
/// Lower one level after [`LOWER_FRAMES`] frames without refusals, below
/// 90% pool use and above the level the card still needs. Double that wait
/// for each lowering undone within [`BOUNCE_FRAMES`], up to [`MOST_BOUNCES`].
/// (LarpCity PR #5691.)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pressure {
    pub(crate) level: u32,
    /// Frames in a row under pressure, and calm.
    hot: u32,
    calm: u32,
    /// Lowerings undone soon after, which lengthen the calm asked for.
    bounces: u32,
    /// Frames since the last lowering (saturating).
    since_lower: u32,
}

/// One frame's figures for [`Pressure::step`].
/// (LarpCity PR #5691.)
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sample {
    /// Hand-outs refused at the pool's budget or for room since the last step.
    pub(crate) refused: u64,
    /// The pool's use in thousandths of its budget.
    pub(crate) pool_milli: u64,
    /// Highest level card use alone can request this frame. Zero means no pressure.
    pub(crate) card_limit: u32,
}

pub(crate) const MOST_PRESSURE: u32 = 4;
/// Default cap for the card past its target (far and middle bands thinned,
/// the nearest whole).
const CARD_OVER_MOST: u32 = 2;
const RAISE_FRAMES: u32 = 8;
const LOWER_FRAMES: u32 = 450;
const BOUNCE_FRAMES: u32 = 300;
const MOST_BOUNCES: u32 = 3;

fn parse_stream_margin(value: Option<&str>) -> u32 {
    value.and_then(|s| s.trim().parse::<u32>().ok()).filter(|&n| n < 100).unwrap_or(0)
}

fn stream_margin_pct() -> u32 {
    static MARGIN: OnceLock<u32> = OnceLock::new();
    *MARGIN.get_or_init(|| parse_stream_margin(std::env::var("LARP_STREAM_PRESSURE_MARGIN_PCT").ok().as_deref()))
}

/// Opt in to earlier thinning without changing the placement target, pool
/// budget or compaction policy. Use the effective budget, including a lower
/// launch cap. A missing or zero budget cannot establish a percentage.
fn card_pressure_limit(card: Option<Figures>, margin_pct: u32) -> u32 {
    let Some(f) = card else { return 0 };
    if margin_pct != 0 && f.budget != 0 && f.used != 0 {
        if f.used >= f.budget {
            return MOST_PRESSURE;
        }
        let margin = (u128::from(f.budget) * u128::from(margin_pct) / 100) as u64;
        if f.used >= f.target().min(f.budget.saturating_sub(margin)) {
            return 3;
        }
    }
    if f.used > f.target() { CARD_OVER_MOST } else { 0 }
}

impl Default for Pressure {
    fn default() -> Self {
        Self::NEW
    }
}

impl Pressure {
    /// At level 0, with no lowering behind it.
    const NEW: Pressure = Pressure { level: 0, hot: 0, calm: 0, bounces: 0, since_lower: u32::MAX };

    /// Steps by one frame's figures; the new level if it changed.
    pub(crate) fn step(&mut self, s: Sample) -> Option<u32> {
        self.since_lower = self.since_lower.saturating_add(1);
        // Refusals may still raise past the card's limit. When they stop,
        // use the same limit for both raising and holding the pressure.
        let pressed = s.refused > 0 || self.level < s.card_limit;
        if pressed {
            self.calm = 0;
            self.hot += 1;
            if self.hot >= RAISE_FRAMES && self.level < MOST_PRESSURE {
                self.hot = 0;
                if self.since_lower <= BOUNCE_FRAMES {
                    self.bounces = (self.bounces + 1).min(MOST_BOUNCES);
                }
                self.level += 1;
                return Some(self.level);
            }
            return None;
        }
        self.hot = 0;
        if s.pool_milli >= 900 || (s.card_limit != 0 && self.level <= s.card_limit) {
            // Full but taking what it asks: hold.
            self.calm = 0;
            return None;
        }
        self.calm += 1;
        if self.level > 0 && self.calm >= LOWER_FRAMES << self.bounces {
            self.calm = 0;
            self.level -= 1;
            self.since_lower = 0;
            if self.level == 0 {
                self.bounces = self.bounces.saturating_sub(1);
            }
            return Some(self.level);
        }
        None
    }
}

/// [`Pressure::level`], read at every band.
static PRESSURE_LEVEL: AtomicU64 = AtomicU64::new(0);
/// The frame the pressure was last stepped in.
static PRESSURE_FRAME: AtomicU64 = AtomicU64::new(u64::MAX);
/// The pressure, the refusal count at its last step and the interval since
/// the last card summary. The interval uses the same samples as the policy.
static PRESSURE: Mutex<(Pressure, u64, BudgetWindow)> = Mutex::new((Pressure::NEW, 0, BudgetWindow::EMPTY));

/// A point sample can miss a short excursion or a temporary budget cut
/// (#1236, #1239). Compare each usage with its own effective budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BudgetWindow {
    samples: u64,
    over_target: u64,
    at_budget: u64,
    min_room_mb: Option<i64>,
    refused: u64,
}

impl BudgetWindow {
    const EMPTY: Self = Self { samples: 0, over_target: 0, at_budget: 0, min_room_mb: None, refused: 0 };

    fn observe(&mut self, card: Option<Figures>, refused: u64) {
        self.refused = self.refused.saturating_add(refused);
        let Some(f) = card.filter(|f| f.budget != 0) else { return };
        self.samples += 1;
        self.over_target += u64::from(f.used > f.target());
        self.at_budget += u64::from(f.used >= f.budget);
        // Subtract before rounding. Even a one-byte overrun stays negative.
        let room = ((i128::from(f.budget) - i128::from(f.used)) >> 20) as i64;
        self.min_room_mb = Some(self.min_room_mb.map_or(room, |min| min.min(room)));
    }
}

// On a pressure change, report the same card sample that triggered it.
// The periodic summary can predate a streaming burst by 900 frames (#1203).
// Missing DXGI figures are absent from the log, distinct from a measured zero.
fn pressure_card_mb(card: Option<Figures>) -> [Option<u64>; 4] {
    let Some(f) = card else { return [None; 4] };
    [
        Some(f.used >> 20),
        Some(f.budget >> 20),
        Some(f.target() >> 20),
        (f.system != f.budget).then_some(f.system >> 20),
    ]
}

/// Steps the pressure once for the title's frame `frame`; called as the
/// frame begins (`crate::frame`). A second call for the same frame does
/// nothing.
/// (LarpCity PR #5691: compaction cadence hook.)
pub(crate) fn pressure_tick(frame: u64) {
    let last = PRESSURE_FRAME.load(Relaxed);
    if last == frame || PRESSURE_FRAME.compare_exchange(last, frame, Relaxed, Relaxed).is_err() {
        return;
    }
    let Some((refused_total, used, budget)) = crate::pager::pressure_sample() else { return };
    let Ok(mut g) = PRESSURE.try_lock() else { return };
    let (p, seen, window) = &mut *g;
    let refused = refused_total.saturating_sub(*seen);
    *seen = refused_total;
    let card = figures();
    let card_over = card.is_some_and(|f| f.used > f.target());
    let margin_pct = stream_margin_pct();
    let card_limit = card_pressure_limit(card, margin_pct);
    let pool_milli = if budget == 0 { 0 } else { (u128::from(used) * 1000 / u128::from(budget)) as u64 };
    window.observe(card, refused);
    if let Some(level) = p.step(Sample { refused, pool_milli, card_limit }) {
        PRESSURE_LEVEL.store(u64::from(level), Relaxed);
        let [card_mb, card_budget_mb, card_target_mb, card_system_budget_mb] = pressure_card_mb(card);
        tracing::info!(
            level,
            pool_mb = used >> 20,
            budget_mb = budget >> 20,
            refused,
            card_over,
            card_limit,
            margin_pct,
            card_mb,
            card_budget_mb,
            card_target_mb,
            card_system_budget_mb,
            "streaming pressure: far streamed textures thinned to level {level} of {MOST_PRESSURE} (0: as the title \
             chooses); the nearest keep their detail longest"
        );
    }
    // Keep an incomplete interval if DXGI is temporarily unavailable.
    // Formatting the pool breakdown must not hold the pressure lock.
    let report = if frame % SUMMARY_FRAMES == 0 && card.is_some() {
        Some((p.level, std::mem::replace(window, BudgetWindow::EMPTY)))
    } else {
        None
    };
    drop(g);
    // The pool's budget follows a new scene's demand while the card has room
    // (`crate::pager` "The elastic budget"), outside the pressure's lock.
    if let Some(f) = card {
        crate::pager::elastic_tick(f.used, texture_heap_room(), f.target());
        if let Some((level, interval)) = report {
            summary(level, used, budget, refused, f, interval);
        }
    }
}

/// Free space in the texture heaps the pool's next textures are placed in,
/// less one heap (the allocator keeps one empty): room under the card's
/// target for the elastic budget (`crate::pager`).
/// (LarpCity PR #5691.)
fn texture_heap_room() -> u64 {
    crate::texheap::bytes().map_or(0, |[heaps, taken]| {
        heaps.saturating_sub(taken).saturating_sub(crate::texheap::block())
    })
}

/// Frames between two [`summary`] lines (about half a minute at 30).
const SUMMARY_FRAMES: u64 = 900;

/// Compare the system's sample with all card allocations in the layer's
/// account, including unused heap space. The readings are independent and
/// residency may differ from allocation, so keep the difference signed.
fn card_account_mb(a: &crate::hostmem::Account, used: u64) -> (u64, i64) {
    let tracked = a.total(crate::hostmem::Place::Card);
    let difference = (i128::from(used) - i128::from(tracked)) / (1 << 20);
    (tracked >> 20, difference as i64)
}

/// The card's memory in one line, in every build: the use against the
/// budget and target, the streamed textures' heaps and what they hold, the
/// compaction (`crate::mips` `compact`), the pool and the pressure. The
/// figures a run on a small card is judged by.
/// (LarpCity PR #5691.)
fn summary(level: u32, pool: u64, pool_budget: u64, refused: u64, f: Figures, interval: BudgetWindow) {
    if !tracing::enabled!(tracing::Level::INFO) {
        return;
    }
    let mb = |b: u64| b >> 20;
    let (heaps, taken) = crate::texheap::blocks()
        .zip(crate::texheap::bytes())
        .map_or((0, 0), |([_, pooled, all], [_, taken])| (pooled, taken.saturating_sub(all.saturating_sub(pooled))));
    let a = crate::hostmem::now();
    let pools = a
        .largest(crate::hostmem::Place::Card)
        .iter()
        .map(|(pool, bytes)| format!("{pool:?} {}", mb(*bytes)))
        .collect::<Vec<_>>()
        .join(", ");
    let free = mb(a.free[crate::hostmem::Place::Card as usize]);
    let (layer_allocated_mb, card_minus_layer_mb) = card_account_mb(&a, f.used);
    let buffers = crate::heaps::card_heap_space();
    let (kept, [moved, moved_bytes, dropped, no_room]) = crate::mips::report_compaction();
    tracing::info!(
        pools = %pools,
        free_in_layer_heaps_mb = free,
        card_mb = mb(f.used),
        budget_mb = mb(f.budget),
        target_mb = mb(f.target()),
        budget_samples = interval.samples,
        over_target_samples = interval.over_target,
        at_budget_samples = interval.at_budget,
        min_headroom_mb = interval.min_room_mb,
        window_refused = interval.refused,
        margin_pct = stream_margin_pct(),
        heaps_mb = mb(heaps),
        taken_mb = mb(taken),
        kept_mb = mb(kept),
        moved,
        moved_mb = mb(moved_bytes),
        dropped,
        no_room,
        pool_mb = mb(pool),
        pool_budget_mb = mb(pool_budget),
        refused,
        level,
        // (Each host pipeline's code lies in the card's memory in no pool:
        // what the driver holds grows with them.)
        pipelines = { let [made, loaded, ..] = crate::pipeline::host_counts(); made + loaded },
        layer_allocated_mb,
        card_minus_layer_mb,
        free_in_streamed_heaps_mb = mb(a.streamed_free),
        free_in_live_buffer_heaps_mb = buffers.map(|space| mb(space.free_in_live)),
        empty_buffer_heaps_mb = buffers.map(|space| mb(space.empty)),
        reused_object_kept_mb = buffers.map(|space| mb(space.object_kept)),
        reused_object_live_mb = buffers.map(|space| mb(space.object_live)),
        "card memory summary"
    );
}

/// The streaming pressure's level now, for the menu and the panel.
/// (LarpCity PR #5691.)
pub fn pressure_level() -> u32 {
    PRESSURE_LEVEL.load(Relaxed) as u32
}

/// The title's band choice is the layer's: [`ask_texture_drop`] reaches it.
pub fn texture_drop_placed() {
    TEXTURE_DROP_PLACED.store(true, Relaxed);
}

/// The texture detail's line for the menu: empty when it takes effect.
pub fn texture_drop_status() -> String {
    if TEXTURE_DROP_PLACED.load(Relaxed) {
        String::new()
    } else {
        "not in effect: the title's band choice is not the layer's on this build".to_owned()
    }
}

/// Whether the streamed textures' heaps may grow by `bytes`: the use, with
/// what those heaps grew by since the frame's look, stays at or under the
/// target. With no figures, they may.
pub(crate) fn may_grow(bytes: u64) -> bool {
    let (Some(f), at_look) = look() else { return true };
    let grown = crate::texheap::bytes().map_or(0, |[heaps, _]| heaps.saturating_sub(at_look));
    f.used + grown + bytes <= f.target()
}

/// Whether a copy of title memory of `bytes` may be made in the card's
/// memory instead of the PC's (`crate::shadow`): with it the use stays
/// under four fifths of the budget ([`placement_cap`]). Copies are made as
/// the world loads, before its textures and targets are on the card: the
/// fifth is theirs.
/// With no figures, it may. What was allowed since the frame's look is
/// counted with the use: a load makes many copies between two looks.
pub(crate) fn may_place(bytes: u64) -> bool {
    let mut look = LOOK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    refresh_look(&mut look);
    let Some(f) = look.figures else { return true };
    if bytes > placement_room_since(f, look.placed, upscaler_on()) {
        return false;
    }
    look.placed += bytes;
    true
}

fn placement_room_since(f: Figures, placed: u64, upscaler: bool) -> u64 {
    placement_cap(f.budget, upscaler).saturating_sub(f.used.saturating_add(placed))
}

/// What the copies leave on a card under [`SHARE_UNDER`] for Ray
/// Reconstruction or frame generation, past the fifth: their own targets
/// and input copies, and what NGX and Streamline make for themselves, which
/// no pool names. An estimate, not a measurement: at a 1440p render the
/// guides are about 100 MB and frame generation's input copies 30 to 45 MB
/// a frame held, and the runtimes' own share is not reported.
const UPSCALER_ROOM: u64 = 512 << 20;

/// The use the copies placed on the card may bring the card's to: four
/// fifths of the budget, less [`UPSCALER_ROOM`] on a card under
/// [`SHARE_UNDER`] with Ray Reconstruction or frame generation on. A copy
/// past it is placed in the PC's memory, which costs reads over the bus;
/// past the budget the system pages and the device is removed.
fn placement_cap(budget: u64, upscaler: bool) -> u64 {
    let cap = budget / 10 * 8;
    if upscaler && budget < SHARE_UNDER { cap.saturating_sub(UPSCALER_ROOM) } else { cap }
}

/// Whether Ray Reconstruction or frame generation is on, so takes card
/// memory of its own ([`placement_cap`]).
fn upscaler_on() -> bool {
    crate::rr::ready() || crate::dlssfg::generated_each() > 0
}

/// The first flag relaxes the slack gate above target. A change in either
/// flag cancels a retry delay, including the frame that reaches budget.
/// A sustained overrun with unchanged heaps can still back off (#1468).
pub(crate) fn compaction_pressure(always: bool) -> Option<(bool, bool)> {
    let card = figures();
    let over = compaction_pressure_for(card, always, upscaler_on())?;
    Some((over, card.is_some_and(|f| f.used >= f.budget)))
}

fn compaction_pressure_for(figures: Option<Figures>, always: bool, upscaler: bool) -> Option<bool> {
    let Some(f) = figures else { return always.then_some(false) };
    let target = f.target();
    // On a tight budget, copies can already spill to PC memory well before
    // the card gets near its target (#1008). Use this frame's budget, which
    // can fall during a drive. Larger budgets keep the old gate on GPU copies.
    let past_cap = f.budget < SHARE_UNDER && f.used > placement_cap(f.budget, upscaler);
    (always || past_cap || f.used > target.saturating_sub(256 << 20)).then_some(f.used > target)
}

fn placement_room() -> u64 {
    let mut look = LOOK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    refresh_look(&mut look);
    look.figures.map_or(0, |f| placement_room_since(f, look.placed, upscaler_on()))
}

/// Whether the host copies of the title's alias pool share memory as the
/// title's resources share pages (`crate::poolheap`): on a card whose
/// budget is under [`SHARE_UNDER`]. Sharing saves memory and nothing else,
/// so a card with room keeps a host copy of its own for each resource.
/// `LARP_ALIAS_SHARE=1` or `0` says it for the run, whatever the card.
pub(crate) fn share_pool() -> bool {
    static ASKED: std::sync::LazyLock<Option<bool>> =
        std::sync::LazyLock::new(|| match std::env::var("LARP_ALIAS_SHARE").as_deref() {
            Ok("1") => Some(true),
            Ok("0") => Some(false),
            _ => None,
        });
    // By the first figures there are, and then for the run: the budget
    // moves while the title runs, and a pool laid out is not taken apart.
    static BY_BUDGET: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    ASKED.unwrap_or_else(|| match BY_BUDGET.get() {
        Some(&share) => share,
        None => figures().is_some_and(|f| *BY_BUDGET.get_or_init(|| f.budget < SHARE_UNDER)),
    })
}

/// Whether the card's budget is under [`SHARE_UNDER`] (e.g. 8 GB GPUs),
/// independent of `LARP_ALIAS_SHARE`: used to pick smaller streamed-texture
/// pool blocks to curb heap slack and WDDM paging near the VRAM budget.
pub(crate) fn tight_budget() -> bool {
    static TIGHT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    match TIGHT.get() {
        Some(&tight) => tight,
        None => figures().is_some_and(|f| *TIGHT.get_or_init(|| f.budget < SHARE_UNDER)),
    }
}

/// The budget under which the alias pool's host copies share memory
/// ([`share_pool`]): as a Series S, with a host copy each, the layer held
/// 9.4 to 9.7 GB on the card. (The system's budget is under the card's
/// size: a card of 10 GB has about 9.)
const SHARE_UNDER: u64 = 10 << 30;

// What was given up and what went past the target, since the last line.
const LOOKS: usize = 0;
const LOOKS_OVER: usize = 1;
/// Kept textures dropped for the target, and their bytes.
pub(crate) const KEPT_DROPPED: usize = 2;
pub(crate) const KEPT_DROPPED_BYTES: usize = 3;
/// Textures placed in a heap made past the target (no room in the heaps
/// there were), and textures larger than a heap, given one of their own.
pub(crate) const PAST_TARGET: usize = 4;
pub(crate) const OWN_HEAP: usize = 5;
/// Streamed textures placed; those of them placed on 4 KiB, and the bytes
/// that took less than the default alignment would have
/// (`crate::texheap`).
pub(crate) const PLACED: usize = 6;
pub(crate) const PLACED_SMALL: usize = 7;
pub(crate) const PLACED_SMALL_SAVED: usize = 8;
const COUNTS: usize = 9;

static COUNT: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

/// Counts `n` of `what` (one of the constants above).
pub(crate) fn add(what: usize, n: u64) {
    COUNT[what].fetch_add(n, Relaxed);
}

/// The budget's part of the account's line (`crate::hostmem` `line`), with
/// `kept` bytes of kept textures and the account `a`; the counts are since
/// the last call.
pub(crate) fn line(a: &crate::hostmem::Account, kept: u64) -> String {
    let c: [u64; COUNTS] = std::array::from_fn(|i| COUNT[i].swap(0, Relaxed));
    let mb = |b: u64| b >> 20;
    let Some(f) = figures() else {
        return "; the card's budget: the system reports no figures, so nothing is bounded".to_owned();
    };
    let mut by = [0u64; CLASSES.len()];
    for (pool, bytes) in a.largest(crate::hostmem::Place::Card) {
        by[class(pool) as usize] += bytes;
    }
    // The kept textures are the streamed pool's cache; the heaps' free
    // space is nobody's.
    let kept = kept.min(by[Class::TitleDemand as usize]);
    by[Class::TitleDemand as usize] -= kept;
    by[Class::Cache as usize] += kept + a.free[crate::hostmem::Place::Card as usize];
    let named: u64 = by.iter().sum();
    by[Class::Required as usize] += f.used.saturating_sub(named);
    let classes = CLASSES.iter().map(|&(class, name)| format!("{name} {}", mb(by[class as usize]))).collect::<Vec<_>>().join(", ");
    let heaps = crate::texheap::blocks().map_or(String::new(), |[blocks, pooled, all]| {
        let taken = crate::texheap::bytes().map_or(0, |[_, taken]| taken.saturating_sub(all.saturating_sub(pooled)));
        let [moved, moved_bytes, dropped, no_room] = crate::mips::compacted();
        format!(
            "; the streamed textures' heaps: {blocks} blocks ({} MB pooled, {} MB of them taken), {} MB in heaps of one \
             texture; compacted since the start: {moved} textures moved ({} MB), {dropped} kept ones dropped from \
             sparse heaps, {no_room} moves with no room",
            mb(pooled),
            mb(taken),
            mb(all.saturating_sub(pooled)),
            mb(moved_bytes)
        )
    });
    format!(
        "; the card's budget: target {} of a budget of {}{}, the use {} it by {}; by class: {classes} (what no pool names \
         is with the required){heaps}; since the last line: {} of {} looks over the target, {} kept textures dropped for \
         it ({} MB), {} textures placed in a heap made past it, {} given a heap of their own; of {} streamed textures \
         placed {} on 4 KiB, {} MB less than at 64 KiB",
        mb(f.target()),
        mb(f.budget),
        if f.budget < f.system { " (--card-budget)" } else { "" },
        if f.used > f.target() { "over" } else { "under" },
        mb(f.used.abs_diff(f.target())),
        c[LOOKS_OVER],
        c[LOOKS],
        c[KEPT_DROPPED],
        mb(c[KEPT_DROPPED_BYTES]),
        c[PAST_TARGET],
        c[OWN_HEAP],
        c[PLACED],
        c[PLACED_SMALL],
        mb(c[PLACED_SMALL_SAVED]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1 << 30;
    /// A Series S-like budget: what the system gives an 8 GB card.
    const EIGHT_GB_BUDGET: u64 = 71 * GIB / 10;

    #[test]
    fn card_account_counts_free_space_once_and_excludes_system_memory() {
        let mut a = crate::hostmem::Account {
            pools: [[0; 2]; crate::hostmem::POOLS.len()],
            free: [100 << 20, 200 << 20],
            streamed_free: 70 << 20,
        };
        a.pools[Pool::Copies as usize] = [1094 << 20, 800 << 20];
        a.pools[Pool::Geometry as usize] = [1084 << 20, 0];
        assert_eq!(card_account_mb(&a, 2500 << 20), (2278, 222));
        assert_eq!(card_account_mb(&a, 2200 << 20), (2278, -78));
        // The difference is taken before rounding each pool or the system sample.
        a.pools[Pool::Textures as usize][0] = 900 << 10;
        assert_eq!(card_account_mb(&a, 2279 << 20), (2278, 0));
    }

    #[test]
    fn budget_window_keeps_short_spikes_and_pairs_use_with_the_concurrent_budget() {
        let mut window = BudgetWindow::EMPTY;
        let f = Figures { budget: 6953 << 20, system: 6953 << 20, used: 6937 << 20 };
        window.observe(Some(f), 0);
        assert_eq!(window.min_room_mb, Some(16));
        window.observe(None, 12);
        window.observe(Some(Figures { budget: 0, ..f }), 3);
        assert_eq!((window.samples, window.over_target, window.at_budget), (1, 1, 0));
        let capped = Figures { budget: 5500 << 20, used: 5500 << 20, ..f };
        window.observe(Some(capped), 0);
        assert_eq!(window.min_room_mb, Some(0));
        window.observe(Some(Figures { used: capped.used + 1, ..capped }), 4);
        window.observe(Some(Figures { used: f.target(), ..f }), 0);
        let report = std::mem::replace(&mut window, BudgetWindow::EMPTY);
        assert_eq!(report.min_room_mb, Some(-1));
        assert_eq!((report.samples, report.over_target, report.at_budget), (4, 3, 2));
        assert_eq!(report.refused, 19);
        assert_eq!(window, BudgetWindow::EMPTY);
    }

    #[test]
    fn pressure_reports_the_cards_own_sample_even_below_its_budget() {
        // The title pool's 3977 MiB in #1203 is not the card's budget.
        // Use can cross the target between summaries without filling the card.
        let f = Figures { budget: 5701 << 20, system: 5701 << 20, used: 5550 << 20 };
        assert!(f.used > f.target() && f.used < f.budget);
        assert_eq!(pressure_card_mb(Some(f)), [Some(5550), Some(5701), Some(5522), None]);
        let capped = Figures { budget: 4096 << 20, used: 0, ..f };
        assert_eq!(pressure_card_mb(Some(capped)), [Some(0), Some(4096), Some(3936), Some(5701)]);
        let zero = Figures { budget: 0, system: 0, used: 0 };
        assert_eq!(pressure_card_mb(Some(zero)), [Some(0), Some(0), Some(0), None]);
        assert_eq!(pressure_card_mb(None), [None; 4]);
    }

    #[test]
    fn an_eight_gb_card_keeps_room_for_the_upscaler_and_frame_generation() {
        let plain = placement_cap(EIGHT_GB_BUDGET, false);
        let upscaled = placement_cap(EIGHT_GB_BUDGET, true);
        assert_eq!(plain, EIGHT_GB_BUDGET / 10 * 8, "with neither on, as before");
        assert_eq!(plain - upscaled, UPSCALER_ROOM);
        let f = Figures { budget: EIGHT_GB_BUDGET, system: EIGHT_GB_BUDGET, used: 4 * GIB };
        assert_eq!(placement_room_since(f, 0, true), upscaled - 4 * GIB);
        assert_eq!(placement_room_since(f, 0, false), plain - 4 * GIB);
        // A placement that fits under four fifths but eats the upscaler's room is refused.
        let f = Figures { used: upscaled, ..f };
        assert_eq!(placement_room_since(f, 0, true), 0);
        assert!(placement_room_since(f, 0, false) >= UPSCALER_ROOM);
    }

    #[test]
    fn cards_with_room_place_as_before_with_the_upscaler_on() {
        for budget in [SHARE_UNDER, 15 * GIB, 16 * GIB, 22 * GIB, 24 * GIB] {
            assert_eq!(placement_cap(budget, true), budget / 10 * 8, "budget {} MB", budget >> 20);
            assert_eq!(placement_cap(budget, false), budget / 10 * 8);
        }
    }

    #[test]
    fn the_target_is_unchanged_by_the_upscaler_room() {
        // (LarpCity PR #5691: the margin is a thirty-second now.)
        let f = Figures { budget: EIGHT_GB_BUDGET, system: EIGHT_GB_BUDGET, used: 0 };
        assert_eq!(f.target(), EIGHT_GB_BUDGET - EIGHT_GB_BUDGET / 32);
    }

    #[test]
    fn compaction_checks_fragmentation_past_the_active_copy_cap_on_tight_budgets() {
        let card = Figures { budget: EIGHT_GB_BUDGET, system: EIGHT_GB_BUDGET, used: 0 };
        let scan = |used, upscaler| compaction_pressure_for(Some(Figures { used, ..card }), false, upscaler);
        for upscaler in [false, true] {
            let cap = placement_cap(card.budget, upscaler);
            assert_eq!(scan(cap, upscaler), None);
            assert_eq!(scan(cap + 1, upscaler), Some(false));
        }
        let reserved = placement_cap(card.budget, true) + 1;
        assert_eq!(scan(reserved, false), None);
        assert_eq!(scan(reserved, true), Some(false));

        // #1008 reported 6365 MiB used with 539 MiB free in 1696 MiB of
        // pooled heaps. This missed the previous near-target check.
        let used = 6365 << 20;
        assert!(used < card.target() - (256 << 20));
        let over = scan(used, false).unwrap();
        assert!(!over);
        let wanted = |free: u64| crate::texheap::compaction_wanted(1696 << 20, (1696 << 20) - free, 32 << 20, over);
        assert!(wanted(539 << 20));
        assert!(!wanted(400 << 20), "under a quarter free and still below target");
        assert_eq!(scan(card.target(), false), Some(false));
        assert_eq!(scan(card.target() + 1, false), Some(true));
    }

    #[test]
    fn compaction_keeps_the_near_target_gate_and_explicit_override() {
        assert_eq!(compaction_pressure_for(None, false, false), None);
        assert_eq!(compaction_pressure_for(None, true, false), Some(false));
        for budget in [2 * GIB, SHARE_UNDER, 16 * GIB] {
            let card = Figures { budget, system: 16 * GIB, used: 0 };
            let near = card.target() - (256 << 20);
            let scan = |used, always| compaction_pressure_for(Some(Figures { used, ..card }), always, false);
            assert_eq!(scan(near, false), None);
            assert_eq!(scan(near + 1, false), Some(false));
            assert_eq!(scan(0, true), Some(false));
            assert_eq!(scan(card.target() + 1, true), Some(true));
        }
        let card = Figures { budget: SHARE_UNDER, system: 16 * GIB, used: 9 * GIB };
        assert_eq!(compaction_pressure_for(Some(card), false, true), None);
        let reduced = Figures { budget: SHARE_UNDER - 1, ..card };
        assert_eq!(compaction_pressure_for(Some(reduced), false, true), Some(false));
    }

    // LarpCity PR #5691: the streaming pressure.
    const PRESSED: Sample = Sample { refused: 1000, pool_milli: 1000, card_limit: 0 };
    const CALM: Sample = Sample { refused: 0, pool_milli: 700, card_limit: 0 };

    fn run(p: &mut Pressure, s: Sample, frames: u32) -> Vec<u32> {
        (0..frames).filter_map(|_| p.step(s)).collect()
    }

    #[test]
    fn far_bands_are_thinned_first_and_the_nearest_last() {
        for level in 0..=MOST_PRESSURE {
            for band in 0..3 {
                assert!(adaptive_drop(level, band) >= adaptive_drop(level, band + 1), "level {level} band {band}");
            }
            if level < MOST_PRESSURE {
                for band in 0..=3 {
                    assert!(adaptive_drop(level, band) <= adaptive_drop(level + 1, band));
                }
            }
        }
        assert_eq!((0..=3).map(|b| adaptive_drop(0, b)).collect::<Vec<_>>(), [0, 0, 0, 0]);
        assert_eq!((0..=3).map(|b| adaptive_drop(1, b)).collect::<Vec<_>>(), [1, 1, 0, 0]);
        assert_eq!((0..=3).map(|b| adaptive_drop(MOST_PRESSURE, b)).collect::<Vec<_>>(), [2, 2, 2, 2]);
    }

    #[test]
    fn a_card_with_room_is_never_thinned() {
        let mut p = Pressure::default();
        assert!(run(&mut p, CALM, 10_000).is_empty());
        assert!(run(&mut p, Sample { pool_milli: 950, ..CALM }, 10_000).is_empty());
        assert_eq!(p.level, 0);
    }

    #[test]
    fn refusals_raise_fast_and_calm_lowers_slowly() {
        let mut p = Pressure::default();
        assert_eq!(run(&mut p, PRESSED, RAISE_FRAMES * MOST_PRESSURE), [1, 2, 3, 4]);
        // Held at the most.
        assert!(run(&mut p, PRESSED, 1000).is_empty());
        // A full pool that takes what it asks for holds the level.
        assert!(run(&mut p, Sample { pool_milli: 990, ..CALM }, 10_000).is_empty());
        assert_eq!(run(&mut p, CALM, LOWER_FRAMES - 1), Vec::<u32>::new());
        assert_eq!(run(&mut p, CALM, 1), [3]);
        // The card past its target presses as refusals do.
        let mut q = Pressure::default();
        assert_eq!(run(&mut q, Sample { card_limit: CARD_OVER_MOST, ..CALM }, RAISE_FRAMES), [1]);
    }

    #[test]
    fn a_small_cards_target_leaves_a_thirty_second_of_its_budget() {
        let f = |budget: u64| Figures { budget, system: budget, used: 0 };
        // A 6 GB laptop's budget: 5226 MB, the target 163 MB under it.
        assert_eq!(f(5226 << 20).target() >> 20, 5226 - 5226 / 32 - 1);
        // A small budget keeps the least margin.
        assert_eq!(f(4096 << 20).target(), (4096 - 160) << 20);
        // A large one a thirty-second.
        assert_eq!(f(16 << 30).target(), (16 << 30) - (512 << 20));
    }

    #[test]
    fn the_card_past_its_target_thins_far_bands_only_and_holds() {
        const OVER: Sample = Sample { refused: 0, pool_milli: 500, card_limit: CARD_OVER_MOST };
        let mut p = Pressure::default();
        // Raised to the card's most and held there, however long.
        assert_eq!(run(&mut p, OVER, 100_000), (1..=CARD_OVER_MOST).collect::<Vec<_>>());
        // Refusals raise past it; the card past its target alone then
        // lowers back to its most, not below.
        let hot = Sample { refused: 5, pool_milli: 1000, ..OVER };
        assert_eq!(run(&mut p, hot, RAISE_FRAMES * 2), [3, 4]);
        let levels = run(&mut p, OVER, 1_000_000);
        assert_eq!(levels.last(), Some(&CARD_OVER_MOST));
        assert!(levels.iter().all(|&l| l >= CARD_OVER_MOST));
    }

    #[test]
    fn streaming_margin_is_opt_in_and_respects_the_effective_budget() {
        for value in [None, Some(""), Some("0"), Some("5%"), Some("-5"), Some("100"), Some("512")] {
            assert_eq!(parse_stream_margin(value), 0);
        }
        assert_eq!(parse_stream_margin(Some(" 5 ")), 5);
        assert_eq!(card_pressure_limit(None, 5), 0);
        let empty = Figures { budget: 0, system: 0, used: 0 };
        assert_eq!(card_pressure_limit(Some(empty), 5), 0);
        let card = Figures { budget: 8000 << 20, system: 12000 << 20, used: 0 };
        let limit = |used, pct| card_pressure_limit(Some(Figures { used, ..card }), pct);
        assert_eq!(limit(card.target(), 0), 0);
        assert_eq!(limit(card.target() + 1, 0), CARD_OVER_MOST);
        assert_eq!(limit(card.budget, 0), CARD_OVER_MOST);
        assert_eq!(limit((7600 << 20) - 1, 5), 0);
        assert_eq!(limit(7600 << 20, 5), 3);
        assert_eq!(limit(card.target(), 1), 3);
        assert_eq!(limit(card.budget - 1, 5), 3);
        assert_eq!(limit(card.budget, 5), MOST_PRESSURE);
        assert_eq!(limit(card.budget + 1, 5), MOST_PRESSURE);
    }

    #[test]
    fn early_pressure_observes_the_same_rise_hold_and_recovery_delays() {
        let near = Sample { card_limit: 3, ..CALM };
        let full = Sample { card_limit: MOST_PRESSURE, ..CALM };
        let mut p = Pressure::default();
        assert_eq!(run(&mut p, near, RAISE_FRAMES * 3), [1, 2, 3]);
        assert!(run(&mut p, near, LOWER_FRAMES * 2).is_empty());
        assert!(run(&mut p, full, RAISE_FRAMES - 1).is_empty());
        assert_eq!(run(&mut p, full, 1), [4]);
        assert_eq!(run(&mut p, near, LOWER_FRAMES), [3]);
        assert_eq!(run(&mut p, CALM, LOWER_FRAMES * 3), [2, 1, 0]);
    }

    #[test]
    fn one_level_down_can_release_a_middle_band_before_the_nearest() {
        let bands = |level, early| {
            [0u32, 1, 2, 3].map(|b| b.saturating_sub(streamed_drop(1, level, b, early)))
        };
        assert_eq!(bands(3, false), [0, 0, 1, 2]);
        assert_eq!(bands(2, true), [0, 0, 1, 2]);
        assert_eq!(bands(3, true), [0, 0, 0, 2]);
        assert_eq!(bands(4, true), [0, 0, 0, 1]);
        for requested in 0..=MOST_TEXTURE_DROP {
            for level in 0..=MOST_PRESSURE {
                for band in 0..=3 {
                    let old = requested.max(adaptive_drop(level, band));
                    assert_eq!(streamed_drop(requested, level, band, false), old);
                }
            }
        }
    }

    #[test]
    fn a_lowering_undone_soon_after_asks_for_a_longer_calm() {
        let mut p = Pressure::default();
        run(&mut p, PRESSED, RAISE_FRAMES * 2);
        assert_eq!(p.level, 2);
        assert_eq!(run(&mut p, CALM, LOWER_FRAMES), [1]);
        // Pressed again at once: a bounce.
        assert_eq!(run(&mut p, PRESSED, RAISE_FRAMES), [2]);
        assert_eq!(p.bounces, 1);
        assert!(run(&mut p, CALM, LOWER_FRAMES * 2 - 1).is_empty());
        assert_eq!(run(&mut p, CALM, 1), [1]);
        // Bounces are bounded.
        for _ in 0..10 {
            run(&mut p, PRESSED, RAISE_FRAMES);
            run(&mut p, CALM, LOWER_FRAMES << MOST_BOUNCES);
        }
        assert!(p.bounces <= MOST_BOUNCES);
    }
}
