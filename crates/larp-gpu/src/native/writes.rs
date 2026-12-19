//! Views to write, told to a list once (`LARP_NATIVE_WRITES=1`, with
//! `LARP_NATIVE_ARGS=1`): a bind says of each view its command may write what the
//! list has to know of it, and said it again at every bind.
//!
//! What a list keeps of a write, and why once is enough:
//!
//! | Of | What is kept | Until |
//! |---|---|---|
//! | A buffer in memory of ours | The list holds the copy; its piece is the card's from now on; a readback object's range goes back behind the list | The list's end |
//! | A texture | The list names it as written, for the order between the queues and the copy back; its last use is the write | Another use of a texture in the list (`HostList::uses_key`) |
//!
//! The command's own note of the texture (a read of it in another format by the
//! same command is the write) is made each time, from the texture kept here.
//!
//! Not: the copy of a buffer object sent at its unlock or mirrored from title
//! memory; a depth texture's twin; a texture of the layer's own, with legacy
//! states; a view whose shader cannot store.
//!
//! `LARP_NATIVE_WRITES=check` says it all the same and counts where the list had
//! not known it.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    Off,
    On,
    Check,
}

#[inline]
pub(crate) fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let mode = match std::env::var("LARP_NATIVE_WRITES").as_deref().map(str::trim) {
            _ if super::args::mode() != super::args::Mode::On || cfg!(feature = "diagnostics") => Mode::Off,
            Ok("1") => Mode::On,
            Ok("check") => Mode::Check,
            _ => Mode::Off,
        };
        if mode != Mode::Off {
            tracing::info!(?mode, "native writes: told to a list once");
        }
        mode
    })
}

// Told; known already, of buffers and of textures.
super::tally::tally!(COUNTS, add, 3);
/// With the check: those known already, and those of them that were new to the list.
static CHECKED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

#[inline]
pub(crate) fn told() {
    add(0, 1);
}

#[inline]
pub(crate) fn known(texture: bool) {
    add(1 + usize::from(texture), 1);
}

/// With the check: a write taken for known was told, and `changed` the list.
pub(crate) fn checked(changed: bool, what: impl FnOnce() -> String) {
    CHECKED[0].fetch_add(1, Relaxed);
    if changed && CHECKED[1].fetch_add(1, Relaxed) < 32 {
        tracing::warn!("native writes: one taken for known was new to its list: {}", what());
    }
}

/// Called with the frame line, says it every thirty seconds.
pub(crate) fn report() {
    static LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    if mode() == Mode::Off {
        return;
    }
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.is_some_and(|l| l.elapsed().as_secs() < 30) {
        return;
    }
    *last = Some(std::time::Instant::now());
    let [told, buffers, textures] = COUNTS.each_ref().map(super::tally::take);
    let [checked, new] = CHECKED.each_ref().map(|n| n.swap(0, Relaxed));
    let compared = if mode() == Mode::Check { format!("; compared {checked}, differ {new}") } else { String::new() };
    tracing::info!("native writes ({:?}): {told} told to their list; known already: {buffers} of buffers, {textures} of textures{compared}", mode());
}
