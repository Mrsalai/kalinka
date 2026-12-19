//! Captures the presented frame before the title's interface composite draw
//! (`INTERFACE_COMPOSITE`), so AMD/D3D12 Frame Warp can warp only the 3D scene
//! while keeping the in-game HUD (minimap, crosshair, money, etc.) completely
//! static.
//!
//! Attribution:
//! - The `INTERFACE_COMPOSITE` pre-composite HUD-free capture concept is
//!   adapted from `JaxeMaster/Jaxe` (commit `e47f7f98`, GPL-3.0-or-later).
//!
//! Improvements over early prototypes:
//! - Lock-free title-target (`This`) fast rejection before touching pipeline or
//!   resource lookups in `draw.rs`.
//! - `Arc<()>`-leased 6-slot texture ring so frame N+1 never overwrites a
//!   `hud_free` snapshot while frame N's `ShaderWarp` is still in flight on the GPU.
//! - Picks the MOST RECENT (`rposition`) submitted copy for a presented texture
//!   instead of the oldest (`position`).
//! - Tracks full counters (`copies`, `tagged`, `missing`, `composites`, `again`,
//!   `others`, `busy`, `stale_layout`) and logs unseen pipelines drawing into a
//!   presented back buffer.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_COPY_DEST,
    ID3D12Resource,
};
use windows::core::Interface;

use crate::host::HostList;
use crate::object::This;
use crate::pipeline::host::HostPipeline;

/// The title's interface composite where the interface is drawn into the main
/// back buffer: one triangle blending the UI target over the 3D scene.
pub(crate) const INTERFACE_COMPOSITE: [&str; 2] = ["0602c2384acbb3b2", "a78d088fa55aa495"];

const RING_SLOTS: usize = 6;

#[inline]
pub(crate) fn wanted() -> bool {
    static OFF: AtomicBool = AtomicBool::new(false);
    static CHECKED: AtomicBool = AtomicBool::new(false);
    if !CHECKED.load(Ordering::Relaxed) {
        let off = std::env::var("LARP_FW_HUDLESS")
            .is_ok_and(|v| matches!(v.trim(), "0" | "off" | "false" | "no"));
        OFF.store(off, Ordering::Relaxed);
        CHECKED.store(true, Ordering::Relaxed);
        if off {
            tracing::info!("hudless: LARP_FW_HUDLESS=0, static HUD capture disabled");
        }
    }
    !OFF.load(Ordering::Relaxed) && crate::framewarp::wants_hudless()
}

/// Optional escape hatch to use tracked layout instead of `LAYOUT_RENDER_TARGET`.
fn tracked_layout() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("LARP_FW_HUDLESS_TRACKED")
            .is_ok_and(|v| matches!(v.trim(), "1" | "on" | "true" | "yes"))
    })
}

/// Title `This` pointers recently presented (lock-free fast filter for `draw.rs`).
static SHOWN_TITLE: [AtomicUsize; 8] = [const { AtomicUsize::new(0) }; 8];
static SHOWN_TITLE_NEXT: AtomicU32 = AtomicU32::new(0);
static SHOWN_TITLE_ANY: AtomicBool = AtomicBool::new(false);

/// Host `ID3D12Resource` raw pointers recently presented.
static SHOWN: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];
static SHOWN_NEXT: AtomicU32 = AtomicU32::new(0);

/// Called at `present` with the title's base-plane resource pointer.
#[inline]
pub(crate) fn note_title_target(target: This) {
    let addr = target as usize;
    if addr == 0 {
        return;
    }
    if !SHOWN_TITLE
        .iter()
        .any(|s| s.load(Ordering::Relaxed) == addr)
    {
        let idx = SHOWN_TITLE_NEXT.fetch_add(1, Ordering::Relaxed) as usize % SHOWN_TITLE.len();
        SHOWN_TITLE[idx].store(addr, Ordering::Relaxed);
        SHOWN_TITLE_ANY.store(true, Ordering::Relaxed);
    }
}

/// Lock-free pre-filter for `draw.rs`: returns true only if `target` is a known
/// presented back buffer (or none have been learned yet).
#[inline]
pub(crate) fn is_shown_target(target: This) -> bool {
    if !SHOWN_TITLE_ANY.load(Ordering::Relaxed) {
        return true;
    }
    let addr = target as usize;
    SHOWN_TITLE
        .iter()
        .any(|s| s.load(Ordering::Relaxed) == addr)
}

/// A fence-safe handle to a captured HUD-free texture.
/// Holding this value keeps the ring slot leased until the present command list
/// has finished executing on the GPU.
pub(crate) struct HudlessHold {
    pub(crate) texture: ID3D12Resource,
    _lease: std::sync::Arc<()>,
}

struct Copied {
    id: u64,
    target: usize,
    hold: HudlessHold,
}

static HUD_PENDING: Mutex<Vec<Copied>> = Mutex::new(Vec::new());
static HUD_SUBMITTED: Mutex<Vec<Copied>> = Mutex::new(Vec::new());
static HUD_NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct RingSlot {
    texture: ID3D12Resource,
    lease: std::sync::Arc<()>,
}

struct HudlessTextures {
    size: [u32; 2],
    format: i32,
    slots: [RingSlot; RING_SLOTS],
}

static HUD_TEXTURES: Mutex<Option<HudlessTextures>> = Mutex::new(None);

// Counters reported every 10s at `debug` while capture is active.
static HUD_COUNTS: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
const HUD_COPIES: usize = 0;
const HUD_TAGGED: usize = 1;
const HUD_MISSING: usize = 2;
const HUD_COMPOSITES: usize = 3;
const HUD_AGAIN: usize = 4;
const HUD_OTHERS: usize = 5;
const HUD_BUSY: usize = 6;
const HUD_STALE: usize = 7;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Selects the most recent matching entry index (`rposition`) and removes all
/// entries matching `target`, keeping unrelated targets in place.
fn take_latest_for<T>(
    items: &mut Vec<T>,
    target: usize,
    target_of: impl Fn(&T) -> usize,
) -> Option<T> {
    let latest_idx = items.iter().rposition(|item| target_of(item) == target)?;
    let chosen = items.remove(latest_idx);
    items.retain(|item| target_of(item) != target);
    Some(chosen)
}

pub(crate) fn before_target_draw(
    list: &HostList,
    target: This,
    pipeline: &HostPipeline,
    triangle: bool,
) {
    let Some(texture) = crate::resource::host_resource(target) else {
        return;
    };
    let shown = texture.as_raw() as usize;
    if !SHOWN.iter().any(|s| s.load(Ordering::Relaxed) == shown) {
        return;
    }
    let composite = triangle
        && INTERFACE_COMPOSITE
            .iter()
            .all(|hash| pipeline.stages.iter().any(|s| s.shader.hash == *hash));
    if !composite {
        HUD_COUNTS[HUD_OTHERS].fetch_add(1, Ordering::Relaxed);
        static SEEN: Mutex<Vec<usize>> = Mutex::new(Vec::new());
        let key = std::ptr::from_ref(pipeline) as usize;
        let should_log = {
            let mut seen = lock(&SEEN);
            if !seen.contains(&key) && seen.len() < 24 {
                seen.push(key);
                true
            } else {
                false
            }
        };
        if should_log {
            let hashes: Vec<&str> = pipeline
                .stages
                .iter()
                .map(|s| s.shader.hash.as_str())
                .collect();
            tracing::info!(
                pipeline = %pipeline.name,
                state = %pipeline.state,
                triangle,
                hashes = ?hashes,
                after_the_copy_in_its_list = list.hudless() != 0,
                "hudless: pipeline drew into presented backbuffer"
            );
        }
        return;
    }
    HUD_COUNTS[HUD_COMPOSITES].fetch_add(1, Ordering::Relaxed);
    if list.hudless() != 0 {
        HUD_COUNTS[HUD_AGAIN].fetch_add(1, Ordering::Relaxed);
        return;
    }
    let Some(host_texture) = crate::resource::host_copy(target) else {
        return;
    };
    let tracked = list.layout_of_now(&host_texture, 0);
    let layout = if tracked_layout() {
        let Some(t) = tracked else {
            return;
        };
        t
    } else {
        if tracked.is_some_and(|t| t != crate::barriers::LAYOUT_RENDER_TARGET) {
            HUD_COUNTS[HUD_STALE].fetch_add(1, Ordering::Relaxed);
        }
        crate::barriers::LAYOUT_RENDER_TARGET
    };
    let id = HUD_NEXT_ID.fetch_add(1, Ordering::Relaxed) + 1;
    let Some(hold) = hudless_texture(texture, id) else {
        return;
    };
    list.flush_pending_barriers();
    let [to, back] = crate::barriers::around(
        texture,
        crate::barriers::WHOLE,
        layout,
        crate::barriers::ACCESS_COPY_SOURCE,
    );
    crate::barriers::record_textures(&list.list, std::slice::from_ref(&to));
    list.note_gpu_work();
    // SAFETY: open list, source transitioned to COPY_SOURCE, destination in COPY_DEST.
    unsafe { list.list.CopyResource(&hold.texture, texture) };
    crate::barriers::record_textures(&list.list, std::slice::from_ref(&back));
    list.keep(&hold.texture);
    list.hold(Box::new(host_texture));

    {
        let mut pending = lock(&HUD_PENDING);
        pending.retain(|c| id.saturating_sub(c.id) < 16);
        pending.push(Copied {
            id,
            target: shown,
            hold,
        });
    }
    list.mark_hudless(id);
    HUD_COUNTS[HUD_COPIES].fetch_add(1, Ordering::Relaxed);

    static ONCE: AtomicBool = AtomicBool::new(false);
    if !ONCE.swap(true, Ordering::Relaxed) {
        // SAFETY: live texture.
        let desc = unsafe { texture.GetDesc() };
        tracing::info!(
            width = desc.Width,
            height = desc.Height,
            format = desc.Format.0,
            pipeline = %pipeline.name,
            state = %pipeline.state,
            "frame warp: captured HUD-free scene before interface composite (static HUD active)"
        );
    }
}

fn hudless_texture(target: &ID3D12Resource, id: u64) -> Option<HudlessHold> {
    // SAFETY: live texture.
    let desc = unsafe { target.GetDesc() };
    let plain = desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
        && desc.DepthOrArraySize == 1
        && desc.MipLevels == 1
        && desc.SampleDesc.Count == 1;
    let format = crate::host::swap_format(desc.Format).filter(|_| plain)?;
    let size = [desc.Width as u32, desc.Height];
    let mut slot = lock(&HUD_TEXTURES);
    if slot
        .as_ref()
        .is_none_or(|t| t.size != size || t.format != format.0)
    {
        let mut ours = desc;
        ours.Format = format;
        ours.Flags = D3D12_RESOURCE_FLAG_NONE;
        ours.Alignment = 0;
        let slots = (0..RING_SLOTS)
            .map(|_| {
                let texture = crate::dlssfg::texture(&ours, D3D12_RESOURCE_STATE_COPY_DEST)?;
                Some(RingSlot {
                    texture,
                    lease: std::sync::Arc::new(()),
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let slots: [RingSlot; RING_SLOTS] = slots.try_into().ok()?;
        *slot = Some(HudlessTextures {
            size,
            format: format.0,
            slots,
        });
    }
    let slots = &slot.as_ref()?.slots;
    for i in 0..RING_SLOTS {
        let pick = (id as usize + i) % RING_SLOTS;
        if std::sync::Arc::strong_count(&slots[pick].lease) == 1 {
            return Some(HudlessHold {
                texture: slots[pick].texture.clone(),
                _lease: std::sync::Arc::clone(&slots[pick].lease),
            });
        }
    }
    HUD_COUNTS[HUD_BUSY].fetch_add(1, Ordering::Relaxed);
    None
}

pub(crate) fn submitted(id: u64) {
    if id == 0 {
        return;
    }
    let copied = {
        let mut pending = lock(&HUD_PENDING);
        let at = pending.iter().position(|c| c.id == id);
        at.map(|i| pending.swap_remove(i))
    };
    if let Some(copied) = copied {
        let mut submitted = lock(&HUD_SUBMITTED);
        if submitted.len() >= 12 {
            submitted.remove(0);
        }
        submitted.push(copied);
    }
}

pub(crate) fn presented(shown: &ID3D12Resource) -> Option<HudlessHold> {
    let shown_addr = shown.as_raw() as usize;
    if !SHOWN
        .iter()
        .any(|s| s.load(Ordering::Relaxed) == shown_addr)
    {
        SHOWN[SHOWN_NEXT.fetch_add(1, Ordering::Relaxed) as usize % SHOWN.len()]
            .store(shown_addr, Ordering::Relaxed);
    }
    let chosen = {
        let mut submitted = lock(&HUD_SUBMITTED);
        take_latest_for(&mut submitted, shown_addr, |c| c.target)
    };
    if chosen.is_some() {
        HUD_COUNTS[HUD_TAGGED].fetch_add(1, Ordering::Relaxed);
    } else if wanted() {
        HUD_COUNTS[HUD_MISSING].fetch_add(1, Ordering::Relaxed);
    }

    static REPORT: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    let now = std::time::Instant::now();
    let should_report = {
        let mut report = lock(&REPORT);
        if report.is_none_or(|last| now.duration_since(last) >= std::time::Duration::from_secs(10))
        {
            *report = Some(now);
            true
        } else {
            false
        }
    };
    if should_report && wanted() {
        let take = |n: usize| HUD_COUNTS[n].swap(0, Ordering::Relaxed);
        let copies = take(HUD_COPIES);
        let tagged = take(HUD_TAGGED);
        let missing = take(HUD_MISSING);
        let composites = take(HUD_COMPOSITES);
        let again = take(HUD_AGAIN);
        let others = take(HUD_OTHERS);
        let busy = take(HUD_BUSY);
        let stale_layout = take(HUD_STALE);
        tracing::debug!(
            copies,
            tagged,
            missing,
            composites,
            again,
            others,
            busy,
            stale_layout,
            "hudless: capture stats (last 10s)"
        );
    }
    chosen.map(|c| c.hold)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn take_latest_selects_most_recent_for_target_and_keeps_other_targets() {
        let mut items = vec![(1u64, 0xAusize), (2, 0xB), (3, 0xA), (4, 0xB), (5, 0xA)];
        let got = take_latest_for(&mut items, 0xA, |x| x.1);
        assert_eq!(got, Some((5, 0xA)));
        assert_eq!(items, vec![(2, 0xB), (4, 0xB)]);
        assert_eq!(take_latest_for(&mut items, 0xC, |x| x.1), None);
        assert_eq!(items, vec![(2, 0xB), (4, 0xB)]);
    }

    #[test]
    fn ring_lease_blocks_reuse_until_dropped() {
        let lease = std::sync::Arc::new(());
        assert_eq!(std::sync::Arc::strong_count(&lease), 1);
        let hold = std::sync::Arc::clone(&lease);
        assert_eq!(std::sync::Arc::strong_count(&lease), 2);
        drop(hold);
        assert_eq!(std::sync::Arc::strong_count(&lease), 1);
    }
}
