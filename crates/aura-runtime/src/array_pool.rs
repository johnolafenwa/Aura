//! The threads a large matrix product shares its work with (ADR-0371).
//!
//! [`share`] runs numbered tasks on the calling thread and on helper
//! threads that stay between calls, so a product of tens of microseconds
//! can use several cores. The helpers only ever run the closure they are
//! handed and never call into the Aura runtime.
//!
//! The calling thread never depends on a helper to make progress. It takes
//! tasks like the others, and it waits only for helpers that have already
//! taken one. A call that finds the helpers busy with another product runs
//! all its tasks itself, so products in several Aura tasks do not start
//! more threads than one product may use. In a forked child, where the
//! helpers do not exist, the caller does everything.

use std::any::Any;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::{Duration, Instant};

/// How long a helper looks for the next job, and a caller for the end of
/// one, before it sleeps. The next step of one product, and the next
/// product of one program, usually follow within this time.
const SPIN: Duration = Duration::from_micros(40);
/// Helper threads need only the kernels' frames.
const HELPER_STACK: usize = 512 * 1024;

/// One call of [`share`], as the helpers see it.
#[derive(Copy, Clone)]
struct Job {
    /// The caller's [`Work`]. It lives until the caller has closed the job
    /// and every helper that joined it has left.
    work: *const Work<'static>,
    /// How many more helpers may join.
    seats: usize,
}

// SAFETY: `Work` is `Sync`, and the pointer is only read while the caller
// keeps it alive.
unsafe impl Send for Job {}

struct Work<'a> {
    task: &'a (dyn Fn(usize) + Sync),
    tasks: usize,
    next: AtomicUsize,
    panic: Mutex<Option<Box<dyn Any + Send>>>,
}

impl Work<'_> {
    /// Takes tasks until none are left. A panic ends the job for every
    /// thread, and [`share`] raises it again on the calling thread.
    fn run(&self) {
        let outcome = catch_unwind(AssertUnwindSafe(|| loop {
            let task = self.next.fetch_add(1, Ordering::Relaxed);
            if task >= self.tasks {
                break;
            }
            (self.task)(task);
        }));
        if let Err(payload) = outcome {
            self.next.store(self.tasks, Ordering::Relaxed);
            *lock(&self.panic) = Some(payload);
        }
    }
}

struct State {
    job: Option<Job>,
    /// Helpers waiting on `wake`.
    asleep: usize,
    /// Helpers started so far.
    helpers: usize,
    /// When the last job that could use helpers ended.
    ended: Option<Instant>,
}

impl State {
    /// Whether a short job should use `helpers` helpers. Waking a sleeping
    /// one takes about as long as the job, so that pays only when jobs
    /// follow each other closely enough to keep it awake.
    fn suits_short_job(&self, helpers: usize) -> bool {
        let awake = self.asleep == 0 && self.helpers >= helpers;
        awake || self.ended.is_some_and(|ended| ended.elapsed() < SPIN)
    }
}

struct Pool {
    /// Held by the one call that uses the helpers.
    owner: Mutex<()>,
    state: Mutex<State>,
    wake: Condvar,
    idle: Condvar,
    /// Counts jobs, so a helper can look for a new one without the lock.
    jobs: AtomicU64,
    /// Helpers inside the current job. It changes under the lock and is
    /// read without it.
    active: AtomicUsize,
}

static POOL: Pool = Pool {
    owner: Mutex::new(()),
    state: Mutex::new(State {
        job: None,
        asleep: 0,
        helpers: 0,
        ended: None,
    }),
    wake: Condvar::new(),
    idle: Condvar::new(),
    jobs: AtomicU64::new(0),
    active: AtomicUsize::new(0),
};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Looks at `waiting` until it is false, for at most [`SPIN`].
fn spin_while(waiting: impl Fn() -> bool) {
    let start = Instant::now();
    while waiting() && start.elapsed() < SPIN {
        for _ in 0..16 {
            std::hint::spin_loop();
        }
    }
}

/// Whether a short job should run on `threads` threads now, and not on the
/// calling one alone. A caller that then runs alone reports the end of its
/// job to [`ran_alone`].
pub(crate) fn suits_short_job(threads: usize) -> bool {
    lock(&POOL.state).suits_short_job(threads.saturating_sub(1))
}

/// Notes the end of a short job, so one that follows closely wakes the
/// helpers.
pub(crate) fn ran_alone() {
    lock(&POOL.state).ended = Some(Instant::now());
}

/// Runs `task(0)` to `task(tasks - 1)`, each once, on at most `threads`
/// threads with the calling one among them, and returns when all are done.
/// Which thread runs a task, and in what order, is not fixed.
pub(crate) fn share(threads: usize, tasks: usize, task: &(dyn Fn(usize) + Sync)) {
    let helpers = threads.min(tasks).saturating_sub(1);
    if helpers == 0 {
        return (0..tasks).for_each(task);
    }
    let owner = match POOL.owner.try_lock() {
        Ok(owner) => Some(owner),
        Err(TryLockError::Poisoned(owner)) => Some(owner.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    };
    let Some(_owner) = owner else {
        return (0..tasks).for_each(task);
    };
    let work = Work {
        task,
        tasks,
        next: AtomicUsize::new(0),
        panic: Mutex::new(None),
    };
    POOL.open(&work, helpers);
    work.run();
    POOL.close();
    let panic = lock(&work.panic).take();
    if let Some(payload) = panic {
        resume_unwind(payload);
    }
}

impl Pool {
    fn open(&'static self, work: &Work<'_>, helpers: usize) {
        let mut state = lock(&self.state);
        while state.helpers < helpers {
            let started = std::thread::Builder::new()
                .name("aura-array".to_owned())
                .stack_size(HELPER_STACK)
                .spawn(|| self.help());
            // Without another thread the product is only slower.
            if started.is_err() {
                break;
            }
            state.helpers += 1;
        }
        state.job = Some(Job {
            work: std::ptr::from_ref(work).cast(),
            seats: helpers,
        });
        self.jobs.fetch_add(1, Ordering::Release);
        let sleepers = state.asleep.min(helpers);
        drop(state);
        for _ in 0..sleepers {
            self.wake.notify_one();
        }
    }

    /// Ends the job: no helper joins it any more, and those that did have
    /// left when this returns.
    fn close(&self) {
        lock(&self.state).job = None;
        // The helpers are inside their last task, so this is usually short.
        spin_while(|| self.active.load(Ordering::Acquire) > 0);
        let mut state = lock(&self.state);
        while self.active.load(Ordering::Acquire) > 0 {
            state = self
                .idle
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        state.ended = Some(Instant::now());
    }

    fn help(&self) {
        let mut seen = 0;
        loop {
            spin_while(|| self.jobs.load(Ordering::Acquire) == seen);
            let mut state = lock(&self.state);
            while self.jobs.load(Ordering::Relaxed) == seen {
                state.asleep += 1;
                state = self
                    .wake
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
                state.asleep -= 1;
            }
            seen = self.jobs.load(Ordering::Relaxed);
            let Some(job) = state.job.as_mut().filter(|job| job.seats > 0) else {
                continue;
            };
            job.seats -= 1;
            let work = job.work;
            self.active.fetch_add(1, Ordering::Relaxed);
            drop(state);
            // SAFETY: this helper counts as active, and `close` keeps the
            // caller's `Work` alive until no helper is.
            unsafe { (*work).run() };
            let _state = lock(&self.state);
            if self.active.fetch_sub(1, Ordering::Release) == 1 {
                self.idle.notify_one();
            }
        }
    }
}

#[cfg(test)]
#[path = "array_pool_tests.rs"]
mod tests;
