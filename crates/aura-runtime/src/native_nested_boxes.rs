//! Copies and drops values nested in boxes as deep as a program builds them.
//!
//! A class that holds itself, such as the node of a syntax tree or of a
//! linked list, keeps the value it holds in a box of its block. Copying or
//! dropping the block copies or drops that box, whose value may hold another
//! block, and so on for as many levels as the program made. The first
//! [`NESTED_LEVELS`] levels recurse, which costs least. A box below them
//! waits in a list of the thread, and the outermost box takes the list's
//! boxes one by one once its own value is done, so the depth of a value never
//! reaches the call stack.
//!
//! Neither walk runs program code or switches tasks, so the thread's list
//! belongs to one walk at a time.

use std::cell::{Cell, RefCell};
use std::sync::atomic::Ordering;

use super::{
    element_boxed_value, follow_inline_block, record_typed_variant_shape, release_untracked_value,
    OpaqueValue,
};
use crate::runtime_value::Value;

/// How many boxes inside one another a walk follows by recursion. A level
/// takes a few hundred bytes of stack, and a task's stack holds many times
/// this many.
const NESTED_LEVELS: u32 = 32;

/// One kind of walk of the running thread.
struct Walk<T> {
    levels: Cell<u32>,
    waiting: RefCell<Vec<T>>,
}

impl<T> Walk<T> {
    const fn new() -> Self {
        Self {
            levels: Cell::new(0),
            waiting: RefCell::new(Vec::new()),
        }
    }

    /// Runs `work` one level down, then, at the outermost level, `rest` for
    /// each item that waits. Items `rest` adds wait in turn.
    fn descend<R>(&self, work: impl FnOnce() -> R, rest: impl Fn(T)) -> R {
        /// Leaves the level, also when the walk stops with an error. An
        /// outermost walk that stops forgets what still waited.
        struct Level<'w, T>(&'w Walk<T>, u32);
        impl<T> Drop for Level<'_, T> {
            fn drop(&mut self) {
                self.0.levels.set(self.1);
                if self.1 == 0 {
                    self.0.waiting.borrow_mut().clear();
                }
            }
        }
        let outer = self.levels.get();
        let level = Level(self, outer);
        self.levels.set(outer + 1);
        let result = work();
        if outer == 0 {
            loop {
                let next = self.waiting.borrow_mut().pop();
                let Some(next) = next else { break };
                rest(next);
            }
        }
        drop(level);
        result
    }

    fn is_deep(&self) -> bool {
        self.levels.get() >= NESTED_LEVELS
    }
}

/// A box still to be copied: the box it copies, and the new box, which
/// holds the unit value until then.
type WaitingCopy = (*const OpaqueValue, *mut OpaqueValue);

thread_local! {
    static RELEASES: Walk<*mut OpaqueValue> = const { Walk::new() };
    static COPIES: Walk<WaitingCopy> = const { Walk::new() };
}

/// Whether `value` may hold a box that holds a value like it in turn. A
/// collection is left out: a copy of one shares its storage.
fn nests(value: &Value) -> bool {
    matches!(
        value,
        Value::Instance(_) | Value::EnumVariant(_) | Value::Union(_) | Value::Tuple(_)
    )
}

/// Releases the reference a block holds to `boxed`, as
/// [`release_untracked_value`] does. A null box, a value moved out, holds
/// none.
///
/// # Safety
///
/// `boxed` is null or a live box, and the caller hands its reference over.
pub(super) unsafe fn release_nested_box(boxed: *mut OpaqueValue) {
    // SAFETY: the caller's contract. With one reference left, nothing else
    // reads or changes the value.
    let deeper = unsafe {
        !boxed.is_null()
            && (*boxed).ref_count.load(Ordering::Acquire) == 1
            && nests(&*(*boxed).value.get())
    };
    if deeper {
        let walked = RELEASES.try_with(|walk| {
            if walk.is_deep() {
                walk.waiting.borrow_mut().push(boxed);
            } else {
                // SAFETY: the caller's contract, and each waiting box came
                // with its reference.
                walk.descend(
                    || unsafe { release_untracked_value(boxed) },
                    |waiting| unsafe { release_untracked_value(waiting) },
                );
            }
        });
        if walked.is_ok() {
            return;
        }
    }
    // SAFETY: the caller's contract.
    unsafe { release_untracked_value(boxed) }
}

/// A new box with a copy of the value of `boxed` under its type tag, or null
/// for a null box. The holder's access covers `boxed`.
///
/// # Safety
///
/// `boxed` is null or a live box that nothing changes meanwhile. The caller
/// keeps the copy where it is until the outermost copy ends, and reads
/// nothing of it before.
pub(super) unsafe fn copy_nested_box(boxed: *mut OpaqueValue) -> *mut OpaqueValue {
    if boxed.is_null() {
        return boxed;
    }
    // SAFETY: the caller's contract.
    unsafe {
        let value = (*boxed).held_value();
        if nests(value) {
            let walked = COPIES.try_with(|walk| {
                if walk.is_deep() {
                    let copy = element_boxed_value(Value::Unit);
                    walk.waiting.borrow_mut().push((boxed, copy));
                    return copy;
                }
                let value =
                    walk.descend(|| value.clone(), |(source, copy)| fill_copy(source, copy));
                tagged_copy(boxed, value)
            });
            if let Ok(copy) = walked {
                return copy;
            }
        }
        tagged_copy(boxed, value.clone())
    }
}

/// A new box that holds `value` under the type tag of `source`.
unsafe fn tagged_copy(source: *const OpaqueValue, value: Value) -> *mut OpaqueValue {
    let copy = element_boxed_value(value);
    // SAFETY: the copy is new and confined to this thread, and the caller's
    // access covers `source`.
    unsafe { *(*copy).runtime_type_name.get() = (*(*source).runtime_type_name.get()).clone() };
    copy
}

/// Gives `copy`, a box that waited, the copy of the value of `source`.
unsafe fn fill_copy(source: *const OpaqueValue, copy: *mut OpaqueValue) {
    // SAFETY: the source outlives the outermost copy, and nothing reads the
    // new box before that copy ends.
    unsafe {
        let value = (*source).held_value().clone();
        *(*copy).value.get() = value;
        (*copy).refresh_list_view();
        follow_inline_block(&*copy);
        record_typed_variant_shape(copy);
        *(*copy).runtime_type_name.get() = (*(*source).runtime_type_name.get()).clone();
    }
}
