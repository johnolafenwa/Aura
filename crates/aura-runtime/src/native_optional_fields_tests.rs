//! Fields of `None` or one member that lies in a box, which an instance
//! keeps as that box or null
//! ([`aura_core::layout::LayoutKind::Optional`]).

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;

use aura_core::layout::{
    encode_layouts, ClassDefinition, FieldForm, LayoutBuilder, LayoutEnv, LayoutKind,
};
use aura_core::types::Type;

use super::tests::{field_of, in_task, instance, int64, ints, runtime_failure, text};
use super::{register_class_layout, ClassLayout, TypedFields, FIRST_CLASS_ACCESS};
use crate::native_runtime::{
    aura_direct_instance_new_typed_boxes, aura_direct_instance_own_field,
    aura_direct_instance_put_optional, aura_direct_instance_set_field_owned,
    aura_direct_instance_take_field, aura_direct_release_value, aura_direct_retain_value,
    boxed_value, value_mut, value_ref, ElementBox, FieldRead, OpaqueValue,
};
use crate::runtime_value::{union_value, InstanceFields, Value};

fn list_type() -> Type {
    Type::Named("list".to_string(), vec![Type::named("int64")])
}

fn optional(member: Type) -> Type {
    Type::normalize_union(vec![member, Type::Unit], "main", &BTreeMap::new())
        .expect("a valid union")
}

/// The union of `member` and `None` that holds `payload`.
fn held(member: Type, payload: Value) -> Value {
    let ty = optional(member.clone());
    let Type::Union(union) = &ty else {
        panic!("expected a union");
    };
    let wanted = if payload == Value::Unit {
        Type::Unit
    } else {
        member
    };
    let index = union
        .members
        .iter()
        .position(|member| *member == wanted)
        .expect("a member of the union");
    union_value(ty, index, payload)
}

fn node_type(prefix: &str) -> Type {
    Type::named(format!("{prefix}Node"))
}

/// The value `path` reaches in the instance in `boxed`.
fn at_path(boxed: *mut OpaqueValue, path: &str) -> Value {
    let segments = path.split('.').collect::<Vec<_>>();
    // SAFETY: the box is live and confined to this task.
    unsafe {
        super::super::with_value(boxed, |value| {
            super::super::direct_value_at_path(value, &segments, path)
                .unwrap_or_else(|message| super::super::runtime_error(message))
                .into_owned()
        })
    }
}

/// `Node` holds a number, an optional list, an optional text and an optional
/// node.
fn node(prefix: &str, access: u32) -> &'static ClassLayout {
    let ty = node_type(prefix);
    let mut env = LayoutEnv::default();
    env.classes.insert(
        format!("{prefix}Node"),
        ClassDefinition {
            type_params: Vec::new(),
            fields: vec![
                ("key".to_string(), Type::named("int64")),
                ("items".to_string(), optional(list_type())),
                ("label".to_string(), optional(Type::named("str"))),
                ("next".to_string(), optional(ty.clone())),
            ],
        },
    );
    let mut builder = LayoutBuilder::new(&env);
    let root = builder
        .boxed_class_layout(
            &ty,
            |field| match field {
                Type::Union(_) => FieldForm::Optional,
                _ => FieldForm::Inline,
            },
            |_| false,
        )
        .expect("a layout")
        .expect("a class");
    let descriptor = encode_layouts(&builder.into_table(), root);
    register_class_layout(&descriptor, FIRST_CLASS_ACCESS + 0x1800_0000 + access)
        .expect("the class is laid out")
}

fn node_fields(
    prefix: &str,
    key: i64,
    items: Value,
    label: Value,
    next: Value,
) -> BTreeMap<String, Value> {
    BTreeMap::from([
        ("key".to_string(), int64(key)),
        ("items".to_string(), held(list_type(), items)),
        ("label".to_string(), held(Type::named("str"), label)),
        ("next".to_string(), held(node_type(prefix), next)),
    ])
}

fn typed_node(prefix: &str, access: u32, key: i64, next: Value) -> TypedFields {
    let fields = node_fields(prefix, key, ints(&[1, 2]), Value::Unit, next);
    TypedFields::from_map(node(prefix, access), fields).expect("every field fits")
}

fn boxed_in(fields: &TypedFields, name: &str) -> *mut OpaqueValue {
    let offset = fields.layout().field(name).expect("a field").offset;
    // SAFETY: the field is a box slot of the block.
    unsafe { fields.data().add(offset).cast::<*mut OpaqueValue>().read() }
}

#[test]
fn an_optional_field_keeps_its_member_in_the_slot_and_null_for_none() {
    let prefix = "OptionalSlot";
    let layout = node(prefix, 0);
    assert_eq!(layout.size(), 32);
    assert_eq!(layout.box_offsets(), [8, 16, 24]);
    assert!(layout.drops_boxes_only && !layout.keeps_in_list());
    assert!(layout.keeps_optional(8) && !layout.keeps_optional(0));
    let field = layout.field("items").expect("a field");
    assert!(matches!(
        layout.table().get(field.layout).kind,
        LayoutKind::Optional { .. }
    ));

    let mut fields = typed_node(prefix, 0, 5, Value::Unit);
    // The slot holds the list's own box, not a union around it.
    let boxed = boxed_in(&fields, "items");
    // SAFETY: the box is live.
    assert_eq!(unsafe { value_ref(boxed) }, ints(&[1, 2]));
    assert!(boxed_in(&fields, "label").is_null());

    // A read borrows the member where the field keeps it.
    {
        let read = fields.get("items").expect("a field");
        assert!(matches!(read, FieldRead::Lent(_)));
        assert_eq!(*read, held(list_type(), ints(&[1, 2])));
        assert_eq!(
            format!("{read:?}"),
            format!("{:?}", held(list_type(), ints(&[1, 2])))
        );
        let copy = fields.get("items").expect("a field").into_owned();
        assert_eq!(copy, *read);
        assert_eq!(*fields.get("items").unwrap().into_part(), ints(&[1, 2]));
    }
    assert_eq!(boxed_in(&fields, "items"), boxed);
    let none = fields.get("label").expect("a field");
    assert_eq!(*none, held(Type::named("str"), Value::Unit));
    drop(none);
    // An optional field always has a value, so nothing counts it moved out.
    assert_eq!(fields.len(), 4);

    // Written, emptied and taken.
    fields
        .insert("label", held(Type::named("str"), text("a")))
        .expect("the text fits");
    assert_eq!(
        *fields.get("label").unwrap(),
        held(Type::named("str"), text("a"))
    );
    fields
        .insert("items", held(list_type(), Value::Unit))
        .expect("`None` fits");
    assert!(boxed_in(&fields, "items").is_null());
    let label = fields.remove("label").expect("a value");
    assert_eq!(label, held(Type::named("str"), text("a")));
    assert!(boxed_in(&fields, "label").is_null());
}

#[test]
fn an_edit_of_an_optional_field_changes_its_member() {
    let mut fields = typed_node("OptionalEdit", 1, 5, Value::Unit);
    fields
        .with_field_mut("items", |value| {
            let Value::Union(union) = value else {
                panic!("expected a union");
            };
            *union.payload = ints(&[7]);
        })
        .expect("a field");
    assert_eq!(*fields.get("items").unwrap(), held(list_type(), ints(&[7])));
    // A move out of the edited value leaves the field empty.
    let taken = fields
        .with_field_mut("items", |value| std::mem::replace(value, Value::Unit))
        .expect("a field");
    assert_eq!(taken, held(list_type(), ints(&[7])));
    assert!(boxed_in(&fields, "items").is_null());

    let stored = held(list_type(), ints(&[8]));
    let held_before = fields
        .exchange_path(&["items"], Some(stored.clone()))
        .expect("the path stays in the block");
    assert_eq!(held_before, Ok(Value::Unit));
    let taken = fields
        .exchange_path(&["items"], None)
        .expect("the path stays in the block");
    assert_eq!(taken, Ok(stored));
}

#[test]
fn copies_and_maps_of_optional_fields_have_boxes_of_their_own() {
    let prefix = "OptionalCopy";
    let inner = typed_node(prefix, 2, 1, Value::Unit);
    let class = format!("{prefix}Node");
    let fields = typed_node(prefix, 2, 2, instance(&class, InstanceFields::Typed(inner)));
    let copy = fields.clone();
    assert_ne!(boxed_in(&copy, "next"), boxed_in(&fields, "next"));
    let one = instance(&class, InstanceFields::Typed(fields));
    let two = instance(&class, InstanceFields::Typed(copy));
    assert_eq!(one, two);
    assert_eq!(
        one.render(),
        format!(
            "{class}(items=[1, 2], key=2, label=None, next={class}(items=[1, 2], key=1, label=None, next=None))"
        )
    );
    let Value::Instance(two) = two else {
        panic!("expected an instance");
    };
    let InstanceFields::Typed(two) = two.fields else {
        panic!("expected fields in place");
    };
    let map = instance(&class, InstanceFields::Map(two.into_map()));
    assert_eq!(map, one);
}

#[test]
fn a_long_chain_of_optional_fields_is_copied_and_dropped_without_recursion() {
    let prefix = "OptionalChain";
    let class = format!("{prefix}Node");
    let mut chain = Value::Unit;
    for key in 0..100_000 {
        chain = instance(
            &class,
            InstanceFields::Typed(typed_node(prefix, 3, key, chain)),
        );
    }
    let copy = chain.clone();
    drop(chain);
    drop(copy);
}

#[test]
fn generated_code_puts_and_moves_the_box_of_an_optional_field() {
    in_task(|| {
        let prefix = "OptionalPut";
        let layout = node(prefix, 4);
        let cell = Box::leak(Box::new(super::ClassLayoutCell::new()));
        cell.layout
            .store(std::ptr::from_ref(layout).cast_mut(), Ordering::Release);
        let offset = |name: &str| layout.field(name).expect("a field").offset as u64;
        // The literal's null box is `None`.
        let items = boxed_value(ints(&[1]));
        let words = [
            offset("items"),
            items as u64,
            offset("label"),
            0,
            offset("next"),
            0,
        ];
        // SAFETY: the pairs name box slots of the layout, and the box is
        // handed over.
        let built = unsafe { aura_direct_instance_new_typed_boxes(cell, words.as_ptr(), 3) };
        assert_eq!(field_of(built, "items"), held(list_type(), ints(&[1])));
        assert_eq!(
            field_of(built, "label"),
            held(Type::named("str"), Value::Unit)
        );
        // SAFETY: the instance is confined, so its view shows its block.
        let block = unsafe { &*built }.list_elements.get();
        let slot = (block + offset("items") as usize) as *mut Option<ElementBox>;

        // Moved out: the running task owns the very box the slot held.
        // SAFETY: the slot is read as generated code reads it.
        let owned = unsafe {
            let field = slot
                .cast::<*mut OpaqueValue>()
                .replace(std::ptr::null_mut());
            assert_eq!(field, items);
            aura_direct_instance_own_field(field)
        };
        assert_eq!(owned, items);
        assert_eq!(field_of(built, "items"), held(list_type(), Value::Unit));
        // Put back while something else holds it: the field takes a copy.
        // SAFETY: the box is live and its extra reference is handed over.
        unsafe {
            aura_direct_retain_value(owned);
            aura_direct_instance_put_optional(slot, owned);
            assert_ne!(slot.cast::<*mut OpaqueValue>().read(), owned);
            aura_direct_release_value(owned);
        }
        assert_eq!(field_of(built, "items"), held(list_type(), ints(&[1])));
        // Null empties the field and drops what it held.
        // SAFETY: the slot is a box slot of the live instance.
        unsafe { aura_direct_instance_put_optional(slot, std::ptr::null_mut()) };
        assert_eq!(field_of(built, "items"), held(list_type(), Value::Unit));

        // The runtime reaches the field, and what lies in it, by its name.
        let name = "items";
        let value = boxed_value(held(list_type(), ints(&[4])));
        aura_direct_instance_set_field_owned(built, name.as_ptr(), name.len(), value);
        let Type::Union(union) = optional(list_type()) else {
            panic!("expected a union");
        };
        let index = union
            .members
            .iter()
            .position(|member| *member != Type::Unit)
            .expect("the list");
        let path = format!("items.__union_payload_{index}");
        let value = boxed_value(ints(&[5, 6]));
        aura_direct_instance_set_field_owned(built, path.as_ptr(), path.len(), value);
        assert_eq!(field_of(built, "items"), held(list_type(), ints(&[5, 6])));
        assert_eq!(at_path(built, &path), ints(&[5, 6]));
        let taken = aura_direct_instance_take_field(built, name.as_ptr(), name.len());
        // SAFETY: the box is live and owned here.
        unsafe {
            assert_eq!(value_ref(taken), held(list_type(), ints(&[5, 6])));
            aura_direct_release_value(taken);
        }
        assert_eq!(field_of(built, "items"), held(list_type(), Value::Unit));
        // SAFETY: the instance is live and confined.
        unsafe {
            value_mut(built, |value| {
                assert!(matches!(value, Value::Instance(_)));
            });
            aura_direct_release_value(built);
        }
    });
    let failure = runtime_failure(|| {
        let prefix = "OptionalPath";
        let class = format!("{prefix}Node");
        let fields = typed_node(prefix, 5, 1, Value::Unit);
        let built = boxed_value(instance(&class, InstanceFields::Typed(fields)));
        // `label` holds `None`, so no path leads into its text.
        let Type::Union(union) = optional(Type::named("str")) else {
            panic!("expected a union");
        };
        let index = union
            .members
            .iter()
            .position(|member| *member != Type::Unit)
            .expect("the text");
        at_path(built, &format!("label.__union_payload_{index}"));
    });
    assert!(failure.contains("does not select"), "{failure}");
}
