//! The payload a boxed union keeps, and how generated code borrows it.
//!
//! A payload generated code holds in a box, such as an instance or a list,
//! stays in that box inside the union. A call that only reads a union can
//! then read the payload where it lies, instead of copying it out: a walk
//! down a tree of `Node | None` fields costs one read a level, whatever hangs
//! below.

use std::borrow::Cow;
use std::fmt;
use std::marker::PhantomData;
use std::mem::{self, ManuallyDrop};
use std::ops::{Deref, DerefMut};
use std::sync::atomic::Ordering;

use super::{
    adopt_field_box, consume_owned_value, nested_boxes, owned_element_box, ElementBox, OpaqueValue,
};
use crate::runtime_value::{UnionValue, Value};

/// The payload of a boxed union.
pub enum UnionPayload {
    /// A scalar, `None`, or a payload that was changed where it lies.
    Plain(Value),
    Boxed(PayloadBox),
}

/// A box a union holds one reference to. Copies and releases of nested ones
/// do not recurse with the depth of the value (see `native_nested_boxes.rs`),
/// so the box never drops as an [`ElementBox`].
pub struct PayloadBox(ManuallyDrop<ElementBox>);

impl UnionPayload {
    pub fn new(value: Value) -> Self {
        // Text and scalars are copied at a cost that does not grow with the
        // value, so they need no box of their own.
        if lies_in_box(&value) && !matches!(value, Value::String(_)) {
            Self::Boxed(PayloadBox::new(ElementBox::new(value)))
        } else {
            Self::Plain(value)
        }
    }

    /// The payload in `boxed`, whose box the union keeps when it can.
    ///
    /// # Safety
    ///
    /// `boxed` is a live box, and the caller hands over a reference the
    /// running task owns.
    pub(super) unsafe fn adopt(boxed: *mut OpaqueValue) -> Self {
        // SAFETY: the caller's contract. Its reference keeps the box, whose
        // kind of value never changes under it.
        unsafe {
            if super::with_value(boxed, lies_in_box) {
                Self::Boxed(PayloadBox::new(adopt_field_box(boxed)))
            } else {
                Self::Plain(consume_owned_value(boxed))
            }
        }
    }

    /// The payload an optional field of an instance keeps in `boxed`.
    pub(super) fn from_field(boxed: ElementBox) -> Self {
        Self::Boxed(PayloadBox::new(boxed))
    }

    /// The payload in the box an optional field keeps, which `field_box`
    /// makes when it lies in none.
    pub(super) fn into_field(self, field_box: impl FnOnce(Value) -> ElementBox) -> ElementBox {
        match self {
            Self::Plain(value) => field_box(value),
            Self::Boxed(boxed) => boxed.into_box(),
        }
    }

    /// The payload as an inline union holds it, when it takes one word: a
    /// scalar's bits, or the box the union keeps.
    #[inline]
    pub(super) fn word(&self) -> Option<i64> {
        Some(match self {
            Self::Boxed(boxed) => boxed.0.as_ptr() as i64,
            Self::Plain(Value::Unit) => 0,
            Self::Plain(Value::Bool(flag)) => i64::from(*flag),
            Self::Plain(Value::Float(float)) => float.to_bits() as i64,
            // A `uint64` travels as its bits. A wider integer lies in a box.
            Self::Plain(Value::Int(integer)) => {
                let whole = integer.as_i128()?;
                i64::try_from(whole)
                    .ok()
                    .or_else(|| u64::try_from(whole).ok().map(|word| word as i64))?
            }
            Self::Plain(_) => return None,
        })
    }

    /// The payload, moved out.
    pub fn into_value(self) -> Value {
        match self {
            Self::Plain(value) => value,
            Self::Boxed(boxed) => boxed.into_box().into_value(),
        }
    }

    /// The payload as a box the running task owns.
    pub(super) fn into_owned_box(self) -> Result<*mut OpaqueValue, Value> {
        match self {
            Self::Plain(value) => Err(value),
            Self::Boxed(boxed) => Ok(owned_element_box(boxed.into_box())),
        }
    }
}

/// The value of a field of an instance, as a read finds it.
pub enum FieldRead<'a> {
    /// A field that lies in a box, or in a map.
    Borrowed(&'a Value),
    /// A field read out of the instance's block.
    Owned(Value),
    /// An optional field that holds a payload.
    Lent(LentUnion<'a>),
}

/// A union whose payload is the box an optional field keeps
/// ([`aura_core::layout::LayoutKind::Optional`]). The field still owns the
/// box: dropping this union leaves it there, and a copy of the union has a
/// box of its own.
pub struct LentUnion<'a> {
    union: ManuallyDrop<Value>,
    field: PhantomData<&'a Value>,
}

impl<'a> LentUnion<'a> {
    /// The union that `wrap` makes around the payload in `boxed`.
    ///
    /// # Safety
    ///
    /// `boxed` is a live box that nothing changes or releases for `'a`, and
    /// `wrap` returns a union that holds its argument as the payload.
    pub(super) unsafe fn new(
        boxed: *mut OpaqueValue,
        wrap: impl FnOnce(UnionPayload) -> Value,
    ) -> Self {
        // SAFETY: the caller's contract. The union never drops the box (see
        // `drop`), and no owned form of it leaves this type.
        let payload = UnionPayload::from_field(unsafe { ElementBox::from_raw(boxed) });
        Self {
            union: ManuallyDrop::new(wrap(payload)),
            field: PhantomData,
        }
    }
}

impl<'a> LentUnion<'a> {
    pub fn union(&self) -> &UnionValue {
        match &*self.union {
            Value::Union(union) => union,
            _ => unreachable!("an optional field reads as a union"),
        }
    }

    /// The payload where the field keeps it.
    pub fn payload(&self) -> &'a Value {
        let payload: *const Value = &*self.union().payload;
        // SAFETY: the payload lies in the field's box, which stays as it is
        // for `'a`, as the caller of `new` promised.
        unsafe { &*payload }
    }
}

impl Drop for LentUnion<'_> {
    fn drop(&mut self) {
        // SAFETY: the union is not used again.
        let union = unsafe { ManuallyDrop::take(&mut self.union) };
        if let Value::Union(union) = union {
            let UnionValue { payload, .. } = *union;
            if let UnionPayload::Boxed(boxed) = payload {
                mem::forget(boxed);
            }
        }
    }
}

impl<'a> FieldRead<'a> {
    /// The value for a walk over the parts of an instance, which treats a
    /// union as its payload: an optional field gives the payload where the
    /// field keeps it.
    pub fn into_part(self) -> Cow<'a, Value> {
        match self {
            Self::Borrowed(value) => Cow::Borrowed(value),
            Self::Owned(value) => Cow::Owned(value),
            Self::Lent(lent) => Cow::Borrowed(lent.payload()),
        }
    }

    /// The value, copied when the instance still holds it.
    pub fn into_owned(self) -> Value {
        match self {
            Self::Borrowed(value) => value.clone(),
            Self::Owned(value) => value,
            Self::Lent(lent) => (*lent.union).clone(),
        }
    }
}

impl Deref for FieldRead<'_> {
    type Target = Value;

    fn deref(&self) -> &Value {
        match self {
            Self::Borrowed(value) => value,
            Self::Owned(value) => value,
            Self::Lent(lent) => &lent.union,
        }
    }
}

impl AsRef<Value> for FieldRead<'_> {
    fn as_ref(&self) -> &Value {
        self
    }
}

impl fmt::Debug for FieldRead<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        (**self).fmt(formatter)
    }
}

impl PartialEq for FieldRead<'_> {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl<'a> From<Cow<'a, Value>> for FieldRead<'a> {
    fn from(value: Cow<'a, Value>) -> Self {
        match value {
            Cow::Borrowed(value) => Self::Borrowed(value),
            Cow::Owned(value) => Self::Owned(value),
        }
    }
}

/// Whether generated code holds a value like `value` in a box, which it can
/// borrow. It holds a scalar as a word.
fn lies_in_box(value: &Value) -> bool {
    matches!(
        value,
        Value::Instance(_)
            | Value::EnumVariant(_)
            | Value::Tuple(_)
            | Value::Vec(_)
            | Value::Map(_)
            | Value::Set(_)
            | Value::String(_)
    )
}

impl PayloadBox {
    fn new(boxed: ElementBox) -> Self {
        Self(ManuallyDrop::new(boxed))
    }

    fn into_box(self) -> ElementBox {
        let mut held = ManuallyDrop::new(self);
        // SAFETY: the holder is neither used nor dropped again.
        unsafe { ManuallyDrop::take(&mut held.0) }
    }
}

impl Clone for PayloadBox {
    fn clone(&self) -> Self {
        // SAFETY: the union's access covers its box. The copy stays in the
        // new union, which nothing reads before the outermost copy ends.
        let copy = unsafe { nested_boxes::copy_nested_box(self.0.as_ptr()) };
        // SAFETY: the copy is new, and its one reference is the union's.
        Self::new(unsafe { ElementBox::from_raw(copy) })
    }
}

impl Drop for PayloadBox {
    fn drop(&mut self) {
        // SAFETY: the union gives up its one reference here, once.
        unsafe { nested_boxes::release_nested_box(self.0.as_ptr()) }
    }
}

impl Deref for UnionPayload {
    type Target = Value;

    fn deref(&self) -> &Value {
        match self {
            Self::Plain(value) => value,
            Self::Boxed(boxed) => boxed.0.value(),
        }
    }
}

/// A payload changed in place leaves its box, whose list view would no
/// longer match it. The next borrow gives it a new one.
impl DerefMut for UnionPayload {
    fn deref_mut(&mut self) -> &mut Value {
        if matches!(self, Self::Boxed(_)) {
            let boxed = mem::replace(self, Self::Plain(Value::Unit));
            *self = Self::Plain(boxed.into_value());
        }
        match self {
            Self::Plain(value) => value,
            Self::Boxed(_) => unreachable!("the payload left its box"),
        }
    }
}

impl From<Value> for UnionPayload {
    fn from(value: Value) -> Self {
        Self::new(value)
    }
}

impl Clone for UnionPayload {
    fn clone(&self) -> Self {
        match self {
            Self::Plain(value) => Self::new(value.clone()),
            Self::Boxed(boxed) => Self::Boxed(boxed.clone()),
        }
    }
}

impl PartialEq for UnionPayload {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl fmt::Debug for UnionPayload {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        (**self).fmt(formatter)
    }
}

/// The active member of the union in `value`, with its payload as an inline
/// union holds it at `out`: a scalar's bits, or the box the union keeps, as
/// [`aura_direct_union_payload_lend`] lends it. A payload that cannot be lent
/// gives -1.
///
/// # Safety
///
/// `value` is null or a live box, and `out` has room for one word.
#[cfg_attr(not(coverage), no_mangle)]
pub unsafe extern "C-unwind" fn aura_direct_union_lend_word(
    value: *mut OpaqueValue,
    out: *mut i64,
) -> i64 {
    // SAFETY: the caller's contract.
    let Some(header) = (unsafe { value.as_ref() }) else {
        return -1;
    };
    if header.shared_lock().is_some() {
        return -1;
    }
    let Value::Union(union) = header.held_value() else {
        return -1;
    };
    let member = union.member_index;
    let word = match union.payload.word() {
        Some(word) => word,
        None => {
            // SAFETY: the caller's contract.
            let boxed = unsafe { aura_direct_union_payload_lend(value, member) };
            if boxed.is_null() {
                return -1;
            }
            boxed as i64
        }
    };
    // SAFETY: the caller's contract.
    unsafe { out.write(word) };
    member as i64
}

/// The box of the active payload of the union in `value`, for a read that
/// ends before anything can change or release the union. The result carries
/// no reference. Null when the payload lies in no box or another thread may
/// reach the union: the caller then takes a copy with
/// `aura_direct_union_payload_copy`, which also reports a `value` that is no
/// union or has another member active.
///
/// # Safety
///
/// `value` is null or a live box.
#[cfg_attr(not(coverage), no_mangle)]
pub unsafe extern "C-unwind" fn aura_direct_union_payload_lend(
    value: *mut OpaqueValue,
    member_index: usize,
) -> *mut OpaqueValue {
    // SAFETY: the caller's contract.
    let Some(header) = (unsafe { value.as_ref() }) else {
        return std::ptr::null_mut();
    };
    if header.shared_lock().is_some() {
        return std::ptr::null_mut();
    }
    let Value::Union(union) = header.held_value() else {
        return std::ptr::null_mut();
    };
    if union.member_index != member_index {
        return std::ptr::null_mut();
    }
    match &union.payload {
        UnionPayload::Boxed(boxed) => return boxed.0.as_ptr(),
        UnionPayload::Plain(payload) => {
            if !lies_in_box(payload)
                || header.is_frozen()
                || header.ref_count.load(Ordering::Acquire) != 1
            {
                return std::ptr::null_mut();
            }
        }
    }
    // SAFETY: the box is confined to this thread with one reference, and no
    // code that runs meanwhile holds the value: generated code reaches it
    // through its box alone.
    let Value::Union(union) = (unsafe { &mut *header.value.get() }) else {
        return std::ptr::null_mut();
    };
    let plain = mem::replace(&mut union.payload, UnionPayload::Plain(Value::Unit));
    let boxed = PayloadBox::new(ElementBox::new(plain.into_value()));
    let lent = boxed.0.as_ptr();
    union.payload = UnionPayload::Boxed(boxed);
    // The next read finds the payload's new box in the view.
    header.refresh_list_view();
    lent
}

#[cfg(test)]
#[path = "native_union_payloads_tests.rs"]
mod tests;
