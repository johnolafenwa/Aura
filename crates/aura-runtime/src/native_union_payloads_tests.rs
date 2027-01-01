use super::*;
use crate::integer::IntegerValue;
use crate::native_runtime::{
    aura_direct_release_value, aura_direct_retain_value, aura_direct_union_payload_copy,
    aura_direct_union_payload_take, boxed_value, share_direct_value, value_ref,
};
use crate::runtime_value::TupleValue;
use aura_core::types::Type;
use std::collections::BTreeMap;

fn int(value: i64) -> Value {
    Value::Int(IntegerValue::from_i64(value))
}

fn pair(value: i64) -> Value {
    Value::Tuple(TupleValue {
        element_types: vec![Type::named("int64"), Type::named("str")].into(),
        elements: vec![int(value), Value::string("text")],
    })
}

/// A boxed `T | None` that holds `payload`.
fn held(payload: impl Into<UnionPayload>) -> *mut OpaqueValue {
    let members = vec![Type::named("int64"), Type::Unit];
    let ty = Type::normalize_union(members, "main", &BTreeMap::new()).expect("a valid union");
    boxed_value(crate::runtime_value::shared_union_value(
        std::sync::Arc::new(ty),
        0,
        payload,
    ))
}

#[test]
fn a_read_borrows_the_box_a_union_keeps_its_payload_in() {
    let payload = boxed_value(pair(1));
    // SAFETY: the box is live, and this thread owns its one reference.
    let union = held(unsafe { UnionPayload::adopt(payload) });
    unsafe {
        let lent = aura_direct_union_payload_lend(union, 0);
        assert_eq!(lent, payload, "the union keeps the box it was given");
        assert_eq!((*lent).ref_count.load(Ordering::Relaxed), 1);
        assert_eq!(value_ref(lent), pair(1));
        assert_eq!(aura_direct_union_payload_lend(union, 0), lent);
        // A member that is not active lends nothing, so the caller's copy
        // reports it. Neither does a null box, or a value that is no union.
        assert!(aura_direct_union_payload_lend(union, 1).is_null());
        assert!(aura_direct_union_payload_lend(std::ptr::null_mut(), 0).is_null());
        assert!(aura_direct_union_payload_lend(lent, 0).is_null());

        // A copy of the union keeps a payload of its own.
        let copy = boxed_value(value_ref(union));
        let copied = aura_direct_union_payload_lend(copy, 0);
        assert_ne!(copied, lent);
        assert_eq!(value_ref(copied), pair(1));
        aura_direct_release_value(copy);

        // The last owner takes the box itself.
        let taken = aura_direct_union_payload_take(union, 0);
        assert_eq!(taken, payload);
        aura_direct_release_value(taken);
    }
}

#[test]
fn a_payload_changed_in_place_is_borrowed_from_a_new_box() {
    let union = held(pair(1));
    unsafe {
        super::super::value_mut(union, |value| {
            let Value::Union(union) = value else {
                panic!("a union");
            };
            assert!(matches!(union.payload, UnionPayload::Boxed(_)));
            *union.payload = pair(2);
            assert!(matches!(union.payload, UnionPayload::Plain(_)));
        });
        // Another holder may read the plain payload meanwhile, so it stays.
        aura_direct_retain_value(union);
        assert!(aura_direct_union_payload_lend(union, 0).is_null());
        aura_direct_release_value(union);
        let lent = aura_direct_union_payload_lend(union, 0);
        assert_eq!(value_ref(lent), pair(2));
        assert_eq!(aura_direct_union_payload_lend(union, 0), lent);
        aura_direct_release_value(union);
    }
}

#[test]
fn a_scalar_or_shared_payload_is_copied() {
    unsafe {
        // SAFETY: each box is new and owned by this thread.
        let scalar = held(UnionPayload::adopt(boxed_value(int(5))));
        assert!(aura_direct_union_payload_lend(scalar, 0).is_null());
        let copy = aura_direct_union_payload_copy(scalar, 0);
        assert_eq!(value_ref(copy), int(5));
        aura_direct_release_value(copy);
        aura_direct_release_value(scalar);

        // Another thread may change a shared union while this one reads.
        let shared = held(pair(3));
        share_direct_value(shared);
        assert!(aura_direct_union_payload_lend(shared, 0).is_null());
        let copy = aura_direct_union_payload_copy(shared, 0);
        assert_eq!(value_ref(copy), pair(3));
        aura_direct_release_value(copy);
        aura_direct_release_value(shared);

        // A payload someone else also holds is copied into the union.
        let payload = boxed_value(pair(4));
        aura_direct_retain_value(payload);
        let union = held(UnionPayload::adopt(payload));
        assert_ne!(aura_direct_union_payload_lend(union, 0), payload);
        aura_direct_release_value(union);
        assert_eq!(value_ref(payload), pair(4));
        aura_direct_release_value(payload);
    }
}

#[test]
fn a_payload_reads_compares_and_prints_as_its_value() {
    let boxed = UnionPayload::from(pair(1));
    let plain = UnionPayload::Plain(pair(1));
    assert!(matches!(boxed, UnionPayload::Boxed(_)));
    assert!(matches!(UnionPayload::from(int(1)), UnionPayload::Plain(_)));
    assert!(matches!(
        UnionPayload::from(Value::string("a")),
        UnionPayload::Plain(_)
    ));
    assert_eq!(boxed, plain);
    assert_eq!(format!("{boxed:?}"), format!("{:?}", pair(1)));
    assert_eq!(boxed.clone().into_value(), pair(1));
    assert_eq!(plain.clone(), boxed);
    assert_eq!(plain.into_value(), pair(1));
}

#[test]
fn a_lent_union_gives_its_tag_and_one_word() {
    let mut word = 0i64;
    let payload = boxed_value(pair(1));
    // SAFETY: the box is live, and this thread owns its one reference.
    let union = held(unsafe { UnionPayload::adopt(payload) });
    unsafe {
        assert_eq!(aura_direct_union_lend_word(union, &mut word), 0);
        assert_eq!(word as *mut OpaqueValue, payload);
        assert_eq!((*payload).ref_count.load(Ordering::Relaxed), 1);
        aura_direct_release_value(union);

        // A payload the union keeps as a value gets its box once.
        let plain = held(pair(2));
        assert_eq!(aura_direct_union_lend_word(plain, &mut word), 0);
        let first = word;
        assert_eq!(value_ref(first as *mut OpaqueValue), pair(2));
        assert_eq!(aura_direct_union_lend_word(plain, &mut word), 0);
        assert_eq!(word, first);
        aura_direct_release_value(plain);

        for (value, bits) in [
            (int(-5), -5),
            (Value::Bool(true), 1),
            (Value::Float(1.5), 1.5f64.to_bits() as i64),
            (Value::Unit, 0),
        ] {
            let scalar = held(value);
            assert_eq!(aura_direct_union_lend_word(scalar, &mut word), 0);
            assert_eq!(word, bits);
            aura_direct_release_value(scalar);
        }

        // Nothing else lends: no box, no union, or a shared payload.
        word = 77;
        assert_eq!(
            aura_direct_union_lend_word(std::ptr::null_mut(), &mut word),
            -1
        );
        let number = boxed_value(int(1));
        assert_eq!(aura_direct_union_lend_word(number, &mut word), -1);
        aura_direct_release_value(number);
        let shared = held(pair(3));
        share_direct_value(shared);
        assert_eq!(aura_direct_union_lend_word(shared, &mut word), -1);
        aura_direct_release_value(shared);
        assert_eq!(word, 77);
    }
}

#[test]
fn a_lent_union_gives_text_a_box_and_refuses_a_wide_integer() {
    let mut word = 0i64;
    unsafe {
        // SAFETY: each box is new and owned by this thread. Text lies in the
        // union itself until the first read lends it.
        let text = held(Value::string("text"));
        aura_direct_retain_value(text);
        assert_eq!(aura_direct_union_lend_word(text, &mut word), -1);
        aura_direct_release_value(text);
        assert_eq!(aura_direct_union_lend_word(text, &mut word), 0);
        assert_eq!(value_ref(word as *mut OpaqueValue), Value::string("text"));
        let first = word;
        assert_eq!(aura_direct_union_lend_word(text, &mut word), 0);
        assert_eq!(word, first);
        aura_direct_release_value(text);

        // A `uint64` travels as its bits, and a wider one fits no word.
        let bits = held(Value::Int(IntegerValue::from_u64(u64::MAX)));
        assert_eq!(aura_direct_union_lend_word(bits, &mut word), 0);
        assert_eq!(word, -1);
        aura_direct_release_value(bits);
        let wide = held(Value::Int(IntegerValue::from_literal(1 << 70)));
        assert_eq!(aura_direct_union_lend_word(wide, &mut word), -1);
        aura_direct_release_value(wide);
    }
}

/// The box of a union shows its member and that member's word to generated
/// code, follows every change, and shows nothing once it is shared or
/// frozen.
#[test]
fn the_box_of_a_union_shows_the_word_of_its_member() {
    use crate::native_runtime::{freeze_direct_value, value_mut, UNION_VIEW_ACCESS};
    let view = |boxed: *mut OpaqueValue| {
        // SAFETY: the box is live and confined to this thread.
        let header = unsafe { &*boxed };
        (header.list_access.load(Ordering::Relaxed) == UNION_VIEW_ACCESS)
            .then(|| (header.list_len.get(), header.list_elements.get() as i64))
    };
    let change = |boxed: *mut OpaqueValue, payload: Value| unsafe {
        value_mut(boxed, |value| {
            let Value::Union(union) = value else {
                panic!("a union");
            };
            union.payload = UnionPayload::Plain(payload);
        });
    };
    let mut word = 0i64;
    let union = held(int(-5));
    assert_eq!(view(union), Some((0, -5)));
    change(union, Value::Float(2.5));
    assert_eq!(view(union), Some((0, 2.5f64.to_bits() as i64)));
    // A text that lies in the union itself is shown from its first read on.
    change(union, Value::string("text"));
    assert_eq!(view(union), None);
    unsafe {
        assert_eq!(aura_direct_union_lend_word(union, &mut word), 0);
        assert_eq!(view(union), Some((0, word)));
        assert_eq!(value_ref(word as *mut OpaqueValue), Value::string("text"));
        change(union, pair(4));
        assert_eq!(view(union), None, "the old payload's box is gone");
        share_direct_value(union);
        assert_eq!(view(union), None);
        aura_direct_release_value(union);

        let frozen = held(int(3));
        freeze_direct_value(frozen);
        assert_eq!(view(frozen), None);
    }
}

/// A union appended to a list stays in its box, which the list lends.
#[test]
fn a_list_keeps_an_appended_union_in_its_box() {
    use crate::native_runtime::{
        aura_direct_vec_empty, aura_direct_vec_lend, aura_direct_vec_push_in_place,
    };
    let list = aura_direct_vec_empty();
    let first = held(int(1));
    let second = held(pair(2));
    aura_direct_vec_push_in_place(list, first);
    aura_direct_vec_push_in_place(list, second);
    for (index, boxed) in [(0, first), (1, second), (-1, second)] {
        let lent = aura_direct_vec_lend(list, index, 0, 0);
        assert_eq!(lent, boxed.wrapping_byte_add(1), "{index}");
    }
    // SAFETY: this thread owns the list's one reference.
    unsafe { aura_direct_release_value(list) };
}
