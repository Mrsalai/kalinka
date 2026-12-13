//! Host bridge for external gyro aiming mods (Gyro4All).
//!
//! `vodka.exe` maps the Xbox Series title into virtual memory rather than via
//! the Windows PE loader, and handles controller input through `gameinput.dll`
//! HLE (`SDL3.dll` / native PlayStation HID / XInput) and `mouselook.rs`'s
//! `look_pull` hook. This module exposes a stable C ABI from `vodka.exe` so
//! `Gyro4All` can:
//! - discover the mapped title base and live gameplay/pause/FOV/vehicle state,
//! - inject integrated yaw/pitch deltas directly into `LookInputBlock` via
//!   `mouselook.rs` without conflicting over `look_pull`,
//! - neutralize title input while Gyro4All's panel is open and suppress the
//!   native right stick during Flick Stick / StickCamera.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

pub const API_VERSION: u32 = 1;

pub const FLAG_TITLE_READY: u32 = 1 << 0;
pub const FLAG_IN_GAME: u32 = 1 << 1;
pub const FLAG_PAUSED: u32 = 1 << 2;
pub const FLAG_CURSOR_SHOWN: u32 = 1 << 3;
pub const FLAG_CAMERA_LOCKED: u32 = 1 << 4;
pub const FLAG_FIRST_PERSON: u32 = 1 << 5;
pub const FLAG_IN_VEHICLE: u32 = 1 << 6;
pub const FLAG_NATIVE_PAD_ACTIVE: u32 = 1 << 7;
pub const FLAG_LOOK_HOOK_INSTALLED: u32 = 1 << 8;

/// Snapshot of title and input state read by Gyro4All once per frame.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VodkaGyroState {
    pub size: u32,
    pub flags: u32,
    pub title_base: usize,
    pub look_count: u64,
    pub fov_degrees: f32,
    pub _reserved: f32,
}

/// Packed `(d_heading_rad, d_pitch_rad)` accumulator so both axes are added and
/// drained atomically without diagonal tearing.
struct AtomicTurn(AtomicU64);

impl AtomicTurn {
    const fn new() -> Self {
        Self(AtomicU64::new(0))
    }

    #[inline]
    fn pack(heading: f32, pitch: f32) -> u64 {
        u64::from(heading.to_bits()) | (u64::from(pitch.to_bits()) << 32)
    }

    #[inline]
    fn unpack(bits: u64) -> (f32, f32) {
        (f32::from_bits(bits as u32), f32::from_bits((bits >> 32) as u32))
    }

    fn add(&self, dh: f32, dp: f32) {
        if !dh.is_finite() || !dp.is_finite() || (dh == 0.0 && dp == 0.0) {
            return;
        }
        let mut cur = self.0.load(Ordering::Relaxed);
        loop {
            let (ch, cp) = Self::unpack(cur);
            let nh = ch + dh;
            let np = cp + dp;
            if !nh.is_finite() || !np.is_finite() {
                return;
            }
            let next = Self::pack(nh, np);
            match self
                .0
                .compare_exchange_weak(cur, next, Ordering::Release, Ordering::Relaxed)
            {
                Ok(_) => return,
                Err(actual) => cur = actual,
            }
        }
    }

    fn take(&self) -> (f32, f32) {
        Self::unpack(self.0.swap(0, Ordering::AcqRel))
    }

    fn clear(&self) {
        self.0.store(0, Ordering::Relaxed);
    }
}

#[derive(Clone, Copy)]
struct ViewportsSpec {
    base: usize,
    table: usize,
    record: usize,
    index_rva: usize,
    perspective: usize,
}

static ACTIVE: AtomicBool = AtomicBool::new(false);
static TITLE_READY: AtomicBool = AtomicBool::new(false);
static TITLE_BASE: AtomicUsize = AtomicUsize::new(0);
static LOOK_HOOK_INSTALLED: AtomicBool = AtomicBool::new(false);
static PANEL_OPEN: AtomicBool = AtomicBool::new(false);
static SUPPRESS_RIGHT_STICK: AtomicBool = AtomicBool::new(false);
static SDL_ACTIVE: AtomicBool = AtomicBool::new(false);
static PS_PAD_ACTIVE: AtomicBool = AtomicBool::new(false);
static FOV_BITS: AtomicU32 = AtomicU32::new(0);
static LOOK_COUNT: AtomicU64 = AtomicU64::new(0);
static FRAME_SEQ: AtomicU64 = AtomicU64::new(0);
static PENDING_TURN: AtomicTurn = AtomicTurn::new();
static VIEWPORTS: Mutex<Option<ViewportsSpec>> = Mutex::new(None);

pub fn is_active() -> bool {
    ACTIVE.load(Ordering::Acquire)
}

pub fn panel_open() -> bool {
    PANEL_OPEN.load(Ordering::Acquire)
}

pub fn suppress_right_stick() -> bool {
    SUPPRESS_RIGHT_STICK.load(Ordering::Acquire) && !crate::mouselook::radial_wheel_active()
}

pub fn set_title_ready(_blake3_hex: &str, base: usize) {
    TITLE_BASE.store(base, Ordering::Release);
    TITLE_READY.store(true, Ordering::Release);
    wake_frame();
}

pub fn set_viewports(base: usize, table: usize, record: usize, index_rva: usize, perspective: usize) {
    *VIEWPORTS.lock().unwrap_or_else(|e| e.into_inner()) = Some(ViewportsSpec {
        base,
        table,
        record,
        index_rva,
        perspective,
    });
}

pub fn set_fov(fov_degrees: f32) {
    if fov_degrees.is_finite() && (5.0..=170.0).contains(&fov_degrees) {
        FOV_BITS.store(fov_degrees.to_bits(), Ordering::Relaxed);
    }
}

pub fn set_sdl_active(active: bool) {
    SDL_ACTIVE.store(active, Ordering::Release);
}

pub fn set_ps_pad_active(active: bool) {
    PS_PAD_ACTIVE.store(active, Ordering::Release);
}

pub(crate) fn set_look_hook_installed(installed: bool) {
    LOOK_HOOK_INSTALLED.store(installed, Ordering::Release);
}

pub(crate) fn notify_look_tick() {
    LOOK_COUNT.fetch_add(1, Ordering::Release);
    wake_frame();
}

pub(crate) fn take_turn() -> (f32, f32) {
    PENDING_TURN.take()
}

pub(crate) fn clear_turn() {
    PENDING_TURN.clear();
}

fn wake_frame() {
    FRAME_SEQ.fetch_add(1, Ordering::Release);
    #[cfg(windows)]
    {
        use std::sync::OnceLock;
        use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
        use windows_sys::core::w;
        type WakeFn = unsafe extern "system" fn(*const std::ffi::c_void);
        static WAKE: OnceLock<Option<WakeFn>> = OnceLock::new();
        let wake = *WAKE.get_or_init(|| unsafe {
            let name = w!("api-ms-win-core-synch-l1-2-0.dll");
            let mut module = GetModuleHandleW(name);
            if module.is_null() {
                module = LoadLibraryW(name);
            }
            if module.is_null() {
                return None;
            }
            GetProcAddress(module, c"WakeByAddressSingle".as_ptr().cast())
                .map(|p| std::mem::transmute::<unsafe extern "system" fn() -> isize, WakeFn>(p))
        });
        if let Some(wake) = wake {
            // SAFETY: `FRAME_SEQ` is a live static 8-byte aligned atomic.
            unsafe { wake(std::ptr::from_ref(&FRAME_SEQ).cast()) };
        }
    }
}

fn read_viewport_fov() -> f32 {
    let cached = f32::from_bits(FOV_BITS.load(Ordering::Relaxed));
    let spec = *VIEWPORTS.lock().unwrap_or_else(|e| e.into_inner());
    let Some(v) = spec else {
        return cached;
    };
    if !TITLE_READY.load(Ordering::Acquire) || v.base == 0 {
        return cached;
    }
    // SAFETY: `v.base` is the mapped title image (`TITLE_READY` is true), and
    // `index_rva` / `table` are verified static offsets inside it. Bounds-check
    // `index` before reading the viewport record.
    unsafe {
        let index = ((v.base + v.index_rva) as *const i32).read_volatile();
        if (0..16).contains(&index) {
            let record = v.base + v.table + (index as usize) * v.record;
            let [_, _, fov, _] = ((record + v.perspective) as *const [f32; 4]).read_volatile();
            if fov.is_finite() && (5.0..=170.0).contains(&fov) {
                FOV_BITS.store(fov.to_bits(), Ordering::Relaxed);
                return fov;
            }
        }
    }
    cached
}

fn collect_state() -> VodkaGyroState {
    let ready = TITLE_READY.load(Ordering::Acquire);
    let base = TITLE_BASE.load(Ordering::Acquire);
    let mut flags = 0u32;
    if ready {
        flags |= FLAG_TITLE_READY;
    }
    if LOOK_HOOK_INSTALLED.load(Ordering::Acquire) {
        flags |= FLAG_LOOK_HOOK_INSTALLED;
    }
    if SDL_ACTIVE.load(Ordering::Acquire) || PS_PAD_ACTIVE.load(Ordering::Acquire) {
        flags |= FLAG_NATIVE_PAD_ACTIVE;
    }
    if ready && base != 0 {
        let f10 = crate::modules::gameinput::f10_open();
        let radial_wheel = crate::mouselook::radial_wheel_active();
        let menu_reason = crate::mouselook::menu_or_paused();
        let paused = f10 || menu_reason.is_some();
        let cursor =
            f10 || radial_wheel || matches!(menu_reason, Some("map" | "frontend" | "pause_menu" | "shop_menu" | "modal"));
        let cam_locked = crate::mouselook::gyro_camera_locked();
        if !paused && menu_reason != Some("no_local_player") {
            flags |= FLAG_IN_GAME;
        }
        if paused {
            flags |= FLAG_PAUSED;
        }
        if cursor {
            flags |= FLAG_CURSOR_SHOWN;
        }
        if cam_locked {
            flags |= FLAG_CAMERA_LOCKED;
        }
        if crate::firstperson::on() {
            flags |= FLAG_FIRST_PERSON;
        }
        if crate::vehicle::in_vehicle_for_gyro() {
            flags |= FLAG_IN_VEHICLE;
        }
    }
    VodkaGyroState {
        size: size_of::<VodkaGyroState>() as u32,
        flags,
        title_base: base,
        look_count: LOOK_COUNT.load(Ordering::Acquire),
        fov_degrees: read_viewport_fov(),
        _reserved: 0.0,
    }
}

/// C-ABI version of the vodka gyro bridge.
#[unsafe(no_mangle)]
pub extern "C" fn vodka_gyro_api_version() -> u32 {
    API_VERSION
}

/// Marks an external gyro mod as active so `look_pull` is hooked even when
/// Mouse & Keyboard (`bindings.ini`) is disabled.
#[unsafe(no_mangle)]
pub extern "C" fn vodka_gyro_set_active(active: bool) {
    ACTIVE.store(active, Ordering::Release);
}

/// Populates `out` with the current title, camera, pause, and input state.
///
/// # Safety
/// `out` must be null or point to writable memory for `VodkaGyroState`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn vodka_gyro_get_state(out: *mut VodkaGyroState) -> bool {
    if out.is_null() {
        return false;
    }
    // SAFETY: non-null caller-provided struct pointer.
    unsafe { out.write(collect_state()) };
    true
}

/// Adds a gyro camera turn in radians (RAGE axes: positive heading turns left,
/// positive pitch looks up). Accumulated atomically and drained on `look_pull`.
#[unsafe(no_mangle)]
pub extern "C" fn vodka_gyro_add_turn(d_heading_rad: f32, d_pitch_rad: f32) {
    PENDING_TURN.add(d_heading_rad, d_pitch_rad);
}

/// Updates mod-owned input flags:
/// - `panel_open`: neutralizes controller & keyboard input to the title while
///   Gyro4All's settings panel is open.
/// - `suppress_right_stick`: zeroes the right stick sent to the title during
///   Flick Stick or `StickCamera=1`.
#[unsafe(no_mangle)]
pub extern "C" fn vodka_gyro_set_flags(panel_open: bool, suppress_right_stick: bool, _reserved: u32) {
    PANEL_OPEN.store(panel_open, Ordering::Release);
    if panel_open {
        PENDING_TURN.clear();
    }
    SUPPRESS_RIGHT_STICK.store(suppress_right_stick, Ordering::Release);
}

/// Waits until `FRAME_SEQ` differs from `last_seq` or `timeout_ms` elapses,
/// then returns the new sequence number.
#[unsafe(no_mangle)]
pub extern "C" fn vodka_gyro_wait_frame(last_seq: u64, timeout_ms: u32) -> u64 {
    let cur = FRAME_SEQ.load(Ordering::Acquire);
    if cur != last_seq {
        return cur;
    }
    let expected = last_seq;
    // SAFETY: `FRAME_SEQ` and `expected` are valid 8-byte values.
    unsafe {
        let _ = crate::wait_on_address(
            std::ptr::from_ref(&FRAME_SEQ).cast(),
            std::ptr::from_ref(&expected).cast(),
            size_of::<u64>(),
            timeout_ms,
        );
    }
    FRAME_SEQ.load(Ordering::Acquire)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_turn_accumulates_drains_and_ignores_non_finite() {
        let turn = AtomicTurn::new();
        assert_eq!(turn.take(), (0.0, 0.0));
        turn.add(0.25, -0.5);
        turn.add(0.125, 0.75);
        turn.add(f32::NAN, 1.0);
        turn.add(1.0, f32::INFINITY);
        let (h, p) = turn.take();
        assert!((h - 0.375).abs() < 1e-6);
        assert!((p - 0.25).abs() < 1e-6);
        assert_eq!(turn.take(), (0.0, 0.0));
        turn.add(0.5, 0.5);
        turn.clear();
        assert_eq!(turn.take(), (0.0, 0.0));
    }

    #[test]
    fn get_state_validates_pointer_and_reports_flags() {
        // SAFETY: null pointer check returns false.
        assert!(!unsafe { vodka_gyro_get_state(std::ptr::null_mut()) });

        let mut state = VodkaGyroState::default();
        // SAFETY: valid stack `VodkaGyroState`.
        assert!(unsafe { vodka_gyro_get_state(&mut state) });
        assert_eq!(state.size as usize, size_of::<VodkaGyroState>());
        assert_eq!(vodka_gyro_api_version(), 1);
    }

    #[test]
    fn flags_and_wait_frame_advance_cleanly() {
        vodka_gyro_add_turn(0.5, -0.25);
        vodka_gyro_set_flags(true, true, 0);
        assert!(panel_open());
        assert!(suppress_right_stick());
        assert_eq!(take_turn(), (0.0, 0.0));
        vodka_gyro_set_flags(false, false, 0);
        assert!(!panel_open());
        assert!(!suppress_right_stick());

        let seq = FRAME_SEQ.load(Ordering::Acquire);
        notify_look_tick();
        let next = vodka_gyro_wait_frame(seq, 0);
        assert!(next > seq);
    }
}
