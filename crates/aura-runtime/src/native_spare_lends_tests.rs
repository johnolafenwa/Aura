//! Tests of the spare boxes of lent objects (see the module documentation).

use super::super::class_layouts::tests::{
    field_of, held_book, in_task, text, typed_book, FIRST_TEST_ACCESS,
};
use super::super::{
    aura_direct_instance_end_inline, aura_direct_instance_lend_inline,
    aura_direct_instance_set_field_owned, aura_direct_release_last_owned_value,
    aura_direct_release_value, aura_direct_retain_value, boxed_value, OpaqueValue,
};
use super::{slot_of, SPARES};

fn spare(access: u32) -> *mut OpaqueValue {
    SPARES.with(|spares| spares.0[slot_of(access)].get())
}

#[test]
fn a_freed_lent_box_is_lent_again_over_another_block() {
    in_task(|| {
        const ACCESS: u32 = FIRST_TEST_ACCESS + 0x7100;
        let (first, block, cell) = held_book("SpareAgain", ACCESS);
        let mut second = typed_book("SpareAgain", ACCESS);
        second.insert("title", text("second")).unwrap();
        // SAFETY: the test holds both blocks and reaches them only through
        // the lent box until each lend ends.
        unsafe {
            let lent = aura_direct_instance_lend_inline(cell, block);
            aura_direct_release_last_owned_value(lent);
            assert_eq!(spare(ACCESS), lent);
            // The spare outlives the block it borrowed.
            drop(first);
            let again = aura_direct_instance_lend_inline(cell, second.data());
            assert_eq!(again, lent);
            assert!(spare(ACCESS).is_null());
            assert_eq!(field_of(again, "title"), text("second"));
            assert_eq!((*again).list_elements.get(), second.data() as usize);
            // One lent at the same time is a box of its own.
            let (other, other_block, _) = held_book("SpareAgain", ACCESS);
            let both = aura_direct_instance_lend_inline(cell, other_block);
            assert_ne!(both, again);
            aura_direct_instance_set_field_owned(
                again,
                b"title".as_ptr(),
                5,
                boxed_value(text("changed")),
            );
            assert_eq!(field_of(both, "title"), text("t"));
            // The newest spare stays, by either way a box is freed.
            aura_direct_release_last_owned_value(both);
            assert_eq!(spare(ACCESS), both);
            aura_direct_release_last_owned_value(again);
            assert_eq!(spare(ACCESS), again);
            drop(other);
        }
        assert_eq!(second.get("title").as_deref(), Some(&text("changed")));
    });
}

#[test]
fn a_slot_two_classes_share_gives_each_only_its_own_box() {
    in_task(|| {
        const ACCESS: u32 = FIRST_TEST_ACCESS + 0x7200;
        const OTHER: u32 = ACCESS + super::SLOTS as u32;
        let (_book, block, cell) = held_book("SpareShare", ACCESS);
        let (_other, other_block, other_cell) = held_book("SpareOther", OTHER);
        assert_eq!(slot_of(ACCESS), slot_of(OTHER));
        // SAFETY: as above.
        unsafe {
            let lent = aura_direct_instance_lend_inline(cell, block);
            aura_direct_release_last_owned_value(lent);
            let other = aura_direct_instance_lend_inline(other_cell, other_block);
            assert_ne!(other, lent);
            assert_eq!(spare(ACCESS), lent);
            assert_eq!(field_of(other, "title"), text("t"));
            aura_direct_release_last_owned_value(other);
            assert_eq!(spare(ACCESS), other);
        }
    });
}

#[test]
fn a_box_that_got_fields_of_its_own_or_has_a_second_holder_is_no_spare() {
    in_task(|| {
        const ACCESS: u32 = FIRST_TEST_ACCESS + 0x7300;
        let (_book, block, cell) = held_book("SpareOwn", ACCESS);
        // SAFETY: as above, with a second reference as a callee that keeps
        // the object has.
        unsafe {
            let lent = aura_direct_instance_lend_inline(cell, block);
            aura_direct_retain_value(lent);
            aura_direct_release_value(lent);
            aura_direct_retain_value(lent);
            aura_direct_instance_end_inline(cell, block, lent);
            assert!(spare(ACCESS).is_null());
            assert_eq!(field_of(lent, "title"), text("t"));
            aura_direct_release_last_owned_value(lent);
            assert!(spare(ACCESS).is_null());
        }
    });
}
