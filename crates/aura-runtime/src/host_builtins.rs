//! One function per host builtin that takes owned arguments.
//!
//! Native code calls each builtin through its own exported entry, so a program
//! links only the builtins it calls. The MIR interpreter reaches the same
//! functions through `host_builtin_function`.

#[path = "host_typed_memory.rs"]
mod typed_memory;

#[path = "crypto_host.rs"]
pub(crate) mod crypto_host;

#[path = "test_coverage.rs"]
pub mod test_coverage;

use super::*;

/// A host builtin evaluated over owned runtime arguments. The second argument
/// carries the program arguments when the caller has them; `None` reads them
/// from the process.
pub type HostBuiltinFn = fn(Vec<Value>, Option<&[String]>) -> Result<Value>;

/// A host builtin whose contract requires caller-vouched memory safety.
pub type UnsafeHostBuiltinFn = unsafe fn(Vec<Value>, Option<&[String]>) -> Result<Value>;

/// A `math` function of one `float64`, named for its diagnostics.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MathFunction {
    Exp,
    Log,
    Log2,
    Log10,
    Sin,
    Cos,
    Tan,
    Floor,
    Ceil,
    Trunc,
}

impl MathFunction {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Exp => "math.exp",
            Self::Log => "math.log",
            Self::Log2 => "math.log2",
            Self::Log10 => "math.log10",
            Self::Sin => "math.sin",
            Self::Cos => "math.cos",
            Self::Tan => "math.tan",
            Self::Floor => "math.floor",
            Self::Ceil => "math.ceil",
            Self::Trunc => "math.trunc",
        }
    }
}

/// `math.floor`, `math.ceil`, or `math.trunc` of one value.
#[inline]
pub(crate) fn math_rounding(function: MathFunction, value: f64) -> Result<i64> {
    let rounded = match function {
        MathFunction::Floor => value.floor(),
        MathFunction::Ceil => value.ceil(),
        _ => value.trunc(),
    };
    // `i64::MAX as f64` rounds to 2^63, so the upper bound is
    // intentionally exclusive while -2^63 remains representable.
    const I64_MIN_F64: f64 = -9_223_372_036_854_775_808.0;
    const I64_LIMIT_F64: f64 = 9_223_372_036_854_775_808.0;
    if !rounded.is_finite() || !(I64_MIN_F64..I64_LIMIT_F64).contains(&rounded) {
        return Err(Diagnostic::coded(
            "AU4002",
            format!(
                "`{}` result cannot be represented as `int64`",
                function.name()
            ),
        ));
    }
    Ok(rounded as i64)
}

/// A `math` function from `float64` to `float64` of one value.
#[inline]
pub(crate) fn math_unary(function: MathFunction, value: f64) -> Result<f64> {
    use MathFunction::{Cos, Exp, Log, Log10, Log2, Sin, Tan};
    let domain_error = || {
        Diagnostic::coded(
            "AU4001",
            format!("`{}` domain error for `{value}`", function.name()),
        )
    };
    if matches!(function, Log | Log2 | Log10) && value.is_finite() && value <= 0.0 {
        return Err(domain_error());
    }
    if matches!(function, Sin | Cos | Tan) && value.is_infinite() {
        return Err(domain_error());
    }
    let result = match function {
        Exp => libm::exp(value),
        Log => libm::log(value),
        Log2 => libm::log2(value),
        Log10 => libm::log10(value),
        Sin => libm::sin(value),
        Cos => libm::cos(value),
        _ => libm::tan(value),
    };
    if function == Exp && value.is_finite() && result.is_infinite() {
        return Err(Diagnostic::coded("AU4002", "`math.exp` overflow"));
    }
    Ok(result)
}

fn host_math_rounding(function: MathFunction, args: Vec<Value>) -> Result<Value> {
    host_expect_arity(&function.name().replace('.', "::"), &args, 1)?;
    let Value::Float(value) = args[0] else {
        return Err(Diagnostic::coded(
            "AU4001",
            format!("`{}` expects `float64`", function.name()),
        ));
    };
    let integer = math_rounding(function, value)?;
    Ok(Value::Int(IntegerValue::from_i64(integer)))
}

pub fn host_math_floor(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    host_math_rounding(MathFunction::Floor, args)
}

pub fn host_math_ceil(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    host_math_rounding(MathFunction::Ceil, args)
}

pub fn host_math_trunc(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    host_math_rounding(MathFunction::Trunc, args)
}

pub fn host_math_pow(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "math::pow";
    host_expect_arity(name, &args, 2)?;
    let (Value::Float(base), Value::Float(exponent)) = (&args[0], &args[1]) else {
        return Err(Diagnostic::coded(
            "AU4001",
            "`math.pow` expects two `float64` arguments",
        ));
    };
    float_power(*base, *exponent, FloatPowerWidth::Float64).map(Value::Float)
}

fn host_math_unary(function: MathFunction, args: Vec<Value>) -> Result<Value> {
    host_expect_arity(&function.name().replace('.', "::"), &args, 1)?;
    let Value::Float(value) = args[0] else {
        return Err(Diagnostic::coded(
            "AU4001",
            format!("`{}` expects `float64`", function.name()),
        ));
    };
    math_unary(function, value).map(Value::Float)
}

pub fn host_math_exp(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    host_math_unary(MathFunction::Exp, args)
}

pub fn host_math_log(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    host_math_unary(MathFunction::Log, args)
}

pub fn host_math_log2(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    host_math_unary(MathFunction::Log2, args)
}

pub fn host_math_log10(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    host_math_unary(MathFunction::Log10, args)
}

pub fn host_math_sin(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    host_math_unary(MathFunction::Sin, args)
}

pub fn host_math_cos(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    host_math_unary(MathFunction::Cos, args)
}

pub fn host_math_tan(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    host_math_unary(MathFunction::Tan, args)
}

/// The value of one `float64` argument of a `math` function.
fn math_float_argument(name: &str, value: &Value) -> Result<f64> {
    match value {
        Value::Float(value) => Ok(*value),
        _ => Err(Diagnostic::coded(
            "AU4001",
            format!("`{name}` expects `float64`"),
        )),
    }
}

/// The value of one `int64` argument of a `math` function.
fn math_integer_argument(name: &str, value: &Value) -> Result<i64> {
    match value {
        Value::Int(value) => value
            .as_i128()
            .and_then(|value| i64::try_from(value).ok())
            .ok_or_else(|| Diagnostic::coded("AU4001", format!("`{name}` expects `int64`"))),
        _ => Err(Diagnostic::coded(
            "AU4001",
            format!("`{name}` expects `int64`"),
        )),
    }
}

fn math_domain_error(name: &str, value: f64) -> Diagnostic {
    Diagnostic::coded("AU4001", format!("`{name}` domain error for `{value}`"))
}

fn math_overflow(name: &str) -> Diagnostic {
    Diagnostic::coded("AU4002", format!("`{name}` overflow"))
}

/// A `math` function from one `float64` to `float64` that the first table
/// of `MathFunction` does not hold: the inverse and hyperbolic functions
/// and the roots. NaN gives NaN. A finite input outside the function's
/// domain is `AU4001`, and a finite input whose result is infinite is
/// `AU4002`.
pub(crate) fn math_extended_unary(name: &str, value: f64) -> Result<f64> {
    if value.is_nan() {
        return Ok(value);
    }
    let outside = match name {
        "math.sqrt" => value < 0.0,
        "math.asin" | "math.acos" => !(-1.0..=1.0).contains(&value),
        "math.acosh" => value < 1.0,
        "math.atanh" => !(-1.0 < value && value < 1.0),
        "math.log1p" => value <= -1.0,
        _ => false,
    };
    if outside {
        return Err(math_domain_error(name, value));
    }
    let result = match name {
        "math.sqrt" => value.sqrt(),
        "math.cbrt" => libm::cbrt(value),
        "math.asin" => libm::asin(value),
        "math.acos" => libm::acos(value),
        "math.atan" => libm::atan(value),
        "math.sinh" => libm::sinh(value),
        "math.cosh" => libm::cosh(value),
        "math.tanh" => libm::tanh(value),
        "math.asinh" => libm::asinh(value),
        "math.acosh" => libm::acosh(value),
        "math.atanh" => libm::atanh(value),
        "math.expm1" => libm::expm1(value),
        "math.log1p" => libm::log1p(value),
        "math.degrees" => value.to_degrees(),
        _ => value.to_radians(),
    };
    if value.is_finite() && result.is_infinite() {
        return Err(math_overflow(name));
    }
    Ok(result)
}

/// A `math` function of two `float64` values.
pub(crate) fn math_binary(name: &str, left: f64, right: f64) -> Result<f64> {
    let result = match name {
        "math.atan2" => libm::atan2(left, right),
        "math.hypot" => libm::hypot(left, right),
        _ => left.copysign(right),
    };
    if left.is_finite() && right.is_finite() && result.is_infinite() {
        return Err(math_overflow(name));
    }
    Ok(result)
}

/// The greatest common divisor of two magnitudes.
fn magnitude_gcd(mut left: u64, mut right: u64) -> u64 {
    while right != 0 {
        (left, right) = (right, left % right);
    }
    left
}

/// Qualified host name, diagnostic name and arity for the native integer math ABI.
pub const INTEGER_MATH_CALLS: &[(&str, &str, usize)] = &[
    ("math::gcd", "math.gcd", 2),
    ("math::lcm", "math.lcm", 2),
    ("math::isqrt", "math.isqrt", 1),
    ("math::factorial", "math.factorial", 1),
    ("math::comb", "math.comb", 2),
    ("math::perm", "math.perm", 2),
];

/// A `math` function over `int64` values: `gcd`, `lcm`, `isqrt`,
/// `factorial`, `comb`, and `perm`. A negative count is `AU4001`, and a
/// result outside `int64` is `AU4002`.
pub(crate) fn math_integer(name: &str, left: i64, right: i64) -> Result<i64> {
    let fit = |value: u128| i64::try_from(value).map_err(|_| math_overflow(name));
    let negative =
        |value: i64| Diagnostic::coded("AU4001", format!("`{name}` domain error for `{value}`"));
    match name {
        "math.gcd" => fit(u128::from(magnitude_gcd(
            left.unsigned_abs(),
            right.unsigned_abs(),
        ))),
        "math.lcm" => {
            let (left, right) = (left.unsigned_abs(), right.unsigned_abs());
            if left == 0 || right == 0 {
                return Ok(0);
            }
            fit(u128::from(left / magnitude_gcd(left, right)) * u128::from(right))
        }
        "math.isqrt" => {
            if left < 0 {
                return Err(negative(left));
            }
            // The float root is within one of the answer; step to it.
            let value = left as u64;
            let mut root = (value as f64).sqrt() as u64;
            while root.checked_mul(root).is_none_or(|square| square > value) {
                root -= 1;
            }
            while (root + 1)
                .checked_mul(root + 1)
                .is_some_and(|square| square <= value)
            {
                root += 1;
            }
            Ok(root as i64)
        }
        "math.factorial" => {
            if left < 0 {
                return Err(negative(left));
            }
            let mut product: u128 = 1;
            for factor in 2..=left as u128 {
                product *= factor;
                fit(product)?;
            }
            fit(product)
        }
        _ => {
            if left < 0 {
                return Err(negative(left));
            }
            if right < 0 {
                return Err(negative(right));
            }
            if right > left {
                return Ok(0);
            }
            let (count, mut chosen) = (left as u128, right as u128);
            if name == "math.perm" {
                let mut product: u128 = 1;
                for factor in (count - chosen + 1)..=count {
                    product *= factor;
                    fit(product)?;
                }
                return fit(product);
            }
            // `comb`: each partial product is itself a binomial
            // coefficient no larger than the answer, times at most `count`.
            chosen = chosen.min(count - chosen);
            let mut result: u128 = 1;
            for step in 1..=chosen {
                result = result * (count - chosen + step) / step;
                fit(result)?;
            }
            fit(result)
        }
    }
}

fn host_math_extended_unary(name: &'static str, args: Vec<Value>) -> Result<Value> {
    host_expect_arity(&name.replace('.', "::"), &args, 1)?;
    math_extended_unary(name, math_float_argument(name, &args[0])?).map(Value::Float)
}

fn host_math_binary(name: &'static str, args: Vec<Value>) -> Result<Value> {
    host_expect_arity(&name.replace('.', "::"), &args, 2)?;
    let left = math_float_argument(name, &args[0])?;
    let right = math_float_argument(name, &args[1])?;
    math_binary(name, left, right).map(Value::Float)
}

fn host_math_predicate(name: &'static str, args: Vec<Value>) -> Result<Value> {
    host_expect_arity(&name.replace('.', "::"), &args, 1)?;
    let value = math_float_argument(name, &args[0])?;
    Ok(Value::Bool(match name {
        "math.is_nan" => value.is_nan(),
        "math.is_inf" => value.is_infinite(),
        _ => value.is_finite(),
    }))
}

fn host_math_integer(name: &'static str, count: usize, args: Vec<Value>) -> Result<Value> {
    host_expect_arity(&name.replace('.', "::"), &args, count)?;
    let left = math_integer_argument(name, &args[0])?;
    let right = match args.get(1) {
        Some(value) => math_integer_argument(name, value)?,
        None => 0,
    };
    math_integer(name, left, right).map(|value| Value::Int(IntegerValue::from_i64(value)))
}

macro_rules! host_math_functions {
    ($($function:ident => $shape:ident($($argument:expr),*);)*) => {
        $(
            pub fn $function(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
                $shape($($argument,)* args)
            }
        )*
    };
}

host_math_functions! {
    host_math_sqrt => host_math_extended_unary("math.sqrt");
    host_math_cbrt => host_math_extended_unary("math.cbrt");
    host_math_asin => host_math_extended_unary("math.asin");
    host_math_acos => host_math_extended_unary("math.acos");
    host_math_atan => host_math_extended_unary("math.atan");
    host_math_sinh => host_math_extended_unary("math.sinh");
    host_math_cosh => host_math_extended_unary("math.cosh");
    host_math_tanh => host_math_extended_unary("math.tanh");
    host_math_asinh => host_math_extended_unary("math.asinh");
    host_math_acosh => host_math_extended_unary("math.acosh");
    host_math_atanh => host_math_extended_unary("math.atanh");
    host_math_expm1 => host_math_extended_unary("math.expm1");
    host_math_log1p => host_math_extended_unary("math.log1p");
    host_math_degrees => host_math_extended_unary("math.degrees");
    host_math_radians => host_math_extended_unary("math.radians");
    host_math_atan2 => host_math_binary("math.atan2");
    host_math_hypot => host_math_binary("math.hypot");
    host_math_copysign => host_math_binary("math.copysign");
    host_math_is_nan => host_math_predicate("math.is_nan");
    host_math_is_inf => host_math_predicate("math.is_inf");
    host_math_is_finite => host_math_predicate("math.is_finite");
    host_math_gcd => host_math_integer("math.gcd", 2);
    host_math_lcm => host_math_integer("math.lcm", 2);
    host_math_isqrt => host_math_integer("math.isqrt", 1);
    host_math_factorial => host_math_integer("math.factorial", 1);
    host_math_comb => host_math_integer("math.comb", 2);
    host_math_perm => host_math_integer("math.perm", 2);
}

pub fn host_control_retry_validate(
    args: Vec<Value>,
    _program_args: Option<&[String]>,
) -> Result<Value> {
    let name = "control::__retry_validate";
    host_expect_arity(name, &args, 2)?;
    let max_attempts = match &args[0] {
        Value::Int(value) => value
            .as_i128()
            .and_then(|value| i32::try_from(value).ok())
            .ok_or_else(|| {
                Diagnostic::coded("AU4001", "control.retry max_attempts must be an int32")
            })?,
        _ => {
            return Err(Diagnostic::coded(
                "AU4001",
                "control.retry max_attempts must be an int32",
            ))
        }
    };
    let initial_backoff = match args[1] {
        Value::Duration(value) => value,
        _ => {
            return Err(Diagnostic::coded(
                "AU4001",
                "control.retry initial_backoff must be a Duration",
            ))
        }
    };
    validate_retry_runtime_policy(max_attempts, initial_backoff)?;
    Ok(Value::Unit)
}

pub fn host_control_retry_next_backoff(
    args: Vec<Value>,
    _program_args: Option<&[String]>,
) -> Result<Value> {
    let name = "control::__retry_next_backoff";
    host_expect_arity(name, &args, 1)?;
    let backoff = match args[0] {
        Value::Duration(value) => value,
        _ => {
            return Err(Diagnostic::coded(
                "AU4001",
                "control.retry backoff must be a Duration",
            ))
        }
    };
    next_retry_runtime_backoff(backoff).map(Value::Duration)
}

pub fn host_control_retry_cancel_if_requested(
    args: Vec<Value>,
    _program_args: Option<&[String]>,
) -> Result<Value> {
    let name = "control::__retry_cancel_if_requested";
    host_expect_arity(name, &args, 0)?;
    propagate_retry_task_cancellation();
    Ok(Value::Unit)
}

pub fn host_sys_args(args: Vec<Value>, program_args: Option<&[String]>) -> Result<Value> {
    let name = "sys::args";
    host_expect_arity(name, &args, 0)?;
    Ok(Value::Vec(VecValue {
        element_type: SharedType::named("str"),
        elements: program_args
            .map(<[String]>::to_vec)
            .unwrap_or_else(host_process_args)
            .into_iter()
            .map(Value::string)
            .collect(),
        str_view: Default::default(),
    }))
}

pub fn host_sys_env(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "sys::env";
    host_expect_arity(name, &args, 1)?;
    let name = host_string_arg(&args, 0, name)?;
    Ok(std::env::var(name)
        .ok()
        .map(Value::string)
        .map(|text| optional_present(aura_core::types::Type::named("str"), text))
        .unwrap_or_else(|| optional_absent(aura_core::types::Type::named("str"))))
}

pub fn host_sys_current_dir(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "sys::current_dir";
    host_expect_arity(name, &args, 0)?;
    Ok(match std::env::current_dir() {
        Ok(path) => result_ok(Value::String(path.to_string_lossy().to_string().into())),
        Err(error) => result_err(io_error(error)),
    })
}

pub fn host_sys_unix_time_ms(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "sys::unix_time_ms";
    host_expect_arity(name, &args, 0)?;
    let duration = match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(duration) => duration,
        Err(error) => {
            return Err(Diagnostic::new(format!(
                "system clock is before unix epoch: {error}"
            )))
        }
    };
    host_millis_value(duration.as_millis(), "unix time")
}

pub fn host_sys_monotonic_time_ms(
    args: Vec<Value>,
    _program_args: Option<&[String]>,
) -> Result<Value> {
    let name = "sys::monotonic_time_ms";
    host_expect_arity(name, &args, 0)?;
    let millis = HOST_MONOTONIC_EPOCH
        .get_or_init(Instant::now)
        .elapsed()
        .as_millis();
    host_millis_value(millis, "monotonic time")
}

pub fn host_path_join(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "path::join";
    host_expect_arity(name, &args, 2)?;
    let base = host_string_arg(&args, 0, name)?;
    let child = host_string_arg(&args, 1, name)?;
    Ok(Value::String(
        Path::new(&base)
            .join(child)
            .to_string_lossy()
            .to_string()
            .into(),
    ))
}

fn host_path_component(name: &str, args: Vec<Value>) -> Result<Value> {
    host_expect_arity(name, &args, 1)?;
    let path = host_string_arg(&args, 0, name)?;
    let path = Path::new(&path);
    let value = match name {
        "path::parent" => path
            .parent()
            .map(|value| value.to_string_lossy().to_string()),
        "path::file_name" => path
            .file_name()
            .map(|value| value.to_string_lossy().to_string()),
        "path::extension" => path
            .extension()
            .map(|value| value.to_string_lossy().to_string()),
        _ => unreachable!(),
    };
    Ok(value
        .map(Value::string)
        .map(|text| optional_present(aura_core::types::Type::named("str"), text))
        .unwrap_or_else(|| optional_absent(aura_core::types::Type::named("str"))))
}

pub fn host_path_parent(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    host_path_component("path::parent", args)
}

pub fn host_path_file_name(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    host_path_component("path::file_name", args)
}

pub fn host_path_extension(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    host_path_component("path::extension", args)
}

pub fn host_path_is_absolute(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "path::is_absolute";
    host_expect_arity(name, &args, 1)?;
    Ok(Value::Bool(
        Path::new(&host_string_arg(&args, 0, name)?).is_absolute(),
    ))
}

pub fn host_json_parse(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "json::parse";
    host_expect_arity(name, &args, 1)?;
    if let Some(parsed) = json_parse_inline(host_string_ref_arg(&args, 0, name)?) {
        return parsed.into_runtime();
    }
    let (source, reservation) = prepare_json_codec_source(|| {
        clone_json_codec_source(host_string_ref_arg(&args, 0, name)?)
    })?;
    json_parse_owned_to_runtime(source, reservation)
}

pub fn host_json_dumps(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "json::dumps";
    host_expect_arity(name, &args, 2)?;
    let indent = host_json_indent_arg(&args[1])?;
    json_dumps_runtime(&args[0], indent).map(Value::string)
}

pub fn host_json_is_null(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "json::is_null";
    host_expect_arity(name, &args, 1)?;
    let variant = host_json_variant(&args[0], name)?;
    if variant.variant_name == "Null" && !variant.payloads.is_empty() {
        return Err(Diagnostic::coded(
            "AU4001",
            "malformed runtime `json.Value.Null` payload in `json::is_null`",
        ));
    }
    Ok(Value::Bool(variant.variant_name == "Null"))
}

pub fn host_json_as_bool(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "json::as_bool";
    host_expect_arity(name, &args, 1)?;
    Ok(match host_json_exact_payload(&args[0], "Bool", name)? {
        Some(Value::Bool(value)) => {
            optional_present(aura_core::types::Type::named("bool"), Value::Bool(value))
        }
        Some(_) => {
            return Err(Diagnostic::coded(
                "AU4001",
                "malformed runtime `json.Value.Bool` payload in `json::as_bool`",
            ))
        }
        None => optional_absent(aura_core::types::Type::named("bool")),
    })
}

pub fn host_json_as_int(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "json::as_int";
    host_expect_arity(name, &args, 1)?;
    Ok(match host_json_exact_payload(&args[0], "Int", name)? {
        Some(Value::Int(value)) if json_int_metadata_is_exact(&value) => {
            optional_present(aura_core::types::Type::named("int64"), Value::Int(value))
        }
        Some(_) => {
            return Err(Diagnostic::coded(
                "AU4001",
                "malformed runtime `json.Value.Int` payload in `json::as_int`",
            ))
        }
        None => optional_absent(aura_core::types::Type::named("int64")),
    })
}

pub fn host_json_as_float(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "json::as_float";
    host_expect_arity(name, &args, 1)?;
    Ok(match host_json_exact_payload(&args[0], "Float", name)? {
        Some(Value::Float(value)) => optional_present(
            aura_core::types::Type::named("float64"),
            Value::Float(value),
        ),
        Some(_) => {
            return Err(Diagnostic::coded(
                "AU4001",
                "malformed runtime `json.Value.Float` payload in `json::as_float`",
            ))
        }
        None => optional_absent(aura_core::types::Type::named("float64")),
    })
}

pub fn host_json_into_string(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "json::into_string";
    host_expect_arity(name, &args, 1)?;
    let value = args
        .into_iter()
        .next()
        .expect("validated host builtin arity provides one argument");
    Ok(match host_json_into_exact_payload(value, "String", name)? {
        Some(Value::String(value)) => {
            optional_present(json_into_member_type("String"), Value::String(value))
        }
        Some(_) => {
            return Err(Diagnostic::coded(
                "AU4001",
                "malformed runtime `json.Value.String` payload in `json::into_string`",
            ))
        }
        None => optional_absent(json_into_member_type("String")),
    })
}

pub fn host_json_into_array(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "json::into_array";
    host_expect_arity(name, &args, 1)?;
    let value = args
        .into_iter()
        .next()
        .expect("validated host builtin arity provides one argument");
    Ok(match host_json_into_exact_payload(value, "Array", name)? {
        Some(Value::Vec(value)) if json_array_metadata_is_exact(&value) => {
            optional_present(json_into_member_type("Array"), Value::Vec(value))
        }
        Some(_) => {
            return Err(Diagnostic::coded(
                "AU4001",
                "malformed runtime `json.Value.Array` payload in `json::into_array`",
            ))
        }
        None => optional_absent(json_into_member_type("Array")),
    })
}

pub fn host_json_into_object(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "json::into_object";
    host_expect_arity(name, &args, 1)?;
    let value = args
        .into_iter()
        .next()
        .expect("validated host builtin arity provides one argument");
    Ok(match host_json_into_exact_payload(value, "Object", name)? {
        Some(Value::Map(value)) if json_object_metadata_is_exact(&value) => {
            optional_present(json_into_member_type("Object"), Value::Map(value))
        }
        Some(_) => {
            return Err(Diagnostic::coded(
                "AU4001",
                "malformed runtime `json.Value.Object` payload in `json::into_object`",
            ))
        }
        None => optional_absent(json_into_member_type("Object")),
    })
}

pub fn host_json_is_valid(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "json::is_valid";
    host_expect_arity(name, &args, 1)?;
    Ok(Value::Bool(legacy_json_is_valid(&host_string_arg(
        &args, 0, name,
    )?)))
}

pub fn host_json_stringify_map(
    args: Vec<Value>,
    _program_args: Option<&[String]>,
) -> Result<Value> {
    let name = "json::stringify_map";
    host_expect_arity(name, &args, 1)?;
    let value = host_string_map_arg(&args, 0, name)?;
    Ok(match serde_json::to_string(&value) {
        Ok(text) => result_ok(Value::String(text.into())),
        Err(error) => result_err(Value::String(error.to_string().into())),
    })
}

pub fn host_json_parse_string_map(
    args: Vec<Value>,
    _program_args: Option<&[String]>,
) -> Result<Value> {
    let name = "json::parse_string_map";
    host_expect_arity(name, &args, 1)?;
    let text = host_string_arg(&args, 0, name)?;
    Ok(
        match serde_json::from_str::<BTreeMap<String, String>>(&text) {
            Ok(value) => result_ok(host_string_map_value(value)),
            Err(error) => result_err(Value::String(error.to_string().into())),
        },
    )
}

pub fn host_toml_is_valid(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "toml::is_valid";
    host_expect_arity(name, &args, 1)?;
    Ok(Value::Bool(
        toml::from_str::<toml::Value>(&host_string_arg(&args, 0, name)?).is_ok(),
    ))
}

pub fn host_toml_stringify_map(
    args: Vec<Value>,
    _program_args: Option<&[String]>,
) -> Result<Value> {
    let name = "toml::stringify_map";
    host_expect_arity(name, &args, 1)?;
    let value = host_string_map_arg(&args, 0, name)?;
    Ok(match toml::to_string(&value) {
        Ok(text) => result_ok(Value::String(text.into())),
        Err(error) => result_err(Value::String(error.to_string().into())),
    })
}

pub fn host_toml_parse_string_map(
    args: Vec<Value>,
    _program_args: Option<&[String]>,
) -> Result<Value> {
    let name = "toml::parse_string_map";
    host_expect_arity(name, &args, 1)?;
    let text = host_string_arg(&args, 0, name)?;
    Ok(match toml::from_str::<BTreeMap<String, String>>(&text) {
        Ok(value) => result_ok(host_string_map_value(value)),
        Err(error) => result_err(Value::String(error.to_string().into())),
    })
}

pub fn host_metrics_increment(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "metrics::increment";
    host_expect_arity(name, &args, 2)?;
    let metric = host_string_arg(&args, 0, name)?;
    let Some(Value::Int(value)) = args.get(1) else {
        return Err(Diagnostic::new(
            "`metrics.increment` expects `int64` for `value`",
        ));
    };
    let value = value
        .as_i128()
        .and_then(|value| i64::try_from(value).ok())
        .ok_or_else(|| Diagnostic::new("metric increment does not fit in `int64`"))?;
    let mut metrics = lock_mutex(HOST_METRICS.get_or_init(|| Mutex::new(BTreeMap::new())));
    let entry = metrics.entry(metric).or_insert(0);
    *entry = entry
        .checked_add(value)
        .ok_or_else(|| Diagnostic::new("metric value overflowed `int64`"))?;
    Ok(Value::Unit)
}

pub fn host_metrics_get(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "metrics::get";
    host_expect_arity(name, &args, 1)?;
    let metric = host_string_arg(&args, 0, name)?;
    let metrics = lock_mutex(HOST_METRICS.get_or_init(|| Mutex::new(BTreeMap::new())));
    Ok(Value::Int(IntegerValue::from_signed(i128::from(
        metrics.get(&metric).copied().unwrap_or(0),
    ))))
}

pub fn host_metrics_reset(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "metrics::reset";
    host_expect_arity(name, &args, 0)?;
    lock_mutex(HOST_METRICS.get_or_init(|| Mutex::new(BTreeMap::new()))).clear();
    Ok(Value::Unit)
}

fn host_log_record(name: &str, args: Vec<Value>) -> Result<Value> {
    host_expect_arity(name, &args, 2)?;
    let message = host_string_arg(&args, 0, name)?;
    let fields = host_string_map_arg(&args, 1, name)?;
    let record = serde_json::json!({
        "kind": if name == "trace::event" { "trace" } else { "log" },
        "level": name.split_once("::").map(|(_, value)| value).unwrap_or(name),
        "message": message,
        "fields": fields,
    });
    eprintln!("{record}");
    Ok(Value::Unit)
}

pub fn host_log_debug(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    host_log_record("log::debug", args)
}

pub fn host_log_info(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    host_log_record("log::info", args)
}

pub fn host_log_warn(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    host_log_record("log::warn", args)
}

pub fn host_log_error(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    host_log_record("log::error", args)
}

pub fn host_trace_event(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    host_log_record("trace::event", args)
}

/// One `mem` operation at a raw address.
///
/// # Safety
///
/// For any operation that takes an address, the caller must vouch that the
/// address passed in `args[0]` points to valid memory for the requested width
/// and access kind. Null and misaligned addresses are rejected with `AU4001`
/// before dereference.
unsafe fn host_mem(name: &str, args: Vec<Value>) -> Result<Value> {
    check_mem_address(name, &args)?;
    if let Some(value) = typed_memory::access(name, &args) {
        return value;
    }
    let operation = name.strip_prefix("mem::").unwrap_or(name);
    if let Some(op) = aura_core::atomic_order::AtomicOperation::of(operation) {
        return mem_atomic::execute(name, op, &args);
    }
    let (operation, width) = operation
        .rsplit_once("_uint")
        .expect("a `mem` operation names its width");
    let kind = match width {
        "8" => IntegerKind::Uint8,
        "16" => IntegerKind::Uint16,
        "32" => IntegerKind::Uint32,
        _ => IntegerKind::Uint64,
    };
    let word = |index: usize| -> Result<u64> {
        match args.get(index) {
            Some(Value::Int(value)) => value
                .as_i128()
                .and_then(|value| u64::try_from(value).ok())
                .ok_or_else(|| mem_argument_error(name)),
            _ => Err(mem_argument_error(name)),
        }
    };
    let result = |value: u64| {
        IntegerValue::from_typed_unsigned(u128::from(value), kind)
            .map(Value::Int)
            .ok_or_else(|| mem_argument_error(name))
    };
    let arity = match operation {
        "read" | "volatile_read" | "atomic_load" => 1,
        "atomic_compare_exchange" => 3,
        _ => 2,
    };
    host_expect_arity(name, &args, arity)?;
    let address = word(0)? as usize;
    // SAFETY: `check_mem_address` rejected null and misaligned addresses,
    // and the caller vouches that `address` points to valid memory for this
    // access; the `mem` module is available only to a package with
    // `allow_ffi`.
    unsafe {
        match (operation, kind) {
            ("read", IntegerKind::Uint8) => {
                result(u64::from((address as *const u8).read_unaligned()))
            }
            ("read", IntegerKind::Uint16) => {
                result(u64::from((address as *const u16).read_unaligned()))
            }
            ("read", IntegerKind::Uint32) => {
                result(u64::from((address as *const u32).read_unaligned()))
            }
            ("read", _) => result((address as *const u64).read_unaligned()),
            ("volatile_read", IntegerKind::Uint8) => {
                result(u64::from((address as *const u8).read_volatile()))
            }
            ("volatile_read", IntegerKind::Uint16) => {
                result(u64::from((address as *const u16).read_volatile()))
            }
            ("volatile_read", IntegerKind::Uint32) => {
                result(u64::from((address as *const u32).read_volatile()))
            }
            ("volatile_read", _) => result((address as *const u64).read_volatile()),
            ("write", IntegerKind::Uint8) => {
                (address as *mut u8).write_unaligned(word(1)? as u8);
                Ok(Value::Unit)
            }
            ("write", IntegerKind::Uint16) => {
                (address as *mut u16).write_unaligned(word(1)? as u16);
                Ok(Value::Unit)
            }
            ("write", IntegerKind::Uint32) => {
                (address as *mut u32).write_unaligned(word(1)? as u32);
                Ok(Value::Unit)
            }
            ("write", _) => {
                (address as *mut u64).write_unaligned(word(1)?);
                Ok(Value::Unit)
            }
            ("volatile_write", IntegerKind::Uint8) => {
                (address as *mut u8).write_volatile(word(1)? as u8);
                Ok(Value::Unit)
            }
            ("volatile_write", IntegerKind::Uint16) => {
                (address as *mut u16).write_volatile(word(1)? as u16);
                Ok(Value::Unit)
            }
            ("volatile_write", IntegerKind::Uint32) => {
                (address as *mut u32).write_volatile(word(1)? as u32);
                Ok(Value::Unit)
            }
            ("volatile_write", _) => {
                (address as *mut u64).write_volatile(word(1)?);
                Ok(Value::Unit)
            }
            _ => unreachable!("registered plain memory operation"),
        }
    }
}

/// The alignment the address of a `mem` access must have, or `None` for an
/// operation that takes no address to dereference.
fn mem_access_alignment(name: &str) -> Option<usize> {
    use aura_core::atomic_order::AtomicOperation;
    use std::mem::align_of;
    use std::sync::atomic::{AtomicU16, AtomicU32, AtomicU64, AtomicU8};
    let operation = name.strip_prefix("mem::")?;
    if let Some(op) = AtomicOperation::of(operation) {
        if op == AtomicOperation::Fence {
            return None;
        }
        return Some(
            match operation.rsplit_once("_uint").map(|(_, width)| width) {
                Some("8") => align_of::<AtomicU8>(),
                Some("16") => align_of::<AtomicU16>(),
                Some("32") => align_of::<AtomicU32>(),
                _ => align_of::<AtomicU64>(),
            },
        );
    }
    let (access, kind) = operation.rsplit_once('_')?;
    let volatile = match access {
        "read" | "write" => false,
        "volatile_read" | "volatile_write" => true,
        _ => return None,
    };
    let natural = match kind {
        "bool" | "int8" | "uint8" => align_of::<u8>(),
        "int16" | "uint16" => align_of::<u16>(),
        "int32" | "uint32" => align_of::<u32>(),
        "float32" => align_of::<f32>(),
        "int64" | "uint64" => align_of::<u64>(),
        "float64" => align_of::<f64>(),
        _ => return None,
    };
    Some(if volatile { natural } else { 1 })
}

/// Rejects a null or misaligned address before a `mem` access dereferences
/// it. Arguments of the wrong kind are left for the operation to report.
fn check_mem_address(name: &str, args: &[Value]) -> Result<()> {
    let Some(required_alignment) = mem_access_alignment(name) else {
        return Ok(());
    };
    let Some(Value::Int(raw_address)) = args.first() else {
        return Ok(());
    };
    let Some(raw_address) = raw_address
        .as_i128()
        .and_then(|value| u64::try_from(value).ok())
    else {
        return Ok(());
    };
    let address = usize::try_from(raw_address).map_err(|_| {
        Diagnostic::coded(
            "AU4001",
            format!("`{}` address is out of range", name.replace("::", ".")),
        )
    })?;
    if address == 0 {
        return Err(Diagnostic::coded(
            "AU4001",
            format!("`{}` cannot access a null address", name.replace("::", ".")),
        ));
    }
    if !address.is_multiple_of(required_alignment) {
        return Err(Diagnostic::coded(
            "AU4001",
            format!(
                "`{}` requires an address aligned to {} bytes",
                name.replace("::", "."),
                required_alignment
            ),
        ));
    }
    Ok(())
}

/// One allocation function of `mem` in a hosted program (ADR-0128): the
/// process allocator stands where a freestanding program has its
/// allocation hooks. The caller vouches for the addresses and sizes it
/// passes back, as C code does for `free`.
fn host_mem_heap(name: &str, args: Vec<Value>) -> Result<Value> {
    use std::alloc::{alloc, dealloc, realloc, Layout};
    let word = |index: usize| -> Result<u64> {
        match args.get(index) {
            Some(Value::Int(value)) => value
                .as_i128()
                .and_then(|value| u64::try_from(value).ok())
                .ok_or_else(|| mem_argument_error(name)),
            _ => Err(mem_argument_error(name)),
        }
    };
    let address = |pointer: *mut u8| {
        IntegerValue::from_typed_unsigned(pointer as usize as u128, IntegerKind::Uint64)
            .map(Value::Int)
            .ok_or_else(|| mem_argument_error(name))
    };
    // A request for no bytes still gets an address of its own.
    let layout = |size: u64, align: u64| {
        let size = usize::try_from(size).ok()?.max(1);
        Layout::from_size_align(size, usize::try_from(align).ok()?).ok()
    };
    match name {
        "mem::alloc" => {
            host_expect_arity(name, &args, 2)?;
            match layout(word(0)?, word(1)?) {
                // SAFETY: the layout has a size above zero.
                Some(layout) => address(unsafe { alloc(layout) }),
                None => address(std::ptr::null_mut()),
            }
        }
        "mem::free" => {
            host_expect_arity(name, &args, 3)?;
            let block = word(0)? as usize as *mut u8;
            if let (false, Some(layout)) = (block.is_null(), layout(word(1)?, word(2)?)) {
                // SAFETY: the program states that `mem.alloc` or
                // `mem.realloc` returned the address for this size and
                // alignment and that nothing freed it since.
                unsafe { dealloc(block, layout) };
            }
            Ok(Value::Unit)
        }
        "mem::realloc" => {
            host_expect_arity(name, &args, 4)?;
            let block = word(0)? as usize as *mut u8;
            let (old_size, align, new_size) = (word(1)?, word(2)?, word(3)?);
            let Some(new) = layout(new_size, align) else {
                return address(std::ptr::null_mut());
            };
            if block.is_null() {
                // SAFETY: the layout has a size above zero.
                return address(unsafe { alloc(new) });
            }
            match layout(old_size, align) {
                // SAFETY: the program states that the address holds a
                // live block of `old_size` bytes at this alignment, and
                // `new` checked the new size against the alignment.
                Some(old) => address(unsafe { realloc(block, old, new.size()) }),
                None => address(std::ptr::null_mut()),
            }
        }
        // The operating system gives a hosted program its memory.
        "mem::heap_add_region" => {
            host_expect_arity(name, &args, 2)?;
            word(0)?;
            word(1)?;
            Ok(Value::Unit)
        }
        _ => {
            host_expect_arity(name, &args, 0)?;
            address(std::ptr::null_mut())
        }
    }
}

fn mem_argument_error(name: &str) -> Diagnostic {
    Diagnostic::coded(
        "AU4001",
        format!("`{}` expects unsigned integers", name.replace("::", ".")),
    )
}

macro_rules! host_mem_functions {
    ($($function:ident => $name:literal;)*) => {
        $(
            /// # Safety
            ///
            /// Any address passed in `args` must be valid for the requested
            /// raw memory operation.
            pub unsafe fn $function(
                args: Vec<Value>,
                _program_args: Option<&[String]>,
            ) -> Result<Value> {
                unsafe { host_mem($name, args) }
            }
        )*
    };
}

host_mem_functions! {
    host_mem_read_bool => "mem::read_bool";
    host_mem_write_bool => "mem::write_bool";
    host_mem_volatile_read_bool => "mem::volatile_read_bool";
    host_mem_volatile_write_bool => "mem::volatile_write_bool";
    host_mem_read_int8 => "mem::read_int8";
    host_mem_write_int8 => "mem::write_int8";
    host_mem_volatile_read_int8 => "mem::volatile_read_int8";
    host_mem_volatile_write_int8 => "mem::volatile_write_int8";
    host_mem_read_int16 => "mem::read_int16";
    host_mem_write_int16 => "mem::write_int16";
    host_mem_volatile_read_int16 => "mem::volatile_read_int16";
    host_mem_volatile_write_int16 => "mem::volatile_write_int16";
    host_mem_read_int32 => "mem::read_int32";
    host_mem_write_int32 => "mem::write_int32";
    host_mem_volatile_read_int32 => "mem::volatile_read_int32";
    host_mem_volatile_write_int32 => "mem::volatile_write_int32";
    host_mem_read_int64 => "mem::read_int64";
    host_mem_write_int64 => "mem::write_int64";
    host_mem_volatile_read_int64 => "mem::volatile_read_int64";
    host_mem_volatile_write_int64 => "mem::volatile_write_int64";
    host_mem_read_float32 => "mem::read_float32";
    host_mem_write_float32 => "mem::write_float32";
    host_mem_volatile_read_float32 => "mem::volatile_read_float32";
    host_mem_volatile_write_float32 => "mem::volatile_write_float32";
    host_mem_read_float64 => "mem::read_float64";
    host_mem_write_float64 => "mem::write_float64";
    host_mem_volatile_read_float64 => "mem::volatile_read_float64";
    host_mem_volatile_write_float64 => "mem::volatile_write_float64";
    host_mem_read_uint8 => "mem::read_uint8";
    host_mem_read_uint16 => "mem::read_uint16";
    host_mem_read_uint32 => "mem::read_uint32";
    host_mem_read_uint64 => "mem::read_uint64";
    host_mem_write_uint8 => "mem::write_uint8";
    host_mem_write_uint16 => "mem::write_uint16";
    host_mem_write_uint32 => "mem::write_uint32";
    host_mem_write_uint64 => "mem::write_uint64";
    host_mem_volatile_read_uint8 => "mem::volatile_read_uint8";
    host_mem_volatile_read_uint16 => "mem::volatile_read_uint16";
    host_mem_volatile_read_uint32 => "mem::volatile_read_uint32";
    host_mem_volatile_read_uint64 => "mem::volatile_read_uint64";
    host_mem_volatile_write_uint8 => "mem::volatile_write_uint8";
    host_mem_volatile_write_uint16 => "mem::volatile_write_uint16";
    host_mem_volatile_write_uint32 => "mem::volatile_write_uint32";
    host_mem_volatile_write_uint64 => "mem::volatile_write_uint64";
    host_mem_atomic_load_uint8 => "mem::atomic_load_uint8";
    host_mem_atomic_load_uint16 => "mem::atomic_load_uint16";
    host_mem_atomic_load_uint32 => "mem::atomic_load_uint32";
    host_mem_atomic_load_uint64 => "mem::atomic_load_uint64";
    host_mem_atomic_store_uint8 => "mem::atomic_store_uint8";
    host_mem_atomic_store_uint16 => "mem::atomic_store_uint16";
    host_mem_atomic_store_uint32 => "mem::atomic_store_uint32";
    host_mem_atomic_store_uint64 => "mem::atomic_store_uint64";
    host_mem_atomic_swap_uint8 => "mem::atomic_swap_uint8";
    host_mem_atomic_swap_uint16 => "mem::atomic_swap_uint16";
    host_mem_atomic_swap_uint32 => "mem::atomic_swap_uint32";
    host_mem_atomic_swap_uint64 => "mem::atomic_swap_uint64";
    host_mem_atomic_add_uint8 => "mem::atomic_add_uint8";
    host_mem_atomic_add_uint16 => "mem::atomic_add_uint16";
    host_mem_atomic_add_uint32 => "mem::atomic_add_uint32";
    host_mem_atomic_add_uint64 => "mem::atomic_add_uint64";
    host_mem_atomic_compare_exchange_uint8 => "mem::atomic_compare_exchange_uint8";
    host_mem_atomic_compare_exchange_uint16 => "mem::atomic_compare_exchange_uint16";
    host_mem_atomic_compare_exchange_uint32 => "mem::atomic_compare_exchange_uint32";
    host_mem_atomic_compare_exchange_uint64 => "mem::atomic_compare_exchange_uint64";
    host_mem_pointer_offset => "mem::__pointer_offset";
    host_mem_fence => "mem::fence";
}

macro_rules! host_mem_heap_functions {
    ($($function:ident => $name:literal;)*) => {
        $(
            /// # Safety
            ///
            /// An address passed back to the allocator must be one it returned
            /// for the same size and alignment, not freed since.
            pub unsafe fn $function(
                args: Vec<Value>,
                _program_args: Option<&[String]>,
            ) -> Result<Value> {
                host_mem_heap($name, args)
            }
        )*
    };
}

host_mem_heap_functions! {
    host_mem_alloc => "mem::alloc";
    host_mem_free => "mem::free";
    host_mem_realloc => "mem::realloc";
    host_mem_heap_add_region => "mem::heap_add_region";
    host_mem_heap_free_bytes => "mem::heap_free_bytes";
}

/// The unsafe raw-memory function for a `mem::*` host builtin, or `None` for
/// any other name.
pub fn unsafe_mem_builtin_function(name: &str) -> Option<UnsafeHostBuiltinFn> {
    let function: UnsafeHostBuiltinFn = match name {
        "mem::read_bool" => host_mem_read_bool,
        "mem::write_bool" => host_mem_write_bool,
        "mem::volatile_read_bool" => host_mem_volatile_read_bool,
        "mem::volatile_write_bool" => host_mem_volatile_write_bool,
        "mem::read_int8" => host_mem_read_int8,
        "mem::write_int8" => host_mem_write_int8,
        "mem::volatile_read_int8" => host_mem_volatile_read_int8,
        "mem::volatile_write_int8" => host_mem_volatile_write_int8,
        "mem::read_int16" => host_mem_read_int16,
        "mem::write_int16" => host_mem_write_int16,
        "mem::volatile_read_int16" => host_mem_volatile_read_int16,
        "mem::volatile_write_int16" => host_mem_volatile_write_int16,
        "mem::read_int32" => host_mem_read_int32,
        "mem::write_int32" => host_mem_write_int32,
        "mem::volatile_read_int32" => host_mem_volatile_read_int32,
        "mem::volatile_write_int32" => host_mem_volatile_write_int32,
        "mem::read_int64" => host_mem_read_int64,
        "mem::write_int64" => host_mem_write_int64,
        "mem::volatile_read_int64" => host_mem_volatile_read_int64,
        "mem::volatile_write_int64" => host_mem_volatile_write_int64,
        "mem::read_float32" => host_mem_read_float32,
        "mem::write_float32" => host_mem_write_float32,
        "mem::volatile_read_float32" => host_mem_volatile_read_float32,
        "mem::volatile_write_float32" => host_mem_volatile_write_float32,
        "mem::read_float64" => host_mem_read_float64,
        "mem::write_float64" => host_mem_write_float64,
        "mem::volatile_read_float64" => host_mem_volatile_read_float64,
        "mem::volatile_write_float64" => host_mem_volatile_write_float64,
        "mem::read_uint8" => host_mem_read_uint8,
        "mem::read_uint16" => host_mem_read_uint16,
        "mem::read_uint32" => host_mem_read_uint32,
        "mem::read_uint64" => host_mem_read_uint64,
        "mem::write_uint8" => host_mem_write_uint8,
        "mem::write_uint16" => host_mem_write_uint16,
        "mem::write_uint32" => host_mem_write_uint32,
        "mem::write_uint64" => host_mem_write_uint64,
        "mem::volatile_read_uint8" => host_mem_volatile_read_uint8,
        "mem::volatile_read_uint16" => host_mem_volatile_read_uint16,
        "mem::volatile_read_uint32" => host_mem_volatile_read_uint32,
        "mem::volatile_read_uint64" => host_mem_volatile_read_uint64,
        "mem::volatile_write_uint8" => host_mem_volatile_write_uint8,
        "mem::volatile_write_uint16" => host_mem_volatile_write_uint16,
        "mem::volatile_write_uint32" => host_mem_volatile_write_uint32,
        "mem::volatile_write_uint64" => host_mem_volatile_write_uint64,
        "mem::atomic_load_uint8" => host_mem_atomic_load_uint8,
        "mem::atomic_load_uint16" => host_mem_atomic_load_uint16,
        "mem::atomic_load_uint32" => host_mem_atomic_load_uint32,
        "mem::atomic_load_uint64" => host_mem_atomic_load_uint64,
        "mem::atomic_store_uint8" => host_mem_atomic_store_uint8,
        "mem::atomic_store_uint16" => host_mem_atomic_store_uint16,
        "mem::atomic_store_uint32" => host_mem_atomic_store_uint32,
        "mem::atomic_store_uint64" => host_mem_atomic_store_uint64,
        "mem::atomic_swap_uint8" => host_mem_atomic_swap_uint8,
        "mem::atomic_swap_uint16" => host_mem_atomic_swap_uint16,
        "mem::atomic_swap_uint32" => host_mem_atomic_swap_uint32,
        "mem::atomic_swap_uint64" => host_mem_atomic_swap_uint64,
        "mem::atomic_add_uint8" => host_mem_atomic_add_uint8,
        "mem::atomic_add_uint16" => host_mem_atomic_add_uint16,
        "mem::atomic_add_uint32" => host_mem_atomic_add_uint32,
        "mem::atomic_add_uint64" => host_mem_atomic_add_uint64,
        "mem::atomic_compare_exchange_uint8" => host_mem_atomic_compare_exchange_uint8,
        "mem::atomic_compare_exchange_uint16" => host_mem_atomic_compare_exchange_uint16,
        "mem::atomic_compare_exchange_uint32" => host_mem_atomic_compare_exchange_uint32,
        "mem::atomic_compare_exchange_uint64" => host_mem_atomic_compare_exchange_uint64,
        "mem::__pointer_offset" => host_mem_pointer_offset,
        "mem::fence" => host_mem_fence,
        "mem::alloc" => host_mem_alloc,
        "mem::free" => host_mem_free,
        "mem::realloc" => host_mem_realloc,
        "mem::heap_add_region" => host_mem_heap_add_region,
        "mem::heap_free_bytes" => host_mem_heap_free_bytes,
        _ => return None,
    };
    Some(function)
}

/// The owned-argument function for a safe host builtin, or `None` for a name
/// the safe table does not hold.
pub fn host_builtin_function(name: &str) -> Option<HostBuiltinFn> {
    let function: HostBuiltinFn = match name {
        test_coverage::HIT_NAME => test_coverage::hit,
        "collections::__aura_new" => ordered_collections::new,
        "collections::__aura_len" => ordered_collections::len,
        "collections::__aura_supported" => ordered_collections::supported,
        "collections::__aura_deque_push" => ordered_collections::deque_push,
        "collections::__aura_deque_pop" => ordered_collections::deque_pop,
        "collections::__aura_deque_get" => ordered_collections::deque_get,
        "collections::__aura_heap_from" => ordered_collections::heap_from,
        "collections::__aura_heap_push" => ordered_collections::heap_push,
        "collections::__aura_heap_take" => ordered_collections::heap_take,
        "collections::__aura_heap_peek" => ordered_collections::heap_peek,
        "collections::__aura_map_put" => ordered_collections::map_put,
        "collections::__aura_map_get" => ordered_collections::map_get,
        "collections::__aura_map_has" => ordered_collections::map_has,
        "collections::__aura_map_take" => ordered_collections::map_take,
        "collections::__aura_map_edge" => ordered_collections::map_edge,
        "collections::__aura_map_bound" => ordered_collections::map_bound,
        "collections::__aura_map_range" => ordered_collections::map_range,
        "collections::__aura_map_drain" => ordered_collections::map_drain,
        "math::floor" => host_math_floor,
        "math::ceil" => host_math_ceil,
        "math::trunc" => host_math_trunc,
        "math::pow" => host_math_pow,
        "math::exp" => host_math_exp,
        "math::log" => host_math_log,
        "math::log2" => host_math_log2,
        "math::log10" => host_math_log10,
        "math::sin" => host_math_sin,
        "math::cos" => host_math_cos,
        "math::tan" => host_math_tan,
        "math::sqrt" => host_math_sqrt,
        "math::cbrt" => host_math_cbrt,
        "math::asin" => host_math_asin,
        "math::acos" => host_math_acos,
        "math::atan" => host_math_atan,
        "math::sinh" => host_math_sinh,
        "math::cosh" => host_math_cosh,
        "math::tanh" => host_math_tanh,
        "math::asinh" => host_math_asinh,
        "math::acosh" => host_math_acosh,
        "math::atanh" => host_math_atanh,
        "math::expm1" => host_math_expm1,
        "math::log1p" => host_math_log1p,
        "math::degrees" => host_math_degrees,
        "math::radians" => host_math_radians,
        "math::atan2" => host_math_atan2,
        "math::hypot" => host_math_hypot,
        "math::copysign" => host_math_copysign,
        "math::is_nan" => host_math_is_nan,
        "math::is_inf" => host_math_is_inf,
        "math::is_finite" => host_math_is_finite,
        "math::gcd" => host_math_gcd,
        "math::lcm" => host_math_lcm,
        "math::isqrt" => host_math_isqrt,
        "math::factorial" => host_math_factorial,
        "math::comb" => host_math_comb,
        "math::perm" => host_math_perm,
        "control::__retry_validate" => host_control_retry_validate,
        "control::__retry_next_backoff" => host_control_retry_next_backoff,
        "control::__retry_cancel_if_requested" => host_control_retry_cancel_if_requested,
        "sys::args" => host_sys_args,
        "sys::env" => host_sys_env,
        "sys::current_dir" => host_sys_current_dir,
        "sys::unix_time_ms" => host_sys_unix_time_ms,
        "sys::monotonic_time_ms" => host_sys_monotonic_time_ms,
        "path::join" => host_path_join,
        "path::parent" => host_path_parent,
        "path::file_name" => host_path_file_name,
        "path::extension" => host_path_extension,
        "path::is_absolute" => host_path_is_absolute,
        "json::parse" => host_json_parse,
        "json::dumps" => host_json_dumps,
        "json::is_null" => host_json_is_null,
        "json::as_bool" => host_json_as_bool,
        "json::as_int" => host_json_as_int,
        "json::as_float" => host_json_as_float,
        "json::into_string" => host_json_into_string,
        "json::into_array" => host_json_into_array,
        "json::into_object" => host_json_into_object,
        "json::is_valid" => host_json_is_valid,
        "json::stringify_map" => host_json_stringify_map,
        "json::parse_string_map" => host_json_parse_string_map,
        "toml::is_valid" => host_toml_is_valid,
        "toml::stringify_map" => host_toml_stringify_map,
        "toml::parse_string_map" => host_toml_parse_string_map,
        "metrics::increment" => host_metrics_increment,
        "metrics::get" => host_metrics_get,
        "metrics::reset" => host_metrics_reset,
        "log::debug" => host_log_debug,
        "log::info" => host_log_info,
        "log::warn" => host_log_warn,
        "log::error" => host_log_error,
        "trace::event" => host_trace_event,
        "bytes::hmac_sha256" => host_bytes_hmac_sha256,
        "bytes::encode" => host_bytes_encode,
        "bytes::decode" => host_bytes_decode,
        "bytes::constant_time_eq" => host_bytes_constant_time_eq,
        "crypto::sha224" => crypto_host::sha224,
        "crypto::sha256" => crypto_host::sha256,
        "crypto::sha384" => crypto_host::sha384,
        "crypto::sha512" => crypto_host::sha512,
        "crypto::sha3_256" => crypto_host::sha3_256,
        "crypto::sha3_512" => crypto_host::sha3_512,
        "crypto::hmac_sha224" => crypto_host::hmac_sha224,
        "crypto::hmac_sha256" => crypto_host::hmac_sha256,
        "crypto::hmac_sha384" => crypto_host::hmac_sha384,
        "crypto::hmac_sha512" => crypto_host::hmac_sha512,
        "crypto::hmac_sha3_256" => crypto_host::hmac_sha3_256,
        "crypto::hmac_sha3_512" => crypto_host::hmac_sha3_512,
        "crypto::blake3" => crypto_host::blake3,
        "crypto::secure_bytes" => crypto_host::secure_bytes,
        "crypto::constant_time_eq" => host_bytes_constant_time_eq,
        "crypto::argon2id" => crypto_host::argon2id,
        "crypto::pbkdf2_sha256" => crypto_host::pbkdf2_sha256,
        "crypto::hkdf_sha256" => crypto_host::hkdf_sha256,
        "crypto::__aura_aes256_gcm_encrypt" => crypto_host::aes256_gcm_encrypt,
        "crypto::__aura_aes256_gcm_decrypt" => crypto_host::aes256_gcm_decrypt,
        "crypto::__aura_chacha20_poly1305_encrypt" => crypto_host::chacha20_poly1305_encrypt,
        "crypto::__aura_chacha20_poly1305_decrypt" => crypto_host::chacha20_poly1305_decrypt,
        "crypto::__aura_ed25519_public_key" => crypto_host::ed25519_public_key,
        "crypto::__aura_ed25519_sign" => crypto_host::ed25519_sign,
        "crypto::__aura_ed25519_verify" => crypto_host::ed25519_verify,
        "gzip::compress" => host_gzip_compress,
        "gzip::decompress" => host_gzip_decompress,
        "regex::__aura_compile" => regex_host::host_regex_compile,
        "regex::__aura_pattern" => regex_host::host_regex_pattern,
        "regex::__aura_escape" => regex_host::host_regex_escape,
        other => {
            return regex_host::regex_host_function(other)
                .or_else(|| time_host::time_host_function(other))
                .or_else(|| http_client::http_host_function(other))
                .or_else(|| tensor_host::tensor_host_function(other))
                .or_else(|| sync_host::sync_host_function(other))
                .or_else(|| image_host::image_host_function(other))
                .or_else(|| crate::numbers_host::numbers_host_function(other))
                .or_else(|| crate::tz_host::tz_host_function(other))
                .or_else(|| crate::fs_host::fs_host_function(other))
                .or_else(|| crate::sqlite_host::sqlite_host_function(other))
                .or_else(|| crate::archive_host::archive_host_function(other))
                .or_else(|| crate::format_imports::host_function(other))
        }
    };
    Some(function)
}

/// The bytes of a `list[uint8]` argument, borrowed when the list keeps
/// them unboxed.
pub(crate) fn host_bytes_arg<'a>(
    args: &'a [Value],
    index: usize,
    call: &str,
) -> Result<Cow<'a, [u8]>> {
    host_byte_slice(&args[index], &call.replace("::", "."))
}

fn host_byte_slice<'a>(value: &'a Value, call: &str) -> Result<Cow<'a, [u8]>> {
    let elements = runtime_uint8_elements(value, call)?;
    match elements.as_uint8() {
        Some(bytes) => Ok(Cow::Borrowed(bytes)),
        None => host_bytes_from_runtime_elements(elements).map(Cow::Owned),
    }
}

/// An `int64` argument of a host builtin.
fn host_int64_arg(args: &[Value], index: usize, call: &str) -> Result<i64> {
    match &args[index] {
        Value::Int(value) => value.as_i128().and_then(|value| i64::try_from(value).ok()),
        _ => None,
    }
    .ok_or_else(|| {
        Diagnostic::coded(
            "AU4001",
            format!(
                "`{}` expects argument {} to be `int64`",
                call.replace("::", "."),
                index + 1
            ),
        )
    })
}

pub fn host_bytes_hmac_sha256(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "bytes::hmac_sha256";
    host_expect_arity(name, &args, 2)?;
    let key = host_bytes_arg(&args, 0, name)?;
    let message = host_bytes_arg(&args, 1, name)?;
    bytes_resource_only(bytes_codec::hmac_sha256(&key, &message), name)
        .and_then(|digest| runtime_bytes_from_host(&digest))
}

pub fn host_bytes_constant_time_eq(
    args: Vec<Value>,
    _program_args: Option<&[String]>,
) -> Result<Value> {
    let name = "bytes::constant_time_eq";
    host_expect_arity(name, &args, 2)?;
    let left = host_bytes_arg(&args, 0, name)?;
    let right = host_bytes_arg(&args, 1, name)?;
    Ok(Value::Bool(bytes_codec::constant_time_eq(&left, &right)))
}

/// A byte list value that takes `bytes` without copying them.
fn host_bytes_value(bytes: Vec<u8>, call: &str) -> Result<Value> {
    if bytes.len() > bytes_codec::MAX_CODEC_OUTPUT_LEN {
        return Err(Diagnostic::coded(
            "AU4005",
            format!(
                "`{}` result exceeds the maintained {}-byte limit",
                call.replace("::", "."),
                bytes_codec::MAX_CODEC_OUTPUT_LEN
            ),
        ));
    }
    Ok(Value::Vec(VecValue {
        element_type: SharedType::named("uint8"),
        elements: ListElements::from_uint8(bytes),
        str_view: Default::default(),
    }))
}

pub fn host_gzip_compress(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "gzip::compress";
    host_expect_arity(name, &args, 2)?;
    let data = host_bytes_arg(&args, 0, name)?;
    let level = host_int64_arg(&args, 1, name)?;
    let Some(level) = u32::try_from(level).ok().filter(|level| *level <= 9) else {
        return Err(Diagnostic::coded(
            "AU4001",
            format!("`gzip.compress` requires a level from 0 to 9, found `{level}`"),
        ));
    };
    // The deflate bound covers stored blocks and the gzip framing.
    let input_len = data.len() as u64;
    crate::builtin_limit::check(input_len + input_len.div_ceil(16_384) * 5 + 32)?;
    let packed = crate::gzip_codec::gzip_compress(&data, level)
        .map_err(|error| Diagnostic::coded("AU4005", format!("`gzip.compress` failed: {error}")))?;
    host_bytes_value(packed, name)
}

pub fn host_gzip_decompress(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    use crate::gzip_codec::GzipError;
    let name = "gzip::decompress";
    host_expect_arity(name, &args, 2)?;
    let data = host_bytes_arg(&args, 0, name)?;
    let max_bytes = host_int64_arg(&args, 1, name)?;
    let Some(limit) = usize::try_from(max_bytes)
        .ok()
        .filter(|limit| *limit <= bytes_codec::MAX_CODEC_OUTPUT_LEN)
    else {
        return Err(Diagnostic::coded(
            "AU4001",
            format!(
                "`gzip.decompress` requires a byte limit from 0 to {}, found `{max_bytes}`",
                bytes_codec::MAX_CODEC_OUTPUT_LEN
            ),
        ));
    };
    let available = crate::builtin_limit::allowance()
        .unwrap_or(limit)
        .min(limit);
    let error = match crate::gzip_codec::gzip_decompress(&data, available) {
        Ok(bytes) => return host_bytes_value(bytes, name).map(result_ok),
        Err(GzipError::OutputTooLarge { .. }) if available < limit => {
            return Err(crate::builtin_limit::exhausted());
        }
        Err(error) => error,
    };
    let (variant_name, payload) = match error {
        GzipError::InvalidData(message) => ("InvalidData", Value::string(message)),
        GzipError::OutputTooLarge { .. } => (
            "OutputTooLarge",
            Value::Int(IntegerValue::from_i64(max_bytes)),
        ),
    };
    Ok(result_err(Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("gzip.Error"),
        variant_name: RuntimeName::from_static(variant_name),
        payloads: vec![payload].into(),
    })))
}

/// The `bytes.EncodingError` value for a failed conversion.
fn encoding_error_value(variant: &'static str, payload: Value) -> Value {
    result_err(Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("bytes.EncodingError"),
        variant_name: RuntimeName::from_static(variant),
        payloads: vec![payload].into(),
    }))
}

/// The `encoding` argument of `bytes.encode` and `bytes.decode`, or the
/// `Unknown` error result for a name no encoding has.
fn host_encoding_arg(
    args: &[Value],
    call: &str,
) -> Result<std::result::Result<crate::text_encodings::Encoding, Value>> {
    let name = host_string_value_ref(&args[1], 1, call)?;
    Ok(crate::text_encodings::Encoding::from_name(name)
        .ok_or_else(|| encoding_error_value("Unknown", Value::string(name.to_string()))))
}

fn encoding_error_index(index: usize) -> Value {
    Value::Int(IntegerValue::from_i64(index as i64))
}

pub fn host_bytes_encode(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "bytes::encode";
    host_expect_arity(name, &args, 2)?;
    let text = host_string_value_ref(&args[0], 0, "bytes.encode")?;
    let encoding = match host_encoding_arg(&args, "bytes.encode")? {
        Ok(encoding) => encoding,
        Err(unknown) => return Ok(unknown),
    };
    encode_text_result(text, encoding)
}

fn encode_text_result(text: &str, encoding: crate::text_encodings::Encoding) -> Result<Value> {
    use crate::text_encodings::{encode, EncodingError};
    match encode(text, encoding) {
        Ok(bytes) => host_bytes_value(bytes, "bytes.encode").map(result_ok),
        Err(EncodingError::Unencodable { index } | EncodingError::Invalid { index }) => Ok(
            encoding_error_value("Unencodable", encoding_error_index(index)),
        ),
        Err(EncodingError::TooLarge) => Err(encoding_too_large("bytes.encode")),
    }
}

pub fn host_bytes_decode(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "bytes::decode";
    host_expect_arity(name, &args, 2)?;
    let bytes = host_byte_slice(&args[0], "bytes.decode")?;
    let encoding = match host_encoding_arg(&args, "bytes.decode")? {
        Ok(encoding) => encoding,
        Err(unknown) => return Ok(unknown),
    };
    decode_text_result(&bytes, encoding)
}

fn decode_text_result(bytes: &[u8], encoding: crate::text_encodings::Encoding) -> Result<Value> {
    use crate::text_encodings::{decode, EncodingError};
    match decode(bytes, encoding) {
        Ok(text) => Ok(result_ok(Value::string(text))),
        Err(EncodingError::Invalid { index } | EncodingError::Unencodable { index }) => {
            Ok(encoding_error_value("Invalid", encoding_error_index(index)))
        }
        Err(EncodingError::TooLarge) => Err(encoding_too_large("bytes.decode")),
    }
}

fn encoding_too_large(name: &str) -> Diagnostic {
    Diagnostic::coded(
        "AU4005",
        format!("`{name}` result exceeds the runtime's size limit or the memory left"),
    )
}

/// Converts one borrowed value when native code has resolved the encoding name.
pub(crate) fn text_codec(
    value: &Value,
    encoding: crate::text_encodings::Encoding,
    decode: bool,
) -> Result<Value> {
    if decode {
        decode_text_result(&host_byte_slice(value, "bytes.decode")?, encoding)
    } else {
        encode_text_result(host_string_value_ref(value, 0, "bytes.encode")?, encoding)
    }
}

pub fn host_bytes_hex_encode_ref(value: &Value) -> Result<Value> {
    let name = "bytes::hex_encode";
    preflight_runtime_bytes_encoder(value, name, bytes_codec::hex_encoded_len)
        .and_then(host_bytes_from_runtime_elements)
        .and_then(|bytes| {
            bytes_resource_only(bytes_codec::hex_encode(&bytes), name).map(Value::string)
        })
}

pub fn host_bytes_hex_decode_ref(value: &Value) -> Result<Value> {
    let text = host_string_value_ref(value, 0, "bytes::hex_decode")?;
    match bytes_codec::hex_decode(text) {
        Ok(bytes) => {
            runtime_bytes_from_host(&bytes).and_then(|value| bytes_runtime_result("Ok", value))
        }
        Err(error) => bytes_codec_error_to_result(error),
    }
}

pub fn host_bytes_base64_encode_ref(value: &Value) -> Result<Value> {
    let name = "bytes::base64_encode";
    preflight_runtime_bytes_encoder(value, name, bytes_codec::base64_encoded_len)
        .and_then(host_bytes_from_runtime_elements)
        .and_then(|bytes| {
            bytes_resource_only(bytes_codec::base64_encode(&bytes), name).map(Value::string)
        })
}

pub fn host_bytes_base64_decode_ref(value: &Value) -> Result<Value> {
    let text = host_string_value_ref(value, 0, "bytes::base64_decode")?;
    match bytes_codec::base64_decode(text) {
        Ok(bytes) => {
            runtime_bytes_from_host(&bytes).and_then(|value| bytes_runtime_result("Ok", value))
        }
        Err(error) => bytes_codec_error_to_result(error),
    }
}

pub fn host_bytes_sha256_ref(value: &Value) -> Result<Value> {
    let name = "bytes::sha256";
    host_bytes_from_runtime(value, name).and_then(|bytes| {
        bytes_resource_only(bytes_codec::sha256_bytes(&bytes), name)
            .and_then(|digest| runtime_bytes_from_host(&digest))
    })
}

pub fn host_bytes_sha256_string_ref(value: &Value) -> Result<Value> {
    let name = "bytes::sha256_string";
    let text = host_string_value_ref(value, 0, name)?;
    bytes_resource_only(bytes_codec::sha256_string(text), name)
        .and_then(|digest| runtime_bytes_from_host(&digest))
}

pub fn host_str_to_bytes_ref(value: &Value) -> Result<Value> {
    evaluate_string_to_bytes_host_ref(host_string_value_ref(value, 0, "str.to_bytes")?)
}

pub fn host_str_from_bytes_ref(value: &Value) -> Result<Value> {
    let name = "str.from_bytes";
    let elements = runtime_uint8_elements(value, name)?;
    let error_index = match elements.as_uint8() {
        Some(bytes) => runtime_utf8_error_index(bytes.iter().copied()),
        None => runtime_utf8_error_index(
            elements
                .iter()
                .map(|value| exact_runtime_uint8(&value).expect("runtime bytes were validated")),
        ),
    };
    if let Some(index) = error_index {
        return bytes_codec_error_to_result(BytesCodecError::Data(BytesDataError::InvalidUtf8 {
            index,
        }));
    }
    let bytes = host_bytes_from_runtime_elements(elements)?;
    match bytes_codec::string_from_bytes(&bytes) {
        Ok(text) => bytes_runtime_result("Ok", Value::String(text.into())),
        Err(error) => bytes_codec_error_to_result(error),
    }
}

#[cfg(test)]
#[path = "host_builtins_mem_tests.rs"]
mod mem_tests;

#[cfg(test)]
#[path = "host_builtins_math_tests.rs"]
mod math_tests;

#[path = "host_mem_atomic.rs"]
mod mem_atomic;
