use super::super::float_math::*;
use super::super::DirectScalarKind::{self, *};
use super::capture_direct_boundary_diagnostic;
use crate::runtime_value::host_builtins::{
    math_binary, math_extended_unary, math_rounding, math_unary, MathFunction,
};

const VALUES: [f64; 9] = [
    -0.0,
    0.3,
    -0.75,
    1.0,
    2.5,
    123.456,
    1e-300,
    f64::INFINITY,
    f64::NAN,
];

/// The word of `entry` against the boxed function: the same bits, or the
/// same failure.
fn same(
    name: &str,
    entry: extern "C-unwind" fn(f64) -> f64,
    expected: Result<f64, String>,
    x: f64,
) {
    match expected {
        Ok(value) => assert_eq!(entry(x).to_bits(), value.to_bits(), "{name}({x})"),
        Err(message) => {
            let failure = capture_direct_boundary_diagnostic(move || {
                entry(x);
            });
            assert_eq!(failure.message, message, "{name}({x})");
        }
    }
}

#[test]
fn word_entries_give_the_boxed_functions_bits_and_failures() {
    type Entry = extern "C-unwind" fn(f64) -> f64;
    let basic: [(MathFunction, Entry); 7] = [
        (MathFunction::Exp, aura_direct_math_exp),
        (MathFunction::Log, aura_direct_math_log),
        (MathFunction::Log2, aura_direct_math_log2),
        (MathFunction::Log10, aura_direct_math_log10),
        (MathFunction::Sin, aura_direct_math_sin),
        (MathFunction::Cos, aura_direct_math_cos),
        (MathFunction::Tan, aura_direct_math_tan),
    ];
    let extended: [(&'static str, Entry); 15] = [
        ("math.sqrt", aura_direct_math_sqrt),
        ("math.cbrt", aura_direct_math_cbrt),
        ("math.asin", aura_direct_math_asin),
        ("math.acos", aura_direct_math_acos),
        ("math.atan", aura_direct_math_atan),
        ("math.sinh", aura_direct_math_sinh),
        ("math.cosh", aura_direct_math_cosh),
        ("math.tanh", aura_direct_math_tanh),
        ("math.asinh", aura_direct_math_asinh),
        ("math.acosh", aura_direct_math_acosh),
        ("math.atanh", aura_direct_math_atanh),
        ("math.expm1", aura_direct_math_expm1),
        ("math.log1p", aura_direct_math_log1p),
        ("math.degrees", aura_direct_math_degrees),
        ("math.radians", aura_direct_math_radians),
    ];
    for x in VALUES {
        for (index, (function, entry)) in basic.into_iter().enumerate() {
            let expected = math_unary(function, x).map_err(|error| error.message);
            same(&format!("function {index}"), entry, expected, x);
        }
        for (name, entry) in extended {
            let expected = math_extended_unary(name, x).map_err(|error| error.message);
            same(name, entry, expected, x);
        }
        for y in [0.5, -2.0] {
            assert_eq!(
                aura_direct_math_atan2(x, y).to_bits(),
                math_binary("math.atan2", x, y).unwrap().to_bits()
            );
            assert_eq!(
                aura_direct_math_hypot(x, y).to_bits(),
                math_binary("math.hypot", x, y).unwrap().to_bits()
            );
        }
    }
}

#[test]
fn rounding_entries_answer_integers_and_refuse_what_does_not_fit() {
    for x in [-2.5, -0.5, 0.0, 2.5] {
        assert_eq!(
            [
                aura_direct_math_floor(x),
                aura_direct_math_ceil(x),
                aura_direct_math_trunc(x)
            ],
            [x.floor() as i64, x.ceil() as i64, x.trunc() as i64]
        );
    }
    let expected = math_rounding(MathFunction::Floor, 1e300).unwrap_err();
    let failure = capture_direct_boundary_diagnostic(|| {
        aura_direct_math_floor(1e300);
    });
    assert_eq!(failure.message, expected.message);
}

#[test]
fn float_powers_round_to_their_width() {
    assert_eq!(aura_direct_math_pow(2.0, 0.5), 2f64.sqrt());
    assert_eq!(aura_direct_float_power(2.0, 10.0, 64, 1, 1), 1024.0);
    let narrow = aura_direct_float_power(2.0, 0.5, 32, 1, 1);
    assert_eq!(narrow, f64::from(narrow as f32));
    assert_ne!(narrow, 2f64.sqrt());
}

#[test]
fn integer_powers_keep_to_their_kind() {
    let powers: [(i64, i64, DirectScalarKind, i64); 11] = [
        (3, 4, Int64, 81),
        (-2, 63, Int64, i64::MIN),
        (-2, 7, Int8, -128),
        (-3, 9, Int16, -19683),
        (2, 30, Int32, 1 << 30),
        (15, 2, Uint8, 225),
        (255, 2, Uint16, 65025),
        (2, 31, Uint32, 1 << 31),
        (2, 63, Uint64, i64::MIN),
        (0, 0, Int64, 1),
        (1, i64::MAX, Int64, 1),
    ];
    for (left, right, kind, expected) in powers {
        assert_eq!(
            aura_direct_integer_power(left, right, kind as i64, 1, 1),
            expected,
            "{left} ** {right} of kind {}",
            kind.type_name()
        );
    }
    for (left, right, kind) in [
        (2, 63, Int64),
        (2, 7, Int8),
        (16, 2, Uint8),
        (2, -1, Int64),
        (10, 30, Int64),
    ] {
        let failure = capture_direct_boundary_diagnostic(move || {
            aura_direct_integer_power(left, right, kind as i64, 7, 9);
        });
        let span = failure.span.expect("the failure names its place");
        assert_eq!((span.line, span.column), (7, 9), "{left} ** {right}");
    }
}
