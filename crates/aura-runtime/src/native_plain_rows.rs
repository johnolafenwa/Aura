//! A private table of append-only rows of plain records. The table owns
//! two ordinary buffers, so a return or trap drops it like any other box.
//! A row has an offset in words and a length in records. Its storage
//! can move on a push. Only the compiler can lend a row for a walk, and
//! only after excluding all table changes during that walk.

use super::{
    boxed_value, direct_vec_index_error, normalize_vec_index, task_runtime_boundary, value_mut,
    with_unlisted_value, ListElements, OpaqueValue, SharedType, SharedVec, TupleValue, Type, Value,
    VecValue,
};

// Data starts after the record width and one free list per power of two.
// A free block keeps the link in its first word. Every offset is positive.
const HEADER: usize = usize::BITS as usize + 1;

fn buffer(words: Vec<u64>) -> Value {
    Value::Vec(VecValue {
        element_type: SharedType::named("uint64"),
        elements: ListElements::Uint64(words.into()),
        str_view: Default::default(),
    })
}

fn buffers(value: &Value) -> (&[u64], &[u64]) {
    let Value::Tuple(tuple) = value else {
        unreachable!()
    };
    let [Value::Vec(rows), Value::Vec(data)] = tuple.elements.as_slice() else {
        unreachable!()
    };
    let (ListElements::Uint64(rows), ListElements::Uint64(data)) = (&rows.elements, &data.elements)
    else {
        unreachable!()
    };
    (rows, data)
}

fn buffers_mut(value: &mut Value) -> (&mut SharedVec<u64>, &mut SharedVec<u64>) {
    let Value::Tuple(tuple) = value else {
        unreachable!()
    };
    let [Value::Vec(rows), Value::Vec(data)] = tuple.elements.as_mut_slice() else {
        unreachable!()
    };
    let (ListElements::Uint64(rows), ListElements::Uint64(data)) =
        (&mut rows.elements, &mut data.elements)
    else {
        unreachable!()
    };
    (rows, data)
}

#[cfg_attr(not(coverage), no_mangle)]
pub extern "C-unwind" fn aura_direct_rows_new(width: usize) -> *mut OpaqueValue {
    task_runtime_boundary(|| {
        assert!(width > 0);
        let mut data = vec![0; HEADER];
        data[0] = width as u64;
        boxed_value(Value::Tuple(TupleValue {
            element_types: vec![Type::Named("list".into(), vec![Type::named("uint64")]); 2],
            elements: vec![buffer(Vec::new()), buffer(data)],
        }))
    })
}

/// # Safety
///
/// `table` is a live, private box from [`aura_direct_rows_new`]. No
/// outstanding view may be used after this call.
#[cfg_attr(not(coverage), no_mangle)]
pub unsafe extern "C-unwind" fn aura_direct_rows_add(table: *mut OpaqueValue) {
    task_runtime_boundary(|| {
        // SAFETY: the caller owns the table exclusively.
        unsafe {
            value_mut(table, |value| {
                buffers_mut(value).0.extend_from_slice(&[0, 0])
            })
        }
    })
}

/// # Safety
///
/// `table` is a live, private box from [`aura_direct_rows_new`].
#[cfg_attr(not(coverage), no_mangle)]
pub unsafe extern "C-unwind" fn aura_direct_rows_len(table: *mut OpaqueValue) -> usize {
    // SAFETY: the table is a private tuple.
    unsafe { with_unlisted_value(table, |value| buffers(value).0.len() / 2) }
}

fn position(index: i64, len: usize, line: i64, column: i64) -> usize {
    normalize_vec_index(index, len)
        .filter(|&i| i < len)
        .unwrap_or_else(|| direct_vec_index_error(index, len, line, column))
}

/// Check before evaluating the appended value, at the original loan.
///
/// # Safety
///
/// As for [`aura_direct_rows_len`].
#[cfg_attr(not(coverage), no_mangle)]
pub unsafe extern "C-unwind" fn aura_direct_rows_index(
    table: *mut OpaqueValue,
    index: i64,
    line: i64,
    column: i64,
) -> usize {
    // SAFETY: the caller supplies a live table.
    let len = unsafe { aura_direct_rows_len(table) };
    task_runtime_boundary(|| position(index, len, line, column))
}

fn grow(data: &mut Vec<u64>, old: usize, len: usize, width: usize, first: usize) -> usize {
    let capacity = if len == 0 { first } else { len * 2 };
    let head = 1 + capacity.trailing_zeros() as usize;
    let mut next = data[head] as usize;
    if next == 0 {
        next = data.len();
        // Keep all the range arithmetic below within an allocated slice.
        let end = capacity
            .checked_mul(width)
            .and_then(|n| next.checked_add(n))
            .expect("row capacity overflow");
        data.resize(end, 0);
    } else {
        data[head] = data[next];
    }
    if len != 0 {
        data.copy_within(old..old + len * width, next);
        data[old] = data[head - 1];
        data[head - 1] = old as u64;
    }
    next
}

/// # Safety
///
/// As for [`aura_direct_rows_add`]. `index` came from a checked loan.
/// `src` points to a separate, aligned, initialized record of the width
/// specified in [`aura_direct_rows_new`], including any padding.
#[cfg_attr(not(coverage), no_mangle)]
pub unsafe extern "C-unwind" fn aura_direct_rows_push(
    table: *mut OpaqueValue,
    index: usize,
    src: *const u64,
) {
    task_runtime_boundary(|| {
        // SAFETY: the table is private and the caller provides one record.
        unsafe {
            value_mut(table, |value| {
                let (rows, data) = buffers_mut(value);
                let width = data[0] as usize;
                let first = if width <= 2 { 4 } else { 1 };
                let row = &mut rows[index * 2..][..2];
                let mut offset = row[0] as usize;
                let len = row[1] as usize;
                if len == 0 || (len >= first && len.is_power_of_two()) {
                    offset = grow(data, offset, len, width, first);
                    row[0] = offset as u64;
                }
                let at = offset + len * width;
                data[at..at + width].copy_from_slice(std::slice::from_raw_parts(src, width));
                row[1] += 1;
            })
        }
    })
}

/// Return a row's address and write its length in records. An empty row
/// has a non-null, aligned address and no readable records.
///
/// # Safety
///
/// As for [`aura_direct_rows_len`]. `out` points to a separate, writable
/// word. The result may only be read until the next change or release.
#[cfg_attr(not(coverage), no_mangle)]
pub unsafe extern "C-unwind" fn aura_direct_rows_view(
    table: *mut OpaqueValue,
    index: i64,
    line: i64,
    column: i64,
    out: *mut usize,
) -> *const u64 {
    task_runtime_boundary(|| {
        // SAFETY: the caller keeps the tuple alive and unchanged while
        // reading the result and supplies the output word.
        unsafe {
            with_unlisted_value(table, |value| {
                let (rows, data) = buffers(value);
                let at = position(index, rows.len() / 2, line, column) * 2;
                let offset = rows[at] as usize;
                let len = rows[at + 1] as usize;
                let words = &data[offset..][..len * data[0] as usize];
                out.write(len);
                words.as_ptr()
            })
        }
    })
}
