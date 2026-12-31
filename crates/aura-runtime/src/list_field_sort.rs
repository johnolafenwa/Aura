//! Sorting of class instances by their fields in declaration order.
//!
//! A class whose `Ord` implementation the compiler writes orders by its
//! fields, first to last. When every field is a number, a `bool`, or a
//! `str`, or a class of such fields, generated code asks for the sorted
//! positions here instead of merging with one call of `lt` for each
//! comparison (ADR-0440). Both backends call [`field_order`], so they sort
//! the same way.
//!
//! Each field is read once, into a column of words that order as the field
//! does. The leading columns are then packed into one word per element, so
//! most comparisons read one word and no element. The columns the word has
//! no room for decide its ties.

use std::cmp::Ordering;

use crate::list_elements::ListElements;
use crate::native_runtime::{ClassLayout, OrderField};
use crate::runtime_value::{InstanceFields, Value};

/// How a field orders, by the letter generated code names it with.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FieldKind {
    /// `i`: a signed integer of at most 64 bits.
    Signed,
    /// `u`: an unsigned integer of at most 64 bits.
    Unsigned,
    /// `b`: `False` before `True`.
    Bool,
    /// `f`: by `<`, with NaN after every other value.
    Float,
    /// `s`: by UTF-8 bytes.
    Text,
}

/// One field of the order: its kind, and its path from the element.
struct Field<'s> {
    kind: FieldKind,
    path: Vec<&'s str>,
}

/// The fields `spec` lists, separated by commas: a kind letter, a colon,
/// and a dotted path each, such as `i:major,s:owner.name`.
fn parse(spec: &str) -> Option<Vec<Field<'_>>> {
    spec.split(',')
        .map(|field| {
            let (kind, path) = field.split_once(':')?;
            Some(Field {
                kind: match kind {
                    "i" => FieldKind::Signed,
                    "u" => FieldKind::Unsigned,
                    "b" => FieldKind::Bool,
                    "f" => FieldKind::Float,
                    "s" => FieldKind::Text,
                    _ => return None,
                },
                path: path.split('.').collect(),
            })
        })
        .collect()
}

/// A word that orders as the scalar `value` of `kind` does.
fn scalar_word(value: &Value, kind: FieldKind) -> Option<u64> {
    const SIGN: u64 = 1 << 63;
    Some(match (value, kind) {
        (Value::Int(value), FieldKind::Signed) => {
            i64::try_from(value.as_i128()?).ok()? as u64 ^ SIGN
        }
        (Value::Int(value), FieldKind::Unsigned) => u64::try_from(value.as_i128()?).ok()?,
        (Value::Bool(value), FieldKind::Bool) => u64::from(*value),
        // Every NaN takes the last word, and `-0.0` that of `0.0`.
        (Value::Float(value), FieldKind::Float) => match value {
            value if value.is_nan() => u64::MAX,
            value if *value == 0.0 => SIGN,
            value if value.is_sign_negative() => !value.to_bits(),
            value => value.to_bits() | SIGN,
        },
        _ => return None,
    })
}

/// The first eight bytes of `bytes` as a big-endian word, padded with
/// zeros.
fn prefix(bytes: &[u8]) -> u64 {
    if let Some(first) = bytes.first_chunk::<8>() {
        return u64::from_be_bytes(*first);
    }
    let mut word = [0; 8];
    word[..bytes.len()].copy_from_slice(bytes);
    u64::from_be_bytes(word)
}

/// One field of every element. `words` orders as the field does, except
/// that two equal words of a `str` say nothing unless `exact`.
struct Column<'a> {
    words: Vec<u64>,
    texts: Vec<&'a [u8]>,
    exact: bool,
}

impl<'a> Column<'a> {
    fn new(kind: FieldKind, len: usize) -> Self {
        Self {
            words: Vec::with_capacity(len),
            texts: Vec::with_capacity(if kind == FieldKind::Text { len } else { 0 }),
            exact: true,
        }
    }

    fn push_text(&mut self, text: &'a [u8]) {
        // A final zero byte cannot be told from the padding.
        self.exact &= text.len() <= 8 && text.last() != Some(&0);
        self.words.push(prefix(text));
        self.texts.push(text);
    }

    fn compare(&self, left: usize, right: usize) -> Ordering {
        let order = self.words[left].cmp(&self.words[right]);
        if order == Ordering::Equal && !self.exact {
            return self.texts[left].cmp(self.texts[right]);
        }
        order
    }
}

/// The value `path` reaches through instances that keep their fields in
/// maps, as `aura run` builds them.
fn mapped_field<'a>(element: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut value = element;
    for name in path {
        let Value::Instance(instance) = value else {
            return None;
        };
        value = match &instance.fields {
            InstanceFields::Map(fields) => fields.get(*name)?,
            fields if fields.typed().is_none() => fields.map().get(*name)?,
            _ => return None,
        };
    }
    Some(value)
}

/// Reads every field of every element, or `None` when an element keeps one
/// in a form this module does not read, or has moved one out.
fn read_columns<'a>(elements: &'a ListElements, fields: &[Field<'_>]) -> Option<Vec<Column<'a>>> {
    let len = elements.len();
    let mut columns = fields
        .iter()
        .map(|field| Column::new(field.kind, len))
        .collect::<Vec<_>>();
    // Where the fields lie in the layout the last element had.
    let mut found: Option<(&'static ClassLayout, Vec<OrderField>)> = None;
    for index in 0..len {
        if let Some((layout, block)) = elements.instance_block(index) {
            if !matches!(&found, Some((last, _)) if std::ptr::eq(*last, layout)) {
                let places = fields
                    .iter()
                    .map(|field| layout.order_field(&field.path))
                    .collect::<Option<Vec<_>>>()?;
                found = Some((layout, places));
            }
            let (_, places) = found.as_ref()?;
            for ((field, place), column) in fields.iter().zip(places).zip(&mut columns) {
                if field.kind == FieldKind::Text {
                    // SAFETY: `block` holds the element's live bytes, and
                    // the borrow of `elements` keeps them and its boxes.
                    let value: &'a Value = unsafe { layout.order_box(block, *place) }?;
                    let Value::String(text) = value else {
                        return None;
                    };
                    column.push_text(text.as_bytes());
                } else {
                    // SAFETY: as above.
                    let value = unsafe { layout.order_scalar(block, *place) }?;
                    column.words.push(scalar_word(&value, field.kind)?);
                }
            }
            continue;
        }
        let element = elements.value_at(index)?;
        for (field, column) in fields.iter().zip(&mut columns) {
            match mapped_field(element, &field.path)? {
                Value::String(text) if field.kind == FieldKind::Text => {
                    column.push_text(text.as_bytes())
                }
                value => column.words.push(scalar_word(value, field.kind)?),
            }
        }
    }
    Some(columns)
}

/// The leading columns packed into one word per element.
struct Packed {
    words: Vec<u64>,
    /// How many low bits of the words are in use.
    bits: u32,
    /// The first column whose order the words do not settle.
    rest: usize,
}

/// Packs as many leading columns as one word holds. A column takes only the
/// bits in which its words differ, and the last one gives the high part of
/// them when not all fit.
fn pack(columns: &[Column<'_>], len: usize) -> Packed {
    let mut packed = Packed {
        words: vec![0; len],
        bits: 0,
        rest: 0,
    };
    for column in columns {
        let least = column.words.iter().copied().min().unwrap_or(0);
        let differing = column
            .words
            .iter()
            .fold(0, |bits, word| bits | (word - least));
        if differing != 0 {
            let low = differing.trailing_zeros();
            let width = 64 - differing.leading_zeros() - low;
            let taken = width.min(64 - packed.bits);
            if taken == 0 {
                return packed;
            }
            let shift = low + width - taken;
            for (word, value) in packed.words.iter_mut().zip(&column.words) {
                // A shift by 64 leaves nothing of an empty word.
                *word = word.checked_shl(taken).unwrap_or(0) | ((value - least) >> shift);
            }
            packed.bits += taken;
            if taken < width {
                return packed;
            }
        }
        if !column.exact {
            return packed;
        }
        packed.rest += 1;
    }
    packed
}

/// The positions of `elements` in the stable order of the fields `spec`
/// lists: entry `k` is the position of the element that sorts `k`th, and
/// `reverse` mirrors the order of unequal elements only. `None` when the
/// elements keep a field in a form this module does not read, and the
/// caller sorts them another way.
pub fn field_order(elements: &ListElements, spec: &str, reverse: bool) -> Option<Vec<i64>> {
    let fields = parse(spec)?;
    let len = elements.len();
    if len < 2 {
        return Some((0..len as i64).collect());
    }
    let columns = read_columns(elements, &fields)?;
    let Packed {
        mut words,
        bits,
        rest,
    } = pack(&columns, len);
    if reverse {
        let used = u64::MAX.checked_shr(64 - bits).unwrap_or(0);
        for word in &mut words {
            *word ^= used;
        }
    }
    let rest = &columns[rest..];
    let position_bits = (len - 1).ilog2() + 1;
    if rest.is_empty() && bits + position_bits <= 64 {
        // The position fits below the fields, so whole words sort.
        for (position, word) in words.iter_mut().enumerate() {
            *word = word.checked_shl(position_bits).unwrap_or(0) | position as u64;
        }
        words.sort_unstable();
        let mask = (1 << position_bits) - 1;
        return Some(words.into_iter().map(|word| (word & mask) as i64).collect());
    }
    let mut order = words.into_iter().zip(0..).collect::<Vec<(u64, usize)>>();
    order.sort_unstable_by(|&(left, left_at), &(right, right_at)| {
        left.cmp(&right)
            .then_with(|| {
                let ordering = rest
                    .iter()
                    .map(|column| column.compare(left_at, right_at))
                    .find(|ordering| ordering.is_ne())
                    .unwrap_or(Ordering::Equal);
                if reverse {
                    ordering.reverse()
                } else {
                    ordering
                }
            })
            .then(left_at.cmp(&right_at))
    });
    Some(
        order
            .into_iter()
            .map(|(_, position)| position as i64)
            .collect(),
    )
}

#[cfg(test)]
#[path = "list_field_sort_tests.rs"]
mod tests;
