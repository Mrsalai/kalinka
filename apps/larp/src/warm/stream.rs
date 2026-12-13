//! Keep at most two jobs per thread outstanding in each child. A slow
//! creation occupies a single slot, even while other threads finish many
//! jobs. Replies may arrive out of order and must match an outstanding ID.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::sync::{Mutex, mpsc::Sender};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use larp_gpu::pipeline::warm::WarmIndex;

use super::{
    Outcome, RECYCLE_AFTER, RETIRE_BELOW, available_memory, charge_job, close_worker, spawn_worker,
};

pub(super) struct Queue {
    todo: VecDeque<usize>,
    // A driver failure doesn't say which job caused it. Replay unanswered
    // IDs one at a time so a second failure identifies just that one job.
    retry: VecDeque<usize>,
}

impl Queue {
    pub(super) fn new(compute: Vec<usize>, graphics: Vec<usize>) -> Self {
        let mut todo = VecDeque::with_capacity(compute.len() + graphics.len());
        todo.extend(compute);
        todo.extend(graphics);
        Self {
            todo,
            retry: VecDeque::new(),
        }
    }

    fn empty(&self) -> bool {
        self.todo.is_empty() && self.retry.is_empty()
    }
}

#[derive(Default)]
struct Window {
    pending: Vec<usize>,
    isolated: bool,
    attempts: usize,
}

impl Window {
    fn refill(&mut self, queue: &mut Queue, capacity: usize) -> &[usize] {
        let offset = self.pending.len();
        if offset == 0 {
            self.isolated = false;
            if let Some(job) = queue.retry.pop_front() {
                self.isolated = true;
                self.pending.push(job);
                return &self.pending;
            }
        }
        if !self.isolated {
            self.pending
                .extend(queue.todo.drain(..queue.todo.len().min(capacity - offset)));
        }
        &self.pending[offset..]
    }

    fn record(&mut self, idx: usize, result: Outcome) -> Result<()> {
        let pos = self
            .pending
            .iter()
            .position(|&v| v == idx)
            .context("unexpected or duplicate job ID")?;
        self.pending.swap_remove(pos);
        self.attempts += charge_job(result);
        Ok(())
    }

    fn recover(self, queue: &mut Queue, updates: &Sender<Outcome>) {
        if self.isolated && !self.pending.is_empty() {
            let _ = updates.send(Outcome::Failed);
        } else {
            queue.retry.extend(self.pending);
        }
    }
}

struct Activity<'a> {
    index: Option<&'a WarmIndex>,
    began: Instant,
    last: Instant,
    busy_us: Vec<u64>,
    completed: usize,
}

impl Activity<'_> {
    fn new(threads: usize) -> Self {
        let now = Instant::now();
        Self {
            index: None,
            began: now,
            last: now,
            busy_us: vec![0; threads],
            completed: 0,
        }
    }

    // Time spent on completed jobs, including driver waits. This is not
    // CPU utilization. At shutdown every result has been accounted for.
    fn log(&mut self, id: usize) {
        let elapsed = self.began.elapsed().as_secs_f64().max(0.000001);
        let slots = self
            .busy_us
            .iter()
            .map(|&us| format!("{:.0}%", us as f64 / (elapsed * 10_000.0)))
            .collect::<Vec<_>>()
            .join(" ");
        println!(
            "Warm worker {id}: {} jobs in {elapsed:.1}s, time on completed jobs per thread [{slots}]",
            self.completed
        );
        self.last = Instant::now();
    }

    fn reply(&mut self, line: &str, window: &mut Window) -> Result<Outcome> {
        let mut fields = line.split_ascii_whitespace();
        ensure!(fields.next() == Some("R"), "missing worker result");
        let idx = fields.next().context("missing job ID")?.parse()?;
        let result = match fields.next() {
            Some("S") => Outcome::Skipped,
            Some("C") => Outcome::Compiled,
            Some("E") => Outcome::Failed,
            _ => anyhow::bail!("unknown worker result"),
        };
        let micros: u64 = fields.next().context("missing job time")?.parse()?;
        let slot: usize = fields.next().context("missing thread ID")?.parse()?;
        let busy = self.busy_us.get_mut(slot).context("invalid thread ID")?;
        let name = fields.next();
        if let Some(n) = name {
            ensure!(!matches!(result, Outcome::Failed) && fields.next().is_none() &&
                (n == "-" || (n.len() == 32 && n.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))),
                "invalid driver blob name");
        }
        window.record(idx, result)?;
        if let (Some(index), Some(name)) = (self.index, name) {
            index.record(idx, name);
        }
        *busy = busy.saturating_add(micros);
        self.completed += 1;
        Ok(result)
    }
}

struct Coordinator<'a> {
    id: usize,
    threads: usize,
    queue: &'a Mutex<Queue>,
    updates: &'a Sender<Outcome>,
}

impl Coordinator<'_> {
    fn queue(&self) -> std::sync::MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn drive(
        &self,
        window: &mut Window,
        activity: &mut Activity,
        mut input: impl Write,
        mut output: impl BufRead,
    ) -> Result<()> {
        let mut reply = String::new();
        let mut request = Vec::with_capacity(128);
        let mut draining = false;
        loop {
            if !draining && window.pending.len() <= self.threads {
                draining = window.attempts >= RECYCLE_AFTER
                    || (self.id != 0 && available_memory().is_some_and(|n| n < RETIRE_BELOW));
                if !draining {
                    let next = window.refill(&mut self.queue(), self.threads * 2);
                    if !next.is_empty() {
                        request.clear();
                        for (i, idx) in next.iter().enumerate() {
                            if i > 0 {
                                request.push(b',');
                            }
                            write!(request, "{idx}")?;
                        }
                        request.push(b'\n');
                        input.write_all(&request)?;
                        input.flush()?;
                    }
                }
            }
            if window.pending.is_empty() {
                return Ok(());
            }
            reply.clear();
            ensure!(
                output.read_line(&mut reply)? > 0,
                "worker exited with outstanding jobs"
            );
            let result = activity.reply(&reply, window)?;
            let _ = self.updates.send(result);
            if activity.last.elapsed() >= Duration::from_secs(30) {
                activity.log(self.id);
            }
        }
    }
}

pub(super) fn run(
    exe: &Path,
    id: usize,
    threads: usize,
    queue: &Mutex<Queue>,
    updates: Sender<Outcome>,
    index: &WarmIndex,
) {
    let coordinator = Coordinator {
        id,
        threads,
        queue,
        updates: &updates,
    };
    while !coordinator.queue().empty() {
        if id != 0 && available_memory().is_some_and(|n| n < RETIRE_BELOW) {
            eprintln!("worker {id}: retiring under memory pressure");
            return;
        }
        let mut child = match spawn_worker(exe, threads, index.index_only) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("worker {id}: failed to start: {e:#}");
                return;
            }
        };
        let mut window = Window::default();
        let mut activity = Activity::new(threads);
        activity.index = Some(index);
        // Drop both pipe ends before waiting, including on protocol errors.
        // The child drains its pool and flushes its blob writer on EOF.
        let result = coordinator.drive(
            &mut window,
            &mut activity,
            child.stdin.take().unwrap(),
            BufReader::new(child.stdout.take().unwrap()),
        );
        if activity.completed != 0 {
            activity.log(id);
        }
        close_worker(child);
        if let Err(e) = result {
            eprintln!(
                "worker {id}: {e:#}, recovering {} job(s)",
                window.pending.len()
            );
            window.recover(&mut coordinator.queue(), &updates);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn plan(n: usize) -> Mutex<Queue> {
        Mutex::new(Queue {
            todo: (0..n).collect(),
            retry: VecDeque::new(),
        })
    }

    #[test]
    fn a_slow_job_does_not_hold_up_the_next_line() {
        let queue = plan(8);
        let (updates, events) = mpsc::channel();
        let worker = Coordinator {
            id: 0,
            threads: 2,
            queue: &queue,
            updates: &updates,
        };
        let mut window = Window::default();
        let mut activity = Activity::new(2);
        let mut requests = Vec::new();
        // Thread 0 stays busy on the very first job until the end. Every
        // result must refer to a job already dispatched by the coordinator.
        let replies = b"R 1 S 10 1\nR 2 S 10 1\nR 3 C 10 1\nR 4 S 10 1\nR 5 E 10 1\nR 6 S 10 1\nR 7 C 10 1\nR 0 C 95 0\n";
        worker
            .drive(&mut window, &mut activity, &mut requests, &replies[..])
            .unwrap();
        assert_eq!(requests, b"0,1,2,3\n4,5\n6,7\n");
        assert_eq!(events.try_iter().count(), 8);
        assert_eq!(window.attempts, 4);
        assert_eq!(activity.busy_us, [95, 70]);
        assert!(window.pending.is_empty() && worker.queue().empty());
    }

    #[test]
    fn interrupted_work_is_replayed_alone_and_only_once() {
        let queue = plan(5);
        let (updates, events) = mpsc::channel();
        let worker = Coordinator {
            id: 0,
            threads: 2,
            queue: &queue,
            updates: &updates,
        };
        let mut activity = Activity::new(2);
        let mut window = Window::default();
        assert!(
            worker
                .drive(
                    &mut window,
                    &mut activity,
                    std::io::sink(),
                    &b"R 1 C 1 0\n"[..]
                )
                .is_err()
        );
        window.recover(&mut worker.queue(), &updates);
        assert_eq!(worker.queue().retry.len(), 3);
        // The retry also crashes. Only this one ID should be a failure.
        let mut retry = Window::default();
        let mut requests = Vec::new();
        assert!(
            worker
                .drive(&mut retry, &mut activity, &mut requests, std::io::empty())
                .is_err()
        );
        assert_eq!(requests, b"0\n");
        retry.recover(&mut worker.queue(), &updates);
        assert_eq!(worker.queue().retry.len(), 2);
        let mut retry = Window::default();
        let input = b"R 3 S 2 0\nR 2 C 2 1\nR 4 S 1 1\n";
        worker
            .drive(&mut retry, &mut activity, &mut requests, &input[..])
            .unwrap();
        assert_eq!(requests, b"0\n3\n2\n4\n");
        let results: Vec<_> = events.try_iter().collect();
        assert_eq!(results.len(), 5);
        assert_eq!(
            results
                .iter()
                .filter(|r| matches!(r, Outcome::Failed))
                .count(),
            1
        );
    }

    #[test]
    fn bad_results_cannot_inflate_the_totals() {
        let mut activity = Activity::new(2);
        let mut window = Window {
            pending: vec![42],
            ..Window::default()
        };
        for line in ["R 42 C 1 2", "R 43 C 1 0", "R 42 ! 1 0", "R 42 C", "R 42 C 1 0 invalid", "R 42 E 1 0 -", "DONE"] {
            assert!(activity.reply(line, &mut window).is_err());
        }
        assert_eq!(window.pending, [42]);
        activity.reply("R 42 C 1 0", &mut window).unwrap();
        assert!(activity.reply("R 42 C 1 0", &mut window).is_err());
        assert_eq!(activity.completed, 1);
    }

    #[test]
    fn recycling_drains_outstanding_work_and_keeps_the_rest_queued() {
        let queue = plan(8);
        let (updates, events) = mpsc::channel();
        let worker = Coordinator {
            id: 0,
            threads: 2,
            queue: &queue,
            updates: &updates,
        };
        let mut window = Window {
            attempts: RECYCLE_AFTER - 1,
            ..Window::default()
        };
        let replies = b"R 0 C 8 0\nR 1 S 1 1\nR 3 S 1 0\nR 2 C 2 1\n";
        let mut requests = Vec::new();
        worker
            .drive(
                &mut window,
                &mut Activity::new(2),
                &mut requests,
                &replies[..],
            )
            .unwrap();
        assert_eq!(requests, b"0,1,2,3\n");
        assert_eq!(events.try_iter().count(), 4);
        assert!(window.pending.is_empty());
        assert_eq!(worker.queue().todo, [4, 5, 6, 7]);
    }
}
