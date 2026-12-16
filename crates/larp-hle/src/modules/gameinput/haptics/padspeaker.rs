//! DualSense speaker over Bluetooth (`LARP_PADSPEAKER`, on by default; `0`
//! turns it off): the sounds the PS5 build plays on the pad's speaker (police
//! scanner, phone), played there again.
//!
//! The Xbox build makes no pad-speaker mix group, so the sounds are taken
//! from the groups that carry them on this build (`LARP_PADSPEAKER_GROUPS`,
//! group indices, default `117..=124`: the title's eight `SpchDsp` groups,
//! mono, for speech with an effect on it, as the scanner, GPS and phone calls
//! have; nothing found marks which of it the PS5 sends to the pad), in front
//! of each group's output step, like `PadHaptics`. They also stay on the main
//! mix unless `LARP_PADSPEAKER_MOVE=1`. Those groups run hot (peaks above 0 dBFS before
//! the mix's gain), hence the default gain of -12 dB and a soft clip.
//!
//! The sounds the title marks for the pad's speaker, the ringtone among them:
//! they carry effect route 6, next to `PadHaptics`'s 7. Without a speaker
//! this build plays route 6 as route 2, straight into group 0 (Bed
//! Channels). A hook behind the step that sets a voice's sends
//! ([`VOICE_SENDS`]) gives each such voice one more send, to group 125
//! (`HdSt`, mono, otherwise unused), which is played on the pad and kept off
//! the main mix (`LARP_PADSPEAKER_RING=0` leaves them out). They are some
//! 18 dB under the voices, so they are raised by `LARP_PADSPEAKER_RING_DB`
//! (default 18).
//!
//! The group indices belong to one build of the title. The mixer hook already
//! needs that build's code at its address; on top of that nothing is taken
//! unless the mixer has that build's [`TITLE_GROUPS`] groups, with
//! `PadHaptics` at [`TITLE_PAD_HAPTICS`].
//!
//! The police scanner shares the voice groups with GPS and calls; while
//! ScannerFE (79) carries sound, the voice groups are softened on the pad:
//! `LARP_PADSPEAKER_SCANNER_DB` (default -6) quieter and a wide cut of
//! `LARP_PADSPEAKER_SCANNER_EQ_DB` (default -8) at 1.7 kHz, where the radio
//! voice is harsh on the small speaker.
//!
//! The report's haptic block carries `PadHaptics` (the ringtone and the
//! phone's sounds are there, as on the PS5, where the actuators play them),
//! averaged down to 3 kHz, `LARP_PADSPEAKER_HAPTICS=0` to leave it silent.
//!
//! The pad takes speaker audio over Bluetooth in output report 0x39, as
//! KytyPS5 sends it (KytyPS5/KytyPS5#969, `dualSenseBluetooth.cpp`, after
//! awalol/DS5Dongle): every 64/3000 s, two stereo 480-frame Opus packets of
//! 200 bytes (CBR 160 kb/s) after the haptic block, the input
//! resampled 48 -> 45 kHz first. The pad plays the right channel; the
//! output report (`playstation::SPEAKER_ROUTE`) routes it to the speaker.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const MAX_GROUPS: usize = 256;
const MAX_SLOTS: usize = 16;
/// The mix groups of the build the indices here are from, and the index of
/// its `PadHaptics`.
const TITLE_GROUPS: usize = 129;
const TITLE_PAD_HAPTICS: usize = 126;
/// Input samples (48 kHz) per report: 64/3000 s.
const IN_PER_REPORT: usize = 1024;
/// Speaker frames per report after resampling to 45 kHz.
const OUT_PER_REPORT: usize = 960;
const OPUS_FRAMES: usize = 480;
const OPUS_BYTES: usize = 200;
const REPORT_BYTES: usize = 547;
const PERIOD: Duration = Duration::from_nanos(64_000_000_000 / 3000);
/// Most input kept waiting per group (~85 ms).
const BACKLOG: usize = 4096;
/// Silence this long and the speaker stops (and is routed off).
const IDLE: Duration = Duration::from_secs(3);
const DEFAULT_GROUPS: &str = "117,118,119,120,121,122,123,124";
const DEFAULT_GAIN_DB: f32 = -12.0;
/// Haptic frames per report (3 kHz): 2 blocks of 32 stereo frames.
const HAPTIC_FRAMES: usize = 64;

static ENABLED: AtomicBool = AtomicBool::new(false);
/// A Bluetooth DualSense is connected; without one nothing is captured.
static CONNECTED: AtomicBool = AtomicBool::new(false);
static MOVE: AtomicBool = AtomicBool::new(false);
/// Group index -> ring slot + 1 (0: not taken).
static SLOT_OF: [AtomicU8; MAX_GROUPS] = [const { AtomicU8::new(0) }; MAX_GROUPS];
static RINGS: Mutex<Vec<VecDeque<f32>>> = Mutex::new(Vec::new());
const SCANNER_GROUP: usize = 79;
/// How long after ScannerFE's last sound the voices stay softened.
const SCANNER_HOLD: Duration = Duration::from_millis(400);
static SCANNER_SEEN: Mutex<Option<Instant>> = Mutex::new(None);
/// Scanner softening: linear gain and the 1.7 kHz cut, as f32 bits.
static SCANNER_GAIN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static SCANNER_EQ: Mutex<Option<Biquad>> = Mutex::new(None);
/// Each voice slot's filter memory.
static SLOT_EQ_STATE: Mutex<[[f32; 4]; MAX_SLOTS]> = Mutex::new([[0.0; 4]; MAX_SLOTS]);

/// RBJ peaking filter, direct form I.
#[derive(Clone, Copy, Debug)]
struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
}

impl Biquad {
    fn peaking(rate: f32, freq: f32, q: f32, gain_db: f32) -> Self {
        let a = 10f32.powf(gain_db / 40.0);
        let w = std::f32::consts::TAU * freq / rate;
        let alpha = w.sin() / (2.0 * q);
        let cos = w.cos();
        let a0 = 1.0 + alpha / a;
        Self {
            b: [
                (1.0 + alpha * a) / a0,
                -2.0 * cos / a0,
                (1.0 - alpha * a) / a0,
            ],
            a: [-2.0 * cos / a0, (1.0 - alpha / a) / a0],
        }
    }

    /// Filters `x` in place; `z` is [x1, x2, y1, y2].
    fn run(&self, x: &mut [f32], z: &mut [f32; 4]) {
        for s in x.iter_mut() {
            let y = self.b[0] * *s + self.b[1] * z[0] + self.b[2] * z[1]
                - self.a[0] * z[2]
                - self.a[1] * z[3];
            z[1] = z[0];
            z[0] = *s;
            z[3] = z[2];
            z[2] = if y.is_finite() { y } else { 0.0 };
            *s = z[2];
        }
    }
}

fn env_db(name: &str, default: f32) -> f32 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(default)
        .clamp(-40.0, 24.0)
}

fn seen_within(seen: &Mutex<Option<Instant>>, hold: Duration) -> bool {
    seen.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .is_some_and(|t| t.elapsed() < hold)
}

fn scanner_active() -> bool {
    seen_within(&SCANNER_SEEN, SCANNER_HOLD)
}

static RING_ON: AtomicBool = AtomicBool::new(false);
/// The raise of the speaker-route sounds, linear as f32 bits.
static RING_GAIN: AtomicU32 = AtomicU32::new(0);
/// The ring's ring buffer index.
static RING_SLOT: AtomicUsize = AtomicUsize::new(0);
/// The step that writes a voice's sends (title offset) and its first bytes
/// (three pushes, `sub rsp, 0x4a0`, `vmovaps [rsp+0x490], xmm8`: position
/// independent).
const VOICE_SENDS: usize = 0x4de_6730;
const VOICE_PROLOGUE: [u8; 19] = [
    0x56, 0x57, 0x53, 0x48, 0x81, 0xec, 0xa0, 0x04, 0x00, 0x00, 0xc5, 0x78, 0x29, 0x84, 0x24, 0x90,
    0x04, 0x00, 0x00,
];
static VOICE_TRAMPOLINE: AtomicUsize = AtomicUsize::new(0);
/// In a voice: its effect route (i8) and its sends (pointer).
const VOICE_ROUTE: usize = 0x52e;
const VOICE_SENDS_AT: usize = 0x548;
/// The pad speaker's effect route.
const SPEAKER_ROUTE: i8 = 6;
/// The sends: a 16-float matrix each, then 4 bytes each with the group's
/// index in the low 15 bits ([`NO_GROUP`]: free) and a flag in byte 2.
const SENDS: usize = 15;
const SEND_MATRIX: usize = 0x40;
const SEND_IDS: usize = 0x3c0;
const NO_GROUP: u16 = 0x7fff;
/// The borrowed group, and where a group keeps the hash of its name.
const PAD_GROUP: usize = 125;
const GROUP_NAME: usize = 0x810;
const PAD_GROUP_NAME: u32 = joaat(b"hdst");
/// The mixer is the expected build's, seen by [`observe`].
static READY: AtomicBool = AtomicBool::new(false);

/// The title's name hash, of a lower-case name.
const fn joaat(name: &[u8]) -> u32 {
    let mut h = 0u32;
    let mut i = 0;
    while i < name.len() {
        h = h.wrapping_add(name[i] as u32);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
        i += 1;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}
static HAPTICS_ON: AtomicBool = AtomicBool::new(false);
/// `PadHaptics`, stereo at 48 kHz.
static HAPTICS: Mutex<VecDeque<[f32; 2]>> = Mutex::new(VecDeque::new());

fn haptics() -> std::sync::MutexGuard<'static, VecDeque<[f32; 2]>> {
    HAPTICS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn rings() -> std::sync::MutexGuard<'static, Vec<VecDeque<f32>>> {
    RINGS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn flag(name: &str) -> Option<bool> {
    let v = std::env::var(name).ok()?;
    let v = v.trim();
    Some(!(v == "0" || v.eq_ignore_ascii_case("off") || v.eq_ignore_ascii_case("false")))
}

/// Reads the settings and starts the sender; once, after the mixer hook.
pub(super) fn init() {
    if flag("LARP_PADSPEAKER") == Some(false) {
        tracing::info!("padspeaker: off (LARP_PADSPEAKER=0)");
        return;
    }
    let list = std::env::var("LARP_PADSPEAKER_GROUPS").unwrap_or_else(|_| DEFAULT_GROUPS.into());
    let mut slots = 0usize;
    for g in list
        .split(',')
        .filter_map(|s| s.trim().parse::<usize>().ok())
    {
        if g < MAX_GROUPS && slots < MAX_SLOTS && SLOT_OF[g].load(Ordering::Relaxed) == 0 {
            slots += 1;
            SLOT_OF[g].store(slots as u8, Ordering::Relaxed);
        }
    }
    RING_SLOT.store(slots, Ordering::Relaxed);
    RING_ON.store(
        flag("LARP_PADSPEAKER_RING") != Some(false),
        Ordering::Relaxed,
    );
    let ring_db = env_db("LARP_PADSPEAKER_RING_DB", 18.0);
    RING_GAIN.store(10f32.powf(ring_db / 20.0).to_bits(), Ordering::Relaxed);
    let scanner_db = env_db("LARP_PADSPEAKER_SCANNER_DB", -6.0);
    let scanner_eq_db = env_db("LARP_PADSPEAKER_SCANNER_EQ_DB", -8.0);
    SCANNER_GAIN.store(10f32.powf(scanner_db / 20.0).to_bits(), Ordering::Relaxed);
    *SCANNER_EQ
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) =
        Some(Biquad::peaking(48_000.0, 1_700.0, 0.6, scanner_eq_db));
    tracing::info!(
        scanner_db,
        scanner_eq_db,
        "padspeaker: scanner softening (1.7 kHz cut)"
    );
    *rings() = vec![VecDeque::with_capacity(BACKLOG + 256); slots + 1];
    MOVE.store(
        flag("LARP_PADSPEAKER_MOVE") == Some(true),
        Ordering::Relaxed,
    );
    let gain_db = std::env::var("LARP_PADSPEAKER_GAIN_DB")
        .ok()
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(DEFAULT_GAIN_DB)
        .clamp(-36.0, 24.0);
    HAPTICS_ON.store(
        flag("LARP_PADSPEAKER_HAPTICS") != Some(false),
        Ordering::Relaxed,
    );
    let gain = 10f32.powf(gain_db / 20.0);
    ENABLED.store(true, Ordering::Release);
    if let Err(e) = std::thread::Builder::new()
        .name("larp-padspeaker".into())
        .spawn(move || sender::run(gain))
    {
        ENABLED.store(false, Ordering::Release);
        tracing::warn!(error = %e, "padspeaker: the sender thread did not start");
        return;
    }
    tracing::info!(
        groups = %list,
        haptics = HAPTICS_ON.load(Ordering::Relaxed),
        moved = MOVE.load(Ordering::Relaxed),
        gain_db,
        ring_db,
        "padspeaker: these mix groups go to the DualSense speaker over Bluetooth (LARP_PADSPEAKER, LARP_PADSPEAKER_GROUPS, LARP_PADSPEAKER_MOVE, LARP_PADSPEAKER_GAIN_DB)"
    );
}

/// The group's frame mixed to mono (its first two channels).
///
/// # Safety
/// `group` is a live group during its output step.
unsafe fn mono_of(group: usize) -> Option<[f32; super::FRAME]> {
    // SAFETY: fields of the title's group; its buffers hold FRAME floats each.
    unsafe {
        let channels =
            std::ptr::read_volatile((group + super::GROUP_CHANNELS) as *const u32) as usize;
        if channels == 0 {
            return None;
        }
        let buffers = (group + super::GROUP_BUFFERS) as *const *const f32;
        let used = channels.min(2);
        let mut mono = [0f32; super::FRAME];
        for c in 0..used {
            let b = *buffers.add(c);
            if b.is_null() {
                return None;
            }
            for (m, &s) in mono
                .iter_mut()
                .zip(std::slice::from_raw_parts(b, super::FRAME))
            {
                *m += s / used as f32;
            }
        }
        Some(mono)
    }
}

/// Gives a voice on the speaker's route a send to [`PAD_GROUP`], as loud as
/// its send to group 0; with MOVE it takes that send's place.
///
/// # Safety
/// `voice` is a live voice of the title whose sends were just written.
unsafe fn send_to_pad(voice: usize) {
    if !READY.load(Ordering::Relaxed)
        || !RING_ON.load(Ordering::Relaxed)
        || !CONNECTED.load(Ordering::Relaxed)
    {
        return;
    }
    // SAFETY: fields of the title's voice and its own sends.
    unsafe {
        if ((voice + VOICE_ROUTE) as *const i8).read() != SPEAKER_ROUTE {
            return;
        }
        let sends = ((voice + VOICE_SENDS_AT) as *const usize).read();
        if sends == 0 {
            return;
        }
        let id_at = |i: usize| (sends + SEND_IDS + 4 * i) as *mut u16;
        let find = |group: u16| (0..SENDS).find(|&i| id_at(i).read() & NO_GROUP == group);
        let Some(bed) = find(0) else {
            return;
        };
        let to = if MOVE.load(Ordering::Relaxed) {
            bed
        } else if let Some(free) = find(NO_GROUP) {
            free
        } else {
            return;
        };
        let matrix = ((sends + SEND_MATRIX * bed) as *const [f32; 16]).read_unaligned();
        let gain = matrix.iter().fold(0f32, |m, v| m.max(v.abs()));
        let mut mono = [0f32; 16];
        mono[0] = gain;
        ((sends + SEND_MATRIX * to) as *mut [f32; 16]).write_unaligned(mono);
        let flag = (id_at(bed) as *const u8).add(2).read();
        (id_at(to) as *mut u8).add(2).write(flag);
        id_at(to).write((id_at(to).read() & !NO_GROUP) | PAD_GROUP as u16);
    }
}

type VoiceSends =
    unsafe extern "system" fn(usize, f32, f32, f32, usize, usize, usize, usize) -> usize;

/// In place of the title's step at [`VOICE_SENDS`].
unsafe extern "system" fn voice_sends(
    engine: usize,
    a: f32,
    b: f32,
    c: f32,
    voice: usize,
    d: usize,
    e: usize,
    f: usize,
) -> usize {
    let original = VOICE_TRAMPOLINE.load(Ordering::Relaxed);
    // SAFETY: the trampoline runs the displaced prologue and jumps back; the
    // voice is the title's, its sends now written.
    unsafe {
        let r = std::mem::transmute::<usize, VoiceSends>(original)(engine, a, b, c, voice, d, e, f);
        send_to_pad(voice);
        r
    }
}

/// Hooks [`VOICE_SENDS`]; without it the speaker's route is left out.
///
/// # Safety
/// The image of `size` bytes at `base` is mapped and nothing of it runs yet.
pub(super) unsafe fn hook_voices(base: usize, size: usize) {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualProtect,
    };
    const N: usize = VOICE_PROLOGUE.len();
    if flag("LARP_PADSPEAKER") == Some(false) || flag("LARP_PADSPEAKER_RING") == Some(false) {
        return;
    }
    let at = base + VOICE_SENDS;
    // SAFETY: read only when inside the mapped image.
    if VOICE_SENDS + N > size
        || unsafe { std::slice::from_raw_parts(at as *const u8, N) } != VOICE_PROLOGUE
    {
        tracing::warn!("padspeaker: no speaker-route sounds, the title's code is another build's");
        return;
    }
    let jump = |to: usize| {
        let mut j = [0u8; 14];
        j[..2].copy_from_slice(&[0xff, 0x25]);
        j[6..].copy_from_slice(&(to as u64).to_le_bytes());
        j
    };
    // SAFETY: a fresh page of ours, then the title's function head, which
    // nothing runs yet, made writable for the write and put back.
    unsafe {
        let page = VirtualAlloc(
            std::ptr::null(),
            64,
            MEM_COMMIT | MEM_RESERVE,
            PAGE_EXECUTE_READWRITE,
        )
        .cast::<u8>();
        if page.is_null() {
            return;
        }
        std::ptr::copy_nonoverlapping(VOICE_PROLOGUE.as_ptr(), page, N);
        std::ptr::copy_nonoverlapping(jump(at + N).as_ptr(), page.add(N), 14);
        VOICE_TRAMPOLINE.store(page as usize, Ordering::Release);
        let mut patch = [0x90u8; N];
        patch[..14].copy_from_slice(&jump(voice_sends as VoiceSends as usize));
        let mut old = 0;
        if VirtualProtect(at as *const _, N, PAGE_EXECUTE_READWRITE, &mut old) == 0 {
            tracing::warn!("padspeaker: no speaker-route sounds, the code is not writable");
            return;
        }
        std::ptr::copy_nonoverlapping(patch.as_ptr(), at as *mut u8, N);
        VirtualProtect(at as *const _, N, old, &mut old);
    }
    tracing::info!("padspeaker: sounds on the pad speaker's route (6) are taken");
}

fn push(ring_index: usize, mono: &[f32]) {
    let mut rings = rings();
    if let Some(ring) = rings.get_mut(ring_index) {
        ring.extend(mono.iter().copied());
        if ring.len() > BACKLOG {
            let extra = ring.len() - BACKLOG;
            ring.drain(..extra);
        }
    }
}

/// Zeroes the group's buffers.
///
/// # Safety
/// `group` is a live group during its output step.
unsafe fn silence(group: usize) {
    // SAFETY: as `mono_of`.
    unsafe {
        let channels =
            std::ptr::read_volatile((group + super::GROUP_CHANNELS) as *const u32) as usize;
        let buffers = (group + super::GROUP_BUFFERS) as *const *mut f32;
        for c in 0..channels.min(16) {
            let b = *buffers.add(c);
            if !b.is_null() {
                std::slice::from_raw_parts_mut(b, super::FRAME).fill(0.0);
            }
        }
    }
}

/// In front of `group`'s output step, on the title's mixer thread.
///
/// # Safety
/// `base` is the mapped title image and `group` a live group.
pub(super) unsafe fn observe(base: usize, group: usize) {
    if !ENABLED.load(Ordering::Relaxed) || !CONNECTED.load(Ordering::Relaxed) {
        return;
    }
    // SAFETY: as `pad_haptics_group` and `take` read them.
    unsafe {
        let manager = std::ptr::read_volatile((base + super::MANAGER) as *const usize);
        if manager == 0 {
            return;
        }
        let count = std::ptr::read_volatile((manager + super::GROUP_COUNT) as *const u32) as usize;
        let groups = std::ptr::read_volatile((manager + super::GROUPS) as *const usize);
        let Some(index) = super::group_index(groups, count.min(MAX_GROUPS), group) else {
            return;
        };
        // Another build's indices (or a mixer still being set up): hands off.
        let haptics_at = groups + TITLE_PAD_HAPTICS * super::GROUP_SIZE;
        if count != TITLE_GROUPS || super::pad_haptics_group(base) != Some(haptics_at) {
            return;
        }
        let pad_at = groups + PAD_GROUP * super::GROUP_SIZE;
        READY.store(
            std::ptr::read_volatile((pad_at + GROUP_NAME) as *const u32) == PAD_GROUP_NAME,
            Ordering::Relaxed,
        );
        if index == PAD_GROUP {
            let name = std::ptr::read_volatile((group + GROUP_NAME) as *const u32);
            if name == PAD_GROUP_NAME && RING_ON.load(Ordering::Relaxed) {
                if let Some(mut mono) = mono_of(group) {
                    let gain = f32::from_bits(RING_GAIN.load(Ordering::Relaxed));
                    for s in mono.iter_mut() {
                        *s *= gain;
                    }
                    push(RING_SLOT.load(Ordering::Relaxed), &mono);
                }
                silence(group);
            }
            return;
        }
        if group == haptics_at {
            if HAPTICS_ON.load(Ordering::Relaxed) {
                take_haptics(group);
            }
            return;
        }
        if index == SCANNER_GROUP {
            if mono_of(group).is_some_and(|m| m.iter().any(|s| s.abs() > 1.0e-4)) {
                *SCANNER_SEEN
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Instant::now());
            }
        }
        let slot = SLOT_OF[index].load(Ordering::Relaxed) as usize;
        if slot == 0 {
            return;
        }
        let Some(mut mono) = mono_of(group) else {
            return;
        };
        {
            let mut states = SLOT_EQ_STATE
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let state = &mut states[(slot - 1).min(MAX_SLOTS - 1)];
            if scanner_active() {
                if let Some(eq) = *SCANNER_EQ
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                {
                    eq.run(&mut mono, state);
                }
                let g = f32::from_bits(SCANNER_GAIN.load(Ordering::Relaxed));
                for s in mono.iter_mut() {
                    *s *= g;
                }
            } else {
                *state = [0.0; 4];
            }
        }
        push(slot - 1, &mono);
        if MOVE.load(Ordering::Relaxed) {
            silence(group);
        }
    }
}

/// `PadHaptics`'s frame into [`HAPTICS`].
///
/// # Safety
/// `group` is the live `PadHaptics` group during its output step.
unsafe fn take_haptics(group: usize) {
    // SAFETY: fields of the title's group; its buffers hold FRAME floats each.
    unsafe {
        let channels =
            std::ptr::read_volatile((group + super::GROUP_CHANNELS) as *const u32) as usize;
        if channels == 0 {
            return;
        }
        let buffers = (group + super::GROUP_BUFFERS) as *const *const f32;
        let left = *buffers;
        let right = if channels >= 2 { *buffers.add(1) } else { left };
        if left.is_null() || right.is_null() {
            return;
        }
        let left = std::slice::from_raw_parts(left, super::FRAME);
        let right = std::slice::from_raw_parts(right, super::FRAME);
        let mut ring = haptics();
        ring.extend(left.iter().zip(right).map(|(&l, &r)| [l, r]));
        if ring.len() > BACKLOG {
            let extra = ring.len() - BACKLOG;
            ring.drain(..extra);
        }
    }
}

/// 1024 stereo frames at 48 kHz to 64 at 3 kHz (averages of 16), as the
/// report's signed bytes, left and right interleaved.
fn downsample_haptics(input: &[[f32; 2]], gain: f32, out: &mut [i8; HAPTIC_FRAMES * 2]) {
    out.fill(0);
    for (k, chunk) in input
        .chunks(IN_PER_REPORT / HAPTIC_FRAMES)
        .take(HAPTIC_FRAMES)
        .enumerate()
    {
        let n = chunk.len() as f32;
        for c in 0..2 {
            let v = chunk.iter().map(|f| f[c]).sum::<f32>() / n * gain;
            let v = if v.is_finite() {
                v.clamp(-1.0, 1.0)
            } else {
                0.0
            };
            out[2 * k + c] = (v * 127.0).round() as i8;
        }
    }
}

/// CRC-32 (IEEE) seeded with the HID output header 0xA2, as Sony's
/// Bluetooth output reports carry it.
fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in std::iter::once(&0xA2u8).chain(data) {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

/// Linear resampling of 1024 input samples to 960.
fn resample(input: &[f32; IN_PER_REPORT], out: &mut [f32; OUT_PER_REPORT]) {
    for (i, o) in out.iter_mut().enumerate() {
        let pos = i as f32 * (IN_PER_REPORT as f32 / OUT_PER_REPORT as f32);
        let k = pos as usize;
        let t = pos - k as f32;
        let a = input[k.min(IN_PER_REPORT - 1)];
        let b = input[(k + 1).min(IN_PER_REPORT - 1)];
        *o = a + (b - a) * t;
    }
}

/// Report 0x39: the haptic block and the speaker's two packets.
fn build_report(
    report: &mut [u8; REPORT_BYTES],
    sequence: u8,
    counter: u8,
    haptic: &[i8; HAPTIC_FRAMES * 2],
    opus: &[[u8; OPUS_BYTES]; 2],
) {
    report.fill(0);
    report[0] = 0x39;
    report[1] = sequence << 4;
    report[2] = 0x91;
    report[3] = 6;
    report[4] = 0x7e;
    report[5..9].fill(48);
    report[9] = counter;
    report[10] = 0xd2;
    report[11] = 64;
    for (dst, &v) in report[12..140].iter_mut().zip(haptic) {
        *dst = v as u8;
    }
    report[140] = 0xd3;
    report[141] = OPUS_BYTES as u8;
    report[142..142 + OPUS_BYTES].copy_from_slice(&opus[0]);
    report[142 + OPUS_BYTES..142 + 2 * OPUS_BYTES].copy_from_slice(&opus[1]);
    let crc = crc32(&report[..REPORT_BYTES - 4]);
    report[REPORT_BYTES - 4..].copy_from_slice(&crc.to_le_bytes());
}

mod sender {
    use super::*;
    use opus_pure::{Application, OpusEncoder, RateControl};
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE,
        INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
        WriteFile,
    };
    use windows_sys::Win32::System::IO::{
        CancelIoEx, GetOverlappedResult, GetOverlappedResultEx, OVERLAPPED,
    };
    use windows_sys::Win32::System::Threading::CreateEventW;

    struct Device {
        handle: HANDLE,
        event: HANDLE,
    }

    impl Device {
        fn open(path: &[u16]) -> Option<Self> {
            let mut name = path.to_vec();
            if name.last() != Some(&0) {
                name.push(0);
            }
            // SAFETY: a terminated path; no security attributes or template.
            let handle = unsafe {
                CreateFileW(
                    name.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED,
                    std::ptr::null_mut(),
                )
            };
            if handle == INVALID_HANDLE_VALUE {
                return None;
            }
            // SAFETY: an unnamed manual-reset event.
            let event = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
            if event.is_null() {
                // SAFETY: just opened.
                unsafe { CloseHandle(handle) };
                return None;
            }
            Some(Self { handle, event })
        }

        /// One report, waiting at most 100 ms for it.
        fn write(&self, report: &[u8]) -> bool {
            // SAFETY: plain data; only the event is set.
            let mut overlapped: OVERLAPPED = unsafe { std::mem::zeroed() };
            overlapped.hEvent = self.event;
            let mut put = 0;
            // SAFETY: the report and `overlapped` outlive the write; every way out waits for it.
            let started = unsafe {
                WriteFile(
                    self.handle,
                    report.as_ptr(),
                    report.len() as u32,
                    std::ptr::null_mut(),
                    &mut overlapped,
                )
            };
            // SAFETY: plain query.
            if started == 0 && unsafe { GetLastError() } != ERROR_IO_PENDING {
                return false;
            }
            // SAFETY: the write started above.
            if unsafe { GetOverlappedResultEx(self.handle, &overlapped, &mut put, 100, 0) } != 0 {
                return true;
            }
            // SAFETY: cancel and wait for it to end.
            unsafe {
                CancelIoEx(self.handle, &overlapped);
                GetOverlappedResult(self.handle, &overlapped, &mut put, 1);
            }
            false
        }
    }

    impl Drop for Device {
        fn drop(&mut self) {
            // SAFETY: ours.
            unsafe {
                CloseHandle(self.event);
                CloseHandle(self.handle);
            }
        }
    }

    fn encoder() -> Option<OpusEncoder> {
        let mut e = OpusEncoder::new(48_000, 2, Application::Audio).ok()?;
        e.bitrate_bps = (OPUS_BYTES * 8 * 100) as i32;
        e.rate_control = RateControl::Cbr;
        e.complexity = 0;
        Some(e)
    }

    fn route(on: bool) {
        super::super::super::playstation::SPEAKER_ROUTE.store(on, Ordering::Relaxed);
    }

    pub(super) fn run(gain: f32) {
        let mut device: Option<(Vec<u16>, Device)> = None;
        let mut enc: Option<OpusEncoder> = None;
        let mut input = [0f32; IN_PER_REPORT];
        let mut out = [0f32; OUT_PER_REPORT];
        let mut stereo = vec![0f32; OUT_PER_REPORT * 2];
        let mut opus = [[0u8; OPUS_BYTES]; 2];
        let mut packet = vec![0u8; opus_pure::MAX_PACKET_BYTES];
        let mut report = [0u8; REPORT_BYTES];
        let mut hap_in: Vec<[f32; 2]> = Vec::with_capacity(IN_PER_REPORT);
        let mut haptic = [0i8; HAPTIC_FRAMES * 2];
        let (mut sequence, mut counter) = (0u8, 0u8);
        let mut last_sound: Option<Instant> = None;
        let mut next = Instant::now();
        let mut warned_size = false;
        let mut sent: u64 = 0;
        let mut announced = Instant::now();
        loop {
            next += PERIOD;
            let now = Instant::now();
            if next > now {
                std::thread::sleep(next - now);
            } else if now - next > PERIOD * 4 {
                next = now;
            }
            let path = super::super::super::playstation::BT_DUALSENSE
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            let Some(path) = path else {
                CONNECTED.store(false, Ordering::Relaxed);
                device = None;
                enc = None;
                last_sound = None;
                route(false);
                // Asleep until a Bluetooth DualSense connects.
                drop(
                    super::super::super::playstation::BT_DUALSENSE_SET
                        .wait_while(
                            super::super::super::playstation::BT_DUALSENSE
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner),
                            |path| path.is_none(),
                        )
                        .unwrap_or_else(std::sync::PoisonError::into_inner),
                );
                for r in rings().iter_mut() {
                    r.clear();
                }
                haptics().clear();
                next = Instant::now();
                continue;
            };
            CONNECTED.store(true, Ordering::Relaxed);
            // Sum every group's next 1024 samples.
            input.fill(0.0);
            let mut loud = false;
            for ring in rings().iter_mut() {
                let n = ring.len().min(IN_PER_REPORT);
                for (i, s) in ring.drain(..n).enumerate() {
                    input[i] += s * gain;
                }
            }
            for s in input.iter_mut() {
                *s = if s.is_finite() { s.tanh() } else { 0.0 };
                loud |= s.abs() > 1.0e-4;
            }
            hap_in.clear();
            {
                let mut ring = haptics();
                let n = ring.len().min(IN_PER_REPORT);
                hap_in.extend(ring.drain(..n));
            }
            hap_in.resize(IN_PER_REPORT, [0.0, 0.0]);
            let hap_gain =
                f32::from_bits(crate::modules::gameinput::haptics::GAIN.load(Ordering::Relaxed));
            downsample_haptics(
                &hap_in,
                if hap_gain > 0.0 { hap_gain } else { 2.5 },
                &mut haptic,
            );
            loud |= haptic.iter().any(|&v| v != 0);
            if loud {
                last_sound = Some(Instant::now());
            }
            let playing = last_sound.is_some_and(|t| t.elapsed() < IDLE);
            if !playing {
                if last_sound.take().is_some() {
                    route(false);
                    enc = None;
                    tracing::info!(reports = sent, "padspeaker: idle, speaker off");
                }
                continue;
            }
            if device.as_ref().is_none_or(|(p, _)| *p != path) {
                device = Device::open(&path).map(|d| (path.clone(), d));
                if device.is_none() {
                    tracing::warn!("padspeaker: could not open the Bluetooth DualSense");
                    std::thread::sleep(Duration::from_secs(1));
                    continue;
                }
                tracing::info!("padspeaker: playing on the Bluetooth DualSense's speaker");
            }
            if enc.is_none() {
                enc = encoder();
                if enc.is_none() {
                    tracing::warn!("padspeaker: no Opus encoder");
                    std::thread::sleep(Duration::from_secs(1));
                    continue;
                }
            }
            route(true);
            resample(&input, &mut out);
            for (i, s) in out.iter().enumerate() {
                stereo[2 * i] = *s;
                stereo[2 * i + 1] = *s;
            }
            let e = enc.as_mut().expect("made above");
            let mut ok = true;
            for (k, dst) in opus.iter_mut().enumerate() {
                let frame = &stereo[k * OPUS_FRAMES * 2..(k + 1) * OPUS_FRAMES * 2];
                match e.encode(frame, OPUS_FRAMES, &mut packet[..OPUS_BYTES]) {
                    Ok(n) => {
                        dst.fill(0);
                        dst[..n.min(OPUS_BYTES)].copy_from_slice(&packet[..n.min(OPUS_BYTES)]);
                        if n != OPUS_BYTES && !warned_size {
                            warned_size = true;
                            tracing::warn!(
                                bytes = n,
                                "padspeaker: an Opus packet was not 200 bytes"
                            );
                        }
                    }
                    Err(err) => {
                        tracing::warn!(%err, "padspeaker: Opus encoding failed");
                        ok = false;
                        break;
                    }
                }
            }
            if !ok {
                enc = None;
                continue;
            }
            counter = counter.wrapping_add(2);
            build_report(&mut report, sequence, counter, &haptic, &opus);
            sequence = (sequence + 1) & 0x0f;
            let (_, dev) = device.as_ref().expect("opened above");
            if dev.write(&report) {
                sent += 1;
                if announced.elapsed() > Duration::from_secs(10) {
                    announced = Instant::now();
                    tracing::info!(reports = sent, "padspeaker: sending");
                }
            } else {
                tracing::warn!("padspeaker: a speaker report did not go out; reopening");
                device = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_layout_and_crc() {
        let mut r = [0u8; REPORT_BYTES];
        let mut haptic = [0i8; HAPTIC_FRAMES * 2];
        haptic[0] = -1;
        haptic[127] = 5;
        build_report(&mut r, 3, 8, &haptic, &[[1; OPUS_BYTES], [2; OPUS_BYTES]]);
        assert_eq!(
            &r[..12],
            &[0x39, 0x30, 0x91, 6, 0x7e, 48, 48, 48, 48, 8, 0xd2, 64]
        );
        assert_eq!((r[12], r[139]), (0xff, 5));
        assert_eq!(&r[140..142], &[0xd3, 200]);
        assert_eq!(r[142], 1);
        assert_eq!(r[342], 2);
        assert_eq!(r[541], 2);
        let crc = crc32(&r[..543]);
        assert_eq!(&r[543..], &crc.to_le_bytes());
    }

    #[test]
    fn haptics_average_down_to_3khz() {
        let mut input = vec![[0.5f32, -0.25]; IN_PER_REPORT];
        input[0] = [1.0, 1.0];
        let mut out = [0i8; HAPTIC_FRAMES * 2];
        downsample_haptics(&input, 1.0, &mut out);
        assert_eq!(out[2], 64);
        assert_eq!(out[3], -32);
        assert_eq!(out[0], 67); // (1 + 15 * 0.5) / 16 = 0.53
    }

    #[test]
    fn scanner_cut_dips_1700_hz_and_passes_low() {
        let eq = Biquad::peaking(48_000.0, 1_700.0, 0.6, -8.0);
        let level = |freq: f32| {
            let mut x: Vec<f32> = (0..48_000)
                .map(|i| (std::f32::consts::TAU * freq * i as f32 / 48_000.0).sin())
                .collect();
            let mut z = [0.0; 4];
            eq.run(&mut x, &mut z);
            20.0 * x[24_000..].iter().fold(0f32, |m, s| m.max(s.abs())).log10()
        };
        assert!((level(1_700.0) + 8.0).abs() < 0.5, "{}", level(1_700.0));
        assert!(level(150.0) > -1.0, "{}", level(150.0));
    }

    #[test]
    fn resample_keeps_a_constant() {
        let input = [0.5f32; IN_PER_REPORT];
        let mut out = [0f32; OUT_PER_REPORT];
        resample(&input, &mut out);
        assert!(out.iter().all(|&s| (s - 0.5).abs() < 1e-6));
    }

    /// Runs the calling test alone in a child process, as these tests set
    /// the module's globals. True in the child.
    fn isolated(child: &str) -> bool {
        if std::env::var_os(child).is_some() {
            return true;
        }
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                std::thread::current().name().unwrap(),
                "--nocapture",
            ])
            .env(child, "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed;"),
            "{stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
        false
    }

    /// The title's mixer as `observe` reads it: an image with the manager
    /// pointer and `PadHaptics`'s index, and stereo groups with buffers.
    struct Mixer {
        image: Vec<u64>,
        manager: Vec<u64>,
        groups: Vec<u64>,
        buffers: Vec<[f32; super::super::FRAME]>,
    }

    impl Mixer {
        fn new() -> Self {
            use super::super as h;
            let mut m = Self {
                image: vec![0; h::PAD_HAPTICS_ID.max(h::MANAGER) / 8 + 2],
                manager: vec![0; 8],
                groups: vec![0; TITLE_GROUPS * h::GROUP_SIZE / 8],
                buffers: vec![[0.0; h::FRAME]; TITLE_GROUPS * 2],
            };
            let manager = m.manager.as_mut_ptr() as usize;
            let groups = m.groups.as_mut_ptr() as usize;
            let buffers = m.buffers.as_mut_ptr();
            // SAFETY: all inside the vectors above, at the title's offsets.
            unsafe {
                ((m.base() + h::MANAGER) as *mut usize).write(manager);
                ((manager + h::GROUPS) as *mut usize).write(groups);
                for g in 0..TITLE_GROUPS {
                    let at = groups + g * h::GROUP_SIZE;
                    ((at + h::GROUP_CHANNELS) as *mut u32).write(2);
                    for c in 0..2 {
                        ((at + h::GROUP_BUFFERS) as *mut *mut f32)
                            .add(c)
                            .write(buffers.add(g * 2 + c).cast());
                    }
                }
            }
            let name = groups + PAD_GROUP * h::GROUP_SIZE + GROUP_NAME;
            // SAFETY: inside the groups.
            unsafe { (name as *mut u32).write(PAD_GROUP_NAME) };
            m.identify(TITLE_GROUPS, TITLE_PAD_HAPTICS);
            m
        }

        fn base(&self) -> usize {
            self.image.as_ptr() as usize
        }

        fn identify(&mut self, count: usize, pad_haptics: usize) {
            let id = self.image.as_mut_ptr() as usize + super::super::PAD_HAPTICS_ID;
            let at = self.manager.as_mut_ptr() as usize + super::super::GROUP_COUNT;
            // SAFETY: inside the image and the manager.
            unsafe {
                (id as *mut u16).write(pad_haptics as u16);
                (at as *mut u32).write(count as u32);
            }
        }

        fn set(&mut self, group: usize, left: f32, right: f32) {
            self.buffers[group * 2].fill(left);
            self.buffers[group * 2 + 1].fill(right);
        }

        fn step(&self, group: usize) {
            self.step_at(group, 0);
        }

        fn step_at(&self, group: usize, off: usize) {
            let at = self.groups.as_ptr() as usize + group * super::super::GROUP_SIZE + off;
            // SAFETY: a group of ours; `off` is refused before any read of it.
            unsafe { observe(self.base(), at) };
        }
    }

    fn taken() -> Vec<f32> {
        rings()
            .iter_mut()
            .flat_map(|r| r.drain(..).collect::<Vec<_>>())
            .collect()
    }

    #[test]
    fn only_the_pads_sounds_are_taken_and_only_for_a_connected_pad() {
        if !isolated("LARP_TEST_PADSPEAKER_ROUTING") {
            return;
        }
        // As `init` sets it up, without the sender: voice group 120 and the ring.
        SLOT_OF[120].store(1, Ordering::Relaxed);
        RING_SLOT.store(1, Ordering::Relaxed);
        RING_ON.store(true, Ordering::Relaxed);
        HAPTICS_ON.store(true, Ordering::Relaxed);
        MOVE.store(true, Ordering::Relaxed);
        RING_GAIN.store(2f32.to_bits(), Ordering::Relaxed);
        SCANNER_GAIN.store(0.5f32.to_bits(), Ordering::Relaxed);
        *rings() = vec![VecDeque::new(); 2];
        ENABLED.store(true, Ordering::Relaxed);
        let mut m = Mixer::new();
        for g in 0..TITLE_GROUPS {
            m.set(g, 0.25, 0.25);
        }

        // No pad: nothing is taken, and MOVE leaves the voice on the main mix.
        for g in 0..TITLE_GROUPS {
            m.step(g);
        }
        assert!(taken().is_empty() && haptics().is_empty());
        assert_eq!(m.buffers[240][0], 0.25);

        CONNECTED.store(true, Ordering::Relaxed);
        // Another build's mixer, and a pointer that is not a group's start.
        for (count, id) in [(TITLE_GROUPS - 1, 126), (TITLE_GROUPS, 125)] {
            m.identify(count, id);
            m.step(120);
            m.step(id);
        }
        m.identify(TITLE_GROUPS, TITLE_PAD_HAPTICS);
        m.step_at(120, 8);
        assert!(taken().is_empty() && haptics().is_empty());

        // Music, radio and the world's sounds (43: the helicopter) stay off the pad.
        for g in [1, 43, 112] {
            m.step(g);
        }
        assert!(taken().is_empty());

        // The voice goes to its ring and, with MOVE, off the main mix.
        m.step(120);
        assert_eq!(*rings()[0].make_contiguous(), [0.25; super::super::FRAME]);
        assert_eq!(m.buffers[240], [0.0; super::super::FRAME]);
        taken();

        // What the borrowed group holds is raised, and kept off the main mix.
        m.step(PAD_GROUP);
        assert!(taken().iter().all(|s| (s - 0.5).abs() < 1e-6));
        assert_eq!(m.buffers[PAD_GROUP * 2], [0.0; super::super::FRAME]);
        // Bed Channels, with the music in it, stays off the pad.
        m.step(0);
        assert!(taken().is_empty());

        // PadHaptics goes to the actuators, in stereo, not to the speaker.
        m.set(126, 0.5, -0.5);
        m.step(126);
        assert_eq!(haptics().len(), super::super::FRAME);
        assert_eq!(haptics()[0], [0.5, -0.5]);
        assert!(taken().is_empty());

        // Vibration changes nothing for the speaker.
        m.step(0);
        assert!(taken().is_empty());

        // While the scanner plays, the voice is softened.
        m.step(79);
        m.set(120, 0.25, 0.25);
        m.step(120);
        assert!(taken().iter().all(|s| (s - 0.125).abs() < 1e-6));
    }

    /// A voice as the title leaves it: its route, and sends to `groups`.
    fn sends_after(route: i8, groups: &[u16]) -> Vec<(u16, [f32; 16])> {
        let mut sends = vec![0u64; 0x440 / 8];
        let mut voice = vec![0u64; 0x600 / 8];
        let at = sends.as_mut_ptr() as usize;
        let v = voice.as_mut_ptr() as usize;
        // SAFETY: inside the two vectors.
        unsafe {
            for i in 0..SENDS {
                let id = groups.get(i).copied().unwrap_or(NO_GROUP);
                ((at + SEND_IDS + 4 * i) as *mut u16).write(id);
                if i < groups.len() {
                    let mut m = [0f32; 16];
                    (m[0], m[1]) = (0.2, 0.4);
                    ((at + SEND_MATRIX * i) as *mut [f32; 16]).write(m);
                }
            }
            ((v + VOICE_ROUTE) as *mut i8).write(route);
            ((v + VOICE_SENDS_AT) as *mut usize).write(at);
            send_to_pad(v);
            (0..SENDS)
                .map(|i| {
                    (
                        ((at + SEND_IDS + 4 * i) as *const u16).read(),
                        ((at + SEND_MATRIX * i) as *const [f32; 16]).read(),
                    )
                })
                .filter(|s| s.0 != NO_GROUP)
                .collect()
        }
    }

    #[test]
    fn only_the_speakers_route_gets_a_send_to_the_pad() {
        if !isolated("LARP_TEST_PADSPEAKER_SENDS") {
            return;
        }
        // The title's own hash of a known group's name.
        assert_eq!(joaat(b"speech"), 0x09bb_f7c4);
        RING_ON.store(true, Ordering::Relaxed);
        READY.store(true, Ordering::Relaxed);
        let ids = |s: &[(u16, [f32; 16])]| s.iter().map(|s| s.0).collect::<Vec<_>>();
        // No pad: untouched.
        assert_eq!(ids(&sends_after(6, &[0, 126])), [0, 126]);
        CONNECTED.store(true, Ordering::Relaxed);
        // The front-end's own sounds and music stay as they are.
        assert_eq!(ids(&sends_after(2, &[0])), [0]);
        // The speaker's get one more, mono, as loud as on the main mix.
        let s = sends_after(6, &[0, 126]);
        assert_eq!(ids(&s), [0, 126, 125]);
        assert_eq!((s[2].1[0], s[2].1[1]), (0.4, 0.0));
        // Every send in use: left alone.
        assert_eq!(sends_after(6, &[0; SENDS]).len(), SENDS);
        // MOVE takes it off the main mix, not off the actuators.
        MOVE.store(true, Ordering::Relaxed);
        assert_eq!(ids(&sends_after(6, &[0, 126])), [125, 126]);
    }

    #[test]
    fn the_sender_plays_routes_and_sleeps() {
        use super::super::super::playstation::{
            BT_DUALSENSE, BT_DUALSENSE_SET, SPEAKER_ROUTE, Sony, Triggers,
            rumble_report_with_lightbar,
        };
        use std::os::windows::ffi::OsStrExt;
        if !isolated("LARP_TEST_PADSPEAKER_SENDER") {
            return;
        }
        fn wait(what: &str, mut done: impl FnMut() -> bool) {
            let start = Instant::now();
            while !done() {
                assert!(start.elapsed() < Duration::from_secs(10), "{what}");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        // A file in the pad's place; each report is written over the last.
        let file = std::env::temp_dir().join(format!("larp-padspeaker-{}", std::process::id()));
        let connect = |on: bool| {
            let path = on.then(|| file.as_os_str().encode_wide().collect::<Vec<u16>>());
            *BT_DUALSENSE.lock().unwrap() = path;
            BT_DUALSENSE_SET.notify_all();
        };
        let output = || {
            rumble_report_with_lightbar(Sony::DualSense, true, 0, 0, 0, Triggers::default(), None)
        };
        let quiet = output();
        *rings() = vec![VecDeque::new()];
        std::thread::spawn(|| sender::run(1.0));

        // Two connections: the second is the pad coming back mid-game.
        for _ in 0..2 {
            std::fs::write(&file, []).unwrap();
            assert!(!CONNECTED.load(Ordering::Relaxed));
            connect(true);
            wait("connected", || CONNECTED.load(Ordering::Relaxed));
            // Silence sends nothing.
            std::thread::sleep(PERIOD * 4);
            assert_eq!(std::fs::metadata(&file).unwrap().len(), 0);
            assert!(!SPEAKER_ROUTE.load(Ordering::Relaxed));

            let tone: Vec<f32> = (0..BACKLOG)
                .map(|i| (i as f32 * 0.06).sin() * 0.5)
                .collect();
            let mut sent = Vec::new();
            wait("a whole report", || {
                push(0, &tone);
                sent = std::fs::read(&file).unwrap_or_default();
                sent.len() == REPORT_BYTES && sent[543..] == crc32(&sent[..543]).to_le_bytes()
            });
            assert_eq!((sent[0], sent[140], sent[141]), (0x39, 0xd3, 200));
            assert!(sent[142..542].iter().any(|&b| b != 0));

            // The pad's ordinary report now sends the audio to its speaker.
            let routed = output();
            assert_eq!(routed[3], quiet[3] | 0xa0);
            assert_eq!(routed[4], quiet[4] | 0x80);
            assert_eq!((routed[8], routed[10], routed[40]), (0x64, 0x30, 0x02));
            assert_eq!(routed[74..78], crc32(&routed[..74]).to_le_bytes());

            connect(false);
            wait("asleep", || {
                !CONNECTED.load(Ordering::Relaxed) && !SPEAKER_ROUTE.load(Ordering::Relaxed)
            });
            assert_eq!(output(), quiet);
        }
        let _ = std::fs::remove_file(&file);
    }
}
