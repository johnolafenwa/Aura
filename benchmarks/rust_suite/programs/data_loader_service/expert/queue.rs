//! A bounded queue between a lane and its rank. Once it is full, the lane is
//! woken only when half of it is empty, which saves most of the switches
//! between threads.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

struct State<T> {
    items: VecDeque<T>,
    /// Set when either side is gone.
    closed: bool,
    lane_waits: bool,
    rank_waits: bool,
}

struct Shared<T> {
    state: Mutex<State<T>>,
    room: Condvar,
    item: Condvar,
    size: usize,
}

impl<T> Shared<T> {
    fn lock(&self) -> MutexGuard<'_, State<T>> {
        self.state
            .lock()
            .expect("nothing panics while it holds a queue")
    }

    fn close(&self) {
        self.lock().closed = true;
        self.room.notify_one();
        self.item.notify_one();
    }
}

pub struct Sender<T>(Arc<Shared<T>>);
pub struct Receiver<T>(Arc<Shared<T>>);

pub fn queue<T>(size: usize) -> (Sender<T>, Receiver<T>) {
    let state = State {
        items: VecDeque::new(),
        closed: false,
        lane_waits: false,
        rank_waits: false,
    };
    let shared = Shared {
        state: Mutex::new(state),
        room: Condvar::new(),
        item: Condvar::new(),
        size,
    };
    let shared = Arc::new(shared);
    (Sender(shared.clone()), Receiver(shared))
}

impl<T> Sender<T> {
    /// Waits for room and adds an item. Tells whether someone may still take it.
    pub fn send(&self, item: T) -> bool {
        let mut state = self.0.lock();
        if state.items.len() >= self.0.size {
            state.lane_waits = true;
            while state.items.len() > self.0.size / 2 && !state.closed {
                state = self
                    .0
                    .room
                    .wait(state)
                    .expect("nothing panics while it holds a queue");
            }
            state.lane_waits = false;
        }
        if state.closed {
            return false;
        }
        state.items.push_back(item);
        if state.rank_waits {
            drop(state);
            self.0.item.notify_one();
        }
        true
    }
}

impl<T> Receiver<T> {
    pub fn is_empty(&self) -> bool {
        let state = self.0.lock();
        state.items.is_empty() && !state.closed
    }

    /// Waits for the next item. Gives nothing once the sender is gone.
    pub fn receive(&self) -> Option<T> {
        let mut state = self.0.lock();
        while state.items.is_empty() && !state.closed {
            state.rank_waits = true;
            state = self
                .0
                .item
                .wait(state)
                .expect("nothing panics while it holds a queue");
        }
        state.rank_waits = false;
        let item = state.items.pop_front();
        if state.lane_waits && state.items.len() <= self.0.size / 2 {
            drop(state);
            self.0.room.notify_one();
        }
        item
    }
}

impl<T> Drop for Sender<T> {
    fn drop(&mut self) {
        self.0.close();
    }
}

impl<T> Drop for Receiver<T> {
    fn drop(&mut self) {
        self.0.close();
    }
}
