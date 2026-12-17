//! Isolate the game's input-method context. Never close the user's shared
//! input method or change its conversion mode, language, or shortcuts.
use super::{WM_APP_GAME_IME, WM_IME_STARTCOMPOSITION};
use std::ptr::null_mut;
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Input::Ime::{ImmAssociateContext, ImmGetContext, ImmReleaseContext};

pub(super) fn enabled() -> bool {
    static DISABLE: OnceLock<bool> = OnceLock::new();
    *DISABLE.get_or_init(|| std::env::var("LARP_DISABLE_GAME_IME").as_deref() == Ok("1"))
}

fn has_context(hwnd: HWND) -> bool {
    // SAFETY: caller runs on this window's message thread. Only release
    // the temporary reference acquired here, never destroy the shared HIMC.
    unsafe {
        let ctx = ImmGetContext(hwnd);
        if ctx.is_null() {
            return false;
        }
        ImmReleaseContext(hwnd, ctx);
        true
    }
}

/// The title and the fallback window both route messages here. Only the
/// presentation window should lose its association, on its own thread.
pub(super) fn on_message(hwnd: HWND, message: u32, shown: usize) -> Option<isize> {
    if hwnd.is_null() || hwnd as usize != shown {
        return None;
    }
    // SAFETY: a live presentation HWND handled by its own window procedure.
    // Passing NULL disassociates that window; the old HIMC belongs to Windows.
    unsafe {
        ImmAssociateContext(hwnd, null_mut());
    }
    match message {
        WM_APP_GAME_IME => {
            tracing::info!(
                detached = !has_context(hwnd),
                "game IME: presentation window only"
            );
            Some(0)
        }
        WM_IME_STARTCOMPOSITION if !has_context(hwnd) => Some(0),
        // Forward focus and language changes to the normal input handler.
        _ => None,
    }
}

#[test]
fn detach_leaves_the_other_window_on_the_shared_context() {
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WM_INPUTLANGCHANGE, WM_SETFOCUS, WS_POPUP,
    };
    use windows::core::w;
    use windows_sys::Win32::UI::Input::Ime::{ImmCreateContext, ImmDestroyContext};

    // SAFETY: both hidden windows and the test context belong to this
    // thread. Restore the previous associations before freeing the context.
    unsafe {
        let window = || {
            CreateWindowExW(
                Default::default(),
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                None,
                None,
            )
            .unwrap()
        };
        let game = window();
        let other = window();
        let shared = ImmCreateContext();
        assert!(!shared.is_null());
        let old_game = ImmAssociateContext(game.0, shared);
        let old_other = ImmAssociateContext(other.0, shared);
        let shown = game.0 as usize;
        assert!(has_context(game.0) && has_context(other.0));
        for (message, result) in [
            (WM_APP_GAME_IME, Some(0)),
            (WM_SETFOCUS, None),
            (WM_INPUTLANGCHANGE, None),
            (WM_IME_STARTCOMPOSITION, Some(0)),
        ] {
            ImmAssociateContext(game.0, shared);
            assert_eq!(on_message(other.0, message, shown), None);
            assert!(has_context(game.0) && has_context(other.0));
            assert_eq!(on_message(game.0, message, shown), result);
            assert!(!has_context(game.0) && has_context(other.0));
        }
        ImmAssociateContext(game.0, old_game);
        ImmAssociateContext(other.0, old_other);
        assert_ne!(ImmDestroyContext(shared), 0);
        DestroyWindow(other).unwrap();
        DestroyWindow(game).unwrap();
    }
}
