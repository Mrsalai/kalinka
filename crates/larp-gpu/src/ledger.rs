//! The card memory ledger (`LARP_VRAM_LEDGER=1`, off by default): one line
//! beside each card memory summary that says who holds the host textures
//! and the layer's heaps, to tell memory held for nothing from the title's
//! own load while the player roams. It counts and logs; it changes nothing
//! the title or the card sees.
//!
//! - **Placed textures** (`crate::resource` `PLACED_TEXTURES`): textures
//!   the title placed in its own memory with no resource object have a
//!   resource of ours kept for the run, and so its host copy once made. Of
//!   their host copies: the bytes, those no list has drawn for 60 s and
//!   for 300 s (a draw notes its use in `HostList::uses`), those of an
//!   address that has since been given another description (superseded),
//!   those the host wrote (only on the card: they could not be made again
//!   from title memory), and of the idle ones those still held by
//!   something besides the resource (a descriptor slot, a list, a staged
//!   view).
//! - **Title textures**: the host copies of the title's resource objects
//!   alive (not placed).
//! - **Released, still held**: host copies whose title object was
//!   released and which are not destroyed yet (a submission still running,
//!   or a holder that did not let go).
//! - **Heaps**: the layer's placed-buffer heaps by kind (`crate::heaps`),
//!   their bytes and the free bytes in them.
//! - **First binds**: title pipelines bound for the first time, and
//!   **past target**: textures placed in a heap made while the card was
//!   past its target (`crate::texheap`).
//! - **Ray Reconstruction fallbacks** (`crate::rr` `gather`) by reason: the
//!   G-buffer pass not yet seen since the guides were reset, seen at
//!   another size, or not bound in the last frames (with how many frames
//!   ago it was), and any other; and the guide resets (`reset_guides`):
//!   those that drop every frame's bindings (the title's frame reset) and
//!   camera cuts. A fallback makes DLSS SR if it is not resident.
//! - **Idle title textures**: bytes of the title's host textures no list
//!   has drawn for 60 s and 300 s.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::OnceLock;

fn requested(raw: Option<&str>) -> bool {
    raw.is_some_and(|raw| raw.trim() == "1")
}

/// Whether the ledger is on (`LARP_VRAM_LEDGER=1`).
pub(crate) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| requested(std::env::var("LARP_VRAM_LEDGER").ok().as_deref()))
}

/// Host copies released by the title and not yet destroyed: count, bytes.
static RELEASED_HELD: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// Host copies released by the title since the start.
static RELEASED_EVER: AtomicU64 = AtomicU64::new(0);
/// Title pipelines bound for the first time since the start.
static FIRST_BINDS: AtomicU64 = AtomicU64::new(0);
/// Textures placed in a heap made past the target since the start: count, bytes.
static PAST_TARGET: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// The order placed textures were made in (`Placed::seq`).
static PLACED_SEQ: AtomicU64 = AtomicU64::new(1);
/// Ray Reconstruction fallbacks by reason ([`RR_UNSEEN`] ...).
static RR_FALLBACKS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
/// Fallbacks for a stale G-buffer by frames since it was bound
/// ([`gap_bucket`]).
static RR_GAPS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
/// Guide resets: [all bindings dropped, camera cut].
static GUIDE_RESETS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

pub(crate) const RR_UNSEEN: usize = 0;
pub(crate) const RR_SIZE: usize = 1;
pub(crate) const RR_STALE: usize = 2;
pub(crate) const RR_OTHER: usize = 3;

/// A stale G-buffer's age in frames, by bucket: up to 8, 30, 300, more.
pub(crate) fn gap_bucket(gap: u64) -> usize {
    match gap {
        0..=8 => 0,
        9..=30 => 1,
        31..=300 => 2,
        _ => 3,
    }
}

/// A Ray Reconstruction fallback of `kind`, `gap` frames after the G-buffer
/// pass was last bound when it is stale.
pub(crate) fn rr_fallback(kind: usize, gap: Option<u64>) {
    if !enabled() {
        return;
    }
    RR_FALLBACKS[kind.min(RR_OTHER)].fetch_add(1, Relaxed);
    if let Some(gap) = gap {
        RR_GAPS[gap_bucket(gap)].fetch_add(1, Relaxed);
    }
}

/// The guides were reset: every binding dropped (`all`), or a camera cut.
pub(crate) fn guides_reset(all: bool) {
    if enabled() {
        GUIDE_RESETS[usize::from(!all)].fetch_add(1, Relaxed);
    }
}

/// The title released the object of a host copy of `bytes` that is not
/// destroyed yet; [`destroyed`] when it is.
pub(crate) fn released(bytes: u64) {
    RELEASED_HELD[0].fetch_add(1, Relaxed);
    RELEASED_HELD[1].fetch_add(bytes, Relaxed);
    RELEASED_EVER.fetch_add(1, Relaxed);
}

/// A host copy counted by [`released`] is destroyed.
pub(crate) fn destroyed(bytes: u64) {
    RELEASED_HELD[0].fetch_sub(1, Relaxed);
    RELEASED_HELD[1].fetch_sub(bytes, Relaxed);
}

/// A title pipeline was bound for the first time.
pub(crate) fn first_bind() {
    FIRST_BINDS.fetch_add(1, Relaxed);
}

/// A texture of `bytes` was placed in a heap made past the target.
pub(crate) fn past_target(bytes: u64) {
    PAST_TARGET[0].fetch_add(1, Relaxed);
    PAST_TARGET[1].fetch_add(bytes, Relaxed);
}

/// The next number in the order placed textures are made.
pub(crate) fn next_placed_seq() -> u64 {
    PLACED_SEQ.fetch_add(1, Relaxed)
}

/// One placed texture, as [`tally`] reads it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Placed {
    /// The title address it was placed at.
    pub(crate) address: u64,
    /// The order it was made in ([`next_placed_seq`]).
    pub(crate) seq: u64,
    /// Its host copy's bytes, if one is made.
    pub(crate) bytes: Option<u64>,
    /// No list has drawn it for 60 s, for 300 s.
    pub(crate) idle60: bool,
    pub(crate) idle300: bool,
    /// The host wrote it (`Hosted::host_written`).
    pub(crate) host_written: bool,
    /// Something besides its resource holds its host copy.
    pub(crate) held: bool,
}

/// What [`tally`] finds of the placed textures; bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PlacedTally {
    pub(crate) entries: u64,
    pub(crate) made: u64,
    pub(crate) bytes: u64,
    pub(crate) idle60: u64,
    pub(crate) idle300: u64,
    pub(crate) idle300_held: u64,
    pub(crate) superseded: u64,
    pub(crate) superseded_idle60: u64,
    pub(crate) host_written: u64,
}

/// Adds up placed textures. An entry is superseded when a later entry
/// (higher `seq`) was made at the same address. Entries without a host copy
/// count as entries only.
pub(crate) fn tally(placed: &[Placed]) -> PlacedTally {
    let mut latest: std::collections::HashMap<u64, u64> = std::collections::HashMap::new();
    for p in placed {
        let seq = latest.entry(p.address).or_insert(0);
        *seq = (*seq).max(p.seq);
    }
    let mut t = PlacedTally {
        entries: placed.len() as u64,
        ..PlacedTally::default()
    };
    for p in placed {
        let Some(bytes) = p.bytes else { continue };
        t.made += 1;
        t.bytes += bytes;
        let superseded = latest.get(&p.address).is_some_and(|&last| last > p.seq);
        if p.idle60 {
            t.idle60 += bytes;
        }
        if p.idle300 {
            t.idle300 += bytes;
            if p.held {
                t.idle300_held += bytes;
            }
        }
        if superseded {
            t.superseded += bytes;
            if p.idle60 {
                t.superseded_idle60 += bytes;
            }
        }
        if p.host_written {
            t.host_written += bytes;
        }
    }
    t
}

/// Writes the ledger's line (called with each card memory summary).
pub(crate) fn log() {
    if !enabled() {
        return;
    }
    let mb = |b: u64| b >> 20;
    let (placed, [title_n, title_bytes, title_idle60, title_idle300]) = crate::resource::ledger_textures();
    let fb = |i: usize| RR_FALLBACKS[i].load(Relaxed);
    let gap = |i: usize| RR_GAPS[i].load(Relaxed);
    let [host_n, host_bytes] = crate::resource::host_texture_totals();
    let heaps = crate::heaps::kind_bytes();
    let [geo, rt, card] = [heaps.geometry, heaps.fixed, heaps.card];
    tracing::info!(
        card_mb = crate::cardmem::figures().map_or(0, |f| mb(f.used)),
        host_tex_n = host_n,
        host_tex_mb = mb(host_bytes),
        title_tex_n = title_n,
        title_tex_mb = mb(title_bytes),
        title_idle60_mb = mb(title_idle60),
        title_idle300_mb = mb(title_idle300),
        rr_fb_unseen = fb(RR_UNSEEN),
        rr_fb_size = fb(RR_SIZE),
        rr_fb_stale = fb(RR_STALE),
        rr_fb_other = fb(RR_OTHER),
        rr_gap_le8 = gap(0),
        rr_gap_le30 = gap(1),
        rr_gap_le300 = gap(2),
        rr_gap_over300 = gap(3),
        guide_resets_all = GUIDE_RESETS[0].load(Relaxed),
        guide_resets_cut = GUIDE_RESETS[1].load(Relaxed),
        rr_switches = crate::rr::switches(),
        placed_n = placed.entries,
        placed_made_n = placed.made,
        placed_mb = mb(placed.bytes),
        placed_idle60_mb = mb(placed.idle60),
        placed_idle300_mb = mb(placed.idle300),
        placed_idle300_held_mb = mb(placed.idle300_held),
        placed_superseded_mb = mb(placed.superseded),
        placed_superseded_idle60_mb = mb(placed.superseded_idle60),
        placed_host_written_mb = mb(placed.host_written),
        released_held_n = RELEASED_HELD[0].load(Relaxed),
        released_held_mb = mb(RELEASED_HELD[1].load(Relaxed)),
        released_ever = RELEASED_EVER.load(Relaxed),
        geo_heaps = geo[0],
        geo_heaps_mb = mb(geo[1]),
        geo_free_mb = mb(geo[2]),
        rt_heaps = rt[0],
        rt_heaps_mb = mb(rt[1]),
        rt_free_mb = mb(rt[2]),
        card_heaps = card[0],
        card_heaps_mb = mb(card[1]),
        card_free_mb = mb(card[2]),
        first_binds = FIRST_BINDS.load(Relaxed),
        past_target_n = PAST_TARGET[0].load(Relaxed),
        past_target_mb = mb(PAST_TARGET[1].load(Relaxed)),
        "vram ledger"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_gaps_fall_in_their_buckets() {
        for (gap, bucket) in [(0, 0), (5, 0), (8, 0), (9, 1), (30, 1), (31, 2), (300, 2), (301, 3), (u64::MAX, 3)] {
            assert_eq!(gap_bucket(gap), bucket, "gap {gap}");
        }
    }

    fn p(address: u64, seq: u64, bytes: Option<u64>) -> Placed {
        Placed {
            address,
            seq,
            bytes,
            idle60: false,
            idle300: false,
            host_written: false,
            held: false,
        }
    }

    #[test]
    fn only_the_exact_value_one_turns_it_on() {
        assert!(requested(Some("1")));
        assert!(requested(Some(" 1 ")));
        for off in [None, Some("0"), Some(""), Some("yes"), Some("11")] {
            assert!(!requested(off), "{off:?} turned the ledger on");
        }
    }

    #[test]
    fn drawn_textures_are_not_idle_and_unmade_ones_hold_no_bytes() {
        let mut drawn = p(0x1000, 1, Some(4 << 20));
        drawn.held = true;
        let unmade = Placed {
            idle60: true,
            idle300: true,
            ..p(0x2000, 2, None)
        };
        let t = tally(&[drawn, unmade]);
        assert_eq!(t.entries, 2);
        assert_eq!(t.made, 1);
        assert_eq!(t.bytes, 4 << 20);
        assert_eq!(t.idle60, 0, "a drawn texture counted idle");
        assert_eq!(t.idle300, 0);
        assert_eq!(t.idle300_held, 0);
        assert_eq!(t.superseded, 0, "one entry per address is never superseded");
    }

    #[test]
    fn idle_bytes_split_by_age_and_holder() {
        let a = Placed {
            idle60: true,
            ..p(0x1000, 1, Some(1 << 20))
        };
        let b = Placed {
            idle60: true,
            idle300: true,
            ..p(0x2000, 2, Some(2 << 20))
        };
        let c = Placed {
            idle60: true,
            idle300: true,
            held: true,
            ..p(0x3000, 3, Some(8 << 20))
        };
        let t = tally(&[a, b, c]);
        assert_eq!(t.idle60, 11 << 20);
        assert_eq!(t.idle300, 10 << 20);
        assert_eq!(t.idle300_held, 8 << 20);
    }

    #[test]
    fn an_older_entry_at_a_reused_address_is_superseded_and_the_newest_is_not() {
        let old = Placed {
            idle60: true,
            ..p(0x5000, 3, Some(16 << 20))
        };
        let older = p(0x5000, 1, Some(1 << 20));
        let newest = Placed {
            idle60: true,
            ..p(0x5000, 7, Some(2 << 20))
        };
        let elsewhere = Placed {
            idle60: true,
            ..p(0x6000, 9, Some(4 << 20))
        };
        let t = tally(&[old, newest, older, elsewhere]);
        assert_eq!(
            t.superseded,
            17 << 20,
            "the newest or another address counted superseded"
        );
        assert_eq!(t.superseded_idle60, 16 << 20);
    }

    #[test]
    fn host_written_bytes_are_counted_apart() {
        let w = Placed {
            host_written: true,
            ..p(0x1000, 1, Some(3 << 20))
        };
        let t = tally(&[w, p(0x2000, 2, Some(5 << 20))]);
        assert_eq!(t.host_written, 3 << 20);
        assert_eq!(t.bytes, 8 << 20);
    }

    #[test]
    fn released_copies_leave_the_count_when_destroyed() {
        // The counters are process-wide: compare against the values before.
        let [n0, b0] = [
            RELEASED_HELD[0].load(Relaxed),
            RELEASED_HELD[1].load(Relaxed),
        ];
        let ever0 = RELEASED_EVER.load(Relaxed);
        released(4096);
        released(8192);
        destroyed(4096);
        assert_eq!(RELEASED_HELD[0].load(Relaxed), n0 + 1);
        assert_eq!(RELEASED_HELD[1].load(Relaxed), b0 + 8192);
        assert_eq!(RELEASED_EVER.load(Relaxed), ever0 + 2);
        destroyed(8192);
        assert_eq!(RELEASED_HELD[1].load(Relaxed), b0);
    }
}
