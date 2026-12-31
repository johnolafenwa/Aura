//! The 128-bit integers of generated code, which keeps one in two words,
//! low word first.

use super::*;

fn wide(low: i64, high: i64) -> u128 {
    u128::from(low as u64) | u128::from(high as u64) << 64
}

fn wide_kind(signed: i64) -> IntegerKind {
    if signed != 0 {
        IntegerKind::Int128
    } else {
        IntegerKind::Uint128
    }
}

/// Boxes an `int128` or a `uint128`.
#[cfg_attr(not(coverage), no_mangle)]
pub extern "C-unwind" fn aura_direct_box_wide(
    low: i64,
    high: i64,
    signed: i64,
) -> *mut OpaqueValue {
    task_runtime_boundary(|| {
        let bits = wide(low, high);
        let kind = wide_kind(signed);
        let value = if signed != 0 {
            IntegerValue::from_typed_signed(bits as i128, kind)
        } else {
            IntegerValue::from_typed_unsigned(bits, kind)
        };
        let value = value.unwrap_or_else(|| runtime_error("a wide integer left its kind"));
        boxed_typed_value(Value::Int(value), kind.runtime_type_name())
    })
}

/// Writes the words of the integer in `value` to `out`.
///
/// # Safety
///
/// `out` must be valid for a write of two words.
#[cfg_attr(not(coverage), no_mangle)]
pub unsafe extern "C-unwind" fn aura_direct_unbox_wide(
    value: *mut OpaqueValue,
    signed: i64,
    out: *mut [i64; 2],
) {
    task_runtime_boundary(|| {
        let bits = unsafe { with_unlisted_value(value, |value| unbox_wide_of(value, signed != 0)) };
        // SAFETY: the caller passes a slot of two words.
        unsafe { out.write([bits as i64, (bits >> 64) as i64]) };
    })
}

fn unbox_wide_of(value: &Value, signed: bool) -> u128 {
    let held = match value {
        Value::Int(value) if signed => value.as_i128().map(|value| value as u128),
        Value::Int(value) => value.as_nonnegative_u128(),
        _ => None,
    };
    held.unwrap_or_else(|| {
        runtime_error(format!(
            "direct backend expected `{}`, found `{}`",
            wide_kind(i64::from(signed)).runtime_type_name(),
            value_type_name(value)
        ))
    })
}

/// Writes `left // right` to `out`, or `left % right` when bit 1 of `mode`
/// is set, both rounded toward negative infinity. Bit 0 says the integers
/// are signed. Returns 1 and writes nothing for a zero divisor or a
/// quotient that does not fit.
///
/// # Safety
///
/// `out` must be valid for a write of two words.
#[cfg_attr(not(coverage), no_mangle)]
pub unsafe extern "C-unwind" fn aura_direct_wide_divide(
    left_low: i64,
    left_high: i64,
    right_low: i64,
    right_high: i64,
    mode: i64,
    out: *mut [i64; 2],
) -> i64 {
    let (left, right) = (wide(left_low, left_high), wide(right_low, right_high));
    let remainder = mode & 2 != 0;
    let result = if mode & 1 == 0 {
        if remainder {
            left.checked_rem(right)
        } else {
            left.checked_div(right)
        }
    } else {
        floor_divide(left as i128, right as i128, remainder).map(|value| value as u128)
    };
    let Some(result) = result else {
        return 1;
    };
    // SAFETY: the caller passes a slot of two words.
    unsafe { out.write([result as i64, (result >> 64) as i64]) };
    0
}

fn floor_divide(left: i128, right: i128, remainder: bool) -> Option<i128> {
    if right == 0 {
        return None;
    }
    if remainder {
        // `i128::MIN % -1` is 0, which `checked_rem` refuses.
        let rest = left.wrapping_rem(right);
        let crosses = rest != 0 && (rest < 0) != (right < 0);
        return Some(if crosses { rest + right } else { rest });
    }
    let quotient = left.checked_div(right)?;
    let rest = left.wrapping_rem(right);
    let crosses = rest != 0 && (rest < 0) != (right < 0);
    Some(quotient - i128::from(crosses))
}
