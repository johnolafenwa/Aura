//! Entry points generated code calls that no other unit test reaches: a
//! program's fixture runs them, but only inside the program it builds.

use std::sync::atomic::Ordering;

use aura_core::ops::BinaryOp;
use aura_core::types::Type;

use super::{
    boxed_value, compare_value_refs, inferred_collection_type, take_value, value_mut, value_ref,
    with_task_runtime_error_capture, DirectFfiType, DirectScalarKind, OpaqueValue,
};
use crate::ffi::FfiType;
use crate::integer::{IntegerKind, IntegerValue};
use crate::list_elements::ListElements;
use crate::runtime_value::{
    run_lightweight_root_task, union_value, InstanceFields, InstanceValue, TraitObjectValue,
    TupleValue, Value, VecValue,
};

fn int(value: i64) -> Value {
    Value::Int(IntegerValue::from_i64(value))
}

fn text(value: &str) -> Value {
    Value::string(value)
}

fn list(element: Type, values: Vec<Value>) -> Value {
    let mut elements = ListElements::new();
    for value in values {
        elements.push(value);
    }
    Value::Vec(VecValue::new(element, elements))
}

fn in_task(work: impl FnOnce() + Send + 'static) {
    run_lightweight_root_task(move || {
        with_task_runtime_error_capture(|| {
            work();
            Ok(Value::Unit)
        })
    })
    .expect("the work runs");
}

/// The message `work` stops its task with.
fn trap(work: impl FnOnce() + Send + 'static) -> String {
    run_lightweight_root_task(move || {
        with_task_runtime_error_capture(|| {
            work();
            Ok(Value::Unit)
        })
    })
    .expect_err("the work traps")
    .message
}

/// Runs the test `name` alone in a process of its own, for a test that
/// registers something for the whole program. True in that process.
fn alone(name: &str) -> bool {
    const KEY: &str = "AURA_DIRECT_RUNTIME_HELPER";
    if std::env::var(KEY).as_deref() == Ok(name) {
        return true;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("--exact")
        .arg(format!("native_runtime::entry_points_tests::{name}"))
        .env(KEY, name)
        .output()
        .expect("the helper runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    false
}

#[test]
fn a_replacement_that_is_only_measured_has_the_length_of_the_replaced_text() {
    use super::{aura_direct_regex_replace, aura_direct_regex_replacement_length};
    in_task(|| {
        let compile =
            crate::runtime_value::host_builtins::host_builtin_function("regex::__aura_compile")
                .expect("a builtin");
        let Value::Tuple(compiled) = compile(vec![text(r"(\d)(\d)")], None).expect("it compiles")
        else {
            panic!("a tuple");
        };
        let Value::Int(number) = &compiled.elements[0] else {
            panic!("a pattern number");
        };
        let number = number.as_i128().expect("a small number") as i64;
        for (subject, with) in [
            ("a12b34c", "é"),
            ("a12b34c", "$2-$1"),
            ("12", ""),
            ("none", "x"),
            ("", "x"),
        ] {
            let subject = boxed_value(text(subject));
            let with = boxed_value(text(with));
            for all in [0, 1] {
                let Value::String(replaced) =
                    (unsafe { take_value(aura_direct_regex_replace(number, subject, with, all)) })
                else {
                    panic!("a text");
                };
                assert_eq!(
                    aura_direct_regex_replacement_length(number, subject, with, all),
                    replaced.chars().count() as i64,
                    "{replaced}"
                );
            }
            for boxed in [subject, with] {
                unsafe { super::aura_direct_release_value(boxed) };
            }
        }
        // The caller runs the replacement itself when the pattern is gone,
        // so the failure names the source position.
        let subject = boxed_value(text("a"));
        assert_eq!(
            aura_direct_regex_replacement_length(i64::MAX, subject, subject, 1),
            -1
        );
        unsafe { super::aura_direct_release_value(subject) };
    });
}

unsafe extern "C-unwind" fn display_shape(args: *const i64, count: usize) -> *mut OpaqueValue {
    assert_eq!(count, 1);
    let shape = unsafe { *args } as *mut OpaqueValue;
    let Value::Instance(instance) = (unsafe { value_ref(shape) }) else {
        panic!("an instance");
    };
    let side = instance.fields.get("side").expect("a field").render();
    unsafe { super::aura_direct_release_value(shape) };
    boxed_value(text(&format!("square of {side}")))
}

unsafe extern "C-unwind" fn display_number(args: *const i64, _: usize) -> *mut OpaqueValue {
    unsafe { super::aura_direct_release_value(*args as *mut OpaqueValue) };
    boxed_value(int(3))
}

fn instance(name: &str, side: i64) -> Value {
    Value::Instance(InstanceValue {
        class_name: name.to_string().into(),
        fields: InstanceFields::Map(std::collections::BTreeMap::from([(
            "side".to_string(),
            int(side),
        )])),
    })
}

#[test]
fn a_registered_display_renders_its_class_wherever_it_is_printed() {
    if !alone("a_registered_display_renders_its_class_wherever_it_is_printed") {
        return;
    }
    in_task(|| {
        for (name, thunk) in [
            ("Shape", display_shape as *const () as i64),
            ("Wrong", display_number as *const () as i64),
        ] {
            super::aura_direct_register_display(name.as_ptr(), name.len(), thunk);
        }
        assert_eq!(
            super::render_direct_display(&instance("Shape", 2)),
            "square of 2"
        );
        // A class without `Display` keeps its plain form, and a list shows
        // each element by its own.
        let plain = instance("Other", 4);
        assert_eq!(super::render_direct_display(&plain), plain.render());
        let shapes = boxed_value(list(Type::named("Shape"), vec![instance("Shape", 5)]));
        assert_eq!(super::render_direct_value(shapes), "[square of 5]");
        unsafe { super::aura_direct_release_value(shapes) };
    });
    let message = trap(|| {
        super::render_direct_display(&instance("Wrong", 1));
    });
    assert!(
        message.contains("`Display.display` returned") && message.contains("instead of `str`"),
        "{message}"
    );
}

#[test]
fn tuples_compare_by_their_first_different_element() {
    let pair = |left: i64, right: &str| {
        Value::Tuple(TupleValue {
            element_types: vec![Type::named("int64"), Type::named("str")].into(),
            elements: vec![int(left), text(right)],
        })
    };
    let holds = |left: &Value, right: &Value, op| {
        compare_value_refs(left, right, op).expect("the tuples compare") == Value::Bool(true)
    };
    for (left, right, order) in [
        (pair(1, "b"), pair(2, "a"), std::cmp::Ordering::Less),
        (pair(1, "b"), pair(1, "a"), std::cmp::Ordering::Greater),
        (pair(1, "a"), pair(1, "a"), std::cmp::Ordering::Equal),
    ] {
        assert_eq!(holds(&left, &right, BinaryOp::Less), order.is_lt());
        assert_eq!(holds(&left, &right, BinaryOp::LessEq), order.is_le());
        assert_eq!(holds(&left, &right, BinaryOp::Greater), order.is_gt());
        assert_eq!(holds(&left, &right, BinaryOp::GreaterEq), order.is_ge());
    }
    let nothing = Value::Tuple(TupleValue {
        element_types: vec![Type::Unit].into(),
        elements: vec![Value::Unit],
    });
    let flag = Value::Tuple(TupleValue {
        element_types: vec![Type::named("bool")].into(),
        elements: vec![Value::Bool(true)],
    });
    let error = compare_value_refs(&nothing, &flag, BinaryOp::Less).expect_err("no order");
    assert!(
        error.message.contains("unsupported comparison"),
        "{error:?}"
    );
}

#[test]
fn a_snapshot_of_a_list_keeps_its_elements_when_the_list_changes() {
    use super::{aura_direct_vec_push_scalar, aura_direct_vec_snapshot};
    in_task(|| {
        let numbers = boxed_value(list(Type::named("int64"), (0..5).map(int).collect()));
        let whole = aura_direct_vec_snapshot(numbers, 0, 0, 0, 0, 1, 1);
        let middle = aura_direct_vec_snapshot(numbers, 1, 1, -1, 1, 1, 1);
        aura_direct_vec_push_scalar(numbers, 9, DirectScalarKind::Int64 as i64);
        let expected = |values: &[i64]| {
            list(
                Type::named("int64"),
                values.iter().copied().map(int).collect(),
            )
        };
        unsafe {
            assert_eq!(take_value(whole), expected(&[0, 1, 2, 3, 4]));
            assert_eq!(take_value(middle), expected(&[1, 2, 3]));
            assert_eq!(take_value(numbers), expected(&[0, 1, 2, 3, 4, 9]));
        }
    });
}

#[test]
fn an_append_to_a_list_that_shares_its_storage_copies_it_first() {
    use super::aura_direct_vec_push_scalar;
    in_task(|| {
        let typed = |kind: IntegerKind, value: i128| {
            let typed = match u128::try_from(value) {
                Ok(value) if format!("{kind:?}").starts_with('U') => {
                    IntegerValue::from_typed_unsigned(value, kind)
                }
                _ => IntegerValue::from_typed_signed(value, kind),
            };
            Value::Int(typed.expect("in range"))
        };
        for (kind, name, first, bits, added) in [
            (
                DirectScalarKind::Bool,
                "bool",
                Value::Bool(false),
                1,
                Value::Bool(true),
            ),
            (
                DirectScalarKind::Float64,
                "float64",
                Value::Float(0.5),
                1.5f64.to_bits() as i64,
                Value::Float(1.5),
            ),
            (DirectScalarKind::Int64, "int64", int(1), -7, int(-7)),
            (
                DirectScalarKind::Int8,
                "int8",
                typed(IntegerKind::Int8, 1),
                -7,
                typed(IntegerKind::Int8, -7),
            ),
            (
                DirectScalarKind::Int16,
                "int16",
                typed(IntegerKind::Int16, 1),
                -700,
                typed(IntegerKind::Int16, -700),
            ),
            (
                DirectScalarKind::Int32,
                "int32",
                typed(IntegerKind::Int32, 1),
                -70_000,
                typed(IntegerKind::Int32, -70_000),
            ),
            (
                DirectScalarKind::Uint8,
                "uint8",
                typed(IntegerKind::Uint8, 1),
                200,
                typed(IntegerKind::Uint8, 200),
            ),
            (
                DirectScalarKind::Uint16,
                "uint16",
                typed(IntegerKind::Uint16, 1),
                60_000,
                typed(IntegerKind::Uint16, 60_000),
            ),
            (
                DirectScalarKind::Uint32,
                "uint32",
                typed(IntegerKind::Uint32, 1),
                4_000_000_000,
                typed(IntegerKind::Uint32, 4_000_000_000),
            ),
            (
                DirectScalarKind::Uint64,
                "uint64",
                typed(IntegerKind::Uint64, 1),
                -1,
                typed(IntegerKind::Uint64, i128::from(u64::MAX)),
            ),
        ] {
            let list = boxed_value(list(Type::named(name), vec![first.clone()]));
            let before = unsafe { value_ref(list) };
            aura_direct_vec_push_scalar(list, bits, kind as i64);
            let elements = |value: &Value| {
                let Value::Vec(vector) = value else {
                    panic!("a list");
                };
                (0..vector.elements.len())
                    .map(|at| vector.elements.at(at).into_owned())
                    .collect::<Vec<_>>()
            };
            assert_eq!(elements(&before), std::slice::from_ref(&first), "{name}");
            assert_eq!(
                elements(&unsafe { take_value(list) }),
                [first, added],
                "{name}"
            );
        }
    });
}

#[test]
fn a_trait_object_takes_the_active_member_of_a_union() {
    use super::aura_direct_trait_object_from;
    in_task(|| {
        let plain = boxed_value(text("a"));
        assert_eq!(aura_direct_trait_object_from(plain), plain);
        unsafe { super::aura_direct_release_value(plain) };

        let union_type = Type::normalize_union(
            vec![Type::named("float32"), Type::named("str")],
            "main",
            &Default::default(),
        )
        .expect("a union");
        let Type::Union(members) = &union_type else {
            panic!("a union");
        };
        for (name, payload) in [("float32", Value::Float(1.5)), ("str", text("b"))] {
            let active_member = members
                .members
                .iter()
                .position(|member| *member == Type::named(name))
                .expect("a member");
            let union = boxed_value(union_value(
                union_type.clone(),
                active_member,
                payload.clone(),
            ));
            match unsafe { take_value(aura_direct_trait_object_from(union)) } {
                // A float keeps the width its member has.
                Value::TraitObject(object) => {
                    assert_eq!(*object.held, Type::named("float32"));
                    assert_eq!(object.value, payload);
                }
                other => assert_eq!((name, other), ("str", payload)),
            }
        }
    });
}

#[test]
fn a_collection_takes_the_type_of_its_first_value() {
    let of = |value: Value| inferred_collection_type(&value).to_string();
    assert_eq!(of(text("a")), "str");
    assert_eq!(of(Value::Bool(true)), "bool");
    assert_eq!(of(Value::Float(1.0)), "float64");
    assert_eq!(of(Value::Duration(1)), "Duration");
    assert_eq!(of(list(Type::named("str"), vec![text("a")])), "list[str]");
    assert_eq!(
        of(Value::Tuple(TupleValue {
            element_types: vec![Type::named("int64"), Type::named("str")].into(),
            elements: vec![int(1), text("a")],
        })),
        "(int64, str)"
    );
    assert_eq!(
        of(Value::TraitObject(Box::new(TraitObjectValue {
            held: std::sync::Arc::new(Type::named("float32")),
            value: Value::Float(1.0),
        }))),
        "float32"
    );
    assert_eq!(of(instance("Shape", 1)), "Shape");
}

#[test]
fn foreign_types_keep_the_handle_and_union_they_name() {
    let scalar = DirectFfiType::scalar(FfiType::U64);
    assert_eq!(scalar.ffi_type, FfiType::U64);
    assert!(scalar.opaque_name.is_none() && scalar.union_type.is_none());
    let handle = DirectFfiType::opaque("Window");
    assert_eq!(handle.ffi_type, FfiType::OpaqueHandle);
    assert_eq!(handle.opaque_name.as_deref(), Some("Window"));
    let nullable = DirectFfiType::nullable("Window", Type::Unit);
    assert_eq!(nullable.ffi_type, FfiType::NullableOpaqueHandle);
    assert_eq!(nullable.opaque_name.as_deref(), Some("Window"));
    assert_eq!(nullable.union_type, Some(Type::Unit));
}

/// The loans of a list a loop misses move its elements into boxes, which
/// the next loans read in place. The lists here hold lists of text, which
/// no scalar or record form keeps.
#[test]
fn loans_that_miss_move_the_lists_on_their_path_into_boxes() {
    use super::aura_direct_element_path_promote;
    in_task(|| {
        let texts = |name: &str| list(Type::named("str"), vec![text(name), text("z")]);
        let row_type = Type::Named("list".into(), vec![Type::named("str")]);
        let rows = |name: &str| {
            Value::Vec(VecValue::new(
                row_type.clone(),
                ListElements::from(vec![texts(name), texts("b")]),
            ))
        };
        let grid = boxed_value(Value::Vec(VecValue::new(
            Type::Named("list".into(), vec![row_type.clone()]),
            ListElements::from(vec![rows("a"), rows("c")]),
        )));
        let before = unsafe { value_ref(grid) };
        let promote = |path: &str, selectors: &[i64]| {
            aura_direct_element_path_promote(
                grid,
                path.as_ptr(),
                path.len(),
                selectors.as_ptr(),
                selectors.len(),
                1,
                1,
                0,
            )
        };
        let boxes = |inner: Option<usize>| {
            let mut found = false;
            unsafe {
                value_mut(grid, |value| {
                    let Value::Vec(outer) = value else {
                        panic!("a list");
                    };
                    found = match inner {
                        None => matches!(outer.elements, ListElements::Boxes(_)),
                        Some(at) => match outer.elements.at(at).into_owned() {
                            Value::Vec(row) => matches!(row.elements, ListElements::Boxes(_)),
                            other => panic!("a list, not {other:?}"),
                        },
                    };
                })
            };
            found
        };
        assert!(!boxes(None));
        for _ in 0..8 {
            promote("[i].[i]", &[0, -1]);
        }
        assert!(boxes(None));
        // The path went on into the first row, and left the other alone.
        assert!(boxes(Some(0)));
        assert!(!boxes(Some(1)));
        // A text is never worth a box of its own.
        promote("[i].[i].[i]", &[1, 0, 1]);
        assert_eq!(unsafe { value_ref(grid) }, before);
        assert_eq!(
            unsafe { &*grid }.shared_lock.load(Ordering::Relaxed),
            std::ptr::null_mut()
        );
        unsafe { super::aura_direct_release_value(grid) };
    });
    let message = trap(|| {
        let empty = boxed_value(list(Type::named("str"), Vec::new()));
        aura_direct_element_path_promote(empty, "[i]".as_ptr(), 3, [0].as_ptr(), 1, 1, 1, 0);
    });
    assert!(message.contains("out of bounds"), "{message}");
}

unsafe extern "C-unwind" fn yield_two(_: *const i64, count: usize) -> *mut OpaqueValue {
    assert_eq!(count, 0);
    for value in [7, 8] {
        let more = super::direct_generator_yield(vec![int(value)], None).expect("it yields");
        if more == Value::Bool(false) {
            break;
        }
    }
    boxed_value(Value::Unit)
}

/// A generator starts from the function value of its body, which it holds
/// until the body ends or the generator is dropped.
#[test]
fn a_generator_runs_the_body_generated_code_starts_it_with() {
    in_task(|| {
        let signature = aura_core::type_descriptor::encode(&Type::Function {
            params: Vec::new(),
            return_type: Box::new(Type::Unit),
        });
        let start = || {
            let body = super::aura_direct_function_value(
                yield_two as *const () as i64,
                0,
                "body".as_ptr(),
                4,
                signature.as_ptr(),
                signature.len(),
                std::ptr::null(),
                0,
                1,
                1,
            );
            let body = unsafe { take_value(body) };
            let started = super::direct_generator_start(vec![body], None).expect("it starts");
            let Value::Generator(generator) = started else {
                panic!("a generator");
            };
            generator
        };
        let generator = start();
        for expected in [7, 8] {
            assert!(generator.resume().expect("it resumes"));
            assert_eq!(generator.take_item().expect("an item"), int(expected));
        }
        assert!(!generator.resume().expect("it ends"));
        // One that is closed at its first item, and one that never starts.
        let closed = start();
        assert!(closed.resume().expect("it resumes"));
        closed.close().expect("it closes");
        assert!(!closed.resume().expect("it has ended"));
        drop(start());
    });
}

#[test]
fn values_that_are_no_scalars_hash_by_what_they_hold() {
    use crate::collection_index::hash_value;
    let range = |end| {
        Value::Range(crate::runtime_value::RangeValue {
            start: 0,
            end,
            step: 1,
        })
    };
    let pair = |left: Value, right: Value| {
        Value::Tuple(TupleValue {
            element_types: vec![Type::Unit; 2].into(),
            elements: vec![left, right],
        })
    };
    for (value, other) in [
        (range(3), range(4)),
        (Value::Duration(3), Value::Duration(4)),
        (
            pair(range(3), Value::Duration(1)),
            pair(range(3), Value::Duration(2)),
        ),
        (
            list(Type::named("str"), vec![text("a")]),
            list(Type::named("str"), vec![text("b")]),
        ),
        (instance("Shape", 1), instance("Shape", 2)),
    ] {
        assert_eq!(hash_value(&value), hash_value(&value.clone()));
        assert_ne!(hash_value(&value), hash_value(&other), "{value:?}");
    }
}

#[test]
fn a_refill_moves_the_older_half_last_one_first() {
    in_task(|| {
        let ints = |values: &[i64]| {
            list(
                Type::named("int64"),
                values.iter().map(|value| int(*value)).collect(),
            )
        };
        let source = boxed_value(ints(&[1, 2, 3]));
        let destination = boxed_value(ints(&[9]));
        super::aura_direct_vec_refill(source, destination);
        // SAFETY: both boxes are this test's own.
        unsafe {
            assert_eq!(take_value(source), ints(&[3]));
            assert_eq!(take_value(destination), ints(&[9, 2, 1]));
        }
    });
}
