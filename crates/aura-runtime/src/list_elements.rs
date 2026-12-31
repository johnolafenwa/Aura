//! Storage for the elements of a `list`.
//!
//! A list whose elements are all of one fixed-width scalar type keeps the
//! scalars themselves: each `int8`..`int64` or `uint8`..`uint64` element
//! in its own width, each `float64` element in 8 bytes, and each `bool` in
//! 1 byte, instead of a whole `Value`. A `list[float32]` keeps 4-byte
//! elements. A list whose elements are all values of a class or tuple type
//! that generated code registered a plain layout for keeps each value's
//! bytes in that layout, one after another (see [`PlainLayout`]). A list of
//! strings can keep the text payloads without their value tags. Other lists
//! keep `Value`s, or each one in a box of its own once generated code
//! lends one (see [`ElementBox`]). The storage follows the elements alone,
//! and moving between the forms loses nothing, so a program cannot observe
//! which one a list uses. Generated code reads and writes the scalar and
//! typed forms in place, and lends the boxes of the boxed form.
//!
//! Heap buffers use [`SharedVec`], so a clone shares the storage and the
//! first write through a shared handle copies it. A short row of boxed
//! elements can keep its handles in the list and copies those on a clone.

use std::borrow::Cow;
use std::collections::TryReserveError;
use std::fmt;

use crate::collection_index::SharedVec;
use crate::integer::{IntegerKind, IntegerRepresentation, IntegerValue};
use crate::native_runtime::{
    plain_layout_for_value, ClassLayout, ElementBox, ElementMut, PlainLayout, TypedFields,
};
use crate::randomness::DeterministicRng;
use crate::runtime_value::{InstanceFields, InstanceValue, Value};
use crate::text::Text;

/// A single byte holding an Aura `bool` (`0` = `false`, `1` = `true`).
/// Backing `list[bool]` with raw bytes prevents undefined behavior if foreign
/// C code writes a non-canonical byte before post-call validation sanitizes it.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BoolByte(u8);

impl BoolByte {
    pub const FALSE: Self = Self(0);
    pub const TRUE: Self = Self(1);

    #[inline]
    pub const fn from_bool(flag: bool) -> Self {
        Self(flag as u8)
    }

    #[inline]
    pub const fn as_bool(self) -> bool {
        self.0 != 0
    }

    #[inline]
    pub const fn raw(self) -> u8 {
        self.0
    }

    /// Normalizes a byte outside `0..=1` to `1` and returns the offending byte.
    #[inline]
    pub fn sanitize(&mut self) -> Option<u8> {
        if self.0 > 1 {
            let bad = self.0;
            self.0 = 1;
            Some(bad)
        } else {
            None
        }
    }
}

#[path = "list_box_storage.rs"]
mod box_storage;
pub use box_storage::BoxList;

/// The elements of a `list`, in one of the forms the module docs describe.
#[derive(Clone)]
pub enum ListElements {
    Values(SharedVec<Value>),
    /// A homogeneous text list keeps only the text payload per entry.
    /// Whole-value edits and loans can still materialize values or boxes.
    Texts(SharedVec<Text>),
    Int64(SharedVec<i64>),
    Float64(SharedVec<f64>),
    Bool(SharedVec<BoolByte>),
    Int8(SharedVec<i8>),
    Int16(SharedVec<i16>),
    /// An int64 snapshot whose values all fit a signed 16-bit word.
    PackedInt64(SharedVec<PackedInt64>),
    Int32(SharedVec<i32>),
    Uint8(SharedVec<u8>),
    Uint16(SharedVec<u16>),
    Uint32(SharedVec<u32>),
    Uint64(SharedVec<u64>),
    /// The elements of a `list[float32]`, 4 bytes each. Only a list whose
    /// element type is `float32` takes this form (see
    /// [`ListElements::narrow_to_float32`]), and storing a float in it rounds
    /// the float to `float32`, as storing it in a `float32` variable does.
    Float32(SharedVec<f32>),
    /// Each element in a box of its own, which generated code lends instead
    /// of copying the element. A list of `Value`s takes this form when
    /// generated code first lends one of its elements (see
    /// [`ListElements::lend`]), and keeps it through edits.
    Boxes(BoxList),
    /// Boxed, so the typed form keeps every list one pointer and a tag.
    Typed(Box<TypedElements>),
    /// Instances of one class kept in place, each in its block's bytes
    /// (see [`InstanceElements`]). Only generated code's appends of new
    /// instances build this form, and every operation other than reading
    /// moves the list to the `Value` form first.
    Instances(Box<InstanceElements>),
}

/// Which form a [`ListElements`] uses. The discriminants are the native
/// list access codes for the same layouts, so a list view converts its form
/// without a table. A typed list names its layout by the layout's access
/// code.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum ListForm {
    Values = 1,
    Int64 = 2,
    Float64 = 3,
    Bool = 4,
    Int8 = 6,
    Int16 = 7,
    Int32 = 8,
    Uint8 = 9,
    Uint16 = 10,
    Uint32 = 11,
    Uint64 = 12,
    Float32 = 13,
    Boxes = 14,
    Typed(u32),
    /// Instances of the class layout whose instance list access code this
    /// is.
    Instances(u32),
    /// Not a native scalar layout. Expose only the length to native code.
    PackedInt64,
    /// A text payload has no scalar access code.
    Texts,
}

impl ListForm {
    /// The native list access code of a list in this form.
    #[inline(always)]
    pub fn access(self) -> u32 {
        match self {
            Self::Typed(access) | Self::Instances(access) => access,
            Self::PackedInt64 | Self::Texts => Self::Values.access(),
            // SAFETY: a `repr(u32)` enum starts every variant with its
            // `u32` discriminant, which is the access code.
            form => unsafe { *std::ptr::from_ref(&form).cast::<u32>() },
        }
    }
}

/// Values of one plain layout, in place: each element takes the layout's
/// stride of words, and the storage holds whole elements only.
#[derive(Clone)]
pub struct TypedElements {
    layout: &'static PlainLayout,
    words: SharedVec<u64>,
}

impl TypedElements {
    fn new(layout: &'static PlainLayout) -> Self {
        Self {
            layout,
            words: SharedVec::new(),
        }
    }

    /// The elements of `values` in `layout`, when every one fits it.
    fn of(layout: &'static PlainLayout, values: &[Value]) -> Option<Self> {
        let mut typed = Self::new(layout);
        for value in values {
            if !layout.fits(value) {
                return None;
            }
            typed.push(value);
        }
        Some(typed)
    }

    pub fn layout(&self) -> &'static PlainLayout {
        self.layout
    }

    /// The elements from `start` up to `end`, which the caller checked
    /// against the length, in storage of their own, as a slice copies them.
    pub fn slice(&self, start: usize, end: usize) -> Self {
        let stride = self.stride();
        Self {
            layout: self.layout,
            words: self.words[start * stride..end * stride].to_vec().into(),
        }
    }

    fn stride(&self) -> usize {
        self.layout.stride_words()
    }

    fn len(&self) -> usize {
        self.words.len() / self.layout.stride()
    }

    /// [`ListElements::adopt_appended`] for this form, out of line for the
    /// same reason as [`Self::view`].
    ///
    /// # Safety
    ///
    /// As for [`ListElements::adopt_appended`].
    #[inline(never)]
    unsafe fn adopt_appended(&mut self, len: usize) {
        if let Some(words) = len.checked_mul(self.stride()) {
            unsafe { adopt_appended(&mut self.words, words) }
        }
    }

    /// [`ListElements::get`] for this form. It stays out of line, so the
    /// scalar forms' reads stay small enough to inline.
    #[inline(never)]
    fn get(&self, index: usize) -> Option<Cow<'_, Value>> {
        (index < self.len()).then(|| Cow::Owned(self.decode(index)))
    }

    /// [`ListElements::view`] for this form. It divides by the stride, so
    /// it stays out of line and the scalar forms' view stays small enough
    /// to inline into every list write.
    #[inline(never)]
    fn view(&self) -> (ListForm, usize, usize, usize) {
        (
            ListForm::Typed(self.layout.access()),
            self.words.as_ptr() as usize,
            self.len(),
            unshared_capacity(&self.words) / self.layout.stride(),
        )
    }

    fn range(&self, index: usize) -> std::ops::Range<usize> {
        index * self.stride()..(index + 1) * self.stride()
    }

    /// Whole records, each padded to the stride of this layout.
    pub(crate) fn words(&self) -> &[u64] {
        &self.words
    }

    /// The words of element `index`, which hold its layout's bytes.
    pub fn element_words(&self, index: usize) -> &[u64] {
        &self.words[self.range(index)]
    }

    fn decode(&self, index: usize) -> Value {
        decode_typed(self.layout, &self.words[self.range(index)])
    }

    /// Encodes a value that fits the layout into `stride` new words.
    fn encoded(&self, value: &Value) -> Vec<u64> {
        let mut words = vec![0; self.stride()];
        // SAFETY: the caller checked that `value` fits, and `words` has
        // room for one element.
        unsafe { self.layout.encode(value, words.as_mut_ptr()) };
        words
    }

    /// The words of an element equal to `needle`, when equal elements have
    /// equal words and `needle` has this layout.
    fn needle_words(&self, needle: &Value) -> Option<Vec<u64>> {
        (self.layout.is_exact() && self.layout.fits(needle)).then(|| self.encoded(needle))
    }

    fn push(&mut self, value: &Value) {
        let encoded = self.encoded(value);
        self.words.extend_from_slice(&encoded);
    }

    /// Appends the element whose words are at `src`.
    ///
    /// # Safety
    ///
    /// `src` is aligned for `u64` and holds a stride of initialized words
    /// that encode a value of this layout.
    unsafe fn push_words(&mut self, src: *const u64) {
        // SAFETY: the caller's contract.
        let words = unsafe { std::slice::from_raw_parts(src, self.stride()) };
        // The first element makes room for four, as a list of scalars
        // starts, so a short list grows once and not at each of its first
        // few elements.
        if self.words.capacity() == 0 {
            self.words.reserve(4 * words.len());
        }
        self.words.extend_from_slice(words);
    }

    /// Overwrites element `index` with the words at `src`.
    ///
    /// # Safety
    ///
    /// As for [`Self::push_words`].
    unsafe fn set_words(&mut self, index: usize, src: *const u64) {
        // SAFETY: the caller's contract.
        let words = unsafe { std::slice::from_raw_parts(src, self.stride()) };
        let range = self.range(index);
        self.words[range].copy_from_slice(words);
    }

    fn replace(&mut self, index: usize, value: &Value) -> Value {
        let previous = self.decode(index);
        let encoded = self.encoded(value);
        let range = self.range(index);
        self.words[range].copy_from_slice(&encoded);
        previous
    }

    fn insert(&mut self, index: usize, value: &Value) {
        let encoded = self.encoded(value);
        let at = index * self.stride();
        self.words.splice(at..at, encoded);
    }

    fn remove(&mut self, index: usize) -> Value {
        let value = self.decode(index);
        self.forget(index);
        value
    }

    /// Takes element `index`, whose words the caller has read, out of the
    /// list. The elements own nothing, so nothing is dropped.
    pub fn forget(&mut self, index: usize) {
        let range = self.range(index);
        self.words.drain(range);
    }

    fn pop(&mut self) -> Option<Value> {
        let last = self.len().checked_sub(1)?;
        let value = self.decode(last);
        self.truncate(last);
        Some(value)
    }

    fn swap(&mut self, first: usize, second: usize) {
        if first == second {
            return;
        }
        let stride = self.stride();
        for word in 0..stride {
            self.words
                .swap(first * stride + word, second * stride + word);
        }
    }

    /// The elements in the order `order` lists their old positions.
    fn permuted(&self, order: impl Iterator<Item = usize>) -> Self {
        let mut words = Vec::with_capacity(self.words.len());
        for index in order {
            words.extend_from_slice(&self.words[self.range(index)]);
        }
        Self {
            layout: self.layout,
            words: words.into(),
        }
    }

    fn truncate(&mut self, len: usize) {
        let words = len * self.stride();
        if words < self.words.len() {
            self.words.truncate(words);
        }
    }
}

/// Instances of one class, in place: each element takes the class layout's
/// stride of words, which hold its block's bytes, and the list owns the
/// field boxes in them. Handles share the storage as the other forms do;
/// the last one drops the boxes, and a write through a shared handle copies
/// the elements, boxes and all, first.
pub struct InstanceElements {
    layout: &'static ClassLayout,
    words: SharedVec<u64>,
}

impl Clone for InstanceElements {
    fn clone(&self) -> Self {
        Self {
            layout: self.layout,
            words: self.words.clone(),
        }
    }
}

impl Drop for InstanceElements {
    fn drop(&mut self) {
        if let Some(words) = std::mem::take(&mut self.words).into_last() {
            drop_instance_words(self.layout, words);
        }
    }
}

/// The instances the first append to a list of instances makes room for:
/// a list a loop builds one match or record at a time is often short, and
/// one with room for eight grows less often than one with room for four.
const INSTANCES_FIRST_ROOM: usize = 8;

/// Drops every instance in `words`, then the words.
fn drop_instance_words(layout: &ClassLayout, mut words: Vec<u64>) {
    let stride = layout.stride_words();
    for element in words.chunks_exact_mut(stride) {
        // SAFETY: each chunk holds one live instance's bytes, and nothing
        // reads them again.
        unsafe { layout.drop_element(element.as_mut_ptr().cast()) };
    }
}

impl InstanceElements {
    pub fn new(layout: &'static ClassLayout) -> Self {
        Self {
            layout,
            words: SharedVec::new(),
        }
    }

    pub fn layout(&self) -> &'static ClassLayout {
        self.layout
    }

    fn stride(&self) -> usize {
        self.layout.stride_words()
    }

    fn len(&self) -> usize {
        self.words.len() / self.stride()
    }

    /// The view of the form. It has no room: generated code reads the
    /// elements in place but never appends or writes one there.
    #[inline(never)]
    fn view(&self) -> (ListForm, usize, usize, usize) {
        (
            ListForm::Instances(self.layout.instance_list_access()),
            self.words.as_ptr() as usize,
            self.len(),
            0,
        )
    }

    /// A copy of element `index`, which is in range.
    #[inline(never)]
    fn decode(&self, index: usize) -> Value {
        let stride = self.stride();
        let element = &self.words[index * stride..(index + 1) * stride];
        // SAFETY: the words hold a live instance's bytes.
        instance_value(self.layout, unsafe {
            TypedFields::from_element(self.layout, element.as_ptr().cast(), true)
        })
    }

    #[inline(never)]
    fn get(&self, index: usize) -> Option<Cow<'_, Value>> {
        (index < self.len()).then(|| Cow::Owned(self.decode(index)))
    }

    /// Field `name` of element `index`, read where it lies: `None` when
    /// the class has no such field, `Some(None)` when `index` is out of
    /// range.
    fn field(&self, index: usize, name: &str) -> Option<Option<Cow<'_, Value>>> {
        let stride = self.stride();
        let Some(element) = self.words.get(index * stride..(index + 1) * stride) else {
            return self.layout.has_field(name).then_some(None);
        };
        // SAFETY: the words hold a live instance's bytes, which the
        // borrow of `self` keeps.
        unsafe { self.layout.element_field(element.as_ptr().cast(), name) }.map(Some)
    }

    /// The words to write, copied first, with copies of their boxes, when
    /// another handle shares them.
    fn words_mut(&mut self) -> &mut Vec<u64> {
        if self.words.is_shared() {
            let stride = self.stride();
            let mut copy = vec![0u64; self.words.len()];
            for (from, to) in self
                .words
                .chunks_exact(stride)
                .zip(copy.chunks_exact_mut(stride))
            {
                // SAFETY: `from` holds a live instance and `to` is dead.
                unsafe {
                    self.layout
                        .clone_element(from.as_ptr().cast(), to.as_mut_ptr().cast())
                };
            }
            let shared = std::mem::replace(&mut self.words, copy.into());
            // The other handles may have dropped since the check.
            if let Some(words) = shared.into_last() {
                drop_instance_words(self.layout, words);
            }
        }
        self.words
            .unshared_mut()
            .expect("a copy of the words is unshared")
    }

    /// Appends the instance whose block bytes lie at `src`, which the list
    /// takes over.
    ///
    /// # Safety
    ///
    /// `src` is aligned for `u64` and holds a stride of words that hold a
    /// live instance of the layout, which nothing else drops or reads.
    pub unsafe fn push_words(&mut self, src: *const u64) {
        let stride = self.stride();
        let words = self.words_mut();
        if words.capacity() == 0 {
            words.reserve(INSTANCES_FIRST_ROOM * stride);
        }
        // SAFETY: the caller's contract.
        words.extend_from_slice(unsafe { std::slice::from_raw_parts(src, stride) });
    }

    /// [`Self::push_words`] for storage no other handle shares, which
    /// returns the address of the first element and the length after the
    /// append. `None`, with nothing appended, for shared storage.
    ///
    /// # Safety
    ///
    /// As for [`Self::push_words`].
    #[inline]
    pub unsafe fn push_unshared(&mut self, src: *const u64) -> Option<(usize, usize)> {
        let stride = self.stride();
        let words = self.words.unshared_mut()?;
        if words.capacity() == 0 {
            words.reserve(INSTANCES_FIRST_ROOM * stride);
        } else {
            words.reserve(stride);
        }
        let len = words.len();
        // SAFETY: the caller's contract, and the storage has room for one
        // more element past its length.
        unsafe {
            std::ptr::copy_nonoverlapping(src, words.as_mut_ptr().add(len), stride);
            words.set_len(len + stride);
        }
        Some((words.as_ptr() as usize, (len + stride) / stride))
    }

    /// Swaps elements `first` and `second`, which are in range, words,
    /// boxes and all.
    fn swap(&mut self, first: usize, second: usize) {
        if first == second {
            return;
        }
        let stride = self.stride();
        let words = self.words_mut();
        let (low, high) = (first.min(second), first.max(second));
        let (head, tail) = words.split_at_mut(high * stride);
        head[low * stride..(low + 1) * stride].swap_with_slice(&mut tail[..stride]);
    }

    /// Moves the last instance out.
    fn pop(&mut self) -> Option<Value> {
        let start = self.words.len().checked_sub(self.stride())?;
        let layout = self.layout;
        let words = self.words_mut();
        // SAFETY: the last words hold one live instance's bytes. They move
        // into the block, and the shorter length forgets them here.
        let typed = unsafe {
            words.set_len(start);
            TypedFields::from_element(layout, words.as_ptr().add(start).cast(), false)
        };
        Some(instance_value(layout, typed))
    }

    /// Moves the first `count` elements to the end of `into`, last one
    /// first. Both lists keep instances of one layout.
    fn turn_over(&mut self, count: usize, into: &mut Self) {
        debug_assert!(std::ptr::eq(self.layout, into.layout));
        let stride = self.stride();
        let words = self.words_mut();
        let into = into.words_mut();
        into.reserve(count * stride);
        for element in words[..count * stride].chunks_exact(stride).rev() {
            into.extend_from_slice(element);
        }
        // The bytes, and with them the instances, are in `into` now.
        words.drain(..count * stride);
    }

    /// Reverses the order of the elements.
    fn reverse(&mut self) {
        let len = self.len();
        for index in 0..len / 2 {
            self.swap(index, len - 1 - index);
        }
    }

    /// The instances, moved out of storage no other handle shares or
    /// copied out of shared storage.
    fn into_values(mut self) -> Vec<Value> {
        if self.words.is_shared() {
            // The copies leave the shared storage to its other handles.
            return (0..self.len()).map(|index| self.decode(index)).collect();
        }
        let layout = self.layout;
        let stride = self.stride();
        let words = std::mem::take(&mut self.words)
            .into_last()
            .expect("an unshared handle is the last one");
        words
            .chunks_exact(stride)
            .map(|element| {
                // SAFETY: each chunk holds one live instance's bytes, which
                // move into the block and are not read again.
                instance_value(layout, unsafe {
                    TypedFields::from_element(layout, element.as_ptr().cast(), false)
                })
            })
            .collect()
    }
}

/// The value of an instance whose fields `typed` holds.
pub(crate) fn instance_value(layout: &'static ClassLayout, typed: TypedFields) -> Value {
    Value::Instance(InstanceValue {
        class_name: layout.runtime_name(),
        fields: InstanceFields::Typed(typed),
    })
}

/// A scalar one of the forms keeps unboxed.
trait Element: Copy + PartialEq {
    /// The value this element stands for.
    fn value(self) -> Value;

    /// The element that stands for `value`, when this form keeps `value`
    /// exactly: the same type, and nothing [`Element::value`] would not
    /// rebuild.
    fn of(value: &Value) -> Option<Self>;

    /// The element equal to `value` as `==` compares, when there is one.
    fn equal_to(value: &Value) -> Option<Self> {
        Self::of(value)
    }
}

/// A space-saving representation of an int64, never a source-level
/// int16. Comparisons, type checks and iteration use int64 semantics.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
#[repr(transparent)]
pub struct PackedInt64(pub(crate) i16);

impl From<PackedInt64> for i128 {
    fn from(value: PackedInt64) -> Self {
        i128::from(value.0)
    }
}

impl Element for PackedInt64 {
    fn value(self) -> Value {
        i64::from(self.0).value()
    }
    fn of(value: &Value) -> Option<Self> {
        i16::try_from(i64::of(value)?).ok().map(Self)
    }
    fn equal_to(value: &Value) -> Option<Self> {
        i16::try_from(i64::equal_to(value)?).ok().map(Self)
    }
}

impl Element for f64 {
    fn value(self) -> Value {
        Value::Float(self)
    }

    fn of(value: &Value) -> Option<Self> {
        match value {
            Value::Float(float) => Some(*float),
            _ => None,
        }
    }
}

impl Element for f32 {
    fn value(self) -> Value {
        Value::Float(f64::from(self))
    }

    /// Any float, rounded: the form only holds `float32` elements.
    fn of(value: &Value) -> Option<Self> {
        match value {
            Value::Float(float) => Some(*float as f32),
            _ => None,
        }
    }

    /// Only a float that is exactly a `float32` equals an element.
    fn equal_to(value: &Value) -> Option<Self> {
        match value {
            Value::Float(float) if f64::from(*float as f32) == *float => Some(*float as f32),
            _ => None,
        }
    }
}

impl Element for BoolByte {
    fn value(self) -> Value {
        Value::Bool(self.as_bool())
    }

    fn of(value: &Value) -> Option<Self> {
        match value {
            Value::Bool(flag) => Some(Self::from_bool(*flag)),
            _ => None,
        }
    }
}

macro_rules! integer_elements {
    ($($ty:ty => $kind:ident, $element:ident => $build:expr;)*) => {$(
        impl Element for $ty {
            #[inline]
            fn value(self) -> Value {
                let $element = self;
                Value::Int($build)
            }

            #[inline]
            fn of(value: &Value) -> Option<Self> {
                let Value::Int(integer) = value else {
                    return None;
                };
                if integer.runtime_kind() != Some(IntegerKind::$kind) {
                    return None;
                }
                // The constructors keep a value at or above zero as
                // `Unsigned` and a negative one as `Signed`, so only that
                // representation is rebuilt exactly.
                match integer.representation() {
                    IntegerRepresentation::Unsigned(value) => <$ty>::try_from(value).ok(),
                    IntegerRepresentation::Signed(value) if value < 0 => {
                        <$ty>::try_from(value).ok()
                    }
                    IntegerRepresentation::Signed(_) => None,
                }
            }

            #[inline]
            fn equal_to(value: &Value) -> Option<Self> {
                match value {
                    Value::Int(integer) => <$ty>::try_from(integer.as_i128()?).ok(),
                    _ => None,
                }
            }
        }
    )*};
}

integer_elements! {
    i64 => Int64, element => IntegerValue::from_i64(element);
    i8 => Int8, element => signed(element.into(), IntegerKind::Int8);
    i16 => Int16, element => signed(element.into(), IntegerKind::Int16);
    i32 => Int32, element => IntegerValue::from_i32(element);
    u8 => Uint8, element => unsigned(element.into(), IntegerKind::Uint8);
    u16 => Uint16, element => unsigned(element.into(), IntegerKind::Uint16);
    u32 => Uint32, element => unsigned(element.into(), IntegerKind::Uint32);
    u64 => Uint64, element => IntegerValue::from_u64(element);
}

fn signed(value: i128, kind: IntegerKind) -> IntegerValue {
    IntegerValue::from_typed_signed(value, kind).expect("every element fits its integer kind")
}

fn unsigned(value: u128, kind: IntegerKind) -> IntegerValue {
    IntegerValue::from_typed_unsigned(value, kind).expect("every element fits its integer kind")
}

/// Matches `$list` against every form, binding the storage to `$values`.
/// `$body` runs once per form that keeps a `SharedVec`, with `$values` a
/// `SharedVec` of that form's element type, `$typed_body` runs for the
/// typed form, with `$typed` its [`TypedElements`], and `$instances_body`
/// for the instance form, with `$instances` its [`InstanceElements`].
macro_rules! each_form {
    (
        $list:expr,
        $values:ident => $body:expr,
        $typed:ident => $typed_body:expr,
        $instances:ident => $instances_body:expr
    ) => {
        match $list {
            ListElements::Values($values) => $body,
            ListElements::Texts($values) => $body,
            ListElements::Int64($values) => $body,
            ListElements::Float64($values) => $body,
            ListElements::Bool($values) => $body,
            ListElements::Int8($values) => $body,
            ListElements::Int16($values) => $body,
            ListElements::PackedInt64($values) => $body,
            ListElements::Int32($values) => $body,
            ListElements::Uint8($values) => $body,
            ListElements::Uint16($values) => $body,
            ListElements::Uint32($values) => $body,
            ListElements::Uint64($values) => $body,
            ListElements::Float32($values) => $body,
            ListElements::Boxes($values) => $body,
            ListElements::Typed($typed) => $typed_body,
            ListElements::Instances($instances) => $instances_body,
        }
    };
}

/// Matches `$list` against the scalar forms, binding the storage to
/// `$values` for `$body`, and runs the arms after it for the `Value`,
/// boxed, and typed forms.
macro_rules! each_scalar_form {
    ($list:expr, $values:ident => $body:expr, $($other:pat => $fallback:expr),+ $(,)?) => {
        match $list {
            ListElements::Int64($values) => $body,
            ListElements::Float64($values) => $body,
            ListElements::Bool($values) => $body,
            ListElements::Int8($values) => $body,
            ListElements::Int16($values) => $body,
            ListElements::PackedInt64($values) => $body,
            ListElements::Int32($values) => $body,
            ListElements::Uint8($values) => $body,
            ListElements::Uint16($values) => $body,
            ListElements::Uint32($values) => $body,
            ListElements::Uint64($values) => $body,
            ListElements::Float32($values) => $body,
            $($other => $fallback,)+
        }
    };
}

/// Matches a pair of lists that use the same scalar form, binding their
/// storage to `$left` and `$right` for `$body`, and runs the arms after it,
/// which may have guards, for any other pair.
macro_rules! same_scalar_forms {
    (
        $pair:expr,
        ($left:ident, $right:ident) => $body:expr,
        $($other:pat $(if $guard:expr)? => $fallback:expr),+ $(,)?
    ) => {
        match $pair {
            (ListElements::Int64($left), ListElements::Int64($right)) => $body,
            (ListElements::Float64($left), ListElements::Float64($right)) => $body,
            (ListElements::Bool($left), ListElements::Bool($right)) => $body,
            (ListElements::Int8($left), ListElements::Int8($right)) => $body,
            (ListElements::Int16($left), ListElements::Int16($right)) => $body,
            (ListElements::PackedInt64($left), ListElements::PackedInt64($right)) => $body,
            (ListElements::Int32($left), ListElements::Int32($right)) => $body,
            (ListElements::Uint8($left), ListElements::Uint8($right)) => $body,
            (ListElements::Uint16($left), ListElements::Uint16($right)) => $body,
            (ListElements::Uint32($left), ListElements::Uint32($right)) => $body,
            (ListElements::Uint64($left), ListElements::Uint64($right)) => $body,
            (ListElements::Float32($left), ListElements::Float32($right)) => $body,
            $($other $(if $guard)? => $fallback,)+
        }
    };
}

/// Appends a copy of the scalars `more` to `values`, reserving the room
/// first so that running out of memory is an error, not an abort.
#[inline]
fn try_extend_scalars<T: Copy>(values: &mut Vec<T>, more: &[T]) -> Result<(), TryReserveError> {
    let (len, count) = (values.len(), more.len());
    values.try_reserve(count)?;
    // SAFETY: `values` has room for `count` more elements past `len`, the
    // elements are plain scalars, and `more` is borrowed apart from the
    // storage `values` owns alone.
    unsafe {
        std::ptr::copy_nonoverlapping(more.as_ptr(), values.as_mut_ptr().add(len), count);
        values.set_len(len + count);
    }
    Ok(())
}

#[inline]
fn unshared_capacity<T>(values: &SharedVec<T>) -> usize {
    if values.is_shared() {
        0
    } else {
        values.capacity()
    }
}

/// [`ListElements::adopt_appended`] for one form.
///
/// # Safety
///
/// As for [`ListElements::adopt_appended`].
#[inline]
unsafe fn adopt_appended<T: Copy>(values: &mut SharedVec<T>, len: usize) {
    if let Some(values) = values.unshared_mut() {
        if len > values.len() && len <= values.capacity() {
            // SAFETY: the caller wrote each element up to `len`.
            unsafe { values.set_len(len) };
        } else if len < values.len() {
            // Generated code popped the elements past `len`.
            values.truncate(len);
        }
    }
}

/// The scalar form that keeps `value` exactly, if any.
fn scalar_form_of(value: &Value) -> Option<ListForm> {
    match value {
        Value::Float(_) => Some(ListForm::Float64),
        Value::Bool(_) => Some(ListForm::Bool),
        Value::Int(integer) => {
            let form = match integer.runtime_kind()? {
                IntegerKind::Int64 => ListForm::Int64,
                IntegerKind::Int8 => ListForm::Int8,
                IntegerKind::Int16 => ListForm::Int16,
                IntegerKind::Int32 => ListForm::Int32,
                IntegerKind::Uint8 => ListForm::Uint8,
                IntegerKind::Uint16 => ListForm::Uint16,
                IntegerKind::Uint32 => ListForm::Uint32,
                IntegerKind::Uint64 => ListForm::Uint64,
                IntegerKind::Int128
                | IntegerKind::IntSize
                | IntegerKind::Uint128
                | IntegerKind::UintSize => return None,
            };
            // A value with a representation the form would not rebuild
            // stays boxed.
            keeps(form, value).then_some(form)
        }
        _ => None,
    }
}

/// Whether `form` keeps `value` exactly.
fn keeps(form: ListForm, value: &Value) -> bool {
    match form {
        ListForm::Values => true,
        ListForm::Texts => matches!(value, Value::String(_)),
        ListForm::Int64 => i64::of(value).is_some(),
        ListForm::Float64 => f64::of(value).is_some(),
        ListForm::Bool => BoolByte::of(value).is_some(),
        ListForm::Int8 => i8::of(value).is_some(),
        ListForm::Int16 => i16::of(value).is_some(),
        ListForm::PackedInt64 => PackedInt64::of(value).is_some(),
        ListForm::Int32 => i32::of(value).is_some(),
        ListForm::Uint8 => u8::of(value).is_some(),
        ListForm::Uint16 => u16::of(value).is_some(),
        ListForm::Uint32 => u32::of(value).is_some(),
        ListForm::Uint64 => u64::of(value).is_some(),
        ListForm::Float32 => f32::equal_to(value).is_some(),
        ListForm::Boxes => true,
        ListForm::Typed(_) | ListForm::Instances(_) => false,
    }
}

/// `values` as one form's elements, when the form keeps every one exactly.
fn collect_form<T: Element>(values: &[Value]) -> Option<SharedVec<T>> {
    values
        .iter()
        .map(T::of)
        .collect::<Option<Vec<_>>>()
        .map(SharedVec::from)
}

/// The most elements a list of values cleared in place keeps room for. A
/// larger list frees its storage, so a big list emptied once does not hold
/// its memory.
const KEPT_ROOM_ON_CLEAR: usize = 1024;

impl ListElements {
    pub(crate) fn texts(values: Vec<Text>) -> Self {
        Self::Texts(values.into())
    }

    pub fn new() -> Self {
        Self::Values(SharedVec::new())
    }

    /// An empty list in `form`, one of the forms an empty list of some
    /// type starts in, with the address that [`Self::view`] shows.
    /// A packed list exposes only its length, so its address is zero.
    /// Other empty lists use the dangling address for the element type.
    #[inline(always)]
    pub fn empty_in(form: ListForm) -> (Self, usize) {
        #[inline(always)]
        fn empty<T>(make: fn(SharedVec<T>) -> ListElements) -> (ListElements, usize) {
            let values = SharedVec::new();
            let address = values.as_ptr() as usize;
            (make(values), address)
        }
        match form {
            ListForm::Int64 => empty(Self::Int64),
            ListForm::Float64 => empty(Self::Float64),
            ListForm::Bool => empty(Self::Bool),
            ListForm::Int8 => empty(Self::Int8),
            ListForm::Int16 => empty(Self::Int16),
            ListForm::PackedInt64 => empty(Self::PackedInt64),
            ListForm::Texts => (Self::Texts(SharedVec::new()), 0),
            ListForm::Int32 => empty(Self::Int32),
            ListForm::Uint8 => empty(Self::Uint8),
            ListForm::Uint16 => empty(Self::Uint16),
            ListForm::Uint32 => empty(Self::Uint32),
            ListForm::Uint64 => empty(Self::Uint64),
            ListForm::Float32 => empty(Self::Float32),
            _ => empty(Self::Values),
        }
    }

    /// Field `name` of element `index` of a list that keeps instances in
    /// place, read without copying the element: `Some(None)` when `index`
    /// is out of range. `None` for any other list, or a name the class
    /// lacks.
    pub fn instance_field(&self, index: usize, name: &str) -> Option<Option<Cow<'_, Value>>> {
        match self {
            Self::Instances(kept) => kept.field(index, name),
            _ => None,
        }
    }

    /// The layout and block of the instance at `index`, when it keeps its
    /// fields in one. The bytes stay valid while the list is borrowed.
    pub fn instance_block(&self, index: usize) -> Option<(&'static ClassLayout, *const u8)> {
        if let Self::Instances(kept) = self {
            let stride = kept.stride();
            let block = kept.words.get(index * stride..(index + 1) * stride)?;
            return Some((kept.layout, block.as_ptr().cast()));
        }
        let Value::Instance(instance) = self.value_at(index)? else {
            return None;
        };
        let typed = instance.fields.typed()?;
        Some((typed.layout(), typed.data().cast_const()))
    }

    /// Moves a list that keeps instances in place to the `Value` form,
    /// which every edit other than an append of a new instance starts
    /// from. Any other list keeps its form.
    #[inline]
    pub fn leave_instances(&mut self) {
        if matches!(self, Self::Instances(_)) {
            self.values_mut();
        }
    }

    /// Appends the instance of `layout` whose block bytes lie at `src`,
    /// which the list takes over. An empty list starts to keep instances
    /// in place, and a list that keeps them in place appends the bytes.
    /// Any other list builds the instance and appends it as [`Self::push`]
    /// does.
    ///
    /// # Safety
    ///
    /// `layout` [`ClassLayout::keeps_in_list`], and `src` is aligned for
    /// `u64` and holds its stride of words, which hold a live instance of
    /// it that nothing else drops or reads.
    pub unsafe fn push_instance(&mut self, layout: &'static ClassLayout, src: *const u64) {
        match self {
            Self::Instances(instances) if std::ptr::eq(instances.layout, layout) => {
                // SAFETY: the caller's contract.
                unsafe { instances.push_words(src) }
            }
            list if list.is_empty() && !matches!(list, Self::Float32(_)) => {
                let mut instances = InstanceElements::new(layout);
                // SAFETY: the caller's contract.
                unsafe { instances.push_words(src) };
                *list = Self::Instances(Box::new(instances));
            }
            list => {
                // SAFETY: the caller's contract; the bytes move into the
                // instance's block.
                let typed = unsafe { TypedFields::from_element(layout, src.cast(), false) };
                list.push(instance_value(layout, typed));
            }
        }
    }

    /// A `list[uint8]` that keeps `bytes` unboxed.
    pub fn from_uint8(bytes: Vec<u8>) -> Self {
        if bytes.is_empty() {
            Self::new()
        } else {
            Self::Uint8(bytes.into())
        }
    }

    /// The elements as bytes, when the list keeps `uint8` elements unboxed.
    pub fn as_uint8(&self) -> Option<&[u8]> {
        match self {
            Self::Uint8(bytes) => Some(bytes),
            _ => None,
        }
    }

    /// A copy of the elements as bytes, when every one is an integer from 0
    /// to 255, whatever form the list keeps them in.
    pub fn to_uint8(&self) -> Option<Vec<u8>> {
        if let Self::Uint8(bytes) = self {
            return Some(bytes.to_vec());
        }
        self.iter()
            .map(|element| match &*element {
                Value::Int(integer) => integer.as_i128().and_then(|byte| u8::try_from(byte).ok()),
                _ => None,
            })
            .collect()
    }

    /// The elements as bytes to change in place, when every one is an
    /// integer from 0 to 255. A list that keeps them another way moves to
    /// the unboxed form first, and storage another list shares is copied.
    pub fn uint8_mut(&mut self) -> Option<&mut [u8]> {
        if !matches!(self, Self::Uint8(_)) {
            let bytes = self.to_uint8()?;
            if bytes.is_empty() {
                return Some(&mut []);
            }
            *self = Self::Uint8(bytes.into());
        }
        match self {
            Self::Uint8(bytes) => Some(&mut bytes[..]),
            _ => None,
        }
    }

    /// The address of the first element, when the list keeps its elements
    /// in the scalar form `form`. The elements are laid out as a C array of
    /// that scalar.
    pub fn scalars(&self, form: ListForm) -> Option<*const u8> {
        (form != ListForm::Texts && self.form() == form).then(|| self.as_ptr() as *const u8)
    }

    /// A list of the same elements in the scalar form `form`, when the form
    /// keeps every one exactly.
    pub fn in_scalar_form(&self, form: ListForm) -> Option<Self> {
        if form == ListForm::Texts {
            return None;
        }
        let mut copy = self.clone();
        if form == ListForm::Float32 {
            copy.narrow_to_float32();
        }
        if let (Self::PackedInt64(values), ListForm::Int64) = (&copy, form) {
            return Some(Self::Int64(values.iter().map(|v| i64::from(v.0)).collect()));
        }
        if copy.form() != form {
            let values: Vec<Value> = self.iter().map(Cow::into_owned).collect();
            copy = Self::collect(form, &values)?;
        }
        Some(copy)
    }

    /// The address of the first element to change in place, when the
    /// scalar form `form` keeps every element exactly. A list that keeps
    /// them another way moves to that form first, and storage another list
    /// shares is copied.
    pub fn scalars_mut(&mut self, form: ListForm) -> Option<*mut u8> {
        if self.form() != form {
            *self = self.in_scalar_form(form)?;
        }
        each_scalar_form!(
            self,
            values => Some(values[..].as_mut_ptr().cast()),
            _ => None,
        )
    }

    /// Sanitizes any non-canonical byte (`> 1`) in a `ListElements::Bool`
    /// storage buffer in place to `1` (`true`), returning the first offending
    /// byte if any was found.
    pub fn sanitize_bool_bytes(&mut self) -> Option<u8> {
        let Self::Bool(values) = self else {
            return None;
        };
        let mut first_bad = None;
        for flag in values.iter_mut() {
            if let Some(bad) = flag.sanitize() {
                if first_bad.is_none() {
                    first_bad = Some(bad);
                }
            }
        }
        first_bad
    }

    /// `values` in `form`, when the form keeps every one exactly.
    fn collect(form: ListForm, values: &[Value]) -> Option<Self> {
        Some(match form {
            ListForm::Values => Self::Values(values.to_vec().into()),
            ListForm::Texts => return None,
            ListForm::Int64 => Self::Int64(collect_form(values)?),
            ListForm::Float64 => Self::Float64(collect_form(values)?),
            ListForm::Bool => Self::Bool(collect_form(values)?),
            ListForm::Int8 => Self::Int8(collect_form(values)?),
            ListForm::Int16 => Self::Int16(collect_form(values)?),
            ListForm::PackedInt64 => Self::PackedInt64(collect_form(values)?),
            ListForm::Int32 => Self::Int32(collect_form(values)?),
            ListForm::Uint8 => Self::Uint8(collect_form(values)?),
            ListForm::Uint16 => Self::Uint16(collect_form(values)?),
            ListForm::Uint32 => Self::Uint32(collect_form(values)?),
            ListForm::Uint64 => Self::Uint64(collect_form(values)?),
            ListForm::Float32 => Self::Float32(collect_form(values)?),
            ListForm::Boxes => Self::Boxes(values.iter().cloned().map(ElementBox::new).collect()),
            ListForm::Typed(_) | ListForm::Instances(_) => return None,
        })
    }

    /// Moves a list whose element type is `float32` to the `Float32` form,
    /// rounding each element, when every element is a float. Any other list
    /// keeps its form.
    pub fn narrow_to_float32(&mut self) {
        let narrowed = match self {
            Self::Float32(_) => return,
            Self::Float64(values) => values.iter().map(|value| *value as f32).collect(),
            Self::Values(values) => match values
                .iter()
                .map(|value| match value {
                    Value::Float(float) => Some(*float as f32),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()
            {
                Some(floats) => floats,
                None => return,
            },
            _ if self.is_empty() => Vec::new(),
            _ => return,
        };
        *self = Self::Float32(narrowed.into());
    }

    #[inline]
    pub fn form(&self) -> ListForm {
        match self {
            Self::Values(_) => ListForm::Values,
            Self::Texts(_) => ListForm::Texts,
            Self::Int64(_) => ListForm::Int64,
            Self::Float64(_) => ListForm::Float64,
            Self::Bool(_) => ListForm::Bool,
            Self::Int8(_) => ListForm::Int8,
            Self::Int16(_) => ListForm::Int16,
            Self::PackedInt64(_) => ListForm::PackedInt64,
            Self::Int32(_) => ListForm::Int32,
            Self::Uint8(_) => ListForm::Uint8,
            Self::Uint16(_) => ListForm::Uint16,
            Self::Uint32(_) => ListForm::Uint32,
            Self::Uint64(_) => ListForm::Uint64,
            Self::Float32(_) => ListForm::Float32,
            Self::Boxes(_) => ListForm::Boxes,
            Self::Typed(typed) => ListForm::Typed(typed.layout.access()),
            Self::Instances(instances) => {
                ListForm::Instances(instances.layout.instance_list_access())
            }
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        // Testing for the typed form first leaves a match whose arms all
        // read a `Vec`'s length the same way, which compiles to one load.
        if let Self::Typed(typed) = self {
            return typed.len();
        }
        each_form!(
            self,
            values => values.len(),
            typed => typed.len(),
            instances => instances.len()
        )
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Whether the list has never had storage of its own and shares none,
    /// so dropping it would free nothing: what a new empty list is until
    /// its first append. The typed and instance forms always hold a block.
    #[inline(always)]
    pub fn holds_nothing(&self) -> bool {
        each_scalar_form!(
            self,
            values => values.holds_nothing(),
            Self::Values(values) => values.holds_nothing(),
            Self::Texts(values) => values.holds_nothing(),
            Self::Boxes(values) => values.holds_nothing(),
            Self::Typed(_) | Self::Instances(_) => false,
        )
    }

    /// The form, the address of the first element, the length, and how
    /// many elements a scalar or typed form has room for when no other list
    /// shares its storage, or 0. Generated code reads the elements in place
    /// and appends while the room lasts.
    #[inline]
    pub fn view(&self) -> (ListForm, usize, usize, usize) {
        #[inline]
        fn scalar<T>(form: ListForm, values: &SharedVec<T>) -> (ListForm, usize, usize, usize) {
            let room = unshared_capacity(values);
            (form, values.as_ptr() as usize, values.len(), room)
        }
        match self {
            Self::Values(values) => (ListForm::Values, values.as_ptr() as usize, values.len(), 0),
            Self::Int64(values) => scalar(ListForm::Int64, values),
            Self::Float64(values) => scalar(ListForm::Float64, values),
            Self::Bool(values) => scalar(ListForm::Bool, values),
            Self::Int8(values) => scalar(ListForm::Int8, values),
            Self::Int16(values) => scalar(ListForm::Int16, values),
            Self::PackedInt64(values) => (ListForm::Values, 0, values.len(), 0),
            Self::Texts(values) => (ListForm::Values, 0, values.len(), 0),
            Self::Int32(values) => scalar(ListForm::Int32, values),
            Self::Uint8(values) => scalar(ListForm::Uint8, values),
            Self::Uint16(values) => scalar(ListForm::Uint16, values),
            Self::Uint32(values) => scalar(ListForm::Uint32, values),
            Self::Uint64(values) => scalar(ListForm::Uint64, values),
            Self::Float32(values) => scalar(ListForm::Float32, values),
            // Generated code reads only boxes no other list shares, so
            // storage another list shares shows as values, which generated
            // code reads through the runtime. Generated code never appends
            // a box, so the room only tells code that changes an element in
            // place that the storage is still unshared: a copy of the list
            // made since takes an access, which takes the room back.
            Self::Boxes(boxes) => {
                let form = if boxes.is_shared() {
                    ListForm::Values
                } else {
                    ListForm::Boxes
                };
                let room = if boxes.is_shared() {
                    0
                } else {
                    boxes.capacity()
                };
                (form, boxes.as_ptr() as usize, boxes.len(), room)
            }
            Self::Typed(typed) => typed.view(),
            Self::Instances(instances) => instances.view(),
        }
    }

    /// Takes in the elements generated code appended past the end of a
    /// scalar or typed form, or drops the ones it popped, so the storage
    /// holds `len` elements. A length that does not fit the storage changes
    /// nothing.
    ///
    /// # Safety
    ///
    /// Every element from the current length up to `len` was written into
    /// this storage's spare room as a valid value of its form.
    #[inline]
    pub unsafe fn adopt_appended(&mut self, len: usize) {
        each_scalar_form!(
            self,
            values => unsafe { adopt_appended(values, len) },
            Self::Values(_) | Self::Boxes(_) | Self::Texts(_) => {},
            Self::Typed(typed) => unsafe { typed.adopt_appended(len) },
            // The form's view has no room, so generated code appends
            // nothing in place.
            Self::Instances(_) => {}
        )
    }

    /// Whether another handle shares this storage.
    pub fn is_shared(&self) -> bool {
        each_form!(
            self,
            values => values.is_shared(),
            typed => typed.words.is_shared(),
            instances => instances.words.is_shared()
        )
    }

    /// The address of the first element. Two lists with the same address
    /// share their storage.
    #[inline]
    pub fn as_ptr(&self) -> usize {
        each_form!(
            self,
            values => values.as_ptr() as usize,
            typed => typed.words.as_ptr() as usize,
            instances => instances.words.as_ptr() as usize
        )
    }

    #[inline]
    pub fn get(&self, index: usize) -> Option<Cow<'_, Value>> {
        each_scalar_form!(
            self,
            values => values.get(index).map(|element| Cow::Owned(element.value())),
            Self::Values(values) => values.get(index).map(Cow::Borrowed),
            Self::Texts(values) => values.get(index).map(|text| Cow::Owned(Value::String(text.clone()))),
            Self::Boxes(boxes) => boxes.get(index).map(|element| Cow::Borrowed(element.value())),
            Self::Typed(typed) => typed.get(index),
            Self::Instances(instances) => instances.get(index),
        )
    }

    /// The element at `index`.
    ///
    /// # Panics
    ///
    /// Panics when `index` is out of range.
    pub fn at(&self, index: usize) -> Cow<'_, Value> {
        match self.get(index) {
            Some(element) => element,
            None => panic!(
                "list index {index} is out of range for length {}",
                self.len()
            ),
        }
    }

    pub fn first(&self) -> Option<Cow<'_, Value>> {
        self.get(0)
    }

    pub fn last(&self) -> Option<Cow<'_, Value>> {
        self.len().checked_sub(1).and_then(|index| self.get(index))
    }

    #[inline]
    pub fn iter(&self) -> Iter<'_> {
        match self {
            Self::Values(values) => Iter::Values(values.iter()),
            Self::Texts(values) => Iter::Texts(values.iter()),
            Self::Int64(values) => Iter::Int64(values.iter()),
            Self::Float64(values) => Iter::Float64(values.iter()),
            Self::Bool(values) => Iter::Bool(values.iter()),
            Self::Int8(values) => Iter::Int8(values.iter()),
            Self::Int16(values) => Iter::Int16(values.iter()),
            Self::PackedInt64(values) => Iter::PackedInt64(values.iter()),
            Self::Int32(values) => Iter::Int32(values.iter()),
            Self::Uint8(values) => Iter::Uint8(values.iter()),
            Self::Uint16(values) => Iter::Uint16(values.iter()),
            Self::Uint32(values) => Iter::Uint32(values.iter()),
            Self::Uint64(values) => Iter::Uint64(values.iter()),
            Self::Float32(values) => Iter::Float32(values.iter()),
            Self::Boxes(boxes) => Iter::Boxes(boxes.iter()),
            Self::Typed(typed) => Iter::Typed {
                layout: typed.layout,
                words: &typed.words,
            },
            Self::Instances(instances) => Iter::Instances {
                layout: instances.layout,
                words: &instances.words,
            },
        }
    }

    /// The elements as a slice of `Value`s, when the list keeps `Value`s.
    #[inline]
    pub fn as_values(&self) -> Option<&[Value]> {
        match self {
            Self::Values(values) => Some(values),
            _ => None,
        }
    }

    /// The `Value`s the list keeps, borrowed in order, when it keeps them
    /// whole (the `Value` and `Boxes` forms). The scalar and typed forms
    /// hold no handle, class instance, or `Array`, so a walk that looks
    /// for those can skip a list when this is `None`.
    #[inline]
    pub fn value_refs(&self) -> Option<ValueRefs<'_>> {
        match self {
            Self::Values(values) => Some(ValueRefs::Values(values.iter())),
            Self::Boxes(boxes) => Some(ValueRefs::Boxes(boxes.iter())),
            _ => None,
        }
    }

    /// Element `index`, borrowed, when the list keeps its elements whole
    /// (see [`Self::value_refs`]).
    #[inline]
    pub fn value_at(&self, index: usize) -> Option<&Value> {
        match self {
            Self::Values(values) => values.get(index),
            Self::Boxes(boxes) => boxes.get(index).map(ElementBox::value),
            _ => None,
        }
    }

    /// Returns the text in place, including when it has no value tag.
    #[inline]
    pub(crate) fn text_at(&self, index: usize) -> Option<&Text> {
        match self {
            Self::Texts(values) => values.get(index),
            _ => match self.value_at(index)? {
                Value::String(text) => Some(text),
                _ => None,
            },
        }
    }

    /// The elements as a `Vec` of `Value`s to edit in place. A list in
    /// another form moves to the `Value` form first and keeps it. Edits of
    /// whole elements have their own methods, which keep the form, and so
    /// do [`Self::get_mut`] and [`Self::last_mut`].
    pub fn values_mut(&mut self) -> &mut Vec<Value> {
        if !matches!(self, Self::Values(_)) {
            *self = Self::Values(std::mem::take(self).into_vec().into());
        }
        match self {
            Self::Values(values) => values,
            _ => unreachable!("the list was moved to the value form"),
        }
    }

    /// Whether the elements are scalars or plain records kept in place,
    /// which hold no box: copying one out and storing it back changes
    /// nothing else.
    pub fn keeps_plain_elements(&self) -> bool {
        !matches!(
            self,
            Self::Values(_) | Self::Texts(_) | Self::Boxes(_) | Self::Instances(_)
        )
    }

    /// Element `index`, to edit inside it. A scalar or typed list moves to
    /// the `Value` form first, and a boxed list keeps its form.
    pub fn get_mut(&mut self, index: usize) -> Option<ElementRefMut<'_>> {
        if index >= self.len() {
            return None;
        }
        if let Self::Boxes(boxes) = self {
            return Some(ElementRefMut::Boxed(boxes[index].value_mut()));
        }
        self.values_mut().get_mut(index).map(ElementRefMut::Value)
    }

    pub fn last_mut(&mut self) -> Option<ElementRefMut<'_>> {
        let last = self.len().checked_sub(1)?;
        self.get_mut(last)
    }

    /// Runs `edit` on the elements as `Value`s, then picks the form again.
    /// Use it for edits that cost a pass over the list anyway.
    pub fn update<R>(&mut self, edit: impl FnOnce(&mut Vec<Value>) -> R) -> R {
        let mut values = std::mem::take(self).into_vec();
        let result = edit(&mut values);
        *self = values.into();
        result
    }

    pub fn to_vec(&self) -> Vec<Value> {
        self.iter().map(Cow::into_owned).collect()
    }

    pub fn into_vec(self) -> Vec<Value> {
        match self {
            Self::Values(values) => values.into_vec(),
            Self::Texts(values) => values.into_vec().into_iter().map(Value::String).collect(),
            Self::Boxes(boxes) => boxes.into_iter().map(ElementBox::into_value).collect(),
            Self::Instances(instances) => instances.into_values(),
            other => other.to_vec(),
        }
    }

    /// The handles of a short boxed row can move into its list on
    /// transfer. Shared storage stays shared.
    pub(crate) fn pack_box_row(&mut self) -> bool {
        match self {
            Self::Boxes(boxes) => boxes.pack(),
            _ => false,
        }
    }

    /// Lends element `index`: the box that holds it, which stays where it
    /// is until the list changes. A list of `Value`s moves its elements
    /// into boxes first, copying them when another list shares the storage,
    /// and a list whose boxes another list shares copies them into boxes of
    /// its own. So a lent box is reached through this list only. Any other
    /// form returns `None`.
    pub fn lend(&mut self, index: usize) -> Option<&ElementBox> {
        match self {
            Self::Values(values) => {
                let boxes = match values.unshared_mut() {
                    Some(values) => std::mem::take(values)
                        .into_iter()
                        .map(ElementBox::new)
                        .collect(),
                    None => values.iter().cloned().map(ElementBox::new).collect(),
                };
                *self = Self::Boxes(boxes);
            }
            // Another list shares the boxes, so this one takes boxes of
            // its own, which only it reaches.
            Self::Boxes(boxes) if boxes.is_shared() => *boxes = boxes.iter().cloned().collect(),
            Self::Instances(_) | Self::Texts(_) => {
                let boxes = std::mem::take(self)
                    .into_vec()
                    .into_iter()
                    .map(ElementBox::new)
                    .collect();
                *self = Self::Boxes(boxes);
            }
            _ => {}
        }
        match self {
            Self::Boxes(boxes) => boxes.get(index),
            _ => None,
        }
    }

    /// Appends an element that is already in a box of its own, which the
    /// list takes over. An empty list, or one that keeps its elements in
    /// boxes, keeps the box; any other form takes the value out of it.
    pub fn push_box(&mut self, element: ElementBox) {
        match self {
            Self::Boxes(boxes) => boxes.growable().push(element),
            _ if self.is_empty() => {
                *self = Self::Boxes(BoxList::Heap(SharedVec::from(vec![element])))
            }
            _ => self.push(element.into_value()),
        }
    }

    /// Removes element `index`, which is in range, in the box a list of
    /// boxes keeps it in. `None`, with the list as it was, for any other
    /// form.
    pub fn remove_box(&mut self, index: usize) -> Option<ElementBox> {
        match self {
            Self::Boxes(boxes) => Some(boxes.growable().remove(index)),
            _ => None,
        }
    }

    #[inline]
    pub fn push(&mut self, value: Value) {
        if let Self::Boxes(boxes) = self {
            boxes.growable().push(ElementBox::new(value));
            return;
        }
        self.leave_instances();
        let pushed = each_scalar_form!(
            &mut *self,
            values => match Element::of(&value) {
                Some(element) => {
                    values.push(element);
                    true
                }
                None => false,
            },
            Self::Texts(values) => {
                if let Value::String(text) = value {
                    values.push(text);
                    return;
                }
                false
            },
            Self::Values(_) | Self::Boxes(_) | Self::Instances(_) => false,
            Self::Typed(typed) => {
                let fits = typed.layout.fits(&value);
                if fits {
                    typed.push(&value);
                }
                fits
            }
        );
        if pushed {
            return;
        }
        if self.is_empty() {
            if let Some(form) = scalar_form_of(&value) {
                *self = Self::collect(form, std::slice::from_ref(&value))
                    .expect("the form keeps the value it was picked for");
                return;
            }
            if let Some(layout) = plain_layout_for_value(&value) {
                let mut typed = TypedElements::new(layout);
                typed.push(&value);
                *self = Self::Typed(Box::new(typed));
                return;
            }
            // An empty `Values` list keeps its capacity, such as after
            // `clear`.
            if !matches!(self, Self::Values(_)) {
                *self = Self::Values(vec![value].into());
                return;
            }
        }
        self.values_mut().push(value);
    }

    /// Appends the plain record whose words are at `src`, as [`Self::push`]
    /// appends the value they hold. A list that keeps values of `layout`,
    /// or an empty one, which starts to, copies the words without building
    /// the value.
    ///
    /// # Safety
    ///
    /// `src` is aligned for `u64` and holds `layout.stride_words()`
    /// initialized words that encode a value of `layout`.
    pub unsafe fn push_plain(&mut self, layout: &'static PlainLayout, src: *const u64) {
        match self {
            Self::Typed(typed) if std::ptr::eq(typed.layout, layout) => {
                // SAFETY: the caller's contract.
                unsafe { typed.push_words(src) }
            }
            list if list.is_empty() => {
                let mut typed = TypedElements::new(layout);
                // SAFETY: the caller's contract.
                unsafe { typed.push_words(src) };
                *list = Self::Typed(Box::new(typed));
            }
            // SAFETY: the caller's contract.
            list => list.push(unsafe { layout.read(src.cast()) }),
        }
    }

    /// [`Self::push_plain`] for a list that keeps values of `layout` in
    /// storage no other list shares, or a list of values that has none
    /// yet, after taking in the length `left`
    /// that generated code left when it appended or popped in place (see
    /// [`Self::adopt_appended`]). Returns the element address, the length
    /// and the room of the list's view. `None`, with the list unchanged,
    /// for any other list.
    ///
    /// # Safety
    ///
    /// As for [`Self::push_plain`] and [`Self::adopt_appended`].
    #[inline]
    pub unsafe fn grow_plain(
        &mut self,
        layout: &'static PlainLayout,
        src: *const u64,
        left: Option<usize>,
    ) -> Option<(usize, usize, usize)> {
        // A list of values with no element yet takes the layout with its
        // first one, as [`Self::push_plain`] gives it. Its view has no
        // room, so generated code left nothing to take in.
        if left.is_none() && matches!(self, Self::Values(values) if values.is_empty()) {
            // The list of values it leaves is dropped as that form alone,
            // with no walk of the others.
            let typed = Self::Typed(Box::new(TypedElements::new(layout)));
            if let Self::Values(values) = std::mem::replace(self, typed) {
                drop(values);
            }
        }
        let Self::Typed(typed) = self else {
            return None;
        };
        if !std::ptr::eq(typed.layout, layout) {
            return None;
        }
        let stride = typed.stride();
        let words = typed.words.unshared_mut()?;
        if let Some(len) = left.and_then(|len| len.checked_mul(stride)) {
            if len > words.len() && len <= words.capacity() {
                // SAFETY: the caller's contract.
                unsafe { words.set_len(len) };
            } else {
                words.truncate(len);
            }
        }
        if words.capacity() == 0 {
            // The first storage is made at its size, with no growth.
            *words = Vec::with_capacity(4 * stride);
        }
        // SAFETY: the caller's contract.
        words.extend_from_slice(unsafe { std::slice::from_raw_parts(src, stride) });
        Some((
            words.as_ptr() as usize,
            words.len() / stride,
            words.capacity() / stride,
        ))
    }

    /// Inserts the plain record whose words are at `src` before element
    /// `index`, which is at most the length, as [`Self::insert`] does with
    /// the value they hold.
    ///
    /// # Safety
    ///
    /// As for [`Self::push_plain`].
    pub unsafe fn insert_plain(
        &mut self,
        index: usize,
        layout: &'static PlainLayout,
        src: *const u64,
    ) {
        match self {
            Self::Typed(typed) if std::ptr::eq(typed.layout, layout) => {
                let stride = typed.stride();
                let at = index * stride;
                // SAFETY: the caller's contract.
                let words = unsafe { std::slice::from_raw_parts(src, stride) };
                typed.words.splice(at..at, words.iter().copied());
            }
            // SAFETY: the caller's contract.
            list if index == list.len() => unsafe { list.push_plain(layout, src) },
            // SAFETY: the caller's contract.
            list => list.insert(index, unsafe { layout.read(src.cast()) }),
        }
    }

    /// Replaces element `index`, which is in range, with the plain record
    /// whose words are at `src`, as [`Self::replace`] does with the value
    /// they hold.
    ///
    /// # Safety
    ///
    /// As for [`Self::push_plain`].
    pub unsafe fn replace_plain(
        &mut self,
        index: usize,
        layout: &'static PlainLayout,
        src: *const u64,
    ) {
        match self {
            Self::Typed(typed) if std::ptr::eq(typed.layout, layout) => {
                // SAFETY: the caller's contract, and `index` is in range.
                unsafe { typed.set_words(index, src) }
            }
            list => {
                // SAFETY: the caller's contract.
                list.replace(index, unsafe { layout.read(src.cast()) });
            }
        }
    }

    pub fn pop(&mut self) -> Option<Value> {
        each_scalar_form!(
            self,
            values => values.pop().map(Element::value),
            Self::Values(values) => values.pop(),
            Self::Texts(values) => values.pop().map(Value::String),
            Self::Boxes(boxes) => boxes.growable().pop().map(ElementBox::into_value),
            Self::Typed(typed) => typed.pop(),
            Self::Instances(instances) => instances.pop(),
        )
    }

    /// Replaces the element at `index` and returns the previous one.
    ///
    /// # Panics
    ///
    /// Panics when `index` is out of range.
    pub fn replace(&mut self, index: usize, value: Value) -> Value {
        assert!(
            index < self.len(),
            "list replace index {index} is out of range for length {}",
            self.len()
        );
        let replaced = each_scalar_form!(
            &mut *self,
            values => Element::of(&value)
                .map(|element| std::mem::replace(&mut values[index], element).value()),
            Self::Values(_) => None,
            Self::Texts(values) => {
                if let Value::String(text) = value {
                    return Value::String(std::mem::replace(&mut values[index], text));
                }
                None
            },
            Self::Boxes(boxes) => {
                return std::mem::replace(&mut boxes[index], ElementBox::new(value)).into_value()
            },
            Self::Typed(typed) => typed
                .layout
                .fits(&value)
                .then(|| typed.replace(index, &value)),
            Self::Instances(_) => None,
        );
        match replaced {
            Some(previous) => previous,
            None => std::mem::replace(&mut self.values_mut()[index], value),
        }
    }

    /// Inserts `value` before `index`.
    ///
    /// # Panics
    ///
    /// Panics when `index` is past the end.
    pub fn insert(&mut self, index: usize, value: Value) {
        assert!(
            index <= self.len(),
            "list insert index {index} is out of range for length {}",
            self.len()
        );
        let inserted = each_scalar_form!(
            &mut *self,
            values => match Element::of(&value) {
                Some(element) => {
                    values.insert(index, element);
                    true
                }
                None => false,
            },
            Self::Values(_) | Self::Instances(_) => false,
            Self::Texts(values) => {
                if let Value::String(text) = value {
                    values.insert(index, text);
                    return;
                }
                false
            },
            Self::Boxes(boxes) => {
                boxes.growable().insert(index, ElementBox::new(value));
                return;
            },
            Self::Typed(typed) => {
                let fits = typed.layout.fits(&value);
                if fits {
                    typed.insert(index, &value);
                }
                fits
            }
        );
        if inserted {
            return;
        }
        if self.is_empty() {
            self.push(value);
        } else {
            self.values_mut().insert(index, value);
        }
    }

    /// Removes and returns the element at `index`.
    ///
    /// # Panics
    ///
    /// Panics when `index` is out of range.
    pub fn remove(&mut self, index: usize) -> Value {
        let len = self.len();
        assert!(
            index < len,
            "list remove index {index} is out of range for length {len}"
        );
        if index + 1 == len {
            return self.pop().expect("the list is not empty");
        }
        self.leave_instances();
        each_scalar_form!(
            self,
            values => values.remove(index).value(),
            Self::Values(values) => values.remove(index),
            Self::Texts(values) => Value::String(values.remove(index)),
            Self::Boxes(boxes) => boxes.growable().remove(index).into_value(),
            Self::Typed(typed) => typed.remove(index),
            Self::Instances(_) => unreachable!("the list left the instance form"),
        )
    }

    /// Swaps two elements. A list that keeps instances in place swaps
    /// their words, so a sort keeps the form.
    pub fn swap(&mut self, first: usize, second: usize) {
        each_form!(
            self,
            values => values.swap(first, second),
            typed => {
                assert!(
                    first.max(second) < typed.len(),
                    "list swap index is out of range for length {}",
                    typed.len()
                );
                typed.swap(first, second)
            },
            instances => {
                assert!(
                    first.max(second) < instances.len(),
                    "list swap index is out of range for length {}",
                    instances.len()
                );
                instances.swap(first, second)
            }
        )
    }

    pub fn reverse(&mut self) {
        each_form!(
            self,
            values => values.reverse(),
            typed => **typed = typed.permuted((0..typed.len()).rev()),
            instances => instances.reverse()
        )
    }

    /// Keeps the elements at positions `0, stride, 2 * stride, ...`.
    pub fn keep_every(&mut self, stride: usize) {
        self.leave_instances();
        let len = self.len();
        each_form!(
            self,
            values => {
                let mut position = 0;
                values.retain(|_| {
                    let keep = position % stride == 0;
                    position += 1;
                    keep
                })
            },
            typed => **typed = typed.permuted((0..len).step_by(stride)),
            _instances => unreachable!("the list left the instance form")
        )
    }

    pub fn clear(&mut self) {
        // An unshared list of values with modest room keeps it, as a
        // `Vec`'s clear does, so a list a loop empties and fills again (a
        // line of words) grows its storage once rather than for each fill.
        if let Self::Values(values) = self {
            if let Some(values) = values.unshared_mut() {
                if values.capacity() <= KEPT_ROOM_ON_CLEAR {
                    values.clear();
                    return;
                }
            }
        }
        // A fresh empty list drops shared storage without copying it.
        *self = Self::new();
    }

    /// Empties a list of unboxed scalars whose storage no other list
    /// shares and has room for at most `max_room` elements, keeping the
    /// storage, and returns the storage's address and its room. `None`,
    /// with the list unchanged, for any other list, and for one with no
    /// storage.
    #[inline]
    pub fn empty_unshared_scalars(&mut self, max_room: usize) -> Option<(usize, usize)> {
        each_scalar_form!(
            self,
            values => {
                let values = values.unshared_mut()?;
                let room = values.capacity();
                if room == 0 || room > max_room {
                    return None;
                }
                values.clear();
                Some((values.as_ptr() as usize, room))
            },
            Self::Values(_) | Self::Texts(_) | Self::Boxes(_) | Self::Typed(_) | Self::Instances(_) => None
        )
    }

    pub fn truncate(&mut self, len: usize) {
        if len >= self.len() {
            return;
        }
        self.leave_instances();
        each_form!(
            self,
            values => values.truncate(len),
            typed => typed.truncate(len),
            _instances => unreachable!("the list left the instance form")
        )
    }

    /// Appends every element of `other`.
    pub fn append(&mut self, other: ListElements) {
        // An empty `list[float32]` keeps its form, so the floats it takes in
        // are rounded below.
        if self.is_empty() && !matches!(self, Self::Float32(_)) {
            *self = other;
            return;
        }
        same_scalar_forms!(
            (&mut *self, other),
            (values, more) => values.extend_from_slice(&more),
            (Self::Boxes(boxes), Self::Boxes(more)) => boxes.growable().extend(more),
            (Self::Texts(values), Self::Texts(more)) => values.extend(more.into_vec()),
            (Self::Typed(typed), Self::Typed(more)) if std::ptr::eq(typed.layout, more.layout) => {
                typed.words.extend_from_slice(&more.words)
            },
            (list, other) => {
                for value in other {
                    list.push(value);
                }
            }
        )
    }

    /// Appends a copy of every element of `other` when both lists hold the
    /// same scalar form and this one is not empty, and returns whether it
    /// did. `other` keeps its elements and its storage. The room is
    /// reserved first, as [`Self::try_append`] reserves it, so that a list
    /// too large for the memory left is an error, not an abort.
    pub fn append_scalars_from(&mut self, other: &ListElements) -> Result<bool, TryReserveError> {
        if self.is_empty() {
            return Ok(false);
        }
        same_scalar_forms!(
            (&mut *self, other),
            (values, more) => {
                try_extend_scalars(values, more)?;
                Ok(true)
            },
            _ => Ok(false)
        )
    }

    /// [`Self::append`], with the room for `other` reserved first so that
    /// a list too large for the memory left is an error, not an abort.
    pub fn try_append(&mut self, other: ListElements) -> Result<(), TryReserveError> {
        if !self.is_empty() {
            self.try_reserve(other.len())?;
        }
        self.append(other);
        Ok(())
    }

    /// Removes the elements in `start..end` and returns them as a list.
    ///
    /// # Panics
    ///
    /// Panics when the range is out of order or past the end.
    pub fn take_range(&mut self, start: usize, end: usize) -> ListElements {
        assert!(
            start <= end && end <= self.len(),
            "list range {start}..{end} is out of range for length {}",
            self.len()
        );
        self.leave_instances();
        match self {
            Self::Values(values) => Self::from(values.drain(start..end).collect::<Vec<_>>()),
            Self::Texts(values) => Self::Texts(values.drain(start..end).collect()),
            Self::Int64(values) => Self::Int64(values.drain(start..end).collect()),
            Self::Float64(values) => Self::Float64(values.drain(start..end).collect()),
            Self::Bool(values) => Self::Bool(values.drain(start..end).collect()),
            Self::Int8(values) => Self::Int8(values.drain(start..end).collect()),
            Self::Int16(values) => Self::Int16(values.drain(start..end).collect()),
            Self::PackedInt64(values) => Self::PackedInt64(values.drain(start..end).collect()),
            Self::Int32(values) => Self::Int32(values.drain(start..end).collect()),
            Self::Uint8(values) => Self::Uint8(values.drain(start..end).collect()),
            Self::Uint16(values) => Self::Uint16(values.drain(start..end).collect()),
            Self::Uint32(values) => Self::Uint32(values.drain(start..end).collect()),
            Self::Uint64(values) => Self::Uint64(values.drain(start..end).collect()),
            Self::Float32(values) => Self::Float32(values.drain(start..end).collect()),
            Self::Boxes(boxes) => Self::Boxes(boxes.growable().drain(start..end).collect()),
            Self::Typed(typed) => {
                let stride = typed.stride();
                Self::Typed(Box::new(TypedElements {
                    layout: typed.layout,
                    words: typed.words.drain(start * stride..end * stride).collect(),
                }))
            }
            Self::Instances(_) => unreachable!("the list left the instance form"),
        }
    }

    /// Moves the first `count` elements to the end of `into`, last one
    /// first, as popping each would after the others were set aside. No
    /// element is copied or dropped.
    ///
    /// # Panics
    ///
    /// Panics when `count` is past the end.
    pub fn turn_over(&mut self, count: usize, into: &mut ListElements) {
        assert!(count <= self.len(), "the list holds {count} elements");
        if let Self::Instances(instances) = self {
            if into.is_empty() && !matches!(into, Self::Instances(_)) {
                *into = Self::Instances(Box::new(InstanceElements::new(instances.layout)));
            }
            if let Self::Instances(into) = into {
                if std::ptr::eq(into.layout, instances.layout) {
                    instances.turn_over(count, into);
                    return;
                }
            }
        }
        same_scalar_forms!(
            (&mut *self, &mut *into),
            (values, into) => {
                into.extend(values[..count].iter().rev().copied());
                values.drain(..count);
            },
            (values, into) => {
                let mut taken = values.take_range(0, count);
                taken.reverse();
                into.append(taken);
            },
        )
    }

    /// Inserts every element of `other` before `index`.
    ///
    /// # Panics
    ///
    /// Panics when `index` is past the end.
    pub fn insert_all(&mut self, index: usize, other: ListElements) {
        assert!(
            index <= self.len(),
            "list insert index {index} is out of range for length {}",
            self.len()
        );
        if other.is_empty() {
            return;
        }
        if self.is_empty() {
            *self = other;
            return;
        }
        same_scalar_forms!(
            (&mut *self, other),
            (values, more) => {
                values.splice(index..index, more.iter().copied());
            },
            (Self::Boxes(boxes), Self::Boxes(more)) => {
                boxes.growable().splice(index..index, more);
            },
            (Self::Typed(typed), Self::Typed(more)) if std::ptr::eq(typed.layout, more.layout) => {
                let at = index * typed.stride();
                typed.words.splice(at..at, more.words.iter().copied());
            },
            (list, other) => {
                list.update(|values| {
                    values.splice(index..index, other);
                });
            }
        )
    }

    pub fn capacity(&self) -> usize {
        each_form!(
            self,
            values => values.capacity(),
            typed => typed.words.capacity() / typed.layout.stride(),
            instances => instances.words.capacity() / instances.stride()
        )
    }

    pub fn try_reserve(&mut self, additional: usize) -> Result<(), TryReserveError> {
        each_form!(
            self,
            values => values.try_reserve(additional),
            typed => {
                let stride = typed.stride();
                typed.words.try_reserve(additional.saturating_mul(stride))
            },
            instances => {
                let stride = instances.stride();
                instances
                    .words_mut()
                    .try_reserve(additional.saturating_mul(stride))
            }
        )
    }

    /// Shuffles the elements in place with `rng`.
    pub fn shuffle(&mut self, rng: &mut DeterministicRng) {
        self.leave_instances();
        each_form!(
            self,
            values => rng.shuffle(values),
            typed => {
                // The same draws as shuffling the elements themselves.
                let mut order = (0..typed.len()).collect::<Vec<_>>();
                rng.shuffle(&mut order);
                **typed = typed.permuted(order.into_iter());
            },
            _instances => unreachable!("the list left the instance form")
        )
    }

    pub fn contains(&self, needle: &Value) -> bool {
        let found = each_scalar_form!(
            self,
            values => Element::equal_to(needle).map(|element| values.contains(&element)),
            Self::Values(_) | Self::Boxes(_) | Self::Typed(_) | Self::Instances(_) => None,
            Self::Texts(values) => Some(matches!(needle, Value::String(s) if values.contains(s))),
        );
        found.unwrap_or_else(|| self.position_of(needle).is_some())
    }

    /// The index of the first element equal to `needle`.
    pub fn position_of(&self, needle: &Value) -> Option<usize> {
        each_scalar_form!(
            self,
            values => first_equal(values, &Element::equal_to(needle)?),
            Self::Texts(values) => match needle {
                Value::String(text) => values.iter().position(|value| value == text),
                _ => None,
            },
            Self::Typed(typed) => match typed.needle_words(needle) {
                Some(words) => typed
                    .words
                    .chunks_exact(words.len())
                    .position(|element| *element == *words),
                None => self.iter().position(|element| *element == *needle),
            },
            Self::Values(_) | Self::Boxes(_) | Self::Instances(_) => {
                self.iter().position(|element| *element == *needle)
            },
        )
    }

    /// How many elements equal `needle`.
    pub fn count_of(&self, needle: &Value) -> usize {
        let count = each_scalar_form!(
            self,
            values => Element::equal_to(needle).map(|needle| count_equal(values, &needle)),
            Self::Texts(values) => match needle {
                Value::String(text) => Some(count_equal(values, text)),
                _ => None,
            },
            Self::Typed(typed) => {
                return match typed.needle_words(needle) {
                    Some(words) => typed
                        .words
                        .chunks_exact(words.len())
                        .filter(|element| **element == *words)
                        .count(),
                    None => self.iter().filter(|element| **element == *needle).count(),
                };
            },
            Self::Values(_) | Self::Boxes(_) | Self::Instances(_) => {
                return self.iter().filter(|element| **element == *needle).count();
            },
        );
        // A scalar of another kind equals no element.
        count.unwrap_or(0)
    }
}

/// An element to edit inside: a `Value` in the list's storage, or one in a
/// box of its own, whose list view follows the edit when this drops.
pub enum ElementRefMut<'a> {
    Value(&'a mut Value),
    Boxed(ElementMut<'a>),
}

impl std::ops::Deref for ElementRefMut<'_> {
    type Target = Value;

    fn deref(&self) -> &Value {
        match self {
            Self::Value(value) => value,
            Self::Boxed(element) => element,
        }
    }
}

impl std::ops::DerefMut for ElementRefMut<'_> {
    fn deref_mut(&mut self) -> &mut Value {
        match self {
            Self::Value(value) => value,
            Self::Boxed(element) => element,
        }
    }
}

/// The index of the first element equal to `needle`. A block is tested
/// without a branch for each element, so the compiler compares several at
/// once.
fn first_equal<T: PartialEq>(values: &[T], needle: &T) -> Option<usize> {
    const BLOCK: usize = 64;
    let block = values.chunks(BLOCK).position(|block| {
        block
            .iter()
            .fold(false, |found, value| found | (value == needle))
    })?;
    let start = block * BLOCK;
    let within = values[start..].iter().position(|value| value == needle)?;
    Some(start + within)
}

/// How many of `values` equal `needle`.
fn count_equal<T: PartialEq>(values: &[T], needle: &T) -> usize {
    values
        .iter()
        .map(|value| usize::from(value == needle))
        .sum()
}

impl Default for ListElements {
    fn default() -> Self {
        Self::new()
    }
}

impl From<Vec<Value>> for ListElements {
    /// Keeps the scalars when every element fits one scalar form, and the
    /// values in place when every one fits one registered plain layout.
    fn from(values: Vec<Value>) -> Self {
        if let Some(list) = values
            .first()
            .and_then(scalar_form_of)
            .and_then(|form| Self::collect(form, &values))
        {
            return list;
        }
        let typed = values
            .first()
            .and_then(plain_layout_for_value)
            .and_then(|layout| TypedElements::of(layout, &values));
        if let Some(typed) = typed {
            return Self::Typed(Box::new(typed));
        }
        Self::Values(values.into())
    }
}

impl From<SharedVec<Value>> for ListElements {
    fn from(values: SharedVec<Value>) -> Self {
        Self::from(values.into_vec())
    }
}

impl FromIterator<Value> for ListElements {
    fn from_iter<I: IntoIterator<Item = Value>>(values: I) -> Self {
        Self::from(values.into_iter().collect::<Vec<_>>())
    }
}

impl PartialEq for ListElements {
    fn eq(&self, other: &Self) -> bool {
        same_scalar_forms!(
            (self, other),
            (left, right) => left[..] == right[..],
            // No pointer shortcut: a list holding NaN is not equal to itself.
            _ => {
                self.len() == other.len()
                    && self
                        .iter()
                        .zip(other.iter())
                        .all(|(left, right)| left == right)
            }
        )
    }
}

impl PartialEq<Vec<Value>> for ListElements {
    fn eq(&self, other: &Vec<Value>) -> bool {
        self.len() == other.len()
            && self
                .iter()
                .zip(other.iter())
                .all(|(left, right)| *left == *right)
    }
}

impl fmt::Debug for ListElements {
    /// Matches the `SharedVec` the list held before the scalar forms, so
    /// debug output does not depend on the form.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        struct Elements<'a>(&'a ListElements);
        impl fmt::Debug for Elements<'_> {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.debug_list().entries(self.0.iter()).finish()
            }
        }
        formatter
            .debug_tuple("SharedVec")
            .field(&Elements(self))
            .finish()
    }
}

/// The elements of a list in order, each borrowed from `Value` storage or
/// built from a scalar.
#[derive(Clone)]
pub enum Iter<'a> {
    Values(std::slice::Iter<'a, Value>),
    Int64(std::slice::Iter<'a, i64>),
    Float64(std::slice::Iter<'a, f64>),
    Bool(std::slice::Iter<'a, BoolByte>),
    Int8(std::slice::Iter<'a, i8>),
    Int16(std::slice::Iter<'a, i16>),
    PackedInt64(std::slice::Iter<'a, PackedInt64>),
    Texts(std::slice::Iter<'a, Text>),
    Int32(std::slice::Iter<'a, i32>),
    Uint8(std::slice::Iter<'a, u8>),
    Uint16(std::slice::Iter<'a, u16>),
    Uint32(std::slice::Iter<'a, u32>),
    Uint64(std::slice::Iter<'a, u64>),
    Float32(std::slice::Iter<'a, f32>),
    Boxes(std::slice::Iter<'a, ElementBox>),
    /// The words of the elements left, whole elements only.
    Typed {
        layout: &'static PlainLayout,
        words: &'a [u64],
    },
    /// The words of the instances left, whole elements only.
    Instances {
        layout: &'static ClassLayout,
        words: &'a [u64],
    },
}

/// A copy of the instance one element's words hold, out of line as
/// [`decode_typed`] is.
#[inline(never)]
fn decode_instance(layout: &'static ClassLayout, words: &[u64]) -> Value {
    // SAFETY: an instance list's words hold whole live instances.
    instance_value(layout, unsafe {
        TypedFields::from_element(layout, words.as_ptr().cast(), true)
    })
}

/// The value one typed element's words hold. Decoding builds a `Value`, so
/// it stays out of line and the other forms' steps stay small.
#[inline(never)]
fn decode_typed(layout: &PlainLayout, words: &[u64]) -> Value {
    // SAFETY: a typed list's words hold whole elements its layout wrote.
    unsafe { layout.decode(words.as_ptr()) }
}

/// Matches `$iter` against every scalar iterator, binding it to
/// `$values`, and runs the arms after it for the `Value` and typed
/// iterators.
macro_rules! each_scalar_iter {
    ($iter:expr, $values:ident => $body:expr, $($other:pat => $fallback:expr),+ $(,)?) => {
        match $iter {
            Iter::Int64($values) => $body,
            Iter::Float64($values) => $body,
            Iter::Bool($values) => $body,
            Iter::Int8($values) => $body,
            Iter::Int16($values) => $body,
            Iter::PackedInt64($values) => $body,
            Iter::Int32($values) => $body,
            Iter::Uint8($values) => $body,
            Iter::Uint16($values) => $body,
            Iter::Uint32($values) => $body,
            Iter::Uint64($values) => $body,
            Iter::Float32($values) => $body,
            $($other => $fallback,)+
        }
    };
}

impl<'a> Iterator for Iter<'a> {
    type Item = Cow<'a, Value>;

    #[inline(always)]
    fn next(&mut self) -> Option<Self::Item> {
        each_scalar_iter!(
            self,
            values => values.next().map(|element| Cow::Owned(element.value())),
            Self::Values(values) => values.next().map(Cow::Borrowed),
            Self::Texts(values) => values.next().map(|text| Cow::Owned(Value::String(text.clone()))),
            Self::Boxes(boxes) => boxes.next().map(|element| Cow::Borrowed(element.value())),
            Self::Typed { layout, words } => {
                if words.is_empty() {
                    return None;
                }
                let (first, rest) = words.split_at(layout.stride_words());
                *words = rest;
                Some(Cow::Owned(decode_typed(layout, first)))
            },
            Self::Instances { layout, words } => {
                if words.is_empty() {
                    return None;
                }
                let (first, rest) = words.split_at(layout.stride_words());
                *words = rest;
                Some(Cow::Owned(decode_instance(layout, first)))
            }
        )
    }

    /// Skips `n` elements without building them, so `skip` on a long list
    /// costs one step.
    #[inline]
    fn nth(&mut self, n: usize) -> Option<Self::Item> {
        each_scalar_iter!(
            self,
            values => values.nth(n).map(|element| Cow::Owned(element.value())),
            Self::Values(values) => values.nth(n).map(Cow::Borrowed),
            Self::Texts(values) => values.nth(n).map(|text| Cow::Owned(Value::String(text.clone()))),
            Self::Boxes(boxes) => boxes.nth(n).map(|element| Cow::Borrowed(element.value())),
            Self::Typed { layout, words } => {
                let skipped = n.saturating_mul(layout.stride_words()).min(words.len());
                *words = &words[skipped..];
                self.next()
            },
            Self::Instances { layout, words } => {
                let skipped = n.saturating_mul(layout.stride_words()).min(words.len());
                *words = &words[skipped..];
                self.next()
            }
        )
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        let len = self.len();
        (len, Some(len))
    }
}

impl DoubleEndedIterator for Iter<'_> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        each_scalar_iter!(
            self,
            values => values.next_back().map(|element| Cow::Owned(element.value())),
            Self::Values(values) => values.next_back().map(Cow::Borrowed),
            Self::Texts(values) => values.next_back().map(|text| Cow::Owned(Value::String(text.clone()))),
            Self::Boxes(boxes) => boxes
                .next_back()
                .map(|element| Cow::Borrowed(element.value())),
            Self::Typed { layout, words } => {
                if words.is_empty() {
                    return None;
                }
                let (rest, last) = words.split_at(words.len() - layout.stride_words());
                *words = rest;
                Some(Cow::Owned(decode_typed(layout, last)))
            },
            Self::Instances { layout, words } => {
                if words.is_empty() {
                    return None;
                }
                let (rest, last) = words.split_at(words.len() - layout.stride_words());
                *words = rest;
                Some(Cow::Owned(decode_instance(layout, last)))
            }
        )
    }

    fn nth_back(&mut self, n: usize) -> Option<Self::Item> {
        each_scalar_iter!(
            self,
            values => values.nth_back(n).map(|element| Cow::Owned(element.value())),
            Self::Values(values) => values.nth_back(n).map(Cow::Borrowed),
            Self::Texts(values) => values.nth_back(n).map(|text| Cow::Owned(Value::String(text.clone()))),
            Self::Boxes(boxes) => boxes.nth_back(n).map(|element| Cow::Borrowed(element.value())),
            Self::Typed { layout, words } => {
                let skipped = n.saturating_mul(layout.stride_words()).min(words.len());
                *words = &words[..words.len() - skipped];
                self.next_back()
            },
            Self::Instances { layout, words } => {
                let skipped = n.saturating_mul(layout.stride_words()).min(words.len());
                *words = &words[..words.len() - skipped];
                self.next_back()
            }
        )
    }
}

impl ExactSizeIterator for Iter<'_> {
    #[inline]
    fn len(&self) -> usize {
        each_scalar_iter!(
            self,
            values => values.len(),
            Self::Values(values) => values.len(),
            Self::Texts(values) => values.len(),
            Self::Boxes(boxes) => boxes.len(),
            Self::Typed { layout, words } => words.len() / layout.stride(),
            Self::Instances { layout, words } => words.len() / layout.stride_words(),
        )
    }
}

/// The `Value`s a list keeps whole, borrowed in order (see
/// [`ListElements::value_refs`]).
#[derive(Clone)]
pub enum ValueRefs<'a> {
    Values(std::slice::Iter<'a, Value>),
    Boxes(std::slice::Iter<'a, ElementBox>),
}

impl Default for ValueRefs<'_> {
    /// No values, for a list that keeps none whole.
    fn default() -> Self {
        Self::Values([].iter())
    }
}

impl<'a> Iterator for ValueRefs<'a> {
    type Item = &'a Value;

    #[inline]
    fn next(&mut self) -> Option<&'a Value> {
        match self {
            Self::Values(values) => values.next(),
            Self::Boxes(boxes) => boxes.next().map(ElementBox::value),
        }
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        let len = self.len();
        (len, Some(len))
    }
}

impl DoubleEndedIterator for ValueRefs<'_> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        match self {
            Self::Values(values) => values.next_back(),
            Self::Boxes(boxes) => boxes.next_back().map(ElementBox::value),
        }
    }
}

impl ExactSizeIterator for ValueRefs<'_> {
    #[inline]
    fn len(&self) -> usize {
        match self {
            Self::Values(values) => values.len(),
            Self::Boxes(boxes) => boxes.len(),
        }
    }
}

impl<'a> IntoIterator for &'a ListElements {
    type Item = Cow<'a, Value>;
    type IntoIter = Iter<'a>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl IntoIterator for ListElements {
    type Item = Value;
    type IntoIter = std::vec::IntoIter<Value>;

    fn into_iter(self) -> Self::IntoIter {
        self.into_vec().into_iter()
    }
}

#[cfg(test)]
#[path = "list_elements_tests.rs"]
mod tests;

/// Where one element of a `list[str]` keeps its UTF-8 bytes, as generated
/// code reads it from the list's `str` view.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(C)]
pub struct StrViewEntry {
    /// The address of the first byte.
    pub ptr: usize,
    /// The length in bytes.
    pub len: usize,
}

/// Native lookup tables for a list of whole values. The enclosing box's
/// access code identifies the active table. A mutation invalidates it.
/// Reads that copy other handles count toward moving the elements into
/// boxes that compiled code can lend.
#[derive(Debug, Default)]
pub struct StrView {
    pub entries: Vec<StrViewEntry>,
    /// Addresses of the direct callables held by the current elements. A
    /// zero entry represents a value without native callable words.
    pub callables: Vec<usize>,
    pub misses: usize,
    pub copied_reads: usize,
}

/// The auxiliary views a list keeps once the native runtime builds them.
/// Their entries describe the current elements only while the box's access
/// code selects them. A copy of the list starts without cached entries.
///
/// Until a view is made, the word may count misses instead (see
/// [`Self::note_miss`]): an odd word holds the count shifted left by one,
/// which no view's address is.
#[derive(Default)]
pub struct StrViewCache(std::sync::atomic::AtomicPtr<StrView>);

/// The low bit of a [`StrViewCache`] word that holds a count of view misses
/// instead of the address of a view: a list read a few times never makes a
/// view, so counting its misses allocates nothing.
const MISS_COUNT_TAG: usize = 1;

impl StrViewCache {
    /// Whether no view was ever made and no miss counted.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Relaxed).is_null()
    }

    /// The address of the view, or null when there is none yet.
    #[inline]
    fn view(&self) -> *mut StrView {
        let word = self.0.load(std::sync::atomic::Ordering::Relaxed);
        if word as usize & MISS_COUNT_TAG != 0 {
            std::ptr::null_mut()
        } else {
            word
        }
    }

    /// The view, made empty on first use, with the misses counted before
    /// it was made.
    ///
    /// # Safety
    ///
    /// Only the thread the list's box is confined to may call it, and no
    /// other reference to the view may be alive.
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn get_or_create(&self) -> &mut StrView {
        use std::sync::atomic::Ordering;
        let mut view = self.view();
        if view.is_null() {
            let word = self.0.load(Ordering::Relaxed) as usize;
            view = Box::into_raw(Box::new(StrView {
                misses: word >> 1,
                ..StrView::default()
            }));
            self.0.store(view, Ordering::Relaxed);
        }
        // SAFETY: the box is this cache's, and the caller holds the only
        // reference.
        unsafe { &mut *view }
    }

    /// Counts one more miss of the `str` view and returns the count, in
    /// the view when there is one and otherwise in the cache's own word.
    ///
    /// # Safety
    ///
    /// As for [`Self::get_or_create`].
    pub unsafe fn note_miss(&self) -> usize {
        use std::sync::atomic::Ordering;
        let view = self.view();
        if !view.is_null() {
            // SAFETY: the caller's contract.
            let view = unsafe { &mut *view };
            view.misses += 1;
            return view.misses;
        }
        let misses = (self.0.load(Ordering::Relaxed) as usize >> 1).saturating_add(1);
        match misses.checked_mul(2) {
            Some(word) => {
                self.0.store(
                    std::ptr::without_provenance_mut(word | MISS_COUNT_TAG),
                    Ordering::Relaxed,
                );
                misses
            }
            None => {
                // SAFETY: the caller's contract.
                let view = unsafe { self.get_or_create() };
                view.misses = view.misses.saturating_add(1);
                view.misses
            }
        }
    }
}

impl Clone for StrViewCache {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl Drop for StrViewCache {
    fn drop(&mut self) {
        let view = self.view();
        if !view.is_null() {
            // SAFETY: `get_or_create` leaked this box for the cache.
            drop(unsafe { Box::from_raw(view) });
        }
    }
}

impl fmt::Debug for StrViewCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StrViewCache")
    }
}
