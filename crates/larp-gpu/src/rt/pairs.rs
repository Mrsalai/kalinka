//! Which programs trace which top level, and what each makes of geometry that
//! is not opaque (with `LARP_CARD_TIMES`): where opacity micromaps could be
//! used.
//!
//! A micromap says of a small triangle that it is clear, opaque or not known,
//! before a ray's flags are looked at. A program that tests each candidate by
//! the same texture ([`TESTS`]) sees what it saw. The others do not: to one that
//! forces everything opaque ([`FORCES_OPAQUE`]) leaves have been whole
//! triangles, to one that forces nothing opaque ([`FORCES_NOT`]) clear parts
//! have been candidates, and one that skips what is not opaque ([`SKIPS`]) would
//! meet the opaque parts of what it skipped. So a top level can have micromaps
//! only if all that trace it are of the first kind; the instances of every
//! other have them disabled (`D3D12_RAYTRACING_INSTANCE_FLAG_DISABLE_OMMS`).
//!
//! A top level is called by its scene's place in the engine's table and the bit
//! that chose its instances, with `LARP_NATIVE_RT`; else by its address.

use std::collections::HashMap;
use std::sync::Mutex;

/// Tests candidates itself.
const TESTS: u8 = 1;
const FORCES_OPAQUE: u8 = 2;
const FORCES_NOT: u8 = 4;
/// Skips what is not opaque, always or (with [`TESTS`]) where a lane's flags say so.
const SKIPS: u8 = 8;

/// The views a program traces (`t248` on), then those it picks from the view
/// heap: the kinds of its queries there. From the sources in `shaders/replace`.
const PROGRAMS: [(u64, [u8; 4], u8); 64] = [
    (0x002e_93a6_cc2a_a355, [0, 0, 0, 0], 1),
    (0x0273_7aba_304c_298a, [8, 0, 0, 0], 0),
    (0x07c9_3bfb_77fe_cebb, [0, 0, 0, 0], 1),
    (0x0873_f80d_d84a_3c5c, [2, 2, 0, 0], 0),
    (0x08e5_0a38_1bf0_a55d, [1, 4, 0, 0], 0),
    (0x0e64_f14f_ae06_0d04, [0, 0, 0, 0], 1),
    (0x0f93_82de_7390_1605, [1, 4, 0, 0], 0),
    (0x0fa0_a1fc_b90a_8d21, [1, 4, 0, 0], 0),
    (0x1250_dc06_56b3_c091, [1, 9, 0, 0], 0),
    (0x1782_9ac7_1aab_4e8d, [1, 1, 0, 0], 0),
    (0x2219_25bf_9ed4_e06e, [9, 0, 0, 0], 0),
    (0x22f3_f0f7_4693_bff9, [9, 0, 0, 0], 0),
    (0x306e_8053_bb5c_7b83, [1, 1, 4, 0], 0),
    (0x32ed_072b_9f84_5048, [2, 0, 0, 0], 0),
    (0x3592_426e_3e91_42d8, [4, 4, 4, 0], 0),
    (0x36f0_4a4e_d0ad_1d9b, [4, 5, 0, 0], 0),
    (0x381e_f164_94cc_782d, [1, 1, 4, 0], 0),
    (0x3adb_6fc8_6da1_1a5b, [1, 4, 0, 0], 0),
    (0x3d12_1c93_c7f9_a057, [5, 0, 0, 0], 0),
    (0x41d9_4341_5588_0e8a, [1, 4, 0, 0], 0),
    (0x43ce_3255_529b_200a, [1, 9, 0, 0], 0),
    (0x47c4_6db3_87f3_0d7e, [2, 0, 0, 0], 0),
    (0x4e81_6e1e_f600_ddcf, [2, 0, 0, 0], 0),
    (0x51ad_a146_938b_49a2, [2, 2, 0, 0], 0),
    (0x534b_3645_dd34_4ab2, [9, 0, 0, 0], 0),
    (0x559d_9f01_84e1_5fe3, [2, 0, 0, 0], 0),
    (0x5f13_c955_0dc4_ab39, [2, 0, 0, 0], 0),
    (0x645f_9200_02a6_a43f, [2, 0, 0, 0], 0),
    (0x693d_1d78_7d4a_22eb, [1, 9, 0, 0], 0),
    (0x6d7f_e774_5ab9_c6d8, [1, 1, 4, 0], 0),
    (0x7ec1_22fc_9eed_f367, [1, 9, 0, 0], 0),
    (0x8137_8347_8ebb_80e6, [9, 0, 0, 0], 0),
    (0x8816_46f6_29ed_5b13, [9, 0, 0, 0], 0),
    (0x8e5d_070d_8d47_93ea, [1, 1, 4, 0], 0),
    (0x96cc_b14e_f981_fd85, [0, 0, 0, 0], 1),
    (0x9701_445d_b7a7_e2f9, [9, 0, 0, 0], 0),
    (0x9ac4_b1d1_24bf_5473, [1, 4, 0, 0], 0),
    (0x9ad3_5778_22ed_8af2, [1, 9, 0, 0], 0),
    (0xa1b2_0bc4_7e3c_9597, [1, 1, 0, 0], 0),
    (0xa41f_0b55_3a07_e79d, [9, 0, 0, 0], 0),
    (0xa74a_0746_279f_960d, [4, 4, 0, 0], 0),
    (0xa96b_b7e1_9625_fc8d, [9, 0, 0, 0], 0),
    (0xaeb9_3e08_8825_0bd3, [4, 4, 0, 0], 0),
    (0xafee_a48b_bb99_13ad, [8, 1, 1, 0], 0),
    (0xb0f7_1128_0e29_8008, [9, 9, 0, 0], 0),
    (0xb1e1_f8b5_8b12_a8bb, [9, 0, 0, 0], 0),
    (0xb58e_b3ca_6ee4_6427, [4, 4, 4, 0], 0),
    (0xbe1e_7049_f0bd_75d0, [2, 0, 0, 0], 0),
    (0xbe59_cd59_3738_e557, [1, 1, 0, 0], 0),
    (0xc2d3_fdef_fa83_9418, [1, 9, 0, 0], 0),
    (0xc446_97c4_f620_d86e, [2, 0, 0, 0], 0),
    (0xca91_c139_2fd0_98a4, [1, 1, 4, 0], 0),
    (0xcaf9_6a32_2914_5fa6, [1, 0, 0, 0], 0),
    (0xd50c_03da_6d93_5d87, [1, 9, 0, 0], 0),
    (0xd5f6_125b_5272_3fc9, [1, 1, 4, 0], 0),
    (0xdbdb_f362_9872_7135, [0, 0, 0, 0], 1),
    (0xe8c9_6235_8d86_2e3f, [8, 1, 1, 0], 0),
    (0xe9c3_9e7e_fe3c_508d, [1, 9, 0, 0], 0),
    (0xf22a_76fc_b967_ee59, [1, 1, 4, 0], 0),
    (0xf607_780a_a8e5_02d0, [2, 2, 0, 0], 0),
    (0xf656_e96a_62bb_116b, [9, 0, 0, 0], 0),
    (0xf76a_be01_1ea6_78b3, [1, 4, 0, 0], 0),
    (0xfb51_5ca9_5d69_4c18, [1, 9, 0, 0], 0),
    (0xffd9_788b_a9fe_c033, [1, 9, 0, 0], 0),
];

/// The view [`traced`] is told for a structure picked from the view heap.
pub(super) const FROM_HEAP: u32 = u32::MAX;

fn kinds(hash: &str, view: u32) -> u8 {
    let Ok(hash) = u64::from_str_radix(hash, 16) else { return 0 };
    let Some((_, views, heap)) = PROGRAMS.iter().find(|p| p.0 == hash) else { return 0 };
    if view == FROM_HEAP { *heap } else { views.get(view as usize).copied().unwrap_or(0) }
}

fn said(kinds: u8) -> &'static str {
    match kinds {
        TESTS => "tests candidates",
        FORCES_OPAQUE => "all opaque",
        FORCES_NOT => "nothing opaque",
        SKIPS => "skips what is not opaque",
        0 => "not known",
        k if k & SKIPS != 0 => "tests candidates, some lanes skip what is not opaque",
        _ => "of several kinds",
    }
}

#[derive(Clone)]
struct Top {
    name: String,
    instances: u32,
}

#[derive(Default)]
struct Seen {
    /// By the title's address.
    tops: HashMap<u64, Top>,
    /// Dispatches by top level, program and view.
    traced: HashMap<(String, String, u32), u64>,
}
static SEEN: Mutex<Option<Seen>> = Mutex::new(None);

fn seen(f: impl FnOnce(&mut Seen)) {
    f(SEEN.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default());
}

/// A top level is built at `title`, of the engine's scene and choice.
pub(crate) fn built(title: u64, scene: Option<(u32, u32)>, instances: u32) {
    if crate::cardzones::times() {
        let name = scene.map_or_else(|| format!("{title:#x}"), |(scene, choice)| format!("scene {scene}.{choice}"));
        seen(|s| drop(s.tops.insert(title, Top { name, instances })));
    }
}

/// A dispatch of program `hash` traces the top level at `title` by `view`.
pub(super) fn traced(title: Option<u64>, hash: &str, view: u32) {
    if crate::cardzones::times() {
        seen(|s| {
            let title = title.unwrap_or(0);
            let name = s.tops.get(&title).map_or_else(|| format!("{title:#x}"), |t| t.name.clone());
            *s.traced.entry((name, hash.to_owned(), view)).or_default() += 1;
        });
    }
}

/// By top level: whether micromaps could go in, its instances, who traces it.
fn lines(seen: &mut Seen, frames: f64) -> Vec<String> {
    let instances: HashMap<&str, u32> = seen.tops.values().map(|t| (t.name.as_str(), t.instances)).collect();
    let mut by: std::collections::BTreeMap<String, Vec<(String, u32, u64)>> = Default::default();
    for ((top, hash, view), n) in seen.traced.drain() {
        by.entry(top).or_default().push((hash, view, n));
    }
    by.into_iter()
        .map(|(top, mut who)| {
            who.sort();
            let all = who.iter().fold(0, |all, (hash, view, _)| all | if kinds(hash, *view) == 0 { 0x80 } else { kinds(hash, *view) });
            let can = if all == TESTS { "micromaps could go in" } else { "no micromaps" };
            let who: Vec<String> = who
                .iter()
                .map(|(hash, view, n)| {
                    let view_name = if *view == FROM_HEAP { "heap".to_owned() } else { view.to_string() };
                    format!("{hash}/{view_name} {:.1} ({})", *n as f64 / frames, said(kinds(hash, *view)))
                })
                .collect();
            let n = instances.get(top.as_str()).map_or_else(String::new, |n| format!(", {n} instances"));
            format!("[{top}{n}: {can}; {}]", who.join(", "))
        })
        .collect()
}

/// With the card's times ([`crate::cardzones`]).
pub(crate) fn report(frames: f64) {
    let mut text = Vec::new();
    seen(|s| text = lines(s, frames));
    if !text.is_empty() {
        tracing::info!("top levels and who traces them (program/view, dispatches a frame): {}", text.join(" "));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each program of the table is a source that traces, and has the kinds
    /// its queries' own flags say; and none is missing.
    #[test]
    fn the_table_is_the_sources() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace");
        let read = |name: &str| std::fs::read_to_string(folder.join(name)).unwrap();
        let shared = read("trace_shadow_rays.hlsli");
        let mut found = 0;
        for entry in std::fs::read_dir(&folder).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            let Some(hash) = name.strip_suffix(".hlsl").and_then(|n| n.split('.').next()) else { continue };
            let mut source = read(&name);
            if source.contains("#include \"trace_shadow_rays.hlsli\"") {
                source += &shared;
            }
            let code: String = source.lines().map(|l| l.split("//").next().unwrap_or("")).collect::<Vec<_>>().join("\n");
            let program = PROGRAMS.iter().find(|p| p.0 == u64::from_str_radix(hash, 16).unwrap());
            assert_eq!(program.is_some(), code.contains(".TraceRayInline("), "{name}");
            let Some((_, views, heap)) = program else { continue };
            found += 1;
            let all = views.iter().fold(*heap, |all, v| all | v);
            let flags: Vec<&str> = code.split("RayQuery<").skip(1).map(|q| q.split('>').next().unwrap()).collect();
            let some = |flag: &str| flags.iter().any(|f| f.contains(flag));
            assert_eq!(all & FORCES_NOT != 0, some("FORCE_NON_OPAQUE"), "{name}");
            assert_eq!(all & FORCES_OPAQUE != 0, some("FORCE_OPAQUE"), "{name}");
            if some("CULL_NON_OPAQUE") {
                assert_ne!(all & SKIPS, 0, "{name}");
            }
            let forced = |f: &&str| f.contains("FORCE_") || f.contains("CULL_NON_OPAQUE");
            assert_eq!(all & TESTS != 0, !flags.iter().all(|f| forced(&f)), "{name}");
        }
        assert_eq!(found, PROGRAMS.len());
    }

    #[test]
    fn a_top_level_can_have_micromaps_if_all_test_for_themselves() {
        let mut seen = Seen::default();
        seen.tops.insert(0x10, Top { name: "scene 0.0".into(), instances: 7 });
        let mut trace = |top: &str, hash: &str, view| {
            seen.traced.insert((top.into(), hash.into(), view), 20);
        };
        trace("scene 0.0", "a1b20bc47e3c9597", 0);
        trace("scene 0.0", "002e93a6cc2aa355", FROM_HEAP);
        trace("scene 0.1", "a1b20bc47e3c9597", 1);
        trace("scene 0.1", "02737aba304c298a", 0);
        trace("0x99", "ffffffffffffffff", 0);
        let lines = lines(&mut seen, 10.0);
        assert_eq!(lines[0], "[0x99: no micromaps; ffffffffffffffff/0 2.0 (not known)]");
        assert_eq!(
            lines[1],
            "[scene 0.0, 7 instances: micromaps could go in; 002e93a6cc2aa355/heap 2.0 (tests candidates), \
             a1b20bc47e3c9597/0 2.0 (tests candidates)]"
        );
        assert!(lines[2].starts_with("[scene 0.1: no micromaps; 02737aba304c298a/0 2.0 (skips what is not opaque)"));
        assert!(seen.traced.is_empty());
    }
}
