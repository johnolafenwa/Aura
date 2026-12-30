//! A private list with one final literal join needs only the bytes of
//! the result. State zero means no parts, even if the first part is
//! empty. A failed size check is observed at the original join. A return
//! before that point discards the builder and the pending failure.

use super::*;

const TOO_LONG: i64 = -1;
const ALLOCATION_FAILED: i64 = -2;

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
        let separator_len = if status == 0 { 0 } else { separator_len };
        // SAFETY: as for the format helpers, the caller holds the
        // private builder. Only this operation may access it.
        let header = unsafe { &*builder };
        debug_assert!(header.shared_lock().is_none());
        let Value::String(output) = (unsafe { &mut *header.value.get() }) else {
            runtime_error("expected a private string builder")
        };
        let Some(extra) = separator_len
            .checked_add(part_len)
            .filter(|&n| n <= crate::runtime_value::MAX_STRING_BYTES.saturating_sub(output.len()))
        else {
            return TOO_LONG;
        };
        if output.try_reserve(extra).is_err() {
            return ALLOCATION_FAILED;
        }
        for (ptr, len) in [(separator, separator_len), (part, part_len)] {
            if len != 0 {
                // SAFETY: the caller keeps the literal and the part
                // available until this call returns.
                let (word, ascii) = literal_part(unsafe { slice::from_raw_parts(ptr, len) });
                let fits = output.push_within_capacity(word, ascii);
                debug_assert!(fits, "reserved both parts");
            }
        }
        // SAFETY: the builder is private. Reserving may move its bytes.
        unsafe { refresh_text_view(header, output) };
        1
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
        let error = if status == TOO_LONG {
            crate::text_methods::reserved_string(None).unwrap_err()
        } else {
            Diagnostic::coded("AU4005", "string allocation failed")
        };
        runtime_diagnostic_error(error)
    })
}
