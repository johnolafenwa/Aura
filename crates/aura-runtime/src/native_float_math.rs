//! The `math` functions of `float64` and the power operator on plain words.
//!
//! Generated code calls these for a scalar argument, so a call makes no
//! box and no argument buffer. They evaluate through the same functions as
//! the boxed entries, so the interpreter, boxed calls, and these give the
//! same bits and the same diagnostics. The results come from the Rust port
//! of musl's math library, not from the system's, so they are also the
//! same on every platform.
//!
//! An entry enters no runtime boundary on the way to a result: nothing it
//! calls can trap, suspend, or unwind. Only a failure does.

use super::*;
use crate::runtime_value::host_builtins::{
    math_binary, math_extended_unary, math_rounding, math_unary, MathFunction,
};

/// The value of `outcome`, or the trap it describes.
#[inline(always)]
fn word<T>(outcome: std::result::Result<T, Diagnostic>) -> T {
    match outcome {
        Ok(value) => value,
        Err(error) => fail(error, None),
    }
}

#[cold]
#[inline(never)]
fn fail(mut error: Diagnostic, span: Option<Span>) -> ! {
    if error.span.is_none() {
        error.span = span;
    }
    leaf_trap(|| error)
}

macro_rules! float_math {
    ($($symbol:ident($($value:ident),+) -> $result:ty = $evaluate:expr;)*) => {
        $(
            #[cfg_attr(not(coverage), no_mangle)]
            pub extern "C-unwind" fn $symbol($($value: f64),+) -> $result {
                word($evaluate)
            }
        )*
    };
}

float_math! {
    aura_direct_math_exp(value) -> f64 = math_unary(MathFunction::Exp, value);
    aura_direct_math_log(value) -> f64 = math_unary(MathFunction::Log, value);
    aura_direct_math_log2(value) -> f64 = math_unary(MathFunction::Log2, value);
    aura_direct_math_log10(value) -> f64 = math_unary(MathFunction::Log10, value);
    aura_direct_math_sin(value) -> f64 = math_unary(MathFunction::Sin, value);
    aura_direct_math_cos(value) -> f64 = math_unary(MathFunction::Cos, value);
    aura_direct_math_tan(value) -> f64 = math_unary(MathFunction::Tan, value);
    aura_direct_math_sqrt(value) -> f64 = math_extended_unary("math.sqrt", value);
    aura_direct_math_cbrt(value) -> f64 = math_extended_unary("math.cbrt", value);
    aura_direct_math_asin(value) -> f64 = math_extended_unary("math.asin", value);
    aura_direct_math_acos(value) -> f64 = math_extended_unary("math.acos", value);
    aura_direct_math_atan(value) -> f64 = math_extended_unary("math.atan", value);
    aura_direct_math_sinh(value) -> f64 = math_extended_unary("math.sinh", value);
    aura_direct_math_cosh(value) -> f64 = math_extended_unary("math.cosh", value);
    aura_direct_math_tanh(value) -> f64 = math_extended_unary("math.tanh", value);
    aura_direct_math_asinh(value) -> f64 = math_extended_unary("math.asinh", value);
    aura_direct_math_acosh(value) -> f64 = math_extended_unary("math.acosh", value);
    aura_direct_math_atanh(value) -> f64 = math_extended_unary("math.atanh", value);
    aura_direct_math_expm1(value) -> f64 = math_extended_unary("math.expm1", value);
    aura_direct_math_log1p(value) -> f64 = math_extended_unary("math.log1p", value);
    aura_direct_math_degrees(value) -> f64 = math_extended_unary("math.degrees", value);
    aura_direct_math_radians(value) -> f64 = math_extended_unary("math.radians", value);
    aura_direct_math_atan2(y, x) -> f64 = math_binary("math.atan2", y, x);
    aura_direct_math_hypot(x, y) -> f64 = math_binary("math.hypot", x, y);
    aura_direct_math_pow(base, exponent) -> f64 =
        float_power(base, exponent, FloatPowerWidth::Float64);
    aura_direct_math_floor(value) -> i64 = math_rounding(MathFunction::Floor, value);
    aura_direct_math_ceil(value) -> i64 = math_rounding(MathFunction::Ceil, value);
    aura_direct_math_trunc(value) -> i64 = math_rounding(MathFunction::Trunc, value);
}

/// `left ** right` of two floats of `width` bits.
#[cfg_attr(not(coverage), no_mangle)]
pub extern "C-unwind" fn aura_direct_float_power(
    left: f64,
    right: f64,
    width: i64,
    line: i64,
    column: i64,
) -> f64 {
    let width = if width == 32 {
        FloatPowerWidth::Float32
    } else {
        FloatPowerWidth::Float64
    };
    match float_power(left, right, width) {
        Ok(value) => value,
        Err(error) => fail(error, runtime_span(line, column)),
    }
}

/// `base ** exponent` when it and the powers it is built from lie in
/// `min..=max`.
fn small_power(mut factor: i64, mut exponent: u64, min: i64, max: i64) -> Option<i64> {
    let mut result = 1i64;
    while exponent != 0 {
        if exponent & 1 == 1 {
            result = result.checked_mul(factor)?;
            if !(min..=max).contains(&result) {
                return None;
            }
        }
        exponent >>= 1;
        if exponent != 0 {
            factor = factor.checked_mul(factor)?;
        }
    }
    Some(result)
}

/// `left ** right` of two integers of the scalar kind `kind`, each in a
/// word. What the short loop cannot answer goes through the exact integer
/// power, which also has the diagnostics.
#[cfg_attr(not(coverage), no_mangle)]
pub extern "C-unwind" fn aura_direct_integer_power(
    left: i64,
    right: i64,
    kind: i64,
    line: i64,
    column: i64,
) -> i64 {
    let kind = DirectScalarKind::of_code(kind);
    let (min, max) = match kind {
        DirectScalarKind::Int64 => (i64::MIN, i64::MAX),
        DirectScalarKind::Int8 => (i64::from(i8::MIN), i64::from(i8::MAX)),
        DirectScalarKind::Int16 => (i64::from(i16::MIN), i64::from(i16::MAX)),
        DirectScalarKind::Int32 => (i64::from(i32::MIN), i64::from(i32::MAX)),
        DirectScalarKind::Uint8 => (0, i64::from(u8::MAX)),
        DirectScalarKind::Uint16 => (0, i64::from(u16::MAX)),
        DirectScalarKind::Uint32 => (0, i64::from(u32::MAX)),
        _ => (0, i64::MAX),
    };
    if right >= 0 && left >= min {
        if let Some(value) = small_power(left, right as u64, min, max) {
            return value;
        }
    }
    let (Value::Int(base), Value::Int(exponent)) = (kind.value(left), kind.value(right)) else {
        runtime_error("integer power of a kind that is not an integer");
    };
    match base.checked_pow(exponent) {
        Ok(value) => value
            .as_i128()
            .map(|value| value as i64)
            .unwrap_or_else(|| runtime_error("integer power left its kind")),
        Err(error) => fail(
            native_integer_power_diagnostic(error),
            runtime_span(line, column),
        ),
    }
}
