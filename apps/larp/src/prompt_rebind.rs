//! Prompts of actions rebound by name (`INPUT_DIVE = none, Ctrl`): they show
//! the action's own key.
//!
//! The title keeps actions in its prompts, not buttons. To draw one it walks
//! the sources of the action's first mapping (`0x1b4e4a0`, build 1.0.2.1) and
//! gets an icon for each pad source; keys have none. So an action moved off
//! its button still shows the button's icon, which the key caps draw as the
//! button's key. After that walk, for a mapping native input gave an action's
//! own key, the icon is swapped for one whose cap shows that key (every key
//! has an icon added to the movie, `larp_game::prompts::icon_for_key`). Other actions of the same button keep theirs.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex, PoisonError};

/// The walk of a mapping's sources: `rcx` = source set `{cap, count, ptr}` of
/// 12-byte entries, `rdx` = icon list, `r8b` = flag; returns the list's count.
const WALK: usize = 0x01b4_e4a0;
/// `push r15; push r14; push r13`.
const WALK_ENTRY: [u8; 6] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55];
/// The icon list: up to 6 `i32` icon numbers, their count at `+0x18`.
const LIST_ROOM: i32 = 6;
const LIST_COUNT: usize = 0x18;
const MOST_ENTRIES: usize = 32;
/// The most source sets remembered; the game makes new ones as contexts load.
const MOST_SETS: usize = 4096;

type Walk = unsafe extern "win64" fn(usize, usize, usize) -> usize;
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

/// A rebound action's mapping.
#[derive(Clone)]
struct Rebound {
    /// The source its own keys are fed as.
    own: u32,
    /// The action's name hash.
    hash: u32,
    action: String,
}

/// By the address of the mapping's source set.
static SETS: LazyLock<Mutex<HashMap<u64, Rebound>>> = LazyLock::new(Mutex::default);

/// Native input gave the mapping whose source set is at `set` the keys of the
/// action `hash`, fed as source `own`.
pub fn note(set: u64, own: u32, hash: u32, action: &str) {
    let mut sets = SETS.lock().unwrap_or_else(PoisonError::into_inner);
    if sets.len() >= MOST_SETS {
        sets.clear();
    }
    sets.insert(
        set,
        Rebound {
            own,
            hash,
            action: action.to_owned(),
        },
    );
}

/// The key the action's prompts show now, if its own.
fn own_key(rebound: &Rebound) -> Option<u8> {
    crate::native_live::read(|live| {
        if let Some(key) = crate::native_input::table_camera_key(live, rebound.hash) {
            return u8::try_from(key).ok();
        }
        // In a shop's mirror the right mouse zooms: back shows its button's key.
        if crate::native_input::is_menu_back(rebound.hash) && crate::native_input::shop_mirror() {
            return None;
        }
        let action = live.actions.get(&rebound.hash)?;
        let key = *action.keys.first()?;
        shows_own_key(&rebound.action, action.blocked).then_some(key as u8)
    })
}

/// Whether the prompts of the action named `action` show its own key:
/// when its line took the button's keys away (`blocked`), and, for the
/// others, outside the menus, whose prompts keep the button's key.
fn shows_own_key(action: &str, blocked: bool) -> bool {
    blocked || !(action.starts_with("INPUT_FRONTEND_") || action.starts_with("INPUT_CURSOR_"))
}

/// Places the walk's detour. Before the title runs.
pub fn install(base: usize) {
    let hook: Walk = walk;
    // SAFETY: this build (native input checks its hash), no title thread runs
    // yet, three whole pushes, and `walk` has the function's signature.
    match unsafe { larp_loader::detour(base + WALK, &WALK_ENTRY, &[], hook as usize, &ORIGINAL) } {
        Ok(()) => tracing::info!("native input: prompts of rebound actions show their own key"),
        Err(e) => {
            tracing::warn!(error = %e, "native input: prompts of rebound actions keep the button's key")
        }
    }
}

unsafe extern "win64" fn walk(sources: usize, list: usize, flag: usize) -> usize {
    // SAFETY: the detour stored the original before it could be reached.
    let original: Walk = unsafe { std::mem::transmute(ORIGINAL.load(Ordering::Acquire)) };
    // SAFETY: the title's icon list, which the original reads the same way.
    let count = || unsafe { ((list + LIST_COUNT) as *const i32).read() };
    let before = count();
    // SAFETY: the title's own arguments.
    let result = unsafe { original(sources, list, flag) };
    let rebound = SETS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&(sources as u64))
        .cloned();
    // SAFETY: the list the original has just filled; 6 numbers precede the count.
    let icons = unsafe { &mut *(list as *mut [i32; LIST_ROOM as usize]) };
    let after = count();
    let caps = larp_game::prompts::hook::showing_key_caps();
    // Pool's stick actions (placing the ball, pulling the cue back): a picture of the keys.
    if caps && let Some(icon) = pool_stick_icon(sources) && (0..LIST_ROOM).contains(&after) && !added(icons, before, after).is_some_and(|a| a.contains(&icon)) {
        icons[after as usize] = icon;
        // SAFETY: as above.
        unsafe { ((list + LIST_COUNT) as *mut i32).write(after + 1) };
        return (after + 1) as usize;
    }
    // The address may since hold another set.
    let own = rebound
        .filter(|r| holds(sources, r.own))
        .and_then(|r| own_key(&r));
    let Some(key) = own else {
        if caps {
            moved_buttons(icons, before, after);
            // The gym's set: its line shows LT's and RT's caps for one thing (LIFT / LOWER, either): the right mouse is the
            // set, the left one does nothing. The line is drawn when the equipment opens, before the set's actions are seen on.
            if holds(sources, 0x300c) && !crate::native_input::script_menu() {
                // SAFETY: as above.
                return gym_prompt(icons, before, after, unsafe { &mut *((list + LIST_COUNT) as *mut i32) }).unwrap_or(result);
            }
        }
        return result;
    };
    let icon = larp_game::prompts::icon_for_key(key);
    let (true, Some(icon)) = (caps, icon) else {
        return result;
    };
    match swap(icons, before, after, icon as i32) {
        Some(new_count) => {
            // SAFETY: as above.
            unsafe { ((list + LIST_COUNT) as *mut i32).write(new_count) };
            new_count as usize
        }
        None => result,
    }
}

/// The picture for a set that holds one of pool's stick axes ([`crate::native_input::pool_prompt_icon`]).
fn pool_stick_icon(set: usize) -> Option<i32> {
    // SAFETY: the set the title's walk has just read (as in [`holds`]).
    let sources: Vec<u32> = unsafe {
        let count = ((set + 4) as *const u32).read_unaligned() as usize;
        let entries = ((set + 8) as *const usize).read_unaligned();
        if count > MOST_ENTRIES || entries == 0 {
            return None;
        }
        (0..count).flat_map(|n| [(entries + n * 12) as *const u32, (entries + n * 12 + 4) as *const u32]).map(|at| at.read_unaligned()).collect()
    };
    sources.into_iter().find_map(crate::native_input::pool_prompt_icon)
}

/// A gym set's trigger prompt: the right mouse (LT's key, the set) once; the attack icon (RT, the left mouse) is dropped.
fn gym_prompt(icons: &mut [i32], before: i32, after: i32, count: &mut i32) -> Option<usize> {
    const LT_ICON: i32 = 35;
    const RT_ICON: i32 = 37;
    let (from, to) = (usize::try_from(before).ok()?, usize::try_from(after).ok()?);
    let left_mouse = larp_game::prompts::icon_for_key(0x01).and_then(|i| i32::try_from(i).ok());
    // Drawn already in this list (a line of two actions, LT's first): RT's cap is dropped. Else, in a set, it becomes LT's.
    let shown = icons.get(..from)?.contains(&LT_ICON);
    let added = icons.get_mut(from..to)?;
    let at = added.iter().position(|i| *i == RT_ICON || Some(*i) == left_mouse)?;
    if shown || added.contains(&LT_ICON) {
        added.copy_within(at + 1.., at);
        *count = after - 1;
        return usize::try_from(after - 1).ok();
    }
    if crate::native_input::gym_active() {
        added[at] = LT_ICON;
    }
    None
}

/// A button rebound since the start: its picture shows the old key, so the
/// icons just added are swapped for the new key's.
fn moved_buttons(icons: &mut [i32], before: i32, after: i32) {
    let (Ok(from), Ok(to)) = (usize::try_from(before), usize::try_from(after)) else {
        return;
    };
    let Some(added) = icons.get_mut(from..to) else {
        return;
    };
    let keys = crate::native_input::PROMPT_KEYS
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    for icon in added {
        if let Some(now) = u32::try_from(*icon)
            .ok()
            .and_then(|n| larp_game::prompts::moved_icon(n, &keys))
        {
            *icon = now as i32;
        }
    }
}

/// Whether the source set at `set` has `source` as a first or second source.
fn holds(set: usize, source: u32) -> bool {
    // SAFETY: the set the title's walk has just read.
    unsafe {
        let count = ((set + 4) as *const u32).read_unaligned() as usize;
        let entries = ((set + 8) as *const usize).read_unaligned();
        count <= MOST_ENTRIES
            && entries != 0
            && (0..count).any(|n| {
                let at = (entries + n * 12) as *const u32;
                at.read_unaligned() == source || at.add(1).read_unaligned() == source
            })
    }
}

/// The icons a walk added, when the counts are ones the list can hold.
fn added(icons: &[i32], before: i32, after: i32) -> Option<&[i32]> {
    icons.get(usize::try_from(before).ok()?..usize::try_from(after).ok()?)
}

/// Makes what a walk added the one `icon`, and returns the new count; `None`
/// when it added nothing.
fn swap(icons: &mut [i32], before: i32, after: i32, icon: i32) -> Option<i32> {
    if added(icons, before, after)?.is_empty() {
        return None;
    }
    *icons.get_mut(usize::try_from(before).ok()?)? = icon;
    Some(before + 1)
}

#[cfg(test)]
mod tests {
    use super::{holds, shows_own_key, swap};

    #[test]
    fn menu_prompts_keep_the_buttons_key_unless_it_was_taken_away() {
        assert!(shows_own_key("INPUT_DIVE", false));
        assert!(shows_own_key("INPUT_DIVE", true));
        // "INPUT_FRONTEND_ACCEPT = Mouse1, Enter": the button's keys stay, so its cap does.
        assert!(!shows_own_key("INPUT_FRONTEND_ACCEPT", false));
        assert!(!shows_own_key("INPUT_CURSOR_CANCEL", false));
        // "INPUT_FRONTEND_LB = none, Q": the tab key is the action's own.
        assert!(shows_own_key("INPUT_FRONTEND_LB", true));
    }

    #[test]
    fn only_what_the_walk_added_becomes_the_keys_icon() {
        let mut icons = [30, 36, 37, 0, 0, 0];
        assert_eq!(swap(&mut icons, 1, 3, 31), Some(2));
        assert_eq!(&icons[..2], &[30, 31]);
    }

    #[test]
    fn a_walk_that_added_nothing_or_overran_is_left_alone() {
        let mut icons = [36, 0, 0, 0, 0, 0];
        assert_eq!(swap(&mut icons, 1, 1, 31), None);
        assert_eq!(swap(&mut icons, 0, 7, 31), None);
        assert_eq!(swap(&mut icons, -1, 1, 31), None);
        assert_eq!(icons, [36, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn a_set_is_known_by_the_source_it_holds() {
        let entries: [u32; 6] = [0x300b, 0xf000, 0, 0x3006, 0x2200, 0];
        let set: [usize; 2] = [2 << 32 | 2, entries.as_ptr() as usize];
        let at = set.as_ptr() as usize;
        assert!(holds(at, 0x300b));
        assert!(holds(at, 0x2200));
        assert!(!holds(at, 0x1020));
    }
}
