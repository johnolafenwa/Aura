//! Direct calls for generated code that runs a generator body on a stack
//! of its own (ADR-0405).
//!
//! The host functions behind `iter.Generator[T]` take their arguments in a
//! buffer of boxes and return a box. These do the same work with the handle
//! as one word, and pass an item that is an `int64`, a `float64` or a
//! `bool` as its bits. The word kinds are shared with the code generator:
//! 0 for `int64`, 1 for `bool`, 2 for `float64`.

use super::*;

/// Runs `action` on the generator `handle` holds.
fn with_generator<T>(handle: *mut OpaqueValue, action: impl FnOnce(&GeneratorValue) -> T) -> T {
    // SAFETY: generated code passes a live box.
    unsafe {
        with_unlisted_value(handle, |value| match value {
            Value::Generator(generator) => action(generator),
            other => runtime_error(format!(
                "a generator operation expected a generator, found `{}`",
                value_type_name(other)
            )),
        })
    }
}

/// The item the last resume made ready.
fn ready_item(handle: *mut OpaqueValue) -> Value {
    with_generator(handle, GeneratorValue::take_item)
        .unwrap_or_else(|error| runtime_diagnostic_error(error))
}

/// Runs the body to its next `yield`. Returns 1 when an item is ready and 0
/// when the generator ended.
#[cfg_attr(not(coverage), no_mangle)]
pub extern "C-unwind" fn aura_direct_generator_resume(handle: *mut OpaqueValue) -> i64 {
    task_runtime_boundary(|| {
        // The clone keeps the generator while its body runs, whatever the
        // body does to the handle.
        let generator = with_generator(handle, GeneratorValue::clone);
        let resumed = generator.resume();
        drop(generator);
        match resumed {
            Ok(more) => i64::from(more),
            Err(error) => runtime_diagnostic_error(error),
        }
    })
}

/// The item [`aura_direct_generator_resume`] made ready, in a box.
#[cfg_attr(not(coverage), no_mangle)]
pub extern "C-unwind" fn aura_direct_generator_take(handle: *mut OpaqueValue) -> *mut OpaqueValue {
    task_runtime_boundary(|| boxed_value(ready_item(handle)))
}

/// The item [`aura_direct_generator_resume`] made ready, as the bits of a
/// value of `kind`.
#[cfg_attr(not(coverage), no_mangle)]
pub extern "C-unwind" fn aura_direct_generator_take_word(
    handle: *mut OpaqueValue,
    kind: i64,
) -> i64 {
    task_runtime_boundary(|| {
        let item = ready_item(handle);
        match (kind, &item) {
            (0, item) => unbox_int64_of(item),
            (1, Value::Bool(flag)) => i64::from(*flag),
            (2, item) => unbox_f64_of(item).to_bits() as i64,
            (_, other) => runtime_error(format!(
                "a generator of `bool` yielded `{}`",
                value_type_name(other)
            )),
        }
    })
}

/// Suspends the running body with the value of `kind` whose bits are
/// `word`. Returns 1 when the body goes on and 0 when it is being closed.
#[cfg_attr(not(coverage), no_mangle)]
pub extern "C-unwind" fn aura_direct_generator_yield_word(word: i64, kind: i64) -> i64 {
    task_runtime_boundary(|| {
        let item = match kind {
            1 => Value::Bool(word != 0),
            2 => Value::Float(f64::from_bits(word as u64)),
            _ => Value::Int(IntegerValue::from_i64(word)),
        };
        match generator_yield(item) {
            Ok(more) => i64::from(more),
            Err(error) => runtime_diagnostic_error(error),
        }
    })
}
