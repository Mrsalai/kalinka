//! Diagnostic (`LARP_MIXLOG=1`): logs every mix group's level every
//! second, to find which group carries the phone (ringtone, calls), the
//! way `PadHaptics` carries the pad's haptic sounds. Groups with no output
//! are marked: the PS5 build's pad-only groups have none on the Xbox build.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_GROUPS: usize = 256;
const WINDOW_MS: u64 = 1000;

static ON: AtomicBool = AtomicBool::new(false);
static PEAKS: [AtomicU32; MAX_GROUPS] = [const { AtomicU32::new(0) }; MAX_GROUPS];
static META: [AtomicU64; MAX_GROUPS] = [const { AtomicU64::new(0) }; MAX_GROUPS];
static WINDOW_START: AtomicU64 = AtomicU64::new(0);
static DUMPED: AtomicBool = AtomicBool::new(false);

/// Whether `LARP_MIXLOG=1` is set.
pub(super) fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

pub(super) fn init() {
    let on = std::env::var("LARP_MIXLOG").is_ok_and(|v| v.trim() == "1");
    ON.store(on, Ordering::Relaxed);
    if on {
        tracing::info!("mixlog: logging every mix group's level every second (LARP_MIXLOG)");
    }
}

/// Group 0 (Bed Channels)'s channels, each on its own.
const SUBS: usize = 16;
static LIVE_SUBS: [AtomicU32; SUBS] = [const { AtomicU32::new(0) }; SUBS];
static LIVE_PEAKS: [AtomicU32; MAX_GROUPS] = [const { AtomicU32::new(0) }; MAX_GROUPS];
static LIVE_START: AtomicU64 = AtomicU64::new(0);
const LIVE_MS: u64 = 50;
/// The live meter (`scripts/channel-meter.pyw`) listens here.
const LIVE_PORT: u16 = 47800;

/// Every group's peak over the last 50 ms to 127.0.0.1:47800 as one UDP
/// datagram: `MIX1`, the group count (u16), then that many f32 peaks, then
/// [`SUBS`] (u16) and group 0's channels' peaks.
fn live(index: usize, peak: f32, count: usize, now: u64) {
    static SOCKET: std::sync::OnceLock<Option<std::net::UdpSocket>> = std::sync::OnceLock::new();
    if peak > f32::from_bits(LIVE_PEAKS[index].load(Ordering::Relaxed)) {
        LIVE_PEAKS[index].store(peak.to_bits(), Ordering::Relaxed);
    }
    let start = LIVE_START.load(Ordering::Relaxed);
    if now.saturating_sub(start) < LIVE_MS {
        return;
    }
    LIVE_START.store(now, Ordering::Relaxed);
    let Some(socket) = SOCKET
        .get_or_init(|| {
            let s = std::net::UdpSocket::bind("127.0.0.1:0").ok()?;
            s.set_nonblocking(true).ok()?;
            Some(s)
        })
        .as_ref()
    else {
        return;
    };
    let mut packet = Vec::with_capacity(6 + count * 4);
    packet.extend_from_slice(b"MIX1");
    packet.extend_from_slice(&(count as u16).to_le_bytes());
    for p in LIVE_PEAKS.iter().take(count) {
        packet.extend_from_slice(&f32::from_bits(p.swap(0, Ordering::Relaxed)).to_le_bytes());
    }
    packet.extend_from_slice(&(SUBS as u16).to_le_bytes());
    for p in &LIVE_SUBS {
        packet.extend_from_slice(&f32::from_bits(p.swap(0, Ordering::Relaxed)).to_le_bytes());
    }
    // The ring (Bed minus its submixes), as the speaker takes it.
    packet.extend_from_slice(&1u16.to_le_bytes());
    let ring = super::padspeaker::RING_PEAK.swap(0, Ordering::Relaxed);
    packet.extend_from_slice(&f32::from_bits(ring).to_le_bytes());
    let _ = socket.send_to(&packet, ("127.0.0.1", LIVE_PORT));
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// On the title's mixer thread, in front of `group`'s output step.
///
/// # Safety
/// `base` is the mapped title image and `group` a live group.
pub(super) unsafe fn observe(base: usize, group: usize) {
    if !ON.load(Ordering::Relaxed) {
        return;
    }
    // SAFETY: as in `pad_haptics_group` and `take`.
    unsafe {
        let manager = std::ptr::read_volatile((base + super::MANAGER) as *const usize);
        if manager == 0 {
            return;
        }
        let count = std::ptr::read_volatile((manager + super::GROUP_COUNT) as *const u32) as usize;
        let groups = std::ptr::read_volatile((manager + super::GROUPS) as *const usize);
        if groups == 0 || group < groups || (group - groups) % super::GROUP_SIZE != 0 {
            return;
        }
        let index = (group - groups) / super::GROUP_SIZE;
        if index >= count.min(MAX_GROUPS) {
            return;
        }
        if !DUMPED.swap(true, Ordering::Relaxed) {
            let id_at = base + super::PAD_HAPTICS_ID;
            let near: Vec<u16> = (0..32)
                .map(|i| std::ptr::read_volatile((id_at - 32 + i * 2) as *const u16))
                .collect();
            tracing::info!(
                count,
                pad_haptics = std::ptr::read_volatile(id_at as *const u16),
                ?near,
                "mixlog: group ids around PadHaptics's (u16s from id-32 bytes)"
            );
        }
        let channels =
            std::ptr::read_volatile((group + super::GROUP_CHANNELS) as *const u32) as usize;
        let output = std::ptr::read_volatile((group + super::GROUP_OUTPUT) as *const usize);
        let sends = std::ptr::read_volatile((group + super::GROUP_SENDS) as *const u32);
        let buffers = (group + super::GROUP_BUFFERS) as *const *const f32;
        let mut peak = 0f32;
        for c in 0..channels.min(16) {
            let b = *buffers.add(c);
            if b.is_null() {
                continue;
            }
            let mut channel_peak = 0f32;
            for &s in std::slice::from_raw_parts(b, super::FRAME) {
                channel_peak = channel_peak.max(s.abs());
            }
            peak = peak.max(channel_peak);
            if index == 0
                && c < SUBS
                && channel_peak > f32::from_bits(LIVE_SUBS[c].load(Ordering::Relaxed))
            {
                LIVE_SUBS[c].store(channel_peak.to_bits(), Ordering::Relaxed);
            }
        }
        let prev = f32::from_bits(PEAKS[index].load(Ordering::Relaxed));
        if peak > prev {
            PEAKS[index].store(peak.to_bits(), Ordering::Relaxed);
        }
        let meta = (channels as u64 & 0xff)
            | (u64::from(sends & 0xff) << 8)
            | (u64::from(output == 0) << 16)
            | (1 << 17);
        META[index].store(meta, Ordering::Relaxed);
        let now = now_ms();
        live(index, peak, count.min(MAX_GROUPS), now);
        let start = WINDOW_START.load(Ordering::Relaxed);
        if start == 0 {
            WINDOW_START.store(now, Ordering::Relaxed);
            return;
        }
        if now.saturating_sub(start) < WINDOW_MS {
            return;
        }
        WINDOW_START.store(now, Ordering::Relaxed);
        let mut line = String::new();
        for i in 0..count.min(MAX_GROUPS) {
            let m = META[i].swap(0, Ordering::Relaxed);
            let p = f32::from_bits(PEAKS[i].swap(0, Ordering::Relaxed));
            if m == 0 || p < 1e-4 {
                continue;
            }
            let db = 20.0 * p.log10();
            let mark = if m & (1 << 16) != 0 { "NOOUT" } else { "out" };
            line.push_str(&format!(
                " g{i}:{db:.0}dB/{}ch/{}s/{mark}",
                m & 0xff,
                (m >> 8) & 0xff
            ));
        }
        let id = std::ptr::read_volatile((base + super::PAD_HAPTICS_ID) as *const u16);
        tracing::info!("mixlog: ph={id}{line}");
    }
}
