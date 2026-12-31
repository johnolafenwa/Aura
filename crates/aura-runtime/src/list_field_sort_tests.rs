//! Tests of the sort by the fields of class instances.

use std::cmp::Ordering;

use super::*;
use crate::integer::IntegerValue;
use crate::runtime_value::{InstanceValue, RuntimeName};

fn instance(fields: Vec<(&str, Value)>) -> Value {
    Value::Instance(InstanceValue {
        class_name: RuntimeName::from("Row"),
        fields: fields
            .into_iter()
            .map(|(name, value)| (name.to_string(), value))
            .collect(),
    })
}

fn int(value: i128) -> Value {
    Value::Int(IntegerValue::from_signed(value))
}

fn text(value: &str) -> Value {
    Value::String(value.into())
}

fn list(values: Vec<Value>) -> ListElements {
    ListElements::Values(values.into())
}

/// The order a stable sort by `compare` gives.
fn stable<T>(rows: &[T], reverse: bool, compare: impl Fn(&T, &T) -> Ordering) -> Vec<i64> {
    let mut order = (0..rows.len()).collect::<Vec<_>>();
    order.sort_by(|left, right| {
        let ordering = compare(&rows[*left], &rows[*right]);
        if reverse {
            ordering.reverse()
        } else {
            ordering
        }
    });
    order.into_iter().map(|position| position as i64).collect()
}

/// A repeatable stream of numbers.
struct Numbers(u64);

impl Numbers {
    fn below(&mut self, bound: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.0 >> 33) % bound
    }
}

#[test]
fn fields_order_first_to_last_and_ties_keep_their_places() {
    let names = [
        "",
        "a",
        "a\0",
        "ab",
        "abcdefgh",
        "abcdefgh\0",
        "abcdefghi",
        "é",
        "zz",
    ];
    let mut numbers = Numbers(7);
    for (len, spread) in [(2usize, 2u64), (40, 3), (700, 4), (700, 1 << 20)] {
        let rows = (0..len)
            .map(|_| {
                (
                    i64::try_from(numbers.below(spread)).unwrap() - 2,
                    names[numbers.below(9) as usize],
                    numbers.below(2) == 1,
                )
            })
            .collect::<Vec<_>>();
        let values = list(
            rows.iter()
                .map(|(rank, name, flag)| {
                    instance(vec![
                        ("rank", int(i128::from(*rank))),
                        ("name", text(name)),
                        ("flag", Value::Bool(*flag)),
                    ])
                })
                .collect(),
        );
        for reverse in [false, true] {
            assert_eq!(
                field_order(&values, "i:rank,s:name,b:flag", reverse),
                Some(stable(&rows, reverse, Ord::cmp)),
                "{len} rows, reverse {reverse}"
            );
            assert_eq!(
                field_order(&values, "b:flag,i:rank", reverse),
                Some(stable(&rows, reverse, |a, b| (a.2, a.0).cmp(&(b.2, b.0))))
            );
            assert_eq!(
                field_order(&values, "s:name,i:rank", reverse),
                Some(stable(&rows, reverse, |a, b| (a.1, a.0).cmp(&(b.1, b.0))))
            );
        }
    }
}

#[test]
fn wide_numbers_leave_later_fields_to_break_their_ties() {
    let wide = [i64::MIN, i64::MIN + 1, -1, 0, 1, i64::MAX - 1, i64::MAX];
    let mut numbers = Numbers(11);
    let rows = (0..500)
        .map(|_| {
            (
                numbers.below(3),
                wide[numbers.below(7) as usize],
                u64::MAX - numbers.below(3),
                wide[numbers.below(7) as usize],
            )
        })
        .collect::<Vec<_>>();
    let values = list(
        rows.iter()
            .map(|(a, b, c, d)| {
                instance(vec![
                    ("a", int(i128::from(*a))),
                    ("b", int(i128::from(*b))),
                    ("c", int(i128::from(*c))),
                    ("d", int(i128::from(*d))),
                ])
            })
            .collect(),
    );
    for reverse in [false, true] {
        assert_eq!(
            field_order(&values, "u:a,i:b,u:c,i:d", reverse),
            Some(stable(&rows, reverse, Ord::cmp))
        );
        assert_eq!(
            field_order(&values, "i:b,i:d", reverse),
            Some(stable(&rows, reverse, |x, y| (x.1, x.3).cmp(&(y.1, y.3))))
        );
    }
}

#[test]
fn floats_put_nan_last_and_tie_the_two_zeros() {
    let floats = [
        2.5,
        f64::NAN,
        -0.0,
        0.0,
        f64::NEG_INFINITY,
        -1e300,
        f64::INFINITY,
        -f64::NAN,
        -5e-324,
        5e-324,
        -0.0,
    ];
    let values = list(
        floats
            .iter()
            .map(|value| instance(vec![("x", Value::Float(*value))]))
            .collect(),
    );
    for reverse in [false, true] {
        assert_eq!(
            field_order(&values, "f:x", reverse),
            Some(stable(&floats, reverse, |a, b| {
                crate::list_sort::float_sort_order(*a, *b)
            }))
        );
    }
}

#[test]
fn a_path_reaches_through_nested_instances() {
    let row = |rank: i128, name: &str| {
        instance(vec![(
            "owner",
            instance(vec![("name", text(name)), ("rank", int(rank))]),
        )])
    };
    let values = list(vec![row(2, "b"), row(2, "a"), row(1, "z")]);
    let spec = "i:owner.rank,s:owner.name";
    assert_eq!(field_order(&values, spec, false), Some(vec![2, 1, 0]));
    assert_eq!(field_order(&values, spec, true), Some(vec![0, 1, 2]));
}

#[test]
fn short_lists_and_equal_elements_keep_their_order() {
    let row = || instance(vec![("a", int(4)), ("s", text("same text, longer"))]);
    let order = |values, reverse| field_order(&list(values), "i:a,s:s", reverse);
    assert_eq!(order(vec![], false), Some(vec![]));
    assert_eq!(order(vec![row()], true), Some(vec![0]));
    assert_eq!(order(vec![row(), row(), row()], true), Some(vec![0, 1, 2]));
}

#[test]
fn a_list_it_cannot_read_is_left_to_the_caller() {
    let row = |value| list(vec![instance(vec![("a", value)]), instance(vec![])]);
    // A field that is gone, of another kind, or too wide.
    assert_eq!(field_order(&row(int(1)), "i:a", false), None);
    let pair = |value: Value| list(vec![instance(vec![("a", value.clone())]); 2]);
    assert_eq!(field_order(&pair(text("a")), "i:a", false), None);
    assert_eq!(field_order(&pair(int(1)), "s:a", false), None);
    assert_eq!(field_order(&pair(int(1)), "i:a.b", false), None);
    assert_eq!(field_order(&pair(int(1 << 70)), "i:a", false), None);
    assert_eq!(field_order(&pair(int(-1)), "u:a", false), None);
    // Elements that are not instances, and a list of fields with no meaning.
    assert_eq!(field_order(&list(vec![int(1), int(2)]), "i:a", false), None);
    let numbers = ListElements::Int64(vec![2, 1].into());
    assert_eq!(field_order(&numbers, "i:a", false), None);
    for spec in ["a", "x:a"] {
        assert_eq!(field_order(&pair(int(1)), spec, false), None);
    }
}
