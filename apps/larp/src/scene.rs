//! The same scene in each run, for measurements and pictures (`LARP_SCENE`).
//!
//! `LARP_SCENE=<file>`: a scene a line, played one after the other once the
//! story has the player in the world. The player is put at its place and held
//! there, a camera of ours at its view, the clock stopped at its time, its
//! weather set, and people and traffic thinned to its share. After
//! [`SETTLE`] for the streaming, every frame of its seconds is timed, and the
//! scene's line in the log has them, with a warning if another view than the
//! scene's was shown. The last scene stays.
//!
//! `LARP_SCENE=pick:<file>` changes nothing: F7 adds the line of the present
//! view to the file, with a sound.
//!
//! The engine's own script functions do it, called as its scripts call them:
//! on a script's thread, by a context of 8-byte arguments, in which a place
//! and an entity take two. A camera and a held player belong to the script
//! they were made under, so it is the same script each time. The functions'
//! places are from the native table of github.com/0x000NULL/vicehook (GTA VI
//! NativeDB, CC BY 4.0), each compared with this build's instructions.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// The function nearly every script calls each frame, and its first bytes:
/// push rsi, rdi, rbx; sub rsp, 30h.
const PLAYER_PED: usize = 0x450_4480;
const ENTRY: [u8; 7] = [0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x30];
const FRAME_COUNT: usize = 0x3E8_5700;
const THIS_THREAD: usize = 0x446_8FF0;
const FADED_IN: usize = 0x3CD_48C0;
const PLAYERS_CAMERA: usize = 0x3CD_4260;
const SWITCHING: usize = 0x445_FE00;
const GET_COORDS: usize = 0x3C0_9D00;
const GET_HEADING: usize = 0x3C0_9ED0;
const SET_COORDS: usize = 0x3C1_36D0;
const SET_HEADING: usize = 0x3C1_3B80;
const FREEZE: usize = 0x3C0_8A00;
const CAMERA_MADE: usize = 0x3CC_FEE0;
const CAMERA_PLACE: usize = 0x3CD_6540;
const CAMERA_TURN: usize = 0x3CD_67E0;
const CAMERA_FOV: usize = 0x3CD_6640;
const CAMERA_ACTIVE: usize = 0x3CD_64A0;
const CAMERA_SHOWS: usize = 0x3CD_3BA0;
const CAMERAS_SHOWN: usize = 0x3CD_5EE0;
const SEEN_PLACE: usize = 0x3CD_2F10;
const SEEN_FOV: usize = 0x3CD_2FD0;
const SEEN_TURN: usize = 0x3CD_3090;
const CLOCK_HOURS: usize = 0x3CD_0E10;
const CLOCK_MINUTES: usize = 0x3CD_0E60;
const CLOCK_SET: usize = 0x3CD_69A0;
const CLOCK_STOPPED: usize = 0x3CD_53C0;
const WEATHER_SET: usize = 0x3E9_20D0;
/// A share for the frame it is called in: parked cars, random cars, cars,
/// people, people at their places.
const SHARES: [usize; 5] = [0x4A9_08C0, 0x4A9_0FD0, 0x4A9_2990, 0x4BD_8960, 0x4BD_B5E0];

/// Between a scene's making and its first timed frame.
const SETTLE: Duration = Duration::from_secs(15);
/// For so long the player's own camera has to show the world before the first
/// scene: the story's opening shots come after it is first seen.
const READY: Duration = Duration::from_secs(5);
/// Frames over which the scripts' calls are counted to choose one: that seen
/// in the most frames. After so many without a call of it another is chosen.
const CHOICE: i64 = 60;
const LOST: i64 = 90;
/// The order of a turn's axes the engine's scripts use.
const ORDER: u64 = 2;

type V3 = [f32; 3];

#[derive(Clone, PartialEq, Debug)]
struct Scene {
    name: String,
    seconds: u64,
    place: V3,
    heading: f32,
    eye: V3,
    turn: V3,
    fov: f32,
    time: (u32, u32),
    weather: String,
    /// The share of people and traffic, 1 the engine's own.
    crowd: f32,
}

impl Scene {
    /// `name seconds  x y z heading  x y z rx ry rz fov  hh:mm weather crowd`
    fn read(line: &str) -> Option<Scene> {
        let w: Vec<&str> = line.split_whitespace().collect();
        if w.len() != 16 {
            return None;
        }
        let f = |i: usize| w[i].parse::<f32>().ok().filter(|f| f.is_finite());
        let v = |i: usize| Some([f(i)?, f(i + 1)?, f(i + 2)?]);
        let (h, m) = w[13].split_once(':')?;
        let time = (h.parse().ok().filter(|h| *h < 24)?, m.parse().ok().filter(|m| *m < 60)?);
        Some(Scene {
            name: w[0].into(),
            seconds: w[1].parse().ok()?,
            place: v(2)?,
            heading: f(5)?,
            eye: v(6)?,
            turn: v(9)?,
            fov: f(12)?,
            time,
            weather: w[14].into(),
            crowd: f(15)?,
        })
    }
}

impl std::fmt::Display for Scene {
    fn fmt(&self, t: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let ([x, y, z], [a, b, c], [p, q, r]) = (self.place, self.eye, self.turn);
        write!(
            t,
            "{} {}  {x:.3} {y:.3} {z:.3} {:.4}  {a:.3} {b:.3} {c:.3} {p:.3} {q:.3} {r:.3} {:.2}  {:02}:{:02} {} {}",
            self.name, self.seconds, self.heading, self.fov, self.time.0, self.time.1, self.weather, self.crowd
        )
    }
}

/// The scenes of a file, or the first line that is none. `#` begins a note.
fn scenes(text: &str) -> Result<Vec<Scene>, String> {
    let lines = text.lines().map(|l| l.split('#').next().unwrap_or("").trim()).filter(|l| !l.is_empty());
    lines.map(|l| Scene::read(l).ok_or_else(|| l.to_string())).collect()
}

/// The engine's hash of a name.
fn hash(name: &str) -> u32 {
    let mut h = name.bytes().fold(0u32, |h, b| {
        let h = h.wrapping_add(u32::from(b.to_ascii_lowercase()));
        let h = h.wrapping_add(h << 10);
        h ^ h >> 6
    });
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

/// What a scene's frames took, in ms.
fn summary(frames: &mut [f32]) -> String {
    if frames.is_empty() {
        return "no frame".into();
    }
    frames.sort_by(f32::total_cmp);
    let n = frames.len();
    let mean = |f: &[f32]| f.iter().map(|&f| f64::from(f)).sum::<f64>() / f.len() as f64;
    let at = |share: f64| frames[((n - 1) as f64 * share) as usize];
    let all = mean(frames);
    let slowest = mean(&frames[n - n.div_ceil(100)..]);
    format!(
        "{n} frames, {:.2} fps, {all:.3} ms, median {:.3}, 95% {:.3}, 99% {:.3}, slowest 1% {slowest:.3}, worst {:.3}",
        1000.0 / all,
        at(0.5),
        at(0.95),
        at(0.99),
        frames[n - 1]
    )
}

#[repr(C)]
struct Call {
    args: *const u64,
    ret: *mut u64,
    argc: i32,
    retc: i32,
}

static BASE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

fn call(at: usize, args: &[u64]) -> [u64; 4] {
    let mut ret = [0u64; 4];
    // (Room behind the arguments, as a script's stack has.)
    let mut room = [0u64; 16];
    room[..args.len()].copy_from_slice(args);
    let mut c = Call { args: room.as_ptr(), ret: ret.as_mut_ptr(), argc: args.len() as i32, retc: 4 };
    let at = if at == PLAYER_PED { ORIGINAL.load(Relaxed) } else { BASE.load(Relaxed) + at };
    // SAFETY: a script function of this exact image, called on a script's
    // thread from inside one, with the arguments it reads.
    unsafe { std::mem::transmute::<usize, extern "system" fn(*mut Call)>(at)(&mut c) };
    ret
}

fn float(f: f32) -> u64 {
    u64::from(f.to_bits())
}

fn cells([x, y, z]: V3) -> [u64; 2] {
    [float(x) | float(y) << 32, float(z)]
}

fn vector([a, b, ..]: [u64; 4]) -> V3 {
    [f32::from_bits(a as u32), f32::from_bits((a >> 32) as u32), f32::from_bits(b as u32)]
}

#[derive(Default)]
struct Player {
    scenes: Vec<Scene>,
    /// The file picked views go to.
    pick: Option<std::path::PathBuf>,
    held: bool,
    /// The script we run in, and the frame it was last seen.
    script: u64,
    seen: i64,
    /// While none is chosen: the first frame of the choice, and by script the
    /// last frame it was seen and in how many.
    choice: (i64, Vec<(u64, i64, u32)>),
    frame: i64,
    frame_at: Option<Instant>,
    ready: Option<Instant>,
    /// The scene shown, its begin, and whether its frames are being timed.
    now: Option<(usize, Instant)>,
    timed: bool,
    over: bool,
    camera: u64,
    shows: bool,
    frames: Vec<f32>,
    /// Of them, those that showed another view than the scene's.
    astray: u32,
    /// [`work`] at the first of them.
    work: (f64, f64, f64),
}

impl Player {
    /// Whether `script`, calling in `frame`, is the one we run in.
    fn chosen(&mut self, script: u64, frame: i64) -> bool {
        if self.script != 0 && frame - self.seen > LOST {
            // What was made under it went with it.
            (self.script, self.camera) = (0, 0);
            self.choice = Default::default();
        }
        if self.script == 0 {
            let (from, scripts) = &mut self.choice;
            if scripts.is_empty() {
                *from = frame;
            }
            match scripts.iter_mut().find(|s| s.0 == script) {
                Some(s) if s.1 == frame => {}
                Some(s) => (s.1, s.2) = (frame, s.2 + 1),
                None => scripts.push((script, frame, 1)),
            }
            if frame - *from < CHOICE {
                return false;
            }
            self.script = scripts.iter().max_by_key(|s| s.2).map_or(0, |s| s.0);
            self.seen = frame;
        }
        script == self.script
    }

    fn tick(&mut self) {
        let frame = call(FRAME_COUNT, &[])[0] as i32 as i64;
        let now = Instant::now();
        // The first script of a frame to call, whichever it is, times it.
        if frame != self.frame {
            let frames = (frame - self.frame).max(1) as f32;
            if let Some(took) = self.frame_at.replace(now).filter(|_| self.timed).map(|at| now - at) {
                self.frames.push(took.as_secs_f32() * 1000.0 / frames);
            }
            self.frame = frame;
        }
        let script = call(THIS_THREAD, &[])[0];
        if !self.chosen(script, frame) || self.seen == frame {
            return;
        }
        self.seen = frame;
        let ped = call(PLAYER_PED, &[]);
        if self.now.is_none() {
            let is = |at: usize| call(at, &[])[0] & 0xFF != 0;
            if ped[0] == 0 || !is(FADED_IN) || !is(PLAYERS_CAMERA) || is(SWITCHING) {
                self.ready = None;
                return;
            }
            if now - *self.ready.get_or_insert(now) < READY {
                return;
            }
        }
        if let Some(file) = &self.pick {
            let held = key_held();
            if held && !std::mem::replace(&mut self.held, held) {
                let n = std::fs::read_to_string(file).map_or(0, |t| t.lines().count());
                let line = view(ped, &format!("pick{}", n + 1));
                let added = std::fs::OpenOptions::new().create(true).append(true).open(file);
                match added.and_then(|mut f| std::io::Write::write_all(&mut f, format!("{line}\n").as_bytes())) {
                    Ok(()) => {
                        tracing::info!("scene: picked: {line}");
                        beep();
                    }
                    Err(e) => tracing::error!("scene: not written: {e}"),
                }
            }
            self.held = held;
            return;
        }
        let (i, mut since) = match self.now {
            Some((i, since)) if self.camera != 0 => (i, since),
            shown => {
                // (Its camera lost: from its beginning again.)
                let i = shown.map_or(0, |s| s.0);
                self.show(ped, i);
                self.now = Some((i, now));
                self.timed = false;
                return;
            }
        };
        // (A place far off ends what is shown, frames after it was asked for.)
        let shows = call(CAMERA_SHOWS, &[self.camera])[0] & 0xFF != 0;
        if !shows {
            call(CAMERA_ACTIVE, &[self.camera, 1]);
            call(CAMERAS_SHOWN, &[1, 0, 0, 1, 0, 0]);
        }
        if shows != self.shows {
            self.shows = shows;
            // (Taken from us: the scene from its beginning.)
            if !shows && !self.over {
                (since, self.timed) = (now, false);
                self.now = Some((i, now));
            }
            tracing::info!(ms = (now - since).as_millis() as u64, "scene: the camera {}", if shows { "shows" } else { "is off, asked for again" });
        }
        let scene = self.scenes[i].clone();
        if scene.crowd != 1.0 {
            for share in SHARES {
                call(share, &[float(scene.crowd)]);
            }
        }
        let end = SETTLE + Duration::from_secs(scene.seconds);
        if self.over || now - since < SETTLE {
            return;
        }
        if !self.timed {
            self.timed = true;
            self.frames.clear();
            self.astray = 0;
            self.work = work();
            tracing::info!("scene: {} begins, as: {}", scene.name, view(ped, &scene.name));
        } else if now - since < end {
            // (The engine's idle camera takes over a while after the last input.)
            let seen = vector(call(SEEN_PLACE, &[]));
            self.astray += u32::from(seen.iter().zip(scene.eye).any(|(a, b)| (a - b).abs() > 0.05));
        } else {
            let (from, to) = (self.work, work());
            let (all, ours, used) = (to.0 - from.0, to.1 - from.1, to.2 - from.2);
            let share = |t: f64| 100.0 * t / all.max(1e-9);
            let each = ours * 1000.0 / self.frames.len().max(1) as f64;
            tracing::info!(
                "scene: {} measured: {}; processor: ours {:.1}%, {each:.1} ms a frame, others {:.1}%",
                scene.name,
                summary(&mut self.frames),
                share(ours),
                share((used - ours).max(0.0))
            );
            if self.astray != 0 {
                tracing::warn!("scene: {} is not to be compared: {} frames showed another view", scene.name, self.astray);
            }
            self.timed = false;
            if i + 1 < self.scenes.len() {
                self.show(ped, i + 1);
                self.now = Some((i + 1, now));
            } else {
                self.over = true;
                tracing::info!("scene: all measured");
            }
        }
    }

    fn show(&mut self, ped: [u64; 4], i: usize) {
        let s = &self.scenes[i];
        let (entity, place, eye, turn) = ([ped[0], ped[1]], cells(s.place), cells(s.eye), cells(s.turn));
        call(SET_COORDS, &[entity[0], entity[1], place[0], place[1], 0, 0, 0, float(-1.0)]);
        call(SET_HEADING, &[entity[0], entity[1], float(s.heading)]);
        call(FREEZE, &[entity[0], entity[1], 1]);
        call(CLOCK_STOPPED, &[1, 0]);
        call(CLOCK_SET, &[u64::from(s.time.0), u64::from(s.time.1), 0, 0]);
        if s.weather != "-" {
            call(WEATHER_SET, &[u64::from(hash(&s.weather)), 1, 1, 1, 0, 1, 0]);
        }
        if self.camera == 0 {
            let kind = u64::from(hash("DEFAULT_SCRIPTED_CAMERA"));
            self.camera = call(CAMERA_MADE, &[kind, eye[0], eye[1], turn[0], turn[1], float(s.fov), 1, ORDER])[0];
            call(CAMERAS_SHOWN, &[1, 0, 0, 1, 0, 0]);
        }
        call(CAMERA_PLACE, &[self.camera, eye[0], eye[1], 0]);
        call(CAMERA_TURN, &[self.camera, turn[0], turn[1], ORDER, 0]);
        call(CAMERA_FOV, &[self.camera, float(s.fov)]);
        tracing::info!(camera = self.camera as i32, "scene: {} is set", s.name);
    }
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetAsyncKeyState(key: i32) -> i16;
    fn GetForegroundWindow() -> usize;
    fn GetWindowThreadProcessId(window: usize, process: *mut u32) -> u32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn Beep(hertz: u32, ms: u32) -> i32;
    fn GetCurrentProcess() -> *mut std::ffi::c_void;
    fn GetProcessTimes(
        process: *mut std::ffi::c_void,
        created: *mut u64,
        exited: *mut u64,
        kernel: *mut u64,
        user: *mut u64,
    ) -> i32;
    fn GetSystemTimes(idle: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
}

/// Seconds of processor time so far: what all cores had, what this program
/// used of it, and what all programs did.
fn work() -> (f64, f64, f64) {
    let [mut made, mut ended, mut kernel, mut user, mut idle, mut all_kernel, mut all_user] = [0u64; 7];
    // SAFETY: each is a time of 8 bytes.
    unsafe {
        GetProcessTimes(GetCurrentProcess(), &mut made, &mut ended, &mut kernel, &mut user);
        GetSystemTimes(&mut idle, &mut all_kernel, &mut all_user);
    }
    // (The system's kernel time holds the idle time.)
    let all = all_kernel + all_user;
    let seconds = |t: u64| t as f64 / 1e7;
    (seconds(all), seconds(kernel + user), seconds(all.saturating_sub(idle)))
}

/// F7, while a window of this process is in front.
fn key_held() -> bool {
    const F7: i32 = 0x76;
    let mut process = 0;
    // SAFETY: plain queries; a null window leaves the number as it is.
    unsafe {
        GetWindowThreadProcessId(GetForegroundWindow(), &mut process);
        process == std::process::id() && GetAsyncKeyState(F7) < 0
    }
}

fn beep() {
    // (It waits for its end: not on the engine's thread.)
    // SAFETY: no memory of ours.
    std::thread::spawn(|| unsafe { Beep(880, 200) });
}

/// The present view as a scene's line.
fn view(ped: [u64; 4], name: &str) -> Scene {
    Scene {
        name: name.into(),
        seconds: 40,
        place: vector(call(GET_COORDS, &[ped[0], ped[1], 0])),
        heading: f32::from_bits(call(GET_HEADING, &[ped[0], ped[1]])[0] as u32),
        eye: vector(call(SEEN_PLACE, &[])),
        turn: vector(call(SEEN_TURN, &[ORDER])),
        fov: f32::from_bits(call(SEEN_FOV, &[])[0] as u32),
        time: (call(CLOCK_HOURS, &[])[0] as u32, call(CLOCK_MINUTES, &[])[0] as u32),
        weather: "-".into(),
        crowd: 1.0,
    }
}

static PLAYER: Mutex<Option<Player>> = Mutex::new(None);

extern "system" fn player_ped(c: *mut Call) {
    static BUSY: AtomicBool = AtomicBool::new(false);
    // SAFETY: the context of the engine's call. (A negative count asks a
    // function for its number, and runs nothing.)
    if unsafe { (*c).argc } >= 0 && !BUSY.swap(true, std::sync::atomic::Ordering::Acquire) {
        if let Some(player) = PLAYER.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            player.tick();
        }
        BUSY.store(false, std::sync::atomic::Ordering::Release);
    }
    // SAFETY: the function as it was.
    unsafe { std::mem::transmute::<usize, extern "system" fn(*mut Call)>(ORIGINAL.load(Relaxed))(c) };
}

/// Before the title runs.
pub fn install(build: &str, base: usize) {
    let Ok(way) = std::env::var("LARP_SCENE") else { return };
    let way = way.trim();
    if way.is_empty() {
        return;
    }
    if !build.eq_ignore_ascii_case(crate::flush::BUILD) {
        tracing::warn!("scene: off, another build");
        return;
    }
    let pick = way.strip_prefix("pick:").map(std::path::PathBuf::from);
    let scenes = match if pick.is_some() { Ok(String::new()) } else { std::fs::read_to_string(way) } {
        Ok(text) => scenes(&text),
        Err(e) => return tracing::error!("scene: the file is not readable: {e}"),
    };
    let scenes = match scenes {
        Ok(s) if pick.is_some() || !s.is_empty() => s,
        Ok(_) => return tracing::error!("scene: the file has none"),
        Err(line) => return tracing::error!("scene: not a scene: `{line}`"),
    };
    BASE.store(base, Relaxed);
    let what = pick.as_ref().map_or_else(|| format!("{} to show", scenes.len()), |_| "F7 picks the view".into());
    *PLAYER.lock().unwrap_or_else(|e| e.into_inner()) = Some(Player { scenes, pick, ..Default::default() });
    // SAFETY: offsets of this exact image, whose bytes are compared first; no
    // title code runs yet.
    match unsafe { larp_loader::detour(base + PLAYER_PED, &ENTRY, &[], player_ped as *const () as usize, &ORIGINAL) } {
        Ok(()) => tracing::info!("scene: {what}"),
        Err(e) => tracing::error!("scene: title+{PLAYER_PED:#x} not hooked: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE: &str = "street 40  -1782.700 -1913.000 5.500 1.5000  -1780.000 -1910.000 7.000 -5.000 0.000 120.500 50.00  14:05 sunny 0";

    #[test]
    fn a_scene_is_read_as_it_is_said() {
        let s = Scene::read(LINE).unwrap();
        assert_eq!((s.place, s.turn, s.time, s.crowd), ([-1782.7, -1913.0, 5.5], [-5.0, 0.0, 120.5], (14, 5), 0.0));
        assert_eq!(s.to_string(), LINE);
        let file = format!("# notes\n\n{LINE} # the crossing\n{LINE}\n");
        assert_eq!(scenes(&file).unwrap(), [s.clone(), s]);
        for bad in ["street 40", &LINE.replace("14:05", "24:05"), &LINE.replace("5.500", "x")] {
            assert_eq!(scenes(bad), Err(bad.to_string()));
        }
    }

    #[test]
    fn the_script_seen_in_the_most_frames_is_chosen_and_kept() {
        let mut p = Player { camera: 7, ..Default::default() };
        for frame in 100..160 {
            assert!(!p.chosen(1, frame) && !p.chosen(2, frame) && !p.chosen(2, frame));
            assert!(frame % 2 == 0 || !p.chosen(3, frame));
            assert!(frame != 120 || !p.chosen(1, frame));
        }
        assert!(p.choice.1.iter().map(|s| s.2).eq([60, 60, 30]));
        p.choice.1[0].2 = 10;
        assert!(!p.chosen(3, 160) && p.chosen(2, 160) && !p.chosen(1, 161));
        // Gone for long: what was made under it is gone too.
        p.camera = 7;
        assert!(!p.chosen(1, 160 + LOST) && p.camera == 7);
        assert!(!p.chosen(1, 161 + LOST) && p.camera == 0);
    }

    #[test]
    fn places_take_two_cells_and_names_have_the_engines_hash() {
        let at = [1.0, -2.5, 3.25];
        let [a, b] = cells(at);
        assert_eq!((a, b), (0xC020_0000_3F80_0000, 0x4050_0000));
        assert_eq!(vector([a, b, 0, 0]), at);
        // joaat's published example.
        assert_eq!(hash("a"), 0xCA2E_9442);
        assert_eq!(hash("CEntity"), 0xB138_9614);
    }

    #[test]
    fn a_scenes_frames_are_summed_up() {
        let mut frames = vec![10.0f32; 198];
        frames.extend([30.0, 50.0]);
        assert_eq!(
            summary(&mut frames),
            "200 frames, 97.09 fps, 10.300 ms, median 10.000, 95% 10.000, 99% 10.000, slowest 1% 40.000, worst 50.000"
        );
        assert_eq!(summary(&mut []), "no frame");
    }
}
