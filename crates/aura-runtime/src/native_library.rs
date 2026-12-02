//! The entry points of an Aura library that C code calls (ADR-0205).
//!
//! `aura build --lib` defines, for each `export "C" def`, a C function that
//! writes its arguments to a frame and calls [`aura_direct_library_call`]
//! with the generated body that runs the Aura function. The call runs as a
//! task on the library's workers and the calling thread waits for it, so C
//! may call from any thread, and the Aura code it reaches may use tasks,
//! I/O and every other part of the runtime.
//!
//! A trap never unwinds into C. The call returns a zero result instead and
//! the thread's last error holds the rendered diagnostic, which the
//! library's `<name>_last_error` function returns.

use super::*;
use crate::runtime_value::{library, TaskExecutionResult};
use std::ffi::{c_char, CString};
use std::sync::atomic::{AtomicU8, AtomicUsize};
use std::sync::Condvar;
use std::thread;

/// The generated function that prepares the runtime for the library's
/// code: the program text for diagnostics, and the layouts, descriptors
/// and display functions a program's `main` registers before it runs.
type LibrarySetup = unsafe extern "C-unwind" fn();

/// The generated body of an export: it calls the Aura function with the
/// words of the frame and leaves the results there.
type LibraryBody = unsafe extern "C-unwind" fn(*mut u64);

/// Whether the setup ran, and its failure if it failed.
static LIBRARY_SETUP: OnceLock<std::result::Result<(), String>> = OnceLock::new();

thread_local! {
    /// The rendered failure of this thread's last call, or `None` when it
    /// succeeded.
    static LAST_ERROR: RefCell<Option<CString>> = const { RefCell::new(None) };
}

fn set_last_error(message: Option<String>) {
    let message = message.map(|message| {
        CString::new(message.replace('\0', " ")).expect("the NUL bytes were replaced")
    });
    LAST_ERROR.with(|slot| *slot.borrow_mut() = message);
}

fn panic_text(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(signal) = payload.downcast_ref::<LightweightTaskFailureSignal>() {
        return render_runtime_diagnostic(signal.0.clone());
    }
    let detail = payload
        .downcast_ref::<&str>()
        .map(|text| text.to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown failure".to_string());
    format!("internal error in the Aura runtime: {detail}")
}

/// Runs the setup once for the process, and returns its failure, if any,
/// on every call.
fn ensure_setup(setup: LibrarySetup) -> std::result::Result<(), String> {
    LIBRARY_SETUP
        .get_or_init(|| {
            std::panic::catch_unwind(|| unsafe { setup() }).map_err(|payload| panic_text(&*payload))
        })
        .clone()
}

/// How a call's task told the waiting thread it ended.
const CALL_RUNNING: u8 = 0;
const CALL_RETURNED: u8 = 1;
const CALL_EXITED: u8 = 2;

/// What the waiting thread and the call's task share.
struct CallSignal {
    state: AtomicU8,
    /// The worker the call runs on, once it started, or `usize::MAX`.
    worker: AtomicUsize,
    lock: Mutex<()>,
    ended: Condvar,
}

impl CallSignal {
    fn start(&self) {
        if let Some(index) = library::enter_library_call() {
            self.worker.store(index, Ordering::SeqCst);
        }
    }

    fn finish(&self, how: u8) {
        let first = self
            .state
            .compare_exchange(CALL_RUNNING, how, Ordering::AcqRel, Ordering::Acquire)
            .is_ok();
        let worker = self.worker.load(Ordering::SeqCst);
        if first && worker != usize::MAX {
            library::leave_library_call(worker);
        }
        // The lock orders this store before the waiter's look at it, so a
        // waiter that is about to sleep sees it or gets the notification.
        drop(
            self.lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        self.ended.notify_one();
    }

    fn state(&self) -> u8 {
        self.state.load(Ordering::Acquire)
    }
}

/// How long a caller spins for a call to end before it sleeps. Most calls
/// are short, and waking a sleeping thread costs more than they take.
const CALL_SPIN: StdDuration = StdDuration::from_micros(50);

/// Tells the waiting thread the task ended without returning when a panic
/// unwinds through the entry.
struct ExitSignal(Arc<CallSignal>);

impl Drop for ExitSignal {
    fn drop(&mut self) {
        self.0.finish(CALL_EXITED);
    }
}

/// Runs `body` on `frame` as a task on the library's workers and waits for
/// it.
fn run_call(body: LibraryBody, frame: *mut u64) -> std::result::Result<(), String> {
    let signal = Arc::new(CallSignal {
        state: AtomicU8::new(CALL_RUNNING),
        worker: AtomicUsize::new(usize::MAX),
        lock: Mutex::new(()),
        ended: Condvar::new(),
    });
    let frame_address = frame as usize;
    let for_entry = signal.clone();
    let entry = move || {
        for_entry.start();
        let exit = ExitSignal(for_entry);
        let result = with_direct_task_runtime_scope(|| {
            with_cancellation_scope(CancellationContext::default(), || {
                with_task_runtime_error_capture(|| unsafe { body(frame_address as *mut u64) });
                // The body's text arguments stay in the task's ledger, as a
                // callback's do; the task ends here, so it releases them.
                discard_current_direct_task_runtime_state();
                Ok(Value::Unit)
            })
        });
        exit.0.finish(CALL_RETURNED);
        result
    };
    let for_cleanup = signal.clone();
    let cleanup = move || {
        discard_current_direct_task_runtime_state();
        for_cleanup.finish(CALL_EXITED);
    };
    let task = library::submit_library_task(Box::new(entry), Box::new(cleanup))
        .map_err(render_runtime_diagnostic)?;
    // A task that never started, as one the shutdown cancels, ends with no
    // signal, so the wait looks at the task too.
    let ended = || signal.state() != CALL_RUNNING || task.is_completed();
    let spin_start = Instant::now();
    while !ended() && spin_start.elapsed() < CALL_SPIN {
        std::hint::spin_loop();
    }
    if !ended() {
        let mut guard = signal
            .lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while !ended() {
            guard = signal
                .ended
                .wait_timeout(guard, StdDuration::from_millis(5))
                .map(|(guard, _)| guard)
                .unwrap_or_else(|poisoned| poisoned.into_inner().0);
        }
    }
    if signal.state() == CALL_RETURNED {
        return Ok(());
    }
    // The task records its end right after its cleanup ran.
    while !task.is_completed() {
        thread::yield_now();
    }
    match task.completed_result_observed() {
        Some(TaskExecutionResult::Ready(Err(diagnostic))) => {
            Err(render_runtime_diagnostic(diagnostic))
        }
        Some(TaskExecutionResult::Cancelled) => Err(render_runtime_diagnostic(Diagnostic::coded(
            "AU4006",
            "the call was cancelled because the Aura library shut down",
        ))),
        _ => Ok(()),
    }
}

/// Runs one call of an exported function. Returns 0 when the function
/// returned, and 1 when it failed; the frame then holds a zero result and
/// the thread's last error says why.
///
/// A call from a thread that already runs an Aura task, as when Aura code
/// calls a C function that calls back into the library, runs inline on
/// that task, as a callback does.
///
/// # Safety
///
/// `setup` and `body` are the library's generated setup and the export's
/// generated body, and `frame` is the frame the export's entry built.
#[cfg_attr(not(coverage), no_mangle)]
pub unsafe extern "C" fn aura_direct_library_call(
    setup: LibrarySetup,
    body: LibraryBody,
    frame: *mut u64,
) -> i32 {
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        ensure_setup(setup)?;
        if library::on_task_thread() {
            return foreign_calls::run_as_callback(|| unsafe { body(frame) })
                .map_err(|payload| panic_text(&*payload));
        }
        run_call(body, frame)
    }));
    let failure = match outcome {
        Ok(Ok(())) => None,
        Ok(Err(message)) => Some(message),
        Err(payload) => Some(panic_text(&*payload)),
    };
    let failed = failure.is_some();
    set_last_error(failure);
    i32::from(failed)
}

/// Prepares the library and starts its workers, so the first call does not
/// pay for it. Returns 0, or 1 with the thread's last error set.
///
/// # Safety
///
/// `setup` is the library's generated setup.
#[cfg_attr(not(coverage), no_mangle)]
pub unsafe extern "C" fn aura_direct_library_init(setup: LibrarySetup) -> i32 {
    let outcome = std::panic::catch_unwind(|| {
        ensure_setup(setup)?;
        library::start_library_workers().map_err(render_runtime_diagnostic)
    });
    let failure = match outcome {
        Ok(Ok(())) => None,
        Ok(Err(message)) => Some(message),
        Err(payload) => Some(panic_text(&*payload)),
    };
    let failed = failure.is_some();
    set_last_error(failure);
    i32::from(failed)
}

/// Stops the library's workers. Later calls fail. C calls this before it
/// unloads the library, and never while a call runs.
#[cfg_attr(not(coverage), no_mangle)]
pub extern "C" fn aura_direct_library_shutdown() {
    let _ = std::panic::catch_unwind(library::stop_library_workers);
    clear_direct_module_constants();
    // A C program does not flush Rust's standard output when it exits, so
    // a last line Aura printed without a newline is written here.
    let _ = flush_stdout_result();
}

/// The rendered failure of the calling thread's last call, or null when it
/// succeeded. The text stays valid until the thread's next call.
#[cfg_attr(not(coverage), no_mangle)]
pub extern "C" fn aura_direct_library_last_error() -> *const c_char {
    LAST_ERROR.with(|slot| {
        slot.borrow()
            .as_ref()
            .map_or(std::ptr::null(), |message| message.as_ptr())
    })
}

/// The C copy of the text `value` an export returns, which C frees with
/// the library's `<name>_free`. Consumes `value`. Traps when the text holds
/// a NUL byte, which C would read as its end.
///
/// # Safety
///
/// `value` is an owned reference to a `str` box.
#[cfg_attr(not(coverage), no_mangle)]
pub unsafe extern "C-unwind" fn aura_direct_library_text_result(value: *mut OpaqueValue) -> i64 {
    task_runtime_boundary(|| {
        let text = match unsafe { consume_value(value) } {
            Value::String(text) => text,
            other => runtime_error(format!(
                "an exported function returned `{}` where C expects text",
                value_type_name(&other)
            )),
        };
        match CString::new(text.as_str().as_bytes()) {
            Ok(copy) => copy.into_raw() as i64,
            Err(_) => runtime_diagnostic_error(Diagnostic::coded(
                "AU4005",
                "text returned to C holds a NUL byte, where C text ends",
            )),
        }
    })
}

/// Frees text an export returned.
///
/// # Safety
///
/// `text` is null or came from an export of this library and was not
/// freed before.
#[cfg_attr(not(coverage), no_mangle)]
pub unsafe extern "C" fn aura_direct_library_free_text(text: *mut c_char) {
    if !text.is_null() {
        drop(unsafe { CString::from_raw(text) });
    }
}

#[cfg(test)]
#[path = "native_library_tests.rs"]
mod tests;
