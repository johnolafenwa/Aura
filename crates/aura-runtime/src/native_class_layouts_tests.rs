//! Class instances in their typed layouts (typed-layout step 2e): the
//! layouts, the fields of one instance, and the helpers generated code and
//! the rest of the runtime reach them through.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::atomic::Ordering;

use aura_core::layout::{encode_descriptor, ClassDefinition, LayoutEnv};
use aura_core::types::Type;

use super::{register_class_layout, ClassLayout, ClassLayoutCell, TypedFields, FIRST_CLASS_ACCESS};
use crate::collection_index::hash_value;
use crate::integer::{IntegerKind, IntegerValue};
use crate::list_elements::ListElements;
use crate::native_runtime::{
    aura_direct_element_path_load, aura_direct_element_path_store, aura_direct_instance_copy_field,
    aura_direct_instance_end_inline, aura_direct_instance_get_field,
    aura_direct_instance_lend_inline, aura_direct_instance_new_typed,
    aura_direct_instance_new_typed_boxes, aura_direct_instance_put_field,
    aura_direct_instance_read_plain, aura_direct_instance_restore_field,
    aura_direct_instance_set_field, aura_direct_instance_set_field_owned,
    aura_direct_instance_take_field, aura_direct_register_class_layouts,
    aura_direct_register_plain_layouts, aura_direct_release_value, aura_direct_retain_value,
    aura_direct_vec_field_order, aura_direct_vec_push_in_place, boxed_value, list_view_of,
    register_plain_layout, share_direct_value, value_mut, value_ref,
    with_direct_task_runtime_scope, with_task_runtime_error_capture, DirectPlainLayoutEntry,
    ElementBox, FieldRead, OpaqueValue, UNREGISTERED_PLAIN_ACCESS,
};
use crate::runtime_value::{
    run_lightweight_root_task, InstanceFields, InstanceValue, TupleValue, Value, VecValue,
};

/// The class codes these tests register under, far above the codes the
/// code generator gives classes.
pub(crate) const FIRST_TEST_ACCESS: u32 = FIRST_CLASS_ACCESS + 0x1000_0000;

pub(super) fn int64(value: i64) -> Value {
    Value::Int(IntegerValue::from_i64(value))
}

fn int32(value: i64) -> Value {
    Value::Int(
        IntegerValue::from_typed_signed(i128::from(value), IntegerKind::Int32)
            .expect("the value fits int32"),
    )
}

pub(super) fn ints(values: &[i64]) -> Value {
    Value::Vec(VecValue {
        element_type: crate::runtime_value::SharedType::from(Type::named("int64")),
        elements: ListElements::from(values.iter().map(|value| int64(*value)).collect::<Vec<_>>()),
        str_view: Default::default(),
    })
}

pub(crate) fn text(value: &str) -> Value {
    Value::String(value.to_string().into())
}

/// `Book` (with `prefix`) holds a title, a nested `Meta`, a tuple, a list,
/// and scalars, so its block has boxes, a class held inline, and padding.
fn book_env(prefix: &str) -> LayoutEnv {
    let meta = format!("{prefix}Meta");
    let class = |fields: Vec<(&str, Type)>| ClassDefinition {
        type_params: Vec::new(),
        fields: fields
            .into_iter()
            .map(|(name, ty)| (name.to_string(), ty))
            .collect(),
    };
    LayoutEnv {
        classes: [
            (
                format!("{prefix}Book"),
                class(vec![
                    ("title", Type::named("str")),
                    ("meta", Type::named(&meta)),
                    (
                        "pos",
                        Type::Tuple(vec![Type::named("int64"), Type::named("int64")]),
                    ),
                    (
                        "items",
                        Type::Named("list".to_string(), vec![Type::named("int64")]),
                    ),
                    ("small", Type::named("int32")),
                    ("ratio", Type::named("float32")),
                    ("flag", Type::named("bool")),
                ]),
            ),
            (
                meta,
                class(vec![
                    ("name", Type::named("str")),
                    ("count", Type::named("int64")),
                ]),
            ),
        ]
        .into(),
        enums: Default::default(),
    }
}

fn descriptor(prefix: &str, class: &str) -> &'static str {
    Box::leak(
        encode_descriptor(&Type::named(format!("{prefix}{class}")), &book_env(prefix))
            .expect("a layout")
            .into_boxed_str(),
    )
}

fn layout(prefix: &str, access: u32) -> &'static ClassLayout {
    register_class_layout(descriptor(prefix, "Book"), access).expect("the class is laid out")
}

fn meta(prefix: &str, name: &str, count: i64) -> Value {
    Value::Instance(InstanceValue {
        class_name: crate::runtime_value::RuntimeName::from(format!("{prefix}Meta")),
        fields: BTreeMap::from([
            ("name".to_string(), text(name)),
            ("count".to_string(), int64(count)),
        ])
        .into(),
    })
}

fn book_fields(prefix: &str) -> BTreeMap<String, Value> {
    BTreeMap::from([
        ("title".to_string(), text("t")),
        ("meta".to_string(), meta(prefix, "m", 1)),
        (
            "pos".to_string(),
            Value::Tuple(TupleValue {
                element_types: vec![Type::named("int64"), Type::named("int64")].into(),
                elements: vec![int64(3), int64(4)],
            }),
        ),
        ("items".to_string(), ints(&[1, 2])),
        ("small".to_string(), int32(7)),
        ("ratio".to_string(), Value::Float(0.5)),
        ("flag".to_string(), Value::Bool(true)),
    ])
}

pub(crate) fn typed_book(prefix: &str, access: u32) -> TypedFields {
    TypedFields::from_map(layout(prefix, access), book_fields(prefix)).expect("every field fits")
}

pub(super) fn instance(class_name: &str, fields: InstanceFields) -> Value {
    Value::Instance(InstanceValue {
        class_name: crate::runtime_value::RuntimeName::from(class_name.to_string()),
        fields,
    })
}

/// The message of the runtime error `work` stops with.
pub(super) fn runtime_failure(work: impl FnOnce() + Send + 'static) -> String {
    run_lightweight_root_task(move || {
        with_direct_task_runtime_scope(|| {
            Ok(with_task_runtime_error_capture(|| {
                work();
                Value::Unit
            }))
        })
    })
    .expect_err("the call should stop the program")
    .message
}

/// Runs `work` in a task, as generated code runs.
pub(crate) fn in_task(work: impl FnOnce() + Send + 'static) {
    run_lightweight_root_task(move || {
        with_direct_task_runtime_scope(|| {
            work();
            Ok(Value::Unit)
        })
    })
    .expect("the work runs");
}

#[test]
fn classes_register_once_under_one_code() {
    let first = layout("RegisterOnce", FIRST_TEST_ACCESS);
    assert_eq!(first.access(), FIRST_TEST_ACCESS);
    assert_eq!(first.class_name(), "RegisterOnceBook");
    assert!(format!("{first:?}").contains("RegisterOnceBook"));
    assert!(std::ptr::eq(
        first,
        layout("RegisterOnce", FIRST_TEST_ACCESS)
    ));
    let elsewhere =
        register_class_layout(descriptor("RegisterOnce", "Book"), FIRST_TEST_ACCESS + 1)
            .expect_err("one layout has one code");
    assert!(
        elsewhere.contains("registered under access code"),
        "{elsewhere}"
    );
    let taken = register_class_layout(descriptor("RegisterOnce", "Meta"), FIRST_TEST_ACCESS)
        .expect_err("one code names one layout");
    assert!(taken.contains("names another layout"), "{taken}");
    for code in [FIRST_CLASS_ACCESS - 1, UNREGISTERED_PLAIN_ACCESS] {
        let refused = register_class_layout(descriptor("RegisterOnce", "Meta"), code)
            .expect_err("not a class code");
        assert!(
            refused.contains("is not a class layout access code"),
            "{refused}"
        );
    }
    // Plain layouts never take class codes.
    let pair = encode_descriptor(
        &Type::Tuple(vec![Type::named("int64"), Type::named("int64")]),
        &LayoutEnv::default(),
    )
    .expect("a layout");
    let Err(plain) = register_plain_layout(&pair, Some(FIRST_CLASS_ACCESS)) else {
        panic!("a class code");
    };
    assert!(
        plain.contains("is not a plain layout access code"),
        "{plain}"
    );
}

#[test]
fn a_block_of_scalars_and_boxes_drops_by_releasing_its_boxes() {
    // `Book` holds boxes, a nested class, a tuple, and scalars: dropping
    // it only releases boxes.
    let book = layout("DropBoxes", FIRST_TEST_ACCESS + 0x200);
    assert!(book.drops_boxes_only);
    let fields = typed_book("DropBoxes", FIRST_TEST_ACCESS + 0x200);
    let title = fields
        .data()
        .wrapping_add(book.field("title").expect("a field").offset);
    // SAFETY: the slot holds the title's box, which the block owns.
    let boxed = unsafe { (*title.cast::<Option<ElementBox>>()).as_ref() }
        .map(ElementBox::as_ptr)
        .expect("a title box");
    // SAFETY: the box is live; this keeps it past the drop.
    unsafe { crate::native_runtime::retain_untracked_value(boxed) };
    drop(fields);
    // SAFETY: the reference taken above keeps the box live.
    let header = unsafe { &*boxed };
    assert_eq!(header.ref_count.load(Ordering::Relaxed), 1);
    assert_eq!(unsafe { value_ref(boxed) }, text("t"));
    // SAFETY: the last reference.
    unsafe { crate::native_runtime::release_untracked_value(boxed) };

    // A field with variants drops by its layout.
    let env = LayoutEnv {
        classes: [(
            "DropTagged".to_string(),
            ClassDefinition {
                type_params: Vec::new(),
                fields: vec![(
                    "maybe".to_string(),
                    Type::normalize_union(
                        vec![Type::named("str"), Type::Unit],
                        "main",
                        &Default::default(),
                    )
                    .expect("a valid union"),
                )],
            },
        )]
        .into(),
        enums: Default::default(),
    };
    let descriptor = encode_descriptor(&Type::named("DropTagged"), &env).expect("a layout");
    let tagged = register_class_layout(
        Box::leak(descriptor.into_boxed_str()),
        FIRST_TEST_ACCESS + 0x201,
    )
    .expect("the class is laid out");
    assert!(!tagged.drops_boxes_only);
    // With its field moved out, as generated code builds it.
    drop(TypedFields::new(tagged));
}

#[test]
fn a_new_typed_instance_has_the_shape_of_its_class_tag() {
    in_task(|| {
        let prefix = "Tagged";
        let layout = layout(prefix, FIRST_TEST_ACCESS + 0x210);
        let cell: &'static ClassLayoutCell = Box::leak(Box::default());
        cell.access.store(layout.access(), Ordering::Release);
        cell.layout
            .store(std::ptr::from_ref(layout).cast_mut(), Ordering::Release);
        let built = unsafe { aura_direct_instance_new_typed(cell) };
        // The tag generated code names the class with, through its cell.
        let descriptor = crate::native_runtime::canonical_runtime_type_name(&Type::named(format!(
            "{prefix}Book"
        )));
        let tag_cell: &'static std::sync::atomic::AtomicPtr<std::ffi::c_void> =
            Box::leak(Box::default());
        let tag = crate::native_runtime::celled_runtime_type_tag(tag_cell, descriptor.as_bytes());
        let header = unsafe { &*built };
        assert!(std::ptr::eq(
            header.shape_tag.load(Ordering::Relaxed),
            std::ptr::from_ref(tag)
        ));
        assert_eq!(
            unsafe { crate::native_runtime::explicit_runtime_type_name(built) },
            Some(descriptor)
        );
        unsafe { aura_direct_release_value(built) };
    });
}

#[test]
fn a_typed_instance_box_is_the_box_the_general_path_makes() {
    use crate::native_runtime::{boxed_typed_instance, OpaqueValue};
    in_task(|| {
        let layout = layout("Placed", FIRST_TEST_ACCESS + 0x2f0);
        let linked = || {
            crate::native_runtime::with_direct_task_runtime_state(|state| {
                state.owned_values().entries()
            })
        };
        let made = boxed_typed_instance(layout);
        // The old way: a box of the instance, then the class's tag.
        let general = boxed_value(Value::Instance(InstanceValue {
            class_name: layout.runtime_name(),
            fields: InstanceFields::Typed(TypedFields::new(layout)),
        }));
        let tag = layout.type_tag();
        unsafe { *(*general).runtime_type_name.get() = Some(tag.name.clone()) };
        unsafe { &*general }
            .shape_tag
            .store(std::ptr::from_ref(tag).cast_mut(), Ordering::Relaxed);
        let header = |boxed: *mut OpaqueValue| {
            let h = unsafe { &*boxed };
            let data = match unsafe { &*h.value.get() } {
                Value::Instance(InstanceValue {
                    fields: InstanceFields::Typed(typed),
                    ..
                }) => typed.data() as usize,
                other => panic!("expected a typed instance, found {other:?}"),
            };
            // Each block lies apart, and the view shows its own.
            assert_eq!(h.list_elements.get(), data);
            (
                h.list_len.get(),
                h.list_access.load(Ordering::Relaxed),
                h.list_capacity.load(Ordering::Relaxed),
                h.array_holders.get(),
                h.ref_count.load(Ordering::Relaxed),
                h.shape_tag.load(Ordering::Relaxed),
                h.shared_lock.load(Ordering::Relaxed).is_null(),
                h.owner.get().is_null(),
                unsafe { &*h.runtime_type_name.get() }
                    .as_ref()
                    .map(|name| name.as_bytes().to_vec()),
            )
        };
        assert_eq!(header(made), header(general));
        assert_eq!(header(made).1, layout.access());
        // Every field is moved out, so the values are compared by class.
        let class = |boxed: *mut OpaqueValue| match unsafe { &*(*boxed).value.get() } {
            Value::Instance(instance) => (
                instance.class_name.as_bytes().to_vec(),
                instance.fields.typed().map(|typed| typed.layout().access()),
            ),
            other => panic!("expected an instance, found {other:?}"),
        };
        assert_eq!(class(made), class(general));
        assert!(linked().contains(&(made as usize, 1)));
        unsafe { aura_direct_release_value(made) };
        unsafe { aura_direct_release_value(general) };
        assert!(linked().is_empty());
    });
}

#[test]
fn only_classes_of_one_concrete_type_keep_their_fields_in_place() {
    let env = LayoutEnv {
        classes: [
            (
                "PlaceGeneric".to_string(),
                ClassDefinition {
                    type_params: vec!["T".to_string()],
                    fields: vec![("value".to_string(), Type::named("T"))],
                },
            ),
            (
                "PlaceNode".to_string(),
                ClassDefinition {
                    type_params: Vec::new(),
                    fields: vec![(
                        "next".to_string(),
                        Type::normalize_union(
                            vec![Type::named("PlaceNode"), Type::Unit],
                            "main",
                            &Default::default(),
                        )
                        .expect("a valid union"),
                    )],
                },
            ),
        ]
        .into(),
        enums: Default::default(),
    };
    let cases = [
        (
            Type::Named(
                "PlaceGeneric".to_string(),
                vec![Type::TypeParam("T".to_string())],
            ),
            "not a class laid out in place",
        ),
        (Type::named("PlaceNode"), "recursive class"),
        (Type::named("int64"), "is not a class"),
    ];
    for (index, (ty, expected)) in cases.into_iter().enumerate() {
        let descriptor = encode_descriptor(&ty, &env).expect("a layout");
        let refused = register_class_layout(&descriptor, FIRST_TEST_ACCESS + 0x100 + index as u32)
            .expect_err("kept in a map");
        assert!(refused.contains(expected), "{refused}");
    }
}

#[test]
fn cells_hold_the_layout_once_registered() {
    let cell: &'static ClassLayoutCell = Box::leak(Box::default());
    let unregistered = unsafe { super::registered_class_layout(cell) }.expect_err("empty");
    assert!(
        unregistered.contains("before it was registered"),
        "{unregistered}"
    );
    let null = unsafe { super::registered_class_layout(std::ptr::null()) }.expect_err("null");
    assert!(null.contains("null layout cell"), "{null}");
    let null = unsafe { super::celled_class_layout(std::ptr::null(), b"", FIRST_TEST_ACCESS) }
        .expect_err("null");
    assert!(null.contains("null layout cell"), "{null}");
    let not_text = unsafe { super::celled_class_layout(cell, &[0xff], FIRST_TEST_ACCESS + 2) }
        .expect_err("not UTF-8");
    assert!(not_text.contains("not UTF-8"), "{not_text}");
    let descriptor = descriptor("Celled", "Book");
    let entry = DirectPlainLayoutEntry {
        cell: std::ptr::from_ref(cell).cast(),
        descriptor: descriptor.as_ptr(),
        len: descriptor.len(),
        access: u64::from(FIRST_TEST_ACCESS + 3),
    };
    // A class code in the plain layout table is refused: classes register
    // through a table of their own.
    let cell_address = std::ptr::from_ref(cell) as usize;
    let text = descriptor;
    let refused = runtime_failure(move || {
        let entry = DirectPlainLayoutEntry {
            cell: cell_address as *const _,
            descriptor: text.as_ptr(),
            len: text.len(),
            access: u64::from(FIRST_TEST_ACCESS + 3),
        };
        unsafe { aura_direct_register_plain_layouts(&entry, 1) };
    });
    assert!(refused.contains("invalid plain layout"), "{refused}");
    unsafe { aura_direct_register_class_layouts(&entry, 1) };
    let registered = unsafe { super::registered_class_layout(cell) }.expect("filled");
    assert_eq!(registered.access(), FIRST_TEST_ACCESS + 3);
    assert_eq!(cell.access.load(Ordering::Acquire), FIRST_TEST_ACCESS + 3);
    // A filled cell is read without the descriptor.
    let again = unsafe { super::celled_class_layout(cell, b"", 0) }.expect("filled");
    assert!(std::ptr::eq(registered, again));
    let failure = runtime_failure(move || {
        let entry = DirectPlainLayoutEntry {
            cell: Box::leak(Box::new(ClassLayoutCell::new())) as *const ClassLayoutCell as *const _,
            descriptor: b"?".as_ptr(),
            len: 1,
            access: u64::from(FIRST_TEST_ACCESS + 4),
        };
        unsafe { aura_direct_register_class_layouts(&entry, 1) };
    });
    assert!(failure.contains("invalid class layout"), "{failure}");
}

#[test]
fn typed_fields_read_as_their_map_reads() {
    let prefix = "Reads";
    let typed = typed_book(prefix, FIRST_TEST_ACCESS + 10);
    let map = book_fields(prefix);
    assert_eq!(typed.len(), map.len());
    assert!(!typed.is_empty());
    assert!(typed.contains_key("meta") && !typed.contains_key("missing"));
    assert_eq!(
        typed.keys().collect::<Vec<_>>(),
        map.keys().map(String::as_str).collect::<Vec<_>>()
    );
    assert_eq!(
        typed
            .iter()
            .map(|(name, value)| (name.to_string(), value.into_owned()))
            .collect::<Vec<_>>(),
        map.clone().into_iter().collect::<Vec<_>>()
    );
    assert_eq!(
        typed.iter().next_back().map(|(name, _)| name),
        Some("title")
    );
    // A box lends its value; an inline field is read out of the block.
    assert!(
        matches!(typed.get("title"), Some(FieldRead::Borrowed(Value::String(title))) if title == "t")
    );
    assert!(matches!(typed.get("small"), Some(FieldRead::Owned(_))));
    assert_eq!(typed.get("missing"), None);
    assert_eq!(
        typed.get("meta").map(FieldRead::into_owned),
        Some(meta(prefix, "m", 1))
    );
    assert_eq!(format!("{typed:?}"), format!("{map:?}"));

    // Equal to its map form, with the same hash and the same rendering.
    let name = format!("{prefix}Book");
    let typed_value = instance(&name, InstanceFields::Typed(typed.clone()));
    let map_value = instance(&name, map.clone().into());
    assert_eq!(typed_value, map_value);
    assert_eq!(hash_value(&typed_value), hash_value(&map_value));
    assert_eq!(typed_value.render(), map_value.render());
    let InstanceFields::Typed(copy) = InstanceFields::Typed(typed.clone()) else {
        unreachable!();
    };
    assert_eq!(copy.into_map(), map);

    // A map that does not fit comes back.
    let mut wrong = book_fields(prefix);
    wrong.insert("small".to_string(), text("seven"));
    let back = TypedFields::from_map(layout(prefix, FIRST_TEST_ACCESS + 10), wrong.clone())
        .expect_err("a str is not an int32");
    assert_eq!(back, wrong);
    let mut short = book_fields(prefix);
    short.remove("flag");
    assert!(TypedFields::from_map(layout(prefix, FIRST_TEST_ACCESS + 10), short).is_err());
}

#[test]
fn typed_fields_change_where_they_lie() {
    let prefix = "Writes";
    let mut typed = typed_book(prefix, FIRST_TEST_ACCESS + 20);
    typed.insert("small", int32(9)).expect("an int32 fits");
    typed.insert("title", text("u")).expect("a str fits");
    assert_eq!(
        typed.get("small").map(FieldRead::into_owned),
        Some(int32(9))
    );
    assert_eq!(
        typed.get("title").map(FieldRead::into_owned),
        Some(text("u"))
    );
    let refused = typed
        .insert("small", text("x"))
        .expect_err("a str is not an int32");
    assert!(refused.contains("does not fit"), "{refused}");
    let missing = typed
        .insert("missing", int64(1))
        .expect_err("no such field");
    assert!(missing.contains("has no field `missing`"), "{missing}");
    assert!(typed.with_field_mut("missing", |_| ()).is_err());

    // A box changes in place; an inline field is moved out for the edit and
    // written back.
    typed
        .with_field_mut("items", |items| {
            let Value::Vec(items) = items else {
                panic!("a list");
            };
            items.elements.push(int64(3));
        })
        .expect("a field");
    assert_eq!(
        typed.get("items").map(FieldRead::into_owned),
        Some(ints(&[1, 2, 3]))
    );
    typed
        .with_field_mut("meta", |meta| {
            let Value::Instance(meta) = meta else {
                panic!("an instance");
            };
            meta.fields
                .insert("count", int64(5))
                .expect("a map takes any value");
        })
        .expect("a field");
    assert_eq!(
        typed.get("meta").map(FieldRead::into_owned),
        Some(meta(prefix, "m", 5))
    );
    // An edit that moves the value out leaves the field zeroed.
    typed
        .with_field_mut("small", |small| std::mem::replace(small, Value::Unit))
        .expect("a field");
    assert_eq!(
        typed.get("small").map(FieldRead::into_owned),
        Some(int32(0))
    );

    // Paths reach through classes and tuples held inline.
    assert_eq!(typed.take_path(&["meta", "count"]), Some(Some(int64(5))));
    assert_eq!(
        typed.get("meta").map(FieldRead::into_owned),
        Some(meta(prefix, "m", 0))
    );
    typed
        .set_path(&["pos", "1"], int64(8))
        .expect("inside")
        .expect("fits");
    assert_eq!(typed.take_path(&["pos", "1"]), Some(Some(int64(8))));
    assert!(typed
        .set_path(&["meta", "name"], text("n"))
        .expect("inside")
        .is_ok());
    // A value moved out of a class held inline goes back in without a read
    // of the class around it, which has no name meanwhile.
    let name = ["meta", "name"];
    assert_eq!(typed.exchange_path(&name, None), Ok(Ok(text("n"))));
    assert_eq!(
        typed.exchange_path(&name, Some(text("o"))),
        Ok(Ok(Value::Unit))
    );
    let whole = typed.exchange_path(&["meta"], None);
    assert_eq!(whole, Ok(Ok(meta(prefix, "o", 0))));
    assert_eq!(
        typed.exchange_path(&["meta"], Some(meta(prefix, "n", 0))),
        Ok(Ok(Value::Unit))
    );
    assert!(typed
        .exchange_path(&["meta"], Some(int64(1)))
        .expect("inside")
        .is_err());
    // A box stays in its slot.
    assert_eq!(typed.exchange_path(&["title"], None), Ok(Ok(text("u"))));
    assert!(typed.contains_key("title"));
    assert_eq!(
        typed.exchange_path(&["title"], Some(text("u"))),
        Ok(Ok(Value::Unit))
    );
    assert_eq!(
        typed.exchange_path(&["items", "0"], Some(int64(1))),
        Err(Some(int64(1)))
    );

    // A path that goes on inside a box leaves the block.
    assert_eq!(typed.take_path(&["items", "0"]), None);
    assert_eq!(typed.set_path(&["items", "0"], int64(1)), Err(int64(1)));
    assert_eq!(typed.take_path(&["missing"]), None);

    // A moved-out box reads as missing, and a write fills it again.
    assert_eq!(typed.remove("title"), Some(text("u")));
    assert_eq!(typed.remove("title"), None);
    assert!(!typed.contains_key("title"));
    assert_eq!(typed.len(), 6);
    assert!(typed.iter().all(|(name, _)| name != "title"));
    let moved = typed
        .with_field_mut("title", |_| ())
        .expect_err("moved out");
    assert!(moved.contains("used after it moved out"), "{moved}");
    assert_eq!(typed.take_path(&["title"]), Some(None));
    let moved = typed
        .exchange_path(&["title"], None)
        .expect("inside")
        .expect_err("moved out");
    assert!(moved.contains("used after it moved out"), "{moved}");
    assert_eq!(typed.remove("missing"), None);
    let copy = typed.clone();
    assert!(!copy.contains_key("title"));
    assert!(!copy.into_map().contains_key("title"));
    typed.insert("title", text("v")).expect("fills the slot");
    assert_eq!(
        typed.get("title").map(FieldRead::into_owned),
        Some(text("v"))
    );

    // Every field moved out leaves nothing to drop.
    let mut empty = TypedFields::new(typed.layout());
    for name in ["title", "items"] {
        assert_eq!(empty.remove(name), None);
    }
    assert_eq!(empty.len(), 5);
    assert_eq!(
        empty.get("small").map(FieldRead::into_owned),
        Some(int32(0))
    );
}

#[test]
fn a_typed_instance_box_shows_its_block_while_confined() {
    let prefix = "Views";
    let typed = typed_book(prefix, FIRST_TEST_ACCESS + 30);
    let data = typed.data() as usize;
    let value = instance(&format!("{prefix}Book"), InstanceFields::Typed(typed));
    assert_eq!(
        list_view_of(&value),
        (FIRST_TEST_ACCESS + 30, data, 0, 0, 0)
    );
    let boxed = boxed_value(value);
    let header = unsafe { &*boxed };
    assert_eq!(
        header.list_access.load(Ordering::Relaxed),
        FIRST_TEST_ACCESS + 30
    );
    assert_eq!(header.list_elements.get(), data);
    // A change through the instance refreshes its field boxes' views too.
    unsafe {
        value_mut(boxed, |value| {
            let Value::Instance(book) = value else {
                panic!("an instance");
            };
            book.fields
                .insert("items", ints(&[1, 2, 3, 4]))
                .expect("a list fits");
        })
    };
    let Value::Instance(book) = (unsafe { &*header.value.get() }) else {
        panic!("an instance");
    };
    let items = book
        .fields
        .typed()
        .expect("typed")
        .get("items")
        .expect("present");
    let FieldRead::Borrowed(items) = items else {
        panic!("a box lends its value");
    };
    assert_eq!(*items, ints(&[1, 2, 3, 4]));
    // A map instance shows no view, and neither does a shared box.
    let map_value = instance("ViewsMap", book_fields(prefix).into());
    assert_eq!(list_view_of(&map_value).0, 0);
    unsafe { share_direct_value(boxed) };
    assert_eq!(header.list_access.load(Ordering::Relaxed), 0);
}

#[test]
fn generated_code_builds_and_writes_typed_instances() {
    in_task(|| {
        let prefix = "Built";
        let layout = layout(prefix, FIRST_TEST_ACCESS + 40);
        let cell: &'static ClassLayoutCell = Box::leak(Box::default());
        cell.access.store(layout.access(), Ordering::Release);
        cell.layout
            .store(std::ptr::from_ref(layout).cast_mut(), Ordering::Release);
        let built = unsafe { aura_direct_instance_new_typed(cell) };
        // Every instance names its class with the layout's own text, which
        // lives as long as the program, so building one copies no name.
        let other = unsafe { aura_direct_instance_new_typed(cell) };
        let (Value::Instance(first), Value::Instance(second)) =
            (unsafe { value_ref(built) }, unsafe { value_ref(other) })
        else {
            panic!("instances");
        };
        assert_eq!(first.class_name.as_str(), layout.class_name());
        assert!(first.class_name.is_same(&second.class_name));
        unsafe { aura_direct_release_value(other) };
        let header = unsafe { &*built };
        let block = header.list_elements.get();
        let slot = |name: &str| {
            let field = layout.field(name).expect("a field");
            (block + field.offset) as *mut Option<ElementBox>
        };
        // A box with one reference is adopted as it is.
        let title = boxed_value(text("t"));
        unsafe { aura_direct_instance_put_field(slot("title"), title) };
        assert_eq!(
            unsafe { (*slot("title")).as_ref() }.map(ElementBox::as_ptr),
            Some(title)
        );
        // A box another reference holds is copied, and the reference kept.
        let items = boxed_value(ints(&[1]));
        unsafe { aura_direct_retain_value(items) };
        unsafe { aura_direct_instance_put_field(slot("items"), items) };
        let held = unsafe { (*slot("items")).as_ref() }.map(ElementBox::as_ptr);
        assert_ne!(held, Some(items));
        assert_eq!(unsafe { value_ref(items) }, ints(&[1]));
        unsafe { aura_direct_release_value(items) };
        // A new box replaces the one the slot held.
        let replaced = boxed_value(ints(&[2]));
        unsafe { aura_direct_instance_put_field(slot("items"), replaced) };
        let Value::Instance(book) = (unsafe { value_ref(built) }) else {
            panic!("an instance");
        };
        assert_eq!(
            book.fields.get("items").map(FieldRead::into_owned),
            Some(ints(&[2]))
        );
        assert_eq!(
            book.fields.get("title").map(FieldRead::into_owned),
            Some(text("t"))
        );

        // Restoring the box a lend left alone keeps it; a shared one is
        // copied for the field; another box is adopted.
        let lent = unsafe { (*slot("items")).as_ref() }
            .map(ElementBox::as_ptr)
            .unwrap();
        unsafe { aura_direct_instance_restore_field(slot("items"), lent) };
        assert_eq!(
            unsafe { (*slot("items")).as_ref() }.map(ElementBox::as_ptr),
            Some(lent)
        );
        unsafe { aura_direct_retain_value(lent) };
        unsafe { aura_direct_instance_restore_field(slot("items"), lent) };
        assert_ne!(
            unsafe { (*slot("items")).as_ref() }.map(ElementBox::as_ptr),
            Some(lent)
        );
        unsafe { aura_direct_release_value(lent) };
        let other = boxed_value(ints(&[3]));
        unsafe { aura_direct_instance_restore_field(slot("items"), other) };
        assert_eq!(
            unsafe { (*slot("items")).as_ref() }.map(ElementBox::as_ptr),
            Some(other)
        );
        // A read of a handle field copies the value out of the field box.
        let copied = aura_direct_instance_copy_field(other);
        assert_ne!(copied, other);
        assert_eq!(unsafe { value_ref(copied) }, ints(&[3]));
        assert_eq!(unsafe { value_ref(other) }, ints(&[3]));
        unsafe { aura_direct_release_value(copied) };
        unsafe { aura_direct_release_value(built) };
    });
    let failure = runtime_failure(|| {
        let mut slot = None;
        unsafe { aura_direct_instance_put_field(&mut slot, std::ptr::null_mut()) };
    });
    assert!(failure.contains("null field value"), "{failure}");
    let failure = runtime_failure(|| {
        let mut slot = None;
        unsafe { aura_direct_instance_restore_field(&mut slot, std::ptr::null_mut()) };
    });
    assert!(failure.contains("null field value"), "{failure}");
    let failure = runtime_failure(|| {
        let cell: &'static ClassLayoutCell = Box::leak(Box::default());
        unsafe { aura_direct_instance_new_typed(cell) };
    });
    assert!(failure.contains("before it was registered"), "{failure}");
}

#[test]
fn generated_code_builds_typed_instances_with_their_field_boxes_in_one_call() {
    in_task(|| {
        let prefix = "BuiltBoxes";
        let layout = layout(prefix, FIRST_TEST_ACCESS + 93);
        let cell = cell_of(layout);
        let offset = |name: &str| layout.field(name).expect("a field").offset as u64;
        // A box with one reference is adopted as it is; a box another
        // reference holds is copied, and that reference kept, as
        // `aura_direct_instance_put_field` puts them.
        let title = boxed_value(text("t"));
        let items = boxed_value(ints(&[1]));
        unsafe { aura_direct_retain_value(items) };
        let fields = [offset("items"), items as u64, offset("title"), title as u64];
        let built = unsafe { aura_direct_instance_new_typed_boxes(cell, fields.as_ptr(), 2) };
        let header = unsafe { &*built };
        assert_eq!(header.list_access.load(Ordering::Relaxed), layout.access());
        let block = header.list_elements.get();
        let slot = |name: &str| {
            let field = layout.field(name).expect("a field");
            (block + field.offset) as *mut Option<ElementBox>
        };
        assert_eq!(
            unsafe { (*slot("title")).as_ref() }.map(ElementBox::as_ptr),
            Some(title)
        );
        let held = unsafe { (*slot("items")).as_ref() }.map(ElementBox::as_ptr);
        assert!(held.is_some_and(|held| held != items));
        assert_eq!(header.ref_count.load(Ordering::Relaxed), 1);
        assert_eq!(field_of(built, "title"), text("t"));
        assert_eq!(field_of(built, "items"), ints(&[1]));
        assert_eq!(unsafe { value_ref(items) }, ints(&[1]));
        // Scalar fields are zero until generated code stores them.
        assert_eq!(field_of(built, "small"), int32(0));
        unsafe { aura_direct_release_value(items) };
        unsafe { aura_direct_release_value(built) };
        // With no boxes it is a new instance with every field moved out.
        let bare = unsafe { aura_direct_instance_new_typed_boxes(cell, std::ptr::null(), 0) };
        assert_eq!(field_of(bare, "small"), int32(0));
        unsafe { aura_direct_release_value(bare) };
    });
    let failure = runtime_failure(|| {
        let layout = layout("BuiltBoxes", FIRST_TEST_ACCESS + 93);
        let fields = [layout.field("title").expect("a title").offset as u64, 0];
        unsafe { aura_direct_instance_new_typed_boxes(cell_of(layout), fields.as_ptr(), 1) };
    });
    assert!(failure.contains("null field value"), "{failure}");
    let failure = runtime_failure(|| {
        let cell: &'static ClassLayoutCell = Box::leak(Box::default());
        unsafe { aura_direct_instance_new_typed_boxes(cell, std::ptr::null(), 0) };
    });
    assert!(failure.contains("before it was registered"), "{failure}");
}

#[test]
fn generated_code_builds_empty_list_fields_in_the_call_that_builds_the_instance() {
    use crate::native_runtime::{aura_direct_vec_empty_tagged, EMPTY_LIST_FIELD};
    let name = "list[int64]";
    let spec = |cell: &std::sync::atomic::AtomicPtr<std::ffi::c_void>, name: &str| {
        [
            std::ptr::from_ref(cell) as u64,
            name.as_ptr() as u64,
            name.len() as u64,
        ]
    };
    in_task(move || {
        let layout = layout("EmptyFields", FIRST_TEST_ACCESS + 94);
        let cell = cell_of(layout);
        let offset = |name: &str| layout.field(name).expect("a field").offset as u64;
        let tag_cell = std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());
        let owned = || {
            crate::native_runtime::with_direct_task_runtime_state(|state| {
                state.owned_values().entries()
            })
        };
        // The list made in the call is the one `aura_direct_vec_empty_tagged`
        // makes, which the slot then holds as `put_field` would leave it:
        // the tag's name and shape, one reference, and no ledger.
        let made = aura_direct_vec_empty_tagged(&tag_cell, name.as_ptr(), name.len());
        let tag = tag_cell.load(Ordering::Relaxed);
        for _ in 0..2 {
            let title = boxed_value(text("t"));
            let before = owned().len();
            let words = spec(&tag_cell, name);
            let fields = [
                offset("items") | EMPTY_LIST_FIELD,
                words.as_ptr() as u64,
                offset("title"),
                title as u64,
            ];
            let built = unsafe { aura_direct_instance_new_typed_boxes(cell, fields.as_ptr(), 2) };
            // The ledger took the instance for the title it gave up.
            assert_eq!(owned().len(), before);
            let block = unsafe { &*built }.list_elements.get();
            let items = unsafe {
                (*((block + layout.field("items").expect("items").offset)
                    as *const Option<ElementBox>))
                    .as_ref()
                    .map(ElementBox::as_ptr)
                    .expect("the slot holds a list")
            };
            let header = unsafe { &*items };
            assert_eq!(header.ref_count.load(Ordering::Relaxed), 1);
            assert!(header.owner.get().is_null());
            assert!(owned().iter().all(|(linked, _)| *linked != items as usize));
            assert_eq!(header.shape_tag.load(Ordering::Relaxed).cast(), tag);
            assert_eq!(
                unsafe { crate::native_runtime::explicit_runtime_type_name(items) }.as_deref(),
                Some(name)
            );
            let view = |boxed: *mut OpaqueValue| {
                let header = unsafe { &*boxed };
                (
                    header.list_access.load(Ordering::Relaxed),
                    header.list_elements.get(),
                    header.list_len.get(),
                    header.list_capacity.load(Ordering::Relaxed),
                )
            };
            assert_eq!(view(items), view(made));
            assert_eq!(field_of(built, "items"), unsafe { value_ref(made) }.clone());
            assert_eq!(field_of(built, "title"), text("t"));
            unsafe { aura_direct_release_value(built) };
        }
        unsafe { aura_direct_release_value(made) };
        // A cell no tag filled yet takes the tag from the bytes.
        let fresh = std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());
        let words = spec(&fresh, name);
        let fields = [offset("items") | EMPTY_LIST_FIELD, words.as_ptr() as u64];
        let built = unsafe { aura_direct_instance_new_typed_boxes(cell, fields.as_ptr(), 1) };
        assert!(!fresh.load(Ordering::Relaxed).is_null());
        assert_eq!(field_of(built, "items"), ints(&[]));
        assert_eq!(field_of(built, "small"), int32(0));
        unsafe { aura_direct_release_value(built) };
    });
    let failure = runtime_failure(move || {
        let layout = layout("EmptyFields", FIRST_TEST_ACCESS + 94);
        let words = [0u64, name.as_ptr() as u64, name.len() as u64];
        let offset = layout.field("items").expect("items").offset as u64;
        let fields = [offset | EMPTY_LIST_FIELD, words.as_ptr() as u64];
        unsafe { aura_direct_instance_new_typed_boxes(cell_of(layout), fields.as_ptr(), 1) };
    });
    assert!(failure.contains("null type tag cell"), "{failure}");
    let failure = runtime_failure(move || {
        let layout = layout("EmptyFields", FIRST_TEST_ACCESS + 94);
        let tag_cell = std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());
        let words = spec(&tag_cell, "str");
        let offset = layout.field("items").expect("items").offset as u64;
        let fields = [offset | EMPTY_LIST_FIELD, words.as_ptr() as u64];
        unsafe { aura_direct_instance_new_typed_boxes(cell_of(layout), fields.as_ptr(), 1) };
    });
    assert!(failure.contains("cannot take the type"), "{failure}");
}

/// A boxed typed `Book` with `prefix`, for the runtime's field helpers.
fn boxed_book(prefix: &str, access: u32) -> *mut OpaqueValue {
    boxed_value(instance(
        &format!("{prefix}Book"),
        InstanceFields::Typed(typed_book(prefix, access)),
    ))
}

pub(crate) fn field_of(boxed: *mut OpaqueValue, name: &str) -> Value {
    let Value::Instance(book) = (unsafe { value_ref(boxed) }) else {
        panic!("an instance");
    };
    book.fields
        .get(name)
        .map(FieldRead::into_owned)
        .expect("present")
}

#[test]
fn appended_typed_instances_keep_their_own_boxes() {
    in_task(|| {
        let prefix = "Appended";
        let access = FIRST_TEST_ACCESS + 70;
        let list = boxed_value(Value::Vec(VecValue {
            element_type: crate::runtime_value::SharedType::from(Type::named(format!(
                "{prefix}Book"
            ))),
            elements: ListElements::new(),
            str_view: Default::default(),
        }));
        let push = |element: *mut OpaqueValue| aura_direct_vec_push_in_place(list, element);
        let boxes = || match unsafe { value_ref(list) } {
            Value::Vec(VecValue {
                elements: ListElements::Boxes(boxes),
                ..
            }) => boxes.iter().map(ElementBox::as_ptr).collect::<Vec<_>>(),
            other => panic!("the list keeps boxes, found {other:?}"),
        };
        // An instance with one reference joins the list in its own box.
        let first = boxed_book(prefix, access);
        push(first);
        assert_eq!(boxes(), vec![first]);
        // One another reference holds is copied into a box of the list's.
        let second = boxed_book(prefix, access);
        unsafe { aura_direct_retain_value(second) };
        push(second);
        let held = boxes();
        assert_eq!(held.len(), 2);
        assert_ne!(held[1], second);
        assert_eq!(unsafe { value_ref(second) }, unsafe { value_ref(held[1]) });
        unsafe { aura_direct_release_value(second) };
        // A list that keeps `Value`s takes the instance out of its box.
        let values = boxed_value(Value::Vec(VecValue {
            element_type: crate::runtime_value::SharedType::from(Type::named(format!(
                "{prefix}Book"
            ))),
            elements: ListElements::from(vec![instance(
                &format!("{prefix}Book"),
                InstanceFields::Typed(typed_book(prefix, access)),
            )]),
            str_view: Default::default(),
        }));
        aura_direct_vec_push_in_place(values, boxed_book(prefix, access));
        let Value::Vec(kept) = (unsafe { value_ref(values) }) else {
            panic!("a list");
        };
        assert!(matches!(kept.elements, ListElements::Values(_)));
        assert_eq!(kept.elements.len(), 2);
        unsafe {
            aura_direct_release_value(values);
            aura_direct_release_value(list);
        }
    });
}

#[test]
fn runtime_field_helpers_reach_typed_instances() {
    in_task(|| {
        let prefix = "Helpers";
        let book = boxed_book(prefix, FIRST_TEST_ACCESS + 50);
        let read = |path: &str| unsafe {
            let field = aura_direct_instance_get_field(book, path.as_ptr(), path.len());
            let value = value_ref(field);
            aura_direct_release_value(field);
            value
        };
        assert_eq!(read("small"), int32(7));
        assert_eq!(read("title"), text("t"));

        // A nested path is taken and set inside the block.
        let path = "meta.count";
        let taken = aura_direct_instance_take_field(book, path.as_ptr(), path.len());
        assert_eq!(unsafe { value_ref(taken) }, int64(1));
        aura_direct_instance_set_field_owned(book, path.as_ptr(), path.len(), taken);
        assert_eq!(field_of(book, "meta"), meta(prefix, "m", 1));
        // A path inside a box goes on there.
        let path = "items";
        let taken = aura_direct_instance_take_field(book, path.as_ptr(), path.len());
        assert_eq!(unsafe { value_ref(taken) }, ints(&[1, 2]));
        aura_direct_instance_set_field_owned(book, path.as_ptr(), path.len(), taken);
        let path = "title";
        let replacement = boxed_value(text("w"));
        aura_direct_instance_set_field_owned(book, path.as_ptr(), path.len(), replacement);
        assert_eq!(field_of(book, "title"), text("w"));

        // A plain field reads into its bytes.
        let point = register_plain_layout(
            Box::leak(
                encode_descriptor(
                    &Type::Tuple(vec![Type::named("int64"), Type::named("int64")]),
                    &LayoutEnv::default(),
                )
                .expect("a layout")
                .into_boxed_str(),
            ),
            None,
        )
        .expect("a plain tuple");
        let cell = Box::leak(Box::new(crate::native_runtime::PlainLayoutCell::new()));
        let _ = point;
        let descriptor = encode_descriptor(
            &Type::Tuple(vec![Type::named("int64"), Type::named("int64")]),
            &LayoutEnv::default(),
        )
        .expect("a layout");
        unsafe {
            crate::native_runtime::celled_plain_layout(cell, descriptor.as_bytes(), point.access())
        }
        .expect("registered");
        let mut words = [0u64; 2];
        let field = "pos";
        unsafe {
            aura_direct_instance_read_plain(
                book,
                field.as_ptr(),
                field.len(),
                words.as_mut_ptr().cast(),
                cell,
            )
        };
        assert_eq!(words, [3, 4]);

        // `set_field` returns a new instance with the field replaced.
        let field = "small";
        let small = boxed_value(int32(11));
        let updated = aura_direct_instance_set_field(book, field.as_ptr(), field.len(), small);
        unsafe { aura_direct_release_value(small) };
        assert_eq!(field_of(updated, "small"), int32(11));
        assert_eq!(field_of(book, "small"), int32(7));

        // Element paths read and write through the block.
        let path = "items.[i]";
        let selectors = [1i64];
        let element = aura_direct_element_path_load(
            book,
            path.as_ptr(),
            path.len(),
            selectors.as_ptr(),
            1,
            0,
            0,
        );
        assert_eq!(unsafe { value_ref(element) }, int64(2));
        unsafe { aura_direct_release_value(element) };
        let path = "meta.count";
        let count = aura_direct_element_path_load(
            book,
            path.as_ptr(),
            path.len(),
            [0i64; 0].as_ptr(),
            0,
            0,
            0,
        );
        assert_eq!(unsafe { value_ref(count) }, int64(1));
        unsafe { aura_direct_release_value(count) };
        let path = "items.[i]";
        aura_direct_element_path_store(
            book,
            path.as_ptr(),
            path.len(),
            selectors.as_ptr(),
            1,
            boxed_value(int64(20)),
            0,
            0,
        );
        assert_eq!(field_of(book, "items"), ints(&[1, 20]));
        let path = "meta.count";
        aura_direct_element_path_store(
            book,
            path.as_ptr(),
            path.len(),
            [0i64; 0].as_ptr(),
            0,
            boxed_value(int64(30)),
            0,
            0,
        );
        assert_eq!(field_of(book, "meta"), meta(prefix, "m", 30));
        for value in [book, updated] {
            unsafe { aura_direct_release_value(value) };
        }
    });
    let failure = runtime_failure(|| {
        let book = boxed_book("HelpersMissing", FIRST_TEST_ACCESS + 51);
        let path = "missing.count";
        aura_direct_instance_take_field(book, path.as_ptr(), path.len());
    });
    assert!(failure.contains("has no field `missing`"), "{failure}");
    let failure = runtime_failure(|| {
        let book = boxed_book("HelpersMoved", FIRST_TEST_ACCESS + 52);
        let path = "title";
        let taken = aura_direct_instance_take_field(book, path.as_ptr(), path.len());
        unsafe { aura_direct_release_value(taken) };
        aura_direct_instance_take_field(book, path.as_ptr(), path.len());
    });
    assert!(failure.contains("has no field `title`"), "{failure}");
    let failure = runtime_failure(|| {
        let book = boxed_book("HelpersWrong", FIRST_TEST_ACCESS + 53);
        let path = "small";
        aura_direct_instance_set_field_owned(
            book,
            path.as_ptr(),
            path.len(),
            boxed_value(text("x")),
        );
    });
    assert!(failure.contains("does not fit"), "{failure}");
}

#[test]
fn an_instance_turns_its_layout_into_a_map_when_asked() {
    let prefix = "ToMap";
    let mut fields = InstanceFields::Typed(typed_book(prefix, FIRST_TEST_ACCESS + 60));
    assert!(fields.typed().is_some());
    fields.map_mut().insert("extra".to_string(), int64(1));
    assert!(fields.typed().is_none());
    assert_eq!(fields.map().len(), 8);
    assert_eq!(fields.keys().next(), Some("extra"));
    assert_eq!(fields.values().count(), 8);
    assert!(!fields.is_empty());
    assert!(format!("{fields:?}").contains("extra"));
    let typed = InstanceFields::Typed(typed_book(prefix, FIRST_TEST_ACCESS + 60));
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| typed.map().len()))
        .expect_err("typed");
    let message = panic.downcast_ref::<String>().cloned().unwrap_or_default();
    assert!(
        message.contains("keeps its fields in its layout"),
        "{message}"
    );
    assert_eq!(
        typed.iter().next_back().map(|(name, _)| name),
        Some("title")
    );
    let map = InstanceFields::default();
    assert!(map.is_empty());
    assert_eq!(map.iter().next_back(), None);
}

/// A cell that holds `layout`, as the program's registration fills one.
fn cell_of(layout: &'static ClassLayout) -> &'static ClassLayoutCell {
    let cell: &'static ClassLayoutCell = Box::leak(Box::default());
    cell.access.store(layout.access(), Ordering::Release);
    cell.layout
        .store(std::ptr::from_ref(layout).cast_mut(), Ordering::Release);
    cell
}

/// An empty `list[{prefix}Meta]` in a box.
fn meta_list(prefix: &str) -> *mut OpaqueValue {
    boxed_value(Value::Vec(VecValue {
        element_type: crate::runtime_value::SharedType::from(Type::named(format!("{prefix}Meta"))),
        elements: ListElements::new(),
        str_view: Default::default(),
    }))
}

/// Appends a new `Meta(name, count)` to `list` as generated code does for
/// `list.append(Meta(...))`: the block's words, with the name's box.
fn push_meta(list: *mut OpaqueValue, cell: &'static ClassLayoutCell, name: &str, count: i64) {
    let layout = unsafe { super::registered_class_layout(cell) }.expect("a registered layout");
    let mut words = vec![0u64; layout.stride_words()];
    let name_at = layout.field("name").expect("a name").offset / 8;
    let count_at = layout.field("count").expect("a count").offset / 8;
    words[name_at] = boxed_value(text(name)) as u64;
    words[count_at] = count as u64;
    unsafe { crate::native_runtime::aura_direct_vec_push_instance(list, cell, words.as_mut_ptr()) };
}

/// A copy of the elements of `list`, which shares their storage.
fn list_elements(list: *mut OpaqueValue) -> ListElements {
    match unsafe { value_ref(list) } {
        Value::Vec(vector) => vector.elements,
        other => panic!("a list, found {other:?}"),
    }
}

#[test]
fn classes_of_scalars_and_text_keep_their_instances_in_lists() {
    let prefix = "InList";
    let meta = register_class_layout(descriptor(prefix, "Meta"), FIRST_TEST_ACCESS + 80)
        .expect("the class is laid out");
    assert!(meta.keeps_in_list());
    assert_eq!(meta.stride_words(), 2);
    assert_eq!(meta.box_offsets().len(), 1);
    assert_eq!(
        meta.instance_list_access(),
        super::FIRST_INSTANCE_LIST_ACCESS + 80 + 0x1000_0000
    );
    // A list field lies in a box no list may keep in place.
    assert!(!layout(prefix, FIRST_TEST_ACCESS + 81).keeps_in_list());
}

#[test]
fn appended_instances_lie_in_the_list_and_read_as_instances() {
    in_task(|| {
        let prefix = "Lying";
        let meta = register_class_layout(descriptor(prefix, "Meta"), FIRST_TEST_ACCESS + 82)
            .expect("the class is laid out");
        let cell = cell_of(meta);
        let list = meta_list(prefix);
        push_meta(list, cell, "a", 1);
        push_meta(list, cell, "b", 2);
        push_meta(list, cell, "c", 3);
        let header = unsafe { &*list };
        assert_eq!(
            header.list_access.load(Ordering::Relaxed),
            meta.instance_list_access()
        );
        assert_eq!(header.list_len.get(), 3);
        let elements = list_elements(list);
        assert!(matches!(elements, ListElements::Instances(_)));
        assert_eq!(
            elements.form(),
            crate::list_elements::ListForm::Instances(meta.instance_list_access())
        );
        let expected = vec![
            meta_value(prefix, "a", 1),
            meta_value(prefix, "b", 2),
            meta_value(prefix, "c", 3),
        ];
        // Every read copies the element, which stays in the list.
        assert_eq!(elements.len(), 3);
        assert_eq!(elements.at(1).into_owned(), expected[1]);
        assert_eq!(elements.get(3), None);
        // The block of an element is the one in the list, or the one an
        // instance of its own keeps.
        let (layout, block) = elements.instance_block(1).expect("a block");
        assert!(std::ptr::eq(layout, meta));
        assert_eq!(
            unsafe { *block.add(layout.field("count").expect("a count").offset) },
            2
        );
        assert!(elements.instance_block(3).is_none());
        let alone = ListElements::from(vec![elements.at(1).into_owned(), text("none")]);
        let (layout, copy) = alone.instance_block(0).expect("a block");
        assert!(std::ptr::eq(layout, meta));
        assert_ne!(copy, block);
        assert!(alone.instance_block(1).is_none());
        assert_eq!(elements.to_vec(), expected);
        assert_eq!(
            elements
                .iter()
                .rev()
                .map(Cow::into_owned)
                .collect::<Vec<_>>(),
            expected.iter().rev().cloned().collect::<Vec<_>>()
        );
        assert_eq!(
            elements.iter().nth(2).map(Cow::into_owned),
            Some(expected[2].clone())
        );
        assert_eq!(
            elements.iter().nth_back(2).map(Cow::into_owned),
            Some(expected[0].clone())
        );
        assert_eq!(elements.iter().len(), 3);
        assert!(elements.contains(&expected[2]));
        assert!(!elements.contains(&meta_value(prefix, "c", 4)));
        assert_eq!(elements, ListElements::from(expected.clone()));
        assert_eq!(elements, expected);
        assert_eq!(
            format!("{elements:?}"),
            format!("{:?}", ListElements::from(expected.clone()))
        );
        assert!(elements.value_refs().is_none());
        // A field of an element reads where it lies.
        assert_eq!(
            elements
                .instance_field(1, "name")
                .map(|field| field.map(Cow::into_owned)),
            Some(Some(text("b")))
        );
        assert_eq!(
            elements
                .instance_field(2, "count")
                .map(|field| field.map(Cow::into_owned)),
            Some(Some(int64(3)))
        );
        assert_eq!(elements.instance_field(3, "count"), Some(None));
        assert_eq!(elements.instance_field(0, "missing"), None);
        assert_eq!(
            ListElements::from(expected.clone()).instance_field(0, "name"),
            None
        );
        // So does an element path's field, and a whole element is a copy.
        for (path, selector, want) in [
            ("[i].name", -1i64, text("c")),
            ("[i].count", 1, int64(2)),
            ("[i]", 0, expected[0].clone()),
        ] {
            let loaded = aura_direct_element_path_load(
                list,
                path.as_ptr(),
                path.len(),
                [selector].as_ptr(),
                1,
                0,
                0,
            );
            assert_eq!(unsafe { value_ref(loaded) }, want);
            unsafe { aura_direct_release_value(loaded) };
        }
        assert!(elements.capacity() >= 3);
        // The copy shares the list's storage.
        assert!(elements.is_shared());
        assert_ne!(elements.as_ptr(), 0);
        // A slice copies its elements.
        let Value::Vec(vector) = (unsafe { value_ref(list) }) else {
            panic!("a list");
        };
        let slice = crate::runtime_value::slice_vec_owned(&vector, Some(1), None)
            .expect("the slice is in range");
        assert_eq!(slice.elements, expected[1..].to_vec());
        // A copy shares the elements until one of the two changes.
        let mut copy = elements.clone();
        copy.try_reserve(4).expect("room");
        assert!(!copy.is_shared());
        assert_ne!(copy.as_ptr(), elements.as_ptr());
        assert_eq!(copy, expected);
        let mut copy = elements.clone();
        copy.push(meta_value(prefix, "d", 4));
        assert!(matches!(copy, ListElements::Values(_)));
        assert_eq!(copy.len(), 4);
        assert_eq!(elements, expected);
        // Lending an element moves the list to boxes.
        let mut lent = elements.clone();
        assert_eq!(
            lent.lend(0).map(|element| element.value().clone()),
            Some(expected[0].clone())
        );
        assert!(matches!(lent, ListElements::Boxes(_)));
        let mut moved = elements.clone();
        assert_eq!(std::mem::take(&mut moved).into_vec(), expected);
        unsafe { aura_direct_release_value(list) };
    });
    // A field read past the end traps as an index past the end does.
    let failure = runtime_failure(|| {
        let meta = register_class_layout(descriptor("Lying", "Meta"), FIRST_TEST_ACCESS + 82)
            .expect("the class is laid out");
        let list = meta_list("Lying");
        push_meta(list, cell_of(meta), "a", 1);
        let path = "[i].count";
        aura_direct_element_path_load(list, path.as_ptr(), path.len(), [3i64].as_ptr(), 1, 0, 0);
    });
    assert!(failure.contains("out of bounds"), "{failure}");
}

#[test]
fn edits_of_kept_instances_take_the_value_form_first() {
    in_task(|| {
        let prefix = "Edited";
        let meta = register_class_layout(descriptor(prefix, "Meta"), FIRST_TEST_ACCESS + 84)
            .expect("the class is laid out");
        let cell = cell_of(meta);
        let list = meta_list(prefix);
        for (name, count) in [("x", 3), ("y", 1), ("z", 2)] {
            push_meta(list, cell, name, count);
        }
        let kept = list_elements(list);
        let values = ListElements::from(kept.to_vec());
        type Edit = fn(&mut ListElements) -> Value;
        let edits: Vec<(&str, Edit)> = vec![
            ("remove", |list| list.remove(1)),
            ("replace", |list| list.replace(0, Value::Bool(true))),
            ("insert", |list| {
                list.insert(1, Value::Unit);
                Value::Unit
            }),
            ("keep_every", |list| {
                list.keep_every(2);
                Value::Unit
            }),
            ("truncate", |list| {
                list.truncate(1);
                Value::Unit
            }),
            ("take_range", |list| {
                Value::Bool(list.take_range(0, 2).len() == 2)
            }),
            ("shuffle", |list| {
                list.shuffle(&mut crate::randomness::DeterministicRng::from_seed(7));
                Value::Unit
            }),
            ("get_mut", |list| {
                list.get_mut(0)
                    .map(|element| (*element).clone())
                    .unwrap_or(Value::Unit)
            }),
            ("append", |list| {
                let other = list.clone();
                list.append(other);
                Value::Unit
            }),
            ("insert_all", |list| {
                let other = list.clone();
                list.insert_all(1, other);
                Value::Unit
            }),
        ];
        for (name, edit) in edits {
            let mut left = kept.clone();
            let mut right = values.clone();
            assert_eq!(edit(&mut left), edit(&mut right), "{name}");
            assert_eq!(left, right, "{name}");
            assert!(!matches!(left, ListElements::Instances(_)), "{name}");
        }
        // A swap, a reversal and a sort by keys move the instances' words
        // and keep the form, in a list that shares them or not.
        type Move = fn(&mut ListElements);
        let moves: Vec<(&str, Move)> = vec![
            ("swap", |list| list.swap(0, 2)),
            ("swap back", |list| list.swap(2, 0)),
            ("swap itself", |list| list.swap(1, 1)),
            ("reverse", ListElements::reverse),
        ];
        for (name, edit) in moves {
            let mut left = kept.clone();
            let mut right = values.clone();
            edit(&mut left);
            edit(&mut right);
            assert_eq!(left, right, "{name}");
            assert!(matches!(left, ListElements::Instances(_)), "{name}");
            // Twice, the second time on storage the first one unshared.
            edit(&mut left);
            edit(&mut right);
            assert_eq!(left, right, "{name}");
        }
        assert_eq!(kept, values);
        let keys = ListElements::from(vec![int64(2), int64(0), int64(1)]);
        let mut left = kept.clone();
        let mut right = values.clone();
        crate::list_sort::sort_elements_by_keys(&mut left, &keys, false).expect("sorted");
        crate::list_sort::sort_elements_by_keys(&mut right, &keys, false).expect("sorted");
        assert_eq!(left, right);
        assert!(matches!(left, ListElements::Instances(_)));
        let swapped =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| kept.clone().swap(0, 3)))
                .expect_err("a swap past the end panics");
        assert!(swapped
            .downcast_ref::<String>()
            .is_some_and(|message| message.contains("out of range for length 3")),);
        // Sorting reports what sorting the values reports.
        let mut left = kept.clone();
        let mut right = values.clone();
        assert_eq!(
            crate::list_sort::sort_elements(&mut left, false).map_err(|error| error.message),
            crate::list_sort::sort_elements(&mut right, false).map_err(|error| error.message),
        );
        let keys = kept.clone();
        let mut left = values.clone();
        let mut right = values.clone();
        assert_eq!(
            crate::list_sort::sort_elements_by_keys(&mut left, &keys, false)
                .map_err(|error| error.message),
            crate::list_sort::sort_elements_by_keys(&mut right, &values, false)
                .map_err(|error| error.message),
        );
        // A clear drops the instances.
        let mut cleared = kept.clone();
        cleared.clear();
        assert!(cleared.is_empty());
        unsafe { aura_direct_release_value(list) };
    });
}

#[test]
fn pops_and_half_moves_keep_instances_where_they_lie() {
    in_task(|| {
        let prefix = "Popped";
        let meta = register_class_layout(descriptor(prefix, "Meta"), FIRST_TEST_ACCESS + 85)
            .expect("the class is laid out");
        let cell = cell_of(meta);
        let list = meta_list(prefix);
        for (name, count) in [("a", 1), ("b", 2), ("a long name in a box", 3), ("d", 4)] {
            push_meta(list, cell, name, count);
        }
        let kept = list_elements(list);
        let values = ListElements::from(kept.to_vec());
        let in_place = |list: &ListElements| matches!(list, ListElements::Instances(_));

        // Every pop from storage another list shares, then from its own.
        let mut left = kept.clone();
        let mut right = values.clone();
        assert_eq!(left.remove(3), right.remove(3));
        while !right.is_empty() {
            assert_eq!(left.pop(), right.pop());
            assert_eq!(left, right);
            assert!(in_place(&left));
        }
        assert_eq!(left.pop(), None);

        // The first half moves in reverse into an empty list, then behind
        // the instances already there, and into a list of values.
        for start in [
            ListElements::new(),
            kept.clone(),
            ListElements::from(vec![int64(9)]),
        ] {
            for count in 0..=kept.len() {
                let mut left = kept.clone();
                let mut right = values.clone();
                let mut into = start.clone();
                let mut expected = start.to_vec();
                left.turn_over(count, &mut into);
                expected.extend((0..count).rev().map(|index| values.at(index).into_owned()));
                right.take_range(0, count);
                assert_eq!(left, right);
                assert_eq!(into, expected);
                if start.is_empty() || in_place(&start) {
                    assert!(in_place(&left) && in_place(&into));
                }
            }
        }
        assert_eq!(kept, values);
        unsafe { aura_direct_release_value(list) };
    });
}

#[test]
fn other_lists_take_an_appended_instance_in_its_own_box() {
    in_task(|| {
        let prefix = "Elsewhere";
        let meta = register_class_layout(descriptor(prefix, "Meta"), FIRST_TEST_ACCESS + 86)
            .expect("the class is laid out");
        let cell = cell_of(meta);
        // A list that keeps other values takes a boxed instance.
        let list = meta_list(prefix);
        aura_direct_vec_push_in_place(list, boxed_value(meta_value(prefix, "a", 1)));
        push_meta(list, cell, "b", 2);
        assert!(!matches!(list_elements(list), ListElements::Instances(_)));
        assert_eq!(
            list_elements(list).to_vec(),
            vec![meta_value(prefix, "a", 1), meta_value(prefix, "b", 2)]
        );
        unsafe { aura_direct_release_value(list) };
        // So does a list that does not know its element type, a shared
        // one, and one that keeps another class in place.
        let untyped = boxed_value(Value::Vec(VecValue {
            element_type: crate::runtime_value::SharedType::from(Type::named("Unknown")),
            elements: ListElements::new(),
            str_view: Default::default(),
        }));
        push_meta(untyped, cell, "c", 3);
        assert!(!matches!(
            list_elements(untyped),
            ListElements::Instances(_)
        ));
        assert_eq!(
            list_elements(untyped).to_vec(),
            vec![meta_value(prefix, "c", 3)]
        );
        unsafe { aura_direct_release_value(untyped) };
        let shared = meta_list(prefix);
        unsafe { share_direct_value(shared) };
        push_meta(shared, cell, "d", 4);
        assert!(!matches!(list_elements(shared), ListElements::Instances(_)));
        unsafe { aura_direct_release_value(shared) };
        let other =
            register_class_layout(descriptor("ElsewhereOther", "Meta"), FIRST_TEST_ACCESS + 87)
                .expect("the class is laid out");
        let mixed = meta_list(prefix);
        push_meta(mixed, cell_of(other), "e", 5);
        push_meta(mixed, cell, "f", 6);
        assert!(!matches!(list_elements(mixed), ListElements::Instances(_)));
        assert_eq!(list_elements(mixed).len(), 2);
        unsafe { aura_direct_release_value(mixed) };
        // A class whose fields a list cannot keep takes the boxed path too.
        let book = layout(prefix, FIRST_TEST_ACCESS + 88);
        let books = meta_list(prefix);
        let mut words = vec![0u64; book.stride_words()];
        for offset in book.box_offsets() {
            words[offset / 8] = boxed_value(text("t")) as u64;
        }
        unsafe {
            crate::native_runtime::aura_direct_vec_push_instance(
                books,
                cell_of(book),
                words.as_mut_ptr(),
            )
        };
        assert!(!matches!(list_elements(books), ListElements::Instances(_)));
        assert_eq!(list_elements(books).len(), 1);
        unsafe { aura_direct_release_value(books) };
    });
    let failure = runtime_failure(|| {
        let meta = register_class_layout(descriptor("NullField", "Meta"), FIRST_TEST_ACCESS + 89)
            .expect("the class is laid out");
        let mut words = vec![0u64; meta.stride_words()];
        unsafe {
            crate::native_runtime::aura_direct_vec_push_instance(
                meta_list("NullField"),
                cell_of(meta),
                words.as_mut_ptr(),
            )
        };
    });
    assert!(failure.contains("null field value"), "{failure}");
}

#[test]
fn a_tagged_list_keeps_its_shape_when_instances_lie_in_it() {
    in_task(|| {
        let prefix = "Shaped";
        let meta = register_class_layout(descriptor(prefix, "Meta"), FIRST_TEST_ACCESS + 91)
            .expect("the class is laid out");
        let cell = cell_of(meta);
        let shape_of = |list: *mut OpaqueValue| unsafe { &*list }.shape_tag.load(Ordering::Relaxed);
        let tag_cell = std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());
        let name = format!("list[{prefix}Meta]");
        let list = crate::native_runtime::aura_direct_vec_empty_tagged(
            &tag_cell,
            name.as_ptr(),
            name.len(),
        );
        let tag: *mut crate::native_runtime::RuntimeTypeTag =
            tag_cell.load(Ordering::Relaxed).cast();
        assert!(!tag.is_null());
        assert_eq!(shape_of(list), tag);
        // The first instance and the next lie in the list; neither changes
        // what a tag through the same cell would set.
        push_meta(list, cell, "a", 1);
        assert!(matches!(list_elements(list), ListElements::Instances(_)));
        assert_eq!(shape_of(list), tag);
        push_meta(list, cell, "b", 2);
        assert_eq!(shape_of(list), tag);
        let before = unsafe { value_ref(list) };
        crate::native_runtime::aura_direct_tag_value_type_cell(
            list,
            &tag_cell,
            name.as_ptr(),
            name.len(),
        );
        assert_eq!(unsafe { value_ref(list) }, before);
        assert_eq!(
            unsafe { crate::native_runtime::explicit_runtime_type_name(list) }.as_deref(),
            Some(name.as_str())
        );
        unsafe { aura_direct_release_value(list) };
        // A list no tag shaped stays unshaped.
        let plain = meta_list(prefix);
        push_meta(plain, cell, "c", 3);
        assert!(matches!(list_elements(plain), ListElements::Instances(_)));
        assert!(shape_of(plain).is_null());
        unsafe { aura_direct_release_value(plain) };
        // An instance that does not lie in the list is a general write,
        // which clears the shape.
        let book = layout(prefix, FIRST_TEST_ACCESS + 92);
        let books = crate::native_runtime::aura_direct_vec_empty_tagged(
            &tag_cell,
            name.as_ptr(),
            name.len(),
        );
        assert_eq!(shape_of(books), tag);
        let mut words = vec![0u64; book.stride_words()];
        for offset in book.box_offsets() {
            words[offset / 8] = boxed_value(text("t")) as u64;
        }
        unsafe {
            crate::native_runtime::aura_direct_vec_push_instance(
                books,
                cell_of(book),
                words.as_mut_ptr(),
            )
        };
        assert!(!matches!(list_elements(books), ListElements::Instances(_)));
        assert!(shape_of(books).is_null());
        unsafe { aura_direct_release_value(books) };
    });
}

fn meta_value(prefix: &str, name: &str, count: i64) -> Value {
    meta(prefix, name, count)
}

#[test]
fn shared_typed_fields_support_overlapping_and_concurrent_reads() {
    let typed = typed_book("SharedRead", FIRST_TEST_ACCESS + 90);
    let first = typed.get("title");
    let second = typed.get("title");
    assert_eq!(first, Some(FieldRead::Borrowed(&text("t"))));
    assert_eq!(second, first);
    assert!(typed.contains_key("title"));
    assert_eq!(typed.len(), 7);

    std::thread::scope(|scope| {
        for _ in 0..4 {
            let shared = &typed;
            scope.spawn(move || {
                for _ in 0..200 {
                    let a = shared.get("title");
                    let b = shared.get("items");
                    assert_eq!(a.as_deref(), Some(&text("t")));
                    assert_eq!(b.as_deref(), Some(&ints(&[1, 2])));
                    assert!(shared.contains_key("title"));
                    assert_eq!(shared.iter().count(), 7);
                }
            });
        }
    });

    typed.refresh_views();
    assert_eq!(typed.get("title").as_deref(), Some(&text("t")));
}

#[test]
fn a_registered_class_layout_read_names_the_exact_reason_it_found_none() {
    let empty: &'static ClassLayoutCell = Box::leak(Box::default());
    assert_eq!(
        unsafe { super::registered_class_layout(empty) }.unwrap_err(),
        "a class layout was used before it was registered"
    );
    assert_eq!(
        unsafe { super::registered_class_layout(std::ptr::null()) }.unwrap_err(),
        "direct runtime received a null layout cell"
    );
}

#[test]
#[cfg(target_pointer_width = "64")]
fn small_instance_blocks_follow_the_value_without_growing_its_box() {
    use crate::native_runtime::{allocate_box, boxed_typed_instance, release_untracked_value};
    use std::mem::size_of;
    in_task(|| {
        assert_eq!(size_of::<Value>(), 64);
        assert_eq!(size_of::<OpaqueValue>(), 144);
        for count in [5_u32, 6, 2] {
            let name = format!("BlockSize{count}");
            let mut env = LayoutEnv::default();
            let mut fields = vec![("title".into(), Type::named("str"))];
            fields.extend((1..count).map(|i| (format!("n{i}"), Type::named("int64"))));
            env.classes.insert(
                name.clone(),
                ClassDefinition {
                    type_params: vec![],
                    fields,
                },
            );
            let encoded = encode_descriptor(&Type::named(&name), &env).unwrap();
            let layout =
                register_class_layout(&encoded, FIRST_TEST_ACCESS + 0x3a0 + count).unwrap();
            let check = |boxed: *mut OpaqueValue| {
                let h = unsafe { &*boxed };
                let start = h.value.get() as usize;
                let data = h.list_elements.get();
                assert_eq!(h.list_access.load(Ordering::Relaxed), layout.access());
                assert_eq!(
                    data >= start && data + layout.size() <= start + size_of::<Value>(),
                    count <= 5,
                    "{count} words"
                );
                assert_eq!(data, list_view_of(unsafe { &*h.value.get() }).1);
                assert_eq!(data % 8, 0);
            };
            let direct = boxed_typed_instance(layout);
            check(direct);
            let title = "🐈 a title that needs its own allocation";
            let title_slot = layout.field("title").unwrap().offset;
            let holder = boxed_value(text(title));
            let slot =
                unsafe { (&*direct).list_elements.get() + title_slot } as *mut Option<ElementBox>;
            unsafe { aura_direct_instance_put_field(slot, holder) };
            assert_eq!(field_of(direct, "title"), text(title));
            let copied = boxed_value(unsafe { value_ref(direct) }.clone());
            check(copied);
            let moved = allocate_box(OpaqueValue::new(unsafe { value_ref(copied) }.clone(), None));
            check(moved);
            unsafe { aura_direct_release_value(direct) };
            assert_eq!(field_of(copied, "title"), text(title));
            unsafe { aura_direct_release_value(copied) };
            assert_eq!(field_of(moved, "title"), text(title));
            unsafe { release_untracked_value(moved) };
        }
    });
}

/// A chain of `depth` instances of a class that holds the next one in a box.
fn chain(layout: &'static ClassLayout, depth: i64) -> Value {
    let mut value = Value::Unit;
    for index in 0..depth {
        let fields = BTreeMap::from([
            ("next".to_string(), value),
            ("index".to_string(), int64(index)),
        ]);
        let typed = TypedFields::from_map(layout, fields).expect("every field fits");
        value = instance("DeepLink", InstanceFields::Typed(typed));
    }
    value
}

#[test]
fn deep_instances_copy_and_drop_without_recursion() {
    let env = LayoutEnv {
        classes: [(
            "DeepLink".to_string(),
            ClassDefinition {
                type_params: Vec::new(),
                fields: vec![
                    ("next".to_string(), Type::named("DeepAny")),
                    ("index".to_string(), Type::named("int64")),
                ],
            },
        )]
        .into(),
        enums: Default::default(),
    };
    let descriptor = encode_descriptor(&Type::named("DeepLink"), &env).expect("a layout");
    let layout = register_class_layout(&descriptor, FIRST_TEST_ACCESS + 0x7000)
        .expect("a box field may hold anything");
    std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || {
            const DEPTH: i64 = 100_000;
            let original = chain(layout, DEPTH);
            let copy = original.clone();
            drop(original);
            // The copy is whole at every level, with boxes of its own.
            let mut levels = 0;
            let mut at = &copy;
            while let Value::Instance(link) = at {
                levels += 1;
                let typed = link.fields.typed().expect("a typed link");
                assert_eq!(
                    typed.get("index").as_deref(),
                    Some(&int64(DEPTH - levels)),
                    "level {levels}"
                );
                at = match typed.get("next") {
                    Some(FieldRead::Borrowed(next)) => next,
                    _ => panic!("the next link lies in a box"),
                };
            }
            assert_eq!(levels, DEPTH);
            drop(copy);
            // The thread's lists are empty again, so another walk starts new.
            drop(chain(layout, 40).clone());
        })
        .expect("the thread starts")
        .join()
        .expect("neither walk overflows the stack");
}

/// The fields of a `Book` as an instance that holds one inline has them,
/// their address, and the cell of the class.
pub(crate) fn held_book(
    prefix: &str,
    access: u32,
) -> (TypedFields, *mut u8, &'static ClassLayoutCell) {
    let held = typed_book(prefix, access);
    let block = held.data();
    (held, block, cell_of(layout(prefix, access)))
}

#[test]
fn a_lent_instance_reads_and_changes_the_fields_where_they_lie() {
    in_task(|| {
        let (held, block, cell) = held_book("LentPlace", FIRST_TEST_ACCESS + 900);
        // SAFETY: the test holds the fields and reaches them only through
        // the lent box until the lend ends.
        unsafe {
            let lent = aura_direct_instance_lend_inline(cell, block);
            let header = &*lent;
            assert_eq!(
                header.list_access.load(Ordering::Relaxed),
                FIRST_TEST_ACCESS + 900
            );
            assert_eq!(header.list_elements.get(), block as usize);
            assert_eq!(*(header.list_len.get() as *const usize), block as usize);
            assert_eq!(field_of(lent, "items"), ints(&[1, 2]));
            assert_eq!(field_of(lent, "meta"), meta("LentPlace", "m", 1));
            let title = b"title";
            aura_direct_instance_set_field_owned(
                lent,
                title.as_ptr(),
                title.len(),
                boxed_value(text("changed")),
            );
            aura_direct_instance_end_inline(cell, block, lent);
        }
        assert_eq!(held.get("title").as_deref(), Some(&text("changed")));
        assert_eq!(held.get("items").as_deref(), Some(&ints(&[1, 2])));
        assert_eq!(held.data(), block);
    });
}

#[test]
fn a_lent_box_shows_the_next_block_once_its_address_is_stored() {
    in_task(|| {
        let (first, block, cell) = held_book("LentNext", FIRST_TEST_ACCESS + 901);
        let mut second = typed_book("LentNext", FIRST_TEST_ACCESS + 901);
        second.insert("title", text("second")).unwrap();
        // SAFETY: as above. The stores are the ones generated code makes to
        // lend a kept box again.
        unsafe {
            let lent = aura_direct_instance_lend_inline(cell, block);
            assert_eq!(field_of(lent, "title"), text("t"));
            let header = &*lent;
            *(header.list_len.get() as *mut usize) = second.data() as usize;
            header.list_elements.set(second.data() as usize);
            assert_eq!(field_of(lent, "title"), text("second"));
            // The box may go after both blocks, and frees neither.
            drop(first);
            assert_eq!(second.get("title").as_deref(), Some(&text("second")));
            drop(second);
            aura_direct_release_value(lent);
        }
    });
}

#[test]
fn a_lent_box_another_holder_keeps_gets_fields_of_its_own() {
    in_task(|| {
        let (mut held, block, cell) = held_book("LentKept", FIRST_TEST_ACCESS + 902);
        // SAFETY: as above, with a second reference as a callee that keeps
        // the object has.
        unsafe {
            let lent = aura_direct_instance_lend_inline(cell, block);
            aura_direct_retain_value(lent);
            aura_direct_instance_end_inline(cell, block, lent);
            held.insert("title", text("after")).unwrap();
            assert_eq!(field_of(lent, "title"), text("t"));
            assert_eq!(held.get("title").as_deref(), Some(&text("after")));
            assert_ne!((*lent).list_elements.get(), block as usize);
            assert_eq!((*lent).list_len.get(), 0);
            aura_direct_release_value(lent);
        }
    });
}

#[test]
fn an_instance_a_call_put_in_place_of_the_lent_one_moves_into_the_block() {
    in_task(|| {
        let (held, block, cell) = held_book("LentPut", FIRST_TEST_ACCESS + 903);
        let typed = |title: &str| {
            let mut fields = typed_book("LentPut", FIRST_TEST_ACCESS + 903);
            fields.insert("title", text(title)).unwrap();
            instance("LentPutBook", InstanceFields::Typed(fields))
        };
        let mapped = |title: &str| {
            let mut fields = book_fields("LentPut");
            fields.insert("title".to_string(), text(title));
            instance("LentPutBook", fields.into())
        };
        // SAFETY: as above. The call released the lent box and hands back
        // one of its own.
        unsafe {
            for value in [typed("typed"), mapped("mapped")] {
                let Value::Instance(new) = &value else {
                    unreachable!("the test makes instances")
                };
                let title = new.fields.get("title").unwrap().into_owned();
                aura_direct_release_value(aura_direct_instance_lend_inline(cell, block));
                aura_direct_instance_end_inline(cell, block, boxed_value(value));
                assert_eq!(held.get("title").as_deref(), Some(&title));
                assert_eq!(held.data(), block);
            }
            // One something else still holds is copied into the block.
            let shared = boxed_value(typed("shared"));
            aura_direct_retain_value(shared);
            aura_direct_instance_end_inline(cell, block, shared);
            assert_eq!(held.get("title").as_deref(), Some(&text("shared")));
            assert_eq!(field_of(shared, "title"), text("shared"));
            aura_direct_release_value(shared);
        }
    });
}

#[test]
fn a_lend_reports_what_it_cannot_put_in_place() {
    let message = runtime_failure(|| {
        let (_held, block, cell) = held_book("LentWrong", FIRST_TEST_ACCESS + 904);
        // SAFETY: as above.
        unsafe { aura_direct_instance_end_inline(cell, block, boxed_value(int64(1))) };
    });
    assert!(
        message.contains("does not fit a field of type `LentWrongBook`"),
        "{message}"
    );
    for null_box in [false, true] {
        let message = runtime_failure(move || {
            let (_held, block, cell) = held_book("LentWrong", FIRST_TEST_ACCESS + 904);
            // SAFETY: a null pointer is refused before anything is read.
            unsafe {
                if null_box {
                    aura_direct_instance_end_inline(cell, block, std::ptr::null_mut());
                } else {
                    aura_direct_instance_lend_inline(cell, std::ptr::null_mut());
                }
            }
        });
        assert!(message.contains("null field value"), "{message}");
    }
}

#[test]
fn an_object_of_a_generic_class_in_a_field_reads_in_the_layout_of_its_own_type() {
    let class = |params: &[&str], fields: Vec<(&str, Type)>| ClassDefinition {
        type_params: params.iter().map(|name| name.to_string()).collect(),
        fields: fields
            .into_iter()
            .map(|(name, ty)| (name.to_string(), ty))
            .collect(),
    };
    let cell = |argument: &str| Type::Named("UseCell".to_string(), vec![Type::named(argument)]);
    let env = LayoutEnv {
        classes: [
            (
                "UseCell".to_string(),
                class(&["T"], vec![("value", Type::TypeParam("T".to_string()))]),
            ),
            (
                "UsePair".to_string(),
                class(&[], vec![("number", cell("int64")), ("label", cell("str"))]),
            ),
        ]
        .into(),
        enums: Default::default(),
    };
    let register = |ty: &Type, access: u32| {
        let descriptor = encode_descriptor(ty, &env).expect("a layout");
        register_class_layout(&descriptor, FIRST_TEST_ACCESS + access).expect("a class layout")
    };
    // Both uses have the class name `UseCell`; only the type tells them apart.
    let number = register(&cell("int64"), 950);
    let label = register(&cell("str"), 951);
    let pair = register(&Type::named("UsePair"), 952);
    for (field, own) in [("number", number), ("label", label)] {
        let (_, id) = pair.path(&[field]).expect("the pair has the field");
        let nested = pair.nested_class(id).expect("the use has a layout");
        assert!(std::ptr::eq(nested, own), "{field}");
    }
}

/// A method that only reads an object in a dict gets a box that borrows the
/// object's block. One that keeps the box keeps a copy.
#[test]
fn a_read_of_a_dict_entry_borrows_the_instance_where_the_dict_keeps_it() {
    use crate::native_runtime::{
        aura_direct_end_shadow, aura_direct_map_empty, aura_direct_map_get_shadow,
        aura_direct_map_insert_in_place, SHADOW_REFERENCE,
    };
    in_task(|| {
        let access = FIRST_TEST_ACCESS + 910;
        let book = Value::Instance(InstanceValue {
            class_name: layout("DictLoan", access).runtime_name(),
            fields: InstanceFields::Typed(typed_book("DictLoan", access)),
        });
        let block_of = |boxed: *mut OpaqueValue| {
            // SAFETY: the box is live.
            match unsafe { &*(*boxed).value.get() } {
                Value::Instance(InstanceValue {
                    fields: InstanceFields::Typed(fields),
                    ..
                }) => fields.data() as usize,
                other => panic!("an instance in its layout, not {other:?}"),
            }
        };
        let map = aura_direct_map_empty();
        aura_direct_map_insert_in_place(map, boxed_value(text("a")), boxed_value(book.clone()));
        let key = boxed_value(text("a"));
        // SAFETY: each box is live until the call that ends or releases it.
        unsafe {
            let first = aura_direct_map_get_shadow(map, key);
            let second = aura_direct_map_get_shadow(map, key);
            let header = &*first;
            assert_eq!(
                header.ref_count.load(Ordering::Acquire),
                SHADOW_REFERENCE + 1
            );
            assert_eq!(header.list_access.load(Ordering::Relaxed), access);
            assert_eq!(header.list_elements.get(), block_of(first));
            // Both read the one block the entry has.
            assert_eq!(block_of(first), block_of(second));
            assert_eq!(value_ref(first), book);
            aura_direct_end_shadow(second);
            aura_direct_retain_value(first);
            let lent_block = block_of(first);
            aura_direct_end_shadow(first);
            assert_eq!(header.ref_count.load(Ordering::Acquire), 1);
            assert_ne!(block_of(first), lent_block);
            assert_eq!(header.list_elements.get(), block_of(first));
            assert_eq!(value_ref(first), book);
            aura_direct_release_value(first);
            // Another dict that shares the entries makes the read a copy.
            let shared = boxed_value(value_ref(map));
            let copy = aura_direct_map_get_shadow(map, key);
            assert_eq!((*copy).ref_count.load(Ordering::Acquire), 1);
            assert_eq!(value_ref(copy), book);
            for boxed in [copy, shared, key] {
                aura_direct_release_value(boxed);
            }
            let Value::Map(kept) = value_ref(map) else {
                panic!("a dict");
            };
            assert_eq!(kept.entries.value_of(&text("a")), Some(&book));
            aura_direct_release_value(map);
        }
    });
}

/// The positions `aura_direct_vec_field_order` gives for `elements`, or
/// nothing when the caller has to sort them another way.
fn field_order_of(elements: &ListElements, spec: &str, reverse: bool) -> Vec<i64> {
    let list = boxed_value(Value::Vec(VecValue {
        element_type: crate::runtime_value::SharedType::named("Book"),
        elements: elements.clone(),
        str_view: Default::default(),
    }));
    let spec = boxed_value(text(spec));
    let order = aura_direct_vec_field_order(list, spec, i64::from(reverse));
    let Value::Vec(positions) = (unsafe { value_ref(order) }) else {
        panic!("a list of positions");
    };
    let ListElements::Int64(positions) = positions.elements else {
        panic!("positions are numbers");
    };
    for value in [list, spec, order] {
        unsafe { aura_direct_release_value(value) };
    }
    positions.to_vec()
}

#[test]
fn instances_in_their_layouts_sort_by_their_fields() {
    in_task(|| {
        let prefix = "FieldOrder";
        let layout = layout(prefix, FIRST_TEST_ACCESS + 0x7a00);
        let class = format!("{prefix}Book");
        let book = |small: i64, title: &str, ratio: f64, count: i64| {
            let mut fields = book_fields(prefix);
            fields.insert("small".to_string(), int32(small));
            fields.insert("title".to_string(), text(title));
            fields.insert("ratio".to_string(), Value::Float(ratio));
            fields.insert("meta".to_string(), meta(prefix, title, count));
            TypedFields::from_map(layout, fields).expect("every field fits")
        };
        let rows = [
            (2, "b", 0.5, 1),
            (-1, "z", 0.25, 5),
            (2, "a longer title", -2.0, 1),
            (2, "a longer titl", 0.5, 0),
        ];
        let mut values = rows
            .iter()
            .map(|(small, title, ratio, count)| {
                instance(
                    &class,
                    InstanceFields::Typed(book(*small, title, *ratio, *count)),
                )
            })
            .collect::<Vec<_>>();
        let books = ListElements::from(values.clone());
        for (spec, order, reversed) in [
            ("i:small,s:title", [1, 3, 2, 0], [0, 2, 3, 1]),
            ("f:ratio,i:meta.count", [2, 1, 3, 0], [0, 3, 1, 2]),
            ("b:flag,s:meta.name", [3, 2, 0, 1], [1, 0, 2, 3]),
        ] {
            assert_eq!(field_order_of(&books, spec, false), order, "{spec}");
            assert_eq!(field_order_of(&books, spec, true), reversed, "{spec}");
        }
        // Fields that are missing, or of another kind than the list says.
        for spec in [
            "i:missing",
            "i:title",
            "s:small",
            "s:items",
            "u:flag",
            "u:small",
        ] {
            assert!(field_order_of(&books, spec, false).is_empty(), "{spec}");
        }
        // An instance with a map of its fields sorts beside the others, but
        // one that holds another in its layout does not.
        let mut mapped = book_fields(prefix);
        mapped.insert("small".to_string(), int32(1));
        values.push(instance(&class, mapped.into()));
        let mixed = ListElements::from(values.clone());
        assert_eq!(field_order_of(&mixed, "i:small", false), [1, 4, 0, 2, 3]);
        let inner = instance(&class, InstanceFields::Typed(book(1, "inner", 0.0, 0)));
        let holder = instance(
            "Holder",
            BTreeMap::from([("book".to_string(), inner)]).into(),
        );
        let holders = ListElements::from(vec![holder; 2]);
        assert!(field_order_of(&holders, "i:book.small", false).is_empty());
        // A text that was moved out leaves the list to the caller.
        let mut emptied = book(0, "gone", 0.0, 0);
        assert_eq!(emptied.take_path(&["title"]), Some(Some(text("gone"))));
        values.push(instance(&class, InstanceFields::Typed(emptied)));
        let emptied = ListElements::from(values);
        assert!(field_order_of(&emptied, "s:title", false).is_empty());
    });
}

#[test]
fn instances_a_list_keeps_in_place_sort_by_their_fields() {
    in_task(|| {
        let prefix = "FieldOrderInPlace";
        let meta = register_class_layout(descriptor(prefix, "Meta"), FIRST_TEST_ACCESS + 0x7a01)
            .expect("the class is laid out");
        let list = meta_list(prefix);
        for (name, count) in [("b", 2), ("a", 2), ("c", 1)] {
            push_meta(list, cell_of(meta), name, count);
        }
        let elements = list_elements(list);
        assert!(matches!(elements, ListElements::Instances(_)));
        assert_eq!(
            field_order_of(&elements, "i:count,s:name", false),
            [2, 1, 0]
        );
        unsafe { aura_direct_release_value(list) };
    });
}

#[test]
fn a_field_sort_needs_its_fields_as_text() {
    let message = runtime_failure(|| {
        let list = boxed_value(ints(&[2, 1]));
        aura_direct_vec_field_order(list, boxed_value(int64(1)), 0);
    });
    assert!(
        message.contains("the fields of a sort must be a `str`"),
        "{message}"
    );
}
