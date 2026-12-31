use super::super::wide_integers::*;
use super::super::{aura_direct_release_value, boxed_value};
use super::capture_direct_boundary_error_message;
use crate::runtime_value::Value;

fn words(bits: u128) -> (i64, i64) {
    (bits as i64, (bits >> 64) as i64)
}

fn number([low, high]: [i64; 2]) -> u128 {
    u128::from(low as u64) | u128::from(high as u64) << 64
}

#[test]
fn a_box_gives_back_the_words_it_was_made_from() {
    for (signed, bits) in [
        (0, 0),
        (0, u128::MAX),
        (0, 1 << 64),
        (1, i128::MIN as u128),
        (1, -1i128 as u128),
        (1, i128::MAX as u128),
    ] {
        let (low, high) = words(bits);
        let value = aura_direct_box_wide(low, high, signed);
        let mut out = [0; 2];
        // SAFETY: the box is live and `out` has two words.
        unsafe {
            aura_direct_unbox_wide(value, signed, &mut out);
            aura_direct_release_value(value);
        }
        assert_eq!(number(out), bits);
    }
}

#[test]
fn a_box_of_something_else_is_refused() {
    let message = capture_direct_boundary_error_message(|| {
        let mut out = [0; 2];
        // SAFETY: the box is live and `out` has two words.
        unsafe { aura_direct_unbox_wide(boxed_value(Value::Bool(true)), 1, &mut out) };
    });
    assert_eq!(message, "direct backend expected `int128`, found `bool`");
}

fn divide(left: u128, right: u128, mode: i64) -> Option<u128> {
    let ((a, b), (c, d)) = (words(left), words(right));
    let mut out = [0; 2];
    // SAFETY: `out` has two words.
    let failed = unsafe { aura_direct_wide_divide(a, b, c, d, mode, &mut out) };
    (failed == 0).then(|| number(out))
}

#[test]
fn unsigned_division_truncates() {
    assert_eq!(divide(u128::MAX, 10, 0), Some(u128::MAX / 10));
    assert_eq!(divide(u128::MAX, 10, 2), Some(5));
    assert_eq!(divide(1, 0, 0), None);
    assert_eq!(divide(1, 0, 2), None);
}

#[test]
fn signed_division_rounds_toward_negative_infinity() {
    for (left, right, quotient, rest) in [
        (7i128, 2i128, 3i128, 1i128),
        (-7, 2, -4, 1),
        (7, -2, -4, -1),
        (-7, -2, 3, -1),
        (-8, 2, -4, 0),
        (i128::MIN, 3, i128::MIN / 3 - 1, 1),
    ] {
        let (left, right) = (left as u128, right as u128);
        assert_eq!(divide(left, right, 1), Some(quotient as u128));
        assert_eq!(divide(left, right, 3), Some(rest as u128));
    }
    // The quotient does not fit, and the remainder is 0.
    let (least, minus) = (i128::MIN as u128, -1i128 as u128);
    assert_eq!(divide(least, minus, 1), None);
    assert_eq!(divide(least, minus, 3), Some(0));
    assert_eq!(divide(least, 0, 1), None);
    assert_eq!(divide(least, 0, 3), None);
}
