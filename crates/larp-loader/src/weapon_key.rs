//! The weapon in the player's hands, as the title's weapon trigger producer
//! sees it: its hash and its group.
//!
//! Beside the vehicle producer, the title's per-frame trigger producer caller
//! (Xbox `0x140d1ab40`) runs a weapon producer (`0x140d1ac80`). It finds the
//! weapon the player holds and asks `0x140d1b090` for the key its trigger
//! effects go by (0 when the hands are empty). This wraps that one call: from
//! the weapon it is given, it reads the weapon's hash (`+0x28`, then `+0x20`;
//! the hash Kerosene's weapon list and the `WEAPON` natives use) and, when
//! that changes, the weapon's group, with the function the title's own
//! `GET_WEAPONTYPE_GROUP` handler (`0x144a87c60`) calls (`0x14213c320`, a
//! lookup in the weapon definitions). Groups are `joaat("GROUP_<NAME>")`.
//! Nothing else changes.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

/// The key's call in the weapon producer, the function it calls, and the
/// title's weapon group lookup.
const CALL_SITE: usize = 0xd1_ace2;
const KEY_OF: usize = 0xd1_b090;
const GROUP_OF: usize = 0x213_c320;

#[cfg_attr(not(windows), allow(dead_code))]
const EXPECTED_CALL: [u8; 5] = {
    let rel = (KEY_OF as isize - (CALL_SITE + 5) as isize) as i32;
    let b = rel.to_le_bytes();
    [0xE8, b[0], b[1], b[2], b[3]]
};

#[cfg_attr(not(windows), allow(dead_code))]
type KeyOf = extern "system" fn(*mut u32, usize) -> u32;
#[cfg_attr(not(windows), allow(dead_code))]
type GroupOf = extern "system" fn(u32) -> u32;

static BASE: AtomicUsize = AtomicUsize::new(0);
static LOG: AtomicBool = AtomicBool::new(false);
/// The hash of the weapon in the player's hands (0: none).
static HASH: AtomicU32 = AtomicU32::new(0);
/// Its group (0: none, or not known).
static GROUP: AtomicU32 = AtomicU32::new(0);

/// The hash of the weapon in the player's hands, 0 when none (or before the
/// title's weapon producer has run).
pub fn hash() -> u32 {
    HASH.load(Ordering::Relaxed)
}

/// The group of the weapon in the player's hands (`joaat("GROUP_PISTOL")`
/// and so on), 0 when none or not known.
pub fn group() -> u32 {
    GROUP.load(Ordering::Relaxed)
}

#[cfg_attr(not(windows), allow(dead_code))]
extern "system" fn key_of(out: *mut u32, held: usize) -> u32 {
    let base = BASE.load(Ordering::Relaxed);
    let addr = base + KEY_OF;
    // SAFETY: the title's function at `KEY_OF`, with the arguments the title
    // passes it at this call.
    let original: KeyOf = unsafe { std::mem::transmute_copy(&addr) };
    let result = original(out, held);
    // SAFETY: the chain the title's key function follows from `held`, one
    // step short of it, each pointer checked.
    let hash = unsafe {
        let definition = if held == 0 {
            0
        } else {
            ((held + 0x28) as *const usize).read()
        };
        if definition == 0 {
            0
        } else {
            ((definition + 0x20) as *const u32).read()
        }
    };
    if HASH.swap(hash, Ordering::Relaxed) != hash {
        let group = if hash == 0 {
            0
        } else {
            let addr = base + GROUP_OF;
            // SAFETY: the title's weapon group lookup, which its own native
            // handler calls with a weapon hash on the script thread; this is
            // the title's frame update, and the lookup only reads.
            let lookup: GroupOf = unsafe { std::mem::transmute_copy(&addr) };
            lookup(hash)
        };
        GROUP.store(group, Ordering::Relaxed);
        if LOG.load(Ordering::Relaxed) {
            tracing::info!("weapon: {hash:#010x} group {group:#010x}");
        }
    }
    result
}

/// Wraps the weapon producer's key call. `log` logs each new weapon.
///
/// # Safety
/// `base` is the mapped title image (`size` bytes) and title code is not
/// running yet.
#[cfg(windows)]
pub unsafe fn install(base: usize, size: usize, log: bool) {
    if CALL_SITE + 5 > size || GROUP_OF >= size {
        return;
    }
    BASE.store(base, Ordering::Relaxed);
    LOG.store(log, Ordering::Relaxed);
    // SAFETY: inside the mapped image, `key_of` has the key function's
    // signature and lives for the process, and nothing of the image runs yet.
    if let Err(error) = unsafe {
        crate::detour::call_site(
            base + CALL_SITE,
            &EXPECTED_CALL,
            key_of as *const () as usize,
        )
    } {
        tracing::warn!(%error, "weapon: not installed (another build?)");
        return;
    }
    tracing::info!("weapon: the triggers know the weapon in the player's hands and its group");
}
