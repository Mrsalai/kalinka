//! Device-only admission test. Run in an isolated process with the replay
//! fixture described in profiles/ridge/wave6/README.md. No GPU dispatches.
use super::{created, host, use_pipeline_cache};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

const WAVES: [&str; 2] = ["be6ce5d849d51127", "922e1d0ee1e19a85"];
const SOURCES: &str = include_str!("../../../../profiles/ridge/cbv6/sources.csv");
const MANIFEST: &str = include_str!("../../../../profiles/ridge/cbv6/manifest.csv");

thread_local! {
    static WAVE: std::cell::Cell<(bool, bool)> = const { std::cell::Cell::new((false, false)) };
}

// Called at the real DXIL admission boundary. A refused Wave PSO rebuilds
// with fallback=true, which must not count as a successful optimized PSO.
pub(super) fn observe_wave(hash: &str, selected: Option<&[u8]>, fallback: bool) {
    if WAVES.contains(&hash) {
        let skip = std::env::var("LARP_RIDGE_SKIP6").as_deref() == Ok("1");
        let exact = if skip {
            let expected: &[u8] = match hash {
                "be6ce5d849d51127" => include_bytes!("../../../../profiles/ridge/wave6/be6ce5d849d51127.skip.dxil"),
                "922e1d0ee1e19a85" => include_bytes!("../../../../profiles/ridge/wave6/922e1d0ee1e19a85.skip.dxil"),
                _ => unreachable!(),
            };
            selected == Some(expected)
        } else {
            selected.is_some()
        };
        WAVE.with(|event| event.set((exact, fallback)));
    }
}

fn fixture() {
    let path = |name| PathBuf::from(std::env::var_os(name).expect("missing smoke-test fixture"))
        .canonicalize().unwrap();
    let dir = path("LARP_RIDGE6_SMOKE_DIR");
    let cache = path("LARP_CACHE_DIR");
    assert_eq!(cache, dir.join("cache"));
    assert_eq!(path("LARP_SHADER_REPLACE"), dir.join("shader-replace"));
    assert!(dir.join(".ridge6-smoke").is_file());
    assert_eq!(cache.join("pipelines").canonicalize().unwrap(), cache.join("pipelines"));
    assert_eq!(cache.join("shaders").canonicalize().unwrap(), cache.join("shaders"));
    assert_ne!(std::env::var("LARP_WARP").as_deref(), Ok("1"));
    for k in ["LARP_RIDGE_DISPATCH", "LARP_RIDGE_WAVE6", "LARP_RIDGE_CBV6", "LARP_RIDGE_VIS6"] {
        assert_eq!(std::env::var(k).as_deref(), Ok("1"), "{k}");
    }
    assert_eq!(std::env::var("LARP_RIDGE_BIND").as_deref(), Ok("3"));
    crate::shader_replace::open().unwrap();
    crate::shader_cache::prepare_host_for_cache().expect("D3D12 cache hardware");
    crate::shader_cache::use_shader_cache(cache.join("shaders"));
    use_pipeline_cache(cache.join("pipelines"));
}

#[test]
#[ignore = "requires a D3D12 hardware device and isolated Ridge6 replay fixture"]
fn ridge_hardware() {
    fixture();
    let mut profiles = BTreeMap::new();
    for row in SOURCES.lines().skip(1).filter(|s| !s.is_empty()) {
        let s: Vec<_> = row.split(',').collect();
        let m = MANIFEST.lines().skip(1).map(|r| r.split(',').collect::<Vec<_>>())
            .find(|m| m[0] == s[0] && m[1] == s[1] && m[8] == s[8]).unwrap();
        let word = m[2].parse::<usize>().unwrap();
        let offset = s[7].parse::<usize>().unwrap();
        assert!(profiles.insert(s[0], (s[1], word, offset)).is_none());
    }
    assert_eq!(profiles.len(), 43);
    let mut list = created::list();
    list.sort_by_key(|item| !item.shaders.iter().any(|(_, id)|
        WAVES.contains(&id.as_str()) || matches!(id.as_str(), "df4b2c7798c14c90" | "a6a6702e5c2a8ba9")));
    let mut containers = created::containers();
    let mut keys = BTreeSet::new();
    let mut seen = BTreeSet::new();
    let mut armed = BTreeSet::new();
    let mut waves = BTreeSet::new();
    let mesh6_enabled = std::env::var("LARP_RIDGE_MESH6").as_deref() == Ok("1");
    let mut decoders = BTreeSet::new();
    let (mut failed, mut alt_psos, mut refused) = (0, 0, 0);
    for item in &list {
        if !item.shaders.iter().any(|(_, id)| profiles.contains_key(id.as_str()) || WAVES.contains(&id.as_str())) {
            continue;
        }
        let key = item.shaders.iter().map(|(_, id)| id.as_str()).collect::<Vec<_>>().join("+");
        // Preserve distinct mesh/pixel partnerships, including shared layouts.
        if !keys.insert(key.clone()) {
            continue;
        }
        let g = item.graphics();
        let shaders: Vec<_> = item.shaders.iter()
            .map(|(stage, hash)| containers.get_mut(hash).unwrap().resolve(stage)).collect();
        WAVE.with(|event| event.set((false, false)));
        let Some(p) = host::HostPipeline::new(&shaders, g.as_deref(), false) else {
            eprintln!("ridge6 refused key={key} reason=host_pso");
            failed += 1;
            continue;
        };
        let alt = p.alt_cbv.is_some();
        if mesh6_enabled && matches!(key.as_str(),
            "a6a6702e5c2a8ba9+43fc2af1f70920f1" | "df4b2c7798c14c90+d9fcb8a4425fc59b") {
            eprintln!("ridge6 decoder={key} user={:?} armed={}", p.stages[0].user_data, p.mesh6.is_some());
            let special = p.mesh6.as_ref().expect("single-block program missing");
            let material = std::env::var("LARP_RIDGE_MATERIAL6").as_deref() == Ok("1")
                && key.starts_with("a6a6702e5c2a8ba9+");
            eprintln!("ridge6 material={key} expected={material} armed={} stores={:?}",
                special.material_zero.is_some(), p.stages.iter().map(|s|s.translated().stores).collect::<Vec<_>>());
            assert_eq!(special.material_zero.is_some(), material);
            for promoted in [false, true] {
                assert!(special.pick(false, promoted).is_none());
                assert!(special.pick(true, promoted).is_some());
            }
            assert!(alt);
            decoders.insert(key.clone());
        } else {
            assert!(p.mesh6.is_none());
        }
        if alt {
            alt_psos += 1;
            assert!(p.compact_fallback.is_some());
        }
        assert_eq!(alt, p.stages.iter().any(|s| s.compact.as_ref().and_then(|c| c.alt_cbv).is_some()));
        for stage in &p.stages {
            let hash = stage.shader.hash.as_str();
            if WAVES.contains(&hash) {
                let (selected, retry) = WAVE.with(|event| event.get());
                let accepted = selected && !retry && !stage.translated().replaced && stage.compact.is_none();
                eprintln!("ridge6 wave={hash} selected={selected} retry={retry} accepted={accepted}");
                if accepted {
                    waves.insert(hash.to_owned());
                }
                continue;
            }
            let Some(&(kind, word, offset)) = profiles.get(hash) else { continue };
            assert_eq!(kind, stage.shader.stage);
            seen.insert(hash.to_owned());
            let Some(c) = &stage.compact else {
                eprintln!("ridge6 id={hash} key={key} alt={alt} refused=no_compact");
                refused += 1;
                continue;
            };
            // A pixel profile is offset by the paired mesh upload. Show the
            // actual descriptor type even when the PSO was not armed.
            let expected = word.checked_sub(offset).unwrap() + c.offset;
            let resolved = c.words.get(expected - c.offset).and_then(|&(row, k, mode)| {
                let slot = *c.slots.get(usize::from(row))?;
                let table = stage.plan.tables.iter().find(|t| t.slot == slot)?;
                let named = table.named.get(k as usize).copied().flatten();
                Some((slot, k, char::from(mode), named))
            });
            let named = resolved.and_then(|(_, _, _, named)| named);
            let plan = c.alt_cbv;
            eprintln!("ridge6 id={hash} stage={kind} key={key} alt={alt} armed={} word={expected} offset={} profile_offset={offset} named={named:?} descriptor={resolved:?} plan={plan:?}",
                plan.is_some(), c.offset);
            if let Some(plan) = plan {
                assert!(alt);
                assert_eq!(plan.word, expected);
                assert!(matches!(resolved, Some((_, _, 'r', _))));
                armed.insert(hash.to_owned());
            } else {
                refused += 1;
            }
        }
    }
    for id in profiles.keys() {
        if !armed.contains(*id) {
            eprintln!("ridge6 unarmed={id} listed={}", seen.contains(*id));
        }
    }
    eprintln!("ridge6 keys={} host_failed={failed} alternate_psos={alt_psos} unarmed_stages={refused} distinct_seen={}/43 distinct_armed={}/43 wave={}/2 cache={:?}",
        keys.len(), seen.len(), armed.len(), waves.len(), crate::shader_cache::stats());
    assert_eq!(waves.len(), 2);
    if mesh6_enabled {
        assert_eq!(decoders.len(), 2);
    }
    assert_eq!(seen.len(), profiles.len());
    assert!(!armed.is_empty());
    assert_eq!(failed, 0);
}

#[test]
#[ignore = "requires a D3D12 hardware device and isolated Ridge6 replay fixture"]
fn ridge_shadow_masks() {
    fixture();
    let mut containers = created::containers();
    for key in ["0a5ecfee6b79e13b", "bc76c37f9fa3672b", "12b0005a30bc18a9"] {
        let shader = containers.get_mut(key).expect(key).resolve("compute");
        let bytes = shader.dxil_bytes(false, false).expect(key);
        eprintln!("shadow {key} dxil={} hash={}", bytes.len(), blake3::hash(&bytes));
        assert!(host::HostPipeline::new(&[shader], None, false).is_some(), "{key}");
        if key == "0a5ecfee6b79e13b" {
            let old = include_bytes!("../../../../profiles/ridge/compute/0a5ecfee6b79e13b.base.dxil");
            assert!(bytes.len() < old.len(), "hair shader remained at {} bytes", old.len());
        }
    }
}
#[test]
#[ignore = "requires an isolated Ridge fixture and a D3D12 device"]
fn ridge_direct_device() {
    fixture();
    let mut containers = created::containers();
    let mut visited = BTreeSet::new();
    let (mut direct, mut mesh, mut failed) = (0, 0, 0);
    let all = created::list();
    let (a,b): (Vec<_>,Vec<_>) = all.iter().partition(|item| item.shaders.iter().any(|(stage,_)| *stage=="mesh"));
    let mut aa = a.into_iter();
    let mut bb = b.into_iter();
    for item in std::iter::from_fn(|| {
        let pair = [aa.next(), bb.next()];
        pair.iter().any(Option::is_some).then_some(pair)
    }).flatten().flatten() {
        let key = item.shaders.iter().map(|(_, id)| id.as_str()).collect::<Vec<_>>().join("+");
        if !visited.insert(key.clone()) { continue; }
        let g = item.graphics();
        let shaders: Vec<_> = item.shaders.iter().map(|(stage, hash)| containers.get_mut(hash).unwrap().resolve(stage)).collect();
        if let Some(p) = host::HostPipeline::new(&shaders, g.as_deref(), false) {
            direct += usize::from(p.stages.iter().any(|s| !s.plan.direct.is_empty()));
            mesh += usize::from(p.mesh);
            for s in &p.stages {
                for view in &s.plan.direct {
                    assert!(s.translated().host.root_srvs.contains(&view.root_slot));
                }
            }
        } else {
            eprintln!("rejected {key}");
            failed += 1;
        }
        if visited.len() == 256 { break; }
    }
    eprintln!("ridge_direct keys={} direct={direct} mesh={mesh} failed={failed}", visited.len());
    assert!(direct > 0 && mesh > 0);
    assert_eq!(failed, 0);
}
