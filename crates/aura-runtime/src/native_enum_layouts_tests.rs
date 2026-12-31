//! Enum variants in their typed layouts (typed-layout step 2f): the
//! layouts, the payloads of one variant, and the helpers generated code and
//! the rest of the runtime reach them through.

use std::borrow::Cow;
use std::sync::atomic::{AtomicUsize, Ordering};

use aura_core::layout::{
    encode_descriptor, encode_layouts, EnumDefinition, LayoutBuilder, LayoutEnv,
};
use aura_core::types::Type;

use super::{
    celled_enum_layout, register_enum_layout, registered_enum_layout, EnumLayout, EnumLayoutCell,
    TypedPayloads, FIRST_ENUM_ACCESS,
};
use crate::collection_index::hash_value;
use crate::integer::{IntegerKind, IntegerValue};
use crate::native_runtime::{
    aura_direct_enum_new_typed, aura_direct_enum_new_typed_boxes, aura_direct_enum_unit_cell,
    aura_direct_instance_put_field, aura_direct_own_lent_payload,
    aura_direct_register_enum_layouts, aura_direct_release_last_owned_variant,
    aura_direct_release_value, aura_direct_retain_value, aura_direct_share_payload,
    aura_direct_variant_matches, aura_direct_variant_payload, aura_direct_variant_payload_int64,
    aura_direct_variant_take_payload, aura_direct_vec_push_in_place, boxed_value,
    empty_unit_variant_cells, list_view_of, release_untracked_value, retain_untracked_value,
    share_direct_value, value_mut, value_ref, with_direct_task_runtime_scope,
    with_task_runtime_error_capture, DirectPlainLayoutEntry, ElementBox, UNREGISTERED_PLAIN_ACCESS,
};
use crate::runtime_value::{
    run_lightweight_root_task, EnumVariantValue, RuntimeName, Value, VariantPayloads,
};

/// The enum codes these tests register under, far above the codes the
/// code generator gives enums.
const FIRST_TEST_ACCESS: u32 = FIRST_ENUM_ACCESS + 0x1000_0000;

fn int64(value: i64) -> Value {
    Value::Int(IntegerValue::from_i64(value))
}

fn int32(value: i64) -> Value {
    Value::Int(
        IntegerValue::from_typed_signed(i128::from(value), IntegerKind::Int32)
            .expect("the value fits int32"),
    )
}

fn text(value: &str) -> Value {
    Value::String(value.to_string().into())
}

fn scalar(ty: &Type) -> bool {
    matches!(ty, Type::Named(name, _) if matches!(name.as_str(), "int32" | "int64" | "float64"))
}

/// `Shape` (with `prefix`): a variant with no payloads, one with a scalar,
/// one with a string and a narrow scalar, and one that holds two shapes.
fn shape_env(prefix: &str) -> LayoutEnv {
    let shape = format!("{prefix}Shape");
    LayoutEnv {
        classes: Default::default(),
        enums: [(
            shape.clone(),
            EnumDefinition {
                type_params: Vec::new(),
                variants: vec![
                    ("Point".to_string(), Vec::new()),
                    ("Circle".to_string(), vec![Type::named("float64")]),
                    (
                        "Named".to_string(),
                        vec![Type::named("str"), Type::named("int32")],
                    ),
                    (
                        "Pair".to_string(),
                        vec![Type::named(&shape), Type::named(&shape)],
                    ),
                ],
            },
        )]
        .into(),
    }
}

fn descriptor(prefix: &str) -> &'static str {
    let env = shape_env(prefix);
    let mut builder = LayoutBuilder::new(&env);
    let root = builder
        .boxed_enum_layout(&Type::named(format!("{prefix}Shape")), scalar)
        .expect("a layout")
        .expect("an enum");
    Box::leak(encode_layouts(builder.table(), root).into_boxed_str())
}

fn layout(prefix: &str, access: u32) -> &'static EnumLayout {
    register_enum_layout(descriptor(prefix), access).expect("the enum is laid out")
}

fn variant(prefix: &str, name: &str, payloads: Vec<Value>) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from(format!("{prefix}Shape")),
        variant_name: RuntimeName::from(name),
        payloads: payloads.into(),
    })
}

fn typed(prefix: &str, access: u32, name: &str, payloads: Vec<Value>) -> Value {
    let layout = layout(prefix, access);
    Value::EnumVariant(EnumVariantValue {
        enum_name: layout.enum_name().clone(),
        variant_name: RuntimeName::from(name),
        payloads: VariantPayloads::Typed(
            TypedPayloads::from_values(layout, name, payloads).expect("the payloads fit"),
        ),
    })
}

fn typed_payloads(value: &Value) -> &TypedPayloads {
    let Value::EnumVariant(variant) = value else {
        panic!("a variant");
    };
    variant.payloads.typed().expect("typed payloads")
}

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

/// Runs `work` in a task, as generated code runs.
fn in_task(work: impl FnOnce() + Send + 'static) {
    run_lightweight_root_task(move || {
        with_direct_task_runtime_scope(|| {
            work();
            Ok(Value::Unit)
        })
    })
    .expect("the work runs");
}

#[test]
fn enums_register_once_under_one_code() {
    let first = layout("RegisterOnce", FIRST_TEST_ACCESS);
    assert_eq!(first.access(), FIRST_TEST_ACCESS);
    assert_eq!(first.enum_name().as_str(), "RegisterOnceShape");
    assert_eq!(first.variant_index("Named"), Some(2));
    assert_eq!(first.variant_index("Square"), None);
    assert_eq!(first.variant_name(3).map(RuntimeName::as_str), Some("Pair"));
    assert!(first.variant_name(4).is_none());
    assert!(!first.runtime_type().is_empty());
    assert!(format!("{first:?}").contains("EnumLayout"));
    assert!(std::ptr::eq(
        first,
        register_enum_layout(descriptor("RegisterOnce"), FIRST_TEST_ACCESS).unwrap()
    ));
    // Another code for the same layout, a code another layout holds, and a
    // code outside the enum range are refused.
    let error = register_enum_layout(descriptor("RegisterOnce"), FIRST_TEST_ACCESS + 1)
        .expect_err("one code per layout");
    assert!(error.contains("registered under access code"), "{error}");
    let error = register_enum_layout(descriptor("RegisterOther"), FIRST_TEST_ACCESS)
        .expect_err("one layout per code");
    assert!(error.contains("names another layout"), "{error}");
    for code in [FIRST_ENUM_ACCESS - 1, UNREGISTERED_PLAIN_ACCESS] {
        let error =
            register_enum_layout(descriptor("RegisterOther"), code).expect_err("not an enum code");
        assert!(error.contains("not an enum layout access code"), "{error}");
    }
}

#[test]
fn enum_layouts_refuse_other_descriptors() {
    // A plain value and an enum held inline with its recursive edges on the
    // heap are not enums in a box.
    let int = encode_descriptor(&Type::named("int64"), &LayoutEnv::default()).unwrap();
    let error = register_enum_layout(&int, FIRST_TEST_ACCESS + 10).expect_err("not an enum");
    assert!(error.contains("not an enum laid out in a box"), "{error}");
    let inline = encode_descriptor(
        &Type::named("RefuseInlineShape"),
        &shape_env("RefuseInline"),
    )
    .unwrap();
    let error = register_enum_layout(&inline, FIRST_TEST_ACCESS + 11).expect_err("a heap block");
    assert!(error.contains("holds a heap block"), "{error}");
    let generic_env = LayoutEnv {
        classes: Default::default(),
        enums: [(
            "RefuseMaybe".to_string(),
            EnumDefinition {
                type_params: vec!["T".to_string()],
                variants: vec![("Some".to_string(), vec![Type::named("T")])],
            },
        )]
        .into(),
    };
    let mut builder = LayoutBuilder::new(&generic_env);
    let concrete = Type::Named("RefuseMaybe".to_string(), vec![Type::named("int64")]);
    let root = builder
        .boxed_enum_layout(&concrete, scalar)
        .unwrap()
        .expect("an enum");
    let generic = encode_layouts(builder.table(), root);
    let maybe = register_enum_layout(&generic, FIRST_TEST_ACCESS + 12).expect("a concrete enum");
    // A generic enum's variants carry the name tagging gives them, so they
    // compare equal to ones the runtime tags.
    assert!(maybe.enum_name().as_str().starts_with("RefuseMaybe"));
    assert_ne!(maybe.enum_name().as_str(), "RefuseMaybe");
    let error = register_enum_layout("aura-layout-v0:", FIRST_TEST_ACCESS + 13)
        .expect_err("an unknown version");
    assert!(error.contains("unknown version"), "{error}");
}

#[test]
fn typed_payloads_read_take_and_convert() {
    let prefix = "Payloads";
    let access = FIRST_TEST_ACCESS + 20;
    let circle = typed(prefix, access, "Circle", vec![Value::Float(1.5)]);
    let point = typed(prefix, access, "Point", Vec::new());
    let named = typed(prefix, access, "Named", vec![text("n"), int32(7)]);
    let pair = typed(prefix, access, "Pair", vec![circle.clone(), named.clone()]);
    let payloads = typed_payloads(&pair);
    assert_eq!(payloads.variant(), 3);
    assert_eq!(payloads.variant_name().as_str(), "Pair");
    assert_eq!(payloads.len(), 2);
    assert!(!payloads.is_empty());
    assert_ne!(payloads.data(), 0);
    assert!(std::ptr::eq(payloads.layout(), layout(prefix, access)));
    // A boxed payload is borrowed from its box, and an inline one read out.
    assert!(matches!(payloads.get(0), Some(Cow::Borrowed(value)) if *value == circle));
    assert!(payloads.payload_box(0).is_some());
    assert!(payloads.get(2).is_none());
    assert!(payloads.payload_box(2).is_none());
    // A variant of bytes holds no box, and one with a boxed payload does.
    assert!(!payloads.holds_no_box());
    assert!(typed_payloads(&circle).holds_no_box());
    assert!(typed_payloads(&point).holds_no_box());
    let named_payloads = typed_payloads(&named);
    assert!(!named_payloads.holds_no_box());
    assert!(matches!(named_payloads.get(1), Some(Cow::Owned(value)) if value == int32(7)));
    assert!(named_payloads.payload_box(1).is_none());
    assert_eq!(
        named_payloads
            .iter()
            .map(Cow::into_owned)
            .collect::<Vec<_>>(),
        vec![text("n"), int32(7)]
    );
    assert_eq!(
        format!("{named_payloads:?}"),
        format!("{:?}", [text("n"), int32(7)])
    );
    // A variant with no payloads has no block.
    assert_eq!(typed_payloads(&point).data(), 0);
    assert!(typed_payloads(&point).is_empty());
    // Taking moves a payload out, leaving a unit or zeroed bytes.
    let mut taken = typed_payloads(&named).clone();
    assert_eq!(taken.take(0), Some(text("n")));
    assert_eq!(taken.take(0), Some(Value::Unit));
    assert_eq!(taken.get(0).map(Cow::into_owned), Some(Value::Unit));
    assert_eq!(taken.take(1), Some(int32(7)));
    assert_eq!(taken.take(1), Some(int32(0)));
    assert_eq!(taken.take(2), None);
    // A copy owns its own boxes, and both convert back to values.
    let copy = typed_payloads(&pair).clone();
    assert_ne!(
        copy.payload_box(0).map(ElementBox::as_ptr),
        typed_payloads(&pair).payload_box(0).map(ElementBox::as_ptr)
    );
    assert_eq!(copy.into_vec(), vec![circle.clone(), named.clone()]);
    assert_eq!(
        typed_payloads(&point).clone().into_vec(),
        Vec::<Value>::new()
    );
    // Payloads that do not fit come back.
    let layout = layout(prefix, access);
    let refused = TypedPayloads::from_values(layout, "Circle", vec![text("x")])
        .expect_err("a string does not fit a float");
    assert_eq!(refused, vec![text("x")]);
    assert!(TypedPayloads::from_values(layout, "Circle", Vec::new()).is_err());
    assert!(TypedPayloads::from_values(layout, "Square", Vec::new()).is_err());
}

#[test]
fn variant_payloads_read_the_same_in_both_forms() {
    let prefix = "Forms";
    let access = FIRST_TEST_ACCESS + 30;
    let values = variant(prefix, "Named", vec![text("n"), int32(7)]);
    let typed_value = typed(prefix, access, "Named", vec![text("n"), int32(7)]);
    assert_eq!(values, typed_value);
    assert_eq!(typed_value, values);
    assert_eq!(hash_value(&values), hash_value(&typed_value));
    assert_eq!(values.render(), typed_value.render());
    assert_eq!(format!("{values:?}"), format!("{typed_value:?}"));
    assert_eq!(typed_value.clone(), values);
    let point = variant(prefix, "Point", Vec::new());
    let nested = typed(
        prefix,
        access,
        "Pair",
        vec![typed_value.clone(), point.clone()],
    );
    let nested_values = variant(prefix, "Pair", vec![values.clone(), point.clone()]);
    assert_eq!(nested, nested_values);
    assert_eq!(hash_value(&nested), hash_value(&nested_values));
    assert_eq!(nested.render(), nested_values.render());
    let Value::EnumVariant(mut variant) = nested else {
        panic!("a variant");
    };
    assert_eq!(variant.payloads.len(), 2);
    assert!(!variant.payloads.is_empty());
    assert_eq!(
        variant.payloads.get(0).map(Cow::into_owned),
        Some(values.clone())
    );
    assert_eq!(
        variant
            .payloads
            .iter()
            .rev()
            .map(Cow::into_owned)
            .collect::<Vec<_>>(),
        vec![point.clone(), values.clone()]
    );
    assert_eq!(variant.payloads.take(1), Some(point));
    // Changing a payload turns the payloads into values first.
    variant.payloads[0] = int64(1);
    assert!(variant.payloads.typed().is_none());
    assert_eq!(variant.payloads[0], int64(1));
    assert_eq!(variant.payloads.values(), &[int64(1), Value::Unit]);
    let collected: VariantPayloads = vec![int64(1)].into_iter().collect();
    assert_eq!(collected, VariantPayloads::from([int64(1)]));
    assert_eq!(VariantPayloads::default().into_vec(), Vec::<Value>::new());
    let typed_value = typed(prefix, access, "Circle", vec![Value::Float(2.0)]);
    let Value::EnumVariant(variant) = typed_value else {
        panic!("a variant");
    };
    assert_eq!(variant.payloads.into_vec(), vec![Value::Float(2.0)]);
}

#[test]
fn typed_variants_copy_their_blocks() {
    let prefix = "Copies";
    let access = FIRST_TEST_ACCESS + 55;
    // A block of scalars copies as bytes into a block of its own.
    let circle = typed(prefix, access, "Circle", vec![Value::Float(2.5)]);
    let copy = circle.clone();
    assert_eq!(copy, circle);
    assert_ne!(typed_payloads(&copy).data(), typed_payloads(&circle).data());
    let Value::EnumVariant(circle_variant) = &circle else {
        panic!("a variant");
    };
    assert!(circle_variant.payloads.copy_flat(|_| false));
    // A payload box copies its value into a box of its own.
    let named = typed(prefix, access, "Named", vec![text("n"), int32(7)]);
    let copy = named.clone();
    assert_eq!(copy, named);
    let boxes = |value: &Value| typed_payloads(value).payload_box(0).map(ElementBox::as_ptr);
    assert_ne!(boxes(&copy), boxes(&named));
    let Value::EnumVariant(named_variant) = &named else {
        panic!("a variant");
    };
    assert!(named_variant
        .payloads
        .copy_flat(crate::runtime_value::is_clone_leaf));
    assert!(!named_variant.payloads.copy_flat(|_| false));
    let point = typed(prefix, access, "Point", Vec::new());
    assert_eq!(point.clone(), point);
}

#[test]
fn deep_typed_variants_copy_without_recursion() {
    let prefix = "Deep";
    let access = FIRST_TEST_ACCESS + 60;
    let depth = 20_000;
    let mut shape = typed(prefix, access, "Point", Vec::new());
    for _ in 0..depth {
        let circle = typed(prefix, access, "Circle", vec![Value::Float(1.5)]);
        shape = typed(prefix, access, "Pair", vec![circle, shape]);
    }
    // Copying the chain one level per call would overflow this stack.
    let (shape, copy) = std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || {
            let copy = crate::runtime_value::try_clone_array_containing_value(&shape)
                .expect("the chain is copied");
            (shape, copy)
        })
        .expect("a thread")
        .join()
        .expect("the copy needs no deep stack");
    let (mut original, mut copied) = (&shape, &copy);
    let mut levels = 0;
    loop {
        let (left, right) = (typed_payloads(original), typed_payloads(copied));
        assert_eq!(left.variant_name(), right.variant_name());
        if left.is_empty() {
            break;
        }
        assert_eq!(
            right.get(0).map(Cow::into_owned),
            left.get(0).map(Cow::into_owned)
        );
        let (next, next_copy) = (
            left.payload_box(1).expect("the rest"),
            right.payload_box(1).expect("the copied rest"),
        );
        assert_ne!(next.as_ptr(), next_copy.as_ptr());
        (original, copied) = (next.value(), next_copy.value());
        levels += 1;
    }
    assert_eq!(levels, depth);
    // Dropping a chain this deep recurses, so the test leaves both.
    std::mem::forget((shape, copy));
}

#[test]
#[should_panic(expected = "keeps its payloads in its layout")]
fn typed_payloads_have_no_value_slice() {
    let typed_value = typed("NoSlice", FIRST_TEST_ACCESS + 35, "Point", Vec::new());
    let Value::EnumVariant(variant) = typed_value else {
        panic!("a variant");
    };
    let _ = variant.payloads.values();
}

#[test]
fn generated_code_builds_tests_and_reads_typed_variants() {
    in_task(|| {
        let prefix = "Built";
        let layout = layout(prefix, FIRST_TEST_ACCESS + 40);
        let cell: &'static EnumLayoutCell = Box::leak(Box::default());
        let registered =
            unsafe { celled_enum_layout(cell, descriptor(prefix).as_bytes(), layout.access()) }
                .expect("registered");
        assert!(std::ptr::eq(registered, layout));
        assert!(std::ptr::eq(
            unsafe { registered_enum_layout(cell) }.unwrap(),
            layout
        ));
        // A second registration reads the cell.
        assert!(std::ptr::eq(
            unsafe { celled_enum_layout(cell, b"", 0) }.unwrap(),
            layout
        ));
        let built = unsafe { aura_direct_enum_new_typed(cell, 2) };
        let header = unsafe { &*built };
        // The box shows the code, the variant, and the block.
        assert_eq!(header.list_access.load(Ordering::Relaxed), layout.access());
        assert_eq!(header.list_len.get(), 2);
        let block = header.list_elements.get();
        assert_ne!(block, 0);
        let name = boxed_value(text("n"));
        unsafe { aura_direct_instance_put_field(block as *mut Option<ElementBox>, name) };
        // A scalar payload lies at its offset.
        unsafe { *((block + 8) as *mut i32) = 7 };
        assert_eq!(
            unsafe { value_ref(built) },
            variant(prefix, "Named", vec![text("n"), int32(7)])
        );
        let matches = |variant: &[u8]| {
            aura_direct_variant_matches(
                built,
                b"BuiltShape".as_ptr(),
                10,
                variant.as_ptr(),
                variant.len(),
            )
        };
        assert_eq!(matches(b"Named"), 1);
        assert_eq!(matches(b"Point"), 0);
        assert_eq!(aura_direct_variant_payload_int64(built, 1), 7);
        let read = aura_direct_variant_payload(built, 0);
        assert_eq!(unsafe { value_ref(read) }, text("n"));
        unsafe { aura_direct_release_value(read) };
        let taken = aura_direct_variant_take_payload(built, 0);
        // The payload's box moves out as it is.
        assert_eq!(taken, name);
        assert_eq!(unsafe { value_ref(taken) }, text("n"));
        unsafe { aura_direct_release_value(taken) };
        // A payload box something else holds is copied out.
        let other = unsafe { aura_direct_enum_new_typed(cell, 2) };
        let other_block = unsafe { &*other }.list_elements.get();
        let held = boxed_value(text("h"));
        unsafe { aura_direct_instance_put_field(other_block as *mut Option<ElementBox>, held) };
        let read = unsafe { crate::native_runtime::aura_direct_retain_value(held) };
        let copied = aura_direct_variant_take_payload(other, 0);
        assert_ne!(copied, held);
        assert_eq!(unsafe { value_ref(copied) }, text("h"));
        assert_eq!(unsafe { value_ref(read) }, text("h"));
        unsafe { aura_direct_release_value(copied) };
        unsafe { aura_direct_release_value(read) };
        unsafe { aura_direct_release_value(other) };
        // A lent payload of a variant whose only reference is the caller's
        // moves out as it is, since the caller's release frees the variant.
        let filled = |name: &str| {
            let made = unsafe { aura_direct_enum_new_typed(cell, 2) };
            let block = unsafe { &*made }.list_elements.get();
            let payload = boxed_value(text(name));
            unsafe { aura_direct_instance_put_field(block as *mut Option<ElementBox>, payload) };
            (made, payload)
        };
        let (dying, lent) = filled("l");
        let owned = unsafe { aura_direct_own_lent_payload(lent, dying) };
        assert_eq!(owned, lent);
        unsafe { aura_direct_release_value(dying) };
        assert_eq!(unsafe { value_ref(owned) }, text("l"));
        // A payload a `match mut` arm changes in place is the variant's own
        // box, with a reference of the task's own.
        let (changed, inside) = filled("i");
        let shared = unsafe { aura_direct_share_payload(inside, changed) };
        assert_eq!(shared, inside);
        assert_eq!(unsafe { &*inside }.ref_count.load(Ordering::Relaxed), 2);
        // While that reference lives, another arm copies the payload.
        let nested = unsafe { aura_direct_share_payload(inside, changed) };
        assert_ne!(nested, inside);
        unsafe { aura_direct_release_value(nested) };
        unsafe { aura_direct_release_value(shared) };
        assert_eq!(
            unsafe { value_ref(changed) },
            variant(prefix, "Named", vec![text("i"), int32(0)])
        );
        // A variant something else holds, or another thread may read, keeps
        // its payload.
        let holder = unsafe { aura_direct_retain_value(changed) };
        let copy = unsafe { aura_direct_share_payload(inside, changed) };
        assert_ne!(copy, inside);
        assert_eq!(unsafe { value_ref(copy) }, text("i"));
        unsafe { aura_direct_release_value(copy) };
        unsafe { aura_direct_release_value(holder) };
        unsafe { share_direct_value(changed) };
        let copy = unsafe { aura_direct_share_payload(inside, changed) };
        assert_ne!(copy, inside);
        unsafe { aura_direct_release_value(copy) };
        unsafe { aura_direct_release_value(changed) };
        // A payload the variant does not hold, or no longer holds, is
        // copied, and so is the payload of anything that is no typed
        // variant with one confined reference: a variant another reference
        // holds, a shared one, a frozen one, another kind of value, and no
        // value at all.
        let (kept, held) = filled("k");
        let untyped = boxed_value(variant(prefix, "Named", vec![text("u"), int32(1)]));
        let second = unsafe { aura_direct_retain_value(kept) };
        let (shared_variant, shared_payload) = filled("s");
        unsafe { share_direct_value(shared_variant) };
        let frozen = unsafe { aura_direct_enum_new_typed(cell, 0) };
        for (payload, scrutinee) in [
            (owned, kept),
            (held, kept),
            (shared_payload, shared_variant),
            (owned, frozen),
            (owned, untyped),
            (owned, owned),
            (owned, std::ptr::null_mut()),
        ] {
            let copy = unsafe { aura_direct_own_lent_payload(payload, scrutinee) };
            assert_ne!(copy, payload);
            assert_eq!(unsafe { value_ref(copy) }, unsafe { value_ref(payload) });
            unsafe { aura_direct_release_value(copy) };
        }
        assert_eq!(
            unsafe { value_ref(kept) },
            variant(prefix, "Named", vec![text("k"), int32(0)])
        );
        unsafe { aura_direct_release_value(second) };
        // With one reference left, the payload moves out.
        assert_eq!(unsafe { aura_direct_own_lent_payload(held, kept) }, held);
        for value in [kept, held, shared_variant, untyped, owned] {
            unsafe { aura_direct_release_value(value) };
        }
        // A change through the runtime turns the payloads into values, and
        // the view follows.
        unsafe {
            value_mut(built, |value| {
                let Value::EnumVariant(variant) = value else {
                    panic!("a variant");
                };
                variant.payloads[0] = text("m");
            })
        };
        assert_eq!(header.list_access.load(Ordering::Relaxed), 0);
        unsafe { aura_direct_release_value(built) };
        let shared = unsafe { aura_direct_enum_new_typed(cell, 1) };
        unsafe { share_direct_value(shared) };
        assert_eq!(unsafe { &*shared }.list_access.load(Ordering::Relaxed), 0);
        unsafe { aura_direct_release_value(shared) };
        // Every build of a variant with no payloads is one frozen box,
        // which keeps its view and its type's tag as its shape.
        let point = unsafe { aura_direct_enum_new_typed(cell, 0) };
        assert_eq!(unsafe { aura_direct_enum_new_typed(cell, 0) }, point);
        let header = unsafe { &*point };
        assert!(header.is_frozen());
        assert_eq!(header.list_access.load(Ordering::Relaxed), layout.access());
        assert_eq!(header.shape_tag.load(Ordering::Relaxed), layout.shape_tag());
        // A payload holds the shared box as it is, and gives it back as it
        // is when it moves out.
        let pair = unsafe { aura_direct_enum_new_typed(cell, 3) };
        let pair_block = unsafe { &*pair }.list_elements.get();
        unsafe { aura_direct_instance_put_field(pair_block as *mut Option<ElementBox>, point) };
        assert_eq!(aura_direct_variant_take_payload(pair, 0), point);
        unsafe { aura_direct_release_value(pair) };
        unsafe { aura_direct_release_value(point) };
        assert!(header.is_frozen());
    });
    let failure = runtime_failure(|| {
        let cell: &'static EnumLayoutCell = Box::leak(Box::default());
        unsafe { aura_direct_enum_new_typed(cell, 0) };
    });
    assert!(failure.contains("before it was registered"), "{failure}");
    let failure = runtime_failure(|| {
        let layout = layout("BadIndex", FIRST_TEST_ACCESS + 45);
        let cell: &'static EnumLayoutCell = Box::leak(Box::default());
        unsafe { celled_enum_layout(cell, descriptor("BadIndex").as_bytes(), layout.access()) }
            .expect("registered");
        unsafe { aura_direct_enum_new_typed(cell, 9) };
    });
    assert!(failure.contains("invalid enum variant index"), "{failure}");
    let cell: &'static EnumLayoutCell = Box::leak(Box::default());
    let error = unsafe { celled_enum_layout(cell, &[0xff], FIRST_TEST_ACCESS + 46) }.unwrap_err();
    assert!(error.contains("not UTF-8"), "{error}");
    let error = unsafe { celled_enum_layout(std::ptr::null(), b"", 0) }.unwrap_err();
    assert!(error.contains("null layout cell"), "{error}");
    let error = unsafe { registered_enum_layout(std::ptr::null()) }.unwrap_err();
    assert!(error.contains("null layout cell"), "{error}");
}

#[test]
fn the_layout_table_registers_enum_cells() {
    let prefix = "Table";
    let descriptor = descriptor(prefix);
    let cell: &'static EnumLayoutCell = Box::leak(Box::default());
    let cell_address = std::ptr::from_ref(cell) as usize;
    in_task(move || {
        let entry = DirectPlainLayoutEntry {
            cell: cell_address as *const _,
            descriptor: descriptor.as_ptr(),
            len: descriptor.len(),
            access: u64::from(FIRST_TEST_ACCESS + 50),
        };
        unsafe { aura_direct_register_enum_layouts(&entry, 1) }
    });
    let layout = unsafe { registered_enum_layout(cell) }.expect("registered");
    assert_eq!(layout.access(), FIRST_TEST_ACCESS + 50);
    // A variant kept as values shows no view.
    assert_eq!(list_view_of(&variant(prefix, "Point", Vec::new())).0, 0);
    let typed_value = typed(
        prefix,
        FIRST_TEST_ACCESS + 50,
        "Circle",
        vec![Value::Float(1.0)],
    );
    let (access, block, index, _, _) = list_view_of(&typed_value);
    assert_eq!((access, index), (FIRST_TEST_ACCESS + 50, 1));
    assert_eq!(block, typed_payloads(&typed_value).data());
}

/// A dict of typed variants under `str` keys, as generated code builds one.
fn shadow_map(prefix: &str, access: u32) -> *mut crate::native_runtime::OpaqueValue {
    use crate::native_runtime::{aura_direct_map_empty, aura_direct_map_insert_in_place};
    let map = aura_direct_map_empty();
    for (key, value) in [
        (
            "ring",
            typed(prefix, access, "Named", vec![text("ring"), int32(3)]),
        ),
        (
            "dot",
            typed(prefix, access, "Circle", vec![Value::Float(1.5)]),
        ),
    ] {
        aura_direct_map_insert_in_place(map, boxed_value(text(key)), boxed_value(value));
    }
    map
}

#[test]
fn borrowing_entry_loans_read_the_dict_value_in_place() {
    use crate::native_runtime::{
        aura_direct_end_shadow, aura_direct_map_get_shadow, aura_direct_retain_value,
        SHADOW_REFERENCE,
    };
    run_lightweight_root_task(|| {
        with_direct_task_runtime_scope(|| {
            let access = FIRST_TEST_ACCESS + 65;
            let map = shadow_map("Shadow", access);
            let key = boxed_value(text("ring"));
            let read = |boxed| unsafe { value_ref(boxed) };
            let expected = typed("Shadow", access, "Named", vec![text("ring"), int32(3)]);

            // A confined dict lends its value: the box reads the entry's own
            // block, and it looks shared to every check.
            let shadow = aura_direct_map_get_shadow(map, key);
            let header = unsafe { &*shadow };
            assert_eq!(
                header.ref_count.load(Ordering::Acquire),
                SHADOW_REFERENCE + 1
            );
            let lent_block = typed_payloads(unsafe { &*header.value.get() }).data();
            let stored = unsafe { value_ref(map) };
            let Value::Map(stored) = &stored else {
                panic!("a dict");
            };
            let entry = stored.entries.value_of(&text("ring")).expect("the entry");
            // The variant keeps its block in itself, so the loan's block is
            // the entry's bytes where the box holds them: the same payload
            // box, not a copy.
            let payload = |value: &Value| {
                typed_payloads(value)
                    .payload_box(0)
                    .map(ElementBox::as_ptr)
                    .expect("a payload box")
            };
            assert_eq!(payload(entry), payload(unsafe { &*header.value.get() }));
            assert_eq!(header.list_elements.get(), lent_block);
            assert_eq!(read(shadow), expected);
            // Ending the loan leaves the dict's value as it was.
            unsafe { aura_direct_end_shadow(shadow) };
            assert_eq!(read(map), unsafe { value_ref(map) });
            let again = aura_direct_map_get_shadow(map, key);
            assert_eq!(read(again), expected);

            // A borrower that kept the box gets a copy of its own at the end.
            unsafe { aura_direct_retain_value(again) };
            unsafe { aura_direct_end_shadow(again) };
            let kept = unsafe { &*again };
            assert_eq!(kept.ref_count.load(Ordering::Acquire), 1);
            assert_ne!(
                typed_payloads(unsafe { &*kept.value.get() }).data(),
                lent_block
            );
            assert_eq!(read(again), expected);
            unsafe { aura_direct_release_value(again) };

            // A dict whose entries another dict shares hands out a copy.
            let shared = boxed_value(unsafe { value_ref(map) });
            let copy = aura_direct_map_get_shadow(map, key);
            assert_eq!(unsafe { &*copy }.ref_count.load(Ordering::Acquire), 1);
            assert_eq!(read(copy), expected);
            unsafe { aura_direct_end_shadow(copy) };
            // A missing key gives null, which ends as nothing.
            let missing = boxed_value(text("none"));
            let none = aura_direct_map_get_shadow(map, missing);
            assert!(none.is_null());
            unsafe { aura_direct_end_shadow(none) };
            for boxed in [shared, missing, key, map] {
                unsafe { aura_direct_release_value(boxed) };
            }
            Ok(Value::Unit)
        })
    })
    .expect("the loans run");
}

#[test]
fn slot_loans_walk_a_dicts_entries_without_keys() {
    use crate::native_runtime::{
        aura_direct_end_shadow, aura_direct_map_next_slot, aura_direct_map_shadow_at,
        SHADOW_REFERENCE,
    };
    run_lightweight_root_task(|| {
        with_direct_task_runtime_scope(|| {
            let access = FIRST_TEST_ACCESS + 66;
            let map = shadow_map("SlotShadow", access);
            // The copy of the dict that gives the values goes before the
            // walk, so the dict's entries are its own again.
            let expected = match unsafe { value_ref(map) } {
                Value::Map(stored) => stored
                    .entries
                    .iter()
                    .map(|(_, value)| value.clone())
                    .collect::<Vec<_>>(),
                _ => panic!("a dict"),
            };
            let mut seen = Vec::new();
            let mut slot = 0;
            loop {
                let next = aura_direct_map_next_slot(map, slot);
                if next < 0 {
                    break;
                }
                let shadow = aura_direct_map_shadow_at(map, next);
                let header = unsafe { &*shadow };
                assert_eq!(
                    header.ref_count.load(Ordering::Acquire),
                    SHADOW_REFERENCE + 1
                );
                seen.push(unsafe { value_ref(shadow) });
                unsafe { aura_direct_end_shadow(shadow) };
                slot = next + 1;
            }
            assert_eq!(seen, expected);
            assert_eq!(aura_direct_map_next_slot(map, -1), -1);
            // No entry in the slot, or a slot that is no slot, lends nothing.
            assert!(aura_direct_map_shadow_at(map, slot).is_null());
            assert!(aura_direct_map_shadow_at(map, -1).is_null());
            unsafe { aura_direct_release_value(map) };
            Ok(Value::Unit)
        })
    })
    .expect("the loans run");
}

#[test]
fn a_list_element_box_of_a_typed_variant_has_its_layouts_shape() {
    use crate::native_runtime::ElementBox;
    let access = FIRST_TEST_ACCESS + 67;
    let value = typed("ElementShape", access, "Circle", vec![Value::Float(2.0)]);
    let shape = typed_payloads(&value).layout().shape_tag();
    let element = ElementBox::new(value);
    let header = unsafe { &*element.as_ptr() };
    assert_eq!(header.shape_tag.load(Ordering::Relaxed), shape);
    // Any other value starts with no shape.
    let plain = ElementBox::new(Value::Float(2.0));
    assert!(unsafe { &*plain.as_ptr() }
        .shape_tag
        .load(Ordering::Relaxed)
        .is_null());
}

/// The `json.Value` layout generated code registers, which this thread's
/// parses then build their values in.
fn json_layout(access: u32) -> &'static EnumLayout {
    let json = Type::named("json.Value");
    let text_type = Type::named("str");
    let env = LayoutEnv {
        classes: Default::default(),
        enums: [(
            "json.Value".to_string(),
            EnumDefinition {
                type_params: Vec::new(),
                variants: vec![
                    ("Null".to_string(), Vec::new()),
                    ("Bool".to_string(), vec![Type::named("bool")]),
                    ("Int".to_string(), vec![Type::named("int64")]),
                    ("Float".to_string(), vec![Type::named("float64")]),
                    ("String".to_string(), vec![text_type.clone()]),
                    (
                        "Array".to_string(),
                        vec![Type::Named("list".to_string(), vec![json.clone()])],
                    ),
                    (
                        "Object".to_string(),
                        vec![Type::Named(
                            "dict".to_string(),
                            vec![text_type, json.clone()],
                        )],
                    ),
                ],
            },
        )]
        .into(),
    };
    let inline = |ty: &Type| matches!(ty, Type::Named(name, _) if matches!(name.as_str(), "int64" | "float64" | "bool"));
    let mut builder = LayoutBuilder::new(&env);
    let root = builder
        .boxed_enum_layout(&json, inline)
        .expect("a layout")
        .expect("an enum");
    let descriptor = Box::leak(encode_layouts(builder.table(), root).into_boxed_str());
    let layout = register_enum_layout(descriptor, access).expect("json.Value is laid out");
    assert!(std::ptr::eq(
        crate::native_runtime::json_value_layout().expect("registered"),
        layout
    ));
    layout
}

fn json_typed(layout: &'static EnumLayout, name: &str, payloads: Vec<Value>) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: layout.enum_name().clone(),
        variant_name: RuntimeName::from(name),
        payloads: VariantPayloads::Typed(
            TypedPayloads::from_values(layout, name, payloads).expect("the payloads fit"),
        ),
    })
}

fn parsed_json(source: &str) -> Value {
    let parsed = crate::runtime_value::json_parse_to_runtime(source).expect("the parse runs");
    let Value::EnumVariant(result) = parsed else {
        panic!("a Result");
    };
    assert_eq!(result.variant_name.as_str(), "Ok", "{source}");
    result.payloads.get(0).expect("the value").into_owned()
}

#[test]
fn json_parses_build_typed_variants_that_dump_and_read_in_place() {
    use crate::native_runtime::aura_direct_json_as_scalar;
    use crate::runtime_value::json_dumps_runtime;
    let layout = json_layout(FIRST_TEST_ACCESS + 68);
    // A parse keeps a document in a tape, but one whose object repeats a
    // key builds a tree, every variant in the layout, scalars in place.
    let source = r#"{"a":null,"b":true,"c":-3,"d":2.5,"e":"x","f":[1,[2,false]],"g":{"h":"y"}}"#;
    let taped = parsed_json(source);
    let Value::EnumVariant(variant) = &taped else {
        panic!("a variant");
    };
    assert!(variant.payloads.json().is_some());
    assert_eq!(json_dumps_runtime(&taped, None).expect("dumps"), source);
    let repeated = format!("{},\"a\":null}}", &source[..source.len() - 1]);
    let value = parsed_json(&repeated);
    assert!(std::ptr::eq(typed_payloads(&value).layout(), layout));
    assert_eq!(json_dumps_runtime(&value, None).expect("dumps"), source);
    assert_eq!(value, taped);
    // A source too long to parse on the task is kept in a tape too, and one
    // that repeats a key is not.
    let long = format!("[{}]", vec![r#"{"k":1}"#; 3000].join(","));
    let Value::EnumVariant(variant) = parsed_json(&long) else {
        panic!("a variant");
    };
    assert_eq!(variant.payloads.json().map(|node| node.span()), Some(9001));
    let long = format!("[{}]", vec![r#"{"k":1,"k":2}"#; 3000].join(","));
    let Value::EnumVariant(variant) = parsed_json(&long) else {
        panic!("a variant");
    };
    assert!(variant.payloads.json().is_none());
    let indented = json_dumps_runtime(&value, Some(1)).expect("dumps");
    assert!(indented.starts_with("{\n \"a\": null,\n"), "{indented}");
    for scalar in ["7", "-1.25", "true", "null", "\"s\"", "[]", "{}"] {
        let value = parsed_json(scalar);
        assert_eq!(json_dumps_runtime(&value, None).expect("dumps"), scalar);
    }

    // A float the text cannot spell takes the general path, which reports it.
    let nan = json_typed(layout, "Float", vec![Value::Float(f64::NAN)]);
    assert!(json_dumps_runtime(&nan, None).is_err());
    let nested = json_typed(
        layout,
        "Array",
        vec![Value::Vec(crate::runtime_value::VecValue {
            element_type: crate::runtime_value::SharedType::from(Type::named("json.Value")),
            elements: vec![
                json_typed(layout, "Bool", vec![Value::Bool(false)]),
                json_typed(layout, "Int", vec![int64(4)]),
                json_typed(layout, "Null", Vec::new()),
                nan.clone(),
            ]
            .into(),
            str_view: Default::default(),
        })],
    );
    assert!(json_dumps_runtime(&nested, None).is_err());

    // `json.as_int` and its kin read a scalar in place.
    let read = |value: &Value, kind: i64| {
        let boxed = boxed_value(value.clone());
        let mut bits = 0_i64;
        let found = aura_direct_json_as_scalar(boxed, kind, &mut bits);
        unsafe { aura_direct_release_value(boxed) };
        (found, bits)
    };
    let int = json_typed(layout, "Int", vec![int64(-9)]);
    let float = json_typed(layout, "Float", vec![Value::Float(0.5)]);
    let truth = json_typed(layout, "Bool", vec![Value::Bool(true)]);
    assert_eq!(read(&int, 0), (1, -9));
    assert_eq!(read(&float, 1), (1, 0.5_f64.to_bits() as i64));
    assert_eq!(read(&truth, 2), (1, 1));
    assert_eq!(read(&int, 1).0, 0);
    assert_eq!(read(&truth, 0).0, 0);
    // A value kept as payloads, or of another enum, takes the general path.
    let loose = Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from("json.Value"),
        variant_name: RuntimeName::from("Int"),
        payloads: vec![int64(5)].into(),
    });
    assert_eq!(read(&loose, 0), (1, 5));
    // A value in a tape reads its node, and its box shows the node.
    for (source, kind, expected) in [
        ("-9", 0, (1, -9)),
        ("0.5", 1, (1, 0.5_f64.to_bits() as i64)),
        ("true", 2, (1, 1)),
        ("false", 2, (1, 0)),
        ("1", 1, (0, 0)),
        ("\"s\"", 0, (0, 0)),
    ] {
        let value = parsed_json(source);
        assert_eq!(read(&value, kind), expected, "{source}");
        let boxed = boxed_value(value.clone());
        let header = unsafe { &*boxed };
        let Value::EnumVariant(variant) = &value else {
            panic!("a variant");
        };
        let node = variant.payloads.json().expect("a tape value");
        assert_eq!(
            header
                .list_access
                .load(std::sync::atomic::Ordering::Relaxed),
            crate::native_runtime::JSON_TAPE_ACCESS
        );
        assert_eq!(header.list_elements.get(), node.address());
        unsafe { aura_direct_release_value(boxed) };
    }

    // Typed payloads made one at a time, by name or by index.
    let by_name = TypedPayloads::from_value(layout, "Int", int64(2)).expect("fits");
    assert_eq!(by_name.scalar_bits(0).map(|(_, bits)| bits), Some(2));
    let index = layout.variant_index("Float").expect("Float");
    let by_index = TypedPayloads::from_value_at(layout, index, Value::Float(1.0)).expect("fits");
    assert_eq!(
        by_index.scalar_bits(0).map(|(_, bits)| bits),
        Some(1.0_f64.to_bits() as i64)
    );
    let string = TypedPayloads::from_value(layout, "String", text("t")).expect("fits");
    assert_eq!(string.scalar_bits(0), None);
    assert!(TypedPayloads::from_value(layout, "Nope", int64(1)).is_err());
    assert!(TypedPayloads::from_value(layout, "Null", int64(1)).is_err());
    assert!(TypedPayloads::from_value(layout, "Int", text("no")).is_err());
    assert!(TypedPayloads::from_value_at(layout, 99, int64(1)).is_err());
    assert!(TypedPayloads::from_value_at(layout, 0, int64(1)).is_err());
    assert!(TypedPayloads::from_value_at(layout, index, text("no")).is_err());
}

#[test]
fn dict_literals_take_their_entry_types_from_the_first_entry() {
    use crate::native_runtime::{
        aura_direct_map_literal_entry, aura_direct_map_literal_str_entry,
        aura_direct_map_with_capacity,
    };
    let layout = json_layout(FIRST_TEST_ACCESS + 68);
    let types = |map| match unsafe { value_ref(map) } {
        Value::Map(map) => (
            Type::clone(&map.key_type).to_string(),
            Type::clone(&map.value_type).to_string(),
            map.entries.len(),
        ),
        _ => panic!("a dict"),
    };
    let object = aura_direct_map_with_capacity(3);
    for (key, distinct, value) in [
        ("a", 1, json_typed(layout, "Int", vec![int64(1)])),
        ("b", 1, json_typed(layout, "Null", Vec::new())),
        ("a", 0, json_typed(layout, "Bool", vec![Value::Bool(true)])),
    ] {
        aura_direct_map_literal_str_entry(
            object,
            key.as_ptr(),
            key.len(),
            boxed_value(value),
            distinct,
        );
    }
    assert_eq!(
        types(object),
        ("str".to_string(), "json.Value".to_string(), 2)
    );
    let names = aura_direct_map_with_capacity(-1);
    aura_direct_map_literal_str_entry(names, "k".as_ptr(), 1, boxed_value(text("v")), 0);
    assert_eq!(types(names), ("str".to_string(), "str".to_string(), 1));
    let numbers = aura_direct_map_with_capacity(2);
    for (key, value) in [(1, 10), (1, 11)] {
        aura_direct_map_literal_entry(numbers, boxed_value(int64(key)), boxed_value(int64(value)));
    }
    assert_eq!(
        types(numbers),
        ("int64".to_string(), "int64".to_string(), 1)
    );
    for map in [object, names, numbers] {
        unsafe { aura_direct_release_value(map) };
    }
    // A dict's shared entry type reads as the type it names.
    let shared = crate::runtime_value::SharedType::named("str");
    assert_eq!(AsRef::<Type>::as_ref(&shared), &Type::named("str"));
}

#[test]
fn an_entry_loan_of_a_value_that_is_no_dict_traps() {
    use crate::native_runtime::aura_direct_map_get_int64_shadow;
    let message = runtime_failure(|| {
        let number = boxed_value(int64(1));
        aura_direct_map_get_int64_shadow(number, 1);
    });
    assert!(message.contains("expected `dict`"), "{message}");
}

#[test]
fn int_keyed_entry_loans_and_literal_cells_lend_without_copies() {
    use crate::native_runtime::{
        aura_direct_end_shadow, aura_direct_map_get_int64_shadow, aura_direct_map_insert_in_place,
        aura_direct_string_literal_cell, SHADOW_REFERENCE,
    };
    run_lightweight_root_task(|| {
        with_direct_task_runtime_scope(|| {
            let access = FIRST_TEST_ACCESS + 69;
            let map = crate::native_runtime::aura_direct_map_empty();
            let stored = typed("IntShadow", access, "Circle", vec![Value::Float(3.5)]);
            aura_direct_map_insert_in_place(
                map,
                boxed_value(int64(7)),
                boxed_value(stored.clone()),
            );
            let shadow = aura_direct_map_get_int64_shadow(map, 7);
            assert_eq!(
                unsafe { &*shadow }.ref_count.load(Ordering::Acquire),
                SHADOW_REFERENCE + 1
            );
            assert_eq!(unsafe { value_ref(shadow) }, stored);
            unsafe { aura_direct_end_shadow(shadow) };
            assert!(aura_direct_map_get_int64_shadow(map, 8).is_null());
            unsafe { aura_direct_release_value(map) };

            // A literal's cell makes its frozen box once.
            let cell: &'static std::sync::atomic::AtomicUsize = Box::leak(Box::default());
            let literal = "cell";
            let first =
                unsafe { aura_direct_string_literal_cell(cell, literal.as_ptr(), literal.len()) };
            let second =
                unsafe { aura_direct_string_literal_cell(cell, literal.as_ptr(), literal.len()) };
            assert_eq!(first, second);
            assert_eq!(unsafe { value_ref(first) }, text("cell"));
            // No cell gives a box of its own.
            let plain = unsafe {
                aura_direct_string_literal_cell(std::ptr::null(), literal.as_ptr(), literal.len())
            };
            assert_ne!(plain, first);
            assert_eq!(unsafe { value_ref(plain) }, text("cell"));
            unsafe { aura_direct_release_value(plain) };
            Ok(Value::Unit)
        })
    })
    .expect("the loans run");
}

#[test]
fn a_variant_of_one_scalar_keeps_its_block_in_itself() {
    let access = FIRST_TEST_ACCESS + 70;
    let value = typed("Inline", access, "Circle", vec![Value::Float(2.5)]);
    let payloads = typed_payloads(&value);
    assert!(payloads.is_inline());
    // So does one of a box and a narrow scalar, two words in all.
    let named = typed("Inline", access, "Named", vec![text("a"), int32(1)]);
    assert!(typed_payloads(&named).is_inline());
    assert_eq!(
        payloads.scalar_bits(0).map(|(_, bits)| bits),
        Some(2.5_f64.to_bits() as i64)
    );

    // A box that takes the variant points its view at the block where the
    // variant now lies, inside the box.
    let boxed = boxed_value(value.clone());
    let header = unsafe { &*boxed };
    let held = unsafe { &*header.value.get() };
    assert_eq!(header.list_elements.get(), typed_payloads(held).data());
    assert_ne!(header.list_elements.get(), payloads.data());
    // A write through the box keeps the view on the block.
    unsafe { value_mut(boxed, |held| *held = value.clone()) };
    let held = unsafe { &*header.value.get() };
    assert_eq!(header.list_elements.get(), typed_payloads(held).data());
    assert_eq!(unsafe { value_ref(boxed) }, value);
    unsafe { aura_direct_release_value(boxed) };

    // Copies and moves keep the payload, and taking it leaves zero.
    let copy = value.clone();
    assert_eq!(copy, value);
    let Value::EnumVariant(mut variant) = copy else {
        panic!("a variant");
    };
    let VariantPayloads::Typed(typed_copy) = &mut variant.payloads else {
        panic!("typed payloads");
    };
    assert_eq!(typed_copy.take(0), Some(Value::Float(2.5)));
    assert_eq!(typed_copy.scalar_bits(0).map(|(_, bits)| bits), Some(0));
    let crate::runtime_value::PayloadParts::Typed(typed_copy) = std::mem::replace(
        &mut variant.payloads,
        VariantPayloads::from(Vec::<Value>::new()),
    )
    .into_parts() else {
        panic!("typed payloads");
    };
    assert_eq!(typed_copy.into_vec(), vec![Value::Float(0.0)]);
}

#[test]
fn dict_lookups_read_a_parsed_objects_entries_in_its_tape() {
    use crate::native_runtime::{
        aura_direct_end_shadow, aura_direct_map_get, aura_direct_map_get_lent,
        aura_direct_map_get_payload, aura_direct_map_get_shadow, aura_direct_map_get_str,
        aura_direct_map_get_str_lent, aura_direct_map_get_str_payload,
    };
    run_lightweight_root_task(|| {
        with_direct_task_runtime_scope(|| {
            let tape =
                crate::json_tape::JsonTape::parse(r#"{"a": 1, "b": "x"}"#, 8, 100).expect("parses");
            let node = crate::json_tape::JsonNode::root(tape);
            let Some(fields @ Value::Map(_)) = node.payload() else {
                panic!("a dict");
            };
            let map = boxed_value(fields);
            let unrealized = || match unsafe { value_ref(map) } {
                Value::Map(map) => map.entries.unrealized_json().is_some(),
                _ => false,
            };
            let variant_of = |boxed: *mut crate::native_runtime::OpaqueValue| {
                assert!(!boxed.is_null());
                let value = unsafe { value_ref(boxed) };
                unsafe { aura_direct_release_value(boxed) };
                match value {
                    Value::EnumVariant(variant) => variant.variant_name.as_str().to_string(),
                    other => panic!("a variant, not {other:?}"),
                }
            };
            let key_a = boxed_value(text("a"));
            let key_z = boxed_value(text("z"));
            let key_int = boxed_value(int64(1));
            unsafe {
                assert_eq!(variant_of(aura_direct_map_get_lent(map, key_a)), "Int");
                assert!(aura_direct_map_get_lent(map, key_z).is_null());
                assert_eq!(
                    variant_of(aura_direct_map_get_str_lent(map, "b".as_ptr(), 1)),
                    "String"
                );
                assert!(aura_direct_map_get_str_lent(map, "q".as_ptr(), 1).is_null());
                let shadow = aura_direct_map_get_shadow(map, key_a);
                assert!(!shadow.is_null());
                aura_direct_end_shadow(shadow);
                assert!(aura_direct_map_get_shadow(map, key_z).is_null());
                assert_eq!(variant_of(aura_direct_map_get(map, key_a)), "Found");
                assert_eq!(variant_of(aura_direct_map_get(map, key_z)), "Missing");
                assert_eq!(
                    variant_of(aura_direct_map_get_str(map, "b".as_ptr(), 1)),
                    "Found"
                );
                assert_eq!(variant_of(aura_direct_map_get_payload(map, key_a)), "Int");
                assert_eq!(
                    variant_of(aura_direct_map_get_str_payload(map, "b".as_ptr(), 1)),
                    "String"
                );
            }
            // Every lookup so far read the tape; a key that is not a `str`
            // looks the entries up as values.
            assert!(unrealized());
            assert!(aura_direct_map_get_lent(map, key_int).is_null());
            assert!(!unrealized());
            // A realized confined dict lends the entry itself.
            assert!(!aura_direct_map_get_lent(map, key_a).is_null());
            for boxed in [key_a, key_z, key_int, map] {
                unsafe { aura_direct_release_value(boxed) };
            }
            Ok(Value::Unit)
        })
    })
    .expect("the lookups run");
}

#[test]
fn a_parsed_objects_entries_lend_their_tape_values_though_handles_share_them() {
    use crate::native_runtime::{
        aura_direct_end_shadow, aura_direct_map_next_slot, aura_direct_map_shadow_at,
        aura_direct_retain_value, SHADOW_REFERENCE,
    };
    run_lightweight_root_task(|| {
        with_direct_task_runtime_scope(|| {
            let tape = crate::json_tape::JsonTape::parse(r#"{"a": 1, "b": "x", "c": [2]}"#, 8, 100)
                .expect("parses");
            let node = crate::json_tape::JsonNode::root(tape.clone());
            let Some(fields @ Value::Map(_)) = node.payload() else {
                panic!("a dict");
            };
            // Another handle to the same entries, as a copy of the dict
            // or of the document holds.
            let other = fields.clone();
            let map = boxed_value(fields);
            let entries_of = |value: &Value| match value {
                Value::Map(map) => (map.entries.is_tape_backed(), map.entries.is_shared()),
                _ => panic!("a dict"),
            };
            assert_eq!(entries_of(&unsafe { value_ref(map) }), (true, true));
            let names = ["Int", "String", "Array"];
            let walk = |ended: &dyn Fn(*mut crate::native_runtime::OpaqueValue)| {
                let mut slot = 0;
                let mut seen = Vec::new();
                loop {
                    let next = aura_direct_map_next_slot(map, slot);
                    if next < 0 {
                        break;
                    }
                    let shadow = aura_direct_map_shadow_at(map, next);
                    // The box reads the entry where the entries keep it.
                    assert_eq!(
                        unsafe { &*shadow }.ref_count.load(Ordering::Acquire),
                        SHADOW_REFERENCE + 1
                    );
                    match unsafe { value_ref(shadow) } {
                        Value::EnumVariant(variant) => {
                            assert!(matches!(variant.payloads, VariantPayloads::Json(_)));
                            seen.push(variant.variant_name.as_str().to_string());
                        }
                        other => panic!("a variant, not {other:?}"),
                    }
                    ended(shadow);
                    slot = next + 1;
                }
                assert_eq!(seen, names);
            };
            // The first walk makes the entries values, each a reference
            // to the tape. A loan that ends with no other holder gives the
            // bytes back unread: the tape's count is what it was.
            assert_eq!(aura_direct_map_next_slot(map, 0), 0);
            let count = std::sync::Arc::strong_count(&tape);
            walk(&|shadow| unsafe { aura_direct_end_shadow(shadow) });
            assert_eq!(std::sync::Arc::strong_count(&tape), count);
            // A holder that kept the box gets a copy of its own, which
            // holds the tape until it is released.
            let kept = std::cell::RefCell::new(Vec::new());
            walk(&|shadow| unsafe {
                aura_direct_retain_value(shadow);
                aura_direct_end_shadow(shadow);
                assert_eq!((*shadow).ref_count.load(Ordering::Acquire), 1);
                kept.borrow_mut().push(shadow);
            });
            assert_eq!(std::sync::Arc::strong_count(&tape), count + 3);
            // The other handle goes, and a write through a third takes
            // storage of its own; the loans read on as before.
            drop(other);
            let mut written = match unsafe { value_ref(map) } {
                written @ Value::Map(_) => written,
                _ => panic!("a dict"),
            };
            if let Value::Map(written) = &mut written {
                written.entries.clear();
            }
            walk(&|shadow| unsafe { aura_direct_end_shadow(shadow) });
            drop(written);
            for boxed in kept.into_inner() {
                unsafe { aura_direct_release_value(boxed) };
            }
            assert_eq!(std::sync::Arc::strong_count(&tape), count);
            unsafe { aura_direct_release_value(map) };
            Ok(Value::Unit)
        })
    })
    .expect("the loans run");
}

#[test]
fn a_walk_over_a_small_parsed_object_lends_its_nodes_and_makes_no_entries() {
    use crate::native_runtime::{
        aura_direct_end_shadow, aura_direct_map_next_slot, aura_direct_map_shadow_at,
        aura_direct_retain_value, SHADOW_REFERENCE,
    };
    let _layout = json_layout(FIRST_TEST_ACCESS + 68);
    run_lightweight_root_task(|| {
        with_direct_task_runtime_scope(|| {
            let walk_source = |source: &str| {
                let tape = crate::json_tape::JsonTape::parse(source, 8, 100).expect("parses");
                let node = crate::json_tape::JsonNode::root(tape.clone());
                let count = std::sync::Arc::strong_count(&tape);
                let Some(fields @ Value::Map(_)) = node.payload() else {
                    panic!("a dict");
                };
                let expected: Vec<Value> = match &fields {
                    Value::Map(map) => {
                        match crate::json_tape::JsonNode::root(tape.clone()).payload() {
                            Some(Value::Map(made)) => made
                                .entries
                                .iter()
                                .map(|(_, value)| value.clone())
                                .collect(),
                            _ => unreachable!("{map:?}"),
                        }
                    }
                    _ => unreachable!(),
                };
                let map = boxed_value(fields);
                let mut seen = Vec::new();
                let mut kept = Vec::new();
                let mut slot = 0;
                loop {
                    let next = aura_direct_map_next_slot(map, slot);
                    if next < 0 {
                        break;
                    }
                    let shadow = aura_direct_map_shadow_at(map, next);
                    let lent = unsafe { &*shadow }.ref_count.load(Ordering::Acquire)
                        == SHADOW_REFERENCE + 1;
                    seen.push((unsafe { value_ref(shadow) }, lent));
                    // Every other box is kept by a holder, which takes a copy.
                    if next % 2 == 1 {
                        unsafe { aura_direct_retain_value(shadow) };
                        unsafe { aura_direct_end_shadow(shadow) };
                        kept.push(shadow);
                    } else {
                        unsafe { aura_direct_end_shadow(shadow) };
                    }
                    slot = next + 1;
                }
                let values: Vec<Value> = seen.iter().map(|(value, _)| value.clone()).collect();
                assert_eq!(values, expected, "{source}");
                // A handle that clears the shared entries lets go of them
                // and leaves the tape's entries as they were.
                let mut cleared = unsafe { value_ref(map) };
                if let Value::Map(cleared) = &mut cleared {
                    cleared.entries.clear();
                    assert_eq!(cleared.entries.len(), 0);
                }
                drop(cleared);
                let made = match unsafe { value_ref(map) } {
                    Value::Map(map) => map.entries.unrealized_json().is_none(),
                    _ => panic!("a dict"),
                };
                assert!(seen.iter().all(|(_, lent)| *lent), "{source}");
                drop(seen);
                for boxed in kept {
                    unsafe { aura_direct_release_value(boxed) };
                }
                drop(values);
                drop(expected);
                unsafe { aura_direct_release_value(map) };
                // Every reference the walk took to the tape is given back.
                assert_eq!(std::sync::Arc::strong_count(&tape), count, "{source}");
                made
            };
            // A small object is walked in its tape and never made entries.
            assert!(!walk_source(
                r#"{"n": 1, "z": null, "s": "x", "a": [2, {"b": 3}], "o": {"c": null}, "f": 1.5}"#
            ));
            assert!(!walk_source("{}"));
            // A large one is made entries once.
            let many: Vec<String> = (0..17).map(|key| format!("\"k{key}\": {key}")).collect();
            assert!(walk_source(&format!("{{{}}}", many.join(","))));
            Ok(Value::Unit)
        })
    })
    .expect("the walks run");
}

#[test]
fn a_tape_entry_lent_by_a_walk_outlives_reads_writes_and_drops_around_it() {
    use crate::native_runtime::{
        aura_direct_end_shadow, aura_direct_map_next_slot, aura_direct_map_shadow_at,
        aura_direct_retain_value, SHADOW_REFERENCE,
    };
    run_lightweight_root_task(|| {
        with_direct_task_runtime_scope(|| {
            let source = r#"{"a": 1, "b": "x", "c": [2, {"d": 3}], "e": null}"#;
            let tape = crate::json_tape::JsonTape::parse(source, 8, 100).expect("parses");
            let node = crate::json_tape::JsonNode::root(tape.clone());
            let Some(fields @ Value::Map(_)) = node.payload() else {
                panic!("a dict");
            };
            let expected = ["1", "\"x\"", "[2,{\"d\":3}]", "null"];
            let dumped = |value: &Value| match value {
                Value::EnumVariant(variant) => match variant.payloads.json() {
                    Some(node) => {
                        let mut output = crate::json_codec::BoundedOutput::default();
                        let mut remaining = usize::MAX;
                        node.write(&mut output, None, 0, &mut remaining)
                            .expect("writes");
                        output.text
                    }
                    None => "null".to_string(),
                },
                other => panic!("a json value, not {other:?}"),
            };
            let unrealized =
                |map: *mut crate::native_runtime::OpaqueValue| match unsafe { value_ref(map) } {
                    Value::Map(map) => map.entries.unrealized_json().is_some(),
                    _ => panic!("a dict"),
                };
            let map = boxed_value(fields);
            drop(node);
            // The box is the one holder of the entries, and they of the tape.
            assert_eq!(std::sync::Arc::strong_count(&tape), 2);
            assert!(unrealized(map));
            assert_eq!(aura_direct_map_next_slot(map, 0), 0);
            let first = aura_direct_map_shadow_at(map, 0);
            assert_eq!(
                unsafe { &*first }.ref_count.load(Ordering::Acquire),
                SHADOW_REFERENCE + 1
            );
            // The lent entry is an alias: it took no reference.
            assert_eq!(std::sync::Arc::strong_count(&tape), 2);
            // Mid step, another handle makes the shared entries values,
            // then writes and clears its own: the walked dict keeps its
            // entries, now values, and the alias reads on.
            let mut other = unsafe { value_ref(map) };
            if let Value::Map(other) = &mut other {
                assert_eq!(other.entries.iter().count(), 4);
                other.entries.clear();
            }
            drop(other);
            assert!(!unrealized(map));
            assert_eq!(dumped(&unsafe { value_ref(first) }), expected[0]);
            // A holder keeps the box past the step: it gets a copy that
            // holds the tape.
            unsafe { aura_direct_retain_value(first) };
            unsafe { aura_direct_end_shadow(first) };
            // The rest of the walk reads the entries the dict made, at the
            // same slots, since a tape object repeats no key.
            let mut seen = vec![dumped(&unsafe { value_ref(first) })];
            let mut slot = 1;
            loop {
                let next = aura_direct_map_next_slot(map, slot);
                if next < 0 {
                    break;
                }
                let shadow = aura_direct_map_shadow_at(map, next);
                seen.push(dumped(&unsafe { value_ref(shadow) }));
                unsafe { aura_direct_end_shadow(shadow) };
                slot = next + 1;
            }
            assert_eq!(seen, expected);
            // The dict goes, and the kept copy still reads its node.
            unsafe { aura_direct_release_value(map) };
            assert_eq!(std::sync::Arc::strong_count(&tape), 2);
            assert_eq!(dumped(&unsafe { value_ref(first) }), expected[0]);
            unsafe { aura_direct_release_value(first) };
            assert_eq!(std::sync::Arc::strong_count(&tape), 1);
            Ok(Value::Unit)
        })
    })
    .expect("the walk runs");
}

#[test]
fn scalar_entry_loans_read_a_parsed_objects_nodes_where_they_lie() {
    use crate::native_runtime::{aura_direct_json_as_scalar, aura_direct_map_get_scalar_lent};
    run_lightweight_root_task(|| {
        with_direct_task_runtime_scope(|| {
            let tape =
                crate::json_tape::JsonTape::parse(r#"{"a": 7, "b": "x", "c": true}"#, 8, 100)
                    .expect("parses");
            let node = crate::json_tape::JsonNode::root(tape);
            let fields = node.payload().expect("a dict");
            // The value's own box and the dict over its tape lend the same
            // nodes.
            let doc = boxed_value(node.into_value());
            let map = boxed_value(fields);
            let [key_a, key_b, key_c, key_z] =
                ["a", "b", "c", "z"].map(|key| boxed_value(text(key)));
            let key_int = boxed_value(int64(1));
            let scalar = |word, kind| {
                let mut out = 0;
                let held = aura_direct_json_as_scalar(word, kind, &mut out);
                (held, out)
            };
            for object in [doc, map] {
                let lent = aura_direct_map_get_scalar_lent(object, key_a);
                assert_eq!(lent as usize & 3, 2, "a node's address");
                assert_eq!(scalar(lent, 0), (1, 7));
                assert_eq!(scalar(lent, 1), (0, 0));
                assert_eq!(scalar(lent, 2), (0, 0));
                let flag = aura_direct_map_get_scalar_lent(object, key_c);
                assert_eq!(scalar(flag, 2), (1, 1));
                let other = aura_direct_map_get_scalar_lent(object, key_b);
                assert_eq!(scalar(other, 0), (0, 0));
                assert!(aura_direct_map_get_scalar_lent(object, key_z).is_null());
            }
            // A key that is not a `str` looks the entries up as values, and
            // the dict then lends the value it keeps.
            assert!(aura_direct_map_get_scalar_lent(map, key_int).is_null());
            let lent = aura_direct_map_get_scalar_lent(map, key_a);
            assert_eq!(lent as usize & 3, 1, "a value's address");
            assert_eq!(scalar(lent, 0), (1, 7));

            // A value another thread can reach hands out a box instead.
            unsafe { share_direct_value(doc) };
            let copy = aura_direct_map_get_scalar_lent(doc, key_a);
            assert_eq!(copy as usize & 3, 0, "a box");
            assert_eq!(scalar(copy, 0), (1, 7));
            unsafe { aura_direct_release_value(copy) };
            assert!(aura_direct_map_get_scalar_lent(doc, key_z).is_null());
            for boxed in [key_a, key_b, key_c, key_z, key_int, map, doc] {
                unsafe { aura_direct_release_value(boxed) };
            }
            Ok(Value::Unit)
        })
    })
    .expect("the lookups run");
}

#[test]
fn scalar_entry_loans_read_the_same_nodes_through_a_shared_key_or_a_frozen_object() {
    use crate::native_runtime::{aura_direct_json_as_scalar, aura_direct_map_get_scalar_lent};
    run_lightweight_root_task(|| {
        with_direct_task_runtime_scope(|| {
            let parse = || {
                let tape = crate::json_tape::JsonTape::parse(r#"{"a": 7, "bb": 9}"#, 8, 100)
                    .expect("parses");
                boxed_value(crate::json_tape::JsonNode::root(tape).into_value())
            };
            let scalar = |word| {
                let mut out = 0;
                let held = aura_direct_json_as_scalar(word, 0, &mut out);
                (held, out)
            };
            let confined = parse();
            let frozen = parse();
            unsafe { crate::native_runtime::freeze_direct_value(frozen) };
            for share_key in [false, true] {
                let [key_a, key_b, key_z] = ["a", "bb", "z"].map(|key| boxed_value(text(key)));
                if share_key {
                    for key in [key_a, key_b, key_z] {
                        unsafe { share_direct_value(key) };
                    }
                }
                for object in [confined, frozen] {
                    let lent = aura_direct_map_get_scalar_lent(object, key_a);
                    assert_eq!(lent as usize & 3, 2, "a node's address");
                    assert_eq!(scalar(lent), (1, 7));
                    let other = aura_direct_map_get_scalar_lent(object, key_b);
                    assert_eq!(scalar(other), (1, 9));
                    assert!(aura_direct_map_get_scalar_lent(object, key_z).is_null());
                }
                for key in [key_a, key_b, key_z] {
                    unsafe { aura_direct_release_value(key) };
                }
            }
            unsafe { aura_direct_release_value(confined) };
            Ok(Value::Unit)
        })
    })
    .expect("the lookups run");
}

#[test]
fn a_json_node_lookup_by_a_keys_bytes_finds_the_node_a_lookup_by_its_box_lends() {
    use crate::native_runtime::{
        aura_direct_json_node_lookup_str, aura_direct_map_empty, aura_direct_map_get_node_shadow,
        aura_direct_map_get_scalar_lent, aura_direct_map_insert_in_place, JSON_TAPE_MISS,
    };
    let _layout = json_layout(FIRST_TEST_ACCESS + 68);
    run_lightweight_root_task(|| {
        with_direct_task_runtime_scope(|| {
            let parse = || {
                let tape = crate::json_tape::JsonTape::parse(
                    r#"{"n": 7, "s": "x", "a longer key name": 9}"#,
                    8,
                    100,
                )
                .expect("parses");
                crate::json_tape::JsonNode::root(tape)
            };
            let confined = boxed_value(parse().into_value());
            let fields = boxed_value(parse().payload().expect("a dict"));
            let frozen = boxed_value(parse().into_value());
            unsafe { crate::native_runtime::freeze_direct_value(frozen) };
            let keys = ["n", "s", "a longer key name", "missing", ""];
            // A confined or frozen document, or the dict over its tape, finds
            // the node the lookups by a box lend.
            for object in [confined, fields, frozen] {
                for key in keys {
                    let boxed = boxed_value(text(key));
                    let found = aura_direct_json_node_lookup_str(object, key.as_ptr(), key.len());
                    assert_eq!(
                        found,
                        aura_direct_map_get_scalar_lent(object, boxed),
                        "{key}"
                    );
                    assert_eq!(
                        found,
                        aura_direct_map_get_node_shadow(object, boxed),
                        "{key}"
                    );
                    assert_ne!(found as usize, JSON_TAPE_MISS, "{key}");
                    unsafe { aura_direct_release_value(boxed) };
                }
            }
            // Any other value is left to the lookup by a box: one another
            // thread can reach, a dict of values, and a value that is no
            // dict.
            let shared = boxed_value(parse().into_value());
            unsafe { share_direct_value(shared) };
            let plain = aura_direct_map_empty();
            aura_direct_map_insert_in_place(plain, boxed_value(text("n")), boxed_value(int64(3)));
            let number = boxed_value(int64(1));
            for object in [shared, plain, number] {
                for key in keys {
                    let found = aura_direct_json_node_lookup_str(object, key.as_ptr(), key.len());
                    assert_eq!(found as usize, JSON_TAPE_MISS, "{key}");
                }
            }
            for boxed in [confined, fields, shared, plain, number] {
                unsafe { aura_direct_release_value(boxed) };
            }
            Ok(Value::Unit)
        })
    })
    .expect("the lookups run");
}

#[test]
fn matched_entry_loans_read_text_and_array_lengths_at_a_parsed_objects_nodes() {
    use crate::native_runtime::{
        aura_direct_end_shadow, aura_direct_json_array_len, aura_direct_json_string_copy,
        aura_direct_map_get_node_shadow,
    };
    let layout = json_layout(FIRST_TEST_ACCESS + 68);
    run_lightweight_root_task(|| {
        with_direct_task_runtime_scope(|| {
            let tape = crate::json_tape::JsonTape::parse(
                r#"{"s": "caf\u00e9", "a": [1, [2], 3], "n": 7}"#,
                8,
                100,
            )
            .expect("parses");
            let node = crate::json_tape::JsonNode::root(tape);
            let fields = node.payload().expect("a dict");
            let doc = boxed_value(node.into_value());
            let map = boxed_value(fields);
            let [key_s, key_a, key_n, key_z] =
                ["s", "a", "n", "z"].map(|key| boxed_value(text(key)));
            let key_int = boxed_value(int64(1));
            let text_of = |boxed: *mut crate::native_runtime::OpaqueValue| {
                let value = unsafe { value_ref(boxed) };
                unsafe { aura_direct_release_value(boxed) };
                match value {
                    Value::String(text) => text.as_str().to_string(),
                    other => panic!("a str, not {other:?}"),
                }
            };
            // The value's own box and the dict over its tape lend the same
            // nodes, which hold the text and the length.
            for object in [doc, map] {
                let lent = aura_direct_map_get_node_shadow(object, key_s);
                assert_eq!(lent as usize & 3, 2, "a node's address");
                assert_eq!(
                    text_of(unsafe { aura_direct_json_string_copy(object, lent) }),
                    "caf\u{e9}"
                );
                let lent = aura_direct_map_get_node_shadow(object, key_a);
                assert_eq!(lent as usize & 3, 2, "a node's address");
                assert_eq!(unsafe { aura_direct_json_array_len(lent) }, 3);
                assert!(aura_direct_map_get_node_shadow(object, key_z).is_null());
            }
            // A key that is not a `str` looks the entries up as values, and
            // the dict then hands out a box, which reads the same.
            assert!(aura_direct_map_get_node_shadow(map, key_int).is_null());
            for (key, read) in [(key_s, 0), (key_a, 1)] {
                let shadow = aura_direct_map_get_node_shadow(map, key);
                assert_eq!(shadow as usize & 3, 0, "a box");
                if read == 0 {
                    let copy =
                        unsafe { aura_direct_json_string_copy(std::ptr::null_mut(), shadow) };
                    assert_eq!(text_of(copy), "caf\u{e9}");
                } else {
                    assert_eq!(unsafe { aura_direct_json_array_len(shadow) }, 3);
                }
                unsafe { aura_direct_end_shadow(shadow) };
            }
            // A value another thread can reach hands out a box too.
            unsafe { share_direct_value(doc) };
            let boxed = aura_direct_map_get_node_shadow(doc, key_a);
            assert_eq!(boxed as usize & 3, 0, "a box");
            assert_eq!(unsafe { aura_direct_json_array_len(boxed) }, 3);
            unsafe { aura_direct_end_shadow(boxed) };
            assert!(aura_direct_map_get_node_shadow(doc, key_z).is_null());

            // Variants kept in the layout, and as values, read the same.
            let elements = vec![
                json_typed(layout, "Int", vec![int64(1)]),
                json_typed(layout, "Null", Vec::new()),
            ];
            let list = Value::Vec(crate::runtime_value::VecValue {
                element_type: crate::runtime_value::SharedType::named("json.Value"),
                elements: elements.into(),
                str_view: Default::default(),
            });
            let plain = |name: &str, payload: Value| {
                Value::EnumVariant(EnumVariantValue {
                    enum_name: layout.enum_name().clone(),
                    variant_name: RuntimeName::from(name),
                    payloads: VariantPayloads::Values(vec![payload]),
                })
            };
            for string in [
                json_typed(layout, "String", vec![text("typed")]),
                plain("String", text("typed")),
            ] {
                let boxed = boxed_value(string);
                let copy = unsafe { aura_direct_json_string_copy(std::ptr::null_mut(), boxed) };
                assert_eq!(text_of(copy), "typed");
                unsafe { aura_direct_release_value(boxed) };
            }
            for array in [
                json_typed(layout, "Array", vec![list.clone()]),
                plain("Array", list),
            ] {
                let boxed = boxed_value(array);
                assert_eq!(unsafe { aura_direct_json_array_len(boxed) }, 2);
                unsafe { aura_direct_release_value(boxed) };
            }
            for boxed in [key_s, key_a, key_n, key_z, key_int, map, doc] {
                unsafe { aura_direct_release_value(boxed) };
            }
            Ok(Value::Unit)
        })
    })
    .expect("the reads run");
}

#[test]
fn a_shadow_of_a_parsed_document_has_the_shape_of_its_type() {
    use crate::native_runtime::{
        aura_direct_end_shadow, aura_direct_map_get_int64_shadow,
        aura_direct_map_set_index_int64_key,
    };
    run_lightweight_root_task(|| {
        with_direct_task_runtime_scope(|| {
            // The thread that registers the layout reads it as `json.Value`'s.
            let layout = json_layout(FIRST_TEST_ACCESS + 68);
            let tape = crate::json_tape::JsonTape::parse(r#"{"s": "x"}"#, 8, 100).expect("parses");
            let doc = boxed_value(crate::json_tape::JsonNode::root(tape).into_value());
            let docs = crate::native_runtime::aura_direct_map_empty();
            aura_direct_map_set_index_int64_key(docs, 4, doc);
            // The tag of the static type that follows the read finds the
            // shape already there.
            let shadow = aura_direct_map_get_int64_shadow(docs, 4);
            let header = unsafe { &*shadow };
            assert_eq!(header.shape_tag.load(Ordering::Relaxed), layout.shape_tag());
            unsafe { aura_direct_end_shadow(shadow) };
            assert!(aura_direct_map_get_int64_shadow(docs, 5).is_null());
            unsafe { aura_direct_release_value(docs) };
            Ok(Value::Unit)
        })
    })
    .expect("the read runs");
}

#[test]
fn a_matched_entry_read_of_another_variant_traps() {
    use crate::native_runtime::{
        aura_direct_json_array_len, aura_direct_json_string_copy, aura_direct_map_get_node_shadow,
    };
    let layout = json_layout(FIRST_TEST_ACCESS + 68);
    fn parsed() -> *mut crate::native_runtime::OpaqueValue {
        let tape = crate::json_tape::JsonTape::parse(r#"{"s": "x", "a": [1], "n": 7}"#, 8, 100)
            .expect("parses");
        boxed_value(crate::json_tape::JsonNode::root(tape).into_value())
    }
    // A node of another tag.
    for key in ["a", "n"] {
        let message = runtime_failure(move || {
            let doc = parsed();
            let lent = aura_direct_map_get_node_shadow(doc, boxed_value(text(key)));
            unsafe { aura_direct_json_string_copy(doc, lent) };
        });
        assert!(
            message.contains("expected a `json.Value.String`"),
            "{message}"
        );
    }
    for key in ["s", "n"] {
        let message = runtime_failure(move || {
            let doc = parsed();
            let lent = aura_direct_map_get_node_shadow(doc, boxed_value(text(key)));
            unsafe { aura_direct_json_array_len(lent) };
        });
        assert!(
            message.contains("expected a `json.Value.Array`"),
            "{message}"
        );
    }
    // A node read through a value that is no document of its tape.
    let message = runtime_failure(|| {
        let doc = parsed();
        let lent = aura_direct_map_get_node_shadow(doc, boxed_value(text("s")));
        unsafe { aura_direct_json_string_copy(boxed_value(int64(1)), lent) };
    });
    assert!(
        message.contains("expected a `json.Value.String`"),
        "{message}"
    );
    // Boxes of other values.
    fn other(layout: &'static EnumLayout, index: usize) -> Value {
        let plain = |name: &str| {
            Value::EnumVariant(EnumVariantValue {
                enum_name: layout.enum_name().clone(),
                variant_name: RuntimeName::from(name),
                payloads: VariantPayloads::Values(vec![int64(1)]),
            })
        };
        match index {
            0 => int64(1),
            1 => crate::json_tape::JsonNode::root(
                crate::json_tape::JsonTape::parse("7", 8, 100).expect("parses"),
            )
            .into_value(),
            2 => json_typed(layout, "Int", vec![int64(1)]),
            3 => plain("String"),
            _ => plain("Array"),
        }
    }
    for index in 0..5 {
        let message = runtime_failure(move || {
            let boxed = boxed_value(other(layout, index));
            unsafe { aura_direct_json_string_copy(std::ptr::null_mut(), boxed) };
        });
        assert!(
            message.contains("expected a `json.Value.String`"),
            "{message}"
        );
        let message = runtime_failure(move || {
            let boxed = boxed_value(other(layout, index));
            unsafe { aura_direct_json_array_len(boxed) };
        });
        assert!(
            message.contains("expected a `json.Value.Array`"),
            "{message}"
        );
    }
}

#[test]
fn lookups_read_a_parsed_objects_own_box_as_its_dict() {
    use crate::native_runtime::{
        aura_direct_end_shadow, aura_direct_map_get_payload, aura_direct_map_get_shadow,
    };
    run_lightweight_root_task(|| {
        with_direct_task_runtime_scope(|| {
            let tape = crate::json_tape::JsonTape::parse(r#"{"a": [1], "b": "x"}"#, 8, 100)
                .expect("parses");
            let doc = boxed_value(crate::json_tape::JsonNode::root(tape).into_value());
            let key_a = boxed_value(text("a"));
            let key_z = boxed_value(text("z"));
            let variant_of = |boxed: *mut crate::native_runtime::OpaqueValue| match unsafe {
                value_ref(boxed)
            } {
                Value::EnumVariant(variant) => variant.variant_name.as_str().to_string(),
                other => panic!("a variant, not {other:?}"),
            };
            // A borrowing loan of an entry in a tape takes a box of its own,
            // which its end releases.
            let shadow = aura_direct_map_get_shadow(doc, key_a);
            assert_eq!(variant_of(shadow), "Array");
            assert_eq!(unsafe { &*shadow }.ref_count.load(Ordering::Acquire), 1);
            unsafe { aura_direct_end_shadow(shadow) };
            assert!(aura_direct_map_get_shadow(doc, key_z).is_null());
            let copy = aura_direct_map_get_payload(doc, key_a);
            assert_eq!(variant_of(copy), "Array");
            unsafe { aura_direct_release_value(copy) };
            assert!(aura_direct_map_get_payload(doc, key_z).is_null());
            for boxed in [key_a, key_z, doc] {
                unsafe { aura_direct_release_value(boxed) };
            }
            Ok(Value::Unit)
        })
    })
    .expect("the lookups run");
}

#[test]
fn a_dict_lends_a_parsed_document_it_keeps_to_a_borrowing_loan() {
    use crate::native_runtime::{
        aura_direct_end_shadow, aura_direct_map_empty, aura_direct_map_get_int64_shadow,
        aura_direct_map_insert_in_place, SHADOW_REFERENCE,
    };
    run_lightweight_root_task(|| {
        with_direct_task_runtime_scope(|| {
            let tape = crate::json_tape::JsonTape::parse(r#"{"a": 1}"#, 8, 100).expect("parses");
            let doc = crate::json_tape::JsonNode::root(tape).into_value();
            let docs = aura_direct_map_empty();
            aura_direct_map_insert_in_place(docs, boxed_value(int64(4)), boxed_value(doc.clone()));
            // The box reads the entry's own reference to the tape, and it
            // looks shared to every check.
            let shadow = aura_direct_map_get_int64_shadow(docs, 4);
            assert_eq!(
                unsafe { &*shadow }.ref_count.load(Ordering::Acquire),
                SHADOW_REFERENCE + 1
            );
            assert_eq!(unsafe { value_ref(shadow) }, doc);
            // Ending the loan leaves the dict's document as it was.
            unsafe { aura_direct_end_shadow(shadow) };
            let again = aura_direct_map_get_int64_shadow(docs, 4);
            assert_eq!(unsafe { value_ref(again) }, doc);
            unsafe { aura_direct_end_shadow(again) };
            unsafe { aura_direct_release_value(docs) };
            Ok(Value::Unit)
        })
    })
    .expect("the loans run");
}

#[test]
fn a_literal_documents_tape_is_built_value_by_value() {
    use crate::native_runtime::{
        aura_direct_json_tape_bool, aura_direct_json_tape_close, aura_direct_json_tape_finish,
        aura_direct_json_tape_float, aura_direct_json_tape_int, aura_direct_json_tape_null,
        aura_direct_json_tape_open, aura_direct_json_tape_string, aura_direct_json_tape_text,
        json_dumps_runtime,
    };
    run_lightweight_root_task(|| {
        with_direct_task_runtime_scope(|| {
            let none = (std::ptr::null(), -1_isize);
            let key = |key: &'static str| (key.as_ptr(), key.len() as isize);
            // A build that stopped part way leaves nothing in the next one.
            aura_direct_json_tape_open(none.0, none.1, 3, 1);
            aura_direct_json_tape_int("stale".as_ptr(), 5, 1);
            aura_direct_json_tape_open(none.0, none.1, 3, 7);
            let (ptr, len) = key("n");
            aura_direct_json_tape_int(ptr, len, -7);
            let (ptr, len) = key("f");
            aura_direct_json_tape_float(ptr, len, 1.5);
            let (ptr, len) = key("t");
            aura_direct_json_tape_bool(ptr, len, 1);
            let (ptr, len) = key("z");
            aura_direct_json_tape_null(ptr, len);
            let (ptr, len) = key("s");
            aura_direct_json_tape_text(ptr, len, "lit".as_ptr(), 3);
            // An entry may be keyed by the empty string.
            let (ptr, len) = key("");
            let made = boxed_value(text("made"));
            unsafe { aura_direct_json_tape_string(ptr, len, made) };
            let (ptr, len) = key("list");
            aura_direct_json_tape_open(ptr, len, 0, 3);
            aura_direct_json_tape_bool(none.0, none.1, 0);
            aura_direct_json_tape_open(none.0, none.1, 1, 0);
            aura_direct_json_tape_close();
            aura_direct_json_tape_text(none.0, none.1, "x".as_ptr(), 1);
            aura_direct_json_tape_close();
            aura_direct_json_tape_close();
            let doc = aura_direct_json_tape_finish();
            let value = unsafe { value_ref(doc) };
            let Value::EnumVariant(variant) = &value else {
                panic!("a variant, not {value:?}");
            };
            assert_eq!(variant.variant_name.as_str(), "Object");
            assert!(variant.payloads.json().is_some());
            assert_eq!(
                json_dumps_runtime(&value, None).expect("dumps"),
                r#"{"":"made","f":1.5,"list":[false,{},"x"],"n":-7,"s":"lit","t":true,"z":null}"#
            );
            unsafe { aura_direct_release_value(doc) };

            // A float json cannot spell is reported as a tree's is.
            aura_direct_json_tape_open(none.0, none.1, 2, 1);
            aura_direct_json_tape_float(none.0, none.1, f64::NAN);
            aura_direct_json_tape_close();
            let doc = aura_direct_json_tape_finish();
            let error = json_dumps_runtime(&unsafe { value_ref(doc) }, None)
                .expect_err("no json spells the number");
            assert!(error.message.contains("finite"), "{}", error.message);
            unsafe { aura_direct_release_value(doc) };
            Ok(Value::Unit)
        })
    })
    .expect("the builds run");
}

#[test]
fn a_literal_documents_string_must_be_a_str() {
    use crate::native_runtime::{aura_direct_json_tape_open, aura_direct_json_tape_string};
    let message = runtime_failure(|| {
        aura_direct_json_tape_open(std::ptr::null(), -1, 2, 1);
        let number = boxed_value(int64(1));
        unsafe { aura_direct_json_tape_string(std::ptr::null(), -1, number) };
    });
    assert!(message.contains("expected `str`"), "{message}");
}

#[test]
fn appended_typed_variants_keep_their_own_boxes() {
    in_task(|| {
        let prefix = "Appended";
        let layout = layout(prefix, FIRST_TEST_ACCESS + 80);
        let cell: &'static EnumLayoutCell = Box::leak(Box::default());
        unsafe { celled_enum_layout(cell, descriptor(prefix).as_bytes(), layout.access()) }
            .expect("registered");
        let list = boxed_value(Value::Vec(crate::runtime_value::VecValue {
            element_type: crate::runtime_value::SharedType::from(Type::named(format!(
                "{prefix}Shape"
            ))),
            elements: crate::list_elements::ListElements::new(),
            str_view: Default::default(),
        }));
        let boxes = || match unsafe { value_ref(list) } {
            Value::Vec(crate::runtime_value::VecValue {
                elements: crate::list_elements::ListElements::Boxes(boxes),
                ..
            }) => boxes.iter().map(ElementBox::as_ptr).collect::<Vec<_>>(),
            other => panic!("the list keeps boxes, found {other:?}"),
        };
        // A variant with one reference joins the list in its own box.
        let first = unsafe { aura_direct_enum_new_typed(cell, 1) };
        aura_direct_vec_push_in_place(list, first);
        assert_eq!(boxes(), vec![first]);
        // A variant whose payloads are values is taken out of its box.
        aura_direct_vec_push_in_place(list, boxed_value(variant(prefix, "Circle", vec![])));
        assert_eq!(boxes().len(), 2);
        assert_ne!(boxes()[1], first);
        for _ in 0..2 {
            aura_direct_vec_push_in_place(list, unsafe { aura_direct_enum_new_typed(cell, 1) });
        }
        use crate::native_runtime::with_value;
        let handles = boxes();
        let outer = boxed_value(Value::Vec(crate::runtime_value::VecValue {
            element_type: unsafe {
                with_value(list, crate::native_runtime::inferred_collection_type)
            }
            .into(),
            elements: crate::list_elements::ListElements::new(),
            str_view: Default::default(),
        }));
        aura_direct_vec_push_in_place(outer, list);
        let check = |value: &Value| {
            let (_, ptr, len, _, _) = list_view_of(value);
            let start = std::ptr::from_ref(value) as usize;
            assert_eq!(len, 4);
            assert!(ptr >= start && ptr + 4 * size_of::<usize>() <= start + size_of::<Value>());
        };
        unsafe {
            with_value(list, |row| {
                check(row);
                let Value::Vec(vector) = row else {
                    unreachable!()
                };
                let crate::list_elements::ListElements::Boxes(values) = &vector.elements else {
                    unreachable!()
                };
                assert_eq!(
                    values.iter().map(ElementBox::as_ptr).collect::<Vec<_>>(),
                    handles
                );
            })
        };
        let copy = boxed_value(unsafe { value_ref(list) });
        unsafe { aura_direct_release_value(outer) };
        unsafe { with_value(copy, check) };
        aura_direct_vec_push_in_place(copy, unsafe { aura_direct_enum_new_typed(cell, 1) });
        assert_eq!(unsafe { with_value(copy, list_view_of) }.2, 5);
        unsafe { aura_direct_release_value(copy) };
    });
}

#[test]
fn a_unit_variant_cell_keeps_the_shared_box_until_the_program_ends() {
    in_task(|| {
        let prefix = "Celled";
        let layout = layout(prefix, FIRST_TEST_ACCESS + 81);
        let cell: &'static EnumLayoutCell = Box::leak(Box::default());
        unsafe { celled_enum_layout(cell, descriptor(prefix).as_bytes(), layout.access()) }
            .expect("registered");
        let slot: &'static AtomicUsize = Box::leak(Box::default());
        // The first build fills the word with the variant's one box, and a
        // later one leaves it as it is.
        let point = unsafe { aura_direct_enum_unit_cell(cell, 0, slot) };
        assert!(unsafe { &*point }.is_frozen());
        assert_eq!(slot.load(Ordering::Acquire), point as usize);
        assert_eq!(unsafe { aura_direct_enum_unit_cell(cell, 0, slot) }, point);
        assert_eq!(unsafe { aura_direct_enum_new_typed(cell, 0) }, point);
        // Without a word, or for a variant with payloads, nothing is kept.
        assert_eq!(
            unsafe { aura_direct_enum_unit_cell(cell, 0, std::ptr::null()) },
            point
        );
        let other: &'static AtomicUsize = Box::leak(Box::default());
        let circle = unsafe { aura_direct_enum_unit_cell(cell, 1, other) };
        assert!(!unsafe { &*circle }.is_frozen());
        assert_eq!(other.load(Ordering::Acquire), 0);
        unsafe { aura_direct_release_value(circle) };
        // The program's end empties the word and leaves the box to its
        // layout.
        empty_unit_variant_cells();
        assert_eq!(slot.load(Ordering::Acquire), 0);
        assert!(unsafe { &*point }.is_frozen());
    });
}

#[test]
fn a_variant_takes_its_payload_boxes_as_it_is_built() {
    in_task(|| {
        let prefix = "Boxed";
        let layout = layout(prefix, FIRST_TEST_ACCESS + 82);
        let cell: &'static EnumLayoutCell = Box::leak(Box::default());
        unsafe { celled_enum_layout(cell, descriptor(prefix).as_bytes(), layout.access()) }
            .expect("registered");
        // A pair of a shared variant and a new one of its own.
        let point = unsafe { aura_direct_enum_new_typed(cell, 0) };
        let circle = unsafe { aura_direct_enum_new_typed(cell, 1) };
        let boxes = [point, circle];
        let pair = unsafe { aura_direct_enum_new_typed_boxes(cell, 3, boxes.as_ptr(), 2) };
        let header = unsafe { &*pair };
        assert_eq!(header.list_access.load(Ordering::Relaxed), layout.access());
        assert_eq!(header.list_len.get(), 3);
        assert_eq!(aura_direct_variant_take_payload(pair, 0), point);
        let taken = aura_direct_variant_take_payload(pair, 1);
        assert_eq!(taken, circle);
        unsafe { aura_direct_release_value(taken) };
        unsafe { aura_direct_release_value(pair) };
    });
    let failure = runtime_failure(|| {
        let cell: &'static EnumLayoutCell = Box::leak(Box::default());
        unsafe { aura_direct_enum_new_typed_boxes(cell, 3, std::ptr::null(), 0) };
    });
    assert!(failure.contains("before it was registered"), "{failure}");
    let failure = runtime_failure(|| {
        let layout = layout("BoxIndex", FIRST_TEST_ACCESS + 85);
        let cell: &'static EnumLayoutCell = Box::leak(Box::default());
        unsafe { celled_enum_layout(cell, descriptor("BoxIndex").as_bytes(), layout.access()) }
            .expect("registered");
        unsafe { aura_direct_enum_new_typed_boxes(cell, 9, std::ptr::null(), 0) };
    });
    assert!(failure.contains("invalid enum variant index"), "{failure}");
    let failure = runtime_failure(|| {
        let layout = layout("BoxUnit", FIRST_TEST_ACCESS + 86);
        let cell: &'static EnumLayoutCell = Box::leak(Box::default());
        unsafe { celled_enum_layout(cell, descriptor("BoxUnit").as_bytes(), layout.access()) }
            .expect("registered");
        unsafe { aura_direct_enum_new_typed_boxes(cell, 0, std::ptr::null(), 0) };
    });
    assert!(
        failure.contains("wrong number of payload boxes"),
        "{failure}"
    );
    let failure = runtime_failure(|| {
        let layout = layout("BoxCount", FIRST_TEST_ACCESS + 83);
        let cell: &'static EnumLayoutCell = Box::leak(Box::default());
        unsafe { celled_enum_layout(cell, descriptor("BoxCount").as_bytes(), layout.access()) }
            .expect("registered");
        unsafe { aura_direct_enum_new_typed_boxes(cell, 3, std::ptr::null(), 1) };
    });
    assert!(
        failure.contains("wrong number of payload boxes"),
        "{failure}"
    );
    let failure = runtime_failure(|| {
        let layout = layout("BoxNull", FIRST_TEST_ACCESS + 84);
        let cell: &'static EnumLayoutCell = Box::leak(Box::default());
        unsafe { celled_enum_layout(cell, descriptor("BoxNull").as_bytes(), layout.access()) }
            .expect("registered");
        let boxes = [std::ptr::null_mut(), std::ptr::null_mut()];
        unsafe { aura_direct_enum_new_typed_boxes(cell, 3, boxes.as_ptr(), 2) };
    });
    assert!(failure.contains("null field value"), "{failure}");
}

#[test]
fn a_typed_variant_box_is_the_box_the_general_path_makes() {
    use crate::native_runtime::{boxed_typed_variant, boxed_value_with_type, OpaqueValue};
    in_task(|| {
        let prefix = "Placed";
        let layout = layout(prefix, FIRST_TEST_ACCESS + 97);
        let linked = || {
            crate::native_runtime::with_direct_task_runtime_state(|state| {
                state.owned_values().entries()
            })
        };
        // A variant with no payloads, a scalar, a block on the heap, and
        // two boxes kept in the variant itself.
        for index in 0..4 {
            let name = layout.variant_name(index).expect("a variant");
            let made = boxed_typed_variant(layout, index, name);
            let general = boxed_value_with_type(
                Value::EnumVariant(EnumVariantValue {
                    enum_name: layout.enum_name().clone(),
                    variant_name: name.clone(),
                    payloads: VariantPayloads::Typed(TypedPayloads::new(layout, index)),
                }),
                Some(layout.runtime_type().clone()),
            );
            unsafe { &*general }
                .shape_tag
                .store(layout.shape_tag(), Ordering::Relaxed);
            let typed = |boxed: *mut OpaqueValue| match unsafe { &*(*boxed).value.get() } {
                Value::EnumVariant(EnumVariantValue {
                    payloads: VariantPayloads::Typed(typed),
                    ..
                }) => (typed.is_inline(), typed.data(), typed.variant()),
                other => panic!("expected a typed variant, found {other:?}"),
            };
            let header = |boxed: *mut OpaqueValue| {
                let h = unsafe { &*boxed };
                let (inline, data, _) = typed(boxed);
                // A block kept in the variant lies at the same place in
                // each box; one on the heap lies apart in each.
                let elements = h.list_elements.get();
                assert_eq!(elements, data);
                let place = if inline {
                    elements - boxed as usize
                } else {
                    usize::from(data != 0)
                };
                (
                    place,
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
            assert_eq!(header(made), header(general), "variant {index}");
            assert_eq!(typed(made).0, typed(general).0);
            assert_eq!(typed(made).2, index);
            assert_eq!(unsafe { value_ref(made) }, unsafe { value_ref(general) });
            assert!(linked().contains(&(made as usize, 1)));
            unsafe { aura_direct_release_value(made) };
            unsafe { aura_direct_release_value(general) };
            assert!(linked().is_empty());
        }
        // An untracked box of a variant that keeps its block in itself
        // shows the block where the box holds it, as one made the old way.
        for index in 0..4 {
            let variant = || {
                Value::EnumVariant(EnumVariantValue {
                    enum_name: layout.enum_name().clone(),
                    variant_name: layout.variant_name(index).expect("a variant").clone(),
                    payloads: VariantPayloads::Typed(TypedPayloads::new(layout, index)),
                })
            };
            let made = crate::native_runtime::untracked_boxed_value(variant(), None);
            let general = crate::native_runtime::allocate_box(OpaqueValue::new(variant(), None));
            let view = |boxed: *mut OpaqueValue| {
                let h = unsafe { &*boxed };
                let (inline, data, variant) = match unsafe { &*h.value.get() } {
                    Value::EnumVariant(EnumVariantValue {
                        payloads: VariantPayloads::Typed(typed),
                        ..
                    }) => (typed.is_inline(), typed.data(), typed.variant()),
                    other => panic!("expected a typed variant, found {other:?}"),
                };
                assert_eq!(h.list_elements.get(), data);
                (
                    if inline {
                        data - boxed as usize
                    } else {
                        usize::from(data != 0)
                    },
                    variant,
                    h.list_len.get(),
                    h.list_access.load(Ordering::Relaxed),
                    h.owner.get().is_null(),
                )
            };
            assert_eq!(view(made), view(general), "variant {index}");
            unsafe { release_untracked_value(made) };
            unsafe { release_untracked_value(general) };
        }
    });
}

#[test]
fn a_released_variant_frees_its_payload_boxes_with_it() {
    in_task(|| {
        let prefix = "Freed";
        let layout = layout(prefix, FIRST_TEST_ACCESS + 87);
        let cell: &'static EnumLayoutCell = Box::leak(Box::default());
        unsafe { celled_enum_layout(cell, descriptor(prefix).as_bytes(), layout.access()) }
            .expect("registered");
        let point = unsafe { aura_direct_enum_new_typed(cell, 0) };
        let circle = unsafe { aura_direct_enum_new_typed(cell, 1) };
        let inner =
            unsafe { aura_direct_enum_new_typed_boxes(cell, 3, [point, circle].as_ptr(), 2) };
        let named = boxed_value(typed(
            prefix,
            FIRST_TEST_ACCESS + 87,
            "Named",
            vec![text("kept"), int32(4)],
        ));
        // Another reference keeps one payload alive after its tree goes.
        unsafe { retain_untracked_value(named) };
        let outer =
            unsafe { aura_direct_enum_new_typed_boxes(cell, 3, [inner, named].as_ptr(), 2) };
        unsafe { aura_direct_release_last_owned_variant(outer) };
        assert_eq!(unsafe { &*named }.ref_count.load(Ordering::Relaxed), 1);
        assert!(unsafe { &*point }.is_frozen());
        unsafe { release_untracked_value(named) };
        // A box the ledger owns twice only loses a reference, and a shared
        // one takes the whole release.
        let twice = unsafe { aura_direct_enum_new_typed(cell, 1) };
        unsafe { aura_direct_retain_value(twice) };
        unsafe { aura_direct_release_last_owned_variant(twice) };
        assert_eq!(unsafe { &*twice }.ref_count.load(Ordering::Relaxed), 1);
        unsafe { aura_direct_release_last_owned_variant(twice) };
        let shared = unsafe { aura_direct_enum_new_typed(cell, 1) };
        unsafe { share_direct_value(shared) };
        unsafe { aura_direct_release_last_owned_variant(shared) };
        // A box that holds something else is freed as any box is.
        unsafe { aura_direct_release_last_owned_variant(boxed_value(int64(3))) };
    });
    let failure = runtime_failure(|| {
        let released = boxed_value(int64(5));
        unsafe { &*released }.ref_count.store(0, Ordering::Relaxed);
        unsafe { aura_direct_release_last_owned_variant(released) };
    });
    assert!(failure.contains("already-released"), "{failure}");
}

#[test]
fn a_drained_variant_box_frees_only_its_block_when_it_owns_nothing_else() {
    use crate::native_runtime::{
        boxed_value_with_type, free_direct_value, free_drained_variant_box, OpaqueValue,
    };
    fn unit(enum_name: RuntimeName, variant_name: RuntimeName) -> Value {
        Value::EnumVariant(EnumVariantValue {
            enum_name,
            variant_name,
            payloads: Vec::<Value>::new().into(),
        })
    }
    fn fixed() -> Value {
        unit(
            RuntimeName::from_static("Drained"),
            RuntimeName::from_static("Leaf"),
        )
    }
    // Outside a task no ledger links a box. Static names and no lock leave
    // only the block, which the call frees.
    assert!(unsafe { free_drained_variant_box(boxed_value(fixed())) });
    assert!(unsafe {
        free_drained_variant_box(boxed_value_with_type(
            fixed(),
            Some(RuntimeName::from_static("Drained")),
        ))
    });
    // Anything that owns more is left for the general drop.
    let keeps = |boxed: *mut OpaqueValue| {
        assert!(!unsafe { free_drained_variant_box(boxed) });
        unsafe { free_direct_value(boxed) };
    };
    keeps(boxed_value(int64(3)));
    keeps(boxed_value(unit(
        RuntimeName::from("Drained"),
        RuntimeName::from_static("Leaf"),
    )));
    keeps(boxed_value(unit(
        RuntimeName::from_static("Drained"),
        RuntimeName::from("Leaf"),
    )));
    keeps(boxed_value_with_type(
        fixed(),
        Some(RuntimeName::from("Drained")),
    ));
    let shared = boxed_value(fixed());
    unsafe { share_direct_value(shared) };
    keeps(shared);
    // A box a task's ledger still links leaves the ledger as it is freed.
    in_task(|| {
        let linked = boxed_value(fixed());
        assert!(!unsafe { free_drained_variant_box(linked) });
        unsafe { free_direct_value(linked) };
    });
    // A tree of variants built in a layout is freed this way, node by node.
    in_task(|| {
        let prefix = "Drained";
        let layout = layout(prefix, FIRST_TEST_ACCESS + 96);
        let cell: &'static EnumLayoutCell = Box::leak(Box::default());
        unsafe { celled_enum_layout(cell, descriptor(prefix).as_bytes(), layout.access()) }
            .expect("registered");
        let mut tree = unsafe { aura_direct_enum_new_typed(cell, 0) };
        for _ in 0..1000 {
            let leaf = unsafe { aura_direct_enum_new_typed(cell, 1) };
            tree = unsafe { aura_direct_enum_new_typed_boxes(cell, 3, [tree, leaf].as_ptr(), 2) };
        }
        unsafe { aura_direct_release_last_owned_variant(tree) };
    });
}

#[test]
fn a_payload_box_another_reference_holds_goes_in_as_a_copy_with_its_type() {
    in_task(|| {
        let prefix = "SharedIn";
        let layout = layout(prefix, FIRST_TEST_ACCESS + 93);
        let cell: &'static EnumLayoutCell = Box::leak(Box::default());
        unsafe { celled_enum_layout(cell, descriptor(prefix).as_bytes(), layout.access()) }
            .expect("registered");
        let slot = |made: *mut crate::native_runtime::OpaqueValue, variant: usize, at: usize| {
            let block = unsafe { &*made }.list_elements.get() as *mut u8;
            let offset = layout.box_offsets(variant)[at];
            unsafe { (*block.add(offset).cast::<Option<ElementBox>>()).as_ref() }
                .map(ElementBox::as_ptr)
                .expect("a payload box")
        };
        // A typed box with a second reference: the payload takes a copy
        // that keeps the box's type, and the caller's reference goes.
        let held = crate::native_runtime::boxed_typed_value(
            typed(
                prefix,
                FIRST_TEST_ACCESS + 93,
                "Named",
                vec![text("kept"), int32(4)],
            ),
            layout.runtime_type(),
        );
        let other = unsafe { aura_direct_retain_value(held) };
        let point = unsafe { aura_direct_enum_new_typed(cell, 0) };
        let pair = unsafe { aura_direct_enum_new_typed_boxes(cell, 3, [point, held].as_ptr(), 2) };
        let copy = slot(pair, 3, 1);
        assert_ne!(copy, held);
        assert_eq!(unsafe { &*held }.ref_count.load(Ordering::Relaxed), 1);
        assert_eq!(unsafe { &*copy }.ref_count.load(Ordering::Relaxed), 1);
        assert_eq!(unsafe { value_ref(copy) }, unsafe { value_ref(held) });
        assert_eq!(
            unsafe { crate::native_runtime::explicit_runtime_type_name(copy) }.as_deref(),
            Some(&**layout.runtime_type())
        );
        // The copy outlives the reference left behind.
        unsafe { aura_direct_release_value(other) };
        assert_eq!(
            unsafe { value_ref(copy) },
            typed(
                prefix,
                FIRST_TEST_ACCESS + 93,
                "Named",
                vec![text("kept"), int32(4)]
            )
        );
        // The same for a field put into a slot of a variant made empty,
        // with a type only the box records.
        let named = unsafe { aura_direct_enum_new_typed(cell, 2) };
        let text_box = crate::native_runtime::boxed_typed_value(text("t"), "SharedInNote");
        let second = unsafe { aura_direct_retain_value(text_box) };
        let field = unsafe { &*named }.list_elements.get() as *mut u8;
        unsafe {
            aura_direct_instance_put_field(
                field
                    .add(layout.box_offsets(2)[0])
                    .cast::<Option<ElementBox>>(),
                text_box,
            )
        };
        let put = slot(named, 2, 0);
        assert_ne!(put, text_box);
        assert_eq!(unsafe { &*text_box }.ref_count.load(Ordering::Relaxed), 1);
        assert_eq!(unsafe { value_ref(put) }, text("t"));
        assert_eq!(
            unsafe { crate::native_runtime::explicit_runtime_type_name(put) }.as_deref(),
            Some("SharedInNote")
        );
        unsafe { aura_direct_release_value(second) };
        unsafe { aura_direct_release_value(named) };
        unsafe { aura_direct_release_last_owned_variant(pair) };
    });
}

#[test]
fn a_dropped_variant_drops_what_its_heap_block_holds() {
    in_task(|| {
        let prefix = "DropsBlock";
        let layout = layout(prefix, FIRST_TEST_ACCESS + 94);
        let cell: &'static EnumLayoutCell = Box::leak(Box::default());
        unsafe { celled_enum_layout(cell, descriptor(prefix).as_bytes(), layout.access()) }
            .expect("registered");
        // A payload box the variant adopted, which another reference
        // then holds too: dropping the variant gives up the variant's.
        let named = unsafe { aura_direct_enum_new_typed(cell, 2) };
        let block = unsafe { &*named }.list_elements.get() as *mut u8;
        let payload = boxed_value(text("held"));
        unsafe {
            aura_direct_instance_put_field(
                block
                    .add(layout.box_offsets(2)[0])
                    .cast::<Option<ElementBox>>(),
                payload,
            )
        };
        let other = unsafe { aura_direct_retain_value(payload) };
        assert_eq!(unsafe { &*payload }.ref_count.load(Ordering::Relaxed), 2);
        unsafe { aura_direct_release_value(named) };
        assert_eq!(unsafe { &*payload }.ref_count.load(Ordering::Relaxed), 1);
        assert_eq!(unsafe { value_ref(other) }, text("held"));
        unsafe { aura_direct_release_value(other) };
        // A variant of bytes in a heap block, and one whose boxes were
        // released, drop as values too.
        let circle = typed(
            prefix,
            FIRST_TEST_ACCESS + 94,
            "Circle",
            vec![Value::Float(2.5)],
        );
        drop(circle);
        let mut pair = typed(
            prefix,
            FIRST_TEST_ACCESS + 94,
            "Pair",
            vec![
                typed(prefix, FIRST_TEST_ACCESS + 94, "Point", Vec::new()),
                typed(prefix, FIRST_TEST_ACCESS + 94, "Point", Vec::new()),
            ],
        );
        let Value::EnumVariant(variant) = &mut pair else {
            panic!("a variant");
        };
        let VariantPayloads::Typed(payloads) = &mut variant.payloads else {
            panic!("typed payloads");
        };
        let mut released = Vec::new();
        assert!(payloads.release_boxes(|boxed| released.push(boxed)));
        assert!(payloads.holds_no_box());
        drop(pair);
        for boxed in released {
            unsafe { release_untracked_value(boxed) };
        }
    });
}

#[test]
fn a_long_chain_of_variants_is_released_without_recursion() {
    in_task(|| {
        let prefix = "Chained";
        let layout = layout(prefix, FIRST_TEST_ACCESS + 92);
        let cell: &'static EnumLayoutCell = Box::leak(Box::default());
        unsafe { celled_enum_layout(cell, descriptor(prefix).as_bytes(), layout.access()) }
            .expect("registered");
        // `Pair(Point, Pair(Point, ...))`, far deeper than the task's stack
        // holds a call for each link of.
        let chain = || {
            let mut chain = unsafe { aura_direct_enum_new_typed(cell, 0) };
            for _ in 0..200_000 {
                let point = unsafe { aura_direct_enum_new_typed(cell, 0) };
                chain = unsafe {
                    aura_direct_enum_new_typed_boxes(cell, 3, [point, chain].as_ptr(), 2)
                };
            }
            chain
        };
        unsafe { aura_direct_release_last_owned_variant(chain()) };
        // So is one whose release takes the general path.
        unsafe { aura_direct_release_value(chain()) };
    });
}

#[test]
fn a_variant_that_drops_a_payload_in_place_keeps_its_boxes_to_its_drop() {
    // `Outer.Wrap` keeps an `Inner`, which holds a string, in its block.
    let inner = EnumDefinition {
        type_params: Vec::new(),
        variants: vec![
            ("Nothing".to_string(), Vec::new()),
            ("Some".to_string(), vec![Type::named("str")]),
        ],
    };
    let outer = EnumDefinition {
        type_params: Vec::new(),
        variants: vec![(
            "Wrap".to_string(),
            vec![Type::named("DropInner"), Type::named("str")],
        )],
    };
    let env = LayoutEnv {
        classes: Default::default(),
        enums: [
            ("DropInner".to_string(), inner),
            ("DropOuter".to_string(), outer),
        ]
        .into(),
    };
    let mut builder = LayoutBuilder::new(&env);
    let root = builder
        .boxed_enum_layout(
            &Type::named("DropOuter"),
            |ty| matches!(ty, Type::Named(name, _) if name == "DropInner"),
        )
        .expect("a layout")
        .expect("an enum");
    let descriptor = encode_layouts(builder.table(), root);
    let layout =
        register_enum_layout(&descriptor, FIRST_TEST_ACCESS + 88).expect("the enum is laid out");
    let mut payloads = TypedPayloads::new(layout, 0);
    assert!(!payloads.release_boxes(|_| panic!("the variant keeps its boxes")));
}

#[test]
fn shared_typed_payloads_support_overlapping_and_concurrent_reads() {
    let prefix = "SharedPayloads";
    let access = FIRST_TEST_ACCESS + 90;
    let circle = typed(prefix, access, "Circle", vec![Value::Float(2.5)]);
    let named = typed(prefix, access, "Named", vec![text("hello"), int32(9)]);
    let pair = typed(prefix, access, "Pair", vec![circle.clone(), named.clone()]);
    let payloads = typed_payloads(&pair);

    let first = payloads.get(0);
    let second = payloads.get(0);
    let first_box = payloads.payload_box(0);
    let second_box = payloads.payload_box(0);
    assert_eq!(first.as_deref(), Some(&circle));
    assert_eq!(second, first);
    assert!(first_box.is_some() && second_box.is_some());

    std::thread::scope(|scope| {
        for _ in 0..4 {
            let shared = payloads;
            let expected_circle = &circle;
            let expected_named = &named;
            scope.spawn(move || {
                for _ in 0..200 {
                    let a = shared.get(0);
                    let b = shared.get(1);
                    let box_a = shared.payload_box(0);
                    assert_eq!(a.as_deref(), Some(expected_circle));
                    assert_eq!(b.as_deref(), Some(expected_named));
                    assert!(box_a.is_some());
                    assert!(shared.boxed_payloads_all(|_| true));
                    let copied = shared.copy_with_boxes(
                        [expected_circle.clone(), expected_named.clone()].into_iter(),
                    );
                    assert_eq!(copied.get(0).as_deref(), Some(expected_circle));
                }
            });
        }
    });

    payloads.refresh_views();
    assert_eq!(payloads.get(0).as_deref(), Some(&circle));
}

#[test]
fn typed_payloads_from_values_drops_only_initialized_slots_on_unwind() {
    use std::cell::Cell;
    use std::sync::Arc;

    use aura_core::layout::{LayoutId, LayoutTable};

    use crate::native_runtime::typed_layout::{FieldOps, FIELD_OPS};
    use crate::native_runtime::RuntimeTypeTag;

    thread_local! {
        static BOX_CALLS: Cell<usize> = const { Cell::new(0) };
        static DROP_CALLS: Cell<usize> = const { Cell::new(0) };
        static FAIL_ON_CALL: Cell<usize> = const { Cell::new(usize::MAX) };
    }

    fn panicking_tagged_box(value: Value, tag: Option<&RuntimeTypeTag>) -> ElementBox {
        let call = BOX_CALLS.with(|c| {
            let n = c.get();
            c.set(n + 1);
            n
        });
        if call == FAIL_ON_CALL.with(Cell::get) {
            panic!("simulated construction unwind");
        }
        (FIELD_OPS.tagged_box)(value, tag)
    }

    unsafe fn counting_drop(table: &LayoutTable, id: LayoutId, ptr: *mut u8) {
        let index = DROP_CALLS.with(|c| {
            let n = c.get();
            c.set(n + 1);
            n
        });
        // Only drop genuinely initialized slots so the reproduction test
        // detects the extra drop call without dereferencing uninitialized bytes.
        let initialized = FAIL_ON_CALL.with(Cell::get);
        if index < initialized {
            unsafe { (FIELD_OPS.drop)(table, id, ptr) };
        }
    }

    static TEST_OPS: FieldOps = FieldOps {
        tagged_box: panicking_tagged_box,
        drop: counting_drop,
        ..FIELD_OPS
    };

    let mut custom = EnumLayout::from_descriptor(descriptor("UnwindTest"), FIRST_TEST_ACCESS + 91)
        .expect("descriptor builds");
    custom.ops = &TEST_OPS;
    let custom: &'static EnumLayout = Box::leak(Box::new(custom));

    let first_val = Value::EnumVariant(EnumVariantValue {
        enum_name: custom.enum_name().clone(),
        variant_name: RuntimeName::from("Point"),
        payloads: VariantPayloads::Values(Vec::new()),
    });
    let second_val = first_val.clone();

    // Panic while constructing slot 1 of a 2-payload variant: only slot 0 was initialized.
    BOX_CALLS.with(|c| c.set(0));
    DROP_CALLS.with(|c| c.set(0));
    FAIL_ON_CALL.with(|c| c.set(1));
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = TypedPayloads::from_values(custom, "Pair", vec![first_val.clone(), second_val]);
    }));
    assert!(unwound.is_err(), "expected simulated panic on slot 1");
    assert_eq!(
        DROP_CALLS.with(Cell::get),
        1,
        "only the initialized slot 0 must be dropped on unwind"
    );

    // Panic while constructing slot 0 of a 1-payload variant: 0 slots were initialized.
    BOX_CALLS.with(|c| c.set(0));
    DROP_CALLS.with(|c| c.set(0));
    FAIL_ON_CALL.with(|c| c.set(0));
    let _ = Arc::strong_count(&custom.tag);
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = TypedPayloads::from_values(custom, "Pair", vec![first_val.clone(), first_val]);
    }));
    assert!(unwound.is_err(), "expected simulated panic on slot 0");
    assert_eq!(
        DROP_CALLS.with(Cell::get),
        0,
        "no uninitialized slot may be dropped when slot 0 unwinds"
    );
}

#[test]
fn class_drop_explicit_copy_preserves_typed_variant_and_forks_payload_owner() {
    use crate::runtime_value::class_drop::{released_instances, renew_owners, DropMethod};
    use crate::runtime_value::InstanceValue;

    let enum_type = Type::named("TicketHolder");
    let env = LayoutEnv {
        enums: [(
            "TicketHolder".to_owned(),
            EnumDefinition {
                type_params: Vec::new(),
                variants: vec![("Some".to_owned(), vec![Type::named("Ticket")])],
            },
        )]
        .into(),
        classes: Default::default(),
    };
    let mut builder = LayoutBuilder::new(&env);
    let root = builder
        .boxed_enum_layout(&enum_type, scalar)
        .unwrap()
        .unwrap();
    let descriptor = Box::leak(encode_layouts(&builder.into_table(), root).into_boxed_str());
    let layout = register_enum_layout(descriptor, FIRST_TEST_ACCESS + 71).unwrap();

    let mut ticket = InstanceValue {
        class_name: "Ticket".into(),
        fields: Default::default(),
    };
    ticket.fields.insert("id", int64(17)).unwrap();
    ticket.arm_drop(DropMethod::Interpreted("Ticket.__drop__".into()));
    let original = Value::EnumVariant(EnumVariantValue {
        enum_name: layout.enum_name().clone(),
        variant_name: "Some".into(),
        payloads: VariantPayloads::Typed(
            TypedPayloads::from_values(layout, "Some", vec![Value::Instance(ticket)]).unwrap(),
        ),
    });
    let mut copy = original.clone();
    renew_owners(&mut copy);
    assert!(std::ptr::eq(typed_payloads(&copy).layout(), layout));
    assert!(released_instances().is_empty());
    for owner in [original, copy] {
        drop(owner);
        let mut released = released_instances();
        assert_eq!(released.len(), 1);
        let (method, receiver) = released.pop().unwrap();
        assert!(matches!(method, DropMethod::Interpreted(name) if name == "Ticket.__drop__"));
        assert_eq!(receiver.fields.get("id").as_deref(), Some(&int64(17)));
    }
}

/// Recursion, mixed scalar and boxed fields, and the inline size boundary.
fn tree_descriptor() -> &'static str {
    let env = LayoutEnv {
        classes: Default::default(),
        enums: [(
            "WordsTree".to_string(),
            EnumDefinition {
                type_params: Vec::new(),
                variants: vec![
                    ("Leaf".to_string(), Vec::new()),
                    (
                        "Node".to_string(),
                        vec![Type::named("WordsTree"), Type::named("WordsTree")],
                    ),
                    (
                        "Wide".to_string(),
                        vec![
                            Type::named("WordsTree"),
                            Type::named("WordsTree"),
                            Type::named("WordsTree"),
                        ],
                    ),
                    (
                        "Binary".to_string(),
                        vec![
                            Type::named("int64"),
                            Type::named("WordsTree"),
                            Type::named("WordsTree"),
                        ],
                    ),
                    ("Triple".to_string(), vec![Type::named("int64"); 3]),
                    ("Heap".to_string(), vec![Type::named("WordsTree"); 4]),
                    ("Count".to_string(), vec![Type::named("int64")]),
                    ("Distance".to_string(), vec![Type::named("int64")]),
                    ("Word".to_string(), vec![Type::named("str")]),
                    ("Label".to_string(), vec![Type::named("str")]),
                    (
                        "Code".to_string(),
                        vec![Type::named("str"), Type::named("int64")],
                    ),
                ],
            },
        )]
        .into(),
    };
    let mut builder = LayoutBuilder::new(&env);
    let root = builder
        .boxed_enum_layout(&Type::named("WordsTree"), scalar)
        .expect("a layout")
        .expect("an enum");
    Box::leak(encode_layouts(builder.table(), root).into_boxed_str())
}

fn tree_layout(access: u32) -> &'static EnumLayout {
    register_enum_layout(tree_descriptor(), access).expect("the enum is laid out")
}

#[test]
fn a_variant_of_two_payload_boxes_keeps_its_block_in_itself() {
    in_task(|| {
        let access = FIRST_TEST_ACCESS + 95;
        let layout = tree_layout(access);
        let leaf = || {
            Value::EnumVariant(EnumVariantValue {
                enum_name: layout.enum_name().clone(),
                variant_name: RuntimeName::from("Leaf"),
                payloads: VariantPayloads::Typed(TypedPayloads::new(layout, 0)),
            })
        };
        let node = |left: Value, right: Value| {
            Value::EnumVariant(EnumVariantValue {
                enum_name: layout.enum_name().clone(),
                variant_name: RuntimeName::from("Node"),
                payloads: VariantPayloads::Typed(
                    TypedPayloads::from_values(layout, "Node", vec![left, right])
                        .expect("the payloads fit"),
                ),
            })
        };
        let tree = node(leaf(), node(leaf(), leaf()));
        assert!(typed_payloads(&tree).is_inline());
        assert!(!typed_payloads(&tree).holds_no_box());
        let wide = Value::EnumVariant(EnumVariantValue {
            enum_name: layout.enum_name().clone(),
            variant_name: RuntimeName::from("Wide"),
            payloads: VariantPayloads::Typed(
                TypedPayloads::from_values(layout, "Wide", vec![leaf(), leaf(), leaf()])
                    .expect("the payloads fit"),
            ),
        });
        assert!(typed_payloads(&wide).is_inline());
        let mut binary =
            TypedPayloads::from_values(layout, "Binary", vec![int64(0), leaf(), wide.clone()])
                .unwrap();
        assert!(binary.is_inline());
        assert_eq!(
            binary.clone().into_vec(),
            vec![int64(0), leaf(), wide.clone()]
        );
        assert_eq!(binary.take(1), Some(leaf()));
        assert!(!binary.holds_no_box(), "only the third word owns a child");
        assert_eq!(binary.take(2), Some(wide));
        assert!(binary.holds_no_box());
        let triple =
            TypedPayloads::from_values(layout, "Triple", vec![int64(0), int64(3), int64(42)])
                .unwrap();
        assert!(triple.is_inline());
        assert_eq!(triple.clone().take(2), Some(int64(42)));
        let heap = TypedPayloads::from_values(layout, "Heap", vec![leaf(); 4]).unwrap();
        assert!(!heap.is_inline());
        assert_eq!(heap.into_vec(), vec![leaf(); 4]);

        // A box that takes the variant points its view inside itself, where
        // the payload boxes lie.
        let boxed = boxed_value(tree.clone());
        let header = unsafe { &*boxed };
        let block = header.list_elements.get();
        let start = boxed as usize;
        assert!((start..start + std::mem::size_of_val(header)).contains(&block));
        let held = unsafe { &*header.value.get() };
        assert_eq!(block, typed_payloads(held).data());
        // Reads, copies, and moves keep the payloads.
        assert_eq!(unsafe { value_ref(boxed) }, tree);
        let copy = tree.clone();
        assert_eq!(copy, tree);
        let moved = [copy];
        assert_eq!(moved[0], tree);
        unsafe { aura_direct_release_value(boxed) };

        // Releasing the boxes empties the words, and the variant then holds
        // none; a variant whose payload boxes are moved out holds none too.
        let mut released = node(leaf(), leaf());
        let Value::EnumVariant(variant) = &mut released else {
            panic!("a variant");
        };
        let VariantPayloads::Typed(payloads) = &mut variant.payloads else {
            panic!("typed payloads");
        };
        let mut boxes = Vec::new();
        assert!(payloads.release_boxes(|boxed| boxes.push(boxed)));
        assert_eq!(boxes.len(), 2);
        assert!(payloads.holds_no_box());
        drop(released);
        for boxed in boxes {
            unsafe { release_untracked_value(boxed) };
        }
        let mut taken = node(leaf(), node(leaf(), leaf()));
        let Value::EnumVariant(variant) = &mut taken else {
            panic!("a variant");
        };
        let VariantPayloads::Typed(payloads) = &mut variant.payloads else {
            panic!("typed payloads");
        };
        assert!(payloads.take_box(0).is_some());
        assert!(!payloads.holds_no_box());
        assert_eq!(payloads.take(1), Some(node(leaf(), leaf())));
        assert!(payloads.holds_no_box());
        drop(taken);
        let parts = node(leaf(), leaf());
        let Value::EnumVariant(variant) = parts else {
            panic!("a variant");
        };
        let crate::runtime_value::PayloadParts::Typed(payloads) = variant.payloads.into_parts()
        else {
            panic!("typed payloads");
        };
        assert_eq!(payloads.into_vec(), vec![leaf(), leaf()]);

        // Generated code builds the variant from boxes, and releasing it
        // frees the tree, keeping a payload another reference holds.
        let cell: &'static EnumLayoutCell = Box::leak(Box::default());
        unsafe { celled_enum_layout(cell, tree_descriptor().as_bytes(), layout.access()) }
            .expect("registered");
        let pair = || {
            let left = unsafe { aura_direct_enum_new_typed(cell, 0) };
            let right = unsafe { aura_direct_enum_new_typed(cell, 0) };
            unsafe { aura_direct_enum_new_typed_boxes(cell, 1, [left, right].as_ptr(), 2) }
        };
        let kept = pair();
        unsafe { retain_untracked_value(kept) };
        let outer =
            unsafe { aura_direct_enum_new_typed_boxes(cell, 1, [pair(), kept].as_ptr(), 2) };
        assert_eq!(
            unsafe { value_ref(outer) },
            node(node(leaf(), leaf()), node(leaf(), leaf()))
        );
        unsafe { aura_direct_release_last_owned_variant(outer) };
        assert_eq!(unsafe { &*kept }.ref_count.load(Ordering::Relaxed), 1);
        assert_eq!(unsafe { value_ref(kept) }, node(leaf(), leaf()));
        unsafe { release_untracked_value(kept) };
        // A chain far longer than the task's stack is freed without
        // recursion.
        let mut chain = unsafe { aura_direct_enum_new_typed(cell, 0) };
        for _ in 0..200_000 {
            let leaf = unsafe { aura_direct_enum_new_typed(cell, 0) };
            chain = unsafe { aura_direct_enum_new_typed_boxes(cell, 1, [leaf, chain].as_ptr(), 2) };
        }
        unsafe { aura_direct_release_value(chain) };
    });
}

#[test]
fn a_registered_enum_layout_read_tells_a_null_cell_from_an_empty_one() {
    let empty: &'static EnumLayoutCell = Box::leak(Box::default());
    assert_eq!(
        unsafe { registered_enum_layout(empty) }.unwrap_err(),
        "an enum layout was used before it was registered"
    );
    assert_eq!(
        unsafe { registered_enum_layout(std::ptr::null()) }.unwrap_err(),
        "direct runtime received a null layout cell"
    );
    let layout = layout("ReadBack", FIRST_TEST_ACCESS + 98);
    let cell: &'static EnumLayoutCell = Box::leak(Box::default());
    let stored =
        unsafe { celled_enum_layout(cell, descriptor("ReadBack").as_bytes(), layout.access()) }
            .expect("registered");
    let read = unsafe { registered_enum_layout(cell) }.expect("registered");
    assert!(std::ptr::eq(read, stored));
}

#[test]
fn small_integer_variants_share_only_immutable_equal_values() {
    use crate::native_runtime::aura_direct_enum_new_int64;
    let layout = tree_layout(FIRST_TEST_ACCESS + 95);
    let cell: &'static EnumLayoutCell = Box::leak(Box::default());
    unsafe { celled_enum_layout(cell, tree_descriptor().as_bytes(), layout.access()) }
        .expect("registered");
    in_task(move || {
        let build = |index, value| unsafe { aura_direct_enum_new_int64(cell, index, value) };
        for value in [0, 1, 42, 255] {
            let a = build(6, value);
            assert!(unsafe { &*a }.is_frozen());
            assert_eq!(a, build(6, value));
            assert_ne!(a, build(7, value));
            assert_eq!(aura_direct_variant_payload_int64(a, 0), value);
            assert_eq!(
                unsafe { &*a }.list_access.load(Ordering::Acquire),
                layout.access()
            );
            let taken = aura_direct_variant_take_payload(a, 0);
            assert_eq!(unsafe { value_ref(taken) }, int64(value));
            unsafe { aura_direct_release_value(taken) };
            assert_eq!(aura_direct_variant_payload_int64(a, 0), value);
        }
        for value in [i64::MIN, -1, 256, i64::MAX] {
            let boxed = build(6, value);
            assert!(!unsafe { &*boxed }.is_frozen());
            assert_eq!(aura_direct_variant_payload_int64(boxed, 0), value);
            unsafe { aura_direct_release_value(boxed) };
        }
        assert!(!layout.has_single_int64(0));
        assert!(!layout.has_single_int64(1));
        assert!(!layout.has_single_int64(3));
        assert!(!layout.has_single_int64(4));
        assert!(!layout.has_single_int64(usize::MAX));
        // A list can retain a frozen box directly. Writing the element
        // first detaches it, leaving both the cache and other slots intact.
        let list = boxed_value(Value::Vec(crate::runtime_value::VecValue {
            element_type: crate::runtime_value::SharedType::from(Type::named("WordsTree")),
            elements: crate::list_elements::ListElements::new(),
            str_view: Default::default(),
        }));
        let item = build(6, 7);
        aura_direct_vec_push_in_place(list, item);
        aura_direct_vec_push_in_place(list, item);
        let Value::Vec(vector) = (unsafe { &mut *(*list).value.get() }) else {
            panic!()
        };
        let crate::list_elements::ListElements::Boxes(boxes) = &mut vector.elements else {
            panic!()
        };
        assert_eq!(boxes[0].as_ptr(), item);
        assert_eq!(boxes[1].as_ptr(), item);
        *boxes[0].value_mut() = int64(100);
        assert_ne!(boxes[0].as_ptr(), item);
        assert_eq!(aura_direct_variant_payload_int64(boxes[1].as_ptr(), 0), 7);
        unsafe { aura_direct_release_value(list) };
    });
}

#[test]
fn a_copy_of_a_variant_without_payloads_is_the_shared_box() {
    use crate::native_runtime::{
        aura_direct_compare_values, aura_direct_enum_new_int64, aura_direct_instance_copy_field,
    };
    let layout = tree_layout(FIRST_TEST_ACCESS + 95);
    let cell: &'static EnumLayoutCell = Box::leak(Box::default());
    unsafe { celled_enum_layout(cell, tree_descriptor().as_bytes(), layout.access()) }
        .expect("registered");
    in_task(move || {
        let equal = |left, right| aura_direct_compare_values(5, left, right, 1, 1);
        let leaf = unsafe { aura_direct_enum_new_typed(cell, 0) };
        let count = unsafe { aura_direct_enum_new_int64(cell, 6, 500) };
        // A holder such as a class field keeps a copy of its own.
        let held = boxed_value(unsafe { value_ref(leaf) }.clone());
        assert_ne!(held, leaf);
        assert_eq!(aura_direct_instance_copy_field(held), leaf);
        assert_eq!(equal(held, leaf), 1);
        // A payload is copied, and a unit variant is unequal to it.
        let copy = aura_direct_instance_copy_field(count);
        assert_ne!(copy, count);
        assert_eq!(equal(copy, count), 1);
        assert_eq!(equal(held, count), 0);
        // A box with another type name keeps the name in its copy.
        unsafe { *(*held).runtime_type_name.get() = Some("Named".into()) };
        let named = aura_direct_instance_copy_field(held);
        assert_ne!(named, leaf);
        assert_eq!(unsafe { value_ref(named) }, unsafe { value_ref(leaf) });
        unsafe {
            aura_direct_release_value(held);
            aura_direct_release_value(copy);
            aura_direct_release_value(count);
            aura_direct_release_value(named);
        }
    });
}

#[test]
fn frozen_children_share_only_equal_fully_initialized_variants() {
    use crate::native_runtime::{aura_direct_enum_new_children, aura_direct_enum_new_int64};
    let layout = tree_layout(FIRST_TEST_ACCESS + 95);
    let cell: &'static EnumLayoutCell = Box::leak(Box::default());
    unsafe { celled_enum_layout(cell, tree_descriptor().as_bytes(), layout.access()) }
        .expect("registered");
    in_task(move || {
        let leaf = unsafe { aura_direct_enum_new_typed(cell, 0) };
        let count = unsafe { aura_direct_enum_new_int64(cell, 6, 4) };
        let make = |left, right| unsafe {
            aura_direct_enum_new_children(cell, 1, [left, right].as_ptr(), 2)
        };
        let a = make(leaf, count);
        let b = make(count, leaf);
        assert_ne!(a, b);
        assert_eq!(a, make(leaf, count));
        assert!(unsafe { &*a }.is_frozen());
        let parent = make(a, b);
        assert_eq!(parent, make(a, b));
        assert_ne!(parent, make(b, a));
        assert_eq!(
            unsafe { &*parent }.list_access.load(Ordering::Acquire),
            layout.access()
        );
        let copy = aura_direct_variant_take_payload(parent, 0);
        let inner = aura_direct_variant_take_payload(copy, 1);
        assert_eq!(aura_direct_variant_payload_int64(inner, 0), 4);
        let another = unsafe { aura_direct_own_lent_payload(a, parent) };
        assert_eq!(unsafe { value_ref(another) }, unsafe { value_ref(a) });
        assert_eq!(parent, make(a, b));
        unsafe {
            aura_direct_release_value(copy);
            aura_direct_release_value(inner);
            aura_direct_release_value(another);
        }
        // A single non-frozen child must keep ordinary ownership.
        let big = unsafe { aura_direct_enum_new_int64(cell, 6, 500) };
        let private = make(leaf, big);
        assert!(!unsafe { &*private }.is_frozen());
        let child = aura_direct_variant_take_payload(private, 1);
        assert_eq!(aura_direct_variant_payload_int64(child, 0), 500);
        unsafe {
            aura_direct_release_value(private);
            aura_direct_release_value(child);
        }
        // A variant with scalar fields is written by generated code after
        // construction. It must never publish its unfinished block.
        let mixed = unsafe { aura_direct_enum_new_children(cell, 3, [leaf, leaf].as_ptr(), 2) };
        assert!(!unsafe { &*mixed }.is_frozen());
        unsafe { aura_direct_release_value(mixed) };
    });
}

#[test]
fn frozen_children_keep_order_on_a_full_table() {
    use crate::native_runtime::{aura_direct_enum_new_children, aura_direct_enum_new_int64};
    let layout = tree_layout(FIRST_TEST_ACCESS + 95);
    let cell: &'static EnumLayoutCell = Box::leak(Box::default());
    unsafe { celled_enum_layout(cell, tree_descriptor().as_bytes(), layout.access()) }
        .expect("registered");
    in_task(move || {
        let leaf = unsafe { aura_direct_enum_new_typed(cell, 0) };
        let mut misses = 0;
        for i in 0..=255 {
            let child = unsafe { aura_direct_enum_new_int64(cell, 6, i) };
            let fields = [leaf, child, leaf];
            let parent = unsafe { aura_direct_enum_new_children(cell, 2, fields.as_ptr(), 3) };
            if !unsafe { &*parent }.is_frozen() {
                misses += 1;
            }
            let got = aura_direct_variant_take_payload(parent, 1);
            assert_eq!(aura_direct_variant_payload_int64(got, 0), i);
            unsafe {
                aura_direct_release_value(got);
                aura_direct_release_value(parent);
            }
        }
        assert!(misses >= 128);
    });
}

#[test]
fn frozen_children_publish_only_complete_nodes_to_other_tasks() {
    use crate::native_runtime::{aura_direct_enum_new_children, aura_direct_enum_new_int64};
    let layout = tree_layout(FIRST_TEST_ACCESS + 95);
    let cell: &'static EnumLayoutCell = Box::leak(Box::default());
    unsafe { celled_enum_layout(cell, tree_descriptor().as_bytes(), layout.access()) }
        .expect("registered");
    std::thread::scope(|threads| {
        for _ in 0..4 {
            threads.spawn(move || {
                in_task(move || {
                    for i in (20..36).cycle().take(200) {
                        let a = unsafe { aura_direct_enum_new_int64(cell, 6, i) };
                        let b = unsafe { aura_direct_enum_new_int64(cell, 6, i + 1) };
                        let parent =
                            unsafe { aura_direct_enum_new_children(cell, 1, [a, b].as_ptr(), 2) };
                        for index in 0..2 {
                            let field = aura_direct_variant_take_payload(parent, index);
                            assert_eq!(aura_direct_variant_payload_int64(field, 0), i + index);
                            unsafe { aura_direct_release_value(field) };
                        }
                        unsafe { aura_direct_release_value(parent) };
                    }
                });
            });
        }
    });
}

#[test]
fn repeated_text_variants_preserve_bytes_and_detach_on_take() {
    let layout = tree_layout(FIRST_TEST_ACCESS + 95);
    let cell: &'static EnumLayoutCell = Box::leak(Box::default());
    unsafe { celled_enum_layout(cell, tree_descriptor().as_bytes(), layout.access()) }.unwrap();
    in_task(move || {
        let make = |index, s: &str| {
            let field = boxed_value(text(s));
            unsafe { aura_direct_enum_new_typed_boxes(cell, index, &field, 1) }
        };
        for word in ["", "a", "a\0", "héllo", "12345678"] {
            let single = make(8, word);
            let a = make(8, word);
            let b = make(8, word);
            assert_eq!(a, b);
            assert!(unsafe { &*a }.is_frozen());
            assert_eq!(
                unsafe { &*b }.list_access.load(Ordering::Acquire),
                layout.access()
            );
            let other = make(9, word);
            assert_ne!(a, other);
            for value in [a, b, other, single] {
                let taken = aura_direct_variant_take_payload(value, 0);
                assert_eq!(unsafe { value_ref(taken) }, text(word));
                unsafe {
                    aura_direct_release_value(taken);
                    aura_direct_release_value(value);
                }
            }
        }
        for (index, word) in [(8, "123456789"), (10, "x")] {
            for _ in 0..4 {
                let value = make(index, word);
                assert!(!unsafe { &*value }.is_frozen());
                unsafe { aura_direct_release_value(value) };
            }
        }
        // Exceed the table capacity and check every lookup, including
        // misses that collide with a previously published string.
        for _ in 0..3 {
            for i in 0..640 {
                let word = format!("s{i}");
                let value = make(8, &word);
                let item = aura_direct_variant_take_payload(value, 0);
                assert_eq!(unsafe { value_ref(item) }, text(&word));
                unsafe {
                    aura_direct_release_value(item);
                    aura_direct_release_value(value);
                }
            }
        }
    });
}

#[test]
fn repeated_text_variants_publish_complete_strings_across_tasks() {
    let layout = tree_layout(FIRST_TEST_ACCESS + 95);
    let cell: &'static EnumLayoutCell = Box::leak(Box::default());
    unsafe { celled_enum_layout(cell, tree_descriptor().as_bytes(), layout.access()) }.unwrap();
    std::thread::scope(|threads| {
        for _ in 0..4 {
            threads.spawn(move || {
                in_task(move || {
                    for word in ["alpha", "λ", "Ω", "beta"].into_iter().cycle().take(200) {
                        let field = boxed_value(text(word));
                        let parent =
                            unsafe { aura_direct_enum_new_typed_boxes(cell, 9, &field, 1) };
                        let child = aura_direct_variant_take_payload(parent, 0);
                        assert_eq!(unsafe { value_ref(child) }, text(word));
                        unsafe {
                            aura_direct_release_value(child);
                            aura_direct_release_value(parent);
                        }
                    }
                });
            });
        }
    });
}

#[test]
fn row_blocks_group_only_the_observed_element_type_without_owning_extra_values() {
    use crate::native_runtime::{
        aura_direct_vec_empty_tagged, canonical_runtime_type_name, row_blocks,
        with_direct_task_runtime_state,
    };
    in_task(|| {
        let prefix = "RowBlocks";
        let layout = layout(prefix, FIRST_TEST_ACCESS + 99);
        let cell: &'static EnumLayoutCell = Box::leak(Box::default());
        unsafe { celled_enum_layout(cell, descriptor(prefix).as_bytes(), layout.access()) }
            .expect("registered");
        let shape = Type::named(format!("{prefix}Shape"));
        let row_type = Type::Named("list".into(), vec![shape]);
        let empty = |ty: Type| {
            let name = canonical_runtime_type_name(&ty);
            let tag = std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());
            aura_direct_vec_empty_tagged(&tag, name.as_ptr(), name.len())
        };
        let entries =
            || with_direct_task_runtime_state(|state| state.owned_values().entries().len());
        let before = entries();
        let rows = empty(Type::Named("list".into(), vec![row_type.clone()]));
        for step in 0..160 {
            let row = empty(row_type.clone());
            assert_eq!(entries(), before + 2);
            if step == 1 {
                let spares = row_blocks::remaining();
                assert!(spares > 0);
                let other = empty(Type::Named("list".into(), vec![Type::named("str")]));
                assert_eq!(row_blocks::remaining(), spares);
                unsafe { aura_direct_release_value(other) };
            }
            aura_direct_vec_push_in_place(row, unsafe { aura_direct_enum_new_typed(cell, 1) });
            aura_direct_vec_push_in_place(rows, row);
            assert_eq!(entries(), before + 1);
        }
        assert_eq!(
            unsafe { crate::native_runtime::with_value(rows, list_view_of) }.2,
            160
        );
        unsafe { aura_direct_release_value(rows) };
        assert_eq!(entries(), before);
    });
}
