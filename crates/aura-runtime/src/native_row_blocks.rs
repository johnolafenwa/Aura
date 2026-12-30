//! Group the headers of short rows that a program saves in a list.
//! The small-block allocator normally interleaves rows with unrelated
//! values. Taking blocks together helps a later scan visit neighbouring
//! rows in order. The hint changes placement only. No Aura value or
//! task reference exists until the caller initializes the block.

use super::{new_box_block, OpaqueValue, SharedType};
use std::cell::RefCell;
use std::mem::MaybeUninit;

// A thread holds at most 63 unused blocks. Box frees the unused storage
// on thread exit, without dropping an uninitialized OpaqueValue.
const GROUP: usize = 64;

struct Reserve {
    element: Option<SharedType>,
    blocks: [Option<Box<MaybeUninit<OpaqueValue>>>; GROUP],
    remaining: usize,
}

thread_local! {
    static ROWS: RefCell<Reserve> = const {
        RefCell::new(Reserve {
            element: None,
            blocks: [const { None }; GROUP],
            remaining: 0,
        })
    };
}

impl Reserve {
    fn matches(&self, element: &SharedType) -> bool {
        self.element
            .as_ref()
            .is_some_and(|saved| std::ptr::eq(saved.as_ref(), element.as_ref()))
    }

    #[inline(never)]
    fn refill(&mut self) {
        for slot in &mut self.blocks {
            *slot = Some(Box::<OpaqueValue>::new_uninit());
        }
        self.remaining = GROUP;
    }

    fn take(&mut self) -> *mut OpaqueValue {
        if self.remaining == 0 {
            self.refill();
        }
        self.remaining -= 1;
        let storage = self.blocks[self.remaining].take().expect("reserved block");
        Box::into_raw(storage).cast()
    }
}

/// Only a successful transfer of a short packed row records its type.
pub(super) fn observe(element: &SharedType) {
    let _ = ROWS.try_with(|rows| {
        let mut rows = rows.borrow_mut();
        if !rows.matches(element) {
            rows.element = Some(element.clone());
        }
    });
}

/// Other lists and allocations during thread teardown take an ordinary
/// block. Both sources have the same layout and global allocator.
#[inline]
pub(super) fn allocate(element: &SharedType) -> *mut OpaqueValue {
    ROWS.try_with(|rows| {
        let mut rows = rows.borrow_mut();
        if rows.matches(element) {
            rows.take()
        } else {
            new_box_block()
        }
    })
    .unwrap_or_else(|_| new_box_block())
}

#[cfg(test)]
pub(super) fn remaining() -> usize {
    ROWS.with(|rows| rows.borrow().remaining)
}
