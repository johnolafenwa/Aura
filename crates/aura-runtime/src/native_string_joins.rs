//! A private list with one final literal join needs only the bytes of
//! the result. State zero means no parts, even if the first part is
//! empty. A failed size check is observed at the original join. A return
//! before that point discards the builder and the pending failure.

use super::*;
use crate::text::Text;

const TOO_LONG: i64 = -1;
const ALLOCATION_FAILED: i64 = -2;

fn append(
    output: &mut Text,
    status: i64,
    separator: &[u8],
    part_len: usize,
    write: impl FnOnce(&mut Text),
) -> i64 {
    if status < 0 {
        return status;
    }
    let separator = if status == 0 { &[] } else { separator };
    let Some(extra) = separator
        .len()
        .checked_add(part_len)
        .filter(|&n| n <= crate::runtime_value::MAX_STRING_BYTES.saturating_sub(output.len()))
    else {
        return TOO_LONG;
    };
    if output.try_reserve(extra).is_err() {
        return ALLOCATION_FAILED;
    }
    write_part(output, separator);
    write(output);
    1
}

#[inline]
fn write_part(output: &mut Text, bytes: &[u8]) {
    if !bytes.is_empty() {
        let (word, ascii) = literal_part(bytes);
        let fits = output.push_within_capacity(word, ascii);
        debug_assert!(fits, "reserved both parts");
    }
}

fn fail(status: i64) -> ! {
    let error = if status == TOO_LONG {
        crate::text_methods::reserved_string(None).unwrap_err()
    } else {
        Diagnostic::coded("AU4005", "string allocation failed")
    };
    runtime_diagnostic_error(error)
}

/// Append the next part to a private string builder. The two inputs are
/// already evaluated UTF-8 views, disjoint from the builder.
#[cfg_attr(not(coverage), no_mangle)]
pub extern "C-unwind" fn aura_direct_join_push(
    builder: *mut OpaqueValue,
    status: i64,
    separator: *const u8,
    separator_len: usize,
    part: *const u8,
    part_len: usize,
) -> i64 {
    if status < 0 {
        return status;
    }
    task_runtime_boundary(|| {
        // SAFETY: as for the format helpers, the caller holds the
        // private builder. Only this operation may access it.
        let header = unsafe { &*builder };
        debug_assert!(header.shared_lock().is_none());
        let Value::String(output) = (unsafe { &mut *header.value.get() }) else {
            runtime_error("expected a private string builder")
        };
        // SAFETY: the caller keeps both views available until this call returns.
        let separator = unsafe { view(separator, separator_len) };
        let part = unsafe { view(part, part_len) };
        let status = append(output, status, separator, part.len(), |out| {
            write_part(out, part)
        });
        // SAFETY: the builder is private. Reserving may move its bytes.
        unsafe { refresh_text_view(header, output) };
        status
    })
}

/// Consume the private builder at the join and return its string box.
#[cfg_attr(not(coverage), no_mangle)]
pub extern "C-unwind" fn aura_direct_join_finish(
    builder: *mut OpaqueValue,
    status: i64,
) -> *mut OpaqueValue {
    if status >= 0 {
        return builder;
    }
    task_runtime_boundary(|| {
        // SAFETY: the caller hands over the sole reference.
        unsafe { release_direct_value(builder) };
        fail(status)
    })
}

/// A nonempty view must remain live and unchanged while borrowed.
unsafe fn view<'a>(ptr: *const u8, len: usize) -> &'a [u8] {
    if len == 0 {
        &[]
    } else {
        unsafe { slice::from_raw_parts(ptr, len) }
    }
}

/// Across calls the result, separator and pending error travel together
/// in one private box. Ordinary frame cleanup owns it on early exits.
#[cfg_attr(not(coverage), no_mangle)]
pub extern "C-unwind" fn aura_direct_join_buffer_begin(
    separator: *const u8,
    len: usize,
) -> *mut OpaqueValue {
    task_runtime_boundary(|| {
        boxed_value(Value::Tuple(TupleValue {
            element_types: vec![Type::named("str"), Type::named("str"), Type::named("int64")]
                .into(),
            elements: vec![
                Value::String(Text::default()),
                Value::String(literal_text(separator, len)),
                Value::Int(IntegerValue::from_i64(0)),
            ],
        }))
    })
}

/// An append-only helper can also receive a normal list from other
/// callers. Preserve ownership of moved boxes and copy borrowed parts
/// before changing such a list, since it can contain the original.
#[cfg_attr(not(coverage), no_mangle)]
pub extern "C-unwind" fn aura_direct_join_buffer_push(
    builder: *mut OpaqueValue,
    owned: *mut OpaqueValue,
    part: *const u8,
    len: usize,
) {
    // SAFETY: the caller holds the list or private builder. Checking its
    // kind does not borrow a potentially aliased list for writing.
    if !matches!(
        unsafe { confined_unlisted_value(builder) },
        Some(Value::Tuple(_))
    ) {
        if owned.is_null() {
            aura_direct_vec_push_str_view(builder, part, len);
        } else {
            aura_direct_vec_push_in_place(builder, owned);
        }
        return;
    }
    task_runtime_boundary(|| {
        let moved;
        let bytes = if owned.is_null() {
            // SAFETY: the part stays live and cannot refer to the builder.
            unsafe { view(part, len) }
        } else {
            // SAFETY: the caller transfers one owned string reference.
            let Value::String(text) = (unsafe { consume_owned_value(owned) }) else {
                runtime_error("expected an owned string")
            };
            moved = text;
            moved.as_bytes()
        };
        // SAFETY: the private builder passed the tuple check above.
        unsafe { append_to_buffer(builder, bytes.len(), |out| write_part(out, bytes)) };
    })
}

/// The caller holds a private join tuple for writing. No part can
/// alias it because the compiler permits only appends before the join.
#[inline]
unsafe fn append_to_buffer(
    builder: *mut OpaqueValue,
    part_len: usize,
    write: impl FnOnce(&mut Text),
) {
    // SAFETY: only an append can reach this confined tuple. A part
    // cannot alias it because no instruction may read from it.
    let Value::Tuple(tuple) = (unsafe { &mut *(*builder).value.get() }) else {
        unreachable!()
    };
    let [Value::String(output), Value::String(separator), Value::Int(state)] =
        tuple.elements.as_mut_slice()
    else {
        runtime_error("expected a private join buffer")
    };
    let status = state.as_i128().expect("join status") as i64;
    *state = IntegerValue::from_i64(append(
        output,
        status,
        separator.as_bytes(),
        part_len,
        write,
    ));
}

/// A forwarded parameter can also hold a real list. The ordinary call
/// handles that case and preserves the frames seen by a builtin limit.
#[inline]
fn private_buffer(builder: *mut OpaqueValue) -> bool {
    !crate::builtin_limit::active()
        // SAFETY: all callers hold a live join parameter.
        && matches!(unsafe { confined_unlisted_value(builder) }, Some(Value::Tuple(_)))
}

/// The caller holds a private builder disjoint from both borrowed inputs.
/// Check every replacement before committing the append.
#[inline]
unsafe fn append_replaced(builder: *mut OpaqueValue, input: &str, table: &[u8]) -> i64 {
    let Ok(plan) = text_methods::checked_replacement(input, table) else {
        return 0;
    };
    // SAFETY: the borrow lasts through the entire write.
    unsafe { append_to_buffer(builder, plan.len(), |out| plan.write_to(out)) };
    1
}

/// Read a text entry and append it while its dictionary is borrowed.
/// A null fallback means only the first dictionary is available. A miss
/// in both, a shared input or a failed replacement leaves the builder
/// untouched so the caller can run the original functions.
#[cfg_attr(not(coverage), no_mangle)]
pub extern "C-unwind" fn aura_direct_try_join_map_text(
    builder: *mut OpaqueValue,
    map: *mut OpaqueValue,
    fallback: *mut OpaqueValue,
    key_ptr: *const u8,
    key_len: usize,
    table_ptr: *const u8,
    table_len: usize,
) -> i64 {
    if !private_buffer(builder) {
        return 0;
    }
    task_runtime_boundary(|| {
        let key = literal_str(key_ptr, key_len);
        for source in [map, fallback] {
            // SAFETY: the caller holds each non-null dictionary for
            // reading. A null pointer or a shared value yields None.
            let Some(Value::Map(dict)) = (unsafe { confined_unlisted_value(source) }) else {
                return 0;
            };
            let Some(value) = dict.entries.value_of_str(key) else {
                continue;
            };
            let Value::String(text) = value else {
                return 0;
            };
            // SAFETY: the append-only tuple is separate from both
            // dictionaries. Neither the key nor the text escapes the call.
            if table_len == 0 {
                unsafe {
                    append_to_buffer(builder, text.len(), |out| write_part(out, text.as_bytes()))
                };
                return 1;
            }
            // SAFETY: nonempty tables are literal replacement plans
            // in the caller's static data.
            let table = unsafe { slice::from_raw_parts(table_ptr, table_len) };
            return unsafe { append_replaced(builder, text.as_str(), table) };
        }
        0
    })
}

/// A failed replacement needs the original helper's frame. Return
/// zero before changing the builder in that case. A join failure
/// still belongs to the final join, even after a successful replace.
#[cfg_attr(not(coverage), no_mangle)]
pub extern "C-unwind" fn aura_direct_try_join_replaced(
    builder: *mut OpaqueValue,
    input: *const u8,
    input_len: usize,
    table_ptr: *const u8,
    table_len: usize,
) -> i64 {
    if !private_buffer(builder) {
        return 0;
    }
    task_runtime_boundary(|| {
        // SAFETY: the compiler lends UTF-8 bytes and a table made
        // by literal_replace_table for this exact helper.
        let table = unsafe { slice::from_raw_parts(table_ptr, table_len) };
        let input = literal_str(input, input_len);
        // SAFETY: the input and table are separate from the private tuple.
        unsafe { append_replaced(builder, input, table) }
    })
}

#[cfg_attr(not(coverage), no_mangle)]
pub extern "C-unwind" fn aura_direct_join_buffer_finish(
    builder: *mut OpaqueValue,
) -> *mut OpaqueValue {
    task_runtime_boundary(|| {
        // SAFETY: the caller transfers its reference at the final join.
        let Value::Tuple(mut tuple) = (unsafe { consume_owned_value(builder) }) else {
            runtime_error("expected a private join buffer")
        };
        let Some(Value::Int(state)) = tuple.elements.pop() else {
            runtime_error("expected a private join status")
        };
        let status = state.as_i128().expect("join status") as i64;
        if status < 0 {
            fail(status);
        }
        boxed_str_value(tuple.elements.swap_remove(0))
    })
}
