//! A steal transfers the right to schedule a task. Only the numeric task
//! id crosses threads. The carrier that owns the coroutine must also
//! resume it because suspended frames can cache thread-local addresses.

use super::{lock_mutex, LightweightWorkerCoordinator};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

pub(super) const SLICE: Duration = Duration::from_millis(5);

#[derive(Default)]
pub(super) struct DispatchQueue {
    available: AtomicUsize,
    /// Only the carrier consumes grants. A thief can append another
    /// grant, but cannot invalidate the id observed by the carrier.
    oldest_grant: AtomicU64,
    queue: Mutex<Dispatches>,
}

#[derive(Default)]
struct Dispatches {
    /// In the same order as the preempted tasks on this carrier's ready
    /// list. Each ticket expires when its task reaches the front.
    offered: VecDeque<u64>,
    /// A thief issues the dispatch back to the carrier before releasing
    /// the mutex. The carrier never has to wait for a busy thief.
    granted: VecDeque<(u64, usize)>,
}

impl DispatchQueue {
    pub(super) fn has_work(&self) -> bool {
        self.available.load(Ordering::SeqCst) != 0
    }

    pub(super) fn oldest_grant(&self) -> Option<u64> {
        // The coordinator allocates task ids starting at one.
        let id = self.oldest_grant.load(Ordering::Acquire);
        (id != 0).then_some(id)
    }

    pub(super) fn offer(&self, task: u64) {
        let mut queue = lock_mutex(&self.queue);
        queue.offered.push_back(task);
        self.available.store(queue.offered.len(), Ordering::SeqCst);
    }

    fn steal(&self, thief: usize) -> bool {
        if !self.has_work() {
            return false;
        }
        let mut queue = lock_mutex(&self.queue);
        let Some(task) = queue.offered.pop_front() else {
            return false;
        };
        queue.granted.push_back((task, thief));
        if queue.granted.len() == 1 {
            self.oldest_grant.store(task, Ordering::Release);
        }
        self.available.store(queue.offered.len(), Ordering::SeqCst);
        true
    }

    /// A local dispatch races a thief under one lock. Neither side can
    /// duplicate a grant or leave an old one for a later slice.
    pub(super) fn dispatch(&self, task: u64, carrier: usize) -> usize {
        let mut queue = lock_mutex(&self.queue);
        if let Some((id, worker)) = queue.granted.pop_front() {
            assert_eq!(id, task);
            self.oldest_grant.store(
                queue.granted.front().map_or(0, |&(id, _)| id),
                Ordering::Release,
            );
            worker
        } else {
            assert_eq!(queue.offered.pop_front(), Some(task));
            self.available.store(queue.offered.len(), Ordering::SeqCst);
            carrier
        }
    }
}

impl LightweightWorkerCoordinator {
    pub(super) fn steal_dispatch(&self, thief: usize) -> bool {
        let count = self.inboxes.len();
        (1..count).any(|offset| {
            self.inboxes[(thief + offset) % count]
                .dispatches
                .steal(thief)
        })
    }
}
