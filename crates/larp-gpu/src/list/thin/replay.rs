//! Timeline replay only. Never invoke a title command twice or retain its pointers.
//! Sample lists opened within one presentation interval. Preserve chunk release
//! times and per-recording order. No synthetic gains are applied to service times.
use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicU64, Ordering::Relaxed},
};
use std::time::Instant;
static FRAME: AtomicU64 = AtomicU64::new(0);
static ORIGIN: OnceLock<Instant> = OnceLock::new();
fn now() -> u64 {
    ORIGIN.get_or_init(Instant::now).elapsed().as_nanos() as u64
}
fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_RIDGE_REPLAY").as_deref() == Ok("1"))
}
#[derive(Clone, Copy, Debug)]
struct Chunk {
    ready: u64,
    cost: u64,
}
#[derive(Default)]
struct Job {
    chunks: Vec<Chunk>,
    calls: u64,
    next: usize,
    end: u64,
}
static JOBS: Mutex<Vec<(u64, Job)>> = Mutex::new(Vec::new());
pub(super) struct Capture {
    frame: u64,
    job: Mutex<Job>,
}
impl Capture {
    pub(super) fn new() -> Option<Box<Self>> {
        let frame = FRAME.load(Relaxed);
        (enabled() && frame % 120 == 60).then(|| {
            Box::new(Self {
                frame,
                job: Mutex::new(Job::default()),
            })
        })
    }
    pub(super) fn hand(&self) {
        super::held(&self.job).chunks.push(Chunk {
            ready: now(),
            cost: 0,
        });
    }
    pub(super) fn finish(&self, start: Instant, calls: u64, closed: bool) {
        let cost = start.elapsed().as_nanos() as u64;
        let mut job = super::held(&self.job);
        let i = job.next;
        let Some(c) = job.chunks.get_mut(i) else {
            return;
        };
        c.cost = cost.max(1);
        job.next += 1;
        job.calls += calls;
        if closed && job.next == job.chunks.len() {
            job.end = now();
            let mut queue = super::held(&JOBS);
            if queue.len() < 4096 {
                queue.push((self.frame, std::mem::take(&mut *job)))
            }
        }
    }
}
// FIFO or longest estimated remaining work among ready recordings. The latter
// is an oracle bound for comparison, not an available production heuristic.
fn run(jobs: &[Job], workers: usize, longest: bool) -> u64 {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    let mut pending = BinaryHeap::new();
    let mut ready = BinaryHeap::new();
    let mut cores = vec![0u64; workers];
    let mut left: Vec<u64> = jobs
        .iter()
        .map(|j| j.chunks.iter().map(|c| c.cost).sum())
        .collect();
    for (i, j) in jobs.iter().enumerate() {
        pending.push(Reverse((j.chunks[0].ready, i, 0usize)));
    }
    let Some(&Reverse((first, _, _))) = pending.peek() else {
        return 0;
    };
    while !pending.is_empty() || !ready.is_empty() {
        let at = cores.iter_mut().min().unwrap();
        if ready.is_empty() {
            *at = (*at).max(pending.peek().unwrap().0.0);
        }
        while let Some(&Reverse((t, i, n))) = pending.peek() {
            if t > *at {
                break;
            }
            pending.pop();
            ready.push((if longest { left[i] } else { 0 }, Reverse((t, i, n))));
        }
        let (_, Reverse((released, i, n))) = ready.pop().unwrap();
        *at = (*at).max(released);
        let job = &jobs[i];
        *at += job.chunks[n].cost;
        left[i] -= job.chunks[n].cost;
        if let Some(c) = job.chunks.get(n + 1) {
            pending.push(Reverse(((*at).max(c.ready), i, n + 1)))
        }
    }
    cores.into_iter().max().unwrap() - first
}
pub(super) fn frame() {
    if !enabled() {
        return;
    }
    let frame = FRAME.fetch_add(1, Relaxed);
    if frame % 120 != 64 {
        return;
    }
    let captured = std::mem::take(&mut *super::held(&JOBS));
    let jobs: Vec<_> = captured
        .into_iter()
        .filter(|(f, _)| *f + 4 == frame)
        .map(|(_, j)| j)
        .collect();
    if jobs.is_empty() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("ridge-replay".into())
        .spawn(move || {
            let first = jobs.iter().map(|j| j.chunks[0].ready).min().unwrap();
            let elapsed_us = (jobs.iter().map(|j| j.end).max().unwrap() - first) / 1000;
            let calls: u64 = jobs.iter().map(|j| j.calls).sum();
            let longest_us = jobs
                .iter()
                .map(|j| j.chunks.iter().map(|c| c.cost).sum::<u64>())
                .max()
                .unwrap()
                / 1000;
            let modeled =
                [3, 4, 6, 8].map(|n| (n, run(&jobs, n, false) / 1000, run(&jobs, n, true) / 1000));
            tracing::info!(
                frame = frame - 4,
                lists = jobs.len(),
                calls,
                elapsed_us,
                longest_us,
                ?modeled,
                "ridge schedule replay (workers, FIFO us, longest us)"
            );
        });
}
#[test]
fn respects_releases_and_serial_dependencies() {
    let j = |r, c| Job {
        chunks: vec![Chunk { ready: r, cost: c }],
        ..Job::default()
    };
    let mut a = j(100, 6);
    a.chunks.push(Chunk {
        ready: 102,
        cost: 5,
    });
    let jobs = [a, j(101, 6), j(119, 4)];
    for n in [1, 3, 4, 6, 8] {
        assert_eq!(run(&jobs, n, false), 23);
        assert_eq!(run(&jobs, n, true), 23);
    }
    let batch = [j(1, 1), j(1, 1), j(1, 6)];
    assert_eq!(run(&batch, 2, false), 7);
    assert_eq!(run(&batch, 2, true), 6);
    assert_eq!(run(&batch, 1, false), 8);
    assert_eq!(run(&[j(5000, 3), j(5000, 99)], 2, false), 99);
}
