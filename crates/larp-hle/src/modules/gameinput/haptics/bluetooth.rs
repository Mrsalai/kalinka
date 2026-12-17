//! DualSense haptics over Bluetooth (`LARP_DS_BT_HAPTICS=1`, experimental).
//!
//! Windows has no audio endpoint for a DualSense on Bluetooth, so the USB
//! path in [`super`] (WASAPI, channels 3 and 4) cannot reach its actuators.
//! The pad takes the same voice-coil signal in HID output report `0x32`
//! instead: 32 stereo frames of signed 8-bit PCM at 3 kHz per report, one
//! report every 10.667 ms.
//!
//! The pad reader in [`super::super::playstation`] already owns the
//! Bluetooth HID handle and writes the `0x31` rumble, trigger and light bar
//! reports between input reports; it calls [`BtHaptics::poll`] there too, so
//! no other thread touches the handle. Each due report takes 512 frames
//! (10.667 ms at 48 kHz) of the `PadHaptics` ring and averages every 16 into
//! one 3 kHz frame.
//!
//! Report layout reverse-engineered by egormanga (SAxense, MPL-2.0) and
//! documented by Three-Dola in RenHDrum (MIT OR Apache-2.0,
//! <https://github.com/trzz1214/RenHDrum>, `src/dualsense/bt_haptics.rs` and
//! `docs/research/05-dualsense-audio-haptics.md`), as used by Longshot.
//! Written again here from that documentation; no code is copied.

#![cfg_attr(not(windows), allow(dead_code))]

use std::time::{Duration, Instant};

/// HID output report id and size (with the id, without the HID header byte).
pub(crate) const REPORT_ID: u8 = 0x32;
pub(crate) const REPORT_SIZE: usize = 142;
/// Stereo frames per report at 3 kHz.
pub(crate) const FRAMES: usize = 32;
/// 48 kHz frames averaged into one 3 kHz frame.
pub(crate) const DECIMATION: usize = 16;
/// 48 kHz frames each report consumes.
pub(crate) const BLOCK: usize = FRAMES * DECIMATION;
/// 32 frames at 3 kHz.
pub(crate) const PERIOD: Duration = Duration::from_nanos(1_000_000_000 * FRAMES as u64 / 3000);
/// Packet 0x11 byte 5: the pad's buffer target (SAxense's value).
const BUFFER_LENGTH: u8 = 0xFF;
/// Consecutive silent reports sent after the last signal (about 2 s), so the
/// actuators come to rest, before the reader stops writing them.
const IDLE_REPORTS: u32 = 188;
/// How far behind schedule the writer may fall before it skips ahead rather
/// than sending a burst of late reports.
const MAX_LAG: Duration = Duration::from_millis(50);

const PCM_OFFSET: usize = 13;
const CRC_OFFSET: usize = REPORT_SIZE - 4;

/// CRC-32 (IEEE) of a Sony Bluetooth output report, seeded with the `0xA2`
/// HID output header byte the report is sent behind.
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

/// One 3 kHz signed 8-bit sample from a 48 kHz block, after gain.
fn sample(block: &[[f32; 2]], side: usize, gain: f32) -> i8 {
    let sum: f32 = block.iter().map(|f| (f[side] * gain).clamp(-1.0, 1.0)).sum();
    let mean = sum / block.len().max(1) as f32;
    (mean * 127.0).round().clamp(-128.0, 127.0) as i8
}

/// Builds report `0x32` from 48 kHz frames. `frames` holds at most
/// [`BLOCK`] frames; missing ones are silence. Returns whether any sample is
/// nonzero.
pub(crate) fn build(
    seq: u8,
    counter: u8,
    frames: &[[f32; 2]],
    gain: f32,
    out: &mut [u8; REPORT_SIZE],
) -> bool {
    out.fill(0);
    out[0] = REPORT_ID;
    out[1] = (seq & 0x0F) << 4;
    out[2] = 0x11 | 0x80; // packet 0x11, sized
    out[3] = 7;
    out[4] = 0xFE; // microphone session closed
    out[9] = BUFFER_LENGTH;
    out[10] = counter;
    out[11] = 0x12 | 0x80; // packet 0x12, sized
    out[12] = (FRAMES * 2) as u8;
    let mut signal = false;
    for (i, block) in frames.chunks(DECIMATION).take(FRAMES).enumerate() {
        for side in 0..2 {
            let s = sample(block, side, gain);
            out[PCM_OFFSET + i * 2 + side] = s as u8;
            signal |= s != 0;
        }
    }
    let crc = crc32(&out[..CRC_OFFSET]);
    out[CRC_OFFSET..].copy_from_slice(&crc.to_le_bytes());
    signal
}

/// Per-pad state of the Bluetooth haptics stream, kept by its reader.
pub(crate) struct BtHaptics {
    seq: u8,
    counter: u8,
    next: Option<Instant>,
    idle: u32,
    frames: Box<[[f32; 2]; BLOCK]>,
}

impl Default for BtHaptics {
    fn default() -> Self {
        Self {
            seq: 0,
            counter: 0,
            next: None,
            idle: IDLE_REPORTS,
            frames: Box::new([[0.0; 2]; BLOCK]),
        }
    }
}

impl BtHaptics {
    /// When a report is due at `now`, fills `out` from `take` (which writes
    /// up to [`BLOCK`] frames and returns how many, with the gain to apply,
    /// or `None` while haptics are off) and returns `true` if it should be
    /// written. Silence keeps being sent for about 2 s after the last
    /// signal, then nothing until the next one.
    pub(crate) fn poll(
        &mut self,
        now: Instant,
        out: &mut [u8; REPORT_SIZE],
        take: impl FnOnce(&mut [[f32; 2]]) -> Option<(usize, f32)>,
    ) -> bool {
        let due = *self.next.get_or_insert(now);
        if now < due {
            return false;
        }
        self.next = Some(if now - due > MAX_LAG { now + PERIOD } else { due + PERIOD });
        let (got, gain) = take(&mut self.frames[..]).unwrap_or((0, 0.0));
        let got = got.min(BLOCK);
        let signal = build(self.seq, self.counter, &self.frames[..got], gain, out);
        if signal {
            self.idle = 0;
        } else if self.idle >= IDLE_REPORTS {
            return false;
        } else {
            self.idle += 1;
        }
        self.seq = (self.seq + 1) & 0x0F;
        self.counter = self.counter.wrapping_add(1);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_silent_report_has_the_known_layout_and_crc() {
        let mut out = [0u8; REPORT_SIZE];
        assert!(!build(0, 0, &[], 1.0, &mut out));
        assert_eq!(&out[..13], &[0x32, 0, 0x91, 7, 0xFE, 0, 0, 0, 0, 0xFF, 0, 0x92, 64]);
        assert!(out[13..CRC_OFFSET].iter().all(|&b| b == 0));
        // Same value as RenHDrum's `test_silent_report_matches_known_crc`.
        assert_eq!(u32::from_le_bytes(out[CRC_OFFSET..].try_into().unwrap()), 0x26E2_0C96);
    }

    #[test]
    fn pcm_is_the_block_mean_with_gain_and_clamped() {
        let mut frames = [[0.0f32; 2]; BLOCK];
        for (i, f) in frames.iter_mut().enumerate() {
            *f = [if i < DECIMATION { 0.5 } else { 0.0 }, -2.0];
        }
        let mut out = [0u8; REPORT_SIZE];
        assert!(build(3, 9, &frames, 1.5, &mut out));
        assert_eq!(out[1], 3 << 4);
        assert_eq!(out[10], 9);
        assert_eq!(out[PCM_OFFSET] as i8, (0.75f32 * 127.0).round() as i8);
        assert_eq!(out[PCM_OFFSET + 1] as i8, -127);
        assert_eq!(out[PCM_OFFSET + 2] as i8, 0);
        let crc = crc32(&out[..CRC_OFFSET]);
        assert_eq!(&out[CRC_OFFSET..], &crc.to_le_bytes());
    }

    #[test]
    fn reports_are_paced_counted_and_stop_after_silence() {
        let start = Instant::now();
        let mut bt = BtHaptics::default();
        let mut out = [0u8; REPORT_SIZE];
        // Idle from the start: nothing is sent, though the clock advances.
        assert!(!bt.poll(start, &mut out, |_| Some((0, 1.0))));
        // A signal: sent, and not again before the period has passed.
        let loud = |f: &mut [[f32; 2]]| {
            f.fill([0.5, 0.5]);
            Some((f.len(), 1.0))
        };
        let t = start + PERIOD;
        assert!(bt.poll(t, &mut out, loud));
        assert_eq!(out[1], 0);
        assert!(!bt.poll(t + PERIOD / 2, &mut out, loud));
        let mut t = t + PERIOD;
        assert!(bt.poll(t, &mut out, loud));
        assert_eq!((out[1], out[10]), (1 << 4, 1));
        // Silence keeps going out for IDLE_REPORTS reports, then stops.
        for _ in 0..IDLE_REPORTS {
            t += PERIOD;
            assert!(bt.poll(t, &mut out, |_| None));
        }
        t += PERIOD;
        assert!(!bt.poll(t, &mut out, |_| None));
    }

    #[test]
    fn a_late_reader_skips_ahead_instead_of_bursting() {
        let start = Instant::now();
        let mut bt = BtHaptics::default();
        let mut out = [0u8; REPORT_SIZE];
        let loud = |f: &mut [[f32; 2]]| {
            f.fill([0.5, 0.5]);
            Some((f.len(), 1.0))
        };
        assert!(bt.poll(start, &mut out, loud));
        let late = start + Duration::from_millis(200);
        assert!(bt.poll(late, &mut out, loud));
        assert!(!bt.poll(late + Duration::from_millis(1), &mut out, loud));
        assert_eq!(bt.next, Some(late + PERIOD));
    }
}
