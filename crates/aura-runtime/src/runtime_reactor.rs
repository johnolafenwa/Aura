//! Persistent polling primitive for the lightweight-task scheduler.
//!
//! The scheduler integration lands separately. Keep the primitive independent
//! of Aura values so it can be exercised without constructing runtime state.
#![allow(dead_code)]

use mio::{Events, Poll, Token, Waker};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};
use std::hash::{BuildHasherDefault, Hasher};
use std::io;
use std::ops::BitOr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[cfg(unix)]
use mio::unix::SourceFd;
#[cfg(unix)]
use std::collections::BTreeSet;
#[cfg(unix)]
use std::os::fd::RawFd;

#[cfg(windows)]
use crate::host_io::RawIo;
#[cfg(windows)]
use crate::socket_watcher::{LocalSocketWaits, SocketWatcher};

const WAKER_TOKEN: Token = Token(0);
const FIRST_FD_TOKEN: usize = 1;
static NEXT_REACTOR_ID: AtomicU64 = AtomicU64::new(1);
const MIN_TIMER_HEAP_COMPACTION_THRESHOLD: usize = 64;
const TIMER_HEAP_LIVE_MULTIPLIER: usize = 2;
const TIMER_HEAP_STALE_ALLOWANCE: usize = 16;
/// A caller's wait shorter than this spins instead of sleeping in the
/// platform poller. Linux `epoll_wait` counts in milliseconds and rounds
/// up, so the scheduler's 20 microsecond wait for a child to become
/// stealable slept for a whole millisecond there.
const SHORT_WAIT_LIMIT: Duration = Duration::from_micros(500);
/// How often a short wait asks the poller about armed descriptors.
const SHORT_WAIT_DESCRIPTOR_SLICE: Duration = Duration::from_micros(20);

/// Identifies one suspension of a task. A later epoch for the same task makes
/// every source registered under an older key stale.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct WaitKey(pub u64, pub u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IoInterest(u8);

impl IoInterest {
    pub const READABLE: Self = Self(0b01);
    pub const WRITABLE: Self = Self(0b10);

    fn contains(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    #[cfg(unix)]
    fn as_mio(self) -> mio::Interest {
        match self.0 {
            0b01 => mio::Interest::READABLE,
            0b10 => mio::Interest::WRITABLE,
            0b11 => mio::Interest::READABLE | mio::Interest::WRITABLE,
            _ => unreachable!("an empty or unknown I/O interest must not be registered"),
        }
    }
}

impl BitOr for IoInterest {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}

enum InboxCommand {
    Wake(WaitKey),
    Deadline(WaitKey, Instant),
    Cancel(WaitKey),
}

/// A fast hasher for the runtime's own integer ids: wait keys, epochs,
/// tokens and descriptors. None of them come from program input, so the
/// SipHash flood protection of the default hasher buys nothing on these
/// wake paths, where it was the largest single cost.
#[derive(Clone, Copy, Default)]
pub struct IdHasher(u64);

impl IdHasher {
    #[inline]
    fn add(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl Hasher for IdHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut word = [0u8; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            self.add(u64::from_le_bytes(word));
        }
    }

    #[inline]
    fn write_u64(&mut self, value: u64) {
        self.add(value);
    }

    #[inline]
    fn write_u32(&mut self, value: u32) {
        self.add(u64::from(value));
    }

    #[inline]
    fn write_i32(&mut self, value: i32) {
        self.add(value as u32 as u64);
    }

    #[inline]
    fn write_usize(&mut self, value: usize) {
        self.add(value as u64);
    }
}

/// A map keyed by runtime ids, hashed with [`IdHasher`].
pub type IdHashMap<K, V> = HashMap<K, V, BuildHasherDefault<IdHasher>>;
/// A set of runtime ids, hashed with [`IdHasher`].
pub type IdHashSet<K> = HashSet<K, BuildHasherDefault<IdHasher>>;

struct ReactorInbox {
    id: u64,
    state: Mutex<ReactorInboxState>,
    waker: Waker,
    /// Set while a command or control notification waits in `state`, so a
    /// scheduler about to block can see one arrive without the lock.
    signaled: AtomicBool,
}

struct ReactorInboxState {
    commands: VecDeque<InboxCommand>,
    control_pending: bool,
    wake_armed: bool,
    /// Whether the owning reactor is blocked in the platform poller, or
    /// about to be. Only then does a notification need the wake syscall: a
    /// reactor that is not blocked drains the inbox before it blocks.
    blocked: bool,
}

/// Cloneable, thread-safe completion path. Commands enter the durable queue
/// before the wake syscall, so a reported wake failure never discards them.
#[derive(Clone)]
pub struct ReactorHandle {
    inbox: Arc<ReactorInbox>,
}

impl ReactorHandle {
    pub fn wake(&self, key: WaitKey) -> io::Result<()> {
        self.submit(InboxCommand::Wake(key))
    }

    pub fn add_deadline(&self, key: WaitKey, deadline: Instant) -> io::Result<()> {
        self.submit(InboxCommand::Deadline(key, deadline))
    }

    pub fn cancel_wait(&self, key: WaitKey) -> io::Result<()> {
        self.submit(InboxCommand::Cancel(key))
    }

    /// Wakes the owning scheduler so it can inspect durable worker-control
    /// state such as new task admission or shutdown. Control notifications
    /// are coalesced independently of keyed wait commands.
    pub fn notify_control(&self) -> io::Result<()> {
        let mut state = lock_unpoisoned(&self.inbox.state);
        state.control_pending = true;
        self.inbox.signaled.store(true, Ordering::Release);
        self.wake_if_needed(&mut state)
    }

    pub fn same_reactor(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inbox, &other.inbox)
    }

    fn submit(&self, command: InboxCommand) -> io::Result<()> {
        let mut state = lock_unpoisoned(&self.inbox.state);
        state.commands.push_back(command);
        self.inbox.signaled.store(true, Ordering::Release);
        self.wake_if_needed(&mut state)
    }

    fn wake_if_needed(&self, state: &mut ReactorInboxState) -> io::Result<()> {
        if state.wake_armed || !state.blocked {
            return Ok(());
        }
        // Leave `wake_armed` false on failure. The command or control flag is
        // already durable under the mutex, so a later notification can retry.
        self.inbox.waker.wake()?;
        state.wake_armed = true;
        Ok(())
    }
}

/// A source-facing keyed notifier. It intentionally has no `Drop`
/// cancellation: several runtime sources can hold subscriptions for the same
/// select, and dropping any one of them must not retire the whole wait.
#[derive(Clone)]
pub struct ReactorSubscription {
    key: WaitKey,
    handle: ReactorHandle,
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ReactorSubscriptionKey(u64, WaitKey);

impl ReactorSubscription {
    pub fn new(key: WaitKey, handle: ReactorHandle) -> Self {
        Self { key, handle }
    }

    pub fn key(&self) -> WaitKey {
        self.key
    }

    pub fn wake(&self) -> io::Result<()> {
        self.handle.wake(self.key)
    }

    pub fn cancel_wait(&self) -> io::Result<()> {
        self.handle.cancel_wait(self.key)
    }

    pub fn same_wait(&self, other: &Self) -> bool {
        self.key == other.key && self.handle.same_reactor(&other.handle)
    }

    pub fn identity(&self) -> ReactorSubscriptionKey {
        ReactorSubscriptionKey(self.handle.inbox.id, self.key)
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct TimerEntry {
    deadline: Instant,
    sequence: u64,
    key: WaitKey,
}

/// One descriptor's registration. An entry with no waiters is idle: the
/// descriptor stays registered after its last wait, so the next wait on it
/// re-arms the registration with one `epoll_ctl` instead of adding it again.
#[cfg(unix)]
struct FdEntry {
    token: Token,
    waiters: FdWaiters,
    interest: IoInterest,
}

/// The waits on one descriptor, in key order, which is the order its
/// events wake them in. A descriptor has one waiter or a few, and its
/// entry outlives each wait, so the vector keeps its room for the next.
#[cfg(unix)]
#[derive(Default)]
struct FdWaiters(Vec<(WaitKey, IoInterest)>);

#[cfg(unix)]
impl FdWaiters {
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether `key` is the one wait here.
    fn is_only(&self, key: &WaitKey) -> bool {
        matches!(self.0.as_slice(), [(only, _)] if only == key)
    }

    /// Drops every wait and keeps the room.
    fn clear(&mut self) {
        self.0.clear();
    }

    fn position(&self, key: &WaitKey) -> Result<usize, usize> {
        self.0.binary_search_by(|(current, _)| current.cmp(key))
    }

    fn contains_key(&self, key: &WaitKey) -> bool {
        self.position(key).is_ok()
    }

    /// Adds `interest` to the interest `key` already waits for, or adds
    /// the wait.
    fn merge(&mut self, key: WaitKey, interest: IoInterest) {
        match self.position(&key) {
            Ok(index) => self.0[index].1 = self.0[index].1 | interest,
            Err(index) => self.0.insert(index, (key, interest)),
        }
    }

    fn remove(&mut self, key: &WaitKey) {
        if let Ok(index) = self.position(key) {
            self.0.remove(index);
        }
    }

    fn iter(&self) -> impl Iterator<Item = &(WaitKey, IoInterest)> {
        self.0.iter()
    }

    fn into_keys(self) -> impl Iterator<Item = WaitKey> {
        self.0.into_iter().map(|(key, _)| key)
    }

    /// The interest of every wait but `skip`'s, with `added` for `skip`
    /// when given, or `None` when no wait would remain.
    fn interest_with(&self, skip: WaitKey, added: Option<IoInterest>) -> Option<IoInterest> {
        self.0
            .iter()
            .filter(|(key, _)| *key != skip)
            .map(|(_, interest)| *interest)
            .chain(added.map(|added| {
                self.0
                    .iter()
                    .find(|(key, _)| *key == skip)
                    .map_or(added, |(_, current)| *current | added)
            }))
            .reduce(BitOr::bitor)
    }
}

/// The descriptors one wait is registered on: almost always one.
#[cfg(unix)]
enum KeyFds {
    One(RawFd),
    Many(BTreeSet<RawFd>),
}

#[cfg(unix)]
impl KeyFds {
    fn insert(&mut self, fd: RawFd) {
        match self {
            Self::One(current) if *current == fd => {}
            Self::One(current) => *self = Self::Many(BTreeSet::from([*current, fd])),
            Self::Many(descriptors) => {
                descriptors.insert(fd);
            }
        }
    }

    /// Removes `fd`, and returns whether none remain.
    fn remove(&mut self, fd: RawFd) -> bool {
        match self {
            Self::One(current) => *current == fd,
            Self::Many(descriptors) => {
                descriptors.remove(&fd);
                descriptors.is_empty()
            }
        }
    }
}

/// Single-owner persistent poller. Registration methods are called by the
/// scheduler thread; other threads signal it through [`ReactorHandle`].
pub struct RuntimeReactor {
    poll: Poll,
    events: Events,
    inbox: Arc<ReactorInbox>,
    active_epochs: IdHashMap<u64, u64>,
    deadlines: BinaryHeap<Reverse<TimerEntry>>,
    timer_versions: IdHashMap<WaitKey, u64>,
    next_timer_sequence: u64,
    ready: VecDeque<WaitKey>,
    ready_set: IdHashSet<WaitKey>,
    /// An empty list with room, for the keys of the next poll.
    spare_keys: Vec<WaitKey>,
    #[cfg(unix)]
    fds: IdHashMap<RawFd, FdEntry>,
    #[cfg(unix)]
    token_fds: IdHashMap<Token, RawFd>,
    #[cfg(unix)]
    key_fds: IdHashMap<WaitKey, KeyFds>,
    #[cfg(unix)]
    next_fd_token: usize,
    /// The waits that have a socket, polled here while fresh and by the
    /// shared watcher after that.
    #[cfg(windows)]
    watched_keys: IdHashSet<WaitKey>,
    #[cfg(windows)]
    socket_waits: LocalSocketWaits,
}

impl RuntimeReactor {
    pub fn new() -> io::Result<Self> {
        #[cfg(windows)]
        crate::windows_process::use_fine_timer_resolution();
        let poll = Poll::new()?;
        let inbox = Arc::new(ReactorInbox {
            id: NEXT_REACTOR_ID.fetch_add(1, Ordering::Relaxed),
            state: Mutex::new(ReactorInboxState {
                commands: VecDeque::new(),
                control_pending: false,
                wake_armed: false,
                blocked: false,
            }),
            waker: Waker::new(poll.registry(), WAKER_TOKEN)?,
            signaled: AtomicBool::new(false),
        });
        Ok(Self {
            poll,
            events: Events::with_capacity(128),
            inbox,
            active_epochs: IdHashMap::default(),
            deadlines: BinaryHeap::new(),
            timer_versions: IdHashMap::default(),
            next_timer_sequence: 0,
            ready: VecDeque::new(),
            ready_set: IdHashSet::default(),
            spare_keys: Vec::new(),
            #[cfg(unix)]
            fds: IdHashMap::default(),
            #[cfg(unix)]
            token_fds: IdHashMap::default(),
            #[cfg(unix)]
            key_fds: IdHashMap::default(),
            #[cfg(unix)]
            next_fd_token: FIRST_FD_TOKEN,
            #[cfg(windows)]
            watched_keys: IdHashSet::default(),
            #[cfg(windows)]
            socket_waits: LocalSocketWaits::default(),
        })
    }

    pub fn handle(&self) -> ReactorHandle {
        ReactorHandle {
            inbox: Arc::clone(&self.inbox),
        }
    }

    /// Starts a new suspension and atomically retires the previous epoch for
    /// this task, including all of that suspension's losing sources.
    pub fn begin_wait(&mut self, key: WaitKey) -> io::Result<()> {
        if let Some(old_epoch) = self.active_epochs.get(&key.0).copied() {
            let old_key = WaitKey(key.0, old_epoch);
            self.remove_from_ready(old_key);
            self.cleanup_sources(old_key)?;
        }
        self.active_epochs.insert(key.0, key.1);
        Ok(())
    }

    pub fn is_waiting(&self, key: WaitKey) -> bool {
        self.active_epochs.get(&key.0) == Some(&key.1)
    }

    /// Adds or replaces this suspension's timer. A heap entry is immutable;
    /// the version map makes the replaced entry cheap, safely stale garbage.
    pub fn add_deadline(&mut self, key: WaitKey, deadline: Instant) -> io::Result<()> {
        if !self.is_waiting(key) {
            return Ok(());
        }
        let sequence = self.next_timer_sequence;
        let Some(next_timer_sequence) = self.next_timer_sequence.checked_add(1) else {
            return Err(io::Error::other("runtime reactor timer sequence exhausted"));
        };
        self.next_timer_sequence = next_timer_sequence;
        self.timer_versions.insert(key, sequence);
        self.deadlines.push(Reverse(TimerEntry {
            deadline,
            sequence,
            key,
        }));
        self.compact_stale_timers_if_needed();
        Ok(())
    }

    /// Retires a suspension. This is also the select-loser cleanup operation:
    /// it removes the timer and every descriptor registration for this key.
    pub fn cancel_wait(&mut self, key: WaitKey) -> io::Result<()> {
        if self.is_waiting(key) {
            self.active_epochs.remove(&key.0);
        }
        self.remove_from_ready(key);
        self.cleanup_sources(key)
    }

    /// Blocks until one or more keys are ready, a control notification asks
    /// the scheduler to inspect its worker state, or `max_wait` elapses.
    /// Timer-update waker events continue polling rather than spuriously
    /// returning; a control notification intentionally returns an empty key
    /// list without disturbing any keyed waits.
    pub fn poll(&mut self, max_wait: Option<Duration>) -> io::Result<Vec<WaitKey>> {
        let caller_deadline = max_wait.and_then(|duration| Instant::now().checked_add(duration));
        loop {
            let control_notified = self.drain_inbox()?;
            self.mark_due_timers();
            if !self.ready.is_empty() {
                return self.finish_ready();
            }
            if control_notified {
                return Ok(Vec::new());
            }
            if caller_deadline.is_some_and(|deadline| deadline <= Instant::now()) {
                return Ok(Vec::new());
            }

            let timeout = self.poll_timeout(caller_deadline);
            match timeout {
                Some(wait) if caller_deadline.is_some() && wait < SHORT_WAIT_LIMIT => {
                    self.wait_briefly(wait)?;
                }
                _ => {
                    // A fresh socket wait is answered on this thread or
                    // moved to the watcher before this thread may sleep.
                    #[cfg(windows)]
                    if !self.socket_waits.is_empty() {
                        self.poll_mio_once(Some(Duration::ZERO))?;
                        if self.ready.is_empty() && !self.inbox.signaled.load(Ordering::Acquire) {
                            std::hint::spin_loop();
                        }
                        continue;
                    }
                    if !self.begin_blocking_poll() {
                        continue;
                    }
                    let polled = self.poll_mio_once(timeout);
                    lock_unpoisoned(&self.inbox.state).blocked = false;
                    polled?;
                }
            }

            let control_notified = self.drain_inbox()?;
            self.mark_due_timers();
            if !self.ready.is_empty() {
                return self.finish_ready();
            }
            if control_notified {
                return Ok(Vec::new());
            }
            if caller_deadline.is_some_and(|deadline| deadline <= Instant::now()) {
                return Ok(Vec::new());
            }
        }
    }

    /// Waits up to `wait`, which is shorter than `SHORT_WAIT_LIMIT`, for a
    /// notification or descriptor readiness, without sleeping in the
    /// platform poller. The poller would round the wait up to a millisecond.
    fn wait_briefly(&mut self, wait: Duration) -> io::Result<()> {
        let start = Instant::now();
        loop {
            self.poll_mio_once(Some(Duration::ZERO))?;
            if !self.ready.is_empty() {
                return Ok(());
            }
            // Only the poller reports descriptor readiness, so while a
            // descriptor wait is armed it is asked again every slice.
            let slice = if self.has_descriptor_waits() {
                (start.elapsed() + SHORT_WAIT_DESCRIPTOR_SLICE).min(wait)
            } else {
                wait
            };
            loop {
                for _ in 0..64 {
                    if self.inbox.signaled.load(Ordering::Acquire) {
                        return Ok(());
                    }
                    std::hint::spin_loop();
                }
                if start.elapsed() >= slice {
                    break;
                }
            }
            if start.elapsed() >= wait {
                return Ok(());
            }
        }
    }

    fn has_descriptor_waits(&self) -> bool {
        #[cfg(unix)]
        {
            !self.key_fds.is_empty()
        }
        #[cfg(windows)]
        {
            !self.socket_waits.is_empty()
        }
    }

    /// Admits every source that is ready now without yielding the scheduler
    /// thread. The zero-time poll is deliberately performed even when the
    /// inbox or timer heap has already produced work, so a perpetually nonempty
    /// scheduler ready queue cannot starve kernel events.
    pub fn poll_nonblocking(&mut self) -> io::Result<Vec<WaitKey>> {
        self.drain_inbox()?;
        self.mark_expired_timers(Instant::now());
        self.poll_mio_once(Some(Duration::ZERO))?;
        self.drain_inbox()?;
        self.mark_expired_timers(Instant::now());
        if self.ready.is_empty() {
            Ok(Vec::new())
        } else {
            self.finish_ready()
        }
    }

    /// Admits thread-safe source notifications and expired deadlines without
    /// entering the platform poller. The scheduler uses this cheap path while
    /// runnable tasks remain, interleaving less-frequent zero-time descriptor
    /// polls for fd fairness.
    pub fn poll_local_nonblocking(&mut self) -> io::Result<Vec<WaitKey>> {
        self.drain_inbox()?;
        self.mark_due_timers();
        if self.ready.is_empty() {
            Ok(Vec::new())
        } else {
            self.finish_ready()
        }
    }

    fn poll_mio_once(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        self.events.clear();
        retry_on_interrupt(|| self.poll.poll(&mut self.events, timeout))?;

        // Each event wakes its waiters where the poller left it: waking
        // touches only the wait tables, never the event buffer.
        #[cfg(unix)]
        for event in self
            .events
            .iter()
            .filter(|event| event.token() != WAKER_TOKEN)
        {
            let closed = event.is_read_closed() || event.is_write_closed();
            dispatch_fd_event_in(
                &self.fds,
                &self.token_fds,
                &self.active_epochs,
                &mut self.ready_set,
                &mut self.ready,
                event.token(),
                (
                    event.is_readable() || event.is_read_closed() || event.is_priority(),
                    event.is_writable() || event.is_write_closed(),
                    event.is_error() || closed,
                ),
            );
        }
        #[cfg(windows)]
        if !self.socket_waits.is_empty() {
            let handle = self.handle();
            let fired =
                self.socket_waits
                    .poll(Instant::now(), SocketWatcher::global()?, &handle)?;
            for key in fired {
                self.mark_ready(key);
            }
        }
        Ok(())
    }

    fn poll_timeout(&mut self, caller_deadline: Option<Instant>) -> Option<Duration> {
        let deadline = match (self.next_deadline(), caller_deadline) {
            (Some(timer), Some(caller)) => Some(timer.min(caller)),
            (Some(timer), None) => Some(timer),
            (None, caller) => caller,
        };
        deadline.map(|deadline| deadline.saturating_duration_since(Instant::now()))
    }

    /// Marks the inbox blocked unless a notification already waits in it,
    /// which the caller drains instead. Under the inbox lock, so a
    /// notification either lands before and is seen here, or after and
    /// sees `blocked` and wakes the poller.
    fn begin_blocking_poll(&self) -> bool {
        let mut state = lock_unpoisoned(&self.inbox.state);
        if !state.commands.is_empty() || state.control_pending {
            return false;
        }
        state.blocked = true;
        true
    }

    /// Spins for up to `budget` while the inbox stays empty, so a
    /// notification that arrives within it is drained without a sleep in
    /// the poller and a wake syscall from its sender. A wait on a
    /// descriptor learns of readiness only from the poller, so while one is
    /// armed this returns at once.
    pub fn spin_for_notification(&self, budget: Duration) {
        self.spin_for_notification_or(budget, || false);
    }

    /// Like `spin_for_notification`, but also stops as soon as `stop`
    /// returns true, which the scheduler uses to notice work it can steal.
    pub fn spin_for_notification_or(&self, budget: Duration, mut stop: impl FnMut() -> bool) {
        #[cfg(unix)]
        if !self.key_fds.is_empty() {
            return;
        }
        #[cfg(windows)]
        if !self.socket_waits.is_empty() {
            return;
        }
        if budget.is_zero() {
            return;
        }
        let start = Instant::now();
        loop {
            for _ in 0..64 {
                if self.inbox.signaled.load(Ordering::Acquire) {
                    return;
                }
                std::hint::spin_loop();
            }
            if stop() || start.elapsed() >= budget {
                return;
            }
        }
    }

    fn drain_inbox(&mut self) -> io::Result<bool> {
        // Every notification sets the flag under the inbox lock, and only
        // the drain below clears it, so a clear flag means an empty inbox.
        // One that lands after this read is met as one that lands after
        // the drain: before this thread blocks, `begin_blocking_poll`
        // looks again under the lock.
        if !self.inbox.signaled.load(Ordering::Acquire) {
            return Ok(false);
        }
        let (commands, control_notified) = {
            let mut state = lock_unpoisoned(&self.inbox.state);
            state.wake_armed = false;
            self.inbox.signaled.store(false, Ordering::Release);
            let commands: Vec<_> = state.commands.drain(..).collect();
            let control_notified = std::mem::take(&mut state.control_pending);
            (commands, control_notified)
        };
        for command in commands {
            match command {
                InboxCommand::Wake(key) => self.mark_ready(key),
                InboxCommand::Deadline(key, deadline) => self.add_deadline(key, deadline)?,
                InboxCommand::Cancel(key) => self.cancel_wait(key)?,
            }
        }
        Ok(control_notified)
    }

    fn mark_ready(&mut self, key: WaitKey) {
        mark_ready_in(
            &self.active_epochs,
            &mut self.ready_set,
            &mut self.ready,
            key,
        );
    }

    fn remove_from_ready(&mut self, key: WaitKey) {
        if self.ready_set.remove(&key) {
            self.ready.retain(|queued| *queued != key);
        }
    }

    /// Gives back a list of keys a poll returned, so that the next poll
    /// that has keys to return fills it instead of a new one.
    pub fn recycle_keys(&mut self, mut keys: Vec<WaitKey>) {
        if keys.capacity() > self.spare_keys.capacity() {
            keys.clear();
            self.spare_keys = keys;
        }
    }

    fn finish_ready(&mut self) -> io::Result<Vec<WaitKey>> {
        let mut ready = std::mem::take(&mut self.spare_keys);
        ready.extend(self.ready.drain(..));
        self.ready_set.clear();
        let mut first_error = None;
        for key in &ready {
            if let std::collections::hash_map::Entry::Occupied(epoch) =
                self.active_epochs.entry(key.0)
            {
                if *epoch.get() == key.1 {
                    epoch.remove();
                }
            }
            if let Err(error) = self.cleanup_sources(*key) {
                first_error.get_or_insert(error);
            }
        }
        if let Some(error) = first_error {
            Err(error)
        } else {
            Ok(ready)
        }
    }

    /// Marks the timers due by now. With no timer there is none to mark,
    /// and the clock is not read.
    fn mark_due_timers(&mut self) {
        if !self.deadlines.is_empty() {
            self.mark_expired_timers(Instant::now());
        }
    }

    fn mark_expired_timers(&mut self, now: Instant) {
        self.prune_stale_timers();
        while let Some(Reverse(entry)) = self.deadlines.peek().copied() {
            if entry.deadline > now {
                break;
            }
            self.deadlines.pop();
            if self.timer_entry_is_current(entry) {
                self.timer_versions.remove(&entry.key);
                self.mark_ready(entry.key);
            }
            self.prune_stale_timers();
        }
    }

    fn next_deadline(&mut self) -> Option<Instant> {
        self.prune_stale_timers();
        self.deadlines.peek().map(|entry| entry.0.deadline)
    }

    fn timer_entry_is_current(&self, entry: TimerEntry) -> bool {
        self.is_waiting(entry.key) && self.timer_versions.get(&entry.key) == Some(&entry.sequence)
    }

    fn prune_stale_timers(&mut self) {
        while self
            .deadlines
            .peek()
            .is_some_and(|entry| !self.timer_entry_is_current(entry.0))
        {
            self.deadlines.pop();
        }
    }

    fn compact_stale_timers_if_needed(&mut self) {
        let live_timer_count = self.timer_versions.len();
        let threshold = live_timer_count
            .saturating_mul(TIMER_HEAP_LIVE_MULTIPLIER)
            .saturating_add(TIMER_HEAP_STALE_ALLOWANCE)
            .max(MIN_TIMER_HEAP_COMPACTION_THRESHOLD);
        if self.deadlines.len() <= threshold {
            return;
        }

        let active_epochs = &self.active_epochs;
        let timer_versions = &self.timer_versions;
        self.deadlines.retain(|entry| {
            let entry = entry.0;
            active_epochs.get(&entry.key.0) == Some(&entry.key.1)
                && timer_versions.get(&entry.key) == Some(&entry.sequence)
        });
    }

    fn cleanup_sources(&mut self, key: WaitKey) -> io::Result<()> {
        // A timer has an entry in both tables, so with no timer at all
        // there is nothing of this key's to drop from either.
        if !self.deadlines.is_empty() {
            self.timer_versions.remove(&key);
            self.compact_stale_timers_if_needed();
        }
        #[cfg(unix)]
        {
            // Each removal below unlinks its descriptor from the key, so
            // the key's set leaves the map first.
            // A wait on one descriptor, the usual one, needs no list.
            match self.key_fds.remove(&key) {
                None => {}
                Some(KeyFds::One(fd)) => self.remove_fd_waiter(key, fd)?,
                Some(KeyFds::Many(descriptors)) => {
                    let mut first_error = None;
                    for fd in descriptors {
                        if let Err(error) = self.remove_fd_waiter(key, fd) {
                            first_error.get_or_insert(error);
                        }
                    }
                    if let Some(error) = first_error {
                        return Err(error);
                    }
                }
            }
        }
        #[cfg(windows)]
        if self.watched_keys.remove(&key) {
            let handle = self.handle();
            self.socket_waits
                .remove(key, SocketWatcher::global()?, &handle);
        }
        Ok(())
    }

    /// Wakes `key` once `socket` has `interest`, an error, or a closed
    /// peer. This thread polls the socket while the wait is fresh; after
    /// that the shared watcher thread polls it and reports through this
    /// reactor's inbox.
    #[cfg(windows)]
    pub fn add_fd(&mut self, key: WaitKey, socket: RawIo, interest: IoInterest) -> io::Result<()> {
        if !self.is_waiting(key) {
            return Ok(());
        }
        if interest.0 == 0 || interest.0 & !0b11 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "runtime reactor requires readable and/or writable interest",
            ));
        }
        let mut events = 0;
        if interest.contains(IoInterest::READABLE) {
            events |= crate::host_io::POLLIN;
        }
        if interest.contains(IoInterest::WRITABLE) {
            events |= crate::host_io::POLLOUT;
        }
        self.watched_keys.insert(key);
        self.socket_waits.add(key, socket, events, Instant::now());
        Ok(())
    }

    #[cfg(unix)]
    pub fn add_fd(&mut self, key: WaitKey, fd: RawFd, interest: IoInterest) -> io::Result<()> {
        if !self.is_waiting(key) {
            return Ok(());
        }
        if interest.0 == 0 || interest.0 & !0b11 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "runtime reactor requires readable and/or writable interest",
            ));
        }

        if let Some(entry) = self
            .fds
            .get_mut(&fd)
            .filter(|entry| entry.waiters.is_empty())
        {
            // Re-arming checks the descriptor's readiness now, as a new
            // registration would. It always takes a fresh token, so an event
            // queued for the descriptor's earlier use can never wake this
            // waiter: the descriptor may have been closed while idle and its
            // number reused (kqueue then accepts the re-arm for the new file,
            // while epoll reports the registration gone).
            let token = next_fd_token(&mut self.next_fd_token)?;
            let mut source = SourceFd(&fd);
            let registry = self.poll.registry();
            let rearmed =
                retry_on_interrupt(|| registry.reregister(&mut source, token, interest.as_mio()));
            match rearmed {
                Ok(()) => {
                    let stale = std::mem::replace(&mut entry.token, token);
                    entry.waiters.merge(key, interest);
                    entry.interest = interest;
                    self.token_fds.remove(&stale);
                    self.token_fds.insert(token, fd);
                    self.link_key_fd(key, fd);
                    return Ok(());
                }
                Err(error) if fd_registration_is_gone(&error) => {
                    self.retire_fd_registration(fd);
                }
                Err(error) => return Err(error),
            }
        }

        if let Some(entry) = self.fds.get(&fd) {
            let combined = entry
                .waiters
                .interest_with(key, Some(interest))
                .expect("the added wait remains");
            if combined != entry.interest {
                let mut source = SourceFd(&fd);
                retry_on_interrupt(|| {
                    self.poll
                        .registry()
                        .reregister(&mut source, entry.token, combined.as_mio())
                })?;
            }
            let entry = self.fds.get_mut(&fd).expect("checked above");
            entry.waiters.merge(key, interest);
            entry.interest = combined;
        } else {
            let token = self.allocate_fd_token()?;
            let mut source = SourceFd(&fd);
            retry_on_interrupt(|| {
                self.poll
                    .registry()
                    .register(&mut source, token, interest.as_mio())
            })?;
            let mut waiters = FdWaiters::default();
            waiters.merge(key, interest);
            self.fds.insert(
                fd,
                FdEntry {
                    token,
                    waiters,
                    interest,
                },
            );
            self.token_fds.insert(token, fd);
        }
        self.link_key_fd(key, fd);
        Ok(())
    }

    #[cfg(unix)]
    fn link_key_fd(&mut self, key: WaitKey, fd: RawFd) {
        match self.key_fds.entry(key) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut().insert(fd),
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(KeyFds::One(fd));
            }
        }
    }

    /// Takes `key` out of the waits on `fd`. The caller has already taken
    /// the key's own list of descriptors.
    #[cfg(unix)]
    fn remove_fd_waiter(&mut self, key: WaitKey, fd: RawFd) -> io::Result<()> {
        let Some(entry) = self.fds.get_mut(&fd) else {
            return Ok(());
        };
        if entry.waiters.is_only(&key) {
            // The last waiter leaves the descriptor registered and idle.
            // Events that arrive meanwhile find no waiter to wake.
            entry.waiters.clear();
            return Ok(());
        }
        if !entry.waiters.contains_key(&key) {
            return Ok(());
        }

        let token = entry.token;
        let old_interest = entry.interest;
        let remaining = entry.waiters.interest_with(key, None);
        let mut source = SourceFd(&fd);
        if let Some(interest) = remaining {
            if interest != old_interest {
                let result = retry_on_interrupt(|| {
                    self.poll
                        .registry()
                        .reregister(&mut source, token, interest.as_mio())
                });
                if let Err(error) = result {
                    // A failed narrowing leaves the kernel registration state
                    // unknowable. Retire the token locally so queued events
                    // cannot alias later fd reuse, and wake the surviving
                    // waiters so none can remain parked on an untracked fd.
                    let surviving_keys = self.retire_fd_registration(fd);
                    for surviving_key in surviving_keys {
                        if surviving_key != key {
                            self.mark_ready(surviving_key);
                        }
                    }
                    return if fd_registration_is_gone(&error) {
                        Ok(())
                    } else {
                        Err(error)
                    };
                }
            }
            let entry = self.fds.get_mut(&fd).expect("checked above");
            entry.waiters.remove(&key);
            entry.interest = interest;
        }
        Ok(())
    }

    #[cfg(unix)]
    fn retire_fd_registration(&mut self, fd: RawFd) -> Vec<WaitKey> {
        let Some(entry) = self.fds.remove(&fd) else {
            return Vec::new();
        };
        self.token_fds.remove(&entry.token);
        let keys: Vec<_> = entry.waiters.into_keys().collect();
        for key in &keys {
            self.unlink_key_fd(*key, fd);
        }
        keys
    }

    #[cfg(unix)]
    fn unlink_key_fd(&mut self, key: WaitKey, fd: RawFd) {
        if let Some(descriptors) = self.key_fds.get_mut(&key) {
            if descriptors.remove(fd) {
                self.key_fds.remove(&key);
            }
        }
    }

    #[cfg(all(test, unix))]
    fn dispatch_fd_event(&mut self, token: Token, readable: bool, writable: bool, error: bool) {
        dispatch_fd_event_in(
            &self.fds,
            &self.token_fds,
            &self.active_epochs,
            &mut self.ready_set,
            &mut self.ready,
            token,
            (readable, writable, error),
        );
    }

    #[cfg(unix)]
    fn allocate_fd_token(&mut self) -> io::Result<Token> {
        next_fd_token(&mut self.next_fd_token)
    }

    #[cfg(test)]
    fn expire_timers(&mut self, now: Instant) -> Vec<WaitKey> {
        self.mark_expired_timers(now);
        self.finish_ready().unwrap()
    }

    #[cfg(test)]
    fn take_ready(&mut self) -> Vec<WaitKey> {
        self.finish_ready().unwrap()
    }

    #[cfg(all(test, unix))]
    fn fd_token(&self, fd: RawFd) -> Option<Token> {
        self.fds.get(&fd).map(|entry| entry.token)
    }

    #[cfg(all(test, unix))]
    fn fd_interest(&self, fd: RawFd) -> Option<IoInterest> {
        self.fds.get(&fd).map(|entry| entry.interest)
    }
}

/// The token `next` names, which then names the one after it.
#[cfg(unix)]
fn next_fd_token(next: &mut usize) -> io::Result<Token> {
    let token = Token(*next);
    let Some(following) = next.checked_add(1) else {
        return Err(io::Error::other(
            "runtime reactor descriptor token exhausted",
        ));
    };
    *next = following;
    Ok(token)
}

/// Queues `key` to wake once, while its wait is the current one.
fn mark_ready_in(
    active_epochs: &IdHashMap<u64, u64>,
    ready_set: &mut IdHashSet<WaitKey>,
    ready: &mut VecDeque<WaitKey>,
    key: WaitKey,
) {
    if active_epochs.get(&key.0) == Some(&key.1) && ready_set.insert(key) {
        ready.push_back(key);
    }
}

/// Wakes the waits on the descriptor `token` names that `event`, its
/// readable, writable and error flags, satisfies. A token the descriptor
/// no longer holds wakes nothing.
#[cfg(unix)]
fn dispatch_fd_event_in(
    fds: &IdHashMap<RawFd, FdEntry>,
    token_fds: &IdHashMap<Token, RawFd>,
    active_epochs: &IdHashMap<u64, u64>,
    ready_set: &mut IdHashSet<WaitKey>,
    ready: &mut VecDeque<WaitKey>,
    token: Token,
    (readable, writable, error): (bool, bool, bool),
) {
    let Some(entry) = token_fds.get(&token).and_then(|fd| fds.get(fd)) else {
        return;
    };
    if entry.token != token {
        return;
    }
    for (key, interest) in entry.waiters.iter() {
        if error
            || (readable && interest.contains(IoInterest::READABLE))
            || (writable && interest.contains(IoInterest::WRITABLE))
        {
            mark_ready_in(active_epochs, ready_set, ready, *key);
        }
    }
}

#[cfg(unix)]
fn fd_registration_is_gone(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::NotFound
        || matches!(error.raw_os_error(), Some(libc::EBADF) | Some(libc::ENOENT))
}

fn retry_on_interrupt<T>(mut operation: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    loop {
        match operation() {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            result => return result,
        }
    }
}

fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;
    use std::thread;
    use std::time::{Duration, Instant};

    #[test]
    fn timers_fire_at_the_earliest_deadline_and_preserve_equal_deadline_order() {
        let mut reactor = RuntimeReactor::new().unwrap();
        let now = Instant::now();
        let later = WaitKey(1, 1);
        let first_equal = WaitKey(2, 1);
        let second_equal = WaitKey(3, 1);

        for key in [later, first_equal, second_equal] {
            reactor.begin_wait(key).unwrap();
        }
        reactor
            .add_deadline(later, now + Duration::from_secs(2))
            .unwrap();
        reactor
            .add_deadline(first_equal, now + Duration::from_secs(1))
            .unwrap();
        reactor
            .add_deadline(second_equal, now + Duration::from_secs(1))
            .unwrap();

        assert_eq!(
            reactor.expire_timers(now + Duration::from_secs(1)),
            vec![first_equal, second_equal]
        );
        assert_eq!(reactor.next_deadline(), Some(now + Duration::from_secs(2)));
    }

    #[test]
    fn a_new_earlier_timer_wakes_poll_and_recomputes_its_timeout() {
        let mut reactor = RuntimeReactor::new().unwrap();
        let slow = WaitKey(1, 1);
        let fast = WaitKey(2, 1);
        reactor.begin_wait(slow).unwrap();
        reactor.begin_wait(fast).unwrap();
        reactor
            .add_deadline(slow, Instant::now() + Duration::from_secs(10))
            .unwrap();

        let handle = reactor.handle();
        let sender = thread::spawn(move || {
            thread::sleep(Duration::from_millis(20));
            handle
                .add_deadline(fast, Instant::now() + Duration::from_millis(10))
                .unwrap();
        });
        let ready = reactor.poll(Some(Duration::from_secs(2))).unwrap();
        sender.join().unwrap();

        assert_eq!(ready, vec![fast]);
        assert!(reactor.is_waiting(slow));
    }

    #[test]
    fn only_a_blocked_reactor_gets_the_wake_syscall() {
        let mut reactor = RuntimeReactor::new().unwrap();
        let key = WaitKey(4, 1);
        reactor.begin_wait(key).unwrap();
        let handle = reactor.handle();

        // A running reactor drains the inbox before it blocks, so a
        // notification for it only queues.
        handle.wake(key).unwrap();
        assert!(!lock_unpoisoned(&reactor.inbox.state).wake_armed);
        assert!(
            !reactor.begin_blocking_poll(),
            "a queued wake must be drained first"
        );
        assert_eq!(reactor.poll(Some(Duration::ZERO)).unwrap(), vec![key]);

        // Once it is marked blocked, a notification wakes the poller.
        reactor.begin_wait(key).unwrap();
        assert!(reactor.begin_blocking_poll());
        handle.notify_control().unwrap();
        assert!(lock_unpoisoned(&reactor.inbox.state).wake_armed);
        lock_unpoisoned(&reactor.inbox.state).blocked = false;
        assert!(reactor.poll(None).unwrap().is_empty());
        assert!(!lock_unpoisoned(&reactor.inbox.state).wake_armed);
    }

    #[test]
    fn an_idle_spin_ends_at_a_notification_or_its_budget() {
        let mut reactor = RuntimeReactor::new().unwrap();
        reactor.spin_for_notification(Duration::ZERO);

        let start = Instant::now();
        reactor.spin_for_notification(Duration::from_millis(2));
        assert!(start.elapsed() >= Duration::from_millis(2));

        let handle = reactor.handle();
        handle.notify_control().unwrap();
        let start = Instant::now();
        reactor.spin_for_notification(Duration::from_secs(10));
        assert!(start.elapsed() < Duration::from_secs(5));
        assert!(reactor.poll(Some(Duration::ZERO)).unwrap().is_empty());
        assert!(!reactor.inbox.signaled.load(Ordering::Acquire));
    }

    #[test]
    fn a_wait_shorter_than_a_millisecond_is_not_rounded_up() {
        // The platform poller counts in milliseconds, so a 20 microsecond
        // wait handed to it sleeps for a whole one. The scheduler waits that
        // long for a child to become stealable; rounded up, every such
        // child started a millisecond late. The fastest of many waits
        // shows the rounding without depending on a quiet machine.
        let mut reactor = RuntimeReactor::new().unwrap();
        let wait = Duration::from_micros(20);
        // A new poller's first wait can return early on its own.
        assert!(reactor.poll(Some(wait)).unwrap().is_empty());
        let fastest = (0..50)
            .map(|_| {
                let start = Instant::now();
                assert!(reactor.poll(Some(wait)).unwrap().is_empty());
                let elapsed = start.elapsed();
                assert!(elapsed >= wait);
                elapsed
            })
            .min()
            .unwrap();
        assert!(
            fastest < Duration::from_micros(500),
            "a 20 microsecond wait took at least {fastest:?}"
        );
    }

    #[test]
    fn a_short_wait_ends_at_a_notification_or_a_timer() {
        let mut reactor = RuntimeReactor::new().unwrap();
        let handle = reactor.handle();
        let key = WaitKey(1, 1);
        reactor.begin_wait(key).unwrap();

        // A wake that arrives during the wait is returned by it.
        let waker = reactor.handle();
        let sender = thread::spawn(move || waker.wake(key).unwrap());
        let woken = (0..10_000)
            .map(|_| reactor.poll(Some(Duration::from_micros(300))).unwrap())
            .find(|keys| !keys.is_empty());
        sender.join().unwrap();
        assert_eq!(woken, Some(vec![key]));

        // A control notification ends the wait with no key.
        handle.notify_control().unwrap();
        let start = Instant::now();
        assert!(reactor
            .poll(Some(Duration::from_micros(300)))
            .unwrap()
            .is_empty());
        assert!(start.elapsed() < Duration::from_secs(5));

        // A timer due inside the wait fires in it.
        let timed = WaitKey(2, 1);
        reactor.begin_wait(timed).unwrap();
        reactor
            .add_deadline(timed, Instant::now() + Duration::from_micros(100))
            .unwrap();
        let fired = (0..10_000)
            .map(|_| reactor.poll(Some(Duration::from_micros(300))).unwrap())
            .find(|keys| !keys.is_empty());
        assert_eq!(fired, Some(vec![timed]));
    }

    #[test]
    fn a_superseded_epoch_makes_its_old_timer_stale() {
        let mut reactor = RuntimeReactor::new().unwrap();
        let now = Instant::now();
        let stale = WaitKey(7, 1);
        let current = WaitKey(7, 2);
        reactor.begin_wait(stale).unwrap();
        reactor.add_deadline(stale, now).unwrap();
        reactor.begin_wait(current).unwrap();

        assert!(reactor.expire_timers(now).is_empty());
        assert!(!reactor.is_waiting(stale));
        assert!(reactor.is_waiting(current));
    }

    #[test]
    fn deadlines_for_inactive_epochs_are_ignored_without_polluting_timer_state() {
        let mut reactor = RuntimeReactor::new().unwrap();
        let inactive = WaitKey(7, 3);

        reactor
            .add_deadline(inactive, Instant::now())
            .expect("an inactive deadline should be an accepted no-op");

        assert!(!reactor.is_waiting(inactive));
        assert_eq!(reactor.next_deadline(), None);
        assert!(reactor.poll_local_nonblocking().unwrap().is_empty());
    }

    #[test]
    fn cancelled_long_deadlines_are_compacted_without_disturbing_live_order() {
        let mut reactor = RuntimeReactor::new().unwrap();
        let now = Instant::now();
        let live_first = WaitKey(10, 1);
        let live_second = WaitKey(11, 1);
        reactor.begin_wait(live_first).unwrap();
        reactor.begin_wait(live_second).unwrap();
        reactor
            .add_deadline(live_first, now + Duration::from_secs(1))
            .unwrap();
        reactor
            .add_deadline(live_second, now + Duration::from_secs(2))
            .unwrap();

        for epoch in 1..=1_000 {
            let cancelled = WaitKey(1, epoch);
            reactor.begin_wait(cancelled).unwrap();
            reactor
                .add_deadline(cancelled, now + Duration::from_secs(60))
                .unwrap();
            reactor.cancel_wait(cancelled).unwrap();
        }

        assert!(
            reactor.deadlines.len() <= 64,
            "stale timer heap grew to {} entries",
            reactor.deadlines.len()
        );
        assert_eq!(
            reactor.expire_timers(now + Duration::from_secs(1)),
            vec![live_first]
        );
        assert_eq!(reactor.next_deadline(), Some(now + Duration::from_secs(2)));
    }

    #[test]
    fn superseding_an_epoch_discards_already_queued_stale_readiness() {
        let mut reactor = RuntimeReactor::new().unwrap();
        let stale = WaitKey(7, 1);
        let current = WaitKey(7, 2);
        reactor.begin_wait(stale).unwrap();
        reactor.mark_ready(stale);
        reactor.begin_wait(current).unwrap();

        assert!(reactor.take_ready().is_empty());
        assert!(reactor.is_waiting(current));
    }

    #[test]
    fn subscriptions_identify_and_wake_only_their_own_reactor_wait() {
        let mut first_reactor = RuntimeReactor::new().unwrap();
        let second_reactor = RuntimeReactor::new().unwrap();
        let key = WaitKey(1, 1);
        let other_key = WaitKey(2, 1);
        first_reactor.begin_wait(key).unwrap();
        let first = ReactorSubscription::new(key, first_reactor.handle());
        let duplicate = first.clone();
        let different_wait = ReactorSubscription::new(other_key, first_reactor.handle());
        let other = ReactorSubscription::new(key, second_reactor.handle());

        assert!(first.same_wait(&duplicate));
        assert!(!first.same_wait(&different_wait));
        assert!(!first.same_wait(&other));
        assert_eq!(first.key(), key);
        first.wake().unwrap();
        assert_eq!(first_reactor.poll(Some(Duration::ZERO)).unwrap(), vec![key]);
    }

    #[test]
    fn subscription_cancellation_retires_queued_wake_and_deadline_sources() {
        let mut reactor = RuntimeReactor::new().unwrap();
        let key = WaitKey(1, 1);
        reactor.begin_wait(key).unwrap();
        let subscription = ReactorSubscription::new(key, reactor.handle());

        subscription.wake().unwrap();
        reactor.handle().add_deadline(key, Instant::now()).unwrap();
        subscription.cancel_wait().unwrap();

        assert!(reactor.poll_local_nonblocking().unwrap().is_empty());
        assert!(!reactor.is_waiting(key));
        assert_eq!(reactor.next_deadline(), None);
    }

    #[test]
    fn cancelling_a_stale_epoch_through_a_handle_preserves_the_current_wait() {
        let mut reactor = RuntimeReactor::new().unwrap();
        let stale = WaitKey(1, 1);
        let current = WaitKey(1, 2);
        reactor.begin_wait(stale).unwrap();
        reactor.begin_wait(current).unwrap();

        reactor.handle().cancel_wait(stale).unwrap();

        assert!(reactor.poll_local_nonblocking().unwrap().is_empty());
        assert!(reactor.is_waiting(current));
    }

    #[test]
    fn local_nonblocking_poll_admits_thread_wakes_and_expired_deadlines() {
        let mut reactor = RuntimeReactor::new().unwrap();
        let notified = WaitKey(1, 1);
        let expired = WaitKey(2, 1);
        reactor.begin_wait(notified).unwrap();
        reactor.begin_wait(expired).unwrap();
        reactor.handle().wake(notified).unwrap();
        reactor.add_deadline(expired, Instant::now()).unwrap();

        assert_eq!(
            reactor.poll_local_nonblocking().unwrap(),
            vec![notified, expired]
        );
        assert!(reactor.poll_local_nonblocking().unwrap().is_empty());
    }

    #[test]
    fn zero_duration_poll_returns_without_retiring_an_unready_wait() {
        let mut reactor = RuntimeReactor::new().unwrap();
        let key = WaitKey(1, 1);
        reactor.begin_wait(key).unwrap();

        assert!(reactor.poll(Some(Duration::ZERO)).unwrap().is_empty());
        assert!(reactor.is_waiting(key));
    }

    #[test]
    fn waker_coalescing_does_not_lose_inbox_entries_and_ready_is_deduplicated() {
        let mut reactor = RuntimeReactor::new().unwrap();
        let first = WaitKey(1, 1);
        let second = WaitKey(2, 1);
        reactor.begin_wait(first).unwrap();
        reactor.begin_wait(second).unwrap();
        let handle = reactor.handle();

        handle.wake(first).unwrap();
        handle.wake(first).unwrap();
        handle.wake(second).unwrap();

        assert_eq!(
            reactor.poll(Some(Duration::ZERO)).unwrap(),
            vec![first, second]
        );
    }

    #[test]
    fn control_notification_before_poll_is_durable_without_a_wait_key() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<ReactorHandle>();

        let mut reactor = RuntimeReactor::new().unwrap();
        reactor.handle().notify_control().unwrap();

        let started = Instant::now();
        assert!(reactor
            .poll(Some(crate::hosted_ci_timing_limit(Duration::from_secs(1))))
            .unwrap()
            .is_empty());
        assert!(
            started.elapsed() < crate::hosted_ci_timing_limit(Duration::from_millis(250)),
            "a durable control notification should make the next poll return promptly"
        );
    }

    #[test]
    fn control_notification_during_poll_wakes_without_fabricating_readiness() {
        let mut reactor = RuntimeReactor::new().unwrap();
        let handle = reactor.handle();
        let sender = thread::spawn(move || {
            thread::sleep(Duration::from_millis(20));
            handle.notify_control().unwrap();
        });

        let started = Instant::now();
        assert!(reactor
            .poll(Some(crate::hosted_ci_timing_limit(Duration::from_secs(2))))
            .unwrap()
            .is_empty());
        sender.join().unwrap();
        assert!(
            started.elapsed() < crate::hosted_ci_timing_limit(Duration::from_millis(500)),
            "control notification should wake a blocked poll"
        );
    }

    #[test]
    fn repeated_control_notifications_coalesce_into_one_scheduler_turn() {
        let mut reactor = RuntimeReactor::new().unwrap();
        let handle = reactor.handle();
        for _ in 0..32 {
            handle.notify_control().unwrap();
        }
        assert!(reactor
            .poll(Some(crate::hosted_ci_timing_limit(Duration::from_secs(1))))
            .unwrap()
            .is_empty());

        let sender = thread::spawn(move || {
            thread::sleep(Duration::from_millis(30));
            handle.notify_control().unwrap();
        });
        let started = Instant::now();
        assert!(reactor
            .poll(Some(crate::hosted_ci_timing_limit(Duration::from_secs(1))))
            .unwrap()
            .is_empty());
        sender.join().unwrap();
        assert!(
            started.elapsed() >= Duration::from_millis(10),
            "coalesced notifications must not leave extra control turns pending"
        );
        assert!(
            started.elapsed() < crate::hosted_ci_timing_limit(Duration::from_millis(500)),
            "a fresh notification should still wake the next poll"
        );
    }

    #[test]
    fn shutdown_control_wake_preserves_existing_keyed_waits() {
        let mut reactor = RuntimeReactor::new().unwrap();
        let parked = WaitKey(1, 1);
        reactor.begin_wait(parked).unwrap();
        reactor
            .add_deadline(parked, Instant::now() + Duration::from_secs(60))
            .unwrap();

        reactor.handle().notify_control().unwrap();

        assert!(reactor
            .poll(Some(Duration::from_secs(1)))
            .unwrap()
            .is_empty());
        assert!(reactor.is_waiting(parked));
        assert!(reactor.next_deadline().is_some());
    }

    #[test]
    fn readiness_from_multiple_sources_is_reported_once_and_cleans_losers() {
        let mut reactor = RuntimeReactor::new().unwrap();
        let key = WaitKey(1, 1);
        let now = Instant::now();
        reactor.begin_wait(key).unwrap();
        reactor.add_deadline(key, now).unwrap();
        reactor.handle().wake(key).unwrap();

        assert_eq!(reactor.poll(Some(Duration::ZERO)).unwrap(), vec![key]);
        assert!(!reactor.is_waiting(key));
        assert_eq!(reactor.next_deadline(), None);
    }

    #[test]
    fn interrupted_operations_are_retried() {
        let mut calls = 0;
        let result = retry_on_interrupt(|| {
            calls += 1;
            if calls == 1 {
                Err(io::Error::from(io::ErrorKind::Interrupted))
            } else {
                Ok(42)
            }
        })
        .unwrap();

        assert_eq!(result, 42);
        assert_eq!(calls, 2);
    }

    #[test]
    fn a_recycled_key_list_carries_the_keys_of_the_next_poll() {
        let mut reactor = RuntimeReactor::new().unwrap();
        let handle = reactor.handle();
        let first = WaitKey(1, 1);
        let second = WaitKey(2, 1);
        reactor.begin_wait(first).unwrap();
        reactor.begin_wait(second).unwrap();

        handle.wake(first).unwrap();
        let keys = reactor.poll_local_nonblocking().unwrap();
        assert_eq!(keys, [first]);
        let room = (keys.as_ptr(), keys.capacity());
        reactor.recycle_keys(keys);
        // A smaller list does not replace the one kept.
        reactor.recycle_keys(Vec::new());

        handle.wake(second).unwrap();
        let keys = reactor.poll_local_nonblocking().unwrap();
        assert_eq!(keys, [second]);
        assert_eq!((keys.as_ptr(), keys.capacity()), room);
        assert!(!reactor.is_waiting(first));
        assert!(!reactor.is_waiting(second));
    }

    #[test]
    fn a_wait_that_ends_leaves_the_timer_of_another() {
        let mut reactor = RuntimeReactor::new().unwrap();
        let handle = reactor.handle();
        let timed = WaitKey(1, 1);
        let woken = WaitKey(2, 1);
        let both = WaitKey(3, 1);
        let far = Instant::now() + Duration::from_secs(3600);
        reactor.begin_wait(timed).unwrap();
        reactor
            .add_deadline(timed, Instant::now() + Duration::from_millis(20))
            .unwrap();
        reactor.begin_wait(woken).unwrap();
        reactor.begin_wait(both).unwrap();
        reactor.add_deadline(both, far).unwrap();

        handle.wake(woken).unwrap();
        handle.wake(both).unwrap();
        assert_eq!(reactor.poll(None).unwrap(), [woken, both]);
        // The wait that ended took its own timer with it and no other.
        assert!(!reactor.timer_versions.contains_key(&both));
        assert!(reactor.timer_versions.contains_key(&timed));
        assert_eq!(reactor.poll(None).unwrap(), [timed]);
        assert!(reactor.timer_versions.is_empty());
    }

    #[test]
    fn an_inbox_with_no_notification_is_not_drained() {
        let mut reactor = RuntimeReactor::new().unwrap();
        let handle = reactor.handle();
        let key = WaitKey(1, 1);
        reactor.begin_wait(key).unwrap();
        assert!(!reactor.drain_inbox().unwrap());

        handle.notify_control().unwrap();
        assert!(reactor.inbox.signaled.load(Ordering::Acquire));
        assert!(reactor.drain_inbox().unwrap());
        assert!(!reactor.inbox.signaled.load(Ordering::Acquire));
        assert!(!reactor.drain_inbox().unwrap());

        handle.wake(key).unwrap();
        assert!(!reactor.drain_inbox().unwrap());
        assert_eq!(reactor.take_ready(), [key]);
        // With no timer the clock is not consulted and nothing is ready.
        reactor.mark_due_timers();
        assert!(reactor.ready.is_empty());
    }

    fn socket_pair() -> (std::net::TcpStream, std::net::TcpStream) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let client = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (server, _) = listener.accept().unwrap();
        (client, server)
    }

    #[test]
    fn a_socket_wait_wakes_when_data_is_already_on_its_way() {
        use crate::host_io::AsRawFd;
        use std::io::Write;
        let mut reactor = RuntimeReactor::new().unwrap();
        let (mut client, server) = socket_pair();
        let key = WaitKey(1, 1);
        reactor.begin_wait(key).unwrap();
        client.write_all(b"x").unwrap();
        reactor
            .add_fd(key, server.as_raw_fd(), IoInterest::READABLE)
            .unwrap();
        assert_eq!(reactor.poll(Some(Duration::from_secs(10))).unwrap(), [key]);
        assert!(!reactor.is_waiting(key));
    }

    #[test]
    fn a_quiet_socket_wait_sleeps_and_wakes_when_data_arrives_later() {
        use crate::host_io::AsRawFd;
        use std::io::Write;
        let mut reactor = RuntimeReactor::new().unwrap();
        let (mut client, server) = socket_pair();
        let key = WaitKey(1, 1);
        reactor.begin_wait(key).unwrap();
        reactor
            .add_fd(key, server.as_raw_fd(), IoInterest::READABLE)
            .unwrap();
        assert!(reactor
            .poll(Some(Duration::from_millis(30)))
            .unwrap()
            .is_empty());
        let writer = thread::spawn(move || {
            thread::sleep(Duration::from_millis(30));
            client.write_all(b"x").unwrap();
            client
        });
        assert_eq!(reactor.poll(Some(Duration::from_secs(10))).unwrap(), [key]);
        drop(writer.join().unwrap());
    }

    #[test]
    fn a_cancelled_socket_wait_never_wakes() {
        use crate::host_io::AsRawFd;
        use std::io::Write;
        let mut reactor = RuntimeReactor::new().unwrap();
        let (mut client, server) = socket_pair();
        let fresh = WaitKey(1, 1);
        let quiet = WaitKey(2, 1);
        reactor.begin_wait(quiet).unwrap();
        reactor
            .add_fd(quiet, server.as_raw_fd(), IoInterest::READABLE)
            .unwrap();
        // Long enough for the quiet wait to leave the reactor's own thread
        // on a host that hands it to a watcher.
        assert!(reactor
            .poll(Some(Duration::from_millis(30)))
            .unwrap()
            .is_empty());
        reactor.cancel_wait(quiet).unwrap();
        reactor.begin_wait(fresh).unwrap();
        reactor
            .add_fd(fresh, server.as_raw_fd(), IoInterest::READABLE)
            .unwrap();
        reactor.cancel_wait(fresh).unwrap();
        client.write_all(b"x").unwrap();
        assert!(reactor
            .poll(Some(Duration::from_millis(50)))
            .unwrap()
            .is_empty());
    }

    #[cfg(unix)]
    mod unix {
        use super::*;
        use std::io::Write;
        use std::os::fd::{AsRawFd, RawFd};
        use std::os::unix::net::UnixStream;

        // These tests deliberately close a descriptor while mio still owns its
        // registration. A high duplicate prevents unrelated parallel tests
        // from immediately reusing the process-wide fd number.
        static CLOSED_FD_TEST_LOCK: Mutex<()> = Mutex::new(());

        #[test]
        fn the_one_waiter_of_a_descriptor_leaves_it_idle_and_the_rest_stay() {
            let mut reactor = RuntimeReactor::new().unwrap();
            let (mut writer, reader) = UnixStream::pair().unwrap();
            let fd = reader.as_raw_fd();
            let first = WaitKey(1, 1);
            let second = WaitKey(2, 1);
            reactor.begin_wait(first).unwrap();
            reactor.begin_wait(second).unwrap();
            reactor.add_fd(first, fd, IoInterest::READABLE).unwrap();
            reactor.add_fd(second, fd, IoInterest::READABLE).unwrap();
            assert!(!reactor.fds[&fd].waiters.is_only(&first));

            // One of two leaves: the other is still the descriptor's wait.
            reactor.cancel_wait(first).unwrap();
            assert!(reactor.fds[&fd].waiters.is_only(&second));
            assert!(!reactor.key_fds.contains_key(&first));
            // A key that does not wait on the descriptor changes nothing.
            reactor.remove_fd_waiter(first, fd).unwrap();
            reactor.remove_fd_waiter(first, fd + 1000).unwrap();
            assert!(reactor.fds[&fd].waiters.is_only(&second));

            // The last one leaves the descriptor registered and idle.
            reactor.cancel_wait(second).unwrap();
            assert!(reactor.fds[&fd].waiters.is_empty());
            assert!(reactor.key_fds.is_empty());

            // The next wait on it re-arms the registration and wakes.
            let third = WaitKey(3, 1);
            reactor.begin_wait(third).unwrap();
            reactor.add_fd(third, fd, IoInterest::READABLE).unwrap();
            writer.write_all(b"x").unwrap();
            assert_eq!(
                reactor.poll(Some(Duration::from_secs(10))).unwrap(),
                [third]
            );
            assert!(reactor.fds[&fd].waiters.is_empty());
        }

        fn duplicate_high_fd(fd: RawFd) -> RawFd {
            let duplicate = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 10_000) };
            assert!(
                duplicate >= 10_000,
                "failed to reserve a high test descriptor: {}",
                io::Error::last_os_error()
            );
            duplicate
        }

        #[test]
        fn one_persistent_fd_registration_aggregates_waiters_and_narrows_interest() {
            let mut reactor = RuntimeReactor::new().unwrap();
            let (stream, _peer) = UnixStream::pair().unwrap();
            let fd = stream.as_raw_fd();
            let reader = WaitKey(1, 1);
            let writer = WaitKey(2, 1);
            reactor.begin_wait(reader).unwrap();
            reactor.begin_wait(writer).unwrap();

            reactor.add_fd(reader, fd, IoInterest::READABLE).unwrap();
            let token = reactor.fd_token(fd).unwrap();
            reactor.add_fd(writer, fd, IoInterest::WRITABLE).unwrap();
            assert_eq!(
                reactor.fd_interest(fd),
                Some(IoInterest::READABLE | IoInterest::WRITABLE)
            );
            assert_eq!(reactor.fd_token(fd), Some(token));

            reactor.cancel_wait(writer).unwrap();
            assert_eq!(reactor.fd_interest(fd), Some(IoInterest::READABLE));
            assert_eq!(reactor.fd_token(fd), Some(token));
            reactor.cancel_wait(reader).unwrap();
            assert_eq!(
                reactor.fd_token(fd),
                Some(token),
                "the last wait leaves it idle"
            );
            assert!(!reactor.key_fds.contains_key(&reader));

            let next = WaitKey(1, 2);
            reactor.begin_wait(next).unwrap();
            reactor.add_fd(next, fd, IoInterest::WRITABLE).unwrap();
            let rearmed = reactor.fd_token(fd).unwrap();
            assert_ne!(rearmed, token, "an idle fd is re-armed under a fresh token");
            assert!(!reactor.token_fds.contains_key(&token));
            assert_eq!(reactor.token_fds.get(&rearmed), Some(&fd));
            assert_eq!(reactor.fd_interest(fd), Some(IoInterest::WRITABLE));
            assert_eq!(
                reactor.poll(Some(Duration::from_secs(1))).unwrap(),
                vec![next],
                "re-arming reports readiness the socket already had"
            );
        }

        #[test]
        fn one_wait_on_several_descriptors_leaves_each_on_cleanup() {
            let mut reactor = RuntimeReactor::new().unwrap();
            let (first, _first_peer) = UnixStream::pair().unwrap();
            let (second, _second_peer) = UnixStream::pair().unwrap();
            let (first, second) = (first.as_raw_fd(), second.as_raw_fd());
            let key = WaitKey(1, 1);
            let later = WaitKey(3, 1);
            let earlier = WaitKey(2, 1);
            for wait in [key, later, earlier] {
                reactor.begin_wait(wait).unwrap();
            }
            reactor.add_fd(key, second, IoInterest::READABLE).unwrap();
            reactor.add_fd(key, first, IoInterest::READABLE).unwrap();
            reactor.add_fd(key, first, IoInterest::WRITABLE).unwrap();
            assert_eq!(
                reactor.fd_interest(first),
                Some(IoInterest::READABLE | IoInterest::WRITABLE),
                "a second interest of one wait widens its registration"
            );
            reactor.add_fd(later, second, IoInterest::WRITABLE).unwrap();
            reactor
                .add_fd(earlier, second, IoInterest::WRITABLE)
                .unwrap();
            let order: Vec<_> = reactor.fds[&second]
                .waiters
                .iter()
                .map(|(wait, _)| *wait)
                .collect();
            assert_eq!(order, vec![key, earlier, later], "waiters keep key order");

            reactor.cancel_wait(key).unwrap();
            assert!(!reactor.key_fds.contains_key(&key));
            assert!(reactor.fds[&first].waiters.is_empty());
            assert!(!reactor.fds[&second].waiters.contains_key(&key));
            assert_eq!(reactor.fd_interest(second), Some(IoInterest::WRITABLE));
            reactor.cancel_wait(earlier).unwrap();
            reactor.cancel_wait(later).unwrap();
            assert!(reactor.key_fds.is_empty());
            assert!(reactor.fds[&second].waiters.is_empty());
        }

        #[test]
        fn inactive_and_invalid_descriptor_registrations_are_rejected_safely() {
            let mut reactor = RuntimeReactor::new().unwrap();
            let (stream, _peer) = UnixStream::pair().unwrap();
            let fd = stream.as_raw_fd();
            let inactive = WaitKey(1, 1);

            reactor.add_fd(inactive, fd, IoInterest::READABLE).unwrap();
            assert_eq!(reactor.fd_token(fd), None);

            reactor.begin_wait(inactive).unwrap();
            for interest in [IoInterest(0), IoInterest(0b100)] {
                let error = reactor.add_fd(inactive, fd, interest).unwrap_err();
                assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
                assert_eq!(
                    error.to_string(),
                    "runtime reactor requires readable and/or writable interest"
                );
            }
            assert_eq!(reactor.fd_token(fd), None);
        }

        #[test]
        fn descriptor_events_wake_only_waiters_with_matching_interests() {
            let mut reactor = RuntimeReactor::new().unwrap();
            let (stream, _peer) = UnixStream::pair().unwrap();
            let fd = stream.as_raw_fd();
            let reader = WaitKey(1, 1);
            let writer = WaitKey(2, 1);
            reactor.begin_wait(reader).unwrap();
            reactor.begin_wait(writer).unwrap();
            reactor.add_fd(reader, fd, IoInterest::READABLE).unwrap();
            reactor.add_fd(writer, fd, IoInterest::WRITABLE).unwrap();
            let token = reactor.fd_token(fd).unwrap();

            reactor.dispatch_fd_event(token, true, false, false);
            assert_eq!(reactor.take_ready(), vec![reader]);
            assert!(reactor.is_waiting(writer));

            reactor.dispatch_fd_event(token, false, true, false);
            assert_eq!(reactor.take_ready(), vec![writer]);
        }

        #[test]
        fn an_idle_spin_returns_at_once_while_a_descriptor_wait_is_armed() {
            let mut reactor = RuntimeReactor::new().unwrap();
            let (stream, _peer) = UnixStream::pair().unwrap();
            let reader = WaitKey(1, 1);
            reactor.begin_wait(reader).unwrap();
            reactor
                .add_fd(reader, stream.as_raw_fd(), IoInterest::READABLE)
                .unwrap();
            let start = Instant::now();
            reactor.spin_for_notification(Duration::from_secs(10));
            assert!(start.elapsed() < Duration::from_secs(5));
        }

        #[test]
        fn a_short_wait_admits_descriptor_readiness() {
            let mut reactor = RuntimeReactor::new().unwrap();
            let (stream, mut peer) = UnixStream::pair().unwrap();
            let reader = WaitKey(1, 1);
            reactor.begin_wait(reader).unwrap();
            reactor
                .add_fd(reader, stream.as_raw_fd(), IoInterest::READABLE)
                .unwrap();

            // Nothing is readable: the wait runs to its end.
            let start = Instant::now();
            assert!(reactor
                .poll(Some(Duration::from_micros(200)))
                .unwrap()
                .is_empty());
            assert!(start.elapsed() >= Duration::from_micros(200));

            peer.write_all(b"x").unwrap();
            let ready = (0..10_000)
                .map(|_| reactor.poll(Some(Duration::from_micros(200))).unwrap())
                .find(|keys| !keys.is_empty());
            assert_eq!(ready, Some(vec![reader]));
        }

        #[test]
        fn error_readiness_wakes_every_waiter_on_the_source_and_deduplicates() {
            let mut reactor = RuntimeReactor::new().unwrap();
            let (stream, _peer) = UnixStream::pair().unwrap();
            let fd = stream.as_raw_fd();
            let reader = WaitKey(1, 1);
            let writer = WaitKey(2, 1);
            reactor.begin_wait(reader).unwrap();
            reactor.begin_wait(writer).unwrap();
            reactor.add_fd(reader, fd, IoInterest::READABLE).unwrap();
            reactor.add_fd(reader, fd, IoInterest::READABLE).unwrap();
            reactor.add_fd(writer, fd, IoInterest::WRITABLE).unwrap();
            let token = reactor.fd_token(fd).unwrap();

            reactor.dispatch_fd_event(token, false, false, true);
            assert_eq!(reactor.take_ready(), vec![reader, writer]);
        }

        #[test]
        fn shared_descriptor_readiness_wakes_each_registered_waiter_once() {
            let mut reactor = RuntimeReactor::new().unwrap();
            let (stream, mut peer) = UnixStream::pair().unwrap();
            let fd = stream.as_raw_fd();
            let first = WaitKey(1, 1);
            let second = WaitKey(2, 1);
            reactor.begin_wait(first).unwrap();
            reactor.begin_wait(second).unwrap();
            reactor.add_fd(first, fd, IoInterest::READABLE).unwrap();
            reactor.add_fd(second, fd, IoInterest::READABLE).unwrap();

            peer.write_all(b"ready").unwrap();

            assert_eq!(
                reactor.poll(Some(Duration::from_secs(1))).unwrap(),
                vec![first, second]
            );
            assert!(reactor.fds[&fd].waiters.is_empty());
        }

        #[test]
        fn nonblocking_poll_admits_fd_readiness_even_when_inbox_work_is_already_ready() {
            let mut reactor = RuntimeReactor::new().unwrap();
            let (stream, mut peer) = UnixStream::pair().unwrap();
            let inbox_key = WaitKey(1, 1);
            let fd_key = WaitKey(2, 1);
            reactor.begin_wait(inbox_key).unwrap();
            reactor.begin_wait(fd_key).unwrap();
            reactor
                .add_fd(fd_key, stream.as_raw_fd(), IoInterest::READABLE)
                .unwrap();
            reactor.handle().wake(inbox_key).unwrap();
            peer.write_all(b"ready").unwrap();

            assert_eq!(reactor.poll_nonblocking().unwrap(), vec![inbox_key, fd_key]);
        }

        #[test]
        fn a_descriptor_closed_while_idle_registers_afresh_when_its_number_is_reused() {
            let _closed_fd_guard = lock_unpoisoned(&CLOSED_FD_TEST_LOCK);
            let mut reactor = RuntimeReactor::new().unwrap();
            let (stream, _peer) = UnixStream::pair().unwrap();
            let fd = duplicate_high_fd(stream.as_raw_fd());
            let old = WaitKey(1, 1);
            reactor.begin_wait(old).unwrap();
            reactor.add_fd(old, fd, IoInterest::READABLE).unwrap();
            let stale_token = reactor.fd_token(fd).unwrap();
            assert_eq!(unsafe { libc::close(fd) }, 0);

            reactor.cancel_wait(old).unwrap();
            assert!(!reactor.key_fds.contains_key(&old));
            assert_eq!(reactor.fd_token(fd), Some(stale_token));

            let (reused, mut reused_peer) = UnixStream::pair().unwrap();
            assert_eq!(unsafe { libc::dup2(reused.as_raw_fd(), fd) }, fd);
            let current = WaitKey(2, 1);
            reactor.begin_wait(current).unwrap();
            reactor.add_fd(current, fd, IoInterest::READABLE).unwrap();
            let current_token = reactor.fd_token(fd).unwrap();
            assert_ne!(stale_token, current_token);
            assert!(!reactor.token_fds.contains_key(&stale_token));

            reactor.dispatch_fd_event(stale_token, true, false, false);
            assert!(reactor.take_ready().is_empty());
            assert!(reactor.is_waiting(current));

            reused_peer.write_all(b"ready").unwrap();
            assert_eq!(
                reactor.poll(Some(Duration::from_secs(1))).unwrap(),
                vec![current]
            );
            assert_eq!(unsafe { libc::close(fd) }, 0);
        }

        #[test]
        fn failed_interest_narrowing_retires_the_fd_and_wakes_surviving_waiters() {
            let _closed_fd_guard = lock_unpoisoned(&CLOSED_FD_TEST_LOCK);
            let mut reactor = RuntimeReactor::new().unwrap();
            let (stream, _peer) = UnixStream::pair().unwrap();
            let fd = duplicate_high_fd(stream.as_raw_fd());
            let reader = WaitKey(1, 1);
            let writer = WaitKey(2, 1);
            reactor.begin_wait(reader).unwrap();
            reactor.begin_wait(writer).unwrap();
            reactor.add_fd(reader, fd, IoInterest::READABLE).unwrap();
            reactor.add_fd(writer, fd, IoInterest::WRITABLE).unwrap();
            let token = reactor.fd_token(fd).unwrap();
            assert_eq!(unsafe { libc::close(fd) }, 0);

            reactor.cancel_wait(writer).unwrap();

            assert!(!reactor.fds.contains_key(&fd));
            assert!(!reactor.token_fds.contains_key(&token));
            assert!(!reactor.key_fds.contains_key(&reader));
            assert!(!reactor.key_fds.contains_key(&writer));
            assert_eq!(reactor.take_ready(), vec![reader]);
        }
    }
}
