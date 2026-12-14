//! A sampled upper bound on mesh fusion, never used for command emission.
//! Same command list and frame, matching epochs and root fingerprints do
//! not prove that implicit barriers, descriptor contents or indirect group
//! counts match. No readbacks. Keep all adjacent calls on a sampled frame.
use super::{Arg, HostList, HostPipeline, Interface, State};
use crate::cardzones::ridge_time;
use std::cell::Cell;
use std::collections::{HashMap, hash_map::DefaultHasher};
use std::hash::{Hash, Hasher};
use std::sync::{
    Mutex,
    atomic::{AtomicU64, Ordering::Relaxed},
};

#[derive(Default, Clone, Copy)]
struct Key {
    seq: u64,
    frame: u64,
    list: u64,
    epoch: u64,
    refresh: u64,
    uses: u64,
    ms: u64,
    ps: u64,
    pipeline: usize,
    fixed: u64,
    roots: u64,
    b9: u32,
    b_other: u64,
    t3: u64,
    t252: u64,
    pixel: u64,
    args: u64,
    offset: u64,
    stride: u32,
    reject: u8,
}

const MODES: usize = 5;
#[derive(Clone, Copy, Default)]
struct Run {
    key: Key,
    len: [u32; MODES],
}

#[derive(Default)]
struct Stats {
    calls: u64,
    counted: u64,
    stores: u64,
    unknown: u64,
    adjacent: u64,
    epoch: u64,
    refresh: u64,
    uses: u64,
    pso: u64,
    ps: u64,
    fixed: u64,
    pixel: u64,
    roots: u64,
    t3: u64,
    t252: u64,
    b9: u64,
    b_other: u64,
    scattered: u64,
    cover: [[u64; 4]; MODES],
    longest: [u32; MODES],
}

impl Stats {
    fn append(&mut self, last: Option<Run>, k: Key) -> Option<Run> {
        self.calls += 1;
        self.counted += u64::from(k.reject & 1 != 0);
        self.stores += u64::from(k.reject & 2 != 0);
        self.unknown += u64::from(k.reject & 4 != 0);
        if k.reject != 0 {
            return None;
        }
        let mut run = Run {
            key: k,
            len: [1; MODES],
        };
        if let Some(old) =
            last.filter(|r| (r.key.seq, r.key.frame, r.key.list) == (k.seq, k.frame, k.list))
        {
            let prev = old.key;
            let epoch = prev.epoch.wrapping_add(1) != k.epoch;
            let refresh = prev.refresh != k.refresh;
            let uses = prev.uses != k.uses;
            let pso = prev.pipeline != k.pipeline || prev.ms != k.ms;
            let ps = prev.ps != k.ps;
            let fixed = prev.fixed != k.fixed;
            let pixel = prev.pixel != k.pixel;
            let roots = prev.roots != k.roots;
            let b9 = prev.b9 != k.b9;
            let b_other = prev.b_other != k.b_other;
            let t3 = prev.t3 != k.t3;
            let t252 = prev.t252 != k.t252;
            let scattered = prev.args != k.args
                || prev.stride != k.stride
                || prev.offset.checked_add(u64::from(prev.stride)) != Some(k.offset);
            self.adjacent += 1;
            macro_rules! note { ($($f:ident),*)=>{$(self.$f+=u64::from($f);)*} }
            note!(
                epoch, refresh, uses, pso, ps, fixed, pixel, roots, b9, b_other, t3, t252,
                scattered
            );
            // Relax only mesh roots, then PS roots, to identify how far a
            // descriptor rewrite could go. No mode crosses tracked barriers.
            let fixed_ok = !(epoch || refresh || uses || pso || ps || fixed);
            let ms_ok = fixed_ok && !pixel && !roots && !t252;
            let remap = ms_ok && !b_other && !t3;
            let identical = remap && !b9;
            let keep = [identical && !scattered, identical, remap, ms_ok, fixed_ok];
            for (i, same) in keep.into_iter().enumerate() {
                if same {
                    run.len[i] = old.len[i].saturating_add(1)
                }
            }
        }
        // Count calls in runs >= threshold including their first calls.
        // No tail flush is needed when lists stop or a thread exits.
        for (i, len) in run.len.into_iter().enumerate() {
            self.longest[i] = self.longest[i].max(len);
            for (j, threshold) in [2, 4, 16, 64].into_iter().enumerate() {
                self.cover[i][j] += if len == threshold {
                    u64::from(len)
                } else {
                    u64::from(len > threshold)
                };
            }
        }
        Some(run)
    }
}

type Rows = HashMap<(u64, u64, u64), Stats>;
static DATA: [Mutex<Option<Rows>>; 32] = [const { Mutex::new(None) }; 32];
static LOST: AtomicU64 = AtomicU64::new(0);
thread_local! { static LAST:Cell<Option<Run>>=const{Cell::new(None)}; }

#[inline]
pub(super) fn cut() {
    if crate::ridge::enabled() {
        let _ = LAST.try_with(|c| c.set(None));
    }
}

fn fixed(s: &State) -> u64 {
    let mut h = DefaultHasher::new();
    (
        s.host_roots[0],
        s.host_heaps,
        s.targets_key,
        s.depth,
        s.depth_state,
        s.topology,
        s.stencil,
        s.quad_bits,
        s.target_handles.as_slice(),
        s.depth_handle,
    )
        .hash(&mut h);
    s.blend.map(|a| a.map(f32::to_bits)).hash(&mut h);
    s.depth_bounds.map(|a| a.map(f32::to_bits)).hash(&mut h);
    s.viewports.len().hash(&mut h);
    for v in &s.viewports {
        [
            v.TopLeftX, v.TopLeftY, v.Width, v.Height, v.MinDepth, v.MaxDepth,
        ]
        .map(f32::to_bits)
        .hash(&mut h)
    }
    for r in &s.scissors {
        [r.left, r.top, r.right, r.bottom].hash(&mut h)
    }
    h.finish()
}

#[allow(clippy::too_many_arguments)]
#[inline]
pub(super) fn observe(
    s: &State,
    list: &HostList,
    p: &HostPipeline,
    kind: u32,
    stride: u32,
    max: u32,
    counted: bool,
    args: u64,
    offset: u64,
) {
    if !crate::ridge::sample_gpu() || !ridge_time::reporting() {
        return;
    }
    if kind != 10 {
        cut();
        return;
    }
    let mut k = Key {
        seq: crate::ridge::seq(),
        frame: crate::ridge::frame_id(),
        list: list.id(),
        epoch: list.indirect_epoch(),
        refresh: list.refresh_key().1,
        uses: list.uses_key().1,
        pipeline: s.host_pipeline,
        fixed: fixed(s),
        args,
        offset,
        stride,
        ..Default::default()
    };
    if max != 1 || counted || stride < 12 || stride % 4 != 0 {
        k.reject |= 1
    }
    if (k.pipeline != p.pso.as_raw() as usize
        && !p.alt_cbv.as_ref().is_some_and(|a| k.pipeline == a.pso.as_raw() as usize))
        || s.host_roots[0] != p.root.as_raw() as usize {
        k.reject |= 4
    }
    let mut ms_data = None;
    let mut mesh_t3 = None;
    let mut tables = None;
    let mut ps_params = 0u64;
    let mut expected = 0u64;
    for stage in &p.stages {
        let hash = u64::from_str_radix(&stage.shader.hash, 16).unwrap_or_default();
        let mesh = stage.shader.stage == "mesh";
        if mesh {
            k.ms = hash;
            ms_data = stage.user_data.map(|d| d.0)
        } else if stage.shader.stage == "pixel" {
            k.ps = hash
        } else {
            k.reject |= 4
        }
        if stage.translated().stores {
            k.reject |= 2
        }
        if hash == 0 {
            k.reject |= 4
        }
        let mut mask = 0u64;
        for param in stage.user_data.map(|d| d.0).into_iter().chain(
            stage
                .root_srvs
                .iter()
                .chain(&stage.root_cbvs)
                .chain(&stage.root_uavs)
                .map(|d| d.1),
        ) {
            if param >= 64 {
                k.reject |= 4;
                continue;
            }
            mask |= 1u64 << param;
        }
        expected |= mask;
        if !mesh {
            ps_params |= mask
        }
        for &(slot, param) in &stage.root_srvs {
            if mesh && slot == 3 {
                mesh_t3 = Some(param)
            }
            // t252 is stage-local. The PS copy belongs to the PS fingerprint.
            if mesh && slot == larp_shader::emit::SLOT_TABLES {
                tables = Some(param)
            }
        }
    }
    if k.ms == 0 {
        k.reject |= 4
    }
    let mut pixel = DefaultHasher::new();
    let mut other = DefaultHasher::new();
    for (i, a) in s.sent.had[0].iter().enumerate() {
        if a.kind == 0 {
            continue;
        }
        let bit = 1u64.checked_shl(i as u32).unwrap_or_default();
        expected &= !bit;
        let param = Some(i as u32);
        if param == ms_data && a.kind == Arg::Constants as u8 {
            let words = a.words();
            k.b9 = words.get(9).copied().unwrap_or_default();
            let mut h = DefaultHasher::new();
            words[..words.len().min(9)].hash(&mut h);
            words.get(10..).hash(&mut h);
            k.b_other = h.finish();
        } else if param == mesh_t3 {
            k.t3 = a.value
        } else if param == tables {
            k.t252 = a.value
        } else {
            let h = if ps_params & bit != 0 {
                &mut pixel
            } else {
                &mut other
            };
            (i, a.kind).hash(h);
            if a.kind == Arg::Constants as u8 {
                a.words().hash(h)
            } else {
                a.value.hash(h)
            }
        }
    }
    if expected != 0 {
        k.reject |= 4
    }
    k.roots = other.finish();
    k.pixel = pixel.finish();
    let Ok(mut slot) = DATA[k.list as usize % DATA.len()].try_lock() else {
        LOST.fetch_add(1, Relaxed);
        cut();
        return;
    };
    let stats = slot
        .get_or_insert_with(Default::default)
        .entry((k.seq, k.ms, k.ps))
        .or_default();
    if LAST.try_with(|v| v.set(stats.append(v.take(), k))).is_err() {
        LOST.fetch_add(1, Relaxed);
    }
}

fn write_rows(w: &mut dyn std::io::Write, batch: Vec<Rows>, header: bool) -> std::io::Result<()> {
    if header {
        write!(
            w,
            "seq,cycle,mesh,pixel,calls,counted_or_bad,stores,unknown,adjacent,epoch,refresh,uses,pso,ps,fixed,ps_roots,other_roots,t3,t252,b9,b_other,scattered"
        )?;
        for mode in ["contiguous", "identical", "remap9", "mesh_roots", "fixed"] {
            for field in ["ge2", "ge4", "ge16", "ge64", "max"] {
                write!(w, ",{mode}_{field}")?;
            }
        }
        writeln!(w)?;
    }
    // Shards and late rows with the same seq/hash pair are additive,
    // except *_max, which must be merged by max.
    for ((seq, ms, ps), s) in batch.into_iter().flatten() {
        write!(
            w,
            "{seq},{},{ms:016x},{ps:016x}",
            seq.saturating_sub(1) / 12
        )?;
        for v in [
            s.calls,
            s.counted,
            s.stores,
            s.unknown,
            s.adjacent,
            s.epoch,
            s.refresh,
            s.uses,
            s.pso,
            s.ps,
            s.fixed,
            s.pixel,
            s.roots,
            s.t3,
            s.t252,
            s.b9,
            s.b_other,
            s.scattered,
        ] {
            write!(w, ",{v}")?
        }
        for (v, len) in s.cover.into_iter().zip(s.longest) {
            write!(w, ",{},{},{},{},{len}", v[0], v[1], v[2], v[3])?
        }
        writeln!(w)?;
    }
    Ok(())
}

pub(super) fn report(seq: u64) {
    if !crate::ridge::enabled() || !ridge_time::reporting() {
        return;
    }
    let mut batch = Vec::new();
    for shard in &DATA {
        if let Ok(mut slot) = shard.try_lock() {
            if let Some(rows) = slot.take() {
                batch.push(rows)
            }
        }
    }
    let lost = LOST.swap(0, Relaxed);
    if lost > 0 {
        tracing::warn!("ridge_fusion seq={seq} missed={lost}")
    }
    if batch.is_empty() {
        return;
    }
    ridge_time::fusion(move |w| {
        static START: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
        write_rows(w, batch, START.swap(false, Relaxed))
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn probes_count_full_runs_and_never_cross_epoch_changes() {
        let mut stats = Stats::default();
        let mut run = None;
        for i in 0..68 {
            run = stats.append(
                run,
                Key {
                    offset: 12 * i,
                    stride: 12,
                    epoch: i + u64::from(i >= 65),
                    ..Default::default()
                },
            );
        }
        assert_eq!(stats.cover, [[68, 65, 65, 65]; MODES]);
        assert_eq!(stats.longest, [65; MODES]);
        assert_eq!((stats.epoch, stats.adjacent), (1, 67));
    }
    #[test]
    fn probes_distinguish_mesh_and_pixel_changes() {
        let mut stats = Stats::default();
        let mut r = None;
        for i in 0..16 {
            r = stats.append(
                r,
                Key {
                    offset: 12 * i,
                    stride: 12,
                    epoch: i,
                    t3: i / 8,
                    b9: i as u32,
                    pixel: i / 4,
                    ..Default::default()
                },
            );
        }
        assert_eq!(stats.longest, [1, 1, 4, 4, 16]);
        assert_eq!((stats.b9, stats.t3, stats.pixel), (15, 1, 3));
        assert!(
            stats
                .append(
                    r,
                    Key {
                        epoch: 16,
                        reject: 7,
                        ..Default::default()
                    }
                )
                .is_none()
        );
        assert_eq!(
            (stats.calls, stats.unknown, stats.stores, stats.counted),
            (17, 1, 1, 1)
        );
    }
    #[test]
    fn different_frames_lists_and_states_break_all_chains() {
        let mut stats = Stats::default();
        let mut r = None;
        for i in 0..10 {
            let mut k = Key {
                epoch: i,
                ..Default::default()
            };
            match i {
                1 => k.frame = 2,
                2 => k.list = 2,
                3 => k.fixed = 1,
                4 => k.refresh = 1,
                5 => k.uses = 1,
                6 => k.pipeline = 1,
                7 => k.ps = 1,
                8 => k.seq = 1,
                _ => {}
            }
            r = stats.append(r, k);
        }
        assert_eq!(stats.longest, [1; MODES]);
        let mut out = Vec::new();
        write_rows(&mut out, vec![HashMap::from([((3, 4, 7), stats)])], true).unwrap();
        assert_eq!(
            String::from_utf8(out)
                .unwrap()
                .lines()
                .map(|l| l.split(',').count())
                .collect::<Vec<_>>(),
            [47, 47]
        );
    }
}
