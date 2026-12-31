//! The task workers of an Aura library (ADR-0205).
//!
//! A program runs its `main` as the root task and stops its workers when
//! that task ends. A library has no `main`: C code calls its exported
//! functions whenever it likes, from any thread. The first call starts a
//! set of workers that outlive their (empty) root task, and each call runs
//! as one task on them, so the code it reaches may start tasks, wait, sleep
//! and do I/O as a program's code may. The workers stop when the library
//! is shut down.

use super::*;

/// The workers serving the library, once started.
struct LibraryWorkers {
    workers: Arc<LightweightWorkerCoordinator>,
    /// The thread that runs the workers until they stop.
    service: Option<thread::JoinHandle<()>>,
    /// The calls running on each worker.
    calls: Arc<[AtomicUsize]>,
}

/// The calls running on each worker of the library, for the placement of
/// the next call, and the worker that ended a call last.
static WORKER_CALLS: OnceLock<Arc<[AtomicUsize]>> = OnceLock::new();
static LAST_WORKER: AtomicUsize = AtomicUsize::new(0);

/// Counts a call as running on the current worker and returns the worker's
/// index, for [`leave_library_call`].
pub fn enter_library_call() -> Option<usize> {
    let index = with_current_lightweight_task_context(|context| match &context.spawn_target {
        LightweightTaskSpawnTarget::Worker { worker_index, .. } => Some(*worker_index),
        LightweightTaskSpawnTarget::Local(_) => None,
    })
    .flatten()?;
    WORKER_CALLS
        .get()?
        .get(index)?
        .fetch_add(1, Ordering::SeqCst);
    Some(index)
}

/// Ends the count [`enter_library_call`] began.
pub fn leave_library_call(index: usize) {
    if let Some(calls) = WORKER_CALLS.get().and_then(|calls| calls.get(index)) {
        calls.fetch_sub(1, Ordering::SeqCst);
        LAST_WORKER.store(index, Ordering::SeqCst);
    }
}

/// The worker for the next call: the worker that ended a call last when it
/// runs none now, since it is still awake, then any awake worker with no
/// call, then any worker with no call, then the next in turn.
fn choose_worker(workers: &LightweightWorkerCoordinator, calls: &[AtomicUsize]) -> usize {
    let count = workers.inboxes.len();
    let start = LAST_WORKER.load(Ordering::SeqCst) % count;
    let free = |index: usize| {
        calls[index].load(Ordering::SeqCst) == 0
            && workers.inboxes[index].queued.load(Ordering::SeqCst) == 0
    };
    let order = (0..count).map(|offset| (start + offset) % count);
    if let Some(index) = order
        .clone()
        .find(|&index| free(index) && !workers.inboxes[index].parked.load(Ordering::SeqCst))
    {
        return index;
    }
    if let Some(index) = order.clone().find(|&index| free(index)) {
        return index;
    }
    workers.next_worker.fetch_add(1, Ordering::SeqCst) % count
}

/// The state of the library's workers. A call holds the read lock while it
/// places its task, so a shutdown, which holds the write lock while it
/// stops the workers, never leaves a task that no worker takes.
enum LibraryState {
    NotStarted,
    Running(LibraryWorkers),
    Stopped,
}

static LIBRARY: std::sync::RwLock<LibraryState> = std::sync::RwLock::new(LibraryState::NotStarted);

fn read_library() -> std::sync::RwLockReadGuard<'static, LibraryState> {
    LIBRARY
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn write_library() -> std::sync::RwLockWriteGuard<'static, LibraryState> {
    LIBRARY
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The failure of a call made after the library was shut down.
pub fn library_stopped_diagnostic() -> Diagnostic {
    Diagnostic::coded(
        "AU4006",
        "the Aura library has been shut down; it runs no more calls",
    )
}

/// Starts the library's workers unless they run already. Fails when they
/// cannot start, or when the library was shut down.
pub fn start_library_workers() -> std::result::Result<(), Diagnostic> {
    match &*read_library() {
        LibraryState::Running(_) => return Ok(()),
        LibraryState::Stopped => return Err(library_stopped_diagnostic()),
        LibraryState::NotStarted => {}
    }
    let mut library = write_library();
    match &*library {
        LibraryState::Running(_) => return Ok(()),
        LibraryState::Stopped => return Err(library_stopped_diagnostic()),
        LibraryState::NotStarted => {}
    }
    crate::runtime_config::validate_runtime_configuration()?;
    install_lightweight_task_panic_hook();
    let worker_count = lightweight_worker_count()?;
    let mut coordinator = LightweightWorkerCoordinator::new(worker_count);
    Arc::get_mut(&mut coordinator)
        .expect("a new coordinator has one owner")
        .serves_library = true;
    let for_service = coordinator.clone();
    let service = thread::Builder::new()
        .name("aura-library".to_string())
        .spawn(move || {
            // The root task ends at once; the workers keep serving calls
            // until the library shuts down.
            let _ = run_lightweight_root_task_on_coordinator(
                for_service,
                Box::new(|| Ok(Value::Unit)),
                None,
                LightweightWorkerFaults::default(),
                false,
            );
        })
        .map_err(|error| {
            Diagnostic::coded(
                "AU4005",
                format!("failed to start the Aura library's workers: {error}"),
            )
        })?;
    let calls: Arc<[AtomicUsize]> = (0..worker_count).map(|_| AtomicUsize::new(0)).collect();
    let _ = WORKER_CALLS.set(calls.clone());
    *library = LibraryState::Running(LibraryWorkers {
        workers: coordinator,
        service: Some(service),
        calls,
    });
    Ok(())
}

/// Places `entry` as a task on the library's workers, starting them first
/// when they do not run yet. `forced_exit_cleanup` runs when the task ends
/// by a trap or by the shutdown instead of returning.
pub fn submit_library_task(
    entry: LightweightTaskEntry,
    forced_exit_cleanup: Box<dyn FnOnce() + Send>,
) -> std::result::Result<TaskValue, Diagnostic> {
    start_library_workers()?;
    let library = read_library();
    let LibraryState::Running(running) = &*library else {
        return Err(library_stopped_diagnostic());
    };
    if running.workers.shutdown.load(Ordering::SeqCst) {
        return Err(running
            .workers
            .fatal_diagnostic()
            .unwrap_or_else(library_stopped_diagnostic));
    }
    let (task, request) = prepare_lightweight_task(
        None,
        Some(root_task_stack_size()),
        true,
        entry,
        Some(forced_exit_cleanup),
    )?;
    let worker_index = choose_worker(&running.workers, &running.calls);
    running.workers.started_tasks.fetch_add(1, Ordering::SeqCst);
    running.workers.push_request(worker_index, request);
    running.workers.unpark(worker_index);
    running.workers.notify_worker(worker_index);
    Ok(task)
}

/// Stops the library's workers. A task still running is cancelled. Later
/// calls fail. Does nothing when the workers never started, except that
/// later calls fail too.
pub fn stop_library_workers() {
    let running = {
        let mut library = write_library();
        match std::mem::replace(&mut *library, LibraryState::Stopped) {
            LibraryState::Running(running) => {
                running.workers.begin_shutdown();
                running
            }
            _ => return,
        }
    };
    let LibraryWorkers {
        workers,
        mut service,
        calls: _,
    } = running;
    if let Some(service) = service.take() {
        let _ = service.join();
    }
    // The workers retired every task they admitted. A task placed after
    // they took their last look is cancelled here.
    for worker_index in 0..workers.inboxes.len() {
        while let Some(request) = workers.take_request(worker_index) {
            let _ = cancel_unadmitted_lightweight_task(request);
        }
    }
}

/// Whether the running thread is one of the library's workers, or any
/// other thread that runs an Aura task. A call made there runs inline:
/// waiting for another task would hold the worker the task may need.
pub fn on_task_thread() -> bool {
    current_lightweight_task_id().is_some()
}
