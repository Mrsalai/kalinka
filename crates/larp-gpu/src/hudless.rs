//! The colour of a presented frame without the title's interface, for FSR
//! frame generation's HUD-less input (`hudless` in its configuration). The
//! title draws its interface into the texture it presents with one
//! triangle of its interface composite. Without this input the runtime
//! moves the interface with the scene, and the HUD, the minimap and text
//! ghost in the generated frames.
//!
//! [`before_target_draw`], called from `crate::draw` before a draw into a
//! single colour target with no depth while FSR frame generation runs
//! ([`wanted`]), copies the target into a texture of ours in front of the
//! draw when the target is one the title presents ([`SHOWN`]) and the draw
//! is the interface composite ([`INTERFACE_COMPOSITE`]). One copy a list
//! ([`crate::host::HostList::hudless`]). The copy is handed on at the
//! list's submission ([`submitted`], from `crate::host`), and the present
//! of its target ([`presented`], from `crate::dlssfg`) takes the first
//! copy submitted for it since the target's last present.
//!
//! Our textures rest in [`REST`] between uses: a reader moves one out of
//! it and back within its own list.
//!
//! Ported from iceboerg00/larp-amd via VGLALALA/vodka-rdna (cc81af5,
//! 4d0c6d9). `LARP_FG_HUDLESS=0` turns the capture off.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_COPY_DEST,
    D3D12_RESOURCE_STATES, ID3D12Resource,
};
use windows::core::Interface;

use crate::host::HostList;
use crate::object::This;
use crate::pipeline::host::HostPipeline;

/// The state our textures are in between uses: a copy's destination.
pub(crate) const REST: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_COPY_DEST;

/// The title's interface composite: one triangle that blends the
/// interface over the frame's colour, the frame's last draw into the
/// texture it presents. Its shaders' content hashes (`crate::pipeline`
/// `Shader::hash`).
const INTERFACE_COMPOSITE: [&str; 2] = ["0602c2384acbb3b2", "a78d088fa55aa495"];

/// How many textures the copies go to in turn: a present reads one while
/// later lists may already copy into another.
const TEXTURES: usize = 4;

/// Whether draws are looked at for the colour without the interface: FSR
/// frame generation runs, and `LARP_FG_HUDLESS=0` has not turned the
/// capture off (then frame generation works as it did without it).
#[inline]
pub(crate) fn wanted() -> bool {
    !off() && crate::dlssfg::generated_each() != 0 && crate::dlssfg::running() == Some(crate::dlssfg::Generator::Fsr)
}

fn off() -> bool {
    static OFF: OnceLock<bool> = OnceLock::new();
    *OFF.get_or_init(|| {
        let off = switched_off(std::env::var("LARP_FG_HUDLESS").ok().as_deref());
        if off {
            tracing::info!("frame generation: LARP_FG_HUDLESS=0, no colour without the interface is captured");
        }
        off
    })
}

/// `LARP_FG_HUDLESS`'s value turns the capture off.
fn switched_off(value: Option<&str>) -> bool {
    value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

/// A draw of a pipeline with these shader hashes is the interface
/// composite (`triangle`: one triangle, one instance).
fn is_composite<'a>(triangle: bool, hashes: impl Iterator<Item = &'a str> + Clone) -> bool {
    triangle && INTERFACE_COMPOSITE.iter().all(|wanted| hashes.clone().any(|h| h == *wanted))
}

/// The host textures of the last presents (their addresses).
static SHOWN: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];
static SHOWN_NEXT: AtomicUsize = AtomicUsize::new(0);

/// A copy of a presented texture taken in front of the interface composite.
struct Copied {
    id: u64,
    /// The host texture copied (its address).
    target: usize,
    texture: ID3D12Resource,
}

/// The copies recorded in lists not submitted yet, and those submitted and
/// not presented yet, in submission order.
static PENDING: Mutex<Vec<Copied>> = Mutex::new(Vec::new());
static SUBMITTED: Mutex<Vec<Copied>> = Mutex::new(Vec::new());
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

/// The textures the copies go to, with their size and format.
struct Textures {
    size: [u32; 2],
    format: i32,
    textures: [ID3D12Resource; TEXTURES],
}

static MADE: Mutex<Option<Textures>> = Mutex::new(None);

// Since the last line about them (every ten seconds): copies recorded,
// presents given one, presents with the capture wanted that had none,
// composite draws, those after a copy in their list, draws of other
// pipelines into a presented texture, copies with no free texture.
static COUNTS: [AtomicU64; 7] = [const { AtomicU64::new(0) }; 7];
const COPIES: usize = 0;
const GIVEN: usize = 1;
const MISSING: usize = 2;
const COMPOSITES: usize = 3;
const AGAIN: usize = 4;
const OTHERS: usize = 5;
const BUSY: usize = 6;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Before a draw of `pipeline` into `target` alone (no depth), with
/// [`wanted`]: if `target` is a texture the title presents and the draw is
/// its interface composite, the target as it is now, the frame without the
/// interface, is copied into a texture of ours, recorded into `list` in
/// front of the draw. One copy a list. Other pipelines that draw into a
/// presented texture are logged once each with their shader hashes: an
/// interface they draw before the composite is in the copy.
pub(crate) fn before_target_draw(list: &HostList, target: This, pipeline: &HostPipeline, triangle: bool) {
    let Some(host_texture) = crate::resource::host_copy(target) else { return };
    let texture = &host_texture.texture;
    let shown = texture.as_raw() as usize;
    if !SHOWN.iter().any(|s| s.load(Relaxed) == shown) {
        return;
    }
    if !is_composite(triangle, pipeline.stages.iter().map(|s| s.shader.hash.as_str())) {
        COUNTS[OTHERS].fetch_add(1, Relaxed);
        static SEEN: Mutex<Vec<usize>> = Mutex::new(Vec::new());
        let key = std::ptr::from_ref(pipeline) as usize;
        let mut seen = lock(&SEEN);
        if !seen.contains(&key) && seen.len() < 24 {
            seen.push(key);
            let hashes: Vec<&str> = pipeline.stages.iter().map(|s| s.shader.hash.as_str()).collect();
            tracing::debug!(
                pipeline = %pipeline.name,
                triangle,
                hashes = ?hashes,
                after_the_copy_in_its_list = list.hudless() != 0,
                "frame generation: another pipeline draws into the texture the title presents (an interface \
                 drawn before the interface composite is in the colour without the interface)"
            );
        }
        return;
    }
    COUNTS[COMPOSITES].fetch_add(1, Relaxed);
    if list.hudless() != 0 {
        COUNTS[AGAIN].fetch_add(1, Relaxed);
        return;
    }
    // The title's barriers recorded so far go first: the layout the
    // target is in at this point of the list is the one they leave.
    list.flush_pending_barriers();
    let Some(layout) = list.layout_of_now(&host_texture, 0) else {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::warn!(
                "frame generation: the presented texture has no layout of its first subresource; no colour \
                 without the interface is copied (said once)"
            );
        }
        return;
    };
    let id = NEXT_ID.fetch_add(1, Relaxed) + 1;
    let Some(copy) = texture_for(texture, id) else { return };
    // To a layout that holds the copy's read, the copy, back to the layout
    // the draw finds it in.
    let [to, back] = crate::barriers::around(texture, crate::barriers::WHOLE, layout, crate::barriers::ACCESS_COPY_SOURCE);
    crate::barriers::record_textures(&list.list, std::slice::from_ref(&to));
    list.note_gpu_work();
    // SAFETY: an open list; the source is in a copy-source layout in it,
    // ours is a copy's destination ([`REST`]); same size, one level,
    // formats of one family ([`texture_for`]).
    unsafe { list.list.CopyResource(&copy, texture) };
    crate::barriers::record_textures(&list.list, std::slice::from_ref(&back));
    list.keep(&copy);
    // The host copy outlives the title's release of its resource until the
    // list has run.
    list.hold(Box::new(host_texture.clone()));
    {
        let mut pending = lock(&PENDING);
        // Lists recorded and never submitted leave their copies behind.
        pending.retain(|c| id.saturating_sub(c.id) < 16);
        pending.push(Copied { id, target: shown, texture: copy });
    }
    list.mark_hudless(id);
    COUNTS[COPIES].fetch_add(1, Relaxed);
    static ONCE: AtomicBool = AtomicBool::new(false);
    if !ONCE.swap(true, Relaxed) {
        // SAFETY: a live texture.
        let desc = unsafe { texture.GetDesc() };
        tracing::info!(
            width = desc.Width,
            height = desc.Height,
            format = desc.Format.0,
            pipeline = %pipeline.name,
            "frame generation: the colour without the interface is copied in front of the title's interface \
             composite (first time)"
        );
    }
}

/// One of our textures for copy `id` of `target`, made like it in the
/// swap chain's format of its family: the first of them from `id` on that
/// no pending or submitted copy names. None if `target` is no plain 2D
/// texture of a format that is shown, or all are in use.
fn texture_for(target: &ID3D12Resource, id: u64) -> Option<ID3D12Resource> {
    // SAFETY: a live texture.
    let desc = unsafe { target.GetDesc() };
    let plain = desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
        && desc.DepthOrArraySize == 1
        && desc.MipLevels == 1
        && desc.SampleDesc.Count == 1;
    let Some(format) = crate::host::swap_format(desc.Format).filter(|_| plain) else {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::warn!(
                format = desc.Format.0,
                levels = desc.MipLevels,
                samples = desc.SampleDesc.Count,
                "frame generation: the presented texture cannot be copied for the colour without the interface \
                 (said once)"
            );
        }
        return None;
    };
    let size = [u32::try_from(desc.Width).ok()?, desc.Height];
    let mut made = lock(&MADE);
    if made.as_ref().is_none_or(|t| t.size != size || t.format != format.0) {
        let mut ours = desc;
        ours.Format = format;
        ours.Flags = D3D12_RESOURCE_FLAG_NONE;
        ours.Alignment = 0;
        let textures = (0..TEXTURES).map(|_| crate::dlssfg::texture(&ours, REST)).collect::<Option<Vec<_>>>()?;
        // Lists and presents that name the old ones hold them.
        *made = Some(Textures { size, format: format.0, textures: textures.try_into().ok()? });
    }
    let textures = &made.as_ref()?.textures;
    let pending = lock(&PENDING);
    let submitted = lock(&SUBMITTED);
    let busy = |i: usize| {
        let at = textures[i].as_raw();
        pending.iter().chain(submitted.iter()).any(|c| c.texture.as_raw() == at)
    };
    match free_slot(id, busy) {
        Some(i) => Some(textures[i].clone()),
        None => {
            COUNTS[BUSY].fetch_add(1, Relaxed);
            None
        }
    }
}

/// The first of the [`TEXTURES`] slots from `id` on, in turn, that is not
/// `busy`.
fn free_slot(id: u64, busy: impl Fn(usize) -> bool) -> Option<usize> {
    (0..TEXTURES).map(|i| (id as usize).wrapping_add(i) % TEXTURES).find(|&i| !busy(i))
}

/// A host list that recorded copy `id` (0: none) is submitted, in
/// submission order, before the present that follows it.
pub(crate) fn submitted(id: u64) {
    if id == 0 {
        return;
    }
    let copied = {
        let mut pending = lock(&PENDING);
        pending.iter().position(|c| c.id == id).map(|i| pending.swap_remove(i))
    };
    if let Some(copied) = copied {
        let mut submitted = lock(&SUBMITTED);
        if submitted.len() >= 8 {
            submitted.remove(0);
        }
        submitted.push(copied);
    }
}

/// The first of `queue` that `is_for`, taken, with every other that is
/// dropped: a copy is never left for a later present.
fn take_first<T>(queue: &mut Vec<T>, is_for: impl Fn(&T) -> bool) -> Option<T> {
    let first = queue.iter().position(&is_for).map(|i| queue.remove(i));
    queue.retain(|c| !is_for(c));
    first
}

/// At every present of host texture `shown`, frame generation or not: it
/// is one the title presents ([`SHOWN`]), and the first copy of it
/// submitted since its last present, if any, is the frame's colour without
/// the interface, in [`REST`].
pub(crate) fn presented(shown: &ID3D12Resource) -> Option<ID3D12Resource> {
    let at = shown.as_raw() as usize;
    if !SHOWN.iter().any(|s| s.load(Relaxed) == at) {
        SHOWN[SHOWN_NEXT.fetch_add(1, Relaxed) % SHOWN.len()].store(at, Relaxed);
    }
    let first = take_first(&mut lock(&SUBMITTED), |c| c.target == at);
    if first.is_some() {
        COUNTS[GIVEN].fetch_add(1, Relaxed);
    } else if wanted() {
        COUNTS[MISSING].fetch_add(1, Relaxed);
    }
    static REPORT: Mutex<Option<Instant>> = Mutex::new(None);
    let now = Instant::now();
    let due = {
        let mut report = lock(&REPORT);
        let due = report.is_none_or(|last| now.duration_since(last) >= Duration::from_secs(10));
        if due {
            *report = Some(now);
        }
        due
    };
    if due {
        let take = |n: usize| COUNTS[n].swap(0, Relaxed);
        tracing::debug!(
            copies = take(COPIES),
            given = take(GIVEN),
            missing = take(MISSING),
            composites = take(COMPOSITES),
            again = take(AGAIN),
            others = take(OTHERS),
            busy = take(BUSY),
            "frame generation: colour without the interface, last ten seconds"
        );
    }
    first.map(|c| c.texture)
}

#[cfg(test)]
mod tests {
    use super::{INTERFACE_COMPOSITE, TEXTURES, free_slot, is_composite, switched_off, take_first};

    #[test]
    fn the_switch_turns_the_capture_off_only_when_asked() {
        assert!(!switched_off(None));
        assert!(!switched_off(Some("1")));
        assert!(!switched_off(Some("")));
        for off in ["0", "off", "false", "no", " OFF ", "No"] {
            assert!(switched_off(Some(off)), "{off}");
        }
    }

    #[test]
    fn only_one_triangle_of_both_composite_shaders_is_the_composite() {
        let both = INTERFACE_COMPOSITE;
        assert!(is_composite(true, both.iter().copied()));
        assert!(is_composite(true, both.iter().rev().copied()));
        assert!(!is_composite(false, both.iter().copied()));
        assert!(!is_composite(true, both[..1].iter().copied()));
        assert!(!is_composite(true, ["0602c2384acbb3b2", "0000000000000000"].into_iter()));
    }

    #[test]
    fn a_copy_takes_the_next_texture_not_in_use() {
        assert_eq!(free_slot(0, |_| false), Some(0));
        assert_eq!(free_slot(5, |_| false), Some(5 % TEXTURES));
        assert_eq!(free_slot(1, |i| i == 1), Some(2));
        assert_eq!(free_slot(3, |i| i == 3), Some(0));
        assert_eq!(free_slot(u64::MAX, |_| false), Some((u64::MAX as usize) % TEXTURES));
        assert_eq!(free_slot(2, |_| true), None);
    }

    #[test]
    fn a_present_takes_the_first_copy_of_its_texture_and_drops_the_rest() {
        let mut queue = vec![(1, 'a'), (2, 'b'), (3, 'a'), (4, 'b')];
        assert_eq!(take_first(&mut queue, |c| c.1 == 'a'), Some((1, 'a')));
        assert_eq!(queue, vec![(2, 'b'), (4, 'b')]);
        assert_eq!(take_first(&mut queue, |c| c.1 == 'a'), None);
        assert_eq!(take_first(&mut queue, |c| c.1 == 'b'), Some((2, 'b')));
        assert!(queue.is_empty());
    }
}
