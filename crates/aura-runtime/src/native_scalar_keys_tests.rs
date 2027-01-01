//! Keys of scalars as words, as a class's bytes and as boxed values, and
//! dict entries whose values are out in boxes of their own.

use aura_core::layout::{encode_descriptor, ClassDefinition, EnumDefinition, LayoutEnv};

use super::*;
use crate::collection_index::{hash_value, DictEntries};
use crate::key_words::KeyWords;
use crate::runtime_value::run_lightweight_root_task;

/// The class codes these tests register under, away from other tests'.
const FIRST_TEST_ACCESS: u32 = FIRST_CLASS_ACCESS + 0x1c00_0000;

fn int(value: i64) -> Value {
    Value::Int(IntegerValue::from_i64(value))
}

fn tuple(elements: Vec<Value>) -> Value {
    Value::Tuple(TupleValue {
        element_types: Vec::new().into(),
        elements,
    })
}

fn suit(name: &str) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: "KeySuit".into(),
        variant_name: name.to_string().into(),
        payloads: Vec::new().into(),
    })
}

/// A `KeyCard` with a map of its fields, as the interpreter holds one.
fn card(rank: i64, suit_name: &str, weight: f64) -> Value {
    Value::Instance(InstanceValue {
        class_name: "KeyCard".to_string().into(),
        fields: BTreeMap::from([
            ("rank".to_string(), int(rank)),
            ("suit".to_string(), suit(suit_name)),
            ("weight".to_string(), Value::Float(weight)),
        ])
        .into(),
    })
}

/// The layout of `class` with `fields`, and a cell that holds it.
fn layout_of(
    class: &str,
    fields: &[(&str, Type)],
    access: u32,
) -> (&'static ClassLayout, &'static ClassLayoutCell) {
    let env = LayoutEnv {
        classes: [(
            class.to_string(),
            ClassDefinition {
                type_params: Vec::new(),
                fields: fields
                    .iter()
                    .map(|(name, ty)| (name.to_string(), ty.clone()))
                    .collect(),
            },
        )]
        .into(),
        enums: [(
            "KeySuit".to_string(),
            EnumDefinition {
                type_params: Vec::new(),
                variants: vec![
                    ("Clubs".to_string(), Vec::new()),
                    ("Hearts".to_string(), Vec::new()),
                ],
            },
        )]
        .into(),
    };
    let descriptor = encode_descriptor(&Type::named(class), &env)
        .expect("a layout")
        .leak();
    let cell: &'static ClassLayoutCell = Box::leak(Box::default());
    // SAFETY: the cell and the descriptor live as long as the process.
    let layout = unsafe { celled_class_layout(cell, descriptor.as_bytes(), access) }
        .expect("the class is laid out");
    (layout, cell)
}

/// `value`, an instance with a map of fields, in the block of `layout`.
fn in_layout(layout: &'static ClassLayout, value: Value) -> TypedFields {
    let Value::Instance(instance) = value else {
        panic!("an instance");
    };
    let fields = instance
        .fields
        .iter()
        .map(|(name, value)| (name.to_string(), value.into_owned()))
        .collect();
    TypedFields::from_map(layout, fields).expect("every field fits")
}

fn in_task(work: impl FnOnce() + Send + 'static) {
    run_lightweight_root_task(move || {
        with_direct_task_runtime_scope(|| {
            work();
            Ok(Value::Unit)
        })
    })
    .expect("the task succeeds");
}

fn dict() -> *mut OpaqueValue {
    boxed_value(Value::Map(MapValue {
        key_type: SharedType::named("Unknown"),
        value_type: SharedType::named("Unknown"),
        entries: DictEntries::default(),
    }))
}

fn kinds(kinds: &[DirectScalarKind]) -> i64 {
    kinds
        .iter()
        .enumerate()
        .map(|(index, kind)| (*kind as i64) << (4 * index))
        .sum()
}

#[test]
fn a_boxed_key_has_the_words_of_its_scalars() {
    let words = |value: &Value| KeyWords::of(value).map(|words| words.words().to_vec());
    let big = Value::Int(IntegerValue::from_u64(u64::MAX));
    assert_eq!(
        words(&tuple(vec![int(-1), Value::Bool(true), Value::Float(-0.0)])),
        Some(vec![-1, 1, 0])
    );
    assert_eq!(words(&tuple(vec![big, int(2)])), Some(vec![-1, 2]));
    // Records nest, and their words follow one another.
    let nested = tuple(vec![tuple(vec![int(1), int(2)]), int(3)]);
    assert_eq!(words(&nested), Some(vec![1, 2, 3]));
    // Text, an empty tuple, nine numbers and a deep nest have none.
    assert_eq!(words(&tuple(vec![int(1), Value::String("a".into())])), None);
    assert_eq!(words(&tuple(Vec::new())), None);
    assert_eq!(words(&tuple(vec![int(1); 9])), None);
    assert_eq!(words(&int(1)).map(|words| words.len()), Some(1));
    let deep = (0..12).fold(int(1), |inner, _| tuple(vec![inner]));
    assert_eq!(words(&deep), None);
    // NaN equals nothing, itself included.
    let nan = KeyWords::of(&tuple(vec![Value::Float(f64::NAN)])).expect("a word");
    assert!(!nan.equals(&nan));
    let one = KeyWords::of(&tuple(vec![int(1)])).expect("a word");
    assert!(one.equals(&one));
    assert!(!one.equals(&KeyWords::of(&tuple(vec![int(1), int(1)])).expect("words")));
}

#[test]
fn a_class_key_is_one_key_in_every_form() {
    in_task(|| {
        let fields = [
            ("weight", Type::named("float64")),
            ("suit", Type::named("KeySuit")),
            ("rank", Type::named("int64")),
        ];
        let (layout, cell) = layout_of("KeyCard", &fields, FIRST_TEST_ACCESS);
        assert!(layout
            .key_plan()
            .is_some_and(|plan| !plan.has_exact_bytes()));
        let map = dict();
        let about = std::ptr::from_ref(cell) as usize;
        for round in 0..2 {
            for rank in 0..20 {
                for name in ["Clubs", "Hearts"] {
                    let boxed = card(rank, name, 0.0);
                    let typed = in_layout(layout, card(rank, name, -0.0));
                    let bytes = typed.data().cast::<i64>();
                    // SAFETY: the block and the cell are live.
                    unsafe {
                        let words = layout.key_plan().expect("a plan").words(typed.data());
                        assert!(words.equals(&KeyWords::of(&boxed).expect("words")));
                        let slot =
                            aura_direct_map_probe_slot_words(map, bytes, about, CLASS_KEY, 0);
                        assert_eq!(slot.is_null(), round == 0);
                        aura_direct_map_set_index_int64_words(map, bytes, about, CLASS_KEY, rank);
                        with_value(map, |map| {
                            let Value::Map(map) = map else {
                                panic!("a dict")
                            };
                            let value = map.entries.value_of(&boxed);
                            assert_eq!(value, Some(&int(rank)));
                        });
                    }
                }
            }
        }
        // A key stored with a map of its fields is found by its bytes.
        let other = card(99, "Hearts", 1.5);
        let typed = in_layout(layout, other.clone());
        let set = boxed_value(Value::Set(SetValue {
            element_type: SharedType::named("KeyCard"),
            elements: Default::default(),
        }));
        // SAFETY: as above.
        unsafe {
            let bytes = typed.data().cast::<i64>();
            assert_eq!(
                aura_direct_set_contains_words(set, bytes, about, CLASS_KEY),
                0
            );
            value_mut(set, |set| {
                let Value::Set(set) = set else {
                    panic!("a set")
                };
                assert!(set.elements.insert(other));
            });
            assert_eq!(
                aura_direct_set_contains_words(set, bytes, about, CLASS_KEY),
                1
            );
            assert_eq!(
                aura_direct_set_insert_words(set, bytes, about, CLASS_KEY),
                0
            );
            aura_direct_release_value(set);
            aura_direct_release_value(map);
        }
    });
}

#[test]
fn a_class_with_other_fields_has_no_plan() {
    let (text, _) = layout_of(
        "KeyText",
        &[("name", Type::named("str"))],
        FIRST_TEST_ACCESS + 1,
    );
    assert!(text.key_plan().is_none());
    let names = ["a", "b", "c", "d", "e", "f", "g", "h", "i"];
    let wide = names.map(|name| (name, Type::named("int64")));
    let (wide, _) = layout_of("KeyWide", &wide, FIRST_TEST_ACCESS + 2);
    assert!(wide.key_plan().is_none());
    let small = [("b", Type::named("uint8")), ("a", Type::named("int16"))];
    let (small, _) = layout_of("KeySmall", &small, FIRST_TEST_ACCESS + 3);
    assert!(small.key_plan().is_some_and(|plan| plan.has_exact_bytes()));
}

#[test]
fn a_class_key_of_narrow_scalars_has_the_words_of_its_boxed_form() {
    let fields = [
        ("a", Type::named("int8")),
        ("b", Type::named("int16")),
        ("c", Type::named("int32")),
        ("d", Type::named("uint8")),
        ("e", Type::named("uint16")),
        ("f", Type::named("uint32")),
        ("g", Type::named("bool")),
        ("h", Type::named("float32")),
    ];
    let (layout, _) = layout_of("KeyNarrow", &fields, FIRST_TEST_ACCESS + 4);
    let signed =
        |value, kind| Value::Int(IntegerValue::from_typed_signed(value, kind).expect("fits"));
    let unsigned =
        |value, kind| Value::Int(IntegerValue::from_typed_unsigned(value, kind).expect("fits"));
    let boxed = Value::Instance(InstanceValue {
        class_name: "KeyNarrow".to_string().into(),
        fields: BTreeMap::from([
            ("a".to_string(), signed(-8, IntegerKind::Int8)),
            ("b".to_string(), signed(-300, IntegerKind::Int16)),
            ("c".to_string(), signed(-70_000, IntegerKind::Int32)),
            ("d".to_string(), unsigned(200, IntegerKind::Uint8)),
            ("e".to_string(), unsigned(60_000, IntegerKind::Uint16)),
            (
                "f".to_string(),
                unsigned(4_000_000_000, IntegerKind::Uint32),
            ),
            ("g".to_string(), Value::Bool(true)),
            ("h".to_string(), Value::Float(1.5)),
        ])
        .into(),
    });
    let typed = in_layout(layout, boxed.clone());
    // SAFETY: the block is live and holds the plan's layout.
    let words = unsafe { layout.key_plan().expect("a plan").words(typed.data()) };
    let float = 1.5f64.to_bits() as i64;
    assert_eq!(
        words.words(),
        [-8, -300, -70_000, 200, 60_000, 4_000_000_000, 1, float]
    );
    assert!(words.equals(&KeyWords::of(&boxed).expect("words")));
    // Beside one more number they are too many words for one key.
    let typed = Value::Instance(InstanceValue {
        class_name: "KeyNarrow".to_string().into(),
        fields: crate::runtime_value::InstanceFields::Typed(typed),
    });
    assert!(KeyWords::of(&typed).is_some_and(|words| words.words().len() == 8));
    assert!(KeyWords::of(&tuple(vec![int(1), typed])).is_none());
}

#[test]
fn a_key_has_the_words_of_a_union_member_and_no_deep_instances() {
    let members = vec![Type::named("int64"), Type::named("bool")];
    let union = Type::normalize_union(members, "main", &Default::default()).expect("a union");
    let Type::Union(info) = &union else {
        panic!("a union");
    };
    let member = info
        .members
        .iter()
        .position(|member| *member == Type::named("int64"))
        .expect("a member");
    let union = crate::runtime_value::union_value(union, member, int(6));
    let words = KeyWords::of(&tuple(vec![union, int(7)])).expect("words");
    assert_eq!(words.words(), [6, 7]);
    let nest = |depth| {
        (0..depth).fold(int(1), |inner, _| {
            Value::Instance(InstanceValue {
                class_name: "KeyNest".to_string().into(),
                fields: BTreeMap::from([("inner".to_string(), inner)]).into(),
            })
        })
    };
    assert!(KeyWords::of(&nest(8)).is_some());
    assert!(KeyWords::of(&nest(9)).is_none());
}

#[test]
fn a_tuple_key_of_any_scalars_is_one_key_in_every_form() {
    in_task(|| {
        use DirectScalarKind as Kind;
        let map = dict();
        let key_kinds = kinds(&[Kind::Uint64, Kind::Float32, Kind::Bool, Kind::Int8]);
        let words = |top: u64, float: f64| [top as i64, float.to_bits() as i64, 1, -5];
        let boxed = |top: u64, float: f64| {
            tuple(vec![
                Value::Int(IntegerValue::from_u64(top)),
                Value::Float(float),
                Value::Bool(true),
                Value::Int(IntegerValue::from_typed_signed(-5, IntegerKind::Int8).unwrap()),
            ])
        };
        // SAFETY: the words are live and of the kinds given.
        unsafe {
            for index in 0..40 {
                let key = words(u64::MAX - index, 0.0);
                aura_direct_map_set_index_int64_words(map, key.as_ptr(), 4, key_kinds, 1);
                let same = words(u64::MAX - index, -0.0);
                let value = boxed_value(int(index as i64));
                aura_direct_map_set_index_words(map, same.as_ptr(), 4, key_kinds, value);
            }
            with_value(map, |map| {
                let Value::Map(map) = map else {
                    panic!("a dict")
                };
                assert_eq!(map.entries.len(), 40);
                assert_eq!(
                    map.entries.value_of(&boxed(u64::MAX - 7, 0.0)),
                    Some(&int(7))
                );
            });
            // The word of `u64::MAX` as an `int64` is another number.
            let signed = kinds(&[Kind::Int64, Kind::Float32, Kind::Bool, Kind::Int8]);
            let key = words(u64::MAX, 0.0);
            let found =
                |kinds| !aura_direct_map_probe_slot_words(map, key.as_ptr(), 4, kinds, 0).is_null();
            assert!(found(key_kinds));
            assert!(!found(signed));
            let shorter = key_kinds & 0xfff;
            let slot = aura_direct_map_probe_slot_words(map, key.as_ptr(), 3, shorter, 0);
            assert!(slot.is_null());
            let nan = words(1, f64::NAN);
            aura_direct_map_set_index_int64_words(map, nan.as_ptr(), 4, key_kinds, 1);
            assert!(aura_direct_map_probe_slot_words(map, nan.as_ptr(), 4, key_kinds, 0).is_null());
            let made = aura_direct_tuple_from_words(key.as_ptr(), 4, key_kinds);
            with_value(made, |made| {
                assert_eq!(*made, boxed(u64::MAX, 0.0));
                assert_eq!(hash_value(made), hash_value(&boxed(u64::MAX, -0.0)));
            });
            aura_direct_release_value(made);
            aura_direct_release_value(map);
        }
    });
}

/// `map[key]` as text.
fn entry(map: *mut OpaqueValue, key: i64) -> String {
    // SAFETY: the test holds the map.
    unsafe {
        with_value(map, |map| match map {
            Value::Map(map) => map.entries.value_of(&int(key)).map(Value::render),
            _ => None,
        })
    }
    .unwrap_or_default()
}

#[test]
fn an_open_entry_gets_its_value_back() {
    in_task(|| {
        let map = dict();
        // SAFETY: every box is live, and nothing else names the map while
        // its entries are open.
        unsafe {
            for key in 0..3 {
                value_mut(map, |map| {
                    let Value::Map(map) = map else {
                        panic!("a dict")
                    };
                    map.entries.insert(int(key), tuple(vec![int(key)]));
                });
            }
            let edit = |held: *mut OpaqueValue, value: i64| {
                value_mut(held, |held| *held = int(value));
            };
            // Closed in either order, each value goes to its own entry.
            for swap in [false, true] {
                let first = aura_direct_entry_open(aura_direct_map_probe_slot_int64(map, 0, 1));
                let second = aura_direct_entry_open(aura_direct_map_probe_slot_int64(map, 1, 1));
                assert_eq!(entry(map, 0), Value::Unit.render());
                edit(first, 10 + i64::from(swap));
                edit(second, 20 + i64::from(swap));
                let order = if swap {
                    [first, second]
                } else {
                    [second, first]
                };
                for held in order {
                    aura_direct_entry_close(held);
                }
                assert_eq!(entry(map, 0), format!("{}", 10 + i64::from(swap)));
                assert_eq!(entry(map, 1), format!("{}", 20 + i64::from(swap)));
            }
            // What a failure runs before its exits does the same.
            let held = aura_direct_entry_open(aura_direct_map_probe_slot_int64(map, 2, 1));
            edit(held, 30);
            close_open_entries();
            assert_eq!(entry(map, 2), "30");
            // A copy for a loan that only reads goes to no entry.
            let copy = aura_direct_entry_hold_copy(boxed_value(int(7)));
            aura_direct_entry_close(copy);
            let copy = aura_direct_entry_hold_copy(boxed_value(int(8)));
            close_open_entries();
            aura_direct_release_value(copy);
            assert_eq!(entry(map, 2), "30");
            aura_direct_release_value(held);
            aura_direct_release_value(map);
        }
    });
}

#[test]
fn closing_an_entry_that_is_not_open_fails() {
    let failure = run_lightweight_root_task(|| {
        with_direct_task_runtime_scope(|| {
            Ok(with_task_runtime_error_capture(|| {
                // SAFETY: the box is live.
                unsafe { aura_direct_entry_close(boxed_value(int(1))) };
                Value::Unit
            }))
        })
    })
    .expect_err("the call should fail");
    assert!(failure.message.contains("not open"), "{}", failure.message);
}

#[test]
fn an_entry_inside_a_list_opens_by_its_path() {
    in_task(|| {
        let mut entries = DictEntries::default();
        entries.insert(int(4), tuple(vec![int(40)]));
        let inner = Value::Map(MapValue {
            key_type: SharedType::named("int64"),
            value_type: SharedType::named("Unknown"),
            entries,
        });
        let rows = boxed_value(Value::Vec(VecValue {
            element_type: SharedType::named("Unknown"),
            elements: vec![inner].into(),
            str_view: Default::default(),
        }));
        let path = "[i].[k]";
        let open = |row: i64, key: i64| {
            let key = boxed_value(int(key));
            let selectors = [row, key as i64];
            let held = aura_direct_element_path_open(
                rows,
                path.as_ptr(),
                path.len(),
                selectors.as_ptr(),
                2,
                3,
                9,
            );
            // SAFETY: the call only borrows the key.
            unsafe { aura_direct_release_value(key) };
            held
        };
        let held = open(0, 4);
        // SAFETY: every box is live.
        unsafe {
            value_mut(held, |held| *held = int(41));
            aura_direct_entry_close(held);
            with_value(rows, |rows| {
                assert!(rows.render().contains("41"), "{}", rows.render());
            });
            aura_direct_release_value(rows);
        }
    });
}

#[test]
fn opening_an_entry_by_a_path_that_reaches_none_fails() {
    for (path, expected) in [("[i]", "out of bounds"), ("", "empty element path")] {
        let failure = run_lightweight_root_task(move || {
            with_direct_task_runtime_scope(|| {
                Ok(with_task_runtime_error_capture(|| {
                    let rows = boxed_value(Value::Vec(VecValue {
                        element_type: SharedType::named("int64"),
                        elements: vec![int(1)].into(),
                        str_view: Default::default(),
                    }));
                    let at = [5i64];
                    aura_direct_element_path_open(
                        rows,
                        path.as_ptr(),
                        path.len(),
                        at.as_ptr(),
                        path.len().min(1),
                        3,
                        9,
                    );
                    Value::Unit
                }))
            })
        })
        .expect_err("the call should fail");
        assert!(failure.message.contains(expected), "{}", failure.message);
    }
}

#[test]
fn a_plain_key_equals_the_scalars_of_a_union() {
    let in_union = |payload: Value| {
        let members = vec![Type::named("int64"), Type::named("str")];
        let ty = Type::normalize_union(members, "main", &BTreeMap::new()).expect("a valid union");
        crate::runtime_value::union_value(ty, 0, payload)
    };
    let words = [7, 1];
    let kinds = kinds(&[DirectScalarKind::Int64, DirectScalarKind::Bool]);
    // SAFETY: the words outlive the key.
    let key = unsafe { PlainKey::read(words.as_ptr(), words.len(), kinds) };
    let same = tuple(vec![int(7), Value::Bool(true)]);
    assert!(key.matches(&same));
    assert!(key.matches(&in_union(same)));
    assert!(key.matches(&tuple(vec![in_union(int(7)), Value::Bool(true)])));
    for other in [
        int(7),
        in_union(int(7)),
        tuple(vec![int(7)]),
        tuple(vec![in_union(int(8)), Value::Bool(true)]),
        tuple(vec![Value::string("7"), Value::Bool(true)]),
    ] {
        assert!(!key.matches(&other), "{}", other.render());
    }
}

#[test]
fn closing_open_entries_outside_a_task_does_nothing() {
    assert!(current_direct_frame_stack().is_none());
    close_open_entries();
}
