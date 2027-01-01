//! The runtime side of plain records (typed-layout step 2c): registering
//! layouts, lists that keep records in place, and the helpers generated code
//! calls to box, unbox, read, append, and replace records.

use aura_core::layout::{encode_descriptor, ClassDefinition, EnumDefinition, LayoutEnv};
use aura_core::types::Type;

use super::{
    aura_direct_box_plain, aura_direct_instance_read_plain, aura_direct_register_plain_layouts,
    aura_direct_unbox_plain, aura_direct_value_slot_read_plain, aura_direct_vec_empty,
    aura_direct_vec_insert_plain, aura_direct_vec_insert_scalar, aura_direct_vec_pop_plain,
    aura_direct_vec_push_plain, aura_direct_vec_read_plain, aura_direct_vec_remove_plain,
    aura_direct_vec_remove_scalar, aura_direct_vec_set_plain, boxed_value, list_view_of,
    register_plain_layout, registered_plain_layout, value_mut, value_ref,
    with_direct_task_runtime_scope, with_task_runtime_error_capture, DirectPlainLayoutEntry,
    OpaqueValue, PlainLayout, PlainLayoutCell, UNREGISTERED_PLAIN_ACCESS,
};
use crate::list_elements::{ListElements, ListForm};
use crate::runtime_value::{
    run_lightweight_root_task, union_value, EnumVariantValue, InstanceValue, TupleValue, Value,
    VecValue,
};

/// The access codes these tests register under, far above the codes
/// layouts registered without one take and below the class codes.
const FIRST_TEST_ACCESS: u32 = 0x3000_0000;

fn record_env(name: &str) -> LayoutEnv {
    LayoutEnv {
        classes: [(
            name.to_string(),
            ClassDefinition {
                type_params: Vec::new(),
                fields: vec![
                    ("id".to_string(), Type::named("int32")),
                    ("weight".to_string(), Type::named("float64")),
                    ("on".to_string(), Type::named("bool")),
                ],
            },
        )]
        .into(),
        enums: Default::default(),
    }
}

fn record(name: &str, id: i64, weight: f64) -> Value {
    Value::Instance(InstanceValue {
        class_name: crate::runtime_value::RuntimeName::from(name.to_string()),
        fields: [
            (
                "id".to_string(),
                Value::Int(
                    crate::integer::IntegerValue::from_typed_signed(
                        i128::from(id),
                        crate::integer::IntegerKind::Int32,
                    )
                    .expect("the id fits int32"),
                ),
            ),
            ("weight".to_string(), Value::Float(weight)),
            ("on".to_string(), Value::Bool(id % 2 == 0)),
        ]
        .into(),
    })
}

/// A table entry for class `name`'s layout under `access`, with a cell and
/// a descriptor that live for the rest of the process.
fn entry(name: &str, access: u64) -> DirectPlainLayoutEntry {
    let descriptor: &'static str = Box::leak(
        encode_descriptor(&Type::named(name), &record_env(name))
            .expect("a layout")
            .into_boxed_str(),
    );
    DirectPlainLayoutEntry {
        cell: Box::leak(Box::new(PlainLayoutCell::new())),
        descriptor: descriptor.as_ptr(),
        len: descriptor.len(),
        access,
    }
}

/// Registers class `name` under `access` and returns its cell and layout.
fn registered(name: &str, access: u32) -> (*const PlainLayoutCell, &'static PlainLayout) {
    let entry = entry(name, u64::from(access));
    unsafe { aura_direct_register_plain_layouts(&entry, 1) };
    let layout = unsafe { registered_plain_layout(entry.cell) }.expect("the cell is filled");
    assert_eq!(layout.access(), access);
    (entry.cell, layout)
}

/// The layout bytes of `value`, in whole words.
fn encoded(layout: &PlainLayout, value: &Value) -> Vec<u64> {
    let mut words = vec![0u64; layout.stride_words()];
    unsafe { layout.write_checked(value, words.as_mut_ptr().cast()) }
        .expect("the value fits the layout");
    words
}

fn decoded(layout: &PlainLayout, words: &[u64]) -> Value {
    unsafe { layout.read(words.as_ptr().cast()) }
}

fn list_form(list: *mut OpaqueValue) -> u32 {
    let mut access = 0;
    unsafe {
        value_mut(list, |value| {
            access = list_view_of(value).0;
        })
    };
    access
}

/// `name | None`, with the index of `name` among its members.
fn optional(name: &str) -> (Type, usize) {
    let union = Type::normalize_union(
        vec![Type::named(name), Type::Unit],
        "main",
        &Default::default(),
    )
    .expect("the union is valid");
    let Type::Union(members) = &union else {
        panic!("two members make a union");
    };
    let index = members
        .members
        .iter()
        .position(|member| *member == Type::named(name))
        .expect("the record is a member");
    (union, index)
}

/// The message of the runtime error `work` stops with.
fn runtime_failure(work: impl FnOnce() + Send + 'static) -> String {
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

#[test]
fn a_full_list_of_records_grows_from_what_generated_code_left() {
    let name = "PlainTestGrowth";
    let (cell, layout) = registered(name, FIRST_TEST_ACCESS + 900);
    let stride = layout.stride_words();
    let view = super::direct_list_layout();
    let word = |list: *mut OpaqueValue, offset: i32| unsafe {
        *(list as *const u8).add(offset as usize).cast::<usize>()
    };
    let room = |list: *mut OpaqueValue| unsafe {
        *(list as *const u8)
            .add(view.capacity_offset as usize)
            .cast::<u32>() as usize
    };
    let push = |list: *mut OpaqueValue, id: i64| {
        let words = encoded(layout, &record(name, id, id as f64));
        unsafe { aura_direct_vec_push_plain(list, words.as_ptr().cast(), cell) };
    };
    // The way generated code appends while the view has room.
    let push_in_place = |list: *mut OpaqueValue, id: i64| {
        let words = encoded(layout, &record(name, id, id as f64));
        let len = word(list, view.len_offset);
        assert!(len < room(list));
        unsafe {
            let elements = word(list, view.elements_offset) as *mut u64;
            std::ptr::copy_nonoverlapping(words.as_ptr(), elements.add(len * stride), stride);
            *(list as *mut u8)
                .add(view.len_offset as usize)
                .cast::<usize>() = len + 1;
        }
    };
    let ids = |list: *mut OpaqueValue| {
        let Value::Vec(vector) = (unsafe { value_ref(list) }) else {
            panic!("a list stays a list");
        };
        vector.elements.to_vec()
    };
    let records = |ids: &[i64]| -> Vec<Value> {
        ids.iter().map(|id| record(name, *id, *id as f64)).collect()
    };

    let list = aura_direct_vec_empty();
    // The first record gives the list its form and room for four.
    push(list, 0);
    assert_eq!((word(list, view.len_offset), room(list)), (1, 4));
    for id in 1..4 {
        push_in_place(list, id);
    }
    // The list is full, so the call grows it, after taking in the three.
    push(list, 4);
    assert_eq!(word(list, view.len_offset), 5);
    assert!(room(list) >= 8);
    assert_eq!(list_form(list), FIRST_TEST_ACCESS + 900);
    assert_eq!(ids(list), records(&[0, 1, 2, 3, 4]));
    // A read took the room back, and the next call gives it back.
    push(list, 5);
    push_in_place(list, 6);
    // Two records popped in place are dropped before the next is added.
    unsafe {
        *(list as *mut u8)
            .add(view.len_offset as usize)
            .cast::<usize>() = 5
    };
    push(list, 7);
    assert_eq!(ids(list), records(&[0, 1, 2, 3, 4, 7]));
    // A list that shares its storage takes the general path, which copies.
    let copy = super::aura_direct_clone_value(list);
    push(list, 8);
    assert_eq!(ids(copy), records(&[0, 1, 2, 3, 4, 7]));
    assert_eq!(ids(list), records(&[0, 1, 2, 3, 4, 7, 8]));
    // So does a list another thread may read.
    unsafe { super::share_direct_value(copy) };
    push(copy, 9);
    assert_eq!(ids(copy), records(&[0, 1, 2, 3, 4, 7, 9]));
    unsafe {
        super::aura_direct_release_value(list);
        super::aura_direct_release_value(copy);
    }
}

#[test]
fn an_empty_list_takes_its_first_record_in_place() {
    let name = "PlainTestFirst";
    let (cell, layout) = registered(name, FIRST_TEST_ACCESS + 950);
    let view = super::direct_list_layout();
    let words_of = |list: *mut OpaqueValue| unsafe {
        let word = |offset: i32| *(list as *const u8).add(offset as usize).cast::<usize>();
        let room = *(list as *const u8)
            .add(view.capacity_offset as usize)
            .cast::<u32>();
        (word(view.len_offset), room, word(view.elements_offset))
    };
    let push = |list: *mut OpaqueValue, id: i64| {
        let words = encoded(layout, &record(name, id, id as f64));
        unsafe { aura_direct_vec_push_plain(list, words.as_ptr().cast(), cell) };
    };
    let first = |list: *mut OpaqueValue| {
        let mut words = vec![0u64; layout.stride_words()];
        unsafe { aura_direct_vec_read_plain(list, 0, 0, 0, words.as_mut_ptr().cast(), cell) };
        decoded(layout, &words)
    };
    let empty_of = |elements: ListElements| {
        boxed_value(Value::Vec(VecValue {
            element_type: crate::runtime_value::SharedType::from(Type::named(name)),
            elements,
            str_view: Default::default(),
        }))
    };

    // A new list keeps values, with no storage and no room in its view.
    // Its first record gives it the record's form, room for four, and a
    // view generated code appends the next three through.
    let list = aura_direct_vec_empty();
    assert_eq!(list_form(list), ListForm::Values.access());
    // A shape recorded for the empty list does not outlast its form.
    let shape = std::ptr::dangling_mut::<super::RuntimeTypeTag>();
    unsafe { &*list }
        .shape_tag
        .store(shape, std::sync::atomic::Ordering::Relaxed);
    push(list, 3);
    // The view names the form before any other call refreshes it.
    let header = unsafe { &*list };
    let relaxed = std::sync::atomic::Ordering::Relaxed;
    assert_eq!(header.list_access.load(relaxed), FIRST_TEST_ACCESS + 950);
    assert!(header.shape_tag.load(relaxed).is_null());
    let (len, room, elements) = words_of(list);
    assert_eq!((len, room), (1, 4));
    assert_ne!(elements, 0);
    assert_eq!(list_form(list), FIRST_TEST_ACCESS + 950);
    assert_eq!(first(list), record(name, 3, 3.0));

    // An empty list in another form takes the general path to the same
    // form, and so does one another thread may read.
    let scalars = empty_of(ListElements::Int64(Default::default()));
    push(scalars, 4);
    assert_eq!(list_form(scalars), FIRST_TEST_ACCESS + 950);
    assert_eq!(first(scalars), record(name, 4, 4.0));
    let shared = empty_of(ListElements::new());
    unsafe { super::share_direct_value(shared) };
    push(shared, 5);
    let Value::Vec(vector) = (unsafe { value_ref(shared) }) else {
        panic!("a list stays a list");
    };
    assert_eq!(vector.elements.form(), ListForm::Typed(layout.access()));
    assert_eq!(vector.elements.to_vec(), vec![record(name, 5, 5.0)]);
    // A list of values that holds one keeps its form.
    let mut one = ListElements::from(vec![record(name, 6, 6.0)]);
    one.values_mut();
    let values = empty_of(one);
    push(values, 7);
    assert_eq!(list_form(values), ListForm::Values.access());
    unsafe {
        for list in [list, scalars, shared, values] {
            super::aura_direct_release_value(list);
        }
    }
}

#[test]
fn registered_records_live_in_lists_and_cross_with_one_call() {
    let name = "PlainTestReadWrite";
    let (cell, layout) = registered(name, FIRST_TEST_ACCESS);
    // Registering again under the same code is a no-op.
    let (again, same) = registered(name, FIRST_TEST_ACCESS);
    assert!(std::ptr::eq(layout, same));
    assert_ne!(cell, again);

    let list = aura_direct_vec_empty();
    for id in 0..5 {
        let words = encoded(layout, &record(name, id, id as f64 / 2.0));
        unsafe { aura_direct_vec_push_plain(list, words.as_ptr().cast(), cell) };
    }
    assert_eq!(list_form(list), FIRST_TEST_ACCESS);

    let mut words = vec![0u64; layout.stride_words()];
    unsafe { aura_direct_vec_read_plain(list, -2, 0, 0, words.as_mut_ptr().cast(), cell) };
    assert_eq!(decoded(layout, &words), record(name, 3, 1.5));

    let replacement = encoded(layout, &record(name, 40, 9.0));
    unsafe { aura_direct_vec_set_plain(list, 1, 0, 0, replacement.as_ptr().cast(), cell) };
    unsafe { aura_direct_vec_read_plain(list, 1, 0, 0, words.as_mut_ptr().cast(), cell) };
    assert_eq!(decoded(layout, &words), record(name, 40, 9.0));
    let Value::Vec(vector) = (unsafe { value_ref(list) }) else {
        panic!("a list stays a list");
    };
    assert_eq!(vector.elements.len(), 5);
    assert_eq!(
        vector.elements.get(1).unwrap().into_owned(),
        record(name, 40, 9.0)
    );

    // A list that keeps the records as values reads them the same way.
    let mut elements = ListElements::from(vec![record(name, 7, 0.25)]);
    elements.values_mut();
    assert_eq!(elements.form(), ListForm::Values);
    let values = boxed_value(Value::Vec(VecValue {
        element_type: crate::runtime_value::SharedType::from(Type::named(name)),
        elements,
        str_view: Default::default(),
    }));
    unsafe { aura_direct_vec_read_plain(values, 0, 0, 0, words.as_mut_ptr().cast(), cell) };
    assert_eq!(decoded(layout, &words), record(name, 7, 0.25));
    // And stores one as a value.
    unsafe { aura_direct_vec_set_plain(values, 0, 0, 0, replacement.as_ptr().cast(), cell) };
    let Value::Vec(vector) = (unsafe { value_ref(values) }) else {
        panic!("a list stays a list");
    };
    assert_eq!(vector.elements.form(), ListForm::Values);
    assert_eq!(
        vector.elements.get(0).unwrap().into_owned(),
        record(name, 40, 9.0)
    );
    // And appends one as a value.
    unsafe { aura_direct_vec_push_plain(values, replacement.as_ptr().cast(), cell) };
    let Value::Vec(vector) = (unsafe { value_ref(values) }) else {
        panic!("a list stays a list");
    };
    assert_eq!(vector.elements.form(), ListForm::Values);
    assert_eq!(vector.elements.len(), 2);

    // A box is made from the bytes and read back into them.
    let boxed = unsafe { aura_direct_box_plain(replacement.as_ptr().cast(), cell) };
    assert_eq!(unsafe { value_ref(boxed) }, record(name, 40, 9.0));
    let mut unboxed = vec![0u64; layout.stride_words()];
    unsafe { aura_direct_unbox_plain(boxed, unboxed.as_mut_ptr().cast(), cell) };
    assert_eq!(decoded(layout, &unboxed), record(name, 40, 9.0));
    // And so is a value a dict keeps.
    let mut read = vec![0u64; layout.stride_words()];
    let kept = record(name, 41, 0.5);
    unsafe { aura_direct_value_slot_read_plain(&kept, read.as_mut_ptr().cast(), cell) };
    assert_eq!(decoded(layout, &read), kept);

    // A record field is read from an instance, an enum payload, or a
    // union's payload in place.
    let holder = boxed_value(Value::Instance(InstanceValue {
        class_name: crate::runtime_value::RuntimeName::from("Holder".to_string()),
        fields: [("best".to_string(), record(name, 2, 4.0))].into(),
    }));
    let field = b"best";
    unsafe {
        aura_direct_instance_read_plain(
            holder,
            field.as_ptr(),
            field.len(),
            words.as_mut_ptr().cast(),
            cell,
        )
    };
    assert_eq!(decoded(layout, &words), record(name, 2, 4.0));
    let variant = boxed_value(Value::EnumVariant(EnumVariantValue {
        enum_name: "Slot".to_string().into(),
        variant_name: "Full".to_string().into(),
        payloads: vec![record(name, 6, 1.0)].into(),
    }));
    let projection = b"__variant_payload_Full_0";
    unsafe {
        aura_direct_instance_read_plain(
            variant,
            projection.as_ptr(),
            projection.len(),
            words.as_mut_ptr().cast(),
            cell,
        )
    };
    assert_eq!(decoded(layout, &words), record(name, 6, 1.0));
    let (union_type, index) = optional(name);
    let union = boxed_value(union_value(union_type, index, record(name, 8, 2.0)));
    let projection = format!("__union_payload_{index}");
    unsafe {
        aura_direct_instance_read_plain(
            union,
            projection.as_ptr(),
            projection.len(),
            words.as_mut_ptr().cast(),
            cell,
        )
    };
    assert_eq!(decoded(layout, &words), record(name, 8, 2.0));
}

#[test]
fn registration_refuses_tables_codes_and_descriptors_it_cannot_honor() {
    // An empty table registers nothing and reads nothing.
    unsafe { aura_direct_register_plain_layouts(std::ptr::null(), 0) };
    let name = "PlainTestCodes";
    registered(name, FIRST_TEST_ACCESS + 10);
    let other = entry("PlainTestOtherCodes", 0);
    let other_descriptor = (other.descriptor as usize, other.len);
    type Case<'a> = (&'a str, Box<dyn FnOnce() + Send>);
    let cases: Vec<Case<'_>> = vec![
        (
            "direct runtime received a null plain layout table",
            Box::new(|| unsafe { aura_direct_register_plain_layouts(std::ptr::null(), 1) }),
        ),
        (
            "direct runtime received a null layout descriptor",
            Box::new(|| {
                let mut table = entry("PlainTestNull", u64::from(FIRST_TEST_ACCESS + 11));
                table.descriptor = std::ptr::null();
                unsafe { aura_direct_register_plain_layouts(&table, 1) }
            }),
        ),
        (
            "invalid plain layout: direct runtime received a null layout cell",
            Box::new(|| {
                let mut table = entry("PlainTestNullCell", u64::from(FIRST_TEST_ACCESS + 12));
                table.cell = std::ptr::null();
                unsafe { aura_direct_register_plain_layouts(&table, 1) }
            }),
        ),
        (
            "invalid plain layout: the layout is registered under access code 805306378, not 805306387",
            Box::new(|| {
                let table = entry("PlainTestCodes", u64::from(FIRST_TEST_ACCESS + 19));
                unsafe { aura_direct_register_plain_layouts(&table, 1) }
            }),
        ),
        (
            "invalid plain layout: access code 805306378 names another layout",
            Box::new(move || {
                let table = DirectPlainLayoutEntry {
                    cell: Box::leak(Box::new(PlainLayoutCell::new())),
                    descriptor: other_descriptor.0 as *const u8,
                    len: other_descriptor.1,
                    access: u64::from(FIRST_TEST_ACCESS + 10),
                };
                unsafe { aura_direct_register_plain_layouts(&table, 1) }
            }),
        ),
        (
            "invalid plain layout: 7 is not a plain layout access code",
            Box::new(|| {
                let table = entry("PlainTestLowCode", 7);
                unsafe { aura_direct_register_plain_layouts(&table, 1) }
            }),
        ),
        (
            "invalid plain layout: a layout descriptor is not UTF-8",
            Box::new(|| {
                let bytes: &'static [u8] = &[0xff, 0xfe];
                let table = DirectPlainLayoutEntry {
                    cell: Box::leak(Box::new(PlainLayoutCell::new())),
                    descriptor: bytes.as_ptr(),
                    len: bytes.len(),
                    access: u64::from(FIRST_TEST_ACCESS + 13),
                };
                unsafe { aura_direct_register_plain_layouts(&table, 1) }
            }),
        ),
    ];
    // `str` holds a handle, so it has no plain layout.
    assert_eq!(
        register_plain_layout(
            &encode_descriptor(&Type::named("str"), &LayoutEnv::default()).expect("a layout"),
            Some(FIRST_TEST_ACCESS + 14)
        )
        .err(),
        Some("`str` has no plain layout".to_string())
    );
    assert!(register_plain_layout("not a descriptor", None).is_err());
    for (expected, work) in cases {
        assert_eq!(runtime_failure(work), expected);
    }
}

#[test]
fn record_helpers_report_bad_cells_shapes_and_positions() {
    let name = "PlainTestErrors";
    let (cell, layout) = registered(name, FIRST_TEST_ACCESS + 20);
    let cell = cell as usize;
    let stride = layout.stride_words();
    let unregistered = Box::leak(Box::new(PlainLayoutCell::new())) as *const _ as usize;
    let list_of = move |ids: &[i64]| {
        boxed_value(Value::Vec(VecValue {
            element_type: crate::runtime_value::SharedType::from(Type::named(name)),
            elements: ids
                .iter()
                .map(|id| record(name, *id, 0.0))
                .collect::<Vec<_>>()
                .into(),
            str_view: Default::default(),
        })) as usize
    };
    type Case<'a> = (&'a str, Box<dyn FnOnce() + Send>);
    let cases: Vec<Case<'_>> = vec![
        (
            "direct runtime received a null layout cell",
            Box::new(move || unsafe {
                aura_direct_box_plain(vec![0u64; stride].as_ptr().cast(), std::ptr::null());
            }),
        ),
        (
            "a plain layout was used before it was registered",
            Box::new(move || unsafe {
                aura_direct_box_plain(
                    vec![0u64; stride].as_ptr().cast(),
                    unregistered as *const PlainLayoutCell,
                );
            }),
        ),
        (
            "a `str` value does not fit the layout of `PlainTestErrors`",
            Box::new(move || unsafe {
                let text = boxed_value(Value::String("x".to_string().into()));
                aura_direct_unbox_plain(
                    text,
                    vec![0u64; stride].as_mut_ptr().cast(),
                    cell as *const PlainLayoutCell,
                );
            }),
        ),
        (
            "list index `3` is out of bounds for length `2`",
            Box::new(move || unsafe {
                aura_direct_vec_read_plain(
                    list_of(&[1, 2]) as *mut OpaqueValue,
                    3,
                    0,
                    0,
                    vec![0u64; stride].as_mut_ptr().cast(),
                    cell as *const PlainLayoutCell,
                );
            }),
        ),
        (
            "list index `-3` is out of bounds for length `2`",
            Box::new(move || unsafe {
                let words = vec![0u64; stride];
                aura_direct_vec_set_plain(
                    list_of(&[1, 2]) as *mut OpaqueValue,
                    -3,
                    0,
                    0,
                    words.as_ptr().cast(),
                    cell as *const PlainLayoutCell,
                );
            }),
        ),
        (
            "a `str` value does not fit the layout of `PlainTestErrors`",
            Box::new(move || unsafe {
                let list = boxed_value(Value::Vec(VecValue {
                    element_type: crate::runtime_value::SharedType::from(Type::named(name)),
                    elements: vec![Value::String("x".to_string().into())].into(),
                    str_view: Default::default(),
                }));
                aura_direct_vec_read_plain(
                    list,
                    0,
                    0,
                    0,
                    vec![0u64; stride].as_mut_ptr().cast(),
                    cell as *const PlainLayoutCell,
                );
            }),
        ),
        (
            "a `str` value does not fit the layout of `PlainTestErrors`",
            Box::new(move || unsafe {
                let holder = boxed_value(Value::Instance(InstanceValue {
                    class_name: crate::runtime_value::RuntimeName::from("Holder".to_string()),
                    fields: [("best".to_string(), Value::String("x".to_string().into()))].into(),
                }));
                let field = b"best";
                aura_direct_instance_read_plain(
                    holder,
                    field.as_ptr(),
                    field.len(),
                    vec![0u64; stride].as_mut_ptr().cast(),
                    cell as *const PlainLayoutCell,
                );
            }),
        ),
        (
            "class `Holder` has no field `missing`",
            Box::new(move || unsafe {
                let holder = boxed_value(Value::Instance(InstanceValue {
                    class_name: crate::runtime_value::RuntimeName::from("Holder".to_string()),
                    fields: Default::default(),
                }));
                let field = b"missing";
                aura_direct_instance_read_plain(
                    holder,
                    field.as_ptr(),
                    field.len(),
                    vec![0u64; stride].as_mut_ptr().cast(),
                    cell as *const PlainLayoutCell,
                );
            }),
        ),
        (
            "cannot access field `best` on non-instance `integer`",
            Box::new(move || unsafe {
                let field = b"best";
                aura_direct_instance_read_plain(
                    boxed_value(Value::Int(crate::integer::IntegerValue::from_i64(1))),
                    field.as_ptr(),
                    field.len(),
                    vec![0u64; stride].as_mut_ptr().cast(),
                    cell as *const PlainLayoutCell,
                );
            }),
        ),
        (
            "enum payload projection does not select the active variant",
            Box::new(move || unsafe {
                let variant = boxed_value(Value::EnumVariant(EnumVariantValue {
                    enum_name: "Slot".to_string().into(),
                    variant_name: "Empty".to_string().into(),
                    payloads: Vec::new().into(),
                }));
                let projection = b"__variant_payload_Full_0";
                aura_direct_instance_read_plain(
                    variant,
                    projection.as_ptr(),
                    projection.len(),
                    vec![0u64; stride].as_mut_ptr().cast(),
                    cell as *const PlainLayoutCell,
                );
            }),
        ),
        (
            "union payload projection does not select the active member",
            Box::new(move || unsafe {
                let (union_type, index) = optional(name);
                let union = boxed_value(union_value(union_type, 1 - index, Value::Unit));
                let projection = format!("__union_payload_{index}");
                aura_direct_instance_read_plain(
                    union,
                    projection.as_ptr(),
                    projection.len(),
                    vec![0u64; stride].as_mut_ptr().cast(),
                    cell as *const PlainLayoutCell,
                );
            }),
        ),
    ];
    for (expected, work) in cases {
        assert_eq!(runtime_failure(work), expected);
    }
    assert_eq!(UNREGISTERED_PLAIN_ACCESS, u32::MAX);
}

#[test]
fn enums_of_scalars_lay_out_plain_and_cells_start_empty() {
    // An enum whose payloads are scalars needs no drop code, so it has a
    // plain layout of a tag and the payload.
    let env = LayoutEnv {
        classes: Default::default(),
        enums: [(
            "PlainTestSlot".to_string(),
            EnumDefinition {
                type_params: Vec::new(),
                variants: vec![
                    ("Empty".to_string(), Vec::new()),
                    ("Full".to_string(), vec![Type::named("int64")]),
                ],
            },
        )]
        .into(),
    };
    let layout = register_plain_layout(
        &encode_descriptor(&Type::named("PlainTestSlot"), &env).expect("a layout"),
        None,
    )
    .expect("the enum has a plain layout");
    for (variant, payloads) in [
        ("Empty", Vec::new()),
        (
            "Full",
            vec![Value::Int(crate::integer::IntegerValue::from_i64(5))],
        ),
    ] {
        let value = Value::EnumVariant(EnumVariantValue {
            enum_name: "PlainTestSlot".to_string().into(),
            variant_name: variant.to_string().into(),
            payloads: payloads.into(),
        });
        assert_eq!(decoded(layout, &encoded(layout, &value)), value);
    }

    let cell = PlainLayoutCell::default();
    assert_eq!(
        unsafe { registered_plain_layout(&cell) }.err(),
        Some("a plain layout was used before it was registered".to_string())
    );
}

#[test]
fn tuples_with_small_integers_and_unions_lay_out_plain() {
    let (union_type, int_index) = {
        let union = Type::normalize_union(
            vec![Type::named("int32"), Type::Unit],
            "main",
            &Default::default(),
        )
        .expect("the union is valid");
        let Type::Union(members) = &union else {
            panic!("two members make a union");
        };
        let index = members
            .members
            .iter()
            .position(|member| *member == Type::named("int32"))
            .expect("int32 is a member");
        (union, index)
    };
    let element_types = vec![
        Type::named("int8"),
        Type::named("uint16"),
        Type::Unit,
        union_type.clone(),
    ];
    let tuple_type = Type::Tuple(element_types.clone());
    let layout = register_plain_layout(
        &encode_descriptor(&tuple_type, &LayoutEnv::default()).expect("a layout"),
        None,
    )
    .expect("the tuple has a plain layout");
    let int = |value: i128, kind| {
        Value::Int(
            crate::integer::IntegerValue::from_signed(value)
                .with_runtime_kind(kind)
                .expect("the value fits"),
        )
    };
    let tuple = |small: i128, member: usize, payload: Value| {
        Value::Tuple(TupleValue {
            element_types: element_types.clone().into(),
            elements: vec![
                int(small, crate::integer::IntegerKind::Int8),
                int(300 + small, crate::integer::IntegerKind::Uint16),
                Value::Unit,
                union_value(union_type.clone(), member, payload),
            ],
        })
    };
    let values = vec![
        tuple(-5, int_index, int(7, crate::integer::IntegerKind::Int32)),
        tuple(6, 1 - int_index, Value::Unit),
    ];
    for value in &values {
        assert_eq!(decoded(layout, &encoded(layout, value)), *value);
    }
    // A registered tuple layout is found from a tuple value, so a list of
    // such tuples keeps them in place.
    let list = ListElements::from(values.clone());
    assert_eq!(list.form(), ListForm::Typed(layout.access()));
    assert_eq!(list.to_vec(), values);
}

#[test]
fn records_pop_off_a_list_with_one_call() {
    let name = "PlainTestPop";
    let (cell, layout) = registered(name, FIRST_TEST_ACCESS + 30);
    let list = aura_direct_vec_empty();
    for id in 0..3 {
        let words = encoded(layout, &record(name, id, id as f64));
        unsafe { aura_direct_vec_push_plain(list, words.as_ptr().cast(), cell) };
    }
    let mut words = vec![0u64; layout.stride_words()];
    unsafe { aura_direct_vec_pop_plain(list, words.as_mut_ptr().cast(), cell) };
    assert_eq!(decoded(layout, &words), record(name, 2, 2.0));
    assert_eq!(list_form(list), FIRST_TEST_ACCESS + 30);
    let Value::Vec(vector) = (unsafe { value_ref(list) }) else {
        panic!("a list stays a list");
    };
    assert_eq!(vector.elements.len(), 2);

    // A list that keeps the records as values pops one the same way.
    let mut elements = ListElements::from(vec![record(name, 7, 0.25), record(name, 8, 0.5)]);
    elements.values_mut();
    let values = boxed_value(Value::Vec(VecValue {
        element_type: crate::runtime_value::SharedType::from(Type::named(name)),
        elements,
        str_view: Default::default(),
    }));
    unsafe { aura_direct_vec_pop_plain(values, words.as_mut_ptr().cast(), cell) };
    assert_eq!(decoded(layout, &words), record(name, 8, 0.5));

    // An empty list traps as `pop()` does, and a value of another shape
    // traps before anything is written.
    let address = aura_direct_vec_empty() as usize;
    let cell_address = cell as usize;
    let failure = runtime_failure(move || {
        let mut words = [0u64; 4];
        unsafe {
            aura_direct_vec_pop_plain(
                address as *mut OpaqueValue,
                words.as_mut_ptr().cast(),
                cell_address as *const PlainLayoutCell,
            )
        };
    });
    assert!(
        failure.contains("out of bounds for length `0`"),
        "{failure}"
    );
    let other = boxed_value(Value::Vec(VecValue {
        element_type: crate::runtime_value::SharedType::from(Type::named(name)),
        elements: ListElements::from(vec![Value::Bool(true)]),
        str_view: Default::default(),
    })) as usize;
    let failure = runtime_failure(move || {
        let mut words = [0u64; 4];
        unsafe {
            aura_direct_vec_pop_plain(
                other as *mut OpaqueValue,
                words.as_mut_ptr().cast(),
                cell_address as *const PlainLayoutCell,
            )
        };
    });
    assert!(!failure.is_empty());
}

fn in_task(work: impl FnOnce() + Send + 'static) {
    run_lightweight_root_task(move || {
        with_direct_task_runtime_scope(|| {
            work();
            Ok(Value::Unit)
        })
    })
    .expect("the work runs");
}

/// The cell of the layout of a class of two `int64` fields.
fn int_pairs() -> &'static PlainLayoutCell {
    let name = "PlainTestEdge";
    let env = LayoutEnv {
        classes: [(
            name.to_string(),
            ClassDefinition {
                type_params: Vec::new(),
                fields: ["from", "to"]
                    .map(|field| (field.to_string(), Type::named("int64")))
                    .to_vec(),
            },
        )]
        .into(),
        enums: Default::default(),
    };
    let descriptor = encode_descriptor(&Type::named(name), &env).expect("a layout");
    let cell: &'static PlainLayoutCell = Box::leak(Box::new(PlainLayoutCell::new()));
    unsafe {
        crate::native_runtime::celled_plain_layout(
            cell,
            descriptor.as_bytes(),
            FIRST_TEST_ACCESS + 905,
        )
    }
    .expect("registered");
    cell
}

fn pairs_list(pairs: &[(i64, i64)], cell: *const PlainLayoutCell) -> *mut OpaqueValue {
    let list = aura_direct_vec_empty();
    for (from, to) in pairs {
        let words = [*from, *to];
        unsafe { aura_direct_vec_push_plain(list, words.as_ptr().cast(), cell) };
    }
    list
}

/// A loop of appends into empty rows takes the records in one call. A row
/// index out of range stops at the first record that has one.
#[test]
fn rows_take_the_records_a_list_groups_by_a_field() {
    use super::{
        aura_direct_release_value, aura_direct_rows_add, aura_direct_rows_group,
        aura_direct_rows_len, aura_direct_rows_new, aura_direct_rows_window,
    };
    in_task(|| {
        let cell = int_pairs();
        let table = aura_direct_rows_new(1);
        for _ in 0..3 {
            unsafe { aura_direct_rows_add(table) };
        }
        assert_eq!(unsafe { aura_direct_rows_len(table) }, 3);
        let list = pairs_list(&[(2, 7), (0, 8), (-1, 9)], cell);
        let row = |index: i64| unsafe {
            let mut window = [0usize; 3];
            let at = aura_direct_rows_window(table, index, 1, 1, window.as_mut_ptr());
            let slots = std::slice::from_raw_parts(window[1] as *const u64, window[0] * 2);
            let words = (window[2] as *const u64).add(slots[at * 2] as usize);
            std::slice::from_raw_parts(words, slots[at * 2 + 1] as usize).to_vec()
        };
        unsafe {
            assert_eq!(aura_direct_rows_group(table, list, cell, 0, 1, 1, 1), 3);
            assert_eq!([row(0), row(1), row(2)], [vec![8], vec![], vec![7, 9]]);
            // Rows that hold records take the ordinary loop.
            assert_eq!(aura_direct_rows_group(table, list, cell, 0, 1, 1, 1), 0);
            // So does a list of another form.
            let texts = boxed_value(Value::Vec(VecValue::new(
                Type::named("str"),
                ListElements::from(vec![Value::string("a")]),
            )));
            assert_eq!(aura_direct_rows_group(table, texts, cell, 0, 1, 1, 1), 0);
            for boxed in [texts, list, table] {
                aura_direct_release_value(boxed);
            }
        }
    });
    let message = runtime_failure(|| {
        let cell = int_pairs();
        let table = aura_direct_rows_new(1);
        unsafe { aura_direct_rows_add(table) };
        let list = pairs_list(&[(0, 1), (4, 2)], cell);
        unsafe { aura_direct_rows_group(table, list, cell, 0, 1, 1, 1) };
    });
    assert!(
        message.contains("list index `4` is out of bounds for length `1`"),
        "{message}"
    );
}

fn list_of(name: &str, elements: ListElements) -> *mut OpaqueValue {
    boxed_value(Value::Vec(VecValue {
        element_type: crate::runtime_value::SharedType::from(Type::named(name)),
        elements,
        str_view: Default::default(),
    }))
}

fn elements_of(list: *mut OpaqueValue) -> Vec<Value> {
    let Value::Vec(vector) = (unsafe { value_ref(list) }) else {
        panic!("a list stays a list");
    };
    vector.elements.to_vec()
}

#[test]
fn records_go_into_and_out_of_the_middle_of_a_list() {
    let name = "PlainTestMiddle";
    let (cell, layout) = registered(name, FIRST_TEST_ACCESS + 31);
    let word = |id: i64| encoded(layout, &record(name, id, id as f64));
    let insert = |list, index, id| unsafe {
        aura_direct_vec_insert_plain(list, index, word(id).as_ptr().cast(), cell)
    };
    let remove = |list, index| {
        let mut words = vec![0u64; layout.stride_words()];
        unsafe { aura_direct_vec_remove_plain(list, index, words.as_mut_ptr().cast(), cell) };
        decoded(layout, &words)
    };
    let records = |ids: &[i64]| {
        ids.iter()
            .map(|id| record(name, *id, *id as f64))
            .collect::<Vec<_>>()
    };

    // A list that keeps the records in place, and one that keeps values.
    let mut as_values = ListElements::from(records(&[1, 3]));
    as_values.values_mut();
    for list in [
        list_of(name, ListElements::from(records(&[1, 3]))),
        list_of(name, as_values),
    ] {
        insert(list, 1, 2);
        insert(list, 0, 0);
        insert(list, 4, 4);
        insert(list, -1, 9);
        assert_eq!(elements_of(list), records(&[0, 1, 2, 3, 9, 4]));
        assert_eq!(remove(list, 4), record(name, 9, 9.0));
        assert_eq!(remove(list, -1), record(name, 4, 4.0));
        assert_eq!(remove(list, 0), record(name, 0, 0.0));
        assert_eq!(elements_of(list), records(&[1, 2, 3]));
    }
    // An empty list takes its first record in place.
    let empty = aura_direct_vec_empty();
    insert(empty, 0, 5);
    assert_eq!(list_form(empty), FIRST_TEST_ACCESS + 31);

    let (list, cell) = (empty as usize, cell as usize);
    let failure = runtime_failure(move || {
        let mut words = [0u64; 4];
        unsafe {
            aura_direct_vec_remove_plain(
                list as *mut OpaqueValue,
                1,
                words.as_mut_ptr().cast(),
                cell as *const PlainLayoutCell,
            )
        };
    });
    assert!(
        failure.contains("list pop index `1` is out of bounds for length `1`"),
        "{failure}"
    );
}

#[test]
fn scalars_and_none_go_into_and_out_of_the_middle_of_a_list() {
    use super::{DirectScalarKind, DIRECT_NONE_KIND};
    let int = |value: i64| Value::Int(crate::integer::IntegerValue::from_i64(value));
    let kind = DirectScalarKind::Int64 as i64;
    let list = list_of("int64", ListElements::from(vec![int(1), int(3)]));
    aura_direct_vec_insert_scalar(list, 1, 2, kind);
    aura_direct_vec_insert_scalar(list, -3, -7, kind);
    assert_eq!(elements_of(list), vec![int(-7), int(1), int(2), int(3)]);
    assert_eq!(aura_direct_vec_remove_scalar(list, 0, kind), -7);
    assert_eq!(aura_direct_vec_remove_scalar(list, -1, kind), 3);
    assert_eq!(elements_of(list), vec![int(1), int(2)]);

    let nothing = list_of("None", ListElements::from(vec![Value::Unit]));
    aura_direct_vec_insert_scalar(nothing, 0, 0, DIRECT_NONE_KIND);
    assert_eq!(elements_of(nothing), vec![Value::Unit, Value::Unit]);
    assert_eq!(
        aura_direct_vec_remove_scalar(nothing, 1, DIRECT_NONE_KIND),
        0
    );
    assert_eq!(elements_of(nothing), vec![Value::Unit]);

    let list = list as usize;
    let failure = runtime_failure(move || {
        aura_direct_vec_remove_scalar(list as *mut OpaqueValue, -3, kind);
    });
    assert!(
        failure.contains("list pop index `-3` is out of bounds for length `2`"),
        "{failure}"
    );
}

#[test]
fn a_variant_leaves_the_bytes_it_does_not_use_zero() {
    let ty = Type::named("PlainTestShape");
    let env = LayoutEnv {
        classes: Default::default(),
        enums: [(
            "PlainTestShape".to_string(),
            EnumDefinition {
                type_params: Vec::new(),
                variants: vec![
                    ("Wide".to_string(), vec![Type::named("int64"); 2]),
                    ("Dot".to_string(), Vec::new()),
                ],
            },
        )]
        .into(),
    };
    let descriptor = encode_descriptor(&ty, &env).expect("a layout");
    let access = FIRST_TEST_ACCESS + 32;
    let layout = register_plain_layout(&descriptor, Some(access)).expect("it registers");
    let dot = Value::EnumVariant(EnumVariantValue {
        enum_name: "PlainTestShape".into(),
        variant_name: "Dot".into(),
        payloads: Vec::new().into(),
    });
    let mut words = vec![u64::MAX; layout.stride_words()];
    unsafe { layout.write_checked(&dot, words.as_mut_ptr().cast()) }.expect("it fits");
    let fresh = encoded(layout, &dot);
    assert_eq!(words, fresh, "equal values have equal words");
    // The enum's name finds its layout, so a list keeps the values in place.
    let list = ListElements::from(vec![dot]);
    assert_eq!(list.form(), ListForm::Typed(access));
}

/// The layouts of enum `name`, as a value in words and as a box.
fn enum_cells(
    name: &str,
    access: u32,
) -> (
    *const PlainLayoutCell,
    &'static PlainLayout,
    *const super::EnumLayoutCell,
) {
    let env = LayoutEnv {
        classes: Default::default(),
        enums: [(
            name.to_string(),
            EnumDefinition {
                type_params: Vec::new(),
                variants: vec![
                    (
                        "Wide".to_string(),
                        ["int64", "float64", "bool", "int32"]
                            .map(Type::named)
                            .to_vec(),
                    ),
                    ("Count".to_string(), vec![Type::named("int64")]),
                    ("Dot".to_string(), Vec::new()),
                ],
            },
        )]
        .into(),
    };
    let ty = Type::named(name);
    let descriptor: &'static str = Box::leak(
        encode_descriptor(&ty, &env)
            .expect("a layout")
            .into_boxed_str(),
    );
    let entry = DirectPlainLayoutEntry {
        cell: Box::leak(Box::new(PlainLayoutCell::new())),
        descriptor: descriptor.as_ptr(),
        len: descriptor.len(),
        access: u64::from(access),
    };
    unsafe { aura_direct_register_plain_layouts(&entry, 1) };
    let layout = unsafe { registered_plain_layout(entry.cell) }.expect("the cell is filled");
    let variants: &'static super::EnumLayoutCell =
        Box::leak(Box::new(super::EnumLayoutCell::new()));
    unsafe {
        super::enum_layouts::celled_enum_layout(
            variants,
            descriptor.as_bytes(),
            super::FIRST_ENUM_ACCESS + access - FIRST_TEST_ACCESS + 700,
        )
    }
    .expect("the same bytes lay out the enum's box");
    (entry.cell, layout, variants)
}

#[test]
fn an_enum_in_words_goes_into_its_box_and_back_with_one_copy() {
    use super::{aura_direct_box_enum, aura_direct_release_value, aura_direct_unbox_enum};
    let name = "PlainTestBoxedEnum";
    let (cell, layout, variants) = enum_cells(name, FIRST_TEST_ACCESS + 33);
    let int = |value: i64| Value::Int(crate::integer::IntegerValue::from_i64(value));
    let small = Value::Int(
        crate::integer::IntegerValue::from_typed_signed(-9, crate::integer::IntegerKind::Int32)
            .expect("it fits int32"),
    );
    let variant = |variant_name: &str, payloads: Vec<Value>| {
        Value::EnumVariant(EnumVariantValue {
            enum_name: name.into(),
            variant_name: variant_name.to_string().into(),
            payloads: payloads.into(),
        })
    };
    let values = [
        variant(
            "Wide",
            vec![int(i64::MIN), Value::Float(-0.5), Value::Bool(true), small],
        ),
        variant("Count", vec![int(7)]),
        variant("Count", vec![int(1 << 40)]),
        variant("Dot", Vec::new()),
    ];
    for value in &values {
        let words = encoded(layout, value);
        let boxed = unsafe { aura_direct_box_enum(words.as_ptr().cast(), variants) };
        assert_eq!(unsafe { value_ref(boxed) }, *value);
        // Out of the box as it lies, and out of one that holds a value.
        for source in [boxed, boxed_value(value.clone())] {
            let mut read = vec![u64::MAX; layout.stride_words()];
            unsafe { aura_direct_unbox_enum(source, read.as_mut_ptr().cast(), cell, variants) };
            assert_eq!(read, words, "{value:?}");
            unsafe { aura_direct_release_value(source) };
        }
    }
    // Every value without payloads, and a small number, is one shared box.
    for value in [&values[1], &values[3]] {
        let words = encoded(layout, value);
        let boxes = [(); 2]
            .map(|()| unsafe { aura_direct_box_enum(words.as_ptr().cast(), variants) } as usize);
        assert_eq!(boxes[0], boxes[1]);
    }

    let cells = (cell as usize, variants as usize);
    let failure = runtime_failure(move || {
        let mut words = [0u64; 8];
        unsafe {
            aura_direct_unbox_enum(
                boxed_value(Value::Bool(true)),
                words.as_mut_ptr().cast(),
                cells.0 as *const PlainLayoutCell,
                cells.1 as *const super::EnumLayoutCell,
            )
        };
    });
    assert!(!failure.is_empty());
    let failure = runtime_failure(move || {
        let words = [0u64; 8];
        unsafe { aura_direct_box_enum(words.as_ptr().cast(), std::ptr::null()) };
    });
    assert!(failure.contains("null layout cell"), "{failure}");
}

#[test]
fn a_loop_over_a_set_of_scalars_reads_bits() {
    use super::{
        aura_direct_set_empty, aura_direct_set_index_scalar, aura_direct_set_insert_in_place,
    };
    let kind = super::DirectScalarKind::Int64 as i64;
    let set = aura_direct_set_empty() as usize;
    let next = move |index: i64| {
        let mut bits = -1;
        let set = set as *mut OpaqueValue;
        (
            unsafe { aura_direct_set_index_scalar(set, index, kind, &mut bits) },
            bits,
        )
    };
    assert_eq!(next(0), (0, 0));
    for value in [5, -6] {
        let value = Value::Int(crate::integer::IntegerValue::from_i64(value));
        aura_direct_set_insert_in_place(set as *mut OpaqueValue, boxed_value(value));
    }
    assert_eq!([next(0), next(1), next(2)], [(1, 5), (1, -6), (0, 0)]);
    let failure = runtime_failure(move || {
        next(-1);
    });
    assert!(failure.contains("cannot be negative"), "{failure}");
}

/// A queue takes and gives a plain record as its words. A receive says
/// whether an item came, and takes one that was sent as a value too.
#[test]
fn a_queue_passes_plain_records_as_their_words() {
    use super::{
        aura_direct_channel_close, aura_direct_channel_new,
        aura_direct_channel_recv_in_task_group_item_plain, aura_direct_channel_recv_item,
        aura_direct_channel_recv_item_plain,
        aura_direct_channel_recv_with_registered_producers_item_plain,
        aura_direct_channel_send_discarded, aura_direct_channel_send_discarded_plain,
        aura_direct_task_group_cancel, aura_direct_task_group_new,
    };
    in_task(|| {
        let name = "PlainQueueRecord";
        let (cell, layout) = registered(name, FIRST_TEST_ACCESS + 960);
        let queue = aura_direct_channel_new(std::ptr::null_mut());
        let group = aura_direct_task_group_new();
        let send = |id| {
            let words = encoded(layout, &record(name, id, 0.5));
            unsafe { aura_direct_channel_send_discarded_plain(queue, words.as_ptr().cast(), cell) };
        };
        type Receive =
            fn(*mut OpaqueValue, *mut OpaqueValue, *mut u8, *const PlainLayoutCell) -> i64;
        let receives: [Receive; 3] = [
            |queue, _, dst, cell| unsafe { aura_direct_channel_recv_item_plain(queue, dst, cell) },
            |queue, group, dst, cell| unsafe {
                aura_direct_channel_recv_in_task_group_item_plain(queue, group, dst, cell)
            },
            |queue, _, dst, cell| unsafe {
                aura_direct_channel_recv_with_registered_producers_item_plain(queue, dst, cell)
            },
        ];
        let mut words = vec![0u64; layout.stride_words()];
        for (id, receive) in receives.iter().enumerate() {
            let id = id as i64;
            send(id);
            aura_direct_channel_send_discarded(queue, boxed_value(record(name, id + 10, 1.5)));
            for (id, weight) in [(id, 0.5), (id + 10, 1.5)] {
                assert_eq!(receive(queue, group, words.as_mut_ptr().cast(), cell), 1);
                assert_eq!(decoded(layout, &words), record(name, id, weight));
            }
        }

        // An item sent as words reaches a receiver of values.
        send(5);
        let boxed = aura_direct_channel_recv_item(queue);
        assert_eq!(unsafe { value_ref(boxed) }, record(name, 5, 0.5));
        unsafe { super::aura_direct_release_value(boxed) };

        // A closed queue gives what it holds and then nothing, and drops
        // what is sent to it.
        send(6);
        unsafe { super::aura_direct_release_value(aura_direct_channel_close(queue)) };
        send(7);
        assert_eq!(
            receives[0](queue, group, words.as_mut_ptr().cast(), cell),
            1
        );
        assert_eq!(decoded(layout, &words), record(name, 6, 0.5));
        for receive in receives {
            assert_eq!(receive(queue, group, words.as_mut_ptr().cast(), cell), 0);
        }

        // A cancelled group ends its receive without an item.
        let empty = aura_direct_channel_new(std::ptr::null_mut());
        unsafe { super::aura_direct_release_value(aura_direct_task_group_cancel(group)) };
        assert_eq!(
            receives[1](empty, group, words.as_mut_ptr().cast(), cell),
            0
        );
        for value in [queue, empty, group] {
            unsafe { super::aura_direct_release_value(value) };
        }
    });
}

/// A put of a plain record into a full queue waits for room like any other.
#[test]
fn a_put_of_a_plain_record_waits_for_room() {
    use super::{
        aura_direct_channel_recv_item_plain, aura_direct_channel_send_discarded_plain,
        aura_direct_release_value,
    };
    let name = "PlainQueueFull";
    let (cell, layout) = registered(name, FIRST_TEST_ACCESS + 961);
    let cell = cell as usize;
    in_task(move || {
        let channel = crate::runtime_value::ChannelValue::with_capacity(1);
        let sent = channel.clone();
        let sender = crate::runtime_value::spawn_lightweight_task(move || {
            with_direct_task_runtime_scope(|| {
                let queue = boxed_value(Value::Channel(sent));
                for id in 0..3 {
                    let words = encoded(layout, &record(name, id, 2.0));
                    unsafe {
                        aura_direct_channel_send_discarded_plain(
                            queue,
                            words.as_ptr().cast(),
                            cell as *const PlainLayoutCell,
                        )
                    };
                }
                unsafe { aura_direct_release_value(queue) };
                Ok(Value::Unit)
            })
        })
        .expect("the sender starts");
        let queue = boxed_value(Value::Channel(channel));
        let mut words = vec![0u64; layout.stride_words()];
        for id in 0..3 {
            let received = unsafe {
                aura_direct_channel_recv_item_plain(
                    queue,
                    words.as_mut_ptr().cast(),
                    cell as *const PlainLayoutCell,
                )
            };
            assert_eq!(received, 1);
            assert_eq!(decoded(layout, &words), record(name, id, 2.0));
        }
        sender
            .wait_result_with_cancellation(None, None)
            .expect("the sender ends");
        unsafe { aura_direct_release_value(queue) };
    });
}
