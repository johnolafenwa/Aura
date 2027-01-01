//! Says which function a slow proof is working on. Each query has a limit,
//! but a function can hold many checks that run into it, and without a word
//! a run that takes minutes looks as if it never ends.

use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::mir::MirFunction;

/// How long a function may take before the first notice. Each later one
/// comes after twice the time of the last.
const FIRST: Duration = Duration::from_secs(10);

/// A thread that reports the function being proved when it takes long. It
/// ends when the value is dropped.
pub(super) struct Notices {
    shared: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<()>>,
}

#[derive(Default)]
struct Shared {
    work: Mutex<Work>,
    changed: Condvar,
}

#[derive(Default)]
struct Work {
    /// The function with where it stands, and when its proof began.
    function: Option<(String, Instant)>,
    done: bool,
}

impl Notices {
    pub(super) fn start() -> Self {
        Self::with(FIRST, |notice| eprintln!("{notice}"))
    }

    fn with(first: Duration, say: impl Fn(String) + Send + 'static) -> Self {
        let shared = Arc::new(Shared::default());
        let watched = Arc::clone(&shared);
        // Without the thread the proofs run as well, only silently.
        let thread = std::thread::Builder::new()
            .name("aura-verify-notices".to_string())
            .spawn(move || watch(&watched, first, say))
            .ok();
        Self { shared, thread }
    }

    /// The proofs of `function`, which the report calls `name`, begin.
    pub(super) fn working_on(&self, name: &str, function: &MirFunction) {
        let line = function.span.line;
        self.begin(match &function.source_path {
            Some(path) => format!("`{name}` ({path}:{line})"),
            None => format!("`{name}` (line {line})"),
        });
    }

    fn begin(&self, function: String) {
        let mut work = self
            .shared
            .work
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        work.function = Some((function, Instant::now()));
        drop(work);
        self.shared.changed.notify_one();
    }
}

impl Drop for Notices {
    fn drop(&mut self) {
        let mut work = self
            .shared
            .work
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        work.done = true;
        drop(work);
        self.shared.changed.notify_one();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn watch(shared: &Shared, first: Duration, say: impl Fn(String)) {
    let mut work = shared.work.lock().unwrap_or_else(PoisonError::into_inner);
    // When the proof the next notice is about began, and how long it may
    // take before that notice.
    let mut current: Option<Instant> = None;
    let mut after = first;
    while !work.done {
        let began = work.function.as_ref().map(|(_, began)| *began);
        if began != current {
            current = began;
            after = first;
        }
        let Some((function, began)) = &work.function else {
            work = shared
                .changed
                .wait(work)
                .unwrap_or_else(PoisonError::into_inner);
            continue;
        };
        let taken = began.elapsed();
        if taken >= after {
            say(format!(
                "aura: still proving {function} after {} s",
                taken.as_secs()
            ));
            after = taken * 2;
        }
        let left = after.saturating_sub(taken);
        work = shared
            .changed
            .wait_timeout(work, left)
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn a_function_that_takes_long_is_named_until_the_next_one_starts() {
        let (send, notices) = mpsc::channel();
        let watch = Notices::with(Duration::from_millis(20), move |notice| {
            let _ = send.send(notice);
        });
        watch.begin("`slow` (line 4)".to_string());
        for _ in 0..2 {
            let notice = notices
                .recv_timeout(Duration::from_secs(20))
                .expect("a notice");
            assert!(
                notice.starts_with("aura: still proving `slow` (line 4) after "),
                "{notice}"
            );
        }
        watch.begin("`next` (line 9)".to_string());
        let found = std::iter::from_fn(|| notices.recv_timeout(Duration::from_secs(20)).ok())
            .any(|notice| notice.contains("`next` (line 9)"));
        assert!(found);
        // Dropping it ends the thread, and with it the sender.
        drop(watch);
        while notices.try_recv().is_ok() {}
        assert_eq!(notices.try_recv(), Err(mpsc::TryRecvError::Disconnected));
    }

    #[test]
    fn a_quick_function_is_not_named() {
        let (send, notices) = mpsc::channel();
        let watch = Notices::with(Duration::from_secs(3600), move |notice| {
            let _ = send.send(notice);
        });
        watch.begin("`quick` (line 1)".to_string());
        drop(watch);
        assert!(notices.recv().is_err());
    }
}
