use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::Error;

type Job = Box<dyn FnOnce() + Send>;

/// How a job reports that it is still moving, and learns that nobody waits for it.
#[derive(Default)]
pub struct Token {
    progress: AtomicU64,
    /// Taken by whichever side finishes first: the job, or the watchdog giving up.
    settled: Mutex<bool>,
    abandoned: AtomicBool,
}

impl Token {
    pub fn tick(&self) {
        self.progress.fetch_add(1, Ordering::Relaxed);
    }

    pub fn is_abandoned(&self) -> bool {
        self.abandoned.load(Ordering::Relaxed)
    }

    /// Runs `step` only if the watchdog has not given up, and stops it from
    /// giving up afterwards. Used for the rename that makes a copy visible.
    pub fn commit<T>(&self, step: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        let mut settled = self.settled.lock().unwrap();
        if *settled {
            return Err(io::Error::other("given up"));
        }
        *settled = true;
        drop(settled);
        step()
    }
}

#[derive(Debug)]
pub enum JobError {
    Io(io::Error),
    Stalled,
    Crashed,
}

impl std::fmt::Display for JobError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => e.fmt(f),
            Self::Stalled => f.write_str("no progress, skipped"),
            Self::Crashed => f.write_str("internal error while handling this file"),
        }
    }
}

/// Runs disk work on another thread and gives up on it when it stops moving.
///
/// A thread stuck inside the kernel cannot be killed. It is left behind and a
/// fresh one takes over, so one bad file never blocks the rest.
pub struct Worker {
    jobs: Sender<Job>,
    stall: Duration,
    stalls_left: u32,
}

const MAX_STALLS: u32 = 5;

fn spawn() -> Sender<Job> {
    let (jobs, inbox) = mpsc::channel::<Job>();
    std::thread::spawn(move || inbox.into_iter().for_each(|job| job()));
    jobs
}

impl Worker {
    pub fn new(stall: Duration) -> Self {
        Self {
            jobs: spawn(),
            stall,
            stalls_left: MAX_STALLS,
        }
    }

    pub fn run<T: Send + 'static>(
        &mut self,
        job: impl FnOnce(&Token) -> io::Result<T> + Send + 'static,
    ) -> Result<T, JobError> {
        self.run_for(self.stall, job)
    }

    pub fn run_for<T: Send + 'static>(
        &mut self,
        stall: Duration,
        job: impl FnOnce(&Token) -> io::Result<T> + Send + 'static,
    ) -> Result<T, JobError> {
        let token = Arc::new(Token::default());
        let (done, result) = mpsc::channel();
        let theirs = token.clone();
        let boxed: Job = Box::new(move || {
            let _ = done.send(job(&theirs));
        });
        if let Err(mpsc::SendError(boxed)) = self.jobs.send(boxed) {
            self.jobs = spawn();
            let _ = self.jobs.send(boxed);
        }
        let (mut seen, mut since) = (0, Instant::now());
        loop {
            match result.recv_timeout(stall.saturating_sub(since.elapsed())) {
                Ok(value) => return value.map_err(JobError::Io),
                Err(RecvTimeoutError::Disconnected) => {
                    self.jobs = spawn();
                    return Err(JobError::Crashed);
                }
                Err(RecvTimeoutError::Timeout) => {
                    let now = token.progress.load(Ordering::Relaxed);
                    if now != seen {
                        (seen, since) = (now, Instant::now());
                        continue;
                    }
                    let mut settled = token.settled.lock().unwrap();
                    if !*settled {
                        *settled = true;
                        token.abandoned.store(true, Ordering::Relaxed);
                    }
                    self.jobs = spawn();
                    self.stalls_left = self.stalls_left.saturating_sub(1);
                    return Err(JobError::Stalled);
                }
            }
        }
    }

    /// After several stalls the disk is the problem, not the files.
    pub fn check_alive(&self, at: impl Into<PathBuf>) -> Result<(), Error> {
        if self.stalls_left == 0 {
            return Err(Error::DiskNotResponding(at.into()));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread::sleep;

    const STALL: Duration = Duration::from_millis(150);

    #[test]
    fn a_stuck_job_does_not_block_the_next_one() {
        let mut worker = Worker::new(STALL);
        let started = Instant::now();
        let stuck = worker.run(|_| {
            sleep(Duration::from_secs(5));
            Ok(())
        });
        assert!(matches!(stuck, Err(JobError::Stalled)));
        assert_eq!(worker.run(|_| Ok(7)).unwrap(), 7);
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn slow_but_moving_is_fine() {
        let mut worker = Worker::new(STALL);
        let result = worker.run(|token| {
            for _ in 0..10 {
                sleep(Duration::from_millis(50));
                token.tick();
            }
            Ok("done")
        });
        assert_eq!(result.unwrap(), "done");
    }

    #[test]
    fn an_abandoned_job_cannot_commit() {
        let mut worker = Worker::new(STALL);
        let (tell, told) = mpsc::channel();
        let result = worker.run(move |token| {
            sleep(Duration::from_millis(500));
            let _ = tell.send(token.commit(|| Ok(())).is_err() && token.is_abandoned());
            Ok(())
        });
        assert!(matches!(result, Err(JobError::Stalled)));
        assert!(told.recv_timeout(Duration::from_secs(3)).unwrap());
    }

    #[test]
    fn a_dead_disk_ends_the_run() {
        let mut worker = Worker::new(Duration::from_millis(20));
        for _ in 0..MAX_STALLS {
            worker.check_alive("x").unwrap();
            let _ = worker.run(|_| {
                sleep(Duration::from_millis(200));
                Ok(())
            });
        }
        assert!(worker.check_alive("x").is_err());
    }

    #[test]
    fn a_panic_is_contained() {
        let mut worker = Worker::new(STALL);
        let result = worker.run(|_| -> io::Result<()> { panic!("expected in this test") });
        assert!(matches!(result, Err(JobError::Crashed)));
        assert!(worker.run(|_| Ok(())).is_ok());
    }
}
