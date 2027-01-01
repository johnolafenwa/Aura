//! How a queue holds its items: as values, or as the words of a layout.

use aura_core::layout::{encode_descriptor, ClassDefinition, LayoutEnv};
use aura_core::types::Type;

use super::{PoppedPlain, QueueItems};
use crate::integer::IntegerValue;
use crate::native_runtime::{celled_plain_layout, PlainLayout, PlainLayoutCell};
use crate::runtime_value::{InstanceValue, RuntimeName, Value};

/// The access codes these tests register under, apart from those of the
/// plain record tests.
const FIRST_TEST_ACCESS: u32 = 0x3100_0000;

/// The layout of a class `name` with fields `left: int64` and `on: bool`.
fn layout(name: &str, access: u32) -> &'static PlainLayout {
    let env = LayoutEnv {
        classes: [(
            name.to_string(),
            ClassDefinition {
                type_params: Vec::new(),
                fields: vec![
                    ("left".to_string(), Type::named("int64")),
                    ("on".to_string(), Type::named("bool")),
                ],
            },
        )]
        .into(),
        enums: Default::default(),
    };
    let descriptor = encode_descriptor(&Type::named(name), &env).expect("a layout");
    let cell: &'static PlainLayoutCell = Box::leak(Box::new(PlainLayoutCell::new()));
    // SAFETY: the cell lives for the rest of the process.
    unsafe { celled_plain_layout(cell, descriptor.as_bytes(), FIRST_TEST_ACCESS + access) }
        .expect("registered")
}

fn item(name: &str, left: i64) -> Value {
    Value::Instance(InstanceValue {
        class_name: RuntimeName::from(name.to_string()),
        fields: [
            ("left".to_string(), Value::Int(IntegerValue::from_i64(left))),
            ("on".to_string(), Value::Bool(left % 2 == 0)),
        ]
        .into(),
    })
}

fn push(items: &mut QueueItems, layout: &'static PlainLayout, left: i64) {
    let words = [left as u64, u64::from(left % 2 == 0)];
    assert_eq!(layout.stride_words(), words.len());
    // SAFETY: the words are a value of the layout.
    unsafe { items.push_plain(layout, words.as_ptr()) };
}

/// The next item, as its `left` field and whether its words were written.
fn pop(items: &mut QueueItems, layout: &'static PlainLayout) -> Option<(i64, bool)> {
    let mut words = [u64::MAX; 2];
    // SAFETY: `words` holds one item of the layout.
    match unsafe { items.pop_plain(layout, words.as_mut_ptr()) } {
        PoppedPlain::Empty => None,
        PoppedPlain::Written => {
            assert_eq!(words[1], u64::from(words[0] as i64 % 2 == 0));
            Some((words[0] as i64, true))
        }
        PoppedPlain::Value(value) => Some((left(&value), false)),
    }
}

fn left(value: &Value) -> i64 {
    let Value::Instance(instance) = value else {
        panic!("expected an instance, found {value:?}");
    };
    match instance.fields.get("left").as_deref() {
        Some(Value::Int(left)) => left.as_i128().expect("an int64") as i64,
        other => panic!("expected an integer, found {other:?}"),
    }
}

#[test]
fn a_queue_keeps_plain_items_in_place_and_in_order() {
    let layout = layout("QueueItemOne", 1);
    let mut items = QueueItems::new();
    assert!(items.is_empty());
    assert!(pop(&mut items, layout).is_none());
    for left in 1..=3 {
        push(&mut items, layout, left);
    }
    assert!(matches!(items, QueueItems::Plain { .. }));
    assert_eq!(items.len(), 3);
    assert_eq!(pop(&mut items, layout), Some((1, true)));
    // A value of the class goes into the same place, and either reader takes
    // either kind of item.
    items.push_back(item("QueueItemOne", 4));
    assert!(matches!(items, QueueItems::Plain { .. }));
    assert_eq!(left(&items.pop_front().expect("an item")), 2);
    assert_eq!(pop(&mut items, layout), Some((3, true)));
    assert_eq!(pop(&mut items, layout), Some((4, true)));
    assert_eq!(pop(&mut items, layout), None);
    assert!(items.pop_front().is_none());
    assert!(items.is_empty());
}

#[test]
fn a_value_of_another_shape_makes_the_queue_hold_values() {
    let layout = layout("QueueItemTwo", 2);
    let mut items = QueueItems::new();
    push(&mut items, layout, 1);
    push(&mut items, layout, 2);
    items.push_back(Value::Int(IntegerValue::from_i64(7)));
    assert!(matches!(items, QueueItems::Values(_)));
    push(&mut items, layout, 3);
    assert!(matches!(items, QueueItems::Values(_)));
    assert_eq!(items.len(), 4);
    assert_eq!(pop(&mut items, layout), Some((1, false)));
    assert_eq!(left(&items.pop_front().expect("an item")), 2);
    assert!(matches!(items.pop_front(), Some(Value::Int(_))));
    assert_eq!(pop(&mut items, layout), Some((3, false)));
    // Once empty, it keeps plain items in place again.
    push(&mut items, layout, 5);
    assert!(matches!(items, QueueItems::Plain { .. }));
    assert_eq!(pop(&mut items, layout), Some((5, true)));
}

#[test]
fn an_empty_queue_changes_to_the_layout_of_its_next_item() {
    let one = layout("QueueItemThree", 3);
    let other = layout("QueueItemFour", 4);
    let mut items = QueueItems::new();
    push(&mut items, one, 1);
    // An item of another layout joins one that waits as a value.
    push(&mut items, other, 2);
    assert!(matches!(items, QueueItems::Values(_)));
    assert_eq!(pop(&mut items, other), Some((1, false)));
    assert_eq!(pop(&mut items, other), Some((2, false)));
    push(&mut items, one, 3);
    assert_eq!(pop(&mut items, one), Some((3, true)));
    push(&mut items, other, 4);
    // A reader that expects another layout gets the value.
    assert_eq!(pop(&mut items, one), Some((4, false)));
}
