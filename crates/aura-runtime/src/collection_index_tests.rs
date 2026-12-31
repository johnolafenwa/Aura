use super::*;
use crate::integer::{IntegerKind, IntegerRepresentation, IntegerValue};
use crate::runtime_value::{InstanceValue, TupleValue, UnionValue, VecValue};
use aura_core::types::Type;
use std::collections::BTreeMap;

fn int(value: i64) -> Value {
    Value::Int(IntegerValue::from_i64(value))
}

fn text(value: &str) -> Value {
    Value::String(value.to_string().into())
}

fn keys(entries: &DictEntries) -> Vec<Value> {
    entries.iter().map(|(key, _)| key.clone()).collect()
}

#[test]
fn equal_values_hash_the_same() {
    let typed = Value::Int(
        IntegerValue::from_typed_signed(7, IntegerKind::Int32).expect("7 fits in int32"),
    );
    assert_eq!(typed, int(7));
    assert_eq!(hash_value(&typed), hash_value(&int(7)));

    assert_eq!(Value::Float(0.0), Value::Float(-0.0));
    assert_eq!(
        hash_value(&Value::Float(0.0)),
        hash_value(&Value::Float(-0.0))
    );

    let union_type = Type::normalize_union(
        vec![Type::named("int64"), Type::Unit],
        "main",
        &BTreeMap::new(),
    )
    .expect("normalized union");
    let Type::Union(members) = &union_type else {
        panic!("expected a union type");
    };
    let member_index = members
        .members
        .iter()
        .position(|member| *member == Type::named("int64"))
        .expect("int64 member");
    let union = Value::Union(Box::new(UnionValue {
        union_type: union_type.into(),
        member_index,
        payload: int(3).into(),
    }));
    assert_eq!(union, int(3));
    assert_eq!(hash_value(&union), hash_value(&int(3)));

    let mut fields = BTreeMap::new();
    fields.insert("x".to_string(), int(1));
    let plain = Value::Instance(InstanceValue {
        class_name: crate::runtime_value::RuntimeName::from("Point".to_string()),
        fields: fields.clone().into(),
    });
    fields.insert(DIRECT_RUNTIME_TYPE_FIELD.to_string(), text("Point"));
    let tagged = Value::Instance(InstanceValue {
        class_name: crate::runtime_value::RuntimeName::from("Point".to_string()),
        fields: fields.into(),
    });
    assert_eq!(plain, tagged);
    assert_eq!(hash_value(&plain), hash_value(&tagged));
}

#[test]
fn queues_with_the_same_values_are_one_key_however_they_are_split() {
    let list = |values: &[i64]| {
        let values: Vec<Value> = values.iter().copied().map(int).collect();
        Value::Vec(VecValue::new(Type::named("int64"), values.into()))
    };
    // The left list is in reverse order.
    let named = |class: &str, left: &[i64], right: &[i64]| {
        let fields = BTreeMap::from([
            ("left".to_string(), list(left)),
            ("right".to_string(), list(right)),
        ]);
        Value::Instance(InstanceValue {
            class_name: crate::runtime_value::RuntimeName::from(class.to_string()),
            fields: fields.into(),
        })
    };
    let queue = |left: &[i64], right: &[i64]| named("collections.Deque", left, right);
    let first = queue(&[], &[1, 2, 3]);
    for same in [queue(&[1], &[2, 3]), queue(&[3, 2, 1], &[])] {
        assert_eq!(first, same);
        assert_eq!(hash_value(&first), hash_value(&same));
    }
    for other in [
        queue(&[], &[1, 2]),
        queue(&[], &[1, 2, 3, 4]),
        queue(&[1, 2], &[3]),
    ] {
        assert_ne!(first, other);
        assert_ne!(hash_value(&first), hash_value(&other));
    }
    assert_eq!(queue(&[], &[]), queue(&[], &[]));
    // A program's own class of the same shape compares its fields.
    assert_ne!(named("Pair", &[1], &[2]), named("Pair", &[], &[1, 2]));
}

#[test]
fn different_strings_usually_hash_differently() {
    assert_ne!(hash_value(&text("a")), hash_value(&text("b")));
    assert_ne!(hash_value(&int(1)), hash_value(&int(2)));
}

#[test]
fn deep_keys_hash_without_recursion() {
    let mut value = int(0);
    for _ in 0..100_000 {
        value = Value::Tuple(TupleValue {
            element_types: vec![Type::named("int64")].into(),
            elements: vec![value],
        });
    }
    let hash = hash_value(&value);
    assert_eq!(hash, hash_value(&value));
    // Drop the deep value without recursing through `Drop`.
    let mut pending = vec![value];
    while let Some(next) = pending.pop() {
        if let Value::Tuple(tuple) = next {
            pending.extend(tuple.elements);
        }
    }
}

#[test]
fn map_keeps_insertion_order_across_the_index_threshold() {
    let mut entries = DictEntries::new();
    for index in (0..100).rev() {
        assert_eq!(entries.insert(int(index), int(index * 10)), None);
    }
    assert_eq!(entries.len(), 100);
    assert_eq!(entries.get(0).unwrap().0, int(99));
    assert_eq!(entries.get(99).unwrap().0, int(0));
    for index in 0..100 {
        assert_eq!(entries.value_of(&int(index)), Some(&int(index * 10)));
    }
    assert_eq!(entries.value_of(&int(100)), None);

    // Replacing a value keeps the slot and the original key.
    assert_eq!(entries.insert(int(50), int(-1)), Some(int(500)));
    assert_eq!(entries.position(&int(50)), Some(49));
    assert_eq!(entries.len(), 100);
}

#[test]
fn map_removal_keeps_the_order_of_the_rest() {
    let mut entries = DictEntries::new();
    for index in 0..20 {
        entries.insert(text(&format!("k{index}")), int(index));
    }
    let removed = entries.remove(&text("k3"));
    assert_eq!(removed, Some((text("k3"), int(3))));
    assert_eq!(entries.remove(&text("k3")), None);
    assert_eq!(entries.len(), 19);
    let expected: Vec<Value> = (0..20)
        .filter(|index| *index != 3)
        .map(|index| text(&format!("k{index}")))
        .collect();
    assert_eq!(keys(&entries), expected);
    for index in (0..20).filter(|index| *index != 3) {
        assert_eq!(
            entries.value_of(&text(&format!("k{index}"))),
            Some(&int(index))
        );
    }

    // Shrinking below the threshold falls back to scanning.
    while entries.len() > 2 {
        let key = entries.first().unwrap().0.clone();
        entries.remove(&key);
    }
    assert_eq!(entries.value_of(&text("k18")), Some(&int(18)));
    assert_eq!(entries.value_of(&text("k19")), Some(&int(19)));
    entries.clear();
    assert!(entries.is_empty());
    assert_eq!(entries.value_of(&text("k19")), None);
}

#[test]
fn wrapped_entries_find_the_first_equal_key() {
    let mut raw: Vec<(Value, Value)> = (0..12).map(|index| (int(index), int(index))).collect();
    raw.push((int(5), int(-5)));
    let entries = DictEntries::from(raw);
    assert_eq!(entries.value_of(&int(5)), Some(&int(5)));
    let clone = DictEntries::cloned_from(entries.clone().into_vec(), &entries);
    assert_eq!(clone.value_of(&int(11)), Some(&int(11)));
}

/// Reads by position agree with a list of the same members through removals,
/// insertions, packing and clones, whatever place the last read left.
#[test]
fn set_positions_follow_removals() {
    let mut elements = SetElements::new();
    let mut model: Vec<i64> = (0..400).collect();
    for &member in &model {
        elements.insert(int(member));
    }
    let mut state = 7usize;
    let mut next = move |below: usize| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (state >> 33) % below
    };
    for step in 0..3000 {
        let index = next(model.len() + 2);
        match next(8) {
            0 => {
                let member = 1000 + step;
                assert!(elements.insert_i64(member));
                model.push(member);
            }
            1 if model.len() > 60 => {
                let expected = (index < model.len()).then(|| int(model.remove(index)));
                assert_eq!(elements.remove_index(index), expected);
            }
            2 if model.len() > 60 && index < model.len() => {
                let member = int(model.remove(index));
                assert_eq!(elements.remove(&member), Some(member));
            }
            3 if model.len() > 60 => assert_eq!(elements.pop(), model.pop().map(int)),
            4 => elements = elements.clone(),
            _ => {
                for index in index..index + 5 {
                    let expected = model.get(index).copied().map(int);
                    assert_eq!(elements.get(index).cloned(), expected);
                }
            }
        }
        assert_eq!(elements.len(), model.len());
    }
    let left: Vec<_> = model.into_iter().map(int).collect();
    assert!(elements.iter().eq(left.iter()));
}

#[test]
fn set_insert_contains_and_remove() {
    let mut elements = SetElements::new();
    for index in 0..50 {
        assert!(elements.insert(int(index * 3)));
    }
    assert!(!elements.insert(int(0)));
    assert_eq!(elements.len(), 50);
    assert!(elements.contains_key(&int(147)));
    assert!(!elements.contains_key(&int(148)));
    assert_eq!(elements.remove(&int(3)), Some(int(3)));
    assert!(!elements.contains_key(&int(3)));
    assert_eq!(elements.get(1), Some(&int(6)));
    assert_eq!(elements.remove_index(0), Some(int(0)));
    assert_eq!(elements.remove_index(48), None);
    assert!(elements.contains_key(&int(147)));
    assert_eq!(elements.pop(), Some(int(147)));
    assert!(!elements.contains_key(&int(147)));
    assert!(elements.contains_key(&int(9)));
}

/// Integers of every width, each equal to `value`, in both representations
/// where the value allows.
fn integers_equal_to(value: i128) -> Vec<Value> {
    let mut integers = Vec::new();
    for kind in [
        IntegerKind::Int8,
        IntegerKind::Int16,
        IntegerKind::Int32,
        IntegerKind::Int64,
        IntegerKind::Int128,
        IntegerKind::Uint8,
        IntegerKind::Uint16,
        IntegerKind::Uint32,
        IntegerKind::Uint64,
        IntegerKind::Uint128,
    ] {
        let typed = if value < 0 || kind.is_signed() {
            IntegerValue::from_typed_signed(value, kind)
        } else {
            IntegerValue::from_typed_unsigned(value as u128, kind)
        };
        if let Some(typed) = typed {
            integers.push(Value::Int(typed));
        }
    }
    integers.push(Value::Int(IntegerValue::from_representation(
        IntegerRepresentation::Signed(value),
    )));
    if value >= 0 {
        integers.push(Value::Int(IntegerValue::from_representation(
            IntegerRepresentation::Unsigned(value as u128),
        )));
    }
    integers
}

#[test]
fn equal_integers_of_every_width_hash_the_same() {
    let wide = i128::from(i64::MAX) + 1;
    for value in [
        0,
        1,
        -1,
        7,
        255,
        -128,
        i128::from(i64::MIN),
        i128::from(i64::MAX),
        wide,
        -wide - 1,
        i128::MAX,
    ] {
        let integers = integers_equal_to(value);
        assert!(integers.len() >= 2, "{value} has several widths");
        let hash = hash_value(&integers[0]);
        for integer in &integers {
            assert_eq!(*integer, integers[0], "{value} compares equal");
            assert_eq!(hash_value(integer), hash, "{value} as {integer:?}");
        }
        if let Ok(narrow) = i64::try_from(value) {
            assert_eq!(hash_i64(narrow), hash, "{value} hashes as an i64");
        }
    }
    let top = Value::Int(IntegerValue::from_literal(u128::MAX));
    assert_eq!(hash_value(&top), hash_value(&top.clone()));
    assert_ne!(hash_value(&int(1)), hash_value(&Value::Bool(true)));
}

#[test]
fn int64_probes_agree_with_value_probes_across_widths() {
    for count in [3_i64, 40] {
        let mut elements = SetElements::new();
        for index in 0..count {
            let value = i128::from(index * 7 - 70);
            let widths = integers_equal_to(value);
            elements.insert(widths[index as usize % widths.len()].clone());
        }
        elements.insert(text("7"));
        let mut entries = DictEntries::new();
        for (position, element) in elements.iter().enumerate() {
            entries.insert(element.clone(), int(position as i64));
        }
        for probe in [
            i64::MIN,
            -70,
            -7,
            -1,
            0,
            7,
            8,
            7 * 39 - 70,
            7 * 40 - 70,
            i64::MAX,
        ] {
            assert_eq!(elements.position_i64(probe), elements.position(&int(probe)));
            assert_eq!(entries.position_i64(probe), entries.position(&int(probe)));
            for width in integers_equal_to(i128::from(probe)) {
                assert_eq!(elements.position(&width), elements.position(&int(probe)));
            }
        }
        let mut copy = elements.clone();
        assert!(!copy.insert_i64(-70));
        assert!(!copy.insert_i64(7 * (count - 1) - 70));
        assert!(copy.insert_i64(1));
        assert!(!copy.insert(int(1)));
        assert!(!copy.insert(integers_equal_to(1)[0].clone()));
        assert_eq!(copy.len(), elements.len() + 1);
        assert_eq!(copy.last(), Some(&int(1)));
        assert_eq!(copy.position_i64(1), Some(elements.len()));
        assert_eq!(elements.position_i64(1), None);
    }
}

#[test]
fn collected_entries_index_and_clone_with_their_index() {
    let elements: SetElements = (0..30).map(int).collect();
    assert_eq!(elements.position(&int(29)), Some(29));
    let copy = elements.clone();
    assert_eq!(copy.position(&int(12)), Some(12));
    assert!(copy == (0..30).map(int).collect::<Vec<_>>());
    let small: SetElements = (0..3).map(int).collect();
    assert_eq!(small.clone().into_vec(), vec![int(0), int(1), int(2)]);
}

#[test]
fn indexed_entries_stay_no_larger_than_a_vec() {
    assert!(std::mem::size_of::<DictEntries>() <= std::mem::size_of::<Vec<(Value, Value)>>());
    assert!(std::mem::size_of::<SetElements>() <= std::mem::size_of::<Vec<Value>>());
}

#[test]
fn clones_share_storage_until_a_write() {
    for size in [3, INDEX_THRESHOLD * 4] {
        let original: DictEntries = (0..size as i64)
            .map(|index| (int(index), text("v")))
            .collect();
        let mut copy = original.clone();
        assert!(original.is_shared() && copy.is_shared());
        assert!(std::ptr::eq(
            copy.first().unwrap(),
            original.first().unwrap()
        ));

        copy.insert(int(0), text("changed"));
        assert!(!original.is_shared() && !copy.is_shared());
        assert_eq!(original.value_of(&int(0)), Some(&text("v")));
        assert_eq!(copy.value_of(&int(0)), Some(&text("changed")));

        let mut grown = original.clone();
        grown.insert(int(size as i64), text("new"));
        assert_eq!(original.len(), size);
        assert_eq!(grown.len(), size + 1);
        assert!(!original.contains_key(&int(size as i64)));

        let mut removed = original.clone();
        removed.remove(&int(1));
        assert_eq!(removed.get(1), Some(&(int(2), text("v"))));
        assert_eq!(original.position(&int(2)), Some(2));

        let mut holed = original.clone();
        holed.remove(&int(1));
        assert_eq!(holed.len(), size - 1);
        assert_eq!(original.len(), size);
        assert_eq!(original.value_of(&int(1)), Some(&text("v")));

        let mut popped = original.clone();
        assert!(popped.pop().is_some());
        assert_eq!(original.len(), size);

        let mut written = original.clone();
        *written.value_at_mut(0) = text("w");
        assert_eq!(original.value_of(&int(0)), Some(&text("v")));

        let mut cleared = original.clone();
        cleared.clear();
        assert!(cleared.is_empty());
        assert_eq!(original.len(), size);
        assert_eq!(original.clone().into_vec().len(), size);

        let mut reserved = original.clone();
        reserved.try_reserve(4).expect("reserve");
        assert!(!original.is_shared());
    }
}

#[test]
fn shared_vecs_copy_on_the_first_write() {
    let original: SharedVec<Value> = vec![int(1), int(2)].into();
    let mut copy = original.clone();
    assert!(original.is_shared());
    assert_eq!(copy.as_ptr(), original.as_ptr());
    copy.push(int(3));
    assert!(!original.is_shared());
    assert_eq!(*original, vec![int(1), int(2)]);
    assert_eq!(copy, vec![int(1), int(2), int(3)]);

    let mut doubled = original.clone();
    for value in &mut doubled {
        *value = int(9);
    }
    assert_eq!(original, vec![int(1), int(2)]);
    assert_eq!(doubled.iter().count(), 2);
    assert_eq!((&doubled).into_iter().count(), 2);
    assert_eq!(original.clone().into_iter().count(), 2);
    assert_eq!(original.clone().into_vec(), vec![int(1), int(2)]);
    assert!(SharedVec::<Value>::default().is_empty());
    assert_eq!((0..3).map(int).collect::<SharedVec<_>>().len(), 3);
    let nan: SharedVec<Value> = vec![Value::Float(f64::NAN)].into();
    assert_ne!(nan, nan.clone());
}

/// An element that counts its drops, and its clones as new elements.
#[derive(Debug)]
struct Counted(std::sync::Arc<std::sync::atomic::AtomicUsize>);

impl Clone for Counted {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

#[test]
fn shared_vecs_with_no_storage_and_shared_empty_storage_drop_cleanly() {
    let drops = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let dropped = || drops.load(std::sync::atomic::Ordering::SeqCst);
    // A handle that never had storage drops nothing.
    drop(SharedVec::<Counted>::new());
    // One that reserved storage and holds no element frees the storage.
    let mut reserved = SharedVec::<Counted>::new();
    reserved.reserve(8);
    drop(reserved);
    // A clone of an empty handle counts its holders, and each drops once.
    let empty = SharedVec::<Counted>::new();
    let copy = empty.clone();
    drop(empty);
    drop(copy);
    // Elements still drop, also once storage was emptied and filled again.
    let mut list = SharedVec::from(vec![Counted(drops.clone())]);
    list.clear();
    assert_eq!(dropped(), 1);
    list.push(Counted(drops.clone()));
    drop(list);
    assert_eq!(dropped(), 2);
}

#[test]
fn shared_vecs_drop_their_elements_once_whichever_handle_goes_last() {
    let drops = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let dropped = || drops.load(std::sync::atomic::Ordering::SeqCst);
    let make = || SharedVec::from(vec![Counted(drops.clone()), Counted(drops.clone())]);

    // A handle that was never cloned owns its storage alone.
    let alone = make();
    assert!(!alone.is_shared());
    drop(alone);
    assert_eq!(dropped(), 2);

    // The original first, then the clone; and the other way around.
    let (first, second) = (make(), make());
    let (first_clone, second_clone) = (first.clone(), second.clone());
    drop(first);
    assert!(!first_clone.is_shared());
    drop(second_clone);
    assert!(!second.is_shared());
    assert_eq!(dropped(), 2);
    drop(first_clone);
    drop(second);
    assert_eq!(dropped(), 6);

    // The last handle left writes the storage it has, with no copy.
    let mut kept = make();
    kept.reserve(4);
    let other = kept.clone();
    let storage = kept.as_ptr();
    assert!(kept.unshared_mut().is_none());
    drop(other);
    assert!(kept.unshared_mut().is_some());
    kept.push(Counted(drops.clone()));
    assert_eq!(kept.len(), 3);
    kept.truncate(2);
    assert_eq!((kept.as_ptr(), dropped()), (storage, 7));
    // It can be shared again, and a write to a shared handle copies.
    let mut again = kept.clone();
    assert!(kept.is_shared() && again.is_shared());
    again.pop();
    assert_eq!((kept.len(), again.len(), dropped()), (2, 1, 8));
    assert!(!kept.is_shared() && !again.is_shared());
    assert_ne!(kept.as_ptr(), again.as_ptr());

    // Moving the elements out copies them only while they are shared.
    let shared = kept.clone();
    let copied = shared.into_vec();
    assert_ne!(copied.as_ptr(), kept.as_ptr());
    let storage = kept.as_ptr();
    let moved = kept.into_vec();
    assert_eq!(moved.as_ptr(), storage);
    drop((copied, moved, again));
    assert_eq!(dropped(), 13);
    assert_eq!(
        format!("{:?}", SharedVec::from(vec![1, 2])),
        "SharedVec([1, 2])"
    );
}

#[test]
fn shared_vecs_are_cloned_and_dropped_from_several_threads_at_once() {
    let drops = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    for _ in 0..200 {
        // The threads clone one handle that has no count yet, as readers
        // of a shared list do under its read lock.
        let original = SharedVec::from(vec![Counted(drops.clone())]);
        let original = &original;
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(move || {
                    let mut copy = original.clone();
                    assert_eq!(copy.len(), 1);
                    let again = copy.clone();
                    // A write to a shared handle leaves the others whole.
                    copy.push(original[0].clone());
                    assert_eq!((again.len(), copy.len()), (1, 2));
                });
            }
        });
        assert!(!original.is_shared());
    }
    // Each round drops the element, and each thread's copy of it and the
    // one it appended.
    assert_eq!(
        drops.load(std::sync::atomic::Ordering::SeqCst),
        200 * (1 + 4 * 2)
    );
}

#[test]
fn string_keys_hash_the_same_bare_and_inside_a_union() {
    let text = Value::String("ready".to_string().into());
    let union_type = Type::normalize_union(
        vec![Type::named("str"), Type::named("int64")],
        "main",
        &BTreeMap::new(),
    )
    .expect("normalized union");
    let Type::Union(members) = &union_type else {
        panic!("expected a union type");
    };
    let member_index = members
        .members
        .iter()
        .position(|member| *member == Type::named("str"))
        .expect("str member");
    let union = Value::Union(Box::new(UnionValue {
        union_type: union_type.into(),
        member_index,
        payload: text.clone().into(),
    }));
    assert_eq!(hash_value(&union), hash_value(&text));
    assert_ne!(
        hash_value(&text),
        hash_value(&Value::String("readz".to_string().into()))
    );
}

#[test]
fn str_lookups_agree_with_value_lookups_in_small_and_large_maps() {
    for count in [3_usize, 40] {
        let mut entries = DictEntries::new();
        for index in 0..count {
            entries.insert(
                Value::String(format!("key-{index}").into()),
                int(index as i64),
            );
        }
        entries.insert(int(1), int(-1));
        for probe in ["key-0", "key-2", "key-39", "key-40", "", "1"] {
            let needle = Value::String(probe.to_string().into());
            assert_eq!(hash_str(probe), hash_value(&needle));
            assert_eq!(entries.position_str(probe), entries.position(&needle));
            assert_eq!(entries.value_of_str(probe), entries.value_of(&needle));
        }
    }
}

fn key(index: i64) -> Value {
    text(&format!("k{index}"))
}

#[test]
fn map_removal_leaves_holes_that_reads_skip() {
    let mut entries = DictEntries::new();
    for index in 0..100 {
        entries.insert(key(index), int(index));
    }
    for index in 10..21 {
        assert_eq!(entries.remove(&key(index)), Some((key(index), int(index))));
    }
    let live: Vec<i64> = (0..100).filter(|index| !(10..21).contains(index)).collect();
    assert_eq!(entries.len(), live.len());
    assert_eq!(
        keys(&entries),
        live.iter().map(|index| key(*index)).collect::<Vec<_>>()
    );
    let mut reversed: Vec<Value> = entries.iter().rev().map(|(key, _)| key.clone()).collect();
    reversed.reverse();
    assert_eq!(reversed, keys(&entries));
    // Positions name slots, which removals leave in place.
    assert_eq!(entries.position(&key(21)), Some(21));
    assert_eq!(entries.position_str("k21"), Some(21));
    assert_eq!(entries.at_slot(21), &(key(21), int(21)));
    assert_eq!(entries.slot_where(|(_, value)| *value == int(30)), Some(30));
    assert_eq!(entries.slot_where(|(_, value)| *value == int(15)), None);
    // Indexes count entries.
    assert_eq!(entries.get(10), Some(&(key(21), int(21))));
    assert_eq!(entries.get(live.len()), None);
    assert_eq!(entries.first(), Some(&(key(0), int(0))));
    assert_eq!(entries.last(), Some(&(key(99), int(99))));
    let mut iter = entries.iter();
    assert_eq!(iter.len(), live.len());
    iter.next();
    let copy = iter.clone();
    assert_eq!(copy.size_hint(), (live.len() - 1, Some(live.len() - 1)));
    assert!(entries.capacity() >= entries.len());
    *entries.value_at_mut(30) = int(-30);
    assert_eq!(entries.value_of(&key(30)), Some(&int(-30)));

    // A new key, and a key put back after its removal, go to the end.
    entries.insert(key(15), int(15));
    entries.insert(key(100), int(100));
    assert_eq!(entries.last(), Some(&(key(100), int(100))));
    assert_eq!(entries.get(entries.len() - 2), Some(&(key(15), int(15))));
    assert!(
        entries == {
            let mut expected: Vec<(Value, Value)> = live
                .iter()
                .map(|index| (key(*index), int(if *index == 30 { -30 } else { *index })))
                .collect();
            expected.push((key(15), int(15)));
            expected.push((key(100), int(100)));
            expected
        }
    );
    assert_eq!(entries.clone().into_vec().len(), entries.len());

    // A copy built in order reuses the index, with its slots packed.
    let copy = DictEntries::cloned_from(entries.clone().into_vec(), &entries);
    for index in live.iter().chain(&[15, 100]) {
        assert!(copy.contains_key(&key(*index)));
    }
    assert_eq!(copy.position(&key(21)), Some(10));
    entries.try_reserve(50).expect("reserve");
    assert!(entries.capacity() >= entries.len() + 50);
}

#[test]
fn removal_packs_slots_once_holes_pass_half() {
    let mut entries = DictEntries::new();
    for index in 0..40 {
        entries.insert(key(index), int(index));
    }
    // Removing the last entry leaves no hole behind it.
    entries.remove(&key(39));
    entries.remove(&key(37));
    entries.remove(&key(38));
    assert_eq!(entries.len(), 37);
    assert_eq!(entries.last(), Some(&(key(36), int(36))));
    for index in 0..18 {
        entries.remove(&key(index));
    }
    // 18 holes in 37 slots stay; the next one packs.
    assert_eq!(entries.position(&key(18)), Some(18));
    entries.remove(&key(18));
    assert_eq!(entries.position(&key(19)), Some(0));
    assert_eq!(entries.position(&key(36)), Some(17));
    assert_eq!(keys(&entries), (19..37).map(key).collect::<Vec<_>>());

    // A removal by position counts the entries that are left.
    entries.remove(&key(20));
    entries.remove(&key(22));
    assert_eq!(entries.get(2), Some(&(key(23), int(23))));
    entries.remove(&key(24));
    assert_eq!(entries.remove_index(1), Some((key(21), int(21))));
    assert_eq!(entries.get(1), Some(&(key(23), int(23))));
    assert_eq!(entries.remove_index(entries.len()), None);
    entries.remove(&key(26));
    assert_eq!(entries.pop(), Some((key(36), int(36))));

    // Falling to the threshold scans again.
    while entries.len() > INDEX_THRESHOLD {
        let first = entries.first().unwrap().0.clone();
        entries.remove(&first);
    }
    assert_eq!(keys(&entries), (28..36).map(key).collect::<Vec<_>>());
    assert_eq!(entries.position(&key(28)), Some(0));
}

#[test]
fn removal_and_insertion_in_turn_match_an_ordered_model() {
    // An LRU cache's pattern: remove an older key, insert a new one.
    let mut entries = DictEntries::new();
    let mut model: Vec<i64> = Vec::new();
    let mut state: i64 = 7;
    for index in 0..64 {
        entries.insert(int(index), int(index));
        model.push(index);
    }
    for next in 64..2000 {
        state = state * 48271 % 2147483647;
        let victim = model.remove((state as usize) % model.len());
        assert_eq!(
            entries.remove(&int(victim)),
            Some((int(victim), int(victim)))
        );
        entries.insert(int(next), int(next));
        model.push(next);
        assert_eq!(entries.len(), model.len());
        if next % 97 == 0 {
            let order: Vec<Value> = entries.iter().map(|(key, _)| key.clone()).collect();
            assert_eq!(
                order,
                model.iter().map(|index| int(*index)).collect::<Vec<_>>()
            );
            for (position, index) in model.iter().enumerate() {
                assert_eq!(entries.get(position), Some(&(int(*index), int(*index))));
            }
        }
    }
    for index in &model {
        assert_eq!(entries.value_of_i64(*index), Some(&int(*index)));
    }
}

#[test]
fn clearing_keeps_room_unless_shared() {
    let mut entries: DictEntries = (0..20).map(|index| (int(index), int(index))).collect();
    entries.remove(&int(3));
    let capacity = entries.capacity();
    let shared = entries.clone();
    entries.clear();
    assert!(entries.is_empty());
    assert_eq!(shared.len(), 19);
    let mut unshared = shared;
    unshared.clear();
    assert!(unshared.capacity() >= capacity.min(19));
    assert!(unshared.is_empty());
}

#[test]
fn a_cleared_large_collection_grows_back_with_the_same_entries() {
    // The index a refilled collection builds takes the room the cleared
    // entries left, and answers every lookup as one grown step by step.
    let mut entries: DictEntries = (0..500).map(|index| (int(index), int(index))).collect();
    for round in 1..3_i64 {
        entries.clear();
        assert!(entries.is_empty());
        for index in 0..300 {
            assert_eq!(entries.insert_i64(index * round, int(index)), None);
        }
        assert_eq!(entries.len(), 300);
        for index in 0..300 {
            assert_eq!(entries.value_of_i64(index * round), Some(&int(index)));
        }
        assert_eq!(entries.value_of_i64(-1), None);
        assert_eq!(entries.insert_i64(0, int(7)), Some(int(0)));
        assert_eq!(entries.len(), 300);
    }
}

#[test]
#[allow(clippy::manual_next_back)]
fn small_and_large_entries_answer_the_same_reads() {
    for size in [4_i64, 40] {
        let entries: DictEntries = (0..size).map(|index| (int(index), int(-index))).collect();
        let iter = entries.iter();
        assert_eq!(iter.clone().count(), size as usize);
        assert_eq!(iter.rev().next(), Some(&(int(size - 1), int(1 - size))));
        assert_eq!(entries.last(), Some(&(int(size - 1), int(1 - size))));
        assert_eq!(entries.slot_where(|(_, value)| *value == int(-2)), Some(2));
        assert_eq!(entries.slot_where(|(_, value)| *value == int(1)), None);
        assert_eq!(entries.at_slot(3), &(int(3), int(-3)));
        assert_eq!(entries.get(3), Some(&(int(3), int(-3))));
        assert_eq!(entries.get(size as usize), None);
        let copy = entries.clone();
        assert_eq!(copy.as_ptr(), entries.as_ptr());
        assert!(entries == copy.into_vec());
    }
}

#[test]
fn small_and_large_dicts_match_str_and_integer_keys_by_value() {
    let typed_seven = Value::Int(
        IntegerValue::from_typed_signed(7, IntegerKind::Int32).expect("7 fits in int32"),
    );
    let long_key = "a key longer than sixteen bytes";
    for size in [3, INDEX_THRESHOLD + 3] {
        let mut entries = DictEntries::new();
        for index in 0..size {
            entries.insert(text(&format!("k{index}")), int(index as i64));
        }
        entries.insert(int(7), text("seven"));
        entries.insert(text(long_key), text("long"));
        entries.insert(text(""), text("empty"));

        // An equal key keeps its first place and takes the later value.
        assert_eq!(entries.insert(text("k1"), int(10)), Some(int(1)));
        assert_eq!(
            entries.insert(typed_seven.clone(), text("typed")),
            Some(text("seven"))
        );
        assert_eq!(entries.len(), size + 3);
        assert_eq!(entries.get(1), Some(&(text("k1"), int(10))));
        assert_eq!(entries.value_of(&int(7)), Some(&text("typed")));
        assert_eq!(entries.value_of(&text(long_key)), Some(&text("long")));
        assert_eq!(entries.value_of(&text("")), Some(&text("empty")));
        // Keys of one length that differ only inside, and keys of another
        // kind, do not match.
        assert_eq!(
            entries.value_of(&text("a key longer than sixteen bytez")),
            None
        );
        assert_eq!(entries.value_of(&text("k")), None);
        assert_eq!(entries.value_of(&Value::Float(7.0)), None);
        assert_eq!(
            entries.remove(&text("k0")).map(|(_, value)| value),
            Some(int(0))
        );
        assert_eq!(entries.value_of(&text("k0")), None);
    }

    let mut set = SetElements::new();
    assert!(set.insert(text("a")));
    assert!(!set.insert(text("a")));
    assert!(set.insert(int(7)));
    assert!(!set.insert(typed_seven));
}

#[test]
fn a_small_dict_finds_short_str_keys_by_their_bytes_alone() {
    let union_type = Type::normalize_union(
        vec![Type::named("str"), Type::named("int64")],
        "main",
        &BTreeMap::new(),
    )
    .expect("normalized union");
    let Type::Union(members) = &union_type else {
        panic!("expected a union type");
    };
    let member_index = members
        .members
        .iter()
        .position(|member| *member == Type::named("str"))
        .expect("str member");
    let in_union = |key: &str| {
        Value::Union(Box::new(UnionValue {
            union_type: union_type.clone().into(),
            member_index,
            payload: text(key).into(),
        }))
    };
    // A key that went to the heap while short, and one whose inline bytes
    // past its end are stale.
    let mut heap = crate::text::Text::from("");
    heap.reserve(40);
    heap.push_str("d");
    let mut stale = crate::text::Text::from("primes");
    stale.clear();
    stale.push_str("pr");
    let mut entries = DictEntries::new();
    entries.insert(int(1), int(0));
    entries.insert(in_union("x"), int(1));
    entries.insert(Value::String(heap), int(2));
    entries.insert(Value::String(stale), int(3));
    for (index, key) in ["total", "steps", "eightchr", "a nine ch"]
        .iter()
        .enumerate()
    {
        entries.insert(text(key), int(4 + index as i64));
    }
    assert!(matches!(entries.storage, Storage::Small(_)));
    let expected = [
        ("x", Some(1)),
        ("d", Some(2)),
        ("pr", Some(3)),
        ("total", Some(4)),
        ("steps", Some(5)),
        ("eightchr", Some(6)),
        ("a nine ch", Some(7)),
        ("", None),
        ("primes", None),
        ("p", None),
        ("tota", None),
        ("totaL", None),
        ("eightchR", None),
        ("1", None),
    ];
    for (key, slot) in expected {
        assert_eq!(entries.position(&text(key)), slot, "{key}");
        assert_eq!(entries.position(&in_union(key)), slot, "{key} in a union");
    }
    assert_eq!(entries.position(&int(1)), Some(0));
}

/// SipHash-2-4 with key bytes 0..16 over messages of bytes 0..n, from the
/// reference implementation's test vectors.
#[test]
fn sip_hasher_matches_the_reference_vectors() {
    use super::SipHasher;
    use std::hash::Hasher;
    let k0 = u64::from_le_bytes([0, 1, 2, 3, 4, 5, 6, 7]);
    let k1 = u64::from_le_bytes([8, 9, 10, 11, 12, 13, 14, 15]);
    let message: Vec<u8> = (0..15).collect();
    for (len, expected) in [
        (0, 0x726f_db47_dd0e_0e31u64),
        (1, 0x74f8_39c5_93dc_67fd),
        (15, 0xa129_ca61_49be_45e5),
    ] {
        let mut hasher = SipHasher::<2, 4>::with_keys(k0, k1);
        hasher.write(&message[..len]);
        assert_eq!(hasher.finish(), expected, "message of {len} bytes");
    }
}

/// `insert_i64` stores as `insert` does under the same integer key, in a
/// scanned dict and an indexed one, and keeps the first key and its slot.
#[test]
fn int64_inserts_agree_with_value_inserts() {
    for size in [3i64, 40] {
        let mut by_word = DictEntries::new();
        let mut by_value = DictEntries::new();
        for round in 0..2 {
            for key in 0..size {
                let stored = Value::Int(IntegerValue::from_i64(key + round));
                assert_eq!(
                    by_word.insert_i64(key * 11, stored.clone()),
                    by_value.insert(Value::Int(IntegerValue::from_i64(key * 11)), stored),
                    "key {key} in round {round}"
                );
            }
        }
        assert_eq!(by_word.len(), size as usize);
        assert!(by_word.iter().eq(by_value.iter()));
        for key in 0..size {
            assert_eq!(by_word.position_i64(key * 11), Some(key as usize));
            assert_eq!(by_word.position_i64(key * 11 + 1), None);
        }
    }
}

/// `remove_i64` removes what `remove` does under the same integer key.
#[test]
fn int64_removes_agree_with_value_removes() {
    for size in [4i64, 40] {
        let mut by_word = DictEntries::new();
        let mut by_value = DictEntries::new();
        for key in 0..size {
            by_word.insert(int(key), int(key * 2));
            by_value.insert(int(key), int(key * 2));
        }
        for key in [1, 1, size - 1, 0, size + 5, -3] {
            assert_eq!(by_word.remove_i64(key), by_value.remove(&int(key)), "{key}");
            assert_eq!(by_word.len(), by_value.len());
            assert!(by_word.iter().eq(by_value.iter()));
        }
    }
}

/// The one-shot hashes of a `str` or integer key are the hashes a stream
/// gives the same bytes, at every length around the word boundaries.
#[test]
fn one_shot_hashes_match_the_stream() {
    use super::SipHasher;
    use std::hash::Hasher;
    let k0 = u64::from_le_bytes([0, 1, 2, 3, 4, 5, 6, 7]);
    let k1 = u64::from_le_bytes([8, 9, 10, 11, 12, 13, 14, 15]);
    let message: Vec<u8> = (0..80u8).map(|byte| byte.wrapping_mul(37) ^ 0x5a).collect();
    for len in 0..=message.len() {
        let mut stream = SipHasher::<1, 3>::with_keys(k0, k1);
        stream.write(&message[..len]);
        assert_eq!(
            SipHasher::<1, 3>::hash_bytes(k0, k1, &message[..len]),
            stream.finish(),
            "message of {len} bytes"
        );
    }
    let reference: Vec<u8> = (0..15).collect();
    for (len, expected) in [
        (0, 0x726f_db47_dd0e_0e31u64),
        (1, 0x74f8_39c5_93dc_67fd),
        (15, 0xa129_ca61_49be_45e5),
    ] {
        assert_eq!(
            SipHasher::<2, 4>::hash_bytes(k0, k1, &reference[..len]),
            expected,
            "reference message of {len} bytes"
        );
    }
    for word in [0, 1, u64::MAX, 0x0123_4567_89ab_cdef] {
        let mut stream = SipHasher::<1, 3>::with_keys(k0, k1);
        stream.write_u64(word);
        assert_eq!(SipHasher::<1, 3>::hash_word(k0, k1, word), stream.finish());
        assert_eq!(
            SipHasher::<1, 3>::hash_bytes(k0, k1, &word.to_le_bytes()),
            stream.finish()
        );
    }
}

#[test]
fn keyed_hasher_hashes_split_writes_and_words_as_one_stream() {
    use super::KeyedHasher;
    use std::hash::Hasher;
    let bytes: Vec<u8> = (0..41u8).map(|byte| byte.wrapping_mul(7)).collect();
    let mut whole = KeyedHasher::with_keys(3, 9);
    whole.write(&bytes);
    for split in [0, 1, 7, 8, 9, 16, 23, 40, 41] {
        for second in split..=bytes.len() {
            let mut parts = KeyedHasher::with_keys(3, 9);
            parts.write(&bytes[..split]);
            parts.write(&bytes[split..second]);
            parts.write(&bytes[second..]);
            assert_eq!(
                parts.finish(),
                whole.finish(),
                "split at {split} and {second}"
            );
        }
    }
    for prefix in 0..9 {
        let word = 0x0123_4567_89ab_cdefu64;
        let mut by_word = KeyedHasher::with_keys(5, 11);
        by_word.write(&bytes[..prefix]);
        by_word.write_u64(word);
        by_word.write_i64(-2);
        let mut by_bytes = KeyedHasher::with_keys(5, 11);
        by_bytes.write(&bytes[..prefix]);
        by_bytes.write(&word.to_le_bytes());
        by_bytes.write(&(-2i64).to_le_bytes());
        assert_eq!(by_word.finish(), by_bytes.finish(), "after {prefix} bytes");
    }
    assert_ne!(
        KeyedHasher::with_keys(1, 2).finish(),
        KeyedHasher::with_keys(2, 1).finish()
    );
}

#[test]
fn lookups_in_entry_order_and_after_removals_find_every_key() {
    let mut entries = DictEntries::new();
    for key in 0..100 {
        entries.insert(int(key), int(key * 10));
    }
    for key in (1..100).step_by(3) {
        entries.remove(&int(key));
    }
    let live: Vec<i64> = (0..100).filter(|key| key % 3 != 1).collect();
    // In order, the hint finds most keys; out of order and missing keys
    // fall back to the index.
    for pass in [live.clone(), live.iter().rev().copied().collect()] {
        for key in pass {
            assert_eq!(entries.value_of_i64(key), Some(&int(key * 10)), "key {key}");
            assert_eq!(entries.value_of(&int(key)), Some(&int(key * 10)));
        }
    }
    for key in (1..100).step_by(3) {
        assert_eq!(entries.value_of_i64(key), None, "removed key {key}");
    }
    assert_eq!(entries.value_of_i64(1000), None);
    let mut texts = DictEntries::new();
    for key in 0..20 {
        texts.insert(text(&format!("k{key}")), int(key));
    }
    for key in [0, 1, 2, 19, 5, 6, 0] {
        assert_eq!(texts.value_of_str(&format!("k{key}")), Some(&int(key)));
    }
    assert_eq!(texts.value_of_str("k20"), None);
}

#[test]
fn slots_walk_the_entries_in_order_past_removed_ones() {
    // Walks the entries by slot, as a keys loop over an unchanged dict does.
    fn walk(entries: &DictEntries) -> Vec<Value> {
        let mut found = Vec::new();
        let mut slot = 0;
        while let Some(next) = entries.next_slot(slot) {
            let (key, _) = entries.slot(next).expect("a live slot holds an entry");
            found.push(key.clone());
            slot = next + 1;
        }
        found
    }
    let mut small = DictEntries::new();
    for key in 0..4 {
        small.insert(int(key), int(key * 10));
    }
    small.remove(&int(1));
    assert_eq!(walk(&small), vec![int(0), int(2), int(3)]);
    assert_eq!(small.slot(3), None);

    let mut large = DictEntries::new();
    for key in 0..100 {
        large.insert(int(key), int(key * 10));
    }
    for key in (1..100).step_by(3) {
        large.remove(&int(key));
    }
    let live: Vec<Value> = (0..100).filter(|key| key % 3 != 1).map(int).collect();
    assert_eq!(walk(&large), live);
    assert_eq!(large.slot(1), None);
    assert_eq!(large.next_slot(usize::MAX), None);
    assert_eq!(DictEntries::new().next_slot(0), None);
}

fn set_of(values: &[i64]) -> SetElements {
    let mut set = SetElements::new();
    for value in values {
        set.insert(int(*value));
    }
    set
}

fn algebra_elements(method: &str, left: &[i64], right: &[i64]) -> Vec<Value> {
    match set_algebra(method, &set_of(left), &set_of(right)).expect("a set-algebra method") {
        SetAlgebra::Elements(elements) => elements.iter().cloned().collect(),
        SetAlgebra::Holds(_) => panic!("`{method}` builds a set"),
    }
}

fn algebra_holds(method: &str, left: &[i64], right: &[i64]) -> bool {
    match set_algebra(method, &set_of(left), &set_of(right)).expect("a set-algebra method") {
        SetAlgebra::Holds(holds) => holds,
        SetAlgebra::Elements(_) => panic!("`{method}` answers a question"),
    }
}

#[test]
fn union_with_a_subset_shares_the_receivers_storage_until_a_write() {
    let left = set_of(&(0..64).collect::<Vec<_>>());
    let right = set_of(&[9, 2, 31]);
    let Some(SetAlgebra::Elements(mut union)) = set_algebra("union", &left, &right) else {
        panic!("union produces a set");
    };
    assert!(std::ptr::eq(
        left.iter().next().unwrap(),
        union.iter().next().unwrap()
    ));
    union.insert(int(64));
    assert!(!left.contains_key(&int(64)));
    assert_eq!(union.len(), 65);
}

#[test]
fn indexed_union_appends_in_insertion_order_across_removed_slots() {
    let mut left = set_of(&(0..40).collect::<Vec<_>>());
    let mut right = set_of(&(25..65).rev().collect::<Vec<_>>());
    left.remove(&int(3));
    right.remove(&int(43));
    right.insert(int(3));
    let Some(SetAlgebra::Elements(union)) = set_algebra("union", &left, &right) else {
        panic!("union should return a set");
    };
    let expected = (0..40)
        .filter(|n| *n != 3)
        .chain((40..65).rev().filter(|n| *n != 43))
        .chain([3])
        .map(int)
        .collect::<Vec<_>>();
    assert_eq!(union.iter().cloned().collect::<Vec<_>>(), expected);
    assert_eq!(union.len(), expected.len());
    assert!(expected.iter().all(|key| union.contains_key(key)));
    assert!(!left.contains_key(&int(64)));
    assert!(!right.contains_key(&int(43)));
}

#[test]
fn set_algebra_keeps_the_receiver_order_then_the_other_sets() {
    let ints = |values: &[i64]| values.iter().map(|value| int(*value)).collect::<Vec<_>>();
    assert_eq!(
        algebra_elements("union", &[4, 1, 2], &[2, 9, 1, 7]),
        ints(&[4, 1, 2, 9, 7])
    );
    assert_eq!(
        algebra_elements("intersection", &[4, 1, 2], &[2, 9, 4]),
        ints(&[4, 2])
    );
    assert_eq!(
        algebra_elements("difference", &[4, 1, 2], &[2, 9, 4]),
        ints(&[1])
    );
    assert_eq!(
        algebra_elements("symmetric_difference", &[4, 1, 2], &[2, 9, 4, 7]),
        ints(&[1, 9, 7])
    );
    for method in [
        "union",
        "intersection",
        "difference",
        "symmetric_difference",
    ] {
        assert!(algebra_elements(method, &[], &[]).is_empty());
    }
    assert_eq!(algebra_elements("union", &[], &[3]), ints(&[3]));
    assert!(algebra_elements("difference", &[3], &[3]).is_empty());
    assert!(set_algebra("shuffle", &set_of(&[1]), &set_of(&[1])).is_none());
    assert_eq!(SET_ALGEBRA_METHODS.len(), 7);
    assert_eq!(SET_ALGEBRA_FIRST_OPCODE, 8);
}

#[test]
fn set_relations_hold_for_empty_equal_and_nested_sets() {
    assert!(algebra_holds("is_subset", &[], &[]));
    assert!(algebra_holds("is_subset", &[], &[1]));
    assert!(algebra_holds("is_subset", &[1, 2], &[2, 1]));
    assert!(algebra_holds("is_subset", &[2], &[1, 2, 3]));
    assert!(!algebra_holds("is_subset", &[1, 2, 3], &[1, 2]));
    assert!(!algebra_holds("is_subset", &[1, 4], &[1, 2, 3]));
    assert!(algebra_holds("is_superset", &[1, 2, 3], &[3, 1]));
    assert!(algebra_holds("is_superset", &[1], &[]));
    assert!(!algebra_holds("is_superset", &[1], &[1, 2]));
    assert!(algebra_holds("is_disjoint", &[], &[]));
    assert!(algebra_holds("is_disjoint", &[1, 2], &[3]));
    assert!(algebra_holds("is_disjoint", &[3], &[1, 2]));
    assert!(!algebra_holds("is_disjoint", &[1, 2, 3], &[3]));
    assert!(!algebra_holds("is_disjoint", &[3], &[1, 2, 3]));
}

#[test]
fn shared_union_reads_and_writes_preserve_order_and_source_snapshots() {
    let mut left: SetElements = (0..128).map(|i| int((i * 73) % 128)).collect();
    let mut right: SetElements = (0..128).map(|i| int(64 + (i * 53) % 128)).collect();
    for key in [4, 8, 15, 67, 118] {
        left.remove(&int(key));
    }
    for key in [70, 101, 137, 150] {
        right.remove(&int(key));
    }
    let mut expected: Vec<_> = left.iter().cloned().collect();
    for value in &right {
        if !expected.contains(value) {
            expected.push(value.clone());
        }
    }

    let mut union = left.union(&right);
    let snapshot = union.clone();
    assert_eq!(union.len(), expected.len());
    assert_eq!(
        union.iter().collect::<Vec<_>>(),
        expected.iter().collect::<Vec<_>>()
    );
    assert!(union.iter().rev().eq(expected.iter().rev()));
    assert_eq!(union.first(), expected.first());
    assert_eq!(union.last(), expected.last());
    let mut next = union.next_slot(0);
    for (i, value) in expected.iter().enumerate() {
        let slot = next.unwrap();
        assert_eq!(union.slot(slot), Some(value));
        assert_eq!(union.get(i), Some(value));
        assert_eq!(union.slot_where(|key| key == value), Some(slot));
        assert_eq!(union.find(value), Some(value));
        assert_eq!(union.at_slot(union.position(value).unwrap()), value);
        next = union.next_slot(slot + 1);
    }
    assert_eq!(next, None);
    assert_eq!(union.get(expected.len()), None);
    assert!(union.slot(usize::MAX).is_none());
    assert_eq!(union.next_slot(usize::MAX), None);

    assert!(
        matches!(&snapshot.storage, Storage::Union(backing) if backing.realized.get().is_none())
    );
    left.remove(&int(0));
    right.remove(&int(190));
    assert_eq!(union.remove(&int(191)), Some(int(191)));
    expected.retain(|v| v != &int(191));
    assert!(union.insert(int(-7)));
    expected.push(int(-7));
    assert!(union.iter().eq(&expected));
    assert!(snapshot.contains_key(&int(0)));
    assert!(snapshot.contains_key(&int(190)));
    assert!(snapshot.contains_key(&int(191)));
    assert!(!snapshot.contains_key(&int(-7)));

    let mut second = snapshot.clone();
    let shifted = snapshot.get(120).unwrap().clone();
    assert_eq!(second.remove_index(120), Some(shifted.clone()));
    assert!(!second.contains_key(&shifted));
    assert!(snapshot.contains_key(&shifted));
    assert!(second.union(&union).contains_key(&int(-7)));
    let dense = snapshot.clone().into_vec();
    assert!(snapshot.iter().eq(&dense));
    let copy = SetElements::cloned_from(dense, &snapshot);
    assert!(snapshot.iter().eq(copy.iter()));
    assert_eq!(copy.find(&int(191)), Some(&int(191)));

    let mut cleared = snapshot.clone();
    assert!(cleared.is_shared());
    assert_eq!(cleared.capacity(), cleared.len());
    assert_eq!(cleared.as_ptr(), snapshot.as_ptr());
    cleared.clear();
    assert!(cleared.is_empty());
    assert!(!snapshot.is_empty());

    let mut reserved = snapshot.clone();
    reserved.try_reserve(256).unwrap();
    assert!(reserved.capacity() >= reserved.len() + 256);
    assert!(reserved.iter().eq(snapshot.iter()));
}

#[test]
fn union_drops_right_snapshots_with_excluded_owned_payloads() {
    let record = |n: i64| {
        Value::Instance(InstanceValue {
            class_name: "Record".to_string().into(),
            fields: BTreeMap::from([("key".to_string(), int(n))]).into(),
        })
    };
    // Equal records have distinct owned payloads. The result keeps the
    // representative on the left and may release the right-hand duplicate
    // as soon as the input set drops.
    let left: SetElements = (0..16).map(record).collect();
    let right: SetElements = (8..24).map(record).collect();
    let union = left.union(&right);
    assert!(matches!(union.storage, Storage::Large(_)));
    drop(right);
    assert!(union
        .iter()
        .eq((0..24).map(record).collect::<Vec<_>>().iter()));
}

/// The `int64` fast paths of a large dict find what the general lookup
/// finds: keys of other integer widths, keys after holes, and keys read in
/// order, and a write through a shared handle leaves the other alone.
#[test]
fn int64_fast_paths_agree_with_value_lookups_on_large_dicts() {
    let mut entries = DictEntries::new();
    for key in 0..40i64 {
        let stored = if key % 3 == 0 {
            Value::Int(IntegerValue::from_u64(key as u64))
        } else {
            int(key)
        };
        entries.insert(stored, int(key * 10));
    }
    entries.remove_i64(7);
    entries.remove_i64(8);
    let shared = entries.clone();
    for key in (-2..45i64).chain((0..40).rev()) {
        let general = entries.position(&int(key));
        assert_eq!(entries.position_i64(key), general, "position of {key}");
        assert_eq!(
            entries.value_of_i64(key),
            entries.value_of(&int(key)),
            "value of {key}"
        );
    }
    assert_eq!(entries.insert_i64(9, int(-9)), Some(int(90)));
    assert_eq!(entries.insert_i64(7, int(-7)), None);
    assert_eq!(entries.insert_i64(3, int(-3)), Some(int(30)));
    assert_eq!(entries.value_of_i64(3), Some(&int(-3)));
    assert_eq!(entries.value_of_i64(7), Some(&int(-7)));
    assert_eq!(entries.len(), 39);
    // The handle taken before the writes still holds the old entries.
    assert_eq!(shared.value_of_i64(9), Some(&int(90)));
    assert_eq!(shared.value_of_i64(7), None);
    assert_eq!(shared.len(), 38);
}

/// A `str` lookup, like an `int64` one, tries the slot after the last one
/// found only while the keys come in slot order, and finds the same
/// entries either way.
#[test]
fn str_lookups_try_the_next_slot_only_during_a_walk() {
    let text = |key: i64| Value::String(format!("key:{key}").into());
    let mut entries = DictEntries::new();
    for key in 0..40i64 {
        entries.insert(text(key), int(key));
    }
    let walking = |entries: &DictEntries| match &entries.storage {
        Storage::Large(large) => large.cursor.walking(),
        _ => panic!("expected a large dict"),
    };
    assert!(!walking(&entries));
    for key in [30i64, 2, 17, 39, 11, 0, 25] {
        assert_eq!(entries.position(&text(key)), Some(key as usize));
        assert!(!walking(&entries), "after {key}");
    }
    assert_eq!(entries.position(&text(99)), None);
    assert_eq!(entries.position_str("key:99"), None);
    assert!(!walking(&entries));
    assert_eq!(entries.position(&text(0)), Some(0));
    for key in 1..40i64 {
        assert_eq!(
            entries.position_str(&format!("key:{key}")),
            Some(key as usize)
        );
        assert!(walking(&entries), "after {key}");
    }
    // A key behind the walk hashes and ends it.
    assert_eq!(entries.position(&text(3)), Some(3));
    assert!(!walking(&entries));
}

/// An `int64` lookup tries the slot after the last one found only while
/// the keys come in slot order, and finds the same entries either way.
#[test]
fn int64_lookups_try_the_next_slot_only_during_a_walk() {
    let mut entries = DictEntries::new();
    for key in 0..40i64 {
        entries.insert(int(key * 7), int(key));
    }
    entries.remove_i64(5 * 7);
    let walking = |entries: &DictEntries| match &entries.storage {
        Storage::Large(large) => large.cursor.walking(),
        _ => panic!("expected a large dict"),
    };
    assert!(!walking(&entries));
    // Keys in any order hash each time and leave the hint alone.
    for key in [30i64, 2, 17, 39, 11, 0, 25] {
        assert_eq!(entries.value_of_i64(key * 7), Some(&int(key)));
        assert!(!walking(&entries), "after {key}");
    }
    assert_eq!(entries.value_of_i64(3), None);
    assert!(!walking(&entries));
    // A walk is seen at its second key, and then crosses the hole.
    assert_eq!(entries.position_i64(0), Some(0));
    assert!(!walking(&entries));
    for key in 1..40i64 {
        let expected = (key != 5).then(|| int(key));
        assert_eq!(entries.value_of_i64(key * 7), expected.as_ref());
        assert!(walking(&entries), "after {key}");
    }
    // A copy keeps the hint, and a missing key leaves it as it was.
    let copy = entries.clone();
    assert!(walking(&copy));
    assert_eq!(copy.value_of_i64(-1), None);
    assert!(walking(&copy));
    // A key behind the walk hashes and ends it.
    assert_eq!(entries.value_of_i64(14), Some(&int(2)));
    assert!(!walking(&entries));
    assert_eq!(entries.value_of_i64(21), Some(&int(3)));
    assert!(walking(&entries));
}

#[test]
fn str_positions_find_keys_stored_bare_or_inside_a_union() {
    let union_type = Type::normalize_union(
        vec![Type::named("str"), Type::named("int64")],
        "main",
        &BTreeMap::new(),
    )
    .expect("normalized union");
    let Type::Union(members) = &union_type else {
        panic!("expected a union type");
    };
    let member_index = members
        .members
        .iter()
        .position(|member| *member == Type::named("str"))
        .expect("str member");
    let wrapped = |value: &str| {
        Value::Union(Box::new(UnionValue {
            union_type: union_type.clone().into(),
            member_index,
            payload: text(value).into(),
        }))
    };
    for count in [4_usize, 40] {
        let mut entries = DictEntries::new();
        entries.insert(int(5), int(0));
        entries.insert(wrapped("held"), int(1));
        entries.insert(text(""), int(2));
        for index in 0..count {
            entries.insert(text(&format!("a long key number {index}")), int(3));
        }
        assert_eq!(entries.position(&text("held")), Some(1), "{count}");
        assert_eq!(entries.position(&text("")), Some(2), "{count}");
        assert_eq!(entries.position(&text("a long key number 0")), Some(3));
        assert_eq!(entries.position(&text("a long key number 99")), None);
        assert_eq!(entries.position(&text("5")), None, "{count}");
        assert_eq!(entries.position(&text("hel")), None, "{count}");
    }
}

#[test]
fn a_small_dict_scan_passes_other_kinds_and_leaves_heap_and_union_keys_to_position() {
    // Keys of other kinds sit between the inline `str` keys the scan tests
    // by tag, so each is passed over by its tag alone.
    let mut entries = DictEntries::new();
    entries.insert(int(3), int(0));
    entries.insert(text("x"), int(1));
    entries.insert(Value::Float(2.5), int(2));
    entries.insert(text("steps"), int(3));
    entries.insert(Value::Bool(true), int(4));
    entries.insert(text("a key of more than eight bytes"), int(5));
    assert!(matches!(entries.storage, Storage::Small(_)));
    let lookups = [
        ("x", Some(1)),
        ("steps", Some(3)),
        ("step", None),
        ("stepS", None),
        ("", None),
        ("a key of more than eight bytes", Some(5)),
        ("a key of more than eight byteS", None),
    ];
    for (key, slot) in lookups {
        assert_eq!(entries.position_scanning_small(&text(key)), slot, "{key}");
        assert_eq!(entries.position(&text(key)), slot, "{key}");
    }
    assert_eq!(entries.position_scanning_small(&int(3)), Some(0));
    assert_eq!(entries.position_scanning_small(&Value::Float(2.5)), Some(2));
    assert_eq!(entries.position_scanning_small(&Value::Bool(true)), Some(4));
    assert_eq!(entries.position_scanning_small(&int(4)), None);

    // A short key that went to the heap, as a stored key or as the key
    // looked up, ends the scan, and the general lookup still finds it.
    let heap = |key: &str| {
        let mut text = crate::text::Text::from("");
        text.reserve(40);
        text.push_str(key);
        Value::String(text)
    };
    let mut with_heap = entries.clone();
    with_heap.insert(heap("late"), int(6));
    for (key, slot) in lookups.into_iter().chain([("late", Some(6))]) {
        assert_eq!(with_heap.position_scanning_small(&text(key)), slot, "{key}");
        assert_eq!(with_heap.position_scanning_small(&heap(key)), slot, "{key}");
    }

    // So does a union key.
    let union_type = Type::normalize_union(
        vec![Type::named("str"), Type::named("int64")],
        "main",
        &BTreeMap::new(),
    )
    .expect("normalized union");
    let Type::Union(members) = &union_type else {
        panic!("expected a union type");
    };
    let member_index = members
        .members
        .iter()
        .position(|member| *member == Type::named("str"))
        .expect("str member");
    let mut with_union = DictEntries::new();
    with_union.insert(text("a"), int(0));
    with_union.insert(
        Value::Union(Box::new(UnionValue {
            union_type: union_type.clone().into(),
            member_index,
            payload: text("u").into(),
        })),
        int(1),
    );
    with_union.insert(text("b"), int(2));
    assert_eq!(with_union.position_scanning_small(&text("a")), Some(0));
    assert_eq!(with_union.position_scanning_small(&text("u")), Some(1));
    assert_eq!(with_union.position_scanning_small(&text("b")), Some(2));
    assert_eq!(with_union.position_scanning_small(&text("c")), None);

    // A large dict takes the general lookup at once.
    let mut large = DictEntries::new();
    for index in 0..64 {
        large.insert(text(&format!("k{index}")), int(index));
    }
    assert!(!matches!(large.storage, Storage::Small(_)));
    assert_eq!(large.position_scanning_small(&text("k7")), Some(7));
    assert_eq!(large.position_scanning_small(&text("k64")), None);
}

#[test]
fn an_int64_inserted_after_its_lookup_missed_takes_that_lookups_hash() {
    let mut elements = SetElements::new();
    let mut entries = DictEntries::new();
    for key in 0_i64..20 {
        elements.insert(int(key));
        entries.insert(int(key), int(key));
    }
    for key in 50_i64..90 {
        assert_eq!(elements.position_i64(key), None);
        assert_eq!(entries.value_of_i64(key), None);
        assert_eq!(
            MISSED_I64.with(std::cell::Cell::get),
            Some((key, hash_i64(key)))
        );
        if key % 4 == 0 {
            // A miss of another key in between takes its place.
            assert_eq!(entries.indexed_value_of_i64(-key), Some(None));
            assert_eq!(hash_i64_after_miss(-key), hash_i64(-key));
        }
        assert_eq!(hash_i64_after_miss(key), hash_i64(key));
        assert!(elements.insert_i64(key));
        assert_eq!(entries.insert_i64(key, int(-key)), None);
    }
    for key in (0_i64..20).chain(50..90) {
        let expected = if key < 20 { key } else { -key };
        // The general probes hash the key as a value.
        assert!(elements.position(&int(key)).is_some(), "{key}");
        assert_eq!(elements.position(&int(key)), elements.position_i64(key));
        assert_eq!(entries.value_of(&int(key)), Some(&int(expected)));
        assert_eq!(
            entries.indexed_value_of_i64(key),
            Some(Some(&int(expected)))
        );
    }
    // Entries a scan reads have no index to answer from.
    let mut small = DictEntries::new();
    small.insert(int(1), int(2));
    assert_eq!(small.indexed_value_of_i64(1), None);
    assert_eq!(small.value_of_i64(1), Some(&int(2)));
}

#[test]
fn clearing_indexed_entries_frees_what_they_hold_and_skips_plain_scalars() {
    use crate::runtime_value::FunctionValue;
    let function = std::sync::Arc::new(FunctionValue {
        name: "held".to_string(),
        signature: Type::Function {
            params: Vec::new(),
            return_type: Box::new(Type::Unit),
        },
        source_path: None,
        entry_span: aura_core::diag::Span::new(1, 1),
        direct_thunk: None,
        direct_default_binder: None,
        closure_environment: None,
        direct_callable: None,
    });
    let mut entries = DictEntries::new();
    let mut elements = SetElements::new();
    for key in 0_i64..40 {
        let value = match key % 5 {
            0 => Value::Function(function.clone()),
            1 => text(&"long text that lives on the heap ".repeat(3)),
            2 => Value::Float(key as f64),
            3 => Value::Bool(key % 2 == 0),
            _ => int(key * 3),
        };
        entries.insert(int(key), value);
        elements.insert(int(key));
    }
    elements.insert(Value::Function(function.clone()));
    elements.insert(Value::Unit);
    assert_eq!(std::sync::Arc::strong_count(&function), 10);
    entries.clear();
    elements.clear();
    assert_eq!(std::sync::Arc::strong_count(&function), 1);
    assert!(entries.is_empty() && elements.is_empty());
    // The cleared collections take entries again and index them.
    for key in 0_i64..20 {
        entries.insert(int(key), Value::Function(function.clone()));
        elements.insert(int(-key));
    }
    assert_eq!(
        entries.value_of_i64(19),
        Some(&Value::Function(function.clone()))
    );
    assert_eq!(elements.position_i64(-19), Some(19));
    assert_eq!(std::sync::Arc::strong_count(&function), 21);
    drop(entries);
    assert_eq!(std::sync::Arc::strong_count(&function), 1);
}

/// An owner that counts its releases, for the external-storage tests.
#[repr(C)]
struct CountedOwner {
    header: ExternalStorage,
    released: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

unsafe fn release_counted_owner(owner: *mut ExternalStorage) {
    // SAFETY: the tests box a `CountedOwner` and pass its address.
    let owner = unsafe { Box::from_raw(owner.cast::<CountedOwner>()) };
    owner
        .released
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

fn counted_owner() -> (
    *mut ExternalStorage,
    std::sync::Arc<std::sync::atomic::AtomicUsize>,
) {
    let released = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let owner = Box::into_raw(Box::new(CountedOwner {
        header: ExternalStorage::new(release_counted_owner),
        released: released.clone(),
    }));
    (owner.cast(), released)
}

#[test]
fn external_bytes_are_read_in_place_and_released_by_the_last_handle() {
    use std::sync::atomic::Ordering::SeqCst;
    let bytes: &'static [u8] = Box::leak(vec![1u8, 2, 3, 4].into_boxed_slice());
    let (owner, released) = counted_owner();
    // SAFETY: the bytes are leaked, so they outlive the owner.
    let first = unsafe { SharedVec::external(bytes.as_ptr(), bytes.len(), owner) };
    assert!(first.is_external());
    assert!(
        first.is_shared(),
        "external storage always counts as shared"
    );
    assert_eq!(first.as_ptr(), bytes.as_ptr(), "no copy is made");
    assert_eq!(&**first, &[1, 2, 3, 4]);

    let second = first.clone();
    assert_eq!(second.as_ptr(), bytes.as_ptr(), "a clone shares the bytes");
    drop(first);
    assert_eq!(released.load(SeqCst), 0, "a handle still reads the bytes");
    drop(second);
    assert_eq!(
        released.load(SeqCst),
        1,
        "the last handle releases the owner"
    );
}

#[test]
fn writes_to_external_bytes_copy_them_first() {
    use std::sync::atomic::Ordering::SeqCst;
    let bytes: &'static [u8] = Box::leak(vec![5u8, 6, 7].into_boxed_slice());
    let (owner, released) = counted_owner();
    // SAFETY: the bytes are leaked, so they outlive the owner.
    let mut handle = unsafe { SharedVec::external(bytes.as_ptr(), bytes.len(), owner) };
    assert!(handle.unshared_mut().is_none());
    handle[0] = 9;
    assert_eq!(&**handle, &[9, 6, 7]);
    assert_eq!(bytes, &[5, 6, 7], "the external bytes are never written");
    assert!(!handle.is_external());
    assert_eq!(released.load(SeqCst), 1, "the copy gave up the owner");
    handle.push(8);
    assert_eq!(&**handle, &[9, 6, 7, 8]);

    let (owner, released) = counted_owner();
    // SAFETY: as above.
    let handle = unsafe { SharedVec::external(bytes.as_ptr(), bytes.len(), owner) };
    let copy = handle.clone().into_vec();
    assert_eq!(copy, vec![5, 6, 7]);
    assert_ne!(copy.as_ptr(), bytes.as_ptr());
    assert!(
        handle.into_last().is_none(),
        "external bytes are never handed over"
    );
    assert_eq!(released.load(SeqCst), 1);
}

#[test]
fn short_name_lookups_touch_only_matching_candidates_and_follow_slot_changes() {
    use std::cell::Cell;
    use std::rc::Rc;

    #[derive(Clone)]
    struct Counted(Value, Rc<Cell<usize>>);
    impl Keyed for Counted {
        fn key(&self) -> &Value {
            self.1.set(self.1.get() + 1);
            &self.0
        }

        fn holds_nothing_to_free(&self) -> bool {
            false
        }
    }

    let reads = Rc::new(Cell::new(0));
    let names = ["alpha", "beta", "gamma", "delta", "e", "z", "ø", "omega"];
    let entries =
        IndexedEntries::from_iter(names.iter().map(|name| Counted(text(name), reads.clone())));
    reads.set(0);
    assert_eq!(entries.position_scanning_small(&text("omega")), Some(7));
    assert_eq!(reads.get(), 1, "a hit should read a single candidate");
    reads.set(0);
    assert_eq!(entries.position_str("omega"), Some(7));
    assert_eq!(
        reads.get(),
        1,
        "a borrowed key should read a single candidate"
    );

    let inline = |name: &str| Value::String(name.into());
    let entries = IndexedEntries::from_iter(
        names
            .iter()
            .map(|name| Counted(inline(name), reads.clone())),
    );
    reads.set(0);
    assert_eq!(entries.position_scanning_small(&inline("omega")), Some(7));
    assert_eq!(reads.get(), 1);

    // Exercise collisions and NUL bytes with mixed string representations.
    for i in 0..512 {
        let mut packed = DictEntries::new();
        let mut lookups = Vec::new();
        for k in 0..8 {
            let name = format!("{}\0{}", i, k);
            let key = if k % 2 == 0 {
                inline(&name)
            } else {
                text(&name)
            };
            packed.insert(key, int(k));
            lookups.push(inline(&name));
        }
        for (k, key) in lookups.iter().enumerate() {
            assert_eq!(packed.position_scanning_small(key), Some(k));
            assert_eq!(packed.position(key), Some(k));
        }
        assert_eq!(
            packed.position_scanning_small(&inline(&format!("{i}\0X"))),
            None
        );
    }

    // A stale hint after removal, detach, promotion, demotion or clear
    // must never change the first entry returned for an equal key.
    let mut dict = DictEntries::from_iter(
        names
            .iter()
            .enumerate()
            .map(|(i, name)| (text(name), int(i as i64))),
    );
    let snapshot = dict.clone();
    assert_eq!(dict.remove(&text("alpha")), Some((text("alpha"), int(0))));
    assert_eq!(dict.position_scanning_small(&text("omega")), Some(6));
    assert_eq!(snapshot.position_scanning_small(&text("omega")), Some(7));
    dict.insert(text("alpha"), int(0));
    dict.insert(text("another"), int(9));
    assert_eq!(dict.position_scanning_small(&text("another")), Some(8));
    dict.remove(&text("omega"));
    assert_eq!(dict.position_scanning_small(&text("another")), Some(7));
    dict.clear();
    assert_eq!(dict.position_scanning_small(&text("another")), None);
    dict.insert_str("another", int(13));
    assert_eq!(dict.position_scanning_small(&text("another")), Some(0));
    let duplicate = DictEntries::from(vec![(text("same"), int(1)), (text("same"), int(2))]);
    assert_eq!(duplicate.position_scanning_small(&text("same")), Some(0));
}

#[test]
fn small_inline_reads_and_writes_need_an_exact_hit_and_unique_writes() {
    let inline = |name: &str| Value::String(name.into());
    let first = inline("k9");
    let other = inline("k31");
    // The same probe byte need not identify the same key.
    assert_eq!(
        Small::<(Value, Value)>::name(&first),
        Small::<(Value, Value)>::name(&other)
    );
    let mut dict = DictEntries::from(vec![
        (first.clone(), int(1)),
        (other.clone(), int(2)),
        (inline("a\0"), int(3)),
        (inline("longer than a word"), int(4)),
    ]);
    assert_eq!(dict.inline_value(&first), Some(&int(1)));
    assert!(dict.inline_value(&other).is_none());
    assert!(dict.inline_value_mut(&other).is_none());
    assert_eq!(dict.value_of(&other), Some(&int(2)));
    assert!(dict.inline_value(&inline("a")).is_none());
    assert!(dict.inline_value(&inline("longer than a word")).is_none());
    assert!(dict.inline_value(&int(1)).is_none());
    let snapshot = dict.clone();
    assert_eq!(dict.inline_value(&first), Some(&int(1)));
    assert!(dict.inline_value_mut(&first).is_none());
    *dict.value_at_mut(0) = int(5);
    *dict.inline_value_mut(&first).unwrap() = int(6);
    assert_eq!(snapshot.inline_value(&first), Some(&int(1)));
    assert_eq!(dict.value_of(&first), Some(&int(6)));
    let mut many = DictEntries::from_iter((0..20).map(|i| (inline(&format!("k{i}")), int(i))));
    assert!(many.inline_value(&first).is_none());
    assert!(many.inline_value_mut(&first).is_none());
}

#[test]
fn a_large_integer_dict_checks_its_shortcut_against_the_live_entry() {
    let hint = |dict: &DictEntries, key| match &dict.storage {
        Storage::Large(large) => large.hinted_slot(key as u64),
        _ => None,
    };
    let mut entries = DictEntries::new();
    // Swap two keys to exercise the hashed representation.
    for key in [1, 0].into_iter().chain(2..512) {
        entries.insert_i64(key, int(1000 - key));
    }
    let mut original = entries.clone();
    assert_eq!(hint(&entries, 511), Some(511));
    assert_eq!(entries.insert_i64(511, int(-1)), Some(int(489)));
    assert_eq!(entries.value_of_i64(511), Some(&int(-1)));
    assert_eq!(original.value_of_i64(511), Some(&int(489)));
    assert_eq!(entries.remove_i64(511), Some((int(511), int(-1))));
    // Replace the same slot with another key. No stale index may
    // identify the replacement as the removed key.
    entries.insert_i64(-1, int(1));
    assert_eq!(entries.value_of_i64(511), None);
    for key in 0..300 {
        entries.remove_i64(key);
    }
    for key in 0..511 {
        let expected = (key >= 300).then(|| int(1000 - key));
        assert_eq!(entries.value_of_i64(key), expected.as_ref());
    }
    for key in [i64::MIN, i64::MAX, 0, -1, 511] {
        entries.insert_i64(key, int(key));
        assert_eq!(entries.value_of_i64(key), Some(&int(key)));
    }
    entries.clear();
    assert_eq!(entries.value_of_i64(-1), None);
    original.clear();
    for n in 0..128 {
        original.insert_i64(n, int(n));
    }
    assert_eq!(hint(&original, 127), None);
}

#[test]
fn a_dictionary_with_repeated_keys_keeps_its_first_integer() {
    let mut pairs = (0..256).map(|key| (int(key), int(key))).collect::<Vec<_>>();
    pairs.push((int(0), int(-1)));
    let mut entries = DictEntries::from(pairs);
    entries.insert_i64(400, int(3));
    for key in [254, 255] {
        assert_eq!(entries.value_of_i64(key), Some(&int(key)));
    }
    assert_eq!(entries.value_of_i64(0), Some(&int(0)));
}

#[test]
fn short_name_lookups_recheck_candidates_after_removal_and_packing() {
    let mut entries = DictEntries::new();
    for i in 0..512 {
        entries.insert_str(&format!("P{i}"), int(i));
    }
    let Storage::Large(large) = &entries.storage else {
        panic!()
    };
    assert!(
        large.hint_slots.is_some(),
        "expected a direct slot table for short names"
    );
    let original = entries.clone();
    entries.remove_str("P511");
    entries.insert_str("P511\0", int(-1));
    assert_eq!(entries.position_str("P511"), None);
    assert_eq!(entries.value_of(&text("P511\0")), Some(&int(-1)));
    for i in 0..300 {
        entries.remove_str(&format!("P{i}"));
    }
    let Storage::Large(large) = &entries.storage else {
        panic!()
    };
    assert!(large.hint_slots.is_none(), "packing changes slot numbers");
    for i in 0..512 {
        let name = format!("P{i}");
        let expected = (300..511).contains(&i).then(|| int(i));
        assert_eq!(entries.value_of_str(&name), expected.as_ref());
        assert_eq!(entries.value_of(&text(&name)), expected.as_ref());
        assert_eq!(original.value_of_str(&name), Some(&int(i)));
    }
    for name in ["", "é", "b\0", "\0", "12345678", "123456789", "日本"] {
        entries.insert_str(name, int(2));
        assert_eq!(entries.value_of(&text(name)), Some(&int(2)));
    }
}

#[test]
fn word_dictionaries_keep_holes_and_reinsertions_in_order() {
    let mut entries = DictEntries::new();
    for i in -16..800 {
        entries.set_word_pair(i, i + 1);
    }
    assert!(matches!(&entries.storage, Storage::Words(map) if map.is_dense()));
    entries.set_word_pair(1, i64::MIN);
    entries.discard_word(4);
    entries.discard_word(-16);
    entries.discard_word(-16);
    assert_eq!(entries.len(), 814);
    for (key, expected) in [
        (1, Some(i64::MIN)),
        (4, None),
        (-16, None),
        (799, Some(800)),
        (i64::MAX, None),
    ] {
        assert_eq!(entries.get_word_pair(key), Some(expected));
    }
    let snapshot = entries.clone();
    entries.set_word_pair(4, i64::MAX);
    entries.set_word_pair(801, -1);
    assert_eq!(snapshot.get_word_pair(4), Some(None));
    assert_eq!(entries.get_word_pair(4), Some(Some(i64::MAX)));
    assert!(matches!(&entries.storage, Storage::Words(map) if !map.is_dense()));
    assert_eq!(entries.first(), Some(&(int(-15), int(-14))));
    assert_eq!(entries.last(), Some(&(int(801), int(-1))));
    let slot = entries.position_i64(4).unwrap();
    assert_eq!(entries.at_slot(slot), &(int(4), int(i64::MAX)));
    entries.set_word_pair(4, 7);
    assert_eq!(entries.at_slot(slot), &(int(4), int(7)));
    assert_eq!(entries.insert(int(1), text("one")), Some(int(i64::MIN)));
    assert_eq!(entries.value_of_i64(1), Some(&text("one")));
    assert_eq!(snapshot.value_of_i64(1), Some(&int(i64::MIN)));
    assert_eq!(snapshot.value_of_i64(4), None);
}

#[test]
fn word_dictionaries_match_eager_entries_across_clears_resizes_and_copies() {
    let mut entries = DictEntries::new();
    let mut expected = DictEntries::new();
    let mut snapshots = Vec::new();
    for first in [i64::MAX, 0, i64::MIN, -1] {
        for i in 0..3000_i64 {
            let key = first.wrapping_add(if i < 100 { i } else { i * 557 % 919 });
            if i % 7 == 3 {
                entries.discard_word(key);
                expected.remove_i64(key);
            } else {
                entries.set_word_pair(key, !i);
                expected.insert_i64(key, int(!i));
            }
            assert_eq!(entries.len(), expected.len());
            assert_eq!(
                entries.get_word_pair(key).unwrap().map(int).as_ref(),
                expected.value_of_i64(key)
            );
            if i == 99 || i == 2203 {
                snapshots.push((entries.clone(), expected.clone()));
            }
        }
        for i in 0..920 {
            entries.discard_word(first.wrapping_add(i));
            expected.remove_i64(first.wrapping_add(i));
        }
        assert!(entries.is_empty());
        entries.set_word_pair(3, 4);
        expected.insert_i64(3, int(4));
        entries.clear();
        expected.clear();
        assert_eq!(entries.len(), 0);
    }
    for (entries, expected) in snapshots {
        assert_eq!(entries.into_vec(), expected.into_vec());
    }
    entries.set_word_pair(0, 1);
    entries.try_reserve(64).unwrap();
    assert!(entries.capacity() >= 65);
    assert_eq!(entries.value_of_i64(0), Some(&int(1)));
}

#[test]
fn word_dictionaries_check_for_a_materialized_snapshot_after_detaching() {
    let mut entries = DictEntries::new();
    for i in -32..32 {
        entries.set_word_pair(i, i);
    }
    entries.discard_word(-7);
    let snapshot = entries.clone();
    let Storage::Words(words) = &mut entries.storage else {
        panic!("expected compact storage")
    };
    let snapshot = std::thread::spawn(move || {
        let pos = snapshot.position_i64(6).unwrap();
        assert_eq!(snapshot.at_slot(pos), &(int(6), int(6)));
        pos
    });
    let pos = snapshot.join().unwrap();
    // The last other reader has finished. The storage is ours again,
    // but a generic reader built the cache while holding its copy.
    assert!(words.is_unique());
    assert!(word_pairs::Words::unobserved_mut(words).is_none());
    entries.set_word_pair(6, 111);
    assert_eq!(entries.at_slot(pos), &(int(6), int(111)));
    entries.discard_word(6);
    assert_eq!(entries.value_of_i64(6), None);
}

#[test]
fn word_dictionaries_treat_a_sparse_hint_as_a_candidate_only() {
    let mut entries = DictEntries::new();
    for key in 0..450 {
        entries.set_word_pair(key * 3, !key);
    }
    // Exercise the keyed index and its hints even when the other pairs fit.
    entries.set_word_pair(0, i64::MAX);
    let Storage::Words(words) = &entries.storage else {
        panic!("expected compact storage")
    };
    assert!(words.has_hints());
    let key = 449 * 3_i64;
    // This second key yields the same bucket and tag. Its mixed
    // word differs only in the low bits.
    let collision = (key as u64).wrapping_add(0xf1de83e19937733d) as i64;
    assert_eq!(slot_hint(key as u64), slot_hint(collision as u64));
    assert_eq!(entries.get_word_pair(collision), Some(None));
    entries.set_word_pair(collision, -18);
    assert_eq!(entries.get_word_pair(collision), Some(Some(-18)));
    assert_eq!(entries.get_word_pair(key), Some(Some(!449)));
    entries.discard_word(collision);
    assert_eq!(entries.get_word_pair(collision), Some(None));
    entries.discard_word(key);
    entries.set_word_pair(key, 12);
    assert_eq!(entries.get_word_pair(key), Some(Some(12)));
    entries.clear();
    entries.set_word_pair(1, 42);
    assert_eq!(entries.get_word_pair(key), Some(None));
    assert_eq!(entries.get_word_pair(1), Some(Some(42)));
}

#[test]
fn word_dictionaries_drop_and_rebuild_hints_at_the_slot_limit() {
    let mut entries = DictEntries::new();
    let limit = i64::from(u16::MAX);
    for key in 0..limit - 1 {
        entries.set_word_pair(key, -key);
    }
    entries.set_word_pair(-1, 1);
    assert!(matches!(&entries.storage, Storage::Words(words) if words.has_hints()));
    assert_eq!(entries.get_word_pair(-1), Some(Some(1)));

    entries.set_word_pair(-2, 2);
    assert!(matches!(&entries.storage, Storage::Words(words) if !words.has_hints()));
    assert_eq!(entries.get_word_pair(-2), Some(Some(2)));
    for key in 0..limit / 2 + 2 {
        entries.discard_word(key);
    }
    assert!(matches!(&entries.storage, Storage::Words(words) if words.has_hints()));
    for key in [0, 42, limit / 2] {
        assert_eq!(entries.get_word_pair(key), Some(None));
    }
    for key in [-1, -2, limit - 2] {
        assert_eq!(entries.get_word_pair(key), Some(Some(-key)));
    }
}

#[test]
fn word_dictionaries_cache_exact_small_pairs_and_disambiguate_misses() {
    let mut entries = DictEntries::new();
    for i in 0..512 {
        entries.set_word_pair(i * 37, i - 50);
    }
    entries.set_word_pair(0, i64::MIN);
    let cached = |entries: &DictEntries, key| {
        let Storage::Words(words) = &entries.storage else {
            panic!("expected word storage")
        };
        words.cached(key)
    };
    let key = 511 * 37_i64;
    assert_eq!(cached(&entries, key), Some(Some(461)));
    // Select another small key in the same bucket even at the largest
    // cache size. An empty bucket can establish a miss. A collision cannot.
    let bucket = |k: i64| (k as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 50;
    let collision = (20_000..).find(|&k| bucket(k) == bucket(key)).unwrap();
    assert_eq!(entries.get_word_pair(collision), Some(None));
    entries.set_word_pair(collision, i64::from(i32::MIN));
    assert_eq!(cached(&entries, collision), Some(Some(i64::from(i32::MIN))));
    assert_eq!(cached(&entries, key), None);
    assert_eq!(entries.get_word_pair(key), Some(Some(461)));
    let snapshot = entries.clone();
    for value in [i64::MIN, i64::from(i32::MAX), i64::MAX, 0] {
        entries.set_word_pair(key, value);
        assert_eq!(entries.get_word_pair(key), Some(Some(value)));
        assert_eq!(
            entries.get_word_pair(collision),
            Some(Some(i64::from(i32::MIN)))
        );
    }
    entries.discard_word(key);
    assert_eq!(entries.get_word_pair(key), Some(None));
    assert_eq!(snapshot.get_word_pair(key), Some(Some(461)));
    for wide in [i64::MIN, -1, i64::from(i32::MAX), i64::MAX, key + (1 << 32)] {
        entries.set_word_pair(wide, 83);
        assert_eq!(cached(&entries, wide), None);
        assert_eq!(entries.get_word_pair(wide), Some(Some(83)));
    }
    entries.clear();
    entries.set_word_pair(0, 0);
    assert_eq!(entries.get_word_pair(0), Some(Some(0)));
    assert_eq!(cached(&entries, key), Some(None));
    assert_eq!(entries.get_word_pair(collision), Some(None));
}

#[test]
fn text_word_updates_keep_order_snapshots_and_deletions() {
    let mut entries = DictEntries::default();
    let long = "λ".repeat(200);
    let names = ["", "a", "a\0", "α", "∅", "🦀", &long];
    let mut expected = Vec::<(String, i64)>::new();
    for n in 0..6000 {
        let key = names[(n * 257 + n / 29) % names.len()];
        let index = expected.iter().position(|(k, _)| k == key);
        if n > 0 && n % 3 == 1 {
            let removed = index.map(|i| expected.remove(i).1);
            assert_eq!(entries.take_text_word(key), Some(removed));
        } else {
            let value = if n % 2 == 0 {
                i64::MAX - n as i64
            } else {
                i64::MIN + n as i64
            };
            entries.set_text_word(key, value);
            if let Some(i) = index {
                expected[i].1 = value;
            } else {
                expected.push((key.to_string(), value));
            }
        }
        assert_eq!(entries.len(), expected.len());
        for &name in &names {
            let want = expected.iter().find(|(k, _)| k == name).map(|e| e.1);
            assert_eq!(entries.get_text_word(name), Some(want));
        }
    }
    let mut copy = entries.clone();
    copy.set_text_word("other", 44);
    assert_eq!(entries.get_text_word("other"), Some(None));
    assert_eq!(copy.get_text_word("other"), Some(Some(44)));
    let before = expected
        .into_iter()
        .map(|(k, v)| (text(&k), int(v)))
        .collect::<Vec<_>>();
    assert_eq!(entries.iter().cloned().collect::<Vec<_>>(), before);
    // A generic update after materialization must see the same values.
    entries.insert(text("other"), int(45));
    assert_eq!(entries.value_of_str("other"), Some(&int(45)));
    assert_eq!(copy.get_text_word("other"), Some(Some(44)));
    assert_eq!(copy.take_text_word("other"), Some(Some(44)));
    assert_eq!(copy.clone().into_vec(), before);
    copy.clear();
    assert!(copy.is_empty());
    copy.set_text_word("x", 1);
    assert_eq!(copy.into_vec(), vec![(text("x"), int(1))]);
}

#[test]
fn large_text_word_tables_may_be_shared_and_then_updated() {
    let mut entries = DictEntries::default();
    for i in 0..10000 {
        entries.set_text_word(format!("{}-雪", i), i);
    }
    let old = entries.clone();
    for i in 0..7000 {
        assert_eq!(entries.take_text_word(&format!("{}-雪", i)), Some(Some(i)));
    }
    entries.set_text_word("1-雪", -42);
    entries.set_text_word("7010-雪", -77);
    assert_eq!(old.get_text_word("1-雪"), Some(Some(1)));
    assert_eq!(entries.get_text_word("1-雪"), Some(Some(-42)));
    assert_eq!(entries.len(), 3001);
    let values = entries.into_vec();
    assert_eq!(values.len(), 3001);
    assert_eq!(values[0], (text("7000-雪"), int(7000)));
    assert_eq!(values[10], (text("7010-雪"), int(-77)));
    assert_eq!(values[3000], (text("1-雪"), int(-42)));
    assert_eq!(old.into_vec().len(), 10000);
}

#[test]
fn text_word_buckets_keep_short_long_and_zero_padded_keys_distinct_during_compaction() {
    let mut entries = DictEntries::default();
    let mut expected = Vec::new();
    for i in 0..600i64 {
        let key = match i % 5 {
            0 => format!("{i:018}"),
            1 => format!("{i:017}\0"),
            2 => format!("{i:019}"),
            3 => format!("🦀🦀🦀🦀{i}"),
            _ => format!("{}:{i}", "a very long string ".repeat(3)),
        };
        entries.set_text_word(key.as_str(), i);
        expected.push((key, i));
    }
    let copy = entries.clone();
    for (key, value) in expected.drain(0..520) {
        assert_eq!(entries.take_text_word(&key), Some(Some(value)));
        assert_eq!(copy.get_text_word(&key), Some(Some(value)));
    }
    for (key, value) in &mut expected {
        *value = -*value;
        *entries.text_word_mut::<false>(key).unwrap().unwrap() = *value;
        assert_eq!(entries.get_text_word(key), Some(Some(*value)));
    }
    assert_eq!(
        entries.iter().cloned().collect::<Vec<_>>(),
        expected
            .iter()
            .map(|(k, v)| (text(k), int(*v)))
            .collect::<Vec<_>>()
    );
}

#[test]
fn numbered_text_words_keep_the_exact_key_spelling_and_order_on_materialization() {
    for (prefix, start) in [("id-", 0), ("f7u", 10), ("β:", 999)] {
        let mut entries = DictEntries::default();
        let mut values = Vec::new();
        for i in 0..100 {
            let key = format!("{prefix}{}", start + i);
            entries.set_text_word(&key, i);
            values.push((text(&key), int(i)));
        }
        let snapshot = entries.clone();
        let key = format!("{prefix}{}", start + 9);
        entries.set_text_word(&key, 900);
        let mut gaps = entries.clone();
        gaps.set_text_word(format!("{prefix}{}", start + 108), -1);
        assert_eq!(
            gaps.get_text_word(&format!("{prefix}{}", start + 100)),
            Some(None)
        );
        assert_eq!(gaps.get_text_word(&key), Some(Some(900)));
        assert_eq!(snapshot.into_vec(), values);
        values[9].1 = int(900);
        assert_eq!(entries.iter().cloned().collect::<Vec<_>>(), values);
        entries.set_text_word(&key, 999);
        values[9].1 = int(999);
        assert_eq!(entries.into_vec(), values);
    }
}

#[test]
fn packed_sparse_word_pairs_preserve_order_and_leave_on_the_first_wide_write() {
    let packed = |entries: &DictEntries| matches!(&entries.storage, Storage::Words(words) if words.packed_pairs());
    let mut entries = DictEntries::new();
    for i in 0..4096 {
        entries.set_word_pair(i * 131, i - 3072);
    }
    assert!(packed(&entries));
    let snapshot = entries.clone();
    for i in (0..4096).rev() {
        let value = if i % 2 == 0 { i16::MAX } else { i16::MIN };
        entries.set_word_pair(i * 131, i64::from(value));
        assert_eq!(entries.get_word_pair(i * 131), Some(Some(i64::from(value))));
        assert_eq!(entries.get_word_pair(i * 131 + 1), Some(None));
        assert_eq!(snapshot.get_word_pair(i * 131), Some(Some(i - 3072)));
    }
    assert!(packed(&entries));
    for (key, value) in [
        (0, 32768),
        (131, -32769),
        (-1, 0),
        (i64::from(i32::MAX), 0),
        (i64::MAX, i64::MIN),
    ] {
        let mut copy = entries.clone();
        copy.set_word_pair(key, value);
        assert!(!packed(&copy));
        assert_eq!(copy.get_word_pair(key), Some(Some(value)));
        assert_eq!(copy.get_word_pair(262), Some(Some(32767)));
    }
    let mut removed = entries.clone();
    removed.discard_word(131);
    assert_eq!(removed.get_word_pair(131), Some(None));
    removed.set_word_pair(131, 23);
    assert_eq!(removed.len(), 4096);
    assert_eq!(keys(&removed).last(), Some(&int(131)));
    entries.clear();
    assert_eq!(entries.get_word_pair(262), Some(None));
    entries.set_word_pair(0, 0);
    let largest = i64::from(i32::MAX) - 1;
    entries.set_word_pair(largest, -1);
    assert_eq!(entries.get_word_pair(0), Some(Some(0)));
    assert_eq!(entries.get_word_pair(largest), Some(Some(-1)));
    assert!(packed(&entries));
    assert_eq!(
        keys(&snapshot),
        (0..4096).map(|k| int(k * 131)).collect::<Vec<_>>()
    );
}

#[test]
fn packed_sparse_word_pairs_bound_probes_and_survive_growth() {
    let mut map = DictEntries::new();
    for i in 0..300 {
        map.set_word_pair(i * 7, i);
    }
    let packed = |e: &DictEntries| matches!(&e.storage, Storage::Words(w) if w.packed_pairs());
    assert!(packed(&map));
    let mut keys = (20_000_i64..)
        .filter(|&k| (k as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 50 == 0)
        .take(24)
        .collect::<Vec<_>>();
    for (i, &key) in keys.iter().enumerate() {
        map.set_word_pair(key, -(i as i64));
    }
    assert!(!packed(&map));
    for (i, key) in keys.drain(..).enumerate() {
        assert_eq!(map.get_word_pair(key), Some(Some(-(i as i64))));
    }
    for i in 0..300 {
        assert_eq!(map.get_word_pair(i * 7), Some(Some(i)));
    }
    let mut grown = DictEntries::new();
    for i in 0..8192 {
        grown.set_word_pair(i * 131, i);
    }
    assert!(packed(&grown));
    grown.set_word_pair(0, -1);
    assert!(packed(&grown));
    for i in 8192..9000 {
        grown.set_word_pair(i * 131, i);
    }
    assert!(!packed(&grown));
    assert_eq!(grown.get_word_pair(0), Some(Some(-1)));
    for i in 1..9000 {
        assert_eq!(grown.get_word_pair(i * 131), Some(Some(i)));
    }
}

#[test]
fn consecutive_integer_entries_need_no_hash_table_until_they_leave_the_run() {
    let compact = |entries: &DictEntries| matches!(&entries.storage, Storage::Large(large) if large.index.is_implicit());
    for first in [i64::MIN, -2000, 0, 42, i64::MAX - 4095] {
        let mut entries = DictEntries::new();
        for i in 0..4096 {
            assert_eq!(entries.insert_i64(first + i, int(-i)), None);
        }
        assert!(compact(&entries));
        let snapshot = entries.clone();
        for i in (0..4096).rev().step_by(17) {
            assert_eq!(
                entries.indexed_value_of_i64(first + i),
                Some(Some(&int(-i)))
            );
            assert_eq!(entries.insert_i64(first + i, int(i)), Some(int(-i)));
            assert_eq!(snapshot.position_i64(first + i), Some(i as usize));
            assert_eq!(snapshot.value_of_i64(first + i), Some(&int(-i)));
        }
        for key in [first.wrapping_sub(1), first.wrapping_add(4096)] {
            assert_eq!(entries.indexed_value_of_i64(key), Some(None));
        }
        assert!(compact(&entries));
        assert_eq!(entries.value_of(&int(first + 4095)), Some(&int(4095)));
        assert!(
            compact(&entries),
            "a boxed integer probe should use the same slots"
        );
        assert_eq!(
            entries.remove_i64(first + 1),
            Some((int(first + 1), int(-1)))
        );
        assert_eq!(entries.insert_i64(first + 1, int(88)), None);
        assert_eq!(entries.get(4095), Some(&(int(first + 1), int(88))));
        assert_eq!(entries.value_of_i64(first + 2), Some(&int(-2)));
        assert_eq!(snapshot.value_of_i64(first + 1), Some(&int(-1)));
        assert!(compact(&snapshot));
        let mut mixed = snapshot.clone();
        mixed.insert_str("field", int(17));
        assert_eq!(mixed.value_of_str("field"), Some(&int(17)));
        assert_eq!(mixed.value_of_i64(first + 123), Some(&int(-123)));
        let mut gap = snapshot;
        let other = first.wrapping_add(8192);
        assert_eq!(gap.insert_i64(other, int(42)), None);
        assert_eq!(gap.value_of_i64(other), Some(&int(42)));
        assert_eq!(gap.value_of(&int(first)), Some(&int(0)));
        assert!(!compact(&gap));
    }
}

#[test]
fn consecutive_integer_deletions_keep_offsets_until_a_slot_moves() {
    let implicit =
        |d: &DictEntries| matches!(&d.storage, Storage::Large(l) if l.index.is_implicit());
    for first in [i64::MIN, -912, 0, i64::MAX - 4096] {
        let mut entries = DictEntries::new();
        for i in 0..4096 {
            entries.insert_i64(first + i, int(-i));
        }
        let snapshot = entries.clone();
        assert_eq!(entries.remove_i64(first.wrapping_sub(1)), None);
        assert!(implicit(&entries));
        for i in (0..4095).step_by(5) {
            let k = first + i;
            let removed = if i % 2 == 0 {
                entries.remove_i64(k)
            } else {
                entries.remove(&int(k))
            };
            assert_eq!(removed, Some((int(k), int(-i))));
            assert_eq!(entries.remove_i64(k), None);
            assert_eq!(entries.position(&int(k)), None);
            assert_eq!(snapshot.position_i64(k), Some(i as usize));
            assert!(implicit(&entries));
        }
        assert_eq!(entries.len(), 4096 - 819);
        assert_eq!(entries.insert_i64(first + 4094, int(76)), Some(int(-4094)));
        assert_eq!(
            entries.remove_i64(first + 4095),
            Some((int(first + 4095), int(-4095)))
        );
        assert_eq!(entries.insert_i64(first + 4095, int(22)), None);
        assert_eq!(entries.insert_i64(first + 4096, int(23)), None);
        assert!(implicit(&entries));
        assert!(implicit(&snapshot));
        let remaining: Vec<_> = (0..4097)
            .filter(|i| *i >= 4095 || i % 5 != 0)
            .map(|i| int(first + i))
            .collect();
        assert_eq!(keys(&entries), remaining);
        let mut mixed = entries.clone();
        mixed.push_new((text("other"), int(91)));
        assert_eq!(mixed.value_of_str("other"), Some(&int(91)));
        assert_eq!(mixed.value_of_i64(first + 4094), Some(&int(76)));
        assert_eq!(mixed.position_i64(first + 5), None);
        assert_eq!(mixed.len(), remaining.len() + 1);
        let mut shorter = entries.clone();
        assert_eq!(shorter.remove_index(0), Some((int(first + 1), int(-1))));
        assert_eq!(keys(&shorter), remaining[1..]);
        let copied = DictEntries::cloned_from(entries.iter().cloned().collect(), &entries);
        for (i, key) in remaining.iter().enumerate() {
            assert_eq!(copied.position(key), Some(i));
            assert_eq!(shorter.contains_key(key), i > 0);
            assert_eq!(shorter.get(i).map(|entry| &entry.0), remaining.get(i + 1));
        }
        assert_eq!(entries.insert_i64(first + 5, int(333)), None);
        assert_eq!(
            entries.get(remaining.len()),
            Some(&(int(first + 5), int(333)))
        );
        assert_eq!(entries.position_i64(first + 10), None);
        assert_eq!(entries.value_of_i64(first + 4096), Some(&int(23)));
        assert_eq!(entries.len(), remaining.len() + 1);
        entries.clear();
        assert_eq!(entries.position_i64(first + 5), None);
    }
}

#[test]
fn consecutive_integer_holes_pack_after_half_the_slots_are_removed() {
    let mut entries = DictEntries::new();
    for i in 0..256 {
        entries.insert_i64(i, int(-i));
    }
    for k in 0..128 {
        assert!(entries.remove_i64(k).is_some());
    }
    assert!(matches!(&entries.storage, Storage::Large(l) if l.index.is_implicit() && l.holes==128));
    assert_eq!(entries.remove_i64(128), Some((int(128), int(-128))));
    assert!(matches!(&entries.storage, Storage::Large(l) if l.holes==0));
    for k in 0..256 {
        assert_eq!(entries.position_i64(k), (k as usize).checked_sub(129));
    }
}

#[test]
fn a_cached_integer_index_forgets_deleted_offsets_on_detach() {
    let mut entries = DictEntries::new();
    for i in 0..256 {
        entries.insert_i64(i, int(-i));
    }
    entries.remove_i64(5);
    assert_eq!(entries.position_str("absent"), None);
    assert!(
        matches!(&entries.storage, Storage::Large(l) if matches!(&l.index, KeyIndex::Consecutive { hashes, .. } if hashes.get().is_some()))
    );
    let snapshot = entries.clone();
    let key = Value::Int(IntegerValue::from_typed_signed(7, IntegerKind::Int32).unwrap());
    assert_eq!(entries.remove(&key), Some((int(7), int(-7))));
    assert_eq!(entries.position_i64(7), None);
    assert_eq!(snapshot.position_i64(7), Some(7));
    entries.insert_str("field", int(47));
    assert_eq!(entries.len(), 255);
    assert_eq!(entries.position(&key), None);
    assert_eq!(entries.position_i64(5), None);
    assert_eq!(entries.value_of_i64(255), Some(&int(-255)));
    assert_eq!(entries.value_of_str("field"), Some(&int(47)));
}

#[test]
fn a_large_word_dict_reads_the_value_its_last_write_stored() {
    // Past the bounded tables, the keyed index answers reads by itself.
    let count = 1_i64 << 17;
    let mut entries = DictEntries::new();
    for i in 0..count {
        entries.set_word_pair(i * 7919, i);
    }
    let snapshot = entries.clone();
    for i in (0..count).step_by(3) {
        entries.set_word_pair(i * 7919, -i);
    }
    entries.discard_word(7919);
    for i in 0..count {
        let expected = match i {
            1 => None,
            i if i % 3 == 0 => Some(-i),
            i => Some(i),
        };
        assert_eq!(entries.get_word_pair(i * 7919), Some(expected));
        assert_eq!(snapshot.get_word_pair(i * 7919), Some(Some(i)));
        assert_eq!(entries.get_word_pair(i * 7919 + 1), Some(None));
    }
    assert_eq!(entries.len(), usize::try_from(count).unwrap() - 1);
}

#[test]
fn a_tuple_of_scalars_is_found_by_its_words() {
    let tuple = |elements: &[Value]| {
        Value::Tuple(TupleValue {
            element_types: Vec::new().into(),
            elements: elements.to_vec(),
        })
    };
    let narrow = |value| {
        Value::Int(IntegerValue::from_typed_signed(value, IntegerKind::Int8).expect("fits in int8"))
    };
    let position = |entries: &DictEntries, elements: &[Value]| {
        let key = tuple(elements);
        let words = KeyWords::of(&key).expect("a key of scalars");
        let found = entries.position_key(words.words(), |candidate| *candidate == key);
        assert_eq!(found, entries.position(&key));
        found
    };
    // A small dict is scanned and a large one is indexed.
    for count in [3, 400] {
        let mut entries = DictEntries::default();
        for row in 0..count {
            let key = tuple(&[int(row), Value::Float(0.0), Value::Bool(row % 2 == 0)]);
            let words = KeyWords::of(&key).expect("a key of scalars");
            let matches = |candidate: &Value| *candidate == key;
            let words = words.words();
            assert_eq!(words, [row, 0, i64::from(row % 2 == 0)]);
            assert_eq!(hash_value(&key), hash_words(words.iter().copied()));
            assert_eq!(
                entries.insert_key(words, matches, || key.clone(), int(0)),
                None
            );
            // A key the dict holds is not made again.
            let replaced = entries.insert_key(words, matches, || unreachable!(), int(row));
            assert_eq!(replaced, Some(int(0)));
        }
        for row in 0..count {
            let even = Value::Bool(row % 2 == 0);
            let odd = Value::Bool(row % 2 != 0);
            let found = position(&entries, &[int(row), Value::Float(-0.0), even]);
            assert_eq!(found, Some(row as usize));
            assert_eq!(
                position(&entries, &[int(row), Value::Float(0.0), odd]),
                None
            );
            assert_eq!(position(&entries, &[int(row), Value::Float(0.0)]), None);
        }
        let narrowed = [narrow(1), Value::Float(0.0), Value::Bool(false)];
        assert_eq!(position(&entries, &narrowed), Some(1));
        entries.insert(int(1), int(1));
        assert_eq!(position(&entries, &[int(1)]), None);
    }
}

#[test]
fn a_tuple_of_integers_is_found_and_stored_by_its_words() {
    let tuple = |words: &[i64]| {
        Value::Tuple(TupleValue {
            element_types: Vec::new().into(),
            elements: words.iter().map(|word| int(*word)).collect(),
        })
    };
    // Every width hashes as its number, and so does a union's member.
    let narrow = Value::Int(IntegerValue::from_typed_signed(-3, IntegerKind::Int8).unwrap());
    let mixed = Value::Tuple(TupleValue {
        element_types: Vec::new().into(),
        elements: vec![int(9), narrow],
    });
    assert_eq!(mixed, tuple(&[9, -3]));
    assert_eq!(hash_value(&mixed), hash_value(&tuple(&[9, -3])));
    // The length is part of the hash, and a tuple of one is not its number.
    assert_ne!(hash_value(&tuple(&[0])), hash_value(&tuple(&[0, 0])));
    assert_ne!(hash_value(&tuple(&[1, 2])), hash_value(&tuple(&[2, 1])));
    // A number wider than `int64` and a tuple of nine take the general walk.
    let wide = Value::Tuple(TupleValue {
        element_types: Vec::new().into(),
        elements: vec![Value::Int(IntegerValue::from_literal(1 << 100)), int(1)],
    });
    for general in [wide, tuple(&[1; 9])] {
        assert_eq!(hash_value(&general), hash_value(&general.clone()));
        let mut entries = DictEntries::default();
        entries.insert(general.clone(), int(1));
        assert_eq!(entries.position(&general), Some(0));
        assert_eq!(entries.position_words(&[1, 1]), None);
    }
    // A small dict is scanned and a large one is indexed.
    for count in [3, 400] {
        let mut entries = DictEntries::default();
        for row in 0..count {
            let words = [row, -row, i64::MIN];
            assert_eq!(entries.position_words(&words), None);
            assert_eq!(entries.insert_words(&words, || tuple(&words), int(0)), None);
            // A key the dict holds is not made again.
            let replaced = entries.insert_words(&words, || unreachable!(), int(row));
            assert_eq!(replaced, Some(int(0)));
        }
        for row in 0..count {
            let words = [row, -row, i64::MIN];
            assert_eq!(entries.position_words(&words), Some(row as usize));
            assert_eq!(entries.position(&tuple(&words)), Some(row as usize));
            assert_eq!(entries.value_of(&tuple(&words)), Some(&int(row)));
            assert_eq!(entries.position_words(&[row, -row]), None);
            assert_eq!(entries.position_words(&[row, -row, i64::MAX]), None);
        }
        entries.insert(int(1), int(1));
        assert_eq!(entries.position_words(&[1]), None);
    }
}
