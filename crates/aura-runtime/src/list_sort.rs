//! Stable sorting of `list` elements by the order of a built-in type.
//!
//! `list.sort()` and `list.sort(key=...)` sort here when the elements or
//! keys are integers, floats, `Duration`s, or `str`s, which order without
//! user code. Both backends call these functions, so they sort the same
//! way. All paths produce a stable order, so equal
//! elements or keys keep their input order in both directions, and
//! `reverse` sorts by the mirrored order instead of reversing the result.
//!
//! Floats sort by `<`, except that NaN, which `<` cannot place, sorts after
//! every other value and equals every other NaN. `-0.0` and `0.0` are equal,
//! as `==` says, so they keep their input order. `str` sorts by its UTF-8
//! bytes, which is the order of its Unicode scalar values.
//!
//! A sort whose elements order through a user `Ord` implementation runs in
//! generated code instead, which computes the sorted positions and hands
//! them to [`permute_elements`].

use std::cmp::Ordering;

use crate::diag::{Diagnostic, Result};
use crate::list_elements::ListElements;
use crate::native_runtime::ElementBox;
use crate::runtime_value::Value;

/// The order a sort uses for two floats: `<`, with NaN after every other
/// value and equal to every other NaN. It is total, so a sort can rely on it.
pub fn float_sort_order(left: f64, right: f64) -> Ordering {
    left.partial_cmp(&right)
        .unwrap_or_else(|| left.is_nan().cmp(&right.is_nan()))
}

/// The built-in order of two values of one orderable type, or `None` when
/// the pair has none.
fn value_sort_order(left: &Value, right: &Value) -> Option<Ordering> {
    Some(match (left, right) {
        (Value::Int(left), Value::Int(right)) => left.cmp(right),
        (Value::Float(left), Value::Float(right)) => float_sort_order(*left, *right),
        (Value::String(left), Value::String(right)) => left.as_bytes().cmp(right.as_bytes()),
        (Value::Duration(left), Value::Duration(right)) => left.cmp(right),
        // Tuples order lexicographically, each element by its own sort
        // order (ADR-0296).
        (Value::Tuple(left), Value::Tuple(right))
            if left.elements.len() == right.elements.len() =>
        {
            for (left, right) in left.elements.iter().zip(&right.elements) {
                match value_sort_order(left, right)? {
                    Ordering::Equal => {}
                    order => return Some(order),
                }
            }
            Ordering::Equal
        }
        _ => return None,
    })
}

/// Checks that every value orders against the first, so the comparator a
/// sort runs never meets a pair without an order.
fn check_orderable<'a>(mut values: impl Iterator<Item = &'a Value>) -> Result<()> {
    let Some(first) = values.next() else {
        return Ok(());
    };
    if value_sort_order(first, first).is_some()
        && values.all(|value| value_sort_order(first, value).is_some())
    {
        return Ok(());
    }
    Err(unorderable())
}

fn itself(value: &Value) -> &Value {
    value
}

/// The error for values without one built-in order. Class instances kept
/// in place in a list have none, so a list of them gets this error too.
fn unorderable() -> Diagnostic {
    Diagnostic::new("list sort found values without one built-in order")
}

fn directed(ordering: Ordering, reverse: bool) -> Ordering {
    if reverse {
        ordering.reverse()
    } else {
        ordering
    }
}

/// Sorts `items` stably by the built-in order of the value each holds.
fn sort_values<T>(items: &mut [T], value: impl Fn(&T) -> &Value, reverse: bool) -> Result<()> {
    check_orderable(items.iter().map(&value))?;
    if let Some(texts) = str_bytes(items, &value) {
        let order = str_positions(&texts, reverse);
        apply_slice_positions(items, order);
        return Ok(());
    }
    items.sort_by(|left, right| {
        directed(
            value_sort_order(value(left), value(right)).unwrap_or(Ordering::Equal),
            reverse,
        )
    });
    Ok(())
}

/// The bytes of each of `items`' values when every one is a `str`.
fn str_bytes<'a, T>(items: &'a [T], value: impl Fn(&'a T) -> &'a Value) -> Option<Vec<&'a [u8]>> {
    items
        .iter()
        .map(|item| match value(item) {
            Value::String(text) => Some(text.as_bytes()),
            _ => None,
        })
        .collect()
}

/// The first eight bytes of `bytes` as a big-endian word, padded with
/// zeros: words order as the byte strings they start do, up to a tie.
fn str_prefix(bytes: &[u8]) -> u64 {
    let mut word = [0u8; 8];
    let len = bytes.len().min(8);
    word[..len].copy_from_slice(&bytes[..len]);
    u64::from_be_bytes(word)
}

/// Use a single sortable word when the key and its position both fit.
/// Discard only bits shared by *all* keys at either end of the word.
/// Complementing the key alone keeps ties in input order in both directions.
fn packed_positions(mut words: Vec<u64>, reverse: bool) -> Option<Vec<usize>> {
    let first = *words.first()?;
    let varying = words.iter().fold(0, |mask, word| mask | (word ^ first));
    if varying == 0 {
        return Some((0..words.len()).collect());
    }
    let bits = (words.len() - 1).ilog2() + 1;
    let low = varying.trailing_zeros();
    if varying.leading_zeros() + low < bits {
        return None;
    }
    let flip = if reverse { u64::MAX } else { 0 };
    for (position, key) in words.iter_mut().enumerate() {
        *key = (((*key ^ flip) >> low) << bits) | position as u64;
    }
    words.sort_unstable();
    let mask = (1u64 << bits) - 1;
    Some(words.into_iter().map(|v| (v & mask) as usize).collect())
}

fn packed_text_positions<T>(
    texts: &[T],
    reverse: bool,
    bytes: impl Fn(&T) -> &[u8],
) -> Option<Vec<usize>> {
    // A trailing zero can tie a shorter key's padding. A longer string
    // could need a comparison beyond the eight bytes we keep.
    if texts.len() < 256
        || texts.iter().any(|text| {
            let t = bytes(text);
            t.len() > 8 || t.last() == Some(&0)
        })
    {
        return None;
    }
    packed_positions(
        texts.iter().map(|text| str_prefix(bytes(text))).collect(),
        reverse,
    )
}

fn packed_text_order(texts: &[&[u8]], reverse: bool) -> Option<Vec<usize>> {
    packed_text_positions(texts, reverse, |t| *t)
}

fn packed_integer_order<T: Ord + Copy + Into<i128>>(
    keys: &[T],
    reverse: bool,
) -> Option<Vec<usize>> {
    if keys.len() < 256 {
        return None;
    }
    // Subtract the minimum so a narrow range across zero also fits.
    // All integer element types span at most u64::MAX.
    let min = (*keys.iter().min()?).into();
    let words = keys.iter().map(|&key| (key.into() - min) as u64).collect();
    packed_positions(words, reverse)
}

/// The positions of the `str`s whose bytes `texts` holds, in the stable
/// order of those bytes. Each position is sorted with the first eight
/// bytes of its `str` beside it, so most comparisons read one word, and a
/// tie on the whole `str` falls back to the position, so the faster
/// unstable sort gives the stable order.
fn str_positions(texts: &[&[u8]], reverse: bool) -> Vec<usize> {
    if let Some(order) = packed_text_order(texts, reverse) {
        return order;
    }
    prefix_positions(texts, reverse)
}

fn prefix_positions(texts: &[&[u8]], reverse: bool) -> Vec<usize> {
    let mut pairs = texts
        .iter()
        .enumerate()
        .map(|(at, text)| (str_prefix(text), at))
        .collect::<Vec<_>>();
    pairs.sort_unstable_by(|(left, left_at), (right, right_at)| {
        let order = match left.cmp(right) {
            Ordering::Equal => texts[*left_at].cmp(texts[*right_at]),
            order => order,
        };
        directed(order, reverse).then(left_at.cmp(right_at))
    });
    pairs.into_iter().map(|(_, position)| position).collect()
}

/// [`apply_positions`] for a slice.
fn apply_slice_positions<T>(items: &mut [T], mut order: Vec<usize>) {
    for start in 0..order.len() {
        let mut current = start;
        while order[current] != start {
            let next = order[current];
            items.swap(current, next);
            order[current] = current;
            current = next;
        }
        order[current] = current;
    }
}

/// The positions of `keys` in the stable order of the built-in order of the
/// value each holds.
fn value_positions<T>(
    keys: &[T],
    value: impl Fn(&T) -> &Value,
    reverse: bool,
) -> Result<Vec<usize>> {
    check_orderable(keys.iter().map(&value))?;
    if let Some(texts) = str_bytes(keys, &value) {
        return Ok(str_positions(&texts, reverse));
    }
    let mut order = (0..keys.len()).collect::<Vec<_>>();
    order.sort_by(|left, right| {
        directed(
            value_sort_order(value(&keys[*left]), value(&keys[*right])).unwrap_or(Ordering::Equal),
            reverse,
        )
    });
    Ok(order)
}

/// Sorts one unboxed integer form. Equal integers cannot be told apart, so
/// an unstable sort gives the stable result.
fn sort_integers<T: Ord>(values: &mut [T], reverse: bool) {
    if reverse {
        values.sort_unstable_by(|left, right| right.cmp(left));
    } else {
        values.sort_unstable();
    }
}

/// Sort narrow int64 ranges in two stable passes. Eleven bits keep
/// both histograms in 16 KiB. A wider range would need another pass,
/// so leave it to the comparison sort. Keep that sort for runs it
/// can recognize immediately, too.
fn try_radix_sort(values: &mut [i64], reverse: bool) -> bool {
    const BITS: usize = 11;
    const RADIX: usize = 1 << BITS;
    const MASK: usize = RADIX - 1;
    let n = values.len();
    if n < 16_384 || n > u32::MAX as usize || n > usize::MAX - 2 * RADIX {
        return false;
    }
    let (mut min, mut max) = (values[0], values[0]);
    for &v in &values[1..] {
        min = min.min(v);
        max = max.max(v);
    }
    if min == max {
        return true;
    }
    if max.abs_diff(min) >= (RADIX * RADIX) as u64
        || values.is_sorted()
        || values.is_sorted_by(|a, b| a >= b)
    {
        return false;
    }
    // The spread fits in 22 bits even when the endpoints straddle zero.
    // Store offsets from the minimum. All counts and positions fit u32.
    let mut storage = Vec::<u32>::new();
    if storage.try_reserve_exact(n + 2 * RADIX).is_err() {
        return false;
    }
    storage.resize(n + 2 * RADIX, 0);
    let (low, rest) = storage.split_at_mut(RADIX);
    let (high, scratch) = rest.split_at_mut(RADIX);
    for &v in values.iter() {
        let key = (v - min) as usize;
        low[key & MASK] += 1;
        high[key >> BITS] += 1;
    }
    for histogram in [&mut *low, &mut *high] {
        let mut start = 0;
        for count in histogram {
            let size = *count;
            *count = start;
            start += size;
        }
    }
    for &v in values.iter() {
        let key = (v - min) as usize;
        let pos = &mut low[key & MASK];
        scratch[*pos as usize] = key as u32;
        *pos += 1;
    }
    for &key in scratch.iter() {
        let pos = &mut high[key as usize >> BITS];
        values[*pos as usize] = min + i64::from(key);
        *pos += 1;
    }
    if reverse {
        values.reverse();
    }
    true
}

/// The stable order of one unboxed integer form of keys, as
/// [`sorted_positions`] gives it. A tie on the key falls back to the
/// position, which is what a stable sort does, so the faster unstable sort
/// can run.
fn integer_key_positions<T: Ord + Copy + Into<i128>>(keys: &[T], reverse: bool) -> Vec<usize> {
    if let Some(order) = packed_integer_order(keys, reverse) {
        return order;
    }
    let mut pairs = keys.iter().copied().zip(0..keys.len()).collect::<Vec<_>>();
    pairs.sort_unstable_by(|(left, left_at), (right, right_at)| {
        directed(left.cmp(right), reverse).then(left_at.cmp(right_at))
    });
    pairs.into_iter().map(|(_, position)| position).collect()
}

/// The positions of float `keys` in the stable order of their built-in
/// order. A tie on the key falls back to the position, as for integers.
fn float_positions(keys: impl Iterator<Item = f64>, reverse: bool) -> Vec<usize> {
    let mut pairs = keys.zip(0..).collect::<Vec<(f64, usize)>>();
    pairs.sort_unstable_by(|(left, left_at), (right, right_at)| {
        directed(float_sort_order(*left, *right), reverse).then(left_at.cmp(right_at))
    });
    pairs.into_iter().map(|(_, position)| position).collect()
}

/// Sorts `elements` stably by the built-in order of the elements.
pub fn sort_elements(elements: &mut ListElements, reverse: bool) -> Result<()> {
    if elements.len() < 2 {
        return Ok(());
    }
    elements.leave_instances();
    match elements {
        ListElements::Int64(values) => {
            if !try_radix_sort(values, reverse) {
                sort_integers(values, reverse)
            }
        }
        ListElements::Int8(values) => sort_integers(values, reverse),
        ListElements::Int16(values) => sort_integers(values, reverse),
        ListElements::PackedInt64(values) => sort_integers(values, reverse),
        ListElements::Int32(values) => sort_integers(values, reverse),
        ListElements::Uint8(values) => sort_integers(values, reverse),
        ListElements::Uint16(values) => sort_integers(values, reverse),
        ListElements::Uint32(values) => sort_integers(values, reverse),
        ListElements::Uint64(values) => sort_integers(values, reverse),
        ListElements::Float64(values) => {
            values.sort_by(|left, right| directed(float_sort_order(*left, *right), reverse))
        }
        ListElements::Float32(values) => values.sort_by(|left, right| {
            directed(
                float_sort_order(f64::from(*left), f64::from(*right)),
                reverse,
            )
        }),
        ListElements::Texts(values) => {
            if let Some(order) = packed_text_positions(values, reverse, |s| s.as_bytes()) {
                apply_slice_positions(values, order);
            } else {
                values.sort_by(|a, b| directed(a.as_str().cmp(b.as_str()), reverse))
            }
        }
        ListElements::Values(values) => sort_values(values, itself, reverse)?,
        ListElements::Boxes(boxes) => sort_values(boxes, ElementBox::value, reverse)?,
        ListElements::Bool(_) => {
            return Err(Diagnostic::new("list sort cannot order `bool` values"));
        }
        ListElements::Typed(_) => {
            // Typed elements, such as tuples kept unboxed, sort through
            // their values.
            let order = typed_positions(elements, reverse)?;
            apply_positions(elements, order);
        }
        ListElements::Instances(_) => unreachable!("the list left the instance form"),
    }
    Ok(())
}

/// The positions of `keys` in the stable order of their built-in order:
/// entry `k` is the position of the key that sorts `k`th.
fn sorted_positions(keys: &ListElements, reverse: bool) -> Result<Vec<usize>> {
    Ok(match keys {
        ListElements::Int64(keys) => integer_key_positions(keys, reverse),
        ListElements::Int8(keys) => integer_key_positions(keys, reverse),
        ListElements::Int16(keys) => integer_key_positions(keys, reverse),
        ListElements::PackedInt64(keys) => integer_key_positions(keys, reverse),
        ListElements::Int32(keys) => integer_key_positions(keys, reverse),
        ListElements::Uint8(keys) => integer_key_positions(keys, reverse),
        ListElements::Uint16(keys) => integer_key_positions(keys, reverse),
        ListElements::Uint32(keys) => integer_key_positions(keys, reverse),
        ListElements::Uint64(keys) => integer_key_positions(keys, reverse),
        ListElements::Float64(keys) => float_positions(keys.iter().copied(), reverse),
        ListElements::Float32(keys) => {
            float_positions(keys.iter().map(|key| f64::from(*key)), reverse)
        }
        ListElements::Texts(keys) => packed_text_positions(keys, reverse, |s| s.as_bytes())
            .unwrap_or_else(|| {
                let texts = keys.iter().map(|s| s.as_bytes()).collect::<Vec<_>>();
                prefix_positions(&texts, reverse)
            }),
        ListElements::Values(keys) => value_positions(keys, itself, reverse)?,
        ListElements::Boxes(keys) => value_positions(keys, ElementBox::value, reverse)?,
        ListElements::Bool(_) => {
            return Err(Diagnostic::new("list sort cannot order `bool` keys"));
        }
        ListElements::Typed(_) | ListElements::Instances(_) => typed_positions(keys, reverse)?,
    })
}

/// [`sorted_positions`] of elements kept in place. Tuples of `int64` compare
/// word by word where they lie, and any other element through its value.
fn typed_positions(keys: &ListElements, reverse: bool) -> Result<Vec<usize>> {
    let ListElements::Typed(typed) = keys else {
        return value_positions(&keys.to_vec(), itself, reverse);
    };
    if !typed.layout().is_int64_tuple() {
        return value_positions(&keys.to_vec(), itself, reverse);
    }
    // The first elements decide most comparisons, so they are kept beside
    // the positions.
    let mut order = (0..keys.len())
        .map(|index| (typed.element_words(index)[0] as i64, index))
        .collect::<Vec<_>>();
    order.sort_by(|(left, at), (right, other)| {
        let ordering = left.cmp(right).then_with(|| {
            let words = |index: usize| typed.element_words(index)[1..].iter().map(|w| *w as i64);
            words(*at).cmp(words(*other))
        });
        directed(ordering, reverse)
    });
    Ok(order.into_iter().map(|(_, index)| index).collect())
}

/// Sorts `elements` stably by `keys`, where `keys[i]` is the key of
/// `elements[i]`.
pub fn sort_elements_by_keys(
    elements: &mut ListElements,
    keys: &ListElements,
    reverse: bool,
) -> Result<()> {
    if elements.len() < 2 && elements.len() == keys.len() {
        return Ok(());
    }
    let order = key_order(elements.len(), keys, reverse)?;
    apply_positions(elements, order);
    Ok(())
}

/// The stable permutation shared by in-place sorts and private walks.
/// The original length check protects both kinds of access.
pub(crate) fn key_order(len: usize, keys: &ListElements, reverse: bool) -> Result<Vec<usize>> {
    if keys.len() != len {
        return Err(Diagnostic::new(format!(
            "list sort has {} keys for {} elements",
            keys.len(),
            len
        )));
    }
    if len < 2 {
        return Ok((0..len).collect());
    }
    sorted_positions(keys, reverse)
}

/// Moves the element at `order[k]` to position `k`, for every `k`.
/// `order` must hold each position of `elements` once.
fn apply_positions(elements: &mut ListElements, mut order: Vec<usize>) {
    // Follow each cycle of the permutation once, swapping each element
    // into place, and mark a placed position by pointing it at itself.
    for start in 0..order.len() {
        let mut current = start;
        while order[current] != start {
            let next = order[current];
            elements.swap(current, next);
            order[current] = current;
            current = next;
        }
        order[current] = current;
    }
}

/// Reorders `elements` so that position `k` holds the element that was at
/// `order[k]`. Generated code passes the positions a sort through a user
/// `Ord` implementation computed.
pub fn permute_elements(elements: &mut ListElements, order: &ListElements) -> Result<()> {
    let len = elements.len();
    let mut positions = Vec::with_capacity(order.len());
    let mut seen = vec![false; len];
    for entry in order.iter() {
        let position = match entry.as_ref() {
            Value::Int(position) => position
                .as_i128()
                .and_then(|position| usize::try_from(position).ok())
                .filter(|position| *position < len),
            _ => None,
        };
        let Some(position) = position.filter(|position| !seen[*position]) else {
            return Err(Diagnostic::new(
                "list sort positions are not a permutation of the list",
            ));
        };
        seen[position] = true;
        positions.push(position);
    }
    if positions.len() != len {
        return Err(Diagnostic::new(
            "list sort positions are not a permutation of the list",
        ));
    }
    apply_positions(elements, positions);
    Ok(())
}

#[cfg(test)]
#[path = "list_sort_tests.rs"]
mod tests;
