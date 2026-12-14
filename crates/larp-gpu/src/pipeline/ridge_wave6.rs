//! Opt-in Wave64 emulation profiles for the Wave32 host. Admission is per
//! exact native DXIL, including the container header, even after cache reload.
use super::{Arc, OnceLock, Pair, compatible};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Profile {
    pair: Pair,
    skip: &'static [u8],
    // The branch proofs apply to specific Wave6 SSA graphs. Replacing either
    // side of that translation must not silently enable an old shortcut.
    digests: [&'static str; 3],
    selected: OnceLock<Option<Arc<[u8]>>>,
    shortcut: OnceLock<Option<Arc<[u8]>>>,
    mismatch: OnceLock<()>,
}

macro_rules! profile {
    ($id:literal, $native:literal, $wave:literal, $skip:literal) => {
        Profile {
            pair: Pair {
                stage: "compute",
                id: $id,
                base: include_bytes!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../profiles/ridge/wave6/",
                    $id,
                    ".base.dxil"
                )),
                opt: include_bytes!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../profiles/ridge/wave6/",
                    $id,
                    ".opt.dxil"
                )),
            },
            skip: include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../profiles/ridge/wave6/",
                $id,
                ".skip.dxil"
            )),
            digests: [$native, $wave, $skip],
            selected: OnceLock::new(),
            shortcut: OnceLock::new(),
            mismatch: OnceLock::new(),
        }
    };
}

static PROFILES: [Profile; 2] = [
    profile!(
        "be6ce5d849d51127",
        "2506269e776621ef3706a2a1ad5c5526f6a1f9ef0bd0b7ecf1926ce611ab6275",
        "3657049b976c0c873593ba9889488f8d055d2c28690326bde1ce0ca3a0646220",
        "81d1503aab0290f88cd4d01eb0bcb16b098ce03b225c30a52b0a0632f17bede9"
    ),
    profile!(
        "922e1d0ee1e19a85",
        "b40b4bd6c296f1d56641749c51970014660daab1fa51713c9e192170ff7ff609",
        "3a3553ebab418e8147abdbb0ca5856a3bc965798f28257b1a084e9401f80db73",
        "18c45188d164401c15d1b96bd222446a32cb04fe82b4b4e809043f0922e3087e"
    ),
];

fn candidate(
    stage: &str,
    hash: &str,
    origin: &str,
    quad: bool,
    fallback: bool,
) -> Option<&'static Profile> {
    if stage != "compute" || origin != "native" || quad || fallback {
        return None;
    }
    PROFILES.iter().find(|p| p.pair.id == hash)
}

impl Profile {
    fn select(&self, bytes: &[u8], skip: bool) -> Option<Arc<[u8]>> {
        let wave = self.admit(bytes)?;
        if !skip {
            return Some(wave);
        }
        let p = &self.pair;
        // Only embedded bytes are memoized here. Admission above still checks
        // every live or restored native program before returning either path.
        let code = self.shortcut.get_or_init(|| {
            let pinned = [p.base, p.opt, self.skip]
                .into_iter()
                .zip(self.digests)
                .all(|(code, digest)| blake3::hash(code).to_hex().as_str() == digest);
            if !pinned || !compatible(p.stage, p.opt, self.skip) {
                tracing::warn!(hash = p.id, pinned, "ridge_skip6 rejected, retaining Wave6");
                return None;
            }
            tracing::info!(hash = p.id, "ridge_skip6 selected");
            Some(Arc::from(self.skip))
        });
        Some(code.clone().unwrap_or(wave))
    }

    fn admit(&self, bytes: &[u8]) -> Option<Arc<[u8]>> {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let p = &self.pair;
        // Never memoize admission by hash. Different compiler settings (or a
        // new translator) can produce several native programs for one hash.
        if bytes != p.base {
            self.mismatch.get_or_init(|| {
                tracing::info!(
                    hash = p.id,
                    size = bytes.len(),
                    "ridge_wave6 source mismatch"
                );
            });
            return None;
        }
        self.selected
            .get_or_init(|| {
                if !compatible(p.stage, p.base, p.opt) {
                    tracing::warn!(hash = p.id, "ridge_wave6 invalid interface");
                    return None;
                }
                let selected = COUNT.fetch_add(1, Ordering::Relaxed) + 1;
                tracing::info!(
                    hash = p.id,
                    selected,
                    total = PROFILES.len(),
                    "ridge_wave6 selected"
                );
                Some(Arc::from(p.opt))
            })
            .clone()
    }
}

pub(super) fn select(
    stage: &str,
    hash: &str,
    origin: &str,
    bytes: &[u8],
    quad: bool,
    fallback: bool,
) -> Option<Arc<[u8]>> {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    static SKIP: OnceLock<bool> = OnceLock::new();
    let profile = candidate(stage, hash, origin, quad, fallback)?;
    if !*ENABLED.get_or_init(|| std::env::var("LARP_RIDGE_WAVE6").as_deref() == Ok("1")) {
        return None;
    }
    let skip = *SKIP.get_or_init(|| std::env::var("LARP_RIDGE_SKIP6").as_deref() == Ok("1"));
    profile.select(bytes, skip)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ridge_wave6_skip6_keeps_independent_variants_and_rechecks_inputs() {
        for p in &PROFILES {
            let wave = p.select(p.pair.base, false).unwrap();
            let skip = p.select(p.pair.base, true).unwrap();
            assert_eq!(wave.as_ref(), p.pair.opt);
            assert_eq!(skip.as_ref(), p.skip);
            assert!(compatible("compute", p.pair.base, &skip));
            assert!(Arc::ptr_eq(&wave, &p.select(p.pair.base, false).unwrap()));
            assert!(Arc::ptr_eq(&skip, &p.select(p.pair.base, true).unwrap()));
            assert!(p.select(&wave, true).is_none());
            assert!(p.select(&skip, true).is_none());
            let mut other = p.pair.base.to_vec();
            other[4] ^= 1;
            assert!(p.select(&other, true).is_none());
            assert!(p.select(&p.pair.base[1..], true).is_none());
        }
    }

    #[test]
    fn ridge_wave6_skip6_falls_back_to_wave_if_any_pin_is_stale() {
        for p in &PROFILES {
            for i in 0..3 {
                let mut digests = p.digests;
                digests[i] = "stale";
                let stale = Profile {
                    pair: Pair { ..p.pair },
                    skip: p.skip,
                    digests,
                    selected: OnceLock::new(),
                    shortcut: OnceLock::new(),
                    mismatch: OnceLock::new(),
                };
                assert_eq!(
                    stale.select(p.pair.base, true).unwrap().as_ref(),
                    p.pair.opt
                );
                assert!(stale.shortcut.get().unwrap().is_none());
            }
        }
    }

    #[test]
    fn ridge_wave6_only_accepts_exact_native_inputs_even_after_hit() {
        for p in &PROFILES {
            let hash = p.pair.id;
            let native = candidate("compute", hash, "native", false, false).unwrap();
            let mut input = p.pair.base.to_vec();
            input[4] ^= 1;
            assert!(native.admit(&input).is_none());
            input[4] ^= 1;
            let first = native.admit(&input).unwrap();
            assert_eq!(first.as_ref(), p.pair.opt);
            assert!(Arc::ptr_eq(&first, &native.admit(p.pair.base).unwrap()));
            *input.last_mut().unwrap() ^= 1;
            assert!(native.admit(&input).is_none());
            assert!(native.admit(&first).is_none());
            assert!(candidate("compute", hash, "native", true, false).is_none());
            assert!(candidate("compute", hash, "native", false, true).is_none());
            assert!(candidate("compute", hash, "replacement", false, false).is_none());
            assert!(candidate("compute", hash, "paired", false, false).is_none());
            assert!(candidate("mesh", hash, "native", false, false).is_none());
            assert!(candidate("compute", "unknown", "native", false, false).is_none());
        }
    }
}
