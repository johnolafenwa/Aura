//! Spare boxes of objects lent from inside other objects.
//!
//! A method that calls `self.recent.push(..)` lends `recent`, a class held
//! inline in `self`, in a box that borrows its fields (see
//! [`super::aura_direct_instance_lend_inline`]). The function keeps the box
//! for its later lends and frees it where it returns, so a short method
//! called in a loop would make and free one on every call. The freed box is
//! kept here instead, and the next lend of the class takes it.
//!
//! A spare belongs to nobody: no ledger links it, its count is zero, and
//! nothing reads the block it last borrowed, which may be gone. A lend
//! takes it out of its slot before it is used, so recursion and a call that
//! lends two objects of a class each have a box of their own. A thread
//! keeps its spares until it ends and hands them to whichever task runs on
//! it: a spare holds nothing of the task that left it.

use super::{
    link_new_box, ClassLayout, InstanceFields, InstanceValue, OpaqueValue, TypedFields, Value,
    FIRST_CLASS_ACCESS, FIRST_ENUM_ACCESS,
};
use std::cell::Cell;
use std::ptr::NonNull;
use std::sync::atomic::Ordering;

/// How many spares a thread keeps. A layout's access code picks its slot,
/// and the newest box of the slot stays.
const SLOTS: usize = 8;

struct SpareLends([Cell<*mut OpaqueValue>; SLOTS]);

impl Drop for SpareLends {
    fn drop(&mut self) {
        for slot in &self.0 {
            free_spare(slot.replace(std::ptr::null_mut()));
        }
    }
}

thread_local! {
    static SPARES: SpareLends =
        const { SpareLends([const { Cell::new(std::ptr::null_mut()) }; SLOTS]) };
}

/// Frees a box a slot held, or nothing for null.
fn free_spare(spare: *mut OpaqueValue) {
    if !spare.is_null() {
        // SAFETY: the slot owned the box, which was counted as freed when it
        // came. It borrows its fields, so dropping it drops none of them.
        drop(unsafe { Box::from_raw(spare) });
    }
}

fn slot_of(access: u32) -> usize {
    access as usize % SLOTS
}

/// Keeps `value`, whose last reference was just dropped, as a spare when it
/// is a box that borrows an object's fields and is otherwise as the lend
/// made it. `false`, with the box untouched, for any other value; the
/// caller frees it.
///
/// # Safety
///
/// `value` is live and confined to this thread, its count is zero, and no
/// ledger links it.
#[inline(always)]
pub(super) unsafe fn keep(value: *mut OpaqueValue) -> bool {
    // SAFETY: the caller's contract.
    let header = unsafe { &*value };
    let access = header.list_access.load(Ordering::Relaxed);
    // Only a box that borrows its block has a length word among the boxes
    // of classes, so most values are told apart by two reads.
    if !(FIRST_CLASS_ACCESS..FIRST_ENUM_ACCESS).contains(&access) || header.list_len.get() == 0 {
        return false;
    }
    // SAFETY: as above.
    unsafe { keep_lent(value, access) }
}

/// The fields of `value` when it is an instance laid out by its class.
fn typed_fields(value: &Value) -> Option<&TypedFields> {
    match value {
        Value::Instance(InstanceValue {
            fields: InstanceFields::Typed(fields),
            ..
        }) => Some(fields),
        _ => None,
    }
}

/// # Safety
///
/// As for [`keep`], with `access` the box's access code.
#[inline(never)]
unsafe fn keep_lent(value: *mut OpaqueValue, access: u32) -> bool {
    // SAFETY: the caller holds the only way to the box.
    let header = unsafe { &*value };
    // SAFETY: as above.
    let (held, name) = unsafe { (&*header.value.get(), &*header.runtime_type_name.get()) };
    let lent = typed_fields(held).is_some_and(|fields| {
        fields.is_lent()
            && name
                .as_ref()
                .is_some_and(|name| name.is_same(&fields.layout().type_tag().name))
    });
    if !lent || !header.shared_lock.load(Ordering::Relaxed).is_null() {
        return false;
    }
    SPARES
        .try_with(|spares| {
            free_spare(spares.0[slot_of(access)].replace(value));
            crate::runtime_value::representation_stats::note_box_freed();
            #[cfg(coverage)]
            super::DIRECT_VALUE_LIVE_COUNT.fetch_sub(1, Ordering::AcqRel);
            true
        })
        .unwrap_or(false)
}

/// A spare box of an object of `layout`, now borrowing `block` and linked
/// as a new box is, or `None` when the thread has none.
///
/// # Safety
///
/// As for [`super::TypedFields::lent`].
pub(super) unsafe fn take(
    layout: &'static ClassLayout,
    block: NonNull<u8>,
) -> Option<*mut OpaqueValue> {
    let boxed = SPARES
        .try_with(|spares| {
            let slot = &spares.0[slot_of(layout.access())];
            let boxed = slot.get();
            // SAFETY: the slot owns the box, and nothing else reaches it.
            let header = unsafe { boxed.as_ref() }?;
            // SAFETY: as above.
            if !typed_fields(unsafe { &*header.value.get() })?.borrows(layout) {
                return None;
            }
            slot.set(std::ptr::null_mut());
            Some(boxed)
        })
        .ok()??;
    #[cfg(all(debug_assertions, not(test)))]
    // SAFETY: the box left its slot, so only this function reaches it.
    unsafe {
        (*boxed).owner_thread = super::direct_value_thread_identity();
    }
    // SAFETY: as above.
    let header = unsafe { &*boxed };
    debug_assert!(header.owner.get().is_null());
    header.ref_count.store(1, Ordering::Relaxed);
    // A write through the runtime cleared the shape; `keep_lent` saw that
    // the name is still the tag's.
    header.shape_tag.store(
        std::ptr::from_ref(layout.type_tag()).cast_mut(),
        Ordering::Relaxed,
    );
    // The two places that hold the block's address, which generated code
    // sets too when a function lends its box again.
    // SAFETY: the length word names the word of the box that holds the
    // address, and the box has not moved since the lend that made it.
    unsafe { (header.list_len.get() as *mut *mut u8).write(block.as_ptr()) };
    header.list_elements.set(block.as_ptr() as usize);
    link_new_box(boxed);
    Some(boxed)
}

#[cfg(test)]
#[path = "native_spare_lends_tests.rs"]
mod tests;
