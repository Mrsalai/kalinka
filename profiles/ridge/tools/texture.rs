#![allow(dead_code)]
use std::{
    hint::black_box,
    sync::{Condvar, Mutex},
    time::Instant,
};
#[path = "../../../crates/larp-gpu/src/texevents/drain.rs"]
mod drain;
extern crate self as tracing;
#[macro_export]
macro_rules! info {($($arg:tt)*)=>{{let _=format_args!($($arg)*);}}}
mod ridge {
    pub fn seq() -> u64 {
        4
    }
    pub fn frame_id() -> u64 {
        4
    }
}
#[path = "../../../crates/larp-gpu/src/host/ridge_prep.rs"]
mod ridge_prep;
enum Bytes {
    Waiting,
    Reading,
    Read,
    Dropped,
}
struct Late {
    state: Mutex<Bytes>,
    settled: Condvar,
    budget: u64,
}
impl Late {
    fn state(&self) -> std::sync::MutexGuard<'_, Bytes> {
        self.state.lock().unwrap()
    }
    fn new(budget: u64, state: Bytes) -> Self {
        Self {
            state: Mutex::new(state),
            settled: Condvar::new(),
            budget,
        }
    }
    fn complete(&self, bytes: Bytes) {
        *self.state() = bytes;
        self.settled.notify_all();
    }
}
#[derive(Default)]
struct DrainStats {
    reads: u64,
    wait_us: u64,
    read_us: u64,
}
include!(concat!(env!("RIDGE_BENCH"), "/claim.rs"));
fn work(n: u64) {
    let t = Instant::now();
    while t.elapsed().as_micros() < n as u128 {
        std::hint::spin_loop();
    }
}
fn read_claimed(l: &Late, _: bool) {
    work(l.budget);
    let mut s = l.state();
    if matches!(*s, Bytes::Reading) {
        *s = Bytes::Read;
    }
    drop(s);
    l.settled.notify_all();
}
#[test]
fn release_wins_and_quota_retries() {
    for (outcome, reads) in [(Bytes::Dropped, 0), (Bytes::Waiting, 1), (Bytes::Read, 0)] {
        let l = Late::new(1, Bytes::Reading);
        let mut stats = DrainStats::default();
        assert!(!read_late(&l, true, false, Some(&mut stats)));
        l.complete(outcome);
        assert!(read_late(&l, true, true, Some(&mut stats)));
        assert_eq!(stats.reads, reads);
    }
}
fn schedule<const FIFO: bool>(n: usize, new: bool) -> f64 {
    let mut jobs = vec![Late::new(650, Bytes::Reading)];
    jobs.extend((0..n).map(|_| Late::new(100, Bytes::Waiting)));
    let go = std::sync::Barrier::new(2);
    std::thread::scope(|s| {
        let t = s.spawn(|| {
            go.wait();
            read_claimed(&jobs[0], false);
            if FIFO {
                for l in &jobs[1..] {
                    read_late(l, false, false, None);
                }
            }
        });
        let mut stats = DrainStats::default();
        go.wait();
        let start = Instant::now();
        if new {
            drain::assist(
                &jobs,
                |a, b| std::ptr::eq(a, b),
                |l, wait| read_late(l, true, wait, Some(&mut stats)),
            )
        } else {
            for l in &jobs {
                read_late(l, true, true, None);
            }
        }
        let dt = start.elapsed().as_secs_f64() * 1e6;
        t.join().unwrap();
        assert!(jobs.iter().all(|l| matches!(*l.state(), Bytes::Read)));
        dt
    })
}
fn linger(n: usize, new: bool) -> f64 {
    let mut old = Vec::new();
    let mut fast = drain::Lingers::new();
    for i in 0..n as u64 {
        old.push((i, 1, i, i));
        fast.push(i, 1, i, i);
    }
    let old = Mutex::new(old);
    let fast = Mutex::new(fast);
    let start = Instant::now();
    for _ in 0..40 {
        let f = black_box(2);
        let done = black_box(n as u64);
        if new {
            if fast.lock().unwrap().may_expire(done, f, 2) {
                black_box(fast.lock().unwrap().expire(done, f, 2, |_| false));
            }
        } else {
            let mut all = old.lock().unwrap();
            let mut i = 0;
            let mut over = Vec::new();
            while i < all.len() {
                let (number, since, handle, t) = all[i];
                if number <= done && since + 2 <= f {
                    all.swap_remove(i);
                    over.push((handle, t));
                } else {
                    i += 1;
                }
            }
            black_box(over);
        }
    }
    start.elapsed().as_secs_f64() * 1e6
}
fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}
fn run(label: &str, n: usize, test: fn(usize, bool) -> f64) {
    let mut a = vec![];
    let mut b = vec![];
    let mut d = vec![];
    for i in 0..41 {
        let rev = i % 2 == 0;
        let x = test(n, rev);
        let y = test(n, !rev);
        let (old, new) = if rev { (y, x) } else { (x, y) };
        if i >= 6 {
            a.push(old);
            b.push(new);
            d.push(new - old)
        }
    }
    println!(
        "{label},{n},{:.2},{:.2},{:.2}",
        median(a),
        median(b),
        median(d)
    );
}
fn main() {
    println!("test,n,old_us,new_us,paired_us");
    for n in [0, 2, 6, 12] {
        run("worker650us+N100us", n, schedule::<false>);
        run("fifo650us+N100us", n, schedule::<true>);
    }
    for n in [1, 32, 256, 1024, 4096] {
        run("linger40", n, linger);
    }
}
