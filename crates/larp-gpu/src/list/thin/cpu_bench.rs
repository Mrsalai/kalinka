//! Dedicated CPU replay. Like Nolar, retain one interval's COM references and
//! upload storage until process exit. Never submit the replay command lists.
//! Filter writes, waits, queries, copies and any recording with external calls.
use super::*;
use std::io::Write;
use std::sync::atomic::{AtomicU8, AtomicUsize};
use std::time::{Duration, Instant};
static PHASE: AtomicU8 = AtomicU8::new(0);
static HOLD: Mutex<bool> = Mutex::new(false);
static RESUME: Condvar = Condvar::new();
static TAPES: Mutex<Vec<Arc<Tape>>> = Mutex::new(Vec::new());
#[link(name = "user32")]
unsafe extern "system" {
    fn GetAsyncKeyState(key: i32) -> i16;
}
fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_CPU_REPLAY").as_deref() == Ok("1"))
}
#[derive(Default)]
pub(super) struct Tape {
    kind: u32,
    data: Mutex<Vec<u64>>,
    pins: Mutex<Vec<Vec<u8>>>,
    refs: Mutex<Vec<usize>>,
    external: AtomicBool,
    complete: AtomicBool,
    skipped: AtomicUsize,
}
impl Tape {
    pub(super) fn begin(kind: u32) -> Option<Arc<Self>> {
        if matches!(PHASE.load(Acquire), 0 | 3) {
            return None;
        }
        let mut stop = held(&HOLD);
        while *stop {
            stop = RESUME.wait(stop).unwrap_or_else(|e| e.into_inner());
        }
        if PHASE.load(Acquire) != 1 {
            return None;
        }
        let tape = Arc::new(Self {
            kind,
            ..Default::default()
        });
        held(&TAPES).push(tape.clone());
        Some(tape)
    }
    pub(super) fn external(&self) {
        self.external.store(true, Release)
    }
    pub(super) fn pin(&self, v: Vec<u8>) {
        held(&self.pins).push(v)
    }
    pub(super) fn close(&self, refs: Vec<usize>, abandoned: bool) {
        *held(&self.refs) = refs;
        if !abandoned {
            self.complete.store(true, Release)
        }
    }
    // Called only on the sole translator before consuming the upload boxes.
    pub(super) fn record(&self, chunk: &[u64]) {
        let mut out = held(&self.data);
        for (op, args) in commands(chunk) {
            if op == UPLOAD {
                // SAFETY: this live chunk uniquely owns a box made by allocate_upload.
                // The live translator moves its Vec into pins immediately thereafter.
                let upload = unsafe { &*(args[0] as *const Upload) };
                out.extend([UPLOAD | (2 << 16), upload.place, upload.size]);
            } else if allowed(op) {
                out.push(op | ((args.len() as u64) << 16));
                out.extend_from_slice(args);
            } else {
                self.skipped.fetch_add(1, Relaxed);
            }
        }
    }
}
fn allowed(op: u64) -> bool {
    op <= Plain::DISPATCH_MESH_X as u64
        || op == Plain::EXECUTE_INDIRECT as u64
        || matches!(
            op,
            RESET
                | CLOSE
                | VIEWPORTS
                | SCISSORS
                | BLEND_FACTOR
                | HEAPS
                | COMPUTE_CONSTANTS
                | GRAPHICS_CONSTANTS
                | INDEX_BUFFER
                | VERTEX_BUFFERS
                | TARGETS
                | TABLE
                | ROOT_VIEW
        )
}
fn draw(op: u64) -> bool {
    (Plain::DRAW as u64..=Plain::DISPATCH_MESH_X as u64).contains(&op)
        || op == Plain::EXECUTE_INDIRECT as u64
}
struct Work {
    kind: u32,
    words: Vec<u64>,
    draws: usize,
    skipped: usize,
}
fn snapshot(t: &Tape) -> Option<Work> {
    if !t.complete.load(Acquire) || t.external.load(Acquire) {
        return None;
    }
    let words = held(&t.data).clone();
    if commands(&words).next()?.0 != RESET || commands(&words).last()?.0 != CLOSE {
        return None;
    }
    let draws = commands(&words).filter(|(op, _)| draw(*op)).count();
    if draws == 0 {
        return None;
    }
    Some(Work {
        kind: t.kind,
        words,
        draws,
        skipped: t.skipped.load(Relaxed),
    })
}
struct Guard;
impl Drop for Guard {
    fn drop(&mut self) {
        let mut lock = held(&HOLD);
        PHASE.store(3, Release);
        *lock = false;
        RESUME.notify_all();
    }
}
pub(super) fn frame() {
    if !enabled() {
        return;
    }
    match PHASE.load(Acquire) {
        0 => {
            // SAFETY: read the high (currently down) bit of VK_F8.
            if unsafe { GetAsyncKeyState(0x77) } < 0
                && PHASE.compare_exchange(0, 1, AcqRel, Acquire).is_ok()
            {
                tracing::info!("CPU replay: capturing one presentation interval");
            }
        }
        1 => {
            let mut gate = held(&HOLD);
            if PHASE.compare_exchange(1, 2, AcqRel, Acquire).is_err() {
                return;
            }
            *gate = true;
            drop(gate);
            if std::thread::Builder::new()
                .name("ridge-cpu-replay".into())
                .spawn(|| {
                    let _guard = Guard;
                    if std::panic::catch_unwind(run).is_err() {
                        tracing::error!("CPU replay aborted");
                    }
                })
                .is_err()
            {
                drop(Guard);
            }
        }
        _ => {}
    }
}
fn pass(jobs: &[Work], order: &[usize], threads: usize) -> (u64, Vec<(usize, u64)>) {
    let idx = AtomicUsize::new(0);
    let began = Instant::now();
    let samples = std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for _ in 0..threads {
            handles.push(scope.spawn(|| {
                TRANSLATOR.set(true);
                let mut heads: Vec<(u32, This)> = Vec::new();
                let mut times = Vec::new();
                let never = AtomicBool::new(false);
                while let Some(&j) = order.get(idx.fetch_add(1, Relaxed)) {
                    let job = &jobs[j];
                    let back = if let Some(x) = heads.iter().find(|x| x.0 == job.kind) {
                        x.1
                    } else {
                        let b = back_list(job.kind);
                        heads.push((job.kind, b));
                        b
                    };
                    let at = Instant::now();
                    let (_, closed) = translate::<true>(back, &job.words, &never, None);
                    assert!(closed);
                    times.push((j, at.elapsed().as_nanos() as u64));
                    let (taken, ran) = crate::list::detach(&[back]);
                    assert!(!taken.is_empty(), "no spare host command list");
                    crate::list::recycle(taken, &ran);
                }
                for (_, back) in heads {
                    // SAFETY: back_list returns a privately owned boxed List.
                    unsafe {
                        drop(Box::from_raw(back as *mut List));
                    }
                }
                times
            }));
        }
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect::<Vec<_>>()
    });
    (began.elapsed().as_nanos() as u64, samples)
}
fn profile(jobs: &[Work], path: &std::path::Path) {
    let Ok(mut report) = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path.with_extension("lists.csv"))
    else {
        return;
    };
    let _ = writeln!(
        report,
        "list,kind,words,draw_dispatch,filtered,reset_close_ns,bind_ns,draw_ns,mesh_ns,compute_ns,indirect_ns,other_ns"
    );
    TRANSLATOR.set(true);
    let never = AtomicBool::new(false);
    for (index, job) in jobs.iter().enumerate() {
        let back = back_list(job.kind);
        let mut totals = [0u64; 7];
        let mut left = &job.words[..];
        while !left.is_empty() {
            let op = left[0] & 65535;
            let (command, tail) = left.split_at(1 + (left[0] >> 16) as usize);
            let slot = if matches!(op, RESET | CLOSE) {
                0
            } else if op == Plain::EXECUTE_INDIRECT as u64 {
                5
            } else if op == Plain::DISPATCH_MESH as u64 || op == Plain::DISPATCH_MESH_X as u64 {
                3
            } else if op == Plain::DISPATCH as u64 || op == Plain::DISPATCH_X as u64 {
                4
            } else if draw(op) {
                2
            } else if matches!(
                op,
                HEAPS | TABLE | ROOT_VIEW | COMPUTE_CONSTANTS | GRAPHICS_CONSTANTS
            ) || op == Plain::SET_PIPELINE as u64
            {
                1
            } else {
                6
            };
            let t = Instant::now();
            translate::<true>(back, command, &never, None);
            totals[slot] += t.elapsed().as_nanos() as u64;
            left = tail;
        }
        let (taken, ran) = crate::list::detach(&[back]);
        crate::list::recycle(taken, &ran);
        // SAFETY: this is a privately acquired back list after detach.
        unsafe {
            drop(Box::from_raw(back as *mut List));
        }
        let _ = writeln!(
            report,
            "{index},{},{},{},{},{},{},{},{},{},{},{}",
            job.kind,
            job.words.len(),
            job.draws,
            job.skipped,
            totals[0],
            totals[1],
            totals[2],
            totals[3],
            totals[4],
            totals[5],
            totals[6]
        );
    }
}

fn run() {
    let tapes = held(&TAPES).clone();
    let deadline = Instant::now() + Duration::from_millis(300);
    while Instant::now() < deadline && tapes.iter().any(|t| !t.complete.load(Acquire)) {
        std::thread::sleep(Duration::from_millis(1));
    }
    let jobs: Vec<_> = tapes.iter().filter_map(|t| snapshot(t)).collect();
    let draws: usize = jobs.iter().map(|j| j.draws).sum();
    let skipped: usize = jobs.iter().map(|j| j.skipped).sum();
    let dir = std::env::var_os("LARP_RIDGE_REPORT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "logs".into());
    let path = dir.join(format!(
        "cpu-replay-{}-{}.csv",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
    ));
    let Ok(mut out) = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&path)
    else {
        tracing::error!(?path, "CPU replay cannot open report");
        return;
    };
    tracing::info!(
        ?path,
        draws,
        skipped,
        lists = jobs.len(),
        captured = tapes.len(),
        "CPU replay starting"
    );
    let _ = writeln!(
        out,
        "round,workers,order,wall_ns,translation_ns,longest_ns,lists,commands,skipped,captured"
    );
    if jobs.is_empty() {
        tracing::warn!("CPU replay: no eligible recordings");
        return;
    }
    let a: Vec<_> = (0..jobs.len()).collect();
    let mut b = a.clone();
    b.sort_by_key(|&i| std::cmp::Reverse(jobs[i].words.len()));
    let begin = Instant::now();
    for n in [1, 4, 8] {
        pass(&jobs, &a, n);
    }
    let mut rounds = 0;
    for round in 0..16 {
        let variants = if round % 2 == 0 { [1, 4, 8] } else { [8, 4, 1] };
        for n in variants {
            let longest = round % 4 == 1 || round % 4 == 2;
            let (wall, x) = pass(&jobs, if longest { &b } else { &a }, n);
            let total: u64 = x.iter().map(|p| p.1).sum();
            let peak = x.iter().map(|p| p.1).max().unwrap_or(0);
            let _ = writeln!(
                out,
                "{round},{n},{},{wall},{total},{peak},{},{draws},{skipped},{}",
                if longest { "size" } else { "fifo" },
                jobs.len(),
                tapes.len()
            );
        }
        rounds += 1;
        if rounds % 4 == 0 && begin.elapsed() >= Duration::from_secs(4) {
            break;
        }
    }
    profile(&jobs, &path);
    tracing::info!(rounds, ?path, "CPU replay complete");
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn copied_stream_rejects_external_and_drops_side_effects() {
        let t = Tape::default();
        let data = vec![7u8; 32];
        let ptr = data.as_ptr() as u64;
        let u = Box::new(Upload {
            place: ptr,
            size: 32,
            block: data,
            _lifetime: None,
        });
        t.record(&[
            RESET | (1 << 16),
            0,
            UPLOAD | (1 << 16),
            (&*u as *const Upload) as u64,
            Plain::WRITE32 as u64,
            Plain::DRAW as u64 | (4 << 16),
            3,
            1,
            0,
            0,
            CLOSE,
        ]);
        t.pin(u.block);
        assert!(snapshot(&t).is_none());
        t.close(vec![], false);
        let x = snapshot(&t).unwrap();
        assert_eq!(x.draws, 1);
        assert_eq!(x.skipped, 1);
        assert_eq!(commands(&x.words).nth(1), Some((UPLOAD, &[ptr, 32][..])));
        t.external();
        assert!(snapshot(&t).is_none());
    }
    #[test]
    #[ignore = "D3D12 hardware device in an isolated process"]
    fn cpu_replay_device() {
        crate::host::offline_host().unwrap();
        let jobs: Vec<_> = (0..24)
            .map(|_| {
                let mut words = vec![RESET | (1 << 16), 0];
                for i in 0..256 {
                    words.extend([Plain::TOPOLOGY as u64 | (1 << 16), 4 + i % 2]);
                }
                words.push(CLOSE);
                Work {
                    kind: 0,
                    words,
                    draws: 0,
                    skipped: 0,
                }
            })
            .collect();
        let mut t = Tape::default();
        let mut upload = Box::new(Upload {
            place: 0,
            size: 64,
            block: vec![0; 64],
            _lifetime: None,
        });
        upload.place = upload.block.as_ptr() as u64;
        let addr = upload.place;
        let live = [
            RESET | (1 << 16),
            0,
            UPLOAD | (1 << 16),
            Box::into_raw(upload) as u64,
            Plain::TOPOLOGY as u64 | (1 << 16),
            4,
            CLOSE,
        ];
        t.record(&live);
        let back = back_list(0);
        let never = AtomicBool::new(false);
        assert!(translate::<false>(back, &live, &never, Some(&t)).1);
        let (taken, ran) = crate::list::detach(&[back]);
        crate::list::recycle(taken, &ran);
        let pinned = t.pins.get_mut().unwrap();
        assert_eq!(pinned[0].as_ptr() as u64, addr);
        for _ in 0..4 {
            assert!(translate::<true>(back, &held(&t.data), &never, None).1);
            let (taken, ran) = crate::list::detach(&[back]);
            crate::list::recycle(taken, &ran);
        }
        // SAFETY: private mock back list, now detached.
        unsafe {
            drop(Box::from_raw(back as *mut List));
        }
        let order: Vec<_> = (0..jobs.len()).collect();
        for n in [1, 4, 8, 8, 4, 1] {
            let (wall, x) = pass(&jobs, &order, n);
            assert_eq!(x.len(), jobs.len());
            eprintln!("cpu_replay workers={n} lists={} wall_ns={wall}", x.len());
        }
    }
}
