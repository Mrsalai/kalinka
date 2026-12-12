//! Rain fix (`LARP_RAIN_FIX=1`): wet weathers really rain.
//!
//! Ported from Enlil's rain fix (GPL-3.0-or-later), itself after KetcappDev's
//! Larp Universal Rain Fix (MIT, <https://github.com/KetcappDev/Larp-Universal-Rain-Fix>).
//! Only the rain is taken; Enlil's weather and time controls are not.
//!
//! Two parts, both on the title's thread after its dynamic weather update
//! (`Weather::update_dynamic`):
//!
//! - **Presets.** Each weather type names its kind (`[+0x30]`, a pointer to the
//!   kind's name hash) and its precipitation preset (`[+0x28]`, whose float at
//!   `+0x18` is how much it rains). The types the season cycle uses (17 on)
//!   point at regional presets that do not rain, so rain clouds come and
//!   nothing falls. Each wet kind is pointed at the game's own rainy preset of
//!   that kind (base types 7, 8, 10, 11 and 12). A loaded save rebuilds the
//!   table, so it is checked again every few seconds.
//! - **Falling rain.** While a wet weather is on, the rain effect's intensity
//!   override is set to that weather's rain (the blend of the two current
//!   types, at most 1). What was there before (normally -1, unused) goes back
//!   when the weather is dry or a mission or cutscene owns the weather.
//!
//! With the built-in weather fix (`LARP_WEATHER_FIX=1`) the tick runs from its
//! `update_dynamic` hook; otherwise this places its own detour there.
//!
//! The same tick reports the current weather and season under the F10
//! panel's title (`larp_hle::settings::set_world_line`): with the built-in
//! weather fix, with the rain fix, or with `LARP_WEATHER_STATUS=1` alone.

use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// The title these addresses were traced on (1.0.2.1, as Enlil's).
const IMAGE: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

const WEATHER_TYPE_COUNT: usize = 0x0AB4_5E80;
const WEATHER_TYPES_PTR: usize = 0x0AB4_5EB8;
const PREV_TYPE_IDX: usize = 0x0AB4_6190;
const NEXT_TYPE_IDX: usize = 0x0AB4_6194;
const INTERP: usize = 0x0AB4_6198;
/// The rain particle effect's intensity: taken from here when 0 or more
/// (-1, the default: unused), else from a weather sample at the camera.
const RAIN_FX_OVERRIDE: usize = 0x09E6_FFD0;

/// A weather type's record.
const TYPE_STRIDE: usize = 0x38;
const TYPE_PRESET: usize = 0x28;
const TYPE_KIND: usize = 0x30;
const PRESET_RAIN: usize = 0x18;
/// The cycle's types start here; below are the base types (by their own name).
const FIRST_CYCLE_TYPE: usize = 17;
const MAX_TYPES: u32 = 512;
const RECHECK: Duration = Duration::from_secs(3);

struct Site {
    base: usize,
    on_mission_flag: usize,
    atmos_preset_mgr_ptr: usize,
    force_type_idx: usize,
    active_cycle_idx: usize,
    active_season_idx: usize,
    /// The rain fix itself (`LARP_RAIN_FIX`); off, only the F10 line.
    rain: bool,
}

/// How often the F10 line is made again.
const STATUS_EVERY: Duration = Duration::from_millis(250);

/// The seasons by rank (cycle * 2 + half), as the game's tables have them.
const SEASONS: [&str; 8] = ["Winter 1", "Winter 2", "Spring 1", "Spring 2", "Summer 1", "Summer 2", "Autumn 1", "Autumn 2"];

/// Weather names: the game keeps only the joaat hash of each (lowercase)
/// name; a type is named by its kind's hash, a base type by its own.
const NAMES: &[(&str, &str)] = &[
    ("extrasunny", "Extra sunny"), ("sunny", "Sunny"), ("clear", "Clear"), ("clearing", "Clearing"),
    ("haze", "Haze"), ("smog", "Smog"), ("misty", "Misty"), ("mist", "Mist"), ("fog", "Fog"), ("foggy", "Foggy"),
    ("scatteredclouds", "Scattered clouds"), ("scattered_clouds", "Scattered clouds"), ("clouds", "Clouds"), ("cloudy", "Cloudy"),
    ("overcast_light", "Light overcast"), ("overcast", "Overcast"), ("overcastdark", "Dark overcast"),
    ("windy", "Windy"), ("wind", "Wind"), ("dust", "Dust"), ("sandstorm", "Sandstorm"),
    ("drizzle", "Drizzle"), ("shower", "Shower"), ("showers", "Showers"), ("rain", "Rain"),
    ("heavyrain", "Heavy rain"), ("heavy_rain", "Heavy rain"), ("thunder", "Thunder"), ("storm", "Storm"),
    ("thunderstorm", "Thunderstorm"), ("thunder_storm", "Thunderstorm"), ("thunderlightning", "Thunder & lightning"),
    ("tropicalstorm", "Tropical storm"), ("tropical_storm", "Tropical storm"), ("hurricane", "Hurricane"),
    ("hail", "Hail"), ("frost", "Frost"), ("cold", "Cold"), ("snowlight", "Light snow"), ("light_snow", "Light snow"),
    ("snow", "Snow"), ("heavy_snow", "Heavy snow"), ("blizzard", "Blizzard"), ("xmas", "Christmas snow"),
    ("leaves", "Leaves"), ("heatwave", "Heat wave"), ("hot", "Hot"), ("halloween", "Halloween"), ("neutral", "Neutral"),
];

fn joaat(name: &str) -> u32 {
    let mut h: u32 = 0;
    for b in name.bytes() {
        h = h.wrapping_add(u32::from(b.to_ascii_lowercase()));
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

fn name_of_hash(hash: u32) -> Option<&'static str> {
    static BY_HASH: OnceLock<std::collections::HashMap<u32, &'static str>> = OnceLock::new();
    BY_HASH.get_or_init(|| NAMES.iter().map(|&(key, shown)| (joaat(key), shown)).collect()).get(&hash).copied()
}

static SITE: OnceLock<Site> = OnceLock::new();
static ORIG_UPDATE_DYNAMIC: AtomicUsize = AtomicUsize::new(0);

#[derive(Default)]
struct State {
    /// The table the patches below belong to.
    table: usize,
    /// (type index, its own preset): what was replaced.
    patched: Vec<(usize, usize)>,
    /// Not this build's layout: nothing more is tried.
    refused: bool,
    last_check: Option<Instant>,
    /// What the falling rain override held before ours (`None`: not ours now).
    fx_saved: Option<f32>,
    fx_mine: f32,
    last_status: Option<Instant>,
    status: String,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn env_on(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| matches!(v.trim(), "1" | "on" | "true"))
}

fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| env_on("LARP_RAIN_FIX"))
}

/// # Safety
/// `addr` must be readable for `T`.
unsafe fn get<T: Copy>(addr: usize) -> T {
    unsafe { (addr as *const T).read_unaligned() }
}

/// # Safety
/// `addr` must be writable for `T`.
unsafe fn put<T>(addr: usize, value: T) {
    unsafe { (addr as *mut T).write_unaligned(value) }
}

/// The base type that rains for a wet kind (its name hash), if it is one.
fn rainy_base(kind: u32) -> Option<usize> {
    Some(match kind {
        0x54A6_9840 => 8,  // rain -> rain
        0x7D71_0BF6 => 10, // heavyrain -> thunderstorm
        0xE726_79D5 => 12, // shower -> shower
        0x995C_7F44 => 7,  // drizzle -> drizzle
        0x7C1C_4A13 => 10, // thunderstorm -> thunderstorm
        0x6515_D1FA => 11, // tropicalstorm -> hurricane
        0xB677_829F => 8,  // thunder -> rain (the game's own thunder is dry)
        0x606D_FA69 => 10, // thunderlightning -> thunderstorm
        _ => return None,
    })
}

struct Types {
    table: usize,
    count: usize,
}

impl Types {
    /// # Safety
    /// `base` is the mapped title.
    unsafe fn now(base: usize) -> Option<Self> {
        let table = unsafe { get::<usize>(base + WEATHER_TYPES_PTR) };
        let count = unsafe { get::<u32>(base + WEATHER_TYPE_COUNT) }.min(MAX_TYPES) as usize;
        (table != 0 && count > FIRST_CYCLE_TYPE).then_some(Self { table, count })
    }

    fn rec(&self, idx: usize) -> Option<usize> {
        (idx < self.count).then(|| self.table + idx * TYPE_STRIDE)
    }

    /// # Safety
    /// The table is live.
    unsafe fn kind(&self, idx: usize) -> u32 {
        let Some(r) = self.rec(idx) else { return 0 };
        let named = unsafe { get::<usize>(r + TYPE_KIND) };
        if named != 0 {
            return unsafe { get::<u32>(named) };
        }
        // The base types name no kind: by their own name hash.
        if idx < FIRST_CYCLE_TYPE { unsafe { get::<u32>(r) } } else { 0 }
    }

    /// # Safety
    /// The table is live.
    unsafe fn preset(&self, idx: usize) -> usize {
        self.rec(idx).map_or(0, |r| unsafe { get::<usize>(r + TYPE_PRESET) })
    }

    /// How much a type rains (-1 without a preset).
    ///
    /// # Safety
    /// The table is live.
    unsafe fn rain(&self, idx: usize) -> f32 {
        unsafe { preset_rain(self.preset(idx)) }
    }
}

/// # Safety
/// `preset` is 0 or a live preset.
unsafe fn preset_rain(preset: usize) -> f32 {
    if preset == 0 { -1.0 } else { unsafe { get::<f32>(preset + PRESET_RAIN) } }
}

/// Points each wet type that does not rain at the rainy preset of its kind.
///
/// # Safety
/// On the title's thread, after its weather update.
unsafe fn apply_presets(site: &Site, state: &mut State) {
    let Some(types) = (unsafe { Types::now(site.base) }) else { return };
    if types.table != state.table {
        // A new table (a loaded save): what was kept belongs to the old one.
        state.patched.clear();
        state.table = types.table;
    }
    let mut changed = 0;
    for i in 0..types.count {
        let Some(base_type) = rainy_base(unsafe { types.kind(i) }) else { continue };
        if unsafe { types.rain(i) } > 0.0 {
            continue;
        }
        let want = unsafe { types.preset(base_type) };
        if !(unsafe { preset_rain(want) } > 0.0) {
            tracing::warn!(base_type, "rain fix: the base preset does not rain: not this build's layout, nothing more changed");
            state.refused = true;
            return;
        }
        let Some(r) = types.rec(i) else { continue };
        state.patched.push((i, unsafe { get::<usize>(r + TYPE_PRESET) }));
        unsafe { put::<usize>(r + TYPE_PRESET, want) };
        changed += 1;
    }
    if changed > 0 {
        tracing::info!(changed, "rain fix: rainy weather types given a precipitation preset that rains");
        println!("weather        rain fix: {changed} rainy weather types now rain");
    }
}

/// The rain effect follows the wet weather, or is left to the game.
///
/// # Safety
/// On the title's thread, after its weather update.
unsafe fn falling_rain(site: &Site, state: &mut State) {
    let fx = site.base + RAIN_FX_OVERRIDE;
    let mission = unsafe { get::<u8>(site.base + site.on_mission_flag) } != 0 || {
        let mgr = unsafe { get::<usize>(site.base + site.atmos_preset_mgr_ptr) };
        mgr != 0 && unsafe { get::<u32>(mgr + 4) } > 0
    };
    let want = match (mission, unsafe { Types::now(site.base) }) {
        (false, Some(types)) => {
            let interp = unsafe { get::<f32>(site.base + INTERP) }.clamp(0.0, 1.0);
            let rain_of = |idx: i32| {
                usize::try_from(idx).map_or(0.0, |i| unsafe { types.rain(i) }.max(0.0))
            };
            let prev = rain_of(unsafe { get::<i32>(site.base + PREV_TYPE_IDX) });
            let next = rain_of(unsafe { get::<i32>(site.base + NEXT_TYPE_IDX) });
            let wet = prev * (1.0 - interp) + next * interp;
            (wet > 0.0).then(|| wet.min(1.0))
        }
        _ => None,
    };
    let now = unsafe { get::<f32>(fx) };
    match (want, state.fx_saved) {
        (Some(w), None) => {
            state.fx_saved = Some(now);
            state.fx_mine = w;
            unsafe { put::<f32>(fx, w) };
            tracing::info!(intensity = w, was = now, "rain fix: falling rain on");
        }
        (Some(w), Some(_)) => {
            // Changed by the game meanwhile: that is what goes back.
            if now != state.fx_mine {
                state.fx_saved = Some(now);
            }
            state.fx_mine = w;
            unsafe { put::<f32>(fx, w) };
        }
        (None, Some(saved)) => {
            if now == state.fx_mine {
                unsafe { put::<f32>(fx, saved) };
            }
            state.fx_saved = None;
            tracing::info!("rain fix: falling rain back to the game's own");
        }
        (None, None) => {}
    }
}

/// After the title's dynamic weather update, on its thread. Nothing without
/// [`install`].
pub fn tick() {
    let Some(site) = SITE.get() else { return };
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let state = guard.get_or_insert_with(State::default);
    let now = Instant::now();
    if site.rain && !state.refused {
        if state.last_check.is_none_or(|t| now.saturating_duration_since(t) >= RECHECK) {
            state.last_check = Some(now);
            // SAFETY: the title's thread, after its weather update; this build's addresses.
            unsafe { apply_presets(site, state) };
        }
        if !state.refused {
            // SAFETY: as above.
            unsafe { falling_rain(site, state) };
        }
    }
    if state.last_status.is_none_or(|t| now.saturating_duration_since(t) >= STATUS_EVERY) {
        state.last_status = Some(now);
        // SAFETY: as above.
        let line = unsafe { status_line(site, state) };
        if line != state.status {
            if season_of(&line) != season_of(&state.status) {
                if let Some(season) = season_of(&line) {
                    tracing::info!("weather: season now {season}");
                }
            }
            state.status = line.clone();
            larp_hle::settings::set_world_line(line);
        }
    }
}

/// The season named in a status line, if any.
fn season_of(line: &str) -> Option<&str> {
    let at = line.find("Season: ")? + "Season: ".len();
    Some(line[at..].split("   ").next().unwrap_or_default())
}

/// What the F10 panel shows: the weather now (and where it is going), the
/// season, and the rain fix's falling rain.
///
/// # Safety
/// On the title's thread, after its weather update.
unsafe fn status_line(site: &Site, state: &State) -> String {
    let Some(types) = (unsafe { Types::now(site.base) }) else {
        return "Weather: waiting for the world (load a save)".to_owned();
    };
    let name = |idx: i32| -> String {
        match usize::try_from(idx) {
            Ok(i) if i < types.count => {
                name_of_hash(unsafe { types.kind(i) }).map_or_else(|| format!("#{i}"), str::to_owned)
            }
            _ => "none".to_owned(),
        }
    };
    let prev = unsafe { get::<i32>(site.base + PREV_TYPE_IDX) };
    let next = unsafe { get::<i32>(site.base + NEXT_TYPE_IDX) };
    let interp = unsafe { get::<f32>(site.base + INTERP) }.clamp(0.0, 1.0);
    let forced = unsafe { get::<i32>(site.base + site.force_type_idx) };
    let mut line = if prev == next || next < 0 || interp >= 0.995 {
        format!("Weather: {}", name(if interp >= 0.995 && next >= 0 { next } else { prev }))
    } else {
        format!("Weather: {} -> {} {:.0}%", name(prev), name(next), interp * 100.0)
    };
    if forced >= 0 {
        line.push_str(&format!(" (held: {})", name(forced)));
    }
    let cycle = unsafe { get::<u32>(site.base + site.active_cycle_idx) };
    let half = unsafe { get::<u32>(site.base + site.active_season_idx) };
    let rank = cycle.saturating_mul(2).saturating_add(half) as usize;
    let season = SEASONS.get(rank).map_or_else(|| format!("rank {rank}"), |s| (*s).to_owned());
    line.push_str(&format!("   Season: {season}"));
    if site.rain {
        match state.fx_saved {
            Some(_) => line.push_str(&format!("   Rain fix: falling {:.2}", state.fx_mine)),
            None if state.refused => line.push_str("   Rain fix: not this build"),
            None => line.push_str("   Rain fix: dry"),
        }
    }
    line
}

extern "system" fn hook_update_dynamic() {
    // SAFETY: the original, saved by the detour before it was enabled.
    let orig: extern "system" fn() = unsafe { std::mem::transmute(ORIG_UPDATE_DYNAMIC.load(Ordering::Acquire)) };
    orig();
    tick();
}

/// Arms the rain fix for the mapped title at `base` when `LARP_RAIN_FIX=1`.
/// With the built-in weather fix installed (`weather_hooked`) its hook calls
/// [`tick`]; otherwise this detours the weather update itself. Call before
/// the title runs, after `weather::install`.
pub fn install(blake3_hex: &str, base: usize, weather_hooked: bool) {
    let rain = enabled();
    if !rain && !weather_hooked && !env_on("LARP_WEATHER_STATUS") {
        return;
    }
    if blake3_hex != IMAGE {
        if rain {
            tracing::warn!("rain fix: not this game build (1.0.2.1 only); left out");
            println!("weather        rain fix left out: not game 1.0.2.1");
        }
        return;
    }
    let Some(w) = larp_game::hooks::hooks(blake3_hex).and_then(|h| h.weather) else {
        tracing::warn!("rain fix: no weather table for this build; left out");
        return;
    };
    let site = Site {
        base,
        on_mission_flag: w.globals.on_mission_flag,
        atmos_preset_mgr_ptr: w.globals.atmos_preset_mgr_ptr,
        force_type_idx: w.globals.force_type_idx,
        active_cycle_idx: w.globals.active_cycle_idx,
        active_season_idx: w.globals.active_season_idx,
        rain,
    };
    if !weather_hooked {
        let f = w.update_dynamic;
        let target = base + f.rva;
        // SAFETY: the table is for this exact image, mapped at `base`, and no
        // title code runs yet.
        let entry = unsafe { core::slice::from_raw_parts(target as *const u8, f.entry.len()) };
        if entry != f.entry {
            tracing::warn!("rain fix: the weather update is not this build's shape; left out");
            return;
        }
        // SAFETY: as above; the hook calls the saved original.
        if let Err(e) = unsafe {
            larp_loader::detour(target, f.entry, f.rip_relative, hook_update_dynamic as *const () as usize, &ORIG_UPDATE_DYNAMIC)
        } {
            tracing::warn!("rain fix: the weather update was not hooked: {e}; left out");
            return;
        }
    }
    let _ = SITE.set(site);
    if rain {
        tracing::info!(own_hook = !weather_hooked, "rain fix: armed");
        println!("weather        rain fix on (wet weathers rain)");
    }
    tracing::info!(own_hook = !weather_hooked, "weather: current weather and season shown in F10");
}

#[cfg(test)]
mod tests {
    use super::{joaat, name_of_hash, rainy_base, season_of};

    #[test]
    fn names_come_from_their_hashes() {
        assert_eq!(joaat("sunny"), 0x614A_1F91);
        assert_eq!(joaat("rain"), 0x54A6_9840);
        assert_eq!(name_of_hash(0x7C1C_4A13), Some("Thunderstorm"));
        // Seen in 1.0.2.1's cycle types.
        assert_eq!(name_of_hash(0x7E85_4040), Some("Scattered clouds"));
        assert_eq!(name_of_hash(0x2547_E9AC), Some("Mist"));
        assert_eq!(name_of_hash(0xF5A8_7B65), None);
    }

    #[test]
    fn the_season_is_read_back_from_a_line() {
        assert_eq!(season_of("Weather: Rain   Season: Spring 1   Rain fix: dry"), Some("Spring 1"));
        assert_eq!(season_of("Weather: Sunny   Season: Winter 2"), Some("Winter 2"));
        assert_eq!(season_of("Weather: waiting"), None);
    }

    #[test]
    fn every_wet_kind_has_a_rainy_base_type() {
        for kind in [0x54A6_9840, 0x7D71_0BF6, 0xE726_79D5, 0x995C_7F44, 0x7C1C_4A13, 0x6515_D1FA, 0xB677_829F, 0x606D_FA69] {
            assert!(rainy_base(kind).is_some_and(|b| (7..=12).contains(&b) && b != 9), "{kind:#x}");
        }
        assert_eq!(rainy_base(0x614A_1F91), None); // Sunny
    }
}
