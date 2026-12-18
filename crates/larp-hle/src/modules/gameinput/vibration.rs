//! VIBRATION (`LARP_VIBRATION_*`, read at start): how strongly the pads
//! vibrate, and which situations make them vibrate at all.
//!
//! - **Vibration strength** (`LARP_VIBRATION_STRENGTH`) scales the grip
//!   motors of every pad (Xbox pads, PlayStation pads' motors and a
//!   DualSense's USB haptics): 0 to 100 %, in 1 % steps; 100 % (the
//!   default) is today's.
//! - **Trigger vibration strength** (`LARP_TRIGGER_VIBRATION_STRENGTH`)
//!   scales the trigger motors: an Xbox pad's impulse triggers
//!   (`crate::impulse`) and the trigger rumble a DualSense gets from the
//!   game's trigger levels. One row per kind of motor, because the trigger
//!   motors sit under the fingers and are felt quite apart from the grips.
//! - **Game rumble** (`LARP_VIBRATION_GAME`, on by default): the game's own
//!   rumble, everything its `SetRumble` asks for (grips and trigger levels)
//!   and a DualSense's haptic sounds. Off, only the vehicle feedback below
//!   is left.
//! - The vehicle feedback of the impulse triggers, one switch for each case
//!   `crate::impulse` tells apart: braking (the hum and ABS pulses),
//!   traction (wheel spin at launch and drifts), gear shifts, a damaged
//!   engine, crashes and landings (`LARP_VIBRATION_BRAKING`,
//!   `LARP_VIBRATION_TRACTION`, `LARP_VIBRATION_SHIFTS`,
//!   `LARP_VIBRATION_DAMAGE`, `LARP_VIBRATION_CRASHES`,
//!   `LARP_VIBRATION_LANDINGS`). All on by default.
//!
//! Each row is an environment variable (percentages as whole numbers, the
//! switches `0` / `1`), read once before the title runs — set them in the
//! launch script or the environment. The defaults are the behaviour without
//! them, and the title's own Vibration & Haptics Strength (0) still mutes
//! everything. Adaptive trigger resistance (DualSense trigger intensity,
//! `LARP_DS_TRIGGER_STRENGTH`) is not vibration and keeps its own setting.
//!
//! Ported from Darner (TrustNo1/Darner, GPL-3.0), where the rows live in
//! its F1 menu and `controls.ini`.

use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};

/// Today's strength.
pub(crate) const FULL: f32 = 100.0;

/// The two strengths' keys.
pub(crate) const STRENGTH_KEY: &str = "vibration_strength";
pub(crate) const TRIGGER_KEY: &str = "trigger_vibration_strength";

/// A situation that makes the pads vibrate, with its own switch.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Source {
    /// The game's own rumble (`SetRumble`) and a DualSense's haptic sounds.
    Game = 0,
    /// Impulse triggers: the braking hum and the ABS pulses (left trigger).
    Braking = 1,
    /// Impulse triggers: wheel spin at launch and drifts (right trigger).
    Traction = 2,
    /// Impulse triggers: a pulse at each upshift (right trigger).
    Shifts = 3,
    /// Impulse triggers: the shake of a damaged engine (right trigger).
    Damage = 4,
    /// Impulse triggers: a pulse on crashes, a sudden loss of speed (both).
    Crashes = 5,
    /// Impulse triggers: a pulse on landing after a jump (both).
    Landings = 6,
}

/// Every switch with its key, in the menu's order.
pub(crate) const SOURCES: [(Source, &str); 7] = [
    (Source::Game, "vibration_game"),
    (Source::Braking, "vibration_braking"),
    (Source::Traction, "vibration_traction"),
    (Source::Shifts, "vibration_shifts"),
    (Source::Damage, "vibration_damage"),
    (Source::Crashes, "vibration_crashes"),
    (Source::Landings, "vibration_landings"),
];

/// Every switch on: today's behaviour.
const ALL_ON: u8 = (1 << SOURCES.len()) - 1;

/// The strengths now, as `f32` bits of a percentage.
static STRENGTH: AtomicU32 = AtomicU32::new(0x42C8_0000); // 100.0
static TRIGGER: AtomicU32 = AtomicU32::new(0x42C8_0000);
/// The switches now, a bit per [`Source`].
static ON: AtomicU8 = AtomicU8::new(ALL_ON);

/// A strength as written (`60`, `60%`): a whole percent from 0 to 100; none
/// when it is not a number.
pub(crate) fn parse(text: &str) -> Option<f32> {
    let n = text
        .trim()
        .trim_end_matches('%')
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|n| n.is_finite())?;
    Some(n.clamp(0.0, FULL).round())
}

/// A switch as written: `1` / `on` / `true` or `0` / `off` / `false`.
pub(crate) fn parse_switch(text: &str) -> Option<bool> {
    match text.trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "true" | "yes" => Some(true),
        "0" | "off" | "false" | "no" => Some(false),
        _ => None,
    }
}

/// The environment variable of a key (`vibration_game` gives
/// `LARP_VIBRATION_GAME`).
pub(crate) fn env_key(key: &str) -> String {
    format!("LARP_{}", key.to_ascii_uppercase())
}

/// The grip motors' strength now (percent).
pub(crate) fn strength() -> f32 {
    f32::from_bits(STRENGTH.load(Ordering::Relaxed))
}

/// The trigger motors' strength now (percent).
pub(crate) fn trigger_strength() -> f32 {
    f32::from_bits(TRIGGER.load(Ordering::Relaxed))
}

/// Whether `source` may make the pads vibrate now.
pub(crate) fn on(source: Source) -> bool {
    ON.load(Ordering::Relaxed) & (1 << source as u8) != 0
}

/// Reads the `LARP_VIBRATION_*` environment (a key's variable via [`env_key`]):
/// an absent or bad one is the default. Called once before the title runs.
pub(crate) fn sync_from_env() {
    sync(|key| std::env::var(env_key(key)).ok());
}

/// Takes the values of `get` reads: an absent or bad one is the default.
pub(crate) fn sync(get: impl Fn(&str) -> Option<String>) {
    let (strength, trigger, on) = read(get);
    STRENGTH.store(strength.to_bits(), Ordering::Relaxed);
    TRIGGER.store(trigger.to_bits(), Ordering::Relaxed);
    ON.store(on, Ordering::Relaxed);
}

/// The strengths and the switches' bits the values (`get`) give.
fn read(get: impl Fn(&str) -> Option<String>) -> (f32, f32, u8) {
    let percent = |key| get(key).as_deref().and_then(parse).unwrap_or(FULL);
    let mut on = ALL_ON;
    for (source, key) in SOURCES {
        if get(key).as_deref().and_then(parse_switch) == Some(false) {
            on &= !(1 << source as u8);
        }
    }
    (percent(STRENGTH_KEY), percent(TRIGGER_KEY), on)
}

/// A motor level (0 to 1) at `percent`.
pub(crate) fn scaled(level: f32, percent: f32) -> f32 {
    if percent >= FULL {
        level
    } else {
        level * (percent.max(0.0) / FULL)
    }
}

/// What the game's `SetRumble` asked for (grips low and high, triggers left
/// and right, 0 to 1) as the pads get it: silent with Game rumble off, else
/// each kind of motor at its strength.
pub(crate) fn game_levels(levels: [f32; 4]) -> [f32; 4] {
    game_levels_at(levels, on(Source::Game), strength(), trigger_strength())
}

fn game_levels_at(
    [low, high, left, right]: [f32; 4],
    game: bool,
    grips: f32,
    triggers: f32,
) -> [f32; 4] {
    if !game {
        return [0.0; 4];
    }
    [
        scaled(low, grips),
        scaled(high, grips),
        scaled(left, triggers),
        scaled(right, triggers),
    ]
}

/// The gain on a DualSense's haptic sounds: none with Game rumble off, else
/// the grips' strength.
pub(crate) fn haptics_scale() -> f32 {
    if on(Source::Game) {
        scaled(1.0, strength())
    } else {
        0.0
    }
}

/// A trigger level of the vehicle feedback (0 to 1) as the trigger motor
/// gets it.
pub(crate) fn vehicle_trigger(level: f32) -> f32 {
    scaled(level, trigger_strength())
}

#[cfg(test)]
pub(crate) fn reset_for_test() {
    sync(|_| None);
}

/// The tests that change the live values hold this, as they share them.
#[cfg(test)]
pub(crate) static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strengths_parse_as_whole_percents_from_0_to_100() {
        assert_eq!(parse("60"), Some(60.0));
        assert_eq!(parse(" 75% "), Some(75.0));
        assert_eq!(parse("62.4"), Some(62.0));
        assert_eq!(parse("0"), Some(0.0));
        assert_eq!(parse("-5"), Some(0.0));
        assert_eq!(parse("250"), Some(FULL));
        assert_eq!(parse("loud"), None);
        assert_eq!(parse("NaN"), None);
    }

    #[test]
    fn switches_parse_the_usual_spellings() {
        assert_eq!(parse_switch("0"), Some(false));
        assert_eq!(parse_switch(" Off "), Some(false));
        assert_eq!(parse_switch("1"), Some(true));
        assert_eq!(parse_switch("on"), Some(true));
        assert_eq!(parse_switch("maybe"), None);
    }

    #[test]
    fn full_strength_leaves_a_level_alone_and_less_scales_it() {
        assert_eq!(scaled(0.7, FULL), 0.7);
        assert_eq!(scaled(1.0, 0.0), 0.0);
        assert!((scaled(1.0, 40.0) - 0.4).abs() < 1e-6);
        assert!((scaled(0.5, 50.0) - 0.25).abs() < 1e-6);
    }

    #[test]
    fn the_game_levels_scale_each_kind_of_motor_by_its_own_strength() {
        let asked = [1.0, 0.5, 0.8, 0.2];
        assert_eq!(
            game_levels_at(asked, true, FULL, FULL),
            asked,
            "defaults: as before"
        );
        let [low, high, left, right] = game_levels_at(asked, true, 50.0, 25.0);
        assert!(
            (low - 0.5).abs() < 1e-6 && (high - 0.25).abs() < 1e-6,
            "grips at 50%"
        );
        assert!(
            (left - 0.2).abs() < 1e-6 && (right - 0.05).abs() < 1e-6,
            "triggers at 25%"
        );
        assert_eq!(
            game_levels_at(asked, true, 0.0, FULL)[..2],
            [0.0, 0.0],
            "grips off, triggers kept"
        );
        assert_eq!(game_levels_at(asked, true, 0.0, FULL)[2..], [0.8, 0.2]);
        assert_eq!(
            game_levels_at(asked, false, FULL, FULL),
            [0.0; 4],
            "game rumble off"
        );
    }

    #[test]
    fn the_values_are_taken_and_a_bad_one_is_the_default() {
        let file = |k: &str| match k {
            STRENGTH_KEY => Some("40".to_owned()),
            TRIGGER_KEY => Some("strong".to_owned()),
            "vibration_shifts" => Some("0".to_owned()),
            "vibration_crashes" => Some("off".to_owned()),
            "vibration_game" => Some("what".to_owned()),
            _ => None,
        };
        let (strength, trigger, on) = read(file);
        assert_eq!((strength, trigger), (40.0, FULL));
        assert_eq!(
            on,
            ALL_ON & !(1 << Source::Shifts as u8) & !(1 << Source::Crashes as u8)
        );
        assert_eq!(read(|_| None), (FULL, FULL, ALL_ON));
    }

    #[test]
    fn every_switch_has_its_own_key_and_bit() {
        let mut bits = 0u8;
        for (source, key) in SOURCES {
            assert!(key.starts_with("vibration_"));
            assert_eq!(bits & (1 << source as u8), 0, "{key}: shared bit");
            bits |= 1 << source as u8;
        }
        assert_eq!(bits, ALL_ON);
    }

    #[test]
    fn the_environment_rows_reach_the_values() {
        let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(env_key("vibration_strength"), "LARP_VIBRATION_STRENGTH");
        // SAFETY: the rows are this test's alone under the lock.
        unsafe {
            std::env::set_var("LARP_VIBRATION_STRENGTH", "40");
            std::env::set_var("LARP_TRIGGER_VIBRATION_STRENGTH", "60%");
            std::env::set_var("LARP_VIBRATION_SHIFTS", "0");
        }
        sync_from_env();
        assert_eq!(strength(), 40.0);
        assert_eq!(trigger_strength(), 60.0);
        assert!(!on(Source::Shifts) && on(Source::Braking));
        // SAFETY: as above; the rows are removed again for the other tests.
        unsafe {
            std::env::remove_var("LARP_VIBRATION_STRENGTH");
            std::env::remove_var("LARP_TRIGGER_VIBRATION_STRENGTH");
            std::env::remove_var("LARP_VIBRATION_SHIFTS");
        }
        reset_for_test();
        assert_eq!((strength(), trigger_strength()), (FULL, FULL));
        assert!(on(Source::Shifts));
    }

    #[test]
    fn the_rows_scale_the_game_and_vehicle_levels() {
        let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_for_test();
        assert_eq!(game_levels([1.0; 4]), [1.0; 4]);
        assert_eq!(haptics_scale(), 1.0);
        sync(|key| match key {
            STRENGTH_KEY => Some("30".to_owned()),
            TRIGGER_KEY => Some("60".to_owned()),
            _ => None,
        });
        let got = game_levels([1.0; 4]);
        assert!(
            (got[0] - 0.3).abs() < 1e-6 && (got[3] - 0.6).abs() < 1e-6,
            "{got:?}"
        );
        assert!((haptics_scale() - 0.3).abs() < 1e-6);
        assert!((vehicle_trigger(0.5) - 0.3).abs() < 1e-6);
        sync(|key| match key {
            "vibration_game" => Some("0".to_owned()),
            STRENGTH_KEY => Some("30".to_owned()),
            TRIGGER_KEY => Some("60".to_owned()),
            _ => None,
        });
        assert!(!on(Source::Game) && on(Source::Braking));
        assert_eq!(game_levels([1.0; 4]), [0.0; 4]);
        assert_eq!(haptics_scale(), 0.0);
        assert!(
            (vehicle_trigger(0.5) - 0.3).abs() < 1e-6,
            "vehicle feedback is not the game's"
        );
        reset_for_test();
        assert!(on(Source::Game));
    }
}
