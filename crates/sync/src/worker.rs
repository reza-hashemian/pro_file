use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::Error;

type Job = Box<dyn FnOnce() + Send>;

/// Lets a person pause or cancel the work, also in the middle of a large file.
pub trait Brake: Send + Sync {
    /// Waits while paused. False means cancelled.
    fn go_on(&self) -> bool;
    fn is_paused(&self) -> bool;
    /// So many more bytes of the current file were copied.
    fn copied(&self, _bytes: u64) {}
}

struct Never;

impl Brake for Never {
    fn go_on(&self) -> bool {
        true
    }
    fn is_paused(&self) -> bool {
        false
    }
}

/// How a job reports that it is still moving, and learns that nobody waits for it.
pub struct Token {
    brake: Arc<dyn Brake>,
    progress: AtomicU64,
    /// Taken by whichever side finishes first: the job, or the watchdog giving up.
    settled: Mutex<bool>,
    abandoned: AtomicBool,
}

impl Token {
    pub fn tick(&self) {
        self.progress.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn copied(&self, bytes: u64) {
        self.brake.copied(bytes);
    }

    /// Also waits here while the work is paused.
    pub fn is_abandoned(&self) -> bool {
        if self.abandoned.load(Ordering::Relaxed) || !self.brake.go_on() {
            return true;
        }
        // The watchdog must not count the pause as a stall.
        self.tick();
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
    Cancelled,
}

impl std::fmt::Display for JobError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => e.fmt(f),
            Self::Stalled => f.write_str("no progress, skipped"),
            Self::Crashed => f.write_str("internal error while handling this file"),
            Self::Cancelled => f.write_str("cancelled"),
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
    brake: Arc<dyn Brake>,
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
            brake: Arc::new(Never),
        }
    }

    pub fn with_brake(mut self, brake: Arc<dyn Brake>) -> Self {
        self.brake = brake;
        self
    }

    pub fn is_cancelled(&self) -> bool {
        !self.brake.is_paused() && !self.brake.go_on()
    }

    pub fn run<T: Send + 'static>(
        &mut self,
        job: impl FnOnce(&Token) -> io::Result<T> + Send + 'static,
    ) -> Result<T, JobError> {
        if !self.brake.go_on() {
            return Err(JobError::Cancelled);
        }
        self.run_for(self.stall, job)
    }

    /// Starts even after a cancel, for work that must finish properly.
    pub fn run_for<T: Send + 'static>(
        &mut self,
        stall: Duration,
        job: impl FnOnce(&Token) -> io::Result<T> + Send + 'static,
    ) -> Result<T, JobError> {
        let token = Arc::new(Token {
            brake: self.brake.clone(),
            progress: AtomicU64::new(0),
            settled: Mutex::new(false),
            abandoned: AtomicBool::new(false),
        });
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
                Ok(Err(_)) if self.is_cancelled() => return Err(JobError::Cancelled),
                Ok(value) => return value.map_err(JobError::Io),
                Err(RecvTimeoutError::Disconnected) => {
                    self.jobs = spawn();
                    return Err(JobError::Crashed);
                }
                Err(RecvTimeoutError::Timeout) => {
                    let now = token.progress.load(Ordering::Relaxed);
                    if now != seen || self.brake.is_paused() {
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

    /// Whether to go on after a failure. After several stalls the disk is the
    /// problem, not the files.
    pub fn check_alive(&self, at: impl Into<PathBuf>) -> Result<(), Error> {
        if self.is_cancelled() {
            return Err(Error::Cancelled);
        }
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
        // Longer in all than the limit, and each step far below it: a busy
        // computer can oversleep by a few hundred milliseconds.
        let mut worker = Worker::new(Duration::from_secs(1));
        let result = worker.run(|token| {
            for _ in 0..12 {
                sleep(Duration::from_millis(100));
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
            sleep(Duration::from_millis(1500));
            let _ = tell.send(token.commit(|| Ok(())).is_err() && token.is_abandoned());
            Ok(())
        });
        assert!(matches!(result, Err(JobError::Stalled)));
        assert!(told.recv_timeout(Duration::from_secs(20)).unwrap());
    }

    #[test]
    fn a_dead_disk_ends_the_run() {
        let mut worker = Worker::new(Duration::from_millis(20));
        for _ in 0..MAX_STALLS {
            worker.check_alive("x").unwrap();
            let _ = worker.run(|_| {
                sleep(Duration::from_secs(1));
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

    /// 0 runs, 1 is paused, 2 is cancelled.
    #[derive(Default)]
    struct Hand(std::sync::atomic::AtomicU8);

    impl Brake for Hand {
        fn go_on(&self) -> bool {
            while self.is_paused() {
                std::thread::sleep(Duration::from_millis(1));
            }
            self.0.load(Ordering::SeqCst) == 0
        }
        fn is_paused(&self) -> bool {
            self.0.load(Ordering::SeqCst) == 1
        }
    }

    fn move_hand(hand: &Arc<Hand>, after_ms: u64, to: u8) {
        let hand = hand.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(after_ms));
            hand.0.store(to, Ordering::SeqCst);
        });
    }

    #[test]
    fn a_pause_is_not_a_stall_and_a_cancel_stops_a_running_job() {
        let hand = Arc::new(Hand::default());
        let mut worker = Worker::new(Duration::from_millis(500)).with_brake(hand.clone());
        hand.0.store(1, Ordering::SeqCst);
        move_hand(&hand, 1200, 0);
        let result = worker.run_for(Duration::from_millis(500), |t| Ok(t.is_abandoned()));
        assert!(!result.unwrap());

        move_hand(&hand, 50, 2);
        let result = worker.run(|t| -> io::Result<()> {
            while !t.is_abandoned() {
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(io::Error::other("given up"))
        });
        assert!(matches!(result, Err(JobError::Cancelled)));
        assert!(matches!(worker.check_alive("x"), Err(Error::Cancelled)));
        assert!(matches!(worker.run(|_| Ok(())), Err(JobError::Cancelled)));
        // Saving what is done still works.
        assert!(worker.run_for(Duration::from_secs(1), |_| Ok(())).is_ok());
    }
}
