//! Scoped handoff of a foreign function to the blocking pool.

use super::*;

/// The task's exclusive loan of a foreign call frame. A pool thread
/// holds the lock across C. Revoking the loan either beats that thread
/// to the frame or joins it before any stack can be reused.
pub(super) struct ForeignBorrow(Arc<Mutex<Option<usize>>>);

impl Drop for ForeignBorrow {
    fn drop(&mut self) {
        lock_mutex(&self.0).take();
    }
}

struct Scope {
    _unmanaged: Option<ForeignBorrow>,
}

impl Drop for Scope {
    fn drop(&mut self) {
        // The scheduler owns the revocation key because resetting a
        // native stack on shutdown bypasses Rust destructors.
        with_current_lightweight_task_context(|context| context.foreign_borrow.take());
    }
}

/// Run one foreign invocation and keep its borrowed arguments live until
/// C has returned. No cancellation token or deadline can end this wait.
///
/// # Safety
///
/// The closure and everything it accesses must admit exclusive use on a
/// pool thread. Opaque C pointers have no Rust Send implementation. The
/// blocking declaration makes that promise for this invocation only.
/// The closure must not reenter Aura or retain the borrowed frame.
pub unsafe fn run_blocking_foreign<F: FnOnce()>(operation: F) -> io::Result<()> {
    let pool =
        blocking_io_pool().unwrap_or_else(|error| raise_blocking_io_pool_startup_failure(error));
    let mut operation = Some(operation);
    let address = std::ptr::from_mut(&mut operation) as usize;
    let frame = Arc::new(Mutex::new(Some(address)));
    let mut unmanaged = Some(ForeignBorrow(frame.clone()));
    with_current_lightweight_task_context(|context| {
        context.foreign_borrow.set(unmanaged.take());
    });
    let scope = Scope {
        _unmanaged: unmanaged,
    };

    let result = run_blocking_io_with_deadline_on_pool(
        move || {
            let mut loan = lock_mutex(&frame);
            if let Some(address) = loan.take() {
                // SAFETY: this key is consumed once. Both scope exit and
                // scheduler teardown take this lock before reclaiming the
                // suspended frame. The caller permits transfer to C.
                let slot = unsafe { &mut *(address as *mut Option<F>) };
                slot.take().expect("foreign call frame used once")();
            }
            Ok(())
        },
        None,
        None,
        pool,
    );
    drop(scope);
    result
}
