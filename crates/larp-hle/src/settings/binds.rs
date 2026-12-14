//! The rows of the new look's "Key bindings" tab, shown only with native
//! input on: the lines of `native-bindings.ini` (beside `settings.ini`).
//! The file is rewritten line by line, its comments kept, and native input
//! reads it again once changed. The file as it was before the menu first
//! changed it is kept beside it (`.default`), which is what a reset goes
//! back to.

use std::path::{Path, PathBuf};

/// A row: the lines of the bindings file that are one thing to the player
/// (the same action on foot, in a car, in a boat).
#[derive(Clone)]
pub(super) struct Bind {
    /// The lines' names (`RB`, `INPUT_DIVE`, `Axis INPUT_...`), all given the
    /// same key; the first is the one shown.
    pub(super) lines: Vec<String>,
    pub(super) label: String,
    pub(super) section: &'static str,
    /// Which key of an `Axis` line (0 plus, 1 minus); none for other lines.
    pub(super) axis: Option<usize>,
    /// The keys as written, "none" left out.
    pub(super) keys: Vec<String>,
}

/// The classic PC control groups, in their order.
pub(super) const SECTIONS: [&str; 8] = [
    "General",
    "Movement",
    "Combat",
    "Vehicle general",
    "Cars / bikes / boats",
    "Aircraft",
    "Parachute",
    "Cellphone",
];
const GENERAL: &str = SECTIONS[0];
const MOVE: &str = SECTIONS[1];
const COMBAT: &str = SECTIONS[2];
const VEHICLE: &str = SECTIONS[3];
const CAR: &str = SECTIONS[4];
const AIR: &str = SECTIONS[5];
const CHUTE: &str = SECTIONS[6];
const PHONE: &str = SECTIONS[7];

/// The rows the menu knows, in the order shown: label, group, which key of an
/// `Axis` line (0 plus, 1 minus), and the lines that are the one row.
const ROWS: &[(&str, &str, Option<usize>, &[&str])] = &[
    ("Pause", GENERAL, None, &["Menu"]),
    ("First / Third person", GENERAL, None, &["CameraView"]),
    ("Cinematic camera  (in camera menu)", GENERAL, None, &["INPUT_CINEMATIC_CAM"]),
    ("Focus", GENERAL, None, &["INPUT_FOCUS_CAM", "INPUT_FOCUS_CAM_HOLD", "INPUT_INTERACT_LOCKON"]),
    ("Special ability", GENERAL, None, &["INPUT_SPECIAL_ABILITY"]),
    ("Character selector  (hold)", GENERAL, None, &["INPUT_SHOW_SWITCH_CHARACTER"]),
    ("Radio on foot  (hold)", GENERAL, None, &["INPUT_PLAYER_MENU"]),
    ("Radio on / off  (on foot)", GENERAL, None, &["INPUT_ON_FOOT_RADIO_ON_OFF"]),
    ("Radio volume down  (in radio menu)", GENERAL, None, &["INPUT_HUD_QUICK_SELECT_AUDIO_VOLUME_DECREASE"]),
    ("Radio volume up  (in radio menu)", GENERAL, None, &["INPUT_HUD_QUICK_SELECT_AUDIO_VOLUME_INCREASE"]),
    ("Radio tab left  (in radio menu)", GENERAL, None, &["INPUT_HUD_QUICK_SELECT_AUDIO_SELECTION_PREV"]),
    ("Radio tab right  (in radio menu)", GENERAL, None, &["INPUT_HUD_QUICK_SELECT_AUDIO_SELECTION_NEXT"]),
    ("Next character  (in selector)", GENERAL, None, &["INPUT_SCRIPT_RB", "INPUT_SWITCH_CHARACTER"]),
    ("Map", GENERAL, None, &["View"]),
    ("Minimap  (hold for camera menu)", GENERAL, None, &["DpadDown"]),
    ("Context action / Interact", GENERAL, None, &["INPUT_CONTEXT", "INPUT_LOOT", "INPUT_LOOT2", "INPUT_CONTEXT_Y", "INPUT_INTERACT_LOCKON_Y", "INPUT_INTERACT_LOCKON_ROB", "INPUT_SHOP_BUY", "INPUT_MINIGAME_ACTION", "INPUT_SCRIPT_RDOWN"]),
    ("Menu select", GENERAL, None, &["INPUT_FRONTEND_ACCEPT", "INPUT_CURSOR_ACCEPT"]),
    ("Menu back", GENERAL, None, &["INPUT_FRONTEND_CANCEL", "INPUT_CURSOR_CANCEL", "INPUT_GAME_MENU_CANCEL"]),
    ("Menu tab left", GENERAL, None, &["INPUT_FRONTEND_LB", "INPUT_GAME_MENU_TAB_LEFT", "INPUT_GAME_MENU_TAB_LEFT_ALT"]),
    ("Menu tab right", GENERAL, None, &["INPUT_FRONTEND_RB", "INPUT_GAME_MENU_TAB_RIGHT", "INPUT_GAME_MENU_TAB_RIGHT_ALT"]),
    ("Move forward", MOVE, None, &["MoveUp"]),
    ("Move back", MOVE, None, &["MoveDown"]),
    ("Move left", MOVE, None, &["MoveLeft"]),
    ("Move right", MOVE, None, &["MoveRight"]),
    ("Sprint", MOVE, None, &["LS"]),
    ("Jump", MOVE, None, &["A"]),
    ("Enter / Exit vehicle", MOVE, None, &["Y"]),
    ("Crouch / Stealth", MOVE, None, &["B", "INPUT_DUCK"]),
    ("Look behind", MOVE, None, &["RS"]),
    ("Dive", MOVE, None, &["INPUT_DIVE"]),
    ("Aim", COMBAT, None, &["LT"]),
    ("Close aim", COMBAT, None, &["INPUT_ACCURATE_AIM"]),
    ("Take cover", COMBAT, None, &["RB"]),
    ("Throw grenade", COMBAT, None, &["INPUT_QUICK_THROW_AIM"]),
    ("Detonate", COMBAT, None, &["INPUT_DETONATE"]),
    ("Reload", COMBAT, None, &["X", "INPUT_RELOAD"]),
    ("Attack", COMBAT, None, &["INPUT_MELEE_ATTACK_LIGHT", "INPUT_MELEE_ATTACK", "INPUT_MELEE_ATTACK_COMBO", "INPUT_MELEE_GRAPPLE_ATTACK_LIGHT", "INPUT_MELEE_GRAPPLE_ATTACK", "INPUT_MELEE_ATTACK_HEAVY", "INPUT_MELEE_GRAPPLE_ATTACK_HEAVY", "INPUT_MELEE_GRAPPLE_ATTACK_HOLD_ON"]),
    ("Kick door open", COMBAT, None, &["INPUT_MELEE_ATTACK_HOLD_ON"]),
    ("Grab", COMBAT, None, &["INPUT_MELEE_GRAPPLE", "INPUT_MELEE_GRAPPLE_HOLD_ON", "INPUT_MELEE_GRAPPLE_AUTO_GRAB", "INPUT_MELEE_GRAPPLE_RELEASE"]),
    ("Block / Dodge", COMBAT, None, &["INPUT_MELEE_BLOCK", "INPUT_MELEE_COUNTER"]),
    ("Fire weapon", COMBAT, None, &["RT"]),
    ("Switch shoulder", COMBAT, None, &["INPUT_SWITCH_SHOULDER"]),
    ("Scope zoom in", COMBAT, None, &["INPUT_SNIPER_ZOOM_IN_SECONDARY"]),
    ("Scope zoom out", COMBAT, None, &["INPUT_SNIPER_ZOOM_OUT_SECONDARY"]),
    ("Flashlight  (while aiming)", COMBAT, None, &["INPUT_WEAPON_SPECIAL"]),
    ("Tag target  (binoculars)", COMBAT, None, &["INPUT_TAG_TARGET"]),
    ("Weapon wheel", COMBAT, None, &["LB"]),
    ("Weapon wheel tab", COMBAT, None, &["INPUT_HUD_QUICK_SELECT_NEXT_WHEEL"]),
    ("Swap items in hands", COMBAT, None, &["INPUT_ITEM_HAND_SWAP"]),
    ("Vehicle settings", VEHICLE, None, &["INPUT_VEH_OPEN_VEHICLE_MENU"]),
    ("Headlights", VEHICLE, None, &["INPUT_VEH_HEADLIGHT_NEXT"]),
    ("Hook / unhook trailer", VEHICLE, None, &["INPUT_VEH_TOGGLE_HOOK_ATTACH"]),
    ("Arm up", VEHICLE, Some(1), &["Axis INPUT_VEH_ARTICULATED_ARM_MOVE_UD"]),
    ("Arm down", VEHICLE, Some(0), &["Axis INPUT_VEH_ARTICULATED_ARM_MOVE_UD"]),
    ("Claw", VEHICLE, None, &["INPUT_VEH_ARTICULATED_ARM_ATTACHMENT"]),
    ("Accelerate", CAR, None, &["INPUT_VEH_ACCELERATE", "INPUT_VEH_CAR_ACCELERATE", "INPUT_VEH_BOAT_ACCELERATE", "INPUT_VEH_OAR_DRIVEN_BOAT_ACCELERATE", "INPUT_VEH_UNDOCK_FROM_ACCELERATE"]),
    ("Brake / Reverse", CAR, None, &["INPUT_VEH_BRAKE", "INPUT_VEH_CAR_BRAKE", "INPUT_VEH_BOAT_BRAKE", "INPUT_VEH_UNDOCK_FROM_REVERSE"]),
    ("Lean forward", CAR, Some(1), &["Axis INPUT_VEH_MOVE_UD"]),
    ("Lean back", CAR, Some(0), &["Axis INPUT_VEH_MOVE_UD"]),
    ("Fire drive-by weapon", CAR, None, &["INPUT_VEH_ATTACK", "INPUT_VEH_CAR_ATTACK", "INPUT_VEH_BOAT_ATTACK"]),
    ("Handbrake", CAR, None, &["INPUT_VEH_HANDBRAKE", "INPUT_VEH_HANDBRAKE_ALT"]),
    ("Horn", CAR, None, &["INPUT_VEH_HORN"]),
    ("Bicycle sprint", CAR, None, &["INPUT_VEH_PUSHBIKE_SPRINT", "INPUT_VEH_PUSHBIKE_SPRINT_ALT"]),
    ("Bicycle brake", CAR, None, &["INPUT_VEH_PUSHBIKE_FRONT_BRAKE", "INPUT_VEH_PUSHBIKE_REAR_BRAKE"]),
    ("Bicycle pedal", CAR, None, &["INPUT_VEH_PUSHBIKE_PEDAL", "INPUT_VEH_PUSHBIKE_PEDAL_ALT"]),
    ("Bicycle bunny hop", CAR, None, &["INPUT_VEH_PUSHBIKE_JUMP"]),
    ("Bicycle bell", CAR, None, &["INPUT_VEH_PUSHBIKE_BELL"]),
    ("Throttle up", AIR, None, &["INPUT_VEH_FLY_THROTTLE_UP", "INPUT_VEH_PLANE_THROTTLE_UP"]),
    ("Throttle down", AIR, None, &["INPUT_VEH_FLY_THROTTLE_DOWN", "INPUT_VEH_PLANE_THROTTLE_DOWN"]),
    ("Yaw left", AIR, None, &["INPUT_VEH_FLY_YAW_LEFT", "INPUT_VEH_PLANE_YAW_LEFT"]),
    ("Yaw right", AIR, None, &["INPUT_VEH_FLY_YAW_RIGHT", "INPUT_VEH_PLANE_YAW_RIGHT"]),
    ("Roll left", AIR, Some(1), &["Axis INPUT_VEH_FLY_ROLL_LR", "Axis INPUT_VEH_FLY_ROLL_LEFT_ONLY", "Axis INPUT_VEH_FLY_ROLL_RIGHT_ONLY", "Axis INPUT_VEH_PLANE_ROLL_LR", "Axis INPUT_VEH_PLANE_ROLL_LEFT_ONLY", "Axis INPUT_VEH_PLANE_ROLL_RIGHT_ONLY"]),
    ("Roll right", AIR, Some(0), &["Axis INPUT_VEH_FLY_ROLL_LR", "Axis INPUT_VEH_FLY_ROLL_LEFT_ONLY", "Axis INPUT_VEH_FLY_ROLL_RIGHT_ONLY", "Axis INPUT_VEH_PLANE_ROLL_LR", "Axis INPUT_VEH_PLANE_ROLL_LEFT_ONLY", "Axis INPUT_VEH_PLANE_ROLL_RIGHT_ONLY"]),
    ("Pitch forward", AIR, Some(1), &["Axis INPUT_VEH_FLY_PITCH_UD", "Axis INPUT_VEH_FLY_PITCH_UP_ONLY", "Axis INPUT_VEH_FLY_PITCH_DOWN_ONLY", "Axis INPUT_VEH_PLANE_PITCH_UD", "Axis INPUT_VEH_PLANE_PITCH_UP_ONLY", "Axis INPUT_VEH_PLANE_PITCH_DOWN_ONLY"]),
    ("Pitch back", AIR, Some(0), &["Axis INPUT_VEH_FLY_PITCH_UD", "Axis INPUT_VEH_FLY_PITCH_UP_ONLY", "Axis INPUT_VEH_FLY_PITCH_DOWN_ONLY", "Axis INPUT_VEH_PLANE_PITCH_UD", "Axis INPUT_VEH_PLANE_PITCH_UP_ONLY", "Axis INPUT_VEH_PLANE_PITCH_DOWN_ONLY"]),
    ("Fire", AIR, None, &["INPUT_VEH_FLY_ATTACK", "INPUT_VEH_PLANE_ATTACK"]),
    ("Open parachute", CHUTE, None, &["INPUT_PARACHUTE_DEPLOY"]),
    ("Detach", CHUTE, None, &["INPUT_PARACHUTE_DETACH"]),
    ("Brake left", CHUTE, None, &["INPUT_PARACHUTE_BRAKE_LEFT"]),
    ("Brake right", CHUTE, None, &["INPUT_PARACHUTE_BRAKE_RIGHT"]),
    ("Smoke", CHUTE, None, &["INPUT_PARACHUTE_SMOKE"]),
    ("Use phone", PHONE, None, &["INPUT_PHONE"]),
    ("Hang up / refuse call", PHONE, None, &["INPUT_PHONE_NOTIFICATION_REJECT"]),
    ("Phone up", PHONE, None, &["DpadUp"]),
    ("Phone down / TV volume down", PHONE, None, &["INPUT_GAME_MENU_DOWN"]),
    ("Phone left", PHONE, None, &["DpadLeft"]),
    ("Phone right", PHONE, None, &["DpadRight"]),
];

/// Lines with no row: the mouse wheel cycles the weapon wheel's slice and
/// steps through the phone.
const HIDDEN: [&str; 4] = [
    "INPUT_HUD_QUICK_SELECT_NEXT_ITEM",
    "INPUT_HUD_QUICK_SELECT_PREV_ITEM",
    "INPUT_GAME_MENU_LEFT",
    "INPUT_GAME_MENU_RIGHT",
];

/// Esc always pauses (native input adds it to the `Menu` button), so the
/// "Pause" row neither shows it nor keeps it.
fn without_fixed_keys(line: &str, keys: &mut Vec<String>) {
    if line.eq_ignore_ascii_case("Menu") {
        keys.retain(|k| !k.eq_ignore_ascii_case("Esc"));
    }
}

/// The bindings file native input reads, when it is on.
pub(super) fn native_file() -> Option<PathBuf> {
    if !crate::native::enabled() {
        return None;
    }
    Some(crate::native::bindings_file())
}

fn backup(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".default");
    PathBuf::from(name)
}

/// A line's name and value, without its comment.
fn parts(line: &str) -> Option<(&str, &str)> {
    let (name, value) = line.split(['#', ';']).next()?.split_once('=')?;
    Some((name.trim(), value.trim()))
}

/// A value as its keys, whether it says "none", and its `@ anchor`.
fn value_parts(value: &str) -> (Vec<String>, bool, Option<&str>) {
    let (keys, anchor) = match value.split_once('@') {
        Some((k, a)) => (k, Some(a.trim())),
        None => (value, None),
    };
    let all: Vec<&str> = keys.split(',').map(str::trim).filter(|k| !k.is_empty()).collect();
    let none = all.iter().any(|k| k.eq_ignore_ascii_case("none"));
    let keys = all.iter().filter(|k| !k.eq_ignore_ascii_case("none")).map(|k| (*k).to_owned()).collect();
    (keys, none, anchor)
}

/// "VEH_CAR_ACCELERATE" as "Car accelerate".
fn words(action: &str) -> String {
    let rest = action.strip_prefix("INPUT_").unwrap_or(action);
    let rest = rest.strip_prefix("VEH_").unwrap_or(rest);
    let mut text = rest.replace('_', " ").to_lowercase();
    for (from, to) in [(" ud", " up / down"), (" lr", " left / right"), (" alt", " (second)"), ("hud ", "")] {
        text = text.replace(from, to);
    }
    let mut chars = text.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

fn section_of(action: &str) -> &'static str {
    let a = action.to_ascii_uppercase();
    let has = |words: &[&str]| words.iter().any(|w| a.contains(w));
    if has(&["FRONTEND_", "CURSOR_"]) {
        GENERAL
    } else if has(&["PARACHUTE"]) {
        CHUTE
    } else if has(&["DIVE", "SWIM"]) {
        MOVE
    } else if has(&["PUSHBIKE"]) {
        CAR
    } else if has(&["VEH_FLY", "VEH_PLANE"]) {
        AIR
    } else if has(&["VEH_"]) {
        CAR
    } else if has(&["PHONE"]) {
        PHONE
    } else if has(&["WEAPON", "QUICK_SELECT", "ATTACK", "AIM", "MELEE", "RELOAD", "SNIPER"]) {
        COMBAT
    } else {
        GENERAL
    }
}

/// The rows of a bindings file.
fn parse(text: &str) -> Vec<Bind> {
    let find = |text: &str, name: &str| {
        text.lines().filter_map(parts).find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(n, v)| (n.to_owned(), v.to_owned()))
    };
    let row = |label: &str, section, axis: Option<usize>, names: &[&str]| {
        let found: Vec<(String, String)> = names.iter().filter_map(|n| find(text, n)).collect();
        let (name, value) = found.first()?;
        let (mut keys, _, _) = value_parts(value);
        without_fixed_keys(name, &mut keys);
        let keys = match axis {
            Some(n) => keys.get(n).cloned().into_iter().collect(),
            None => keys,
        };
        let lines = found.into_iter().map(|f| f.0).collect();
        Some(Bind { lines, label: label.to_owned(), section, axis, keys })
    };
    let mut out: Vec<Bind> = ROWS.iter().filter_map(|&(label, section, axis, names)| row(label, section, axis, names)).collect();
    // A line the tables do not know still gets a row of its own.
    let known = |name: &str| ROWS.iter().flat_map(|r| r.3).chain(&HIDDEN).any(|n| n.eq_ignore_ascii_case(name));
    for (name, _) in text.lines().filter_map(parts) {
        let upper = name.to_ascii_uppercase();
        // "= none" alone only keeps the pad's keys off an action: nothing to show.
        let unbound = find(text, name).is_some_and(|(_, v)| value_parts(&v).0.is_empty());
        if known(name) || unbound || upper.contains("INPUT_0X") {
            continue;
        }
        if let Some(action) = upper.strip_prefix("AXIS ") {
            let action = action.trim();
            for (n, sign) in [(0, "+"), (1, "-")] {
                out.extend(row(&format!("{} ({sign})", words(action)), section_of(action), Some(n), &[name]));
            }
        } else if upper.starts_with("INPUT_") {
            out.extend(row(&words(&upper), section_of(&upper), None, &[name]));
        }
    }
    out.sort_by_key(|b| SECTIONS.iter().position(|s| *s == b.section));
    out
}

/// The rows as they stand; none with native input off.
pub(super) fn rows() -> Vec<Bind> {
    native_file().and_then(|_| crate::native::bindings_text()).map(|text| parse(&text)).unwrap_or_default()
}

/// The name the bindings file gives a virtual key (as `apps/larp` reads it).
pub(super) fn key_name(vk: u8) -> String {
    let name = match vk {
        0x01 => "Mouse1",
        0x02 => "Mouse2",
        0x04 => "Mouse3",
        0x05 => "Mouse4",
        0x06 => "Mouse5",
        0x08 => "Backspace",
        0x09 => "Tab",
        0x0D => "Enter",
        0x10 | 0xA0 | 0xA1 => "Shift",
        0x11 | 0xA2 | 0xA3 => "Ctrl",
        0x12 | 0xA4 | 0xA5 => "Alt",
        0x1B => "Esc",
        0x20 => "Space",
        0x25 => "Left",
        0x26 => "Up",
        0x27 => "Right",
        0x28 => "Down",
        b'0'..=b'9' | b'A'..=b'Z' => return char::from(vk).to_string(),
        0x60..=0x69 => return format!("Numpad{}", vk - 0x60),
        _ => return format!("0x{vk:02X}"),
    };
    name.to_owned()
}

/// What a key cap shows for a key as the file names it.
pub(super) fn cap_text(key: &str) -> String {
    let upper = key.trim().to_ascii_uppercase();
    let shown = match upper.as_str() {
        "MOUSE1" => "LMB",
        "MOUSE2" => "RMB",
        "MOUSE3" => "MMB",
        "MOUSE4" => "Mouse 4",
        "MOUSE5" => "Mouse 5",
        "WHEELUP" => "Wheel \u{2191}",
        "WHEELDOWN" => "Wheel \u{2193}",
        "UP" => "\u{2191}",
        "DOWN" => "\u{2193}",
        "LEFT" => "\u{2190}",
        "RIGHT" => "\u{2192}",
        "ESC" => "Esc",
        _ => "",
    };
    if !shown.is_empty() {
        return shown.to_owned();
    }
    if let Some(n) = upper.strip_prefix("NUMPAD") {
        return format!("Num {n}");
    }
    if let Some(vk) = upper.strip_prefix("0X").and_then(|h| u8::from_str_radix(h, 16).ok()) {
        let mark = match vk {
            0x14 => "Caps",
            0x21 => "PgUp",
            0x22 => "PgDn",
            0x23 => "End",
            0x24 => "Home",
            0x2D => "Ins",
            0x2E => "Del",
            0x70..=0x7B => return format!("F{}", vk - 0x6F),
            0xBA => ";",
            0xBB => "=",
            0xBC => ",",
            0xBD => "-",
            0xBE => ".",
            0xBF => "/",
            0xC0 => "`",
            0xDB => "[",
            0xDC => "\\",
            0xDD => "]",
            0xDE => "'",
            _ => return key.to_owned(),
        };
        return mark.to_owned();
    }
    key.to_owned()
}

/// The value of the line named `line` once `key` is its first key (`None`:
/// unbound).
fn new_value(value: &str, line: &str, axis: Option<usize>, key: Option<&str>) -> String {
    let (mut keys, mut none, anchor) = value_parts(value);
    without_fixed_keys(line, &mut keys);
    if let Some(n) = axis {
        if let (Some(key), Some(at)) = (key, keys.get_mut(n)) {
            *at = key.to_owned();
        }
    } else {
        // An action's own line keeps only its new key, off its button's
        // ("none"); in the menus it stays on the button's too.
        let action = line.to_ascii_uppercase();
        let menus = ["INPUT_FRONTEND_", "INPUT_CURSOR_", "INPUT_GAME_MENU_"].iter().any(|m| action.starts_with(m));
        match key {
            Some(key) if action.starts_with("INPUT_") && !menus => {
                keys = vec![key.to_owned()];
                none = true;
            }
            // A button keeps its other keys (A: Space, and Enter for menus).
            Some(key) => {
                keys.retain(|k| !k.eq_ignore_ascii_case(key));
                if keys.is_empty() {
                    keys.push(key.to_owned());
                } else {
                    keys[0] = key.to_owned();
                }
            }
            None => {
                keys.clear();
                none = action.starts_with("INPUT_") && !menus;
            }
        }
    }
    let mut all = if none { vec!["none".to_owned()] } else { Vec::new() };
    all.extend(keys);
    let mut out = all.join(", ");
    if let Some(a) = anchor {
        out.push_str(" @ ");
        out.push_str(a);
    }
    out
}

/// A line's comment (`;` or `#` as `parts` reads them), with the blanks
/// before it; empty when there is none.
fn comment_of(line: &str) -> &str {
    match line.find(['#', ';']) {
        Some(at) => &line[line[..at].trim_end().len()..],
        None => "",
    }
}

/// `text` with the value of the line named `name` replaced.
fn with_value(text: &str, name: &str, value: &str) -> String {
    let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out: Vec<String> = text
        .lines()
        .map(|line| match parts(line) {
            Some((n, _)) if n.eq_ignore_ascii_case(name) => format!("{n} = {value}{}", comment_of(line)),
            _ => line.to_owned(),
        })
        .collect();
    out.push(String::new());
    out.join(end)
}

/// Rewrites each line of `row` in the file with `value_of` its name and
/// present value.
fn rewrite(path: &Path, row: &Bind, value_of: impl Fn(&str, &str) -> Option<String>) -> Result<(), String> {
    let before = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    if !backup(path).exists() {
        super::save(&backup(path), None, &before).map_err(|e| e.to_string())?;
    }
    let mut text = before.clone();
    for line in &row.lines {
        let old = text.lines().filter_map(parts).find(|(n, _)| n.eq_ignore_ascii_case(line)).map(|(_, v)| v.to_owned());
        if let Some(value) = old.and_then(|old| value_of(line, &old)) {
            text = with_value(&text, line, &value);
        }
    }
    // Not saved if the file changed since it was read (a hand edit or the launcher meanwhile).
    super::save(path, Some(&before), &text).map_err(|e| e.to_string())
}

/// The row the menu began waiting a key for: its lines and axis, to know it
/// again when the key comes (the file may have been edited by hand meanwhile,
/// and the waiting row is only an index into the rows read then).
static WAITING_ROW: std::sync::Mutex<Option<(Vec<String>, Option<usize>)>> = std::sync::Mutex::new(None);

/// Notes `row` as the one a key is being waited for.
pub(super) fn expect_key_for(row: &Bind) {
    if let Ok(mut w) = WAITING_ROW.lock() {
        *w = Some((row.lines.clone(), row.axis));
    }
}

/// Whether `row` is the one noted by `expect_key_for` (any row, when none
/// was noted).
fn is_expected(expected: Option<&(Vec<String>, Option<usize>)>, row: &Bind) -> bool {
    expected.is_none_or(|(lines, axis)| *lines == row.lines && *axis == row.axis)
}

/// What the menu says after `row` was given the key `vk` (`None`: unbound).
pub(super) fn bind(row: &Bind, vk: Option<u8>) -> String {
    let Some(path) = native_file() else { return String::new() };
    let expected = WAITING_ROW.lock().ok().and_then(|mut w| w.take());
    if !is_expected(expected.as_ref(), row) {
        return "The bindings file changed; nothing was saved.".to_owned();
    }
    // Movement needs all four keys, and an axis both of its own.
    if vk.is_none() && (row.lines.iter().any(|l| l.starts_with("Move")) || row.axis.is_some()) {
        return format!("{} needs a key.", row.label);
    }
    let key = vk.map(key_name);
    if let Err(e) = rewrite(&path, row, |line, old| Some(new_value(old, line, row.axis, key.as_deref()))) {
        return format!("Not saved: {e}");
    }
    let Some(vk) = vk else { return format!("{}: unbound.", row.label) };
    let name = key_name(vk);
    println!("settings       menu: {} -> {name}", row.lines.join(", "));
    let others: Vec<String> = rows()
        .into_iter()
        .filter(|b| (b.lines != row.lines || b.axis != row.axis) && b.keys.iter().any(|k| k.eq_ignore_ascii_case(&name)))
        .map(|b| b.label)
        .collect();
    let mut said = format!("{}: {}.", row.label, cap_text(&name));
    if !others.is_empty() {
        let more = others.len().saturating_sub(3);
        said.push_str(&format!(" Also used by: {}", others[..others.len().min(3)].join(", ")));
        if more > 0 {
            said.push_str(&format!(" and {more} more"));
        }
    }
    said
}

/// `row` back to what its line was before the menu changed the file.
pub(super) fn reset(row: &Bind) -> Option<String> {
    let path = native_file()?;
    let text = std::fs::read_to_string(backup(&path)).ok()?;
    let default = |line: &str, _: &str| {
        text.lines().filter_map(parts).find(|(n, _)| n.eq_ignore_ascii_case(line)).map(|(_, v)| v.to_owned())
    };
    Some(match rewrite(&path, row, default) {
        Ok(()) => format!("{}: back to its default.", row.label),
        Err(e) => format!("Not saved: {e}"),
    })
}

/// Every line back to the file as it was before the menu changed it.
pub(super) fn reset_all() -> Option<String> {
    let path = native_file()?;
    let text = std::fs::read_to_string(backup(&path)).ok()?;
    // An empty or damaged backup would leave no bindings at all.
    if parse(&text).is_empty() {
        tracing::warn!(path = %backup(&path).display(), "native input: no bindings in the backup; not reset");
        return None;
    }
    let previous = super::read_settings(&path).ok()?;
    Some(match super::save(&path, previous.as_deref(), &text) {
        Ok(()) => "Key bindings back to their defaults.".to_owned(),
        Err(e) => format!("Not saved: {e}"),
    })
}

#[cfg(test)]
mod tests {
    use super::{Bind, is_expected, new_value, parse, with_value};

    const FILE: &str = "# notes\r\nA = Space, Enter\r\nINPUT_DIVE = none, Ctrl\r\nINPUT_DUCK = Ctrl @ INPUT_JUMP\r\nAxis INPUT_VEH_FLY_ROLL_LR = Numpad6, Numpad4\r\nINPUT_0x1234 = 1\r\nINPUT_FRONTEND_ACCEPT = Mouse1\r\nINPUT_SOMETHING_NEW = K\r\n";

    #[test]
    fn the_lines_become_rows_in_their_sections() {
        let rows = parse(FILE);
        let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, ["Menu select", "Something new", "Jump", "Crouch / Stealth", "Dive", "Roll left", "Roll right"]);
        assert_eq!(rows[3].keys, ["Ctrl"]);
        assert_eq!(rows[5].keys, ["Numpad4"]);
    }

    #[test]
    fn esc_is_not_the_players_to_bind() {
        let rows = parse("Menu = Esc, P\nDpadDown = Z, Down\n");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].keys, ["P"]);
        assert_eq!((rows[1].label.as_str(), rows[1].keys.clone()), ("Minimap  (hold for camera menu)", vec!["Z".to_owned(), "Down".to_owned()]));
        assert_eq!(new_value("Esc, P", "Menu", None, Some("J")), "J");
        assert_eq!(new_value("Esc, P", "Menu", None, None), "");
    }

    #[test]
    fn lines_that_are_one_thing_are_one_row() {
        let file = "B = Ctrl, Backspace\nINPUT_DUCK = Ctrl @ INPUT_JUMP\n";
        let rows = parse(file);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].lines, ["B", "INPUT_DUCK"]);
        assert_eq!(rows[0].keys, ["Ctrl", "Backspace"]);
    }

    #[test]
    fn a_new_key_keeps_what_its_kind_of_line_needs() {
        assert_eq!(new_value("Space, Enter", "A", None, Some("J")), "J, Enter");
        assert_eq!(new_value("Space, Enter", "A", None, Some("Enter")), "Enter");
        assert_eq!(new_value("Ctrl @ INPUT_JUMP", "INPUT_DUCK", None, Some("Z")), "none, Z @ INPUT_JUMP");
        assert_eq!(new_value("none, Ctrl", "INPUT_DIVE", None, None), "none");
        assert_eq!(new_value("Mouse3", "INPUT_GAME_MENU_CANCEL", None, None), "");
        assert_eq!(new_value("Numpad6, Numpad4", "Axis INPUT_VEH_FLY_ROLL_LR", Some(1), Some("K")), "Numpad6, K");
        assert_eq!(new_value("Mouse1", "INPUT_FRONTEND_ACCEPT", None, Some("Enter")), "Enter");
    }

    #[test]
    fn a_key_is_only_given_to_the_row_it_was_waited_for() {
        let rows = parse("A = Space\nB = Ctrl\n");
        let [a, b]: [Bind; 2] = rows.try_into().ok().unwrap();
        let waited = (a.lines.clone(), a.axis);
        assert!(is_expected(Some(&waited), &a));
        assert!(!is_expected(Some(&waited), &b));
        assert!(is_expected(None, &b));
    }

    #[test]
    fn a_comment_on_the_line_is_kept() {
        let file = "A = Space ; jump\nB = Ctrl # duck\nX = R;reload\nY = Y\n";
        assert_eq!(with_value(file, "A", "J"), "A = J ; jump\nB = Ctrl # duck\nX = R;reload\nY = Y\n");
        assert_eq!(with_value(file, "B", "Z, Enter"), "A = Space ; jump\nB = Z, Enter # duck\nX = R;reload\nY = Y\n");
        assert_eq!(with_value(file, "X", "T"), "A = Space ; jump\nB = Ctrl # duck\nX = T;reload\nY = Y\n");
        assert_eq!(with_value(file, "Y", "U"), "A = Space ; jump\nB = Ctrl # duck\nX = R;reload\nY = U\n");
    }

    #[test]
    fn only_the_named_line_changes() {
        let out = with_value(FILE, "INPUT_DIVE", "none, Z");
        assert_eq!(out, FILE.replace("none, Ctrl", "none, Z"));
    }
}
