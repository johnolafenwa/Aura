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
            element_types: vec![Type::Named("list".into(), vec![Type::named("uint64")]); 2].into(),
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
                let first = first_capacity(width);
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

/// Check the index and lend all descriptors and records until the next
/// table change. Each descriptor holds a word offset and a record count.
/// An empty row has zero records and may point at the data header.
///
/// # Safety
///
/// As for [`aura_direct_rows_len`]. `out` points to three separate,
/// writable words. No address may be used after a change or release.
#[cfg_attr(not(coverage), no_mangle)]
pub unsafe extern "C-unwind" fn aura_direct_rows_window(
    table: *mut OpaqueValue,
    index: i64,
    line: i64,
    column: i64,
    out: *mut usize,
) -> usize {
    task_runtime_boundary(|| {
        // SAFETY: the caller keeps the table alive and unchanged while
        // reading either buffer and supplies the three output words.
        unsafe {
            with_unlisted_value(table, |value| {
                let (rows, data) = buffers(value);
                let count = rows.len() / 2;
                let at = position(index, count, line, column);
                out.cast::<[usize; 3]>().write([
                    count,
                    rows.as_ptr() as usize,
                    data.as_ptr() as usize,
                ]);
                at
            })
        }
    })
}

/// Offsets in words. Generated code has checked that each destination
/// field occupies the same word as the projected field of the input.
#[derive(Clone, Copy)]
struct Projection {
    stride: usize,
    key: usize,
    start: usize,
}

/// Count the records in each row, allocate once and scatter in input
/// order. Returning zero leaves the table unchanged for the ordinary
/// loop. A failed key reports the first invalid index.
fn group(
    rows: &mut [u64],
    data: &mut Vec<u64>,
    source: &[u64],
    plan: Projection,
) -> Result<usize, i64> {
    let width = data[0] as usize;
    if data.len() != HEADER
        || source.is_empty()
        || plan.key >= plan.stride
        || width > plan.stride
        || plan.start > plan.stride - width
        || !source.len().is_multiple_of(plan.stride)
    {
        return Ok(0);
    }
    let count = rows.len() / 2;
    let index = |record: &[u64]| {
        let raw = record[plan.key] as i64;
        let pos = if (raw as u64) < count as u64 {
            raw as usize
        } else {
            normalize_vec_index(raw, count).unwrap_or(count)
        };
        (pos, raw)
    };
    for record in source.chunks_exact(plan.stride) {
        let (pos, raw) = index(record);
        if pos >= count {
            rows.fill(0);
            return Err(raw);
        }
        rows[pos * 2 + 1] += 1;
    }
    let mut end = HEADER;
    for row in rows.chunks_exact_mut(2) {
        let len = row[1] as usize;
        if len != 0 {
            // A later ordinary append must find exactly the capacity
            // that growing this row one record at a time would provide.
            let capacity = len.next_power_of_two().max(first_capacity(width));
            row[0] = end as u64;
            row[1] = 0;
            end = capacity
                .checked_mul(width)
                .and_then(|n| end.checked_add(n))
                .expect("row capacity overflow");
        }
    }
    *data = vec![0; end];
    data[0] = width as u64;
    for record in source.chunks_exact(plan.stride) {
        let (pos, _) = index(record);
        let row = &mut rows[pos * 2..][..2];
        let at = row[0] as usize + row[1] as usize * width;
        data[at..at + width].copy_from_slice(&record[plan.start..plan.start + width]);
        row[1] += 1;
    }
    Ok(source.len() / plan.stride)
}

fn first_capacity(width: usize) -> usize {
    if width <= 2 {
        4
    } else {
        1
    }
}

/// Attempt an entire loop of appends into empty rows. Return the number
/// consumed so the same loop can handle an unsupported source layout.
///
/// # Safety
///
/// As for [`aura_direct_rows_add`]. `source` is a distinct live list,
/// `cell` is its expected registered layout and the selected words have
/// the same types in the source and destination. The key is an int64.
#[cfg_attr(not(coverage), no_mangle)]
pub unsafe extern "C-unwind" fn aura_direct_rows_group(
    table: *mut OpaqueValue,
    source: *mut OpaqueValue,
    cell: *const super::PlainLayoutCell,
    key: usize,
    start: usize,
    line: i64,
    column: i64,
) -> usize {
    task_runtime_boundary(|| {
        // SAFETY: the cell is registered. The caller holds distinct
        // references to the immutable input and the private table.
        let layout = unsafe { super::plain_layout_in(cell) };
        let plan = Projection {
            stride: layout.stride_words(),
            key,
            start,
        };
        let result = super::with_vector(source, |list| {
            let ListElements::Typed(records) = &list.elements else {
                return Ok(0);
            };
            if !std::ptr::eq(records.layout(), layout) {
                return Ok(0);
            }
            // SAFETY: the table is owned by this call alone.
            unsafe {
                value_mut(table, |value| {
                    let (rows, data) = buffers_mut(value);
                    group(rows, data, records.words(), plan)
                        .map_err(|index| (index, rows.len() / 2))
                })
            }
        });
        result.unwrap_or_else(|(index, len)| direct_vec_index_error(index, len, line, column))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_plain_rows_count_then_scatter_and_reject_bad_keys() {
        for width in [1, 2, 3, 7] {
            let mut data = vec![0; HEADER];
            data[0] = width as u64;
            let mut rows = vec![0; 2 * 47];
            let mut source = Vec::new();
            let mut expected = vec![Vec::new(); 47];
            for i in 0..2700_u64 {
                let key = (i * 11 % 37) as i64 - 14;
                source.extend([i, key as u64]);
                let dest = &mut expected[key.rem_euclid(47) as usize];
                for k in 0..width {
                    source.push(i + k as u64);
                    dest.push(i + k as u64);
                }
            }
            let plan = Projection {
                stride: width + 2,
                key: 1,
                start: 2,
            };
            let saved = source[11 * plan.stride + 1];
            source[11 * plan.stride + 1] = (-48_i64) as u64;
            assert_eq!(group(&mut rows, &mut data, &source, plan), Err(-48));
            assert_eq!(rows, vec![0; 94]);
            source[11 * plan.stride + 1] = saved;
            assert_eq!(group(&mut rows, &mut data, &source, plan), Ok(2700));
            assert_eq!(group(&mut rows, &mut data, &source, plan), Ok(0));
            for (row, words) in rows.chunks_exact(2).zip(&expected) {
                let off = row[0] as usize;
                assert_eq!(row[1] as usize * width, words.len());
                assert_eq!(&data[off..off + words.len()], words);
            }
        }
    }
}
