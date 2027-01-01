//! Class instances in their typed layouts (typed-layout step 2e).
//!
//! An instance generated code builds keeps its fields in one block in
//! the class's layout ([`aura_core::layout`]) rather than in a map from
//! names to values: scalars and plain records at their offsets, nested
//! classes inline, and each `str`, collection, enum, union, or resource in
//! a box of its own that the block owns ([`ElementBox`]). A field box is
//! null while its field is moved out. The instance's box carries the
//! class's access code and the block's address in its list view, so
//! generated code checks one code, then reads and writes fields at their
//! offsets and lends a field's box to a call without moving it out.
//!
//! A small block lies inside the instance. Each move must use the block's
//! new address. Larger or more strictly aligned blocks are allocated.
//!
//! The rest of the runtime reaches a typed instance through
//! [`crate::runtime_value::InstanceFields`], as it reaches one whose fields
//! are a map.
//!
//! The block is reached only through its instance, under the instance's
//! access, so a field box takes no lock of its own and records no thread.
//! Generated code changes the block and the field boxes only while the
//! instance is confined to its thread. It appends to a list in a field box,
//! and pops from it, in place while the list has room. The box's list view
//! may so be longer or shorter than the list, and the runtime takes the
//! view's length over when it next reaches the box through the instance
//! (see `OpaqueValue::held_value`).

use std::alloc::Layout as AllocLayout;
use std::any::Any;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicPtr, AtomicU32, Ordering};
use std::sync::{Arc, OnceLock, RwLock};

use aura_core::layout::{LayoutId, LayoutKind, LayoutTable};
use aura_core::types::Type;

use super::nested_boxes::release_nested_box;
use super::typed_layout::{self, FieldOps, TypedLayout};
use super::union_payloads::{FieldRead, LentUnion};
use super::ElementBox;
use crate::key_words::KeyPlan;
use crate::runtime_value::{shared_union_value, InstanceFields, InstanceValue, Value};

/// The access code of the first class layout a program registers. Plain
/// layouts take the codes from `FIRST_PLAIN_ACCESS` up to this one, so the
/// two never meet.
pub const FIRST_CLASS_ACCESS: u32 = 0x4000_0000;

/// The access code of a list that keeps the instances of the first class
/// layout in place ([`crate::list_elements::ListElements::Instances`]).
/// Each class layout that a list may keep in place has the code this far
/// above its own, past every enum layout's code.
pub const FIRST_INSTANCE_LIST_ACCESS: u32 = 0xC000_0000;

/// The layout of one class whose instances keep their fields in place.
pub struct ClassLayout {
    /// The access code of an instance box that keeps its fields in this
    /// layout.
    access: u32,
    layout: TypedLayout,
    class_name: String,
    /// Whether the layout is of one use of a generic class, whose type
    /// arguments `type_tag` names.
    generic: bool,
    /// The fields in declaration order.
    fields: Vec<ClassField>,
    /// Indices into `fields`, in name order, which is the order a map of
    /// fields iterates in.
    by_name: Vec<usize>,
    /// The offsets of every field box the layout holds outside an enum or
    /// union payload, nested classes included.
    boxes: Vec<usize>,
    /// By [`LayoutId`], the type of each optional box, which every union
    /// read from one shares.
    unions: Vec<Option<Arc<Type>>>,
    /// Whether dropping a block only releases the boxes at `boxes`: every
    /// field is a scalar, a box, or a class or tuple of such fields.
    drops_boxes_only: bool,
    /// Whether the block fits inside the value, including its alignment.
    inline: bool,
    /// Whether a list may keep instances in place, one block's bytes after
    /// another: the class is not generic, every field is a scalar, a `str`
    /// in a box, or a class or tuple of such fields, and the block needs no more than 8-byte
    /// alignment.
    in_list: bool,
    /// Whether a field, or a part of one, could hold a `Queue`.
    may_hold_queue: bool,
    /// The type tag of the class, the one generated code tags a new
    /// instance with through a cell. A new instance takes it at once, so
    /// that tag finds the shape it records and makes no call.
    type_tag: Arc<super::RuntimeTypeTag>,
    /// How to read an instance as the words of a key, when it is one of
    /// scalars.
    key: Option<KeyPlan>,
    /// How values move in and out of the block.
    ops: &'static FieldOps,
    /// For the form of a layout whose instances borrow their block from the
    /// instance that holds it (see [`TypedFields::lent`]), the layout
    /// itself. `None` for any layout a program registers.
    lender: Option<&'static ClassLayout>,
    /// The borrowing form of this layout, made on first use.
    lent: OnceLock<&'static ClassLayout>,
    /// By [`LayoutId`], the registered layout of each class held inline,
    /// when it lays the class out as this layout does.
    nested: OnceLock<Vec<Option<&'static ClassLayout>>>,
}

#[derive(Clone)]
struct ClassField {
    name: String,
    offset: usize,
    layout: LayoutId,
}

impl ClassLayout {
    pub fn access(&self) -> u32 {
        self.access
    }

    pub fn class_name(&self) -> &str {
        &self.class_name
    }

    pub fn key_plan(&self) -> Option<&KeyPlan> {
        self.key.as_ref()
    }

    pub(super) fn type_tag(&self) -> &super::RuntimeTypeTag {
        &self.type_tag
    }

    /// The name of the type an instance of a generic class was built as,
    /// with its type arguments. `None` for a class with none.
    pub fn generic_type_name(&self) -> Option<&str> {
        self.generic.then_some(&*self.type_tag.name)
    }

    /// The class's name for an instance of a registered layout, which
    /// lives as long as the program, so the name shares its text.
    pub fn runtime_name(&'static self) -> crate::runtime_value::RuntimeName {
        crate::runtime_value::RuntimeName::from_static(&self.class_name)
    }

    fn table(&self) -> &LayoutTable {
        self.layout.table()
    }

    fn block_layout(&self) -> AllocLayout {
        AllocLayout::from_size_align(self.layout.size().max(1), self.layout.align())
            .expect("layouts keep sizes and alignments an allocation accepts")
    }

    fn field(&self, name: &str) -> Option<&ClassField> {
        self.by_name
            .binary_search_by(|index| self.fields[*index].name.as_str().cmp(name))
            .ok()
            .map(|position| &self.fields[self.by_name[position]])
    }

    /// The form of this layout whose instances borrow their block.
    fn lent_form(&'static self) -> &'static ClassLayout {
        self.lent.get_or_init(|| {
            Box::leak(Box::new(ClassLayout {
                generic: self.generic,
                access: self.access,
                layout: self.layout.clone(),
                class_name: self.class_name.clone(),
                fields: self.fields.clone(),
                by_name: self.by_name.clone(),
                boxes: self.boxes.clone(),
                unions: self.unions.clone(),
                drops_boxes_only: self.drops_boxes_only,
                inline: false,
                in_list: self.in_list,
                may_hold_queue: self.may_hold_queue,
                type_tag: self.type_tag.clone(),
                // An instance names the lender's (see `TypedFields::layout`).
                key: None,
                ops: self.ops,
                lender: Some(self),
                lent: OnceLock::new(),
                nested: OnceLock::new(),
            }))
        })
    }

    /// The layout an instance of the class held inline at `id` has in a box
    /// of its own, when its bytes there are the bytes it has here. A
    /// program registers its layouts before its first call, so the first
    /// use finds them all.
    fn nested_class(&self, id: LayoutId) -> Option<&'static ClassLayout> {
        let nested = self.nested.get_or_init(|| {
            let table = self.table();
            table
                .ids()
                .map(|id| match &table.get(id).kind {
                    LayoutKind::Struct { class: Some(_), .. } => {
                        registered_class(&table.get(id).ty).filter(|class| {
                            table.same_bytes(id, class.table(), class.layout.root())
                        })
                    }
                    _ => None,
                })
                .collect()
        });
        nested[id.index()]
    }

    /// The offset and layout `segments` reach through fields, when every
    /// step but the last is a class or tuple held inline.
    fn path(&self, segments: &[&str]) -> Option<(usize, LayoutId)> {
        let (first, rest) = segments.split_first()?;
        let field = self.field(first)?;
        let mut offset = field.offset;
        let mut id = field.layout;
        for segment in rest {
            let LayoutKind::Struct { fields, .. } = &self.table().get(id).kind else {
                return None;
            };
            let nested = fields.iter().find(|field| field.name == *segment)?;
            offset += nested.offset as usize;
            id = nested.layout;
        }
        Some((offset, id))
    }

    /// Whether the layout `id` is one box.
    fn is_box(&self, id: LayoutId) -> bool {
        matches!(self.table().get(id).kind, LayoutKind::Handle)
    }

    /// The index of `None` in the union laid out as `id`, when the layout
    /// is an optional box, and the union's type.
    fn optional(&self, id: LayoutId) -> Option<(usize, &Arc<Type>)> {
        match self.table().get(id).kind {
            LayoutKind::Optional { none } => Some((
                none,
                self.unions[id.index()].as_ref().expect("a union's type"),
            )),
            _ => None,
        }
    }

    fn type_of(&self, id: LayoutId) -> &Type {
        &self.table().get(id).ty
    }

    /// Whether a list may keep instances of this class in place (see
    /// [`crate::list_elements::ListElements::Instances`]).
    pub fn keeps_in_list(&self) -> bool {
        self.in_list
    }

    /// The bytes of an instance's block.
    pub fn size(&self) -> usize {
        self.layout.size()
    }

    /// The offsets of the field boxes of an instance's bytes.
    pub fn box_offsets(&self) -> &[usize] {
        &self.boxes
    }

    /// Whether the field at `offset` is an optional box, whose null pointer
    /// is the value `None`.
    pub(super) fn keeps_optional(&self, offset: usize) -> bool {
        fn at(table: &LayoutTable, id: LayoutId, offset: usize) -> bool {
            match &table.get(id).kind {
                LayoutKind::Optional { .. } => offset == 0,
                LayoutKind::Struct { fields, .. } => fields.iter().any(|field| {
                    let start = field.offset as usize;
                    let end = start + table.get(field.layout).size as usize;
                    (start..end).contains(&offset) && at(table, field.layout, offset - start)
                }),
                _ => false,
            }
        }
        at(self.table(), self.layout.root(), offset)
    }

    /// The words one instance takes in a list that keeps it in place.
    pub fn stride_words(&self) -> usize {
        self.layout.size().div_ceil(8)
    }

    /// The access code of a list that keeps instances of this class in
    /// place.
    pub fn instance_list_access(&self) -> u32 {
        FIRST_INSTANCE_LIST_ACCESS + (self.access - FIRST_CLASS_ACCESS)
    }

    /// Drops the instance whose block bytes lie at `ptr`, as dropping its
    /// block would, and leaves the bytes dead.
    ///
    /// # Safety
    ///
    /// `ptr` holds the bytes of a live block of a layout that
    /// [`Self::keeps_in_list`], which nothing reads again.
    pub unsafe fn drop_element(&self, ptr: *mut u8) {
        for offset in &self.boxes {
            // SAFETY: each offset is a box slot of the bytes.
            drop(unsafe { field_box_mut(ptr.add(*offset)) }.take());
        }
    }

    /// Whether the class has a field `name`.
    pub fn has_field(&self, name: &str) -> bool {
        self.field(name).is_some()
    }

    /// Field `name` of the instance whose block bytes lie at `ptr`:
    /// borrowed from its box, or read out of the bytes. `None` when the
    /// class has no such field, or the field is moved out.
    ///
    /// # Safety
    ///
    /// `ptr` holds the bytes of a live block, which outlive the result.
    pub unsafe fn element_field<'a>(&self, ptr: *const u8, name: &str) -> Option<Cow<'a, Value>> {
        let field = self.field(name)?;
        // SAFETY: the caller's contract; the field lies inside the bytes.
        let address = unsafe { ptr.add(field.offset) };
        if self.is_box(field.layout) {
            // SAFETY: the slot holds a box pointer.
            return unsafe { field_box_ref(address) }
                .as_ref()
                .map(|boxed| Cow::Borrowed(boxed.value()));
        }
        // SAFETY: the place holds a value of its layout.
        Some(Cow::Owned(unsafe {
            self.read_inline(field.layout, address)
        }))
    }

    /// Where the field `path` reaches lies, through classes held inline.
    /// `None` when a step of the path lies in a box of its own.
    pub fn order_field(&self, path: &[&str]) -> Option<OrderField> {
        self.path(path)
            .map(|(offset, layout)| OrderField(Place { offset, layout }))
    }

    /// The value in the box that `field` holds in the block at `ptr`, or
    /// `None` when the field holds no box or is moved out.
    ///
    /// # Safety
    ///
    /// `field` is a field of this layout, and `ptr` holds the bytes of a
    /// live block, which stay as they are while the result is used.
    pub unsafe fn order_box<'a>(&self, ptr: *const u8, field: OrderField) -> Option<&'a Value> {
        let OrderField(place) = field;
        if !self.is_box(place.layout) {
            return None;
        }
        // SAFETY: the caller's contract; the slot holds a box pointer.
        unsafe { field_box_ref(ptr.add(place.offset)) }
            .as_ref()
            .map(ElementBox::value)
    }

    /// The scalar that `field` holds in the block at `ptr`, or `None` when
    /// it holds another kind of value.
    ///
    /// # Safety
    ///
    /// As for [`Self::order_box`].
    pub unsafe fn order_scalar(&self, ptr: *const u8, field: OrderField) -> Option<Value> {
        let OrderField(place) = field;
        matches!(self.table().get(place.layout).kind, LayoutKind::Scalar(_))
            // SAFETY: the caller's contract; the place holds a scalar.
            .then(|| unsafe { self.read_inline(place.layout, ptr.add(place.offset)) })
    }

    /// A copy of the value of `id` at `src`. An instance of a class held
    /// inline comes in its own layout when the class has one.
    ///
    /// # Safety
    ///
    /// `src` holds a value of `id`'s layout, which is no box.
    unsafe fn read_inline(&self, id: LayoutId, src: *const u8) -> Value {
        match self.nested_class(id) {
            // SAFETY: the caller's contract, and the two layouts agree.
            Some(class) => crate::list_elements::instance_value(class, unsafe {
                TypedFields::from_element(class, src, true)
            }),
            // SAFETY: the caller's contract.
            None => unsafe { (self.ops.read)(self.table(), id, src) },
        }
    }

    /// Replaces the instance whose block bytes lie at `block`, dropping what
    /// it holds, with the instance `value`.
    ///
    /// # Safety
    ///
    /// `block` holds the bytes of a live block, with any field moved out
    /// zeroed, which nothing else reaches.
    pub(super) unsafe fn replace_inline(
        &'static self,
        block: *mut u8,
        value: Value,
    ) -> Result<(), String> {
        let typed = match value {
            Value::Instance(InstanceValue {
                fields: InstanceFields::Typed(typed),
                ..
            }) if std::ptr::eq(typed.layout(), self) => typed,
            Value::Instance(InstanceValue {
                fields: InstanceFields::Map(fields),
                ..
            }) => TypedFields::from_map(self, fields).map_err(|_| {
                format!(
                    "a field of class `{}` lost a field of its own",
                    self.class_name
                )
            })?,
            other => {
                return Err(format!(
                    "a `{}` value does not fit a field of type `{}`",
                    super::value_type_name(&other),
                    self.class_name
                ))
            }
        };
        // SAFETY: the caller's contract. The new fields are complete before
        // the old ones drop, and the bytes are dead in between.
        unsafe {
            (self.ops.drop)(self.table(), self.layout.root(), block);
            typed.into_element(block);
        }
        Ok(())
    }

    /// Writes an independent copy of the instance at `src` into the dead
    /// bytes at `dst`.
    ///
    /// # Safety
    ///
    /// `src` holds the bytes of a live block and `dst` has room for one
    /// that does not overlap it.
    pub unsafe fn clone_element(&self, src: *const u8, dst: *mut u8) {
        if self.drops_boxes_only {
            // Scalars and boxes only: the bytes, then a copy of each box,
            // without walking the layout table.
            // SAFETY: the caller's contract; each offset is a box slot.
            unsafe {
                std::ptr::copy_nonoverlapping(src, dst, self.layout.size());
                for offset in &self.boxes {
                    let slot = dst.add(*offset).cast::<*mut super::OpaqueValue>();
                    slot.write(super::typed_layout::clone_handle(slot.read()));
                }
            }
            return;
        }
        // SAFETY: the caller's contract.
        unsafe { (self.ops.clone)(self.table(), self.layout.root(), src, dst) }
    }
}

/// Whether a list may keep values of `id` in place: a scalar, a `str` in a
/// box, or a class or tuple of such values.
fn fits_list(table: &LayoutTable, id: LayoutId) -> bool {
    let layout = table.get(id);
    match &layout.kind {
        LayoutKind::Unit | LayoutKind::Scalar(_) => true,
        LayoutKind::Handle => {
            matches!(&layout.ty, Type::Named(name, args) if name == "str" && args.is_empty())
        }
        LayoutKind::Struct { fields, .. } => {
            fields.iter().all(|field| fits_list(table, field.layout))
        }
        LayoutKind::Optional { .. } | LayoutKind::Indirect(_) | LayoutKind::Tagged { .. } => false,
    }
}

impl fmt::Debug for ClassLayout {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ClassLayout")
            .field("access", &self.access)
            .field("class_name", &self.class_name)
            .finish_non_exhaustive()
    }
}

/// The offsets of the boxes `id` holds at `base` outside every payload.
fn collect_boxes(table: &LayoutTable, id: LayoutId, base: usize, boxes: &mut Vec<usize>) {
    match &table.get(id).kind {
        LayoutKind::Handle | LayoutKind::Optional { .. } => boxes.push(base),
        LayoutKind::Struct { fields, .. } => {
            for field in fields {
                collect_boxes(table, field.layout, base + field.offset as usize, boxes);
            }
        }
        _ => {}
    }
}

/// Whether dropping a value of `id` only releases the boxes
/// [`collect_boxes`] finds.
fn only_boxes(table: &LayoutTable, id: LayoutId) -> bool {
    match &table.get(id).kind {
        LayoutKind::Unit
        | LayoutKind::Scalar(_)
        | LayoutKind::Handle
        | LayoutKind::Optional { .. } => true,
        LayoutKind::Struct { fields, .. } => {
            fields.iter().all(|field| only_boxes(table, field.layout))
        }
        LayoutKind::Indirect(_) | LayoutKind::Tagged { .. } => false,
    }
}

/// Whether a value laid out as `id` could hold a `Queue`, which the types of
/// its parts tell. A type this does not know counts as one that could.
fn part_may_hold_queue(table: &LayoutTable, id: LayoutId) -> bool {
    fn type_may(ty: &Type) -> bool {
        match ty {
            Type::Unit => false,
            Type::Tuple(parts) => parts.iter().any(type_may),
            Type::Union(union) => union.members.iter().any(type_may),
            Type::Named(name, args) => {
                let plain = match name.as_str() {
                    "None" | "str" => args.is_empty(),
                    "list" | "set" | "dict" => !args.iter().any(type_may),
                    name => {
                        args.is_empty() && aura_core::layout::ScalarLayout::of_name(name).is_some()
                    }
                };
                !plain
            }
            _ => true,
        }
    }
    let layout = table.get(id);
    match &layout.kind {
        LayoutKind::Unit | LayoutKind::Scalar(_) => false,
        LayoutKind::Struct { fields, .. } => fields
            .iter()
            .any(|field| part_may_hold_queue(table, field.layout)),
        LayoutKind::Handle | LayoutKind::Optional { .. } => type_may(&layout.ty),
        LayoutKind::Indirect(_) | LayoutKind::Tagged { .. } => true,
    }
}

impl ClassLayout {
    /// Whether an instance could hold a `Queue` somewhere.
    pub fn may_hold_queue(&self) -> bool {
        self.may_hold_queue
    }

    fn from_descriptor(descriptor: &str, access: u32) -> Result<Self, String> {
        let layout = TypedLayout::from_descriptor(descriptor)?;
        let table = layout.table();
        let root = table.get(layout.root());
        let LayoutKind::Struct {
            class: Some(class_name),
            fields,
        } = &root.kind
        else {
            return Err(format!("`{}` is not a class laid out in place", root.ty));
        };
        let generic = matches!(&root.ty, Type::Named(_, args) if !args.is_empty());
        // A recursive value is held in a box, never in a block of its own.
        if table.holds_block(layout.root()) {
            return Err(format!(
                "recursive class `{}` keeps its fields in a map",
                root.ty
            ));
        }
        let fields = fields
            .iter()
            .map(|field| ClassField {
                name: field.name.clone(),
                offset: field.offset as usize,
                layout: field.layout,
            })
            .collect::<Vec<_>>();
        // Sorted by insertion: a class has few fields, and a program that
        // sorts nothing else links no general sort for this one.
        let mut by_name = Vec::<usize>::with_capacity(fields.len());
        for (index, field) in fields.iter().enumerate() {
            let at = by_name.partition_point(|other| fields[*other].name < field.name);
            by_name.insert(at, index);
        }
        let unions = table
            .ids()
            .map(|id| {
                let layout = table.get(id);
                matches!(layout.kind, LayoutKind::Optional { .. })
                    .then(|| Arc::new(layout.ty.clone()))
            })
            .collect();
        let mut boxes = Vec::new();
        collect_boxes(table, layout.root(), 0, &mut boxes);
        let drops_boxes_only = only_boxes(table, layout.root());
        let inline = layout.size() <= std::mem::size_of::<InlineFields>()
            && layout.align() <= std::mem::align_of::<InlineFields>();
        let in_list =
            !generic && fits_list(table, layout.root()) && layout.align() <= 8 && layout.size() > 0;
        let type_tag =
            super::shared_runtime_type_tag(super::canonical_runtime_type_name(&root.ty).as_bytes());
        let may_hold_queue = part_may_hold_queue(table, layout.root());
        let class_name = class_name.clone();
        let key = KeyPlan::of(table, layout.root());
        Ok(Self {
            access,
            key,
            layout,
            class_name,
            generic,
            fields,
            by_name,
            boxes,
            unions,
            drops_boxes_only,
            inline,
            in_list,
            may_hold_queue,
            type_tag,
            ops: &typed_layout::FIELD_OPS,
            lender: None,
            lent: OnceLock::new(),
            nested: OnceLock::new(),
        })
    }
}

static CLASS_REGISTRY: OnceLock<RwLock<typed_layout::LayoutRegistry>> = OnceLock::new();

/// The registered layout of the class type `ty`, which names the type
/// arguments of a generic class.
fn registered_class(ty: &Type) -> Option<&'static ClassLayout> {
    let registry = CLASS_REGISTRY
        .get()?
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let found = registry
        .layouts()
        .filter_map(|layout| layout.downcast_ref::<ClassLayout>())
        .find(|layout| layout.table().get(layout.layout.root()).ty == *ty);
    found
}

/// The class layout of the type `descriptor` names, registered under
/// access code `access` on first use. A code another layout holds, or a
/// descriptor registered under another code, is refused.
pub fn register_class_layout(
    descriptor: &str,
    access: u32,
) -> Result<&'static ClassLayout, String> {
    if !(FIRST_CLASS_ACCESS..super::FIRST_ENUM_ACCESS).contains(&access) {
        return Err(format!("{access} is not a class layout access code"));
    }
    let build = || {
        let layout: &'static ClassLayout =
            Box::leak(Box::new(ClassLayout::from_descriptor(descriptor, access)?));
        Ok(layout as &'static (dyn Any + Send + Sync))
    };
    let layout = typed_layout::register_layout(
        CLASS_REGISTRY.get_or_init(Default::default),
        descriptor,
        access,
        &build,
    )?;
    Ok(layout
        .downcast_ref()
        .expect("the class layout registry holds class layouts"))
}

/// The cell generated code keeps for one class layout: its access code and
/// the layout, which the runtime helpers generated code calls read. It is
/// laid out as a plain layout's cell, so one table registers both.
#[repr(C)]
pub struct ClassLayoutCell {
    access: AtomicU32,
    layout: AtomicPtr<ClassLayout>,
}

impl ClassLayoutCell {
    pub const fn new() -> Self {
        Self {
            access: AtomicU32::new(super::UNREGISTERED_PLAIN_ACCESS),
            layout: AtomicPtr::new(std::ptr::null_mut()),
        }
    }
}

impl Default for ClassLayoutCell {
    fn default() -> Self {
        Self::new()
    }
}

/// The layout in `cell`, registered from `descriptor` under `access` and
/// stored there on first use.
///
/// # Safety
///
/// `cell` is null or points to a [`ClassLayoutCell`] that lives for the
/// rest of the process.
pub unsafe fn celled_class_layout(
    cell: *const ClassLayoutCell,
    descriptor: &[u8],
    access: u32,
) -> Result<&'static ClassLayout, String> {
    let cell = unsafe { cell.as_ref() }.ok_or("direct runtime received a null layout cell")?;
    let stored = cell.layout.load(Ordering::Acquire);
    if !stored.is_null() {
        // SAFETY: only this function stores into the cell, and it stores a
        // registered layout, which lives for the rest of the process.
        return Ok(unsafe { &*stored });
    }
    let descriptor =
        std::str::from_utf8(descriptor).map_err(|_| "a layout descriptor is not UTF-8")?;
    let layout = register_class_layout(descriptor, access)?;
    cell.access.store(layout.access, Ordering::Release);
    cell.layout
        .store(std::ptr::from_ref(layout).cast_mut(), Ordering::Release);
    Ok(layout)
}

/// The layout registered into `cell`.
///
/// # Safety
///
/// As for [`celled_class_layout`].
///
/// Inlined into every caller, as `registered_enum_layout` is.
#[inline(always)]
pub unsafe fn registered_class_layout(
    cell: *const ClassLayoutCell,
) -> Result<&'static ClassLayout, String> {
    // SAFETY: the caller's contract.
    if let Some(cell) = unsafe { cell.as_ref() } {
        let stored = cell.layout.load(Ordering::Acquire);
        // SAFETY: as in `celled_class_layout`.
        if let Some(layout) = unsafe { stored.as_ref() } {
            return Ok(layout);
        }
        return Err(missing_class_layout(false));
    }
    Err(missing_class_layout(true))
}

/// Why [`registered_class_layout`] found no layout: a null `cell`, or one
/// nothing was registered into yet.
#[cold]
#[inline(never)]
fn missing_class_layout(null_cell: bool) -> String {
    if null_cell {
        "direct runtime received a null layout cell".into()
    } else {
        "a class layout was used before it was registered".into()
    }
}

/// Five words fit without growing a runtime value. Some layouts have
/// padding, so moving the storage must preserve uninitialized bytes.
type InlineFields = [std::mem::MaybeUninit<u64>; 5];

/// The registered layout selects the active field for its lifetime.
/// Keep heap pointers as pointers, including when the instance moves.
/// `data` uses the union address as the start of the inline array.
#[repr(C)]
union FieldStorage {
    inline: InlineFields,
    heap: NonNull<u8>,
}

/// The fields of one instance, in its class's layout.
pub struct TypedFields {
    layout: &'static ClassLayout,
    storage: std::cell::UnsafeCell<FieldStorage>,
}

// SAFETY: the block is reached only through its instance, under the
// instance's access (see the module documentation).
unsafe impl Send for TypedFields {}
unsafe impl Sync for TypedFields {}

/// Where a field that takes part in an order lies (see
/// [`ClassLayout::order_field`]).
#[derive(Clone, Copy)]
pub struct OrderField(Place);

/// A place in the block: a field, or a field of a class or tuple held
/// inline in one, at its offset.
#[derive(Clone, Copy)]
struct Place {
    offset: usize,
    layout: LayoutId,
}

/// The box a slot of the block holds, null while its value is moved out.
///
/// # Safety
///
/// `slot` is the address of a box slot in a live block, and nothing mutates
/// the slot for as long as the result lives.
unsafe fn field_box_ref<'a>(slot: *const u8) -> &'a Option<ElementBox> {
    // SAFETY: a box slot holds a pointer that is null or owns its box, and
    // `ElementBox` is a transparent `NonNull`.
    unsafe { &*slot.cast::<Option<ElementBox>>() }
}

/// The box a slot of the block holds, mutably, null while its value is moved out.
///
/// # Safety
///
/// `slot` is the address of a box slot in a live block, and nothing else
/// borrows the slot for as long as the result lives.
unsafe fn field_box_mut<'a>(slot: *mut u8) -> &'a mut Option<ElementBox> {
    // SAFETY: a box slot holds a pointer that is null or owns its box, and
    // `ElementBox` is a transparent `NonNull`.
    unsafe { &mut *slot.cast::<Option<ElementBox>>() }
}

impl TypedFields {
    /// An instance whose every field is moved out: scalars are zero and
    /// every box is null.
    #[inline(always)]
    pub fn new(layout: &'static ClassLayout) -> Self {
        let layout = layout.lender.unwrap_or(layout);
        let storage = if layout.inline {
            FieldStorage {
                inline: [std::mem::MaybeUninit::new(0); 5],
            }
        } else {
            FieldStorage {
                heap: super::allocate_layout_block(layout.block_layout(), true),
            }
        };
        Self {
            layout,
            storage: std::cell::UnsafeCell::new(storage),
        }
    }

    /// The instance whose fields `fields` holds, when every field is there
    /// and fits its layout. Otherwise the map comes back.
    pub fn from_map(
        layout: &'static ClassLayout,
        mut fields: BTreeMap<String, Value>,
    ) -> Result<Self, BTreeMap<String, Value>> {
        let fits = fields.len() == layout.fields.len()
            && layout.fields.iter().all(|field| {
                fields
                    .get(&field.name)
                    .is_some_and(|value| (layout.ops.fits)(layout.table(), field.layout, value))
            });
        if !fits {
            return Err(fields);
        }
        let mut typed = Self::new(layout);
        for field in &layout.fields {
            let value = fields.remove(&field.name).expect("checked to be present");
            let place = Place {
                offset: field.offset,
                layout: field.layout,
            };
            // SAFETY: the place's bytes are dead, and the value fits.
            unsafe { typed.write_dead(place, value) };
        }
        Ok(typed)
    }

    pub fn layout(&self) -> &'static ClassLayout {
        self.layout.lender.unwrap_or(self.layout)
    }

    /// An instance whose block is the bytes at `block`, which lie inside
    /// the block of the instance that holds it. The holder still owns every
    /// field: dropping this instance drops none of them, and copying it
    /// makes an instance with a block of its own. Moving its fields out, as
    /// turning it into a map does, leaves the bytes zeroed, which the
    /// holder drops as it drops a field moved out.
    ///
    /// # Safety
    ///
    /// `block` holds the bytes of a live block of `layout`, which nothing
    /// else reads or writes while the instance is in use.
    #[inline(always)]
    pub(super) unsafe fn lent(layout: &'static ClassLayout, block: NonNull<u8>) -> Self {
        Self {
            layout: layout.lent_form(),
            storage: std::cell::UnsafeCell::new(FieldStorage { heap: block }),
        }
    }

    /// Whether the instance borrows its block.
    pub(super) fn is_lent(&self) -> bool {
        self.layout.lender.is_some()
    }

    /// Whether the instance borrows a block of `layout`.
    pub(super) fn borrows(&self, layout: &'static ClassLayout) -> bool {
        self.layout
            .lender
            .is_some_and(|lender| std::ptr::eq(lender, layout))
    }

    /// Where an instance that borrows its block keeps the block's address,
    /// so that generated code can lend it another block, or 0.
    pub(super) fn lent_block_slot(&self) -> usize {
        if self.is_lent() {
            self.storage.get() as usize
        } else {
            0
        }
    }

    /// The instance whose block bytes lie at `src`, which a list keeps in
    /// place: a copy of them when `copy`, and otherwise the bytes
    /// themselves, which are dead afterwards.
    ///
    /// # Safety
    ///
    /// `src` holds the bytes of a live block of `layout`.
    pub unsafe fn from_element(layout: &'static ClassLayout, src: *const u8, copy: bool) -> Self {
        let typed = Self::new(layout);
        // SAFETY: the caller's contract, and the new block's bytes are dead.
        unsafe {
            if copy {
                layout.clone_element(src, typed.data());
            } else {
                std::ptr::copy_nonoverlapping(src, typed.data(), layout.layout.size());
            }
        }
        typed
    }

    /// Moves the block's bytes to `dst`, as a list that keeps the instance
    /// in place holds them, and frees the block.
    ///
    /// # Safety
    ///
    /// `dst` has room for the layout's size and does not overlap the block.
    pub unsafe fn into_element(self, dst: *mut u8) {
        let this = std::mem::ManuallyDrop::new(self);
        // SAFETY: the caller's contract; the block holds nothing once its
        // bytes moved.
        unsafe {
            std::ptr::copy_nonoverlapping(this.data(), dst, this.layout.layout.size());
            this.release_storage();
        }
    }

    /// The address is valid until the instance moves or is dropped.
    #[inline]
    pub fn data(&self) -> *mut u8 {
        if self.layout.inline {
            self.storage.get().cast()
        } else {
            // SAFETY: the layout selected the heap field in `new`.
            unsafe { (*self.storage.get()).heap.as_ptr() }
        }
    }

    /// Whether a move of this instance must refresh the block address.
    pub(super) fn is_inline(&self) -> bool {
        self.layout.inline
    }

    /// # Safety
    ///
    /// Every field has been dropped or moved out. No further access to
    /// the block is allowed.
    unsafe fn release_storage(&self) {
        if self.is_lent() {
            // SAFETY: the holder's bytes stay live, and nothing of them is
            // left to drop.
            unsafe { std::ptr::write_bytes(self.data(), 0, self.layout.layout.size()) };
            return;
        }
        if !self.layout.inline {
            // SAFETY: the active field is the allocation made in `new`
            // and the caller has finished with every byte.
            unsafe {
                super::free_layout_block((*self.storage.get()).heap, self.layout.block_layout())
            }
        }
    }

    fn address(&self, place: Place) -> *const u8 {
        // SAFETY: every place lies inside the block.
        unsafe { self.data().cast_const().add(place.offset) }
    }

    fn address_mut(&mut self, place: Place) -> *mut u8 {
        // SAFETY: every place lies inside the block.
        unsafe { self.data().add(place.offset) }
    }

    fn is_box(&self, place: Place) -> bool {
        self.layout.is_box(place.layout)
    }

    fn field_place(&self, name: &str) -> Option<Place> {
        self.layout.field(name).map(|field| Place {
            offset: field.offset,
            layout: field.layout,
        })
    }

    /// The place `segments` reach through fields of classes and tuples
    /// held inline, as `self.meta.name` reaches `name` inside `meta`.
    fn path_place(&self, segments: &[&str]) -> Option<Place> {
        self.layout
            .path(segments)
            .map(|(offset, layout)| Place { offset, layout })
    }

    fn is_present(&self, place: Place) -> bool {
        // SAFETY: a box place is a box slot.
        !self.is_box(place) || unsafe { field_box_ref(self.address(place)) }.is_some()
    }

    /// Writes `value` into the place's dead bytes.
    ///
    /// # Safety
    ///
    /// The place's bytes are dead, and `value` fits its layout.
    unsafe fn write_dead(&mut self, place: Place, value: Value) {
        let address = self.address_mut(place);
        let table = self.layout.table();
        if self.is_box(place) {
            let boxed = (self.layout.ops.field_box)(value, self.layout.type_of(place.layout));
            // SAFETY: the slot's pointer is dead.
            unsafe { std::ptr::write(address.cast::<Option<ElementBox>>(), Some(boxed)) };
        } else if self.holds_laid_out(place, &value) {
            let Value::Instance(InstanceValue {
                fields: InstanceFields::Typed(typed),
                ..
            }) = value
            else {
                unreachable!("checked to keep its fields in the layout")
            };
            // SAFETY: the caller's contract, and the value's block has the
            // place's own layout.
            unsafe { typed.into_element(address) };
        } else {
            // SAFETY: the caller's contract.
            unsafe { (self.layout.ops.write)(table, place.layout, value, address) };
        }
    }

    fn read(&self, place: Place) -> Option<FieldRead<'_>> {
        let address = self.address(place);
        if let Some((none, ty)) = self.layout.optional(place.layout) {
            // SAFETY: the slot holds a box pointer or null.
            let boxed = unsafe { field_box_ref(address) };
            return Some(match boxed {
                // SAFETY: the field keeps its box while the instance is
                // borrowed, and the union is made around the payload.
                Some(boxed) => FieldRead::Lent(unsafe {
                    LentUnion::new(boxed.as_ptr(), |payload| {
                        shared_union_value(ty.clone(), 1 - none, payload)
                    })
                }),
                None => FieldRead::Owned(shared_union_value(ty.clone(), none, Value::Unit)),
            });
        }
        if self.is_box(place) {
            // SAFETY: the slot holds a box pointer.
            return unsafe { field_box_ref(address) }
                .as_ref()
                .map(|boxed| FieldRead::Borrowed(boxed.value()));
        }
        // SAFETY: the place holds a value of its layout.
        Some(FieldRead::Owned(unsafe {
            self.layout.read_inline(place.layout, address)
        }))
    }

    /// Whether `value` is an instance that keeps its fields as the class
    /// held inline at `place` lays them out, with none moved out.
    fn holds_laid_out(&self, place: Place, value: &Value) -> bool {
        let Value::Instance(InstanceValue {
            fields: InstanceFields::Typed(typed),
            ..
        }) = value
        else {
            return false;
        };
        self.layout
            .nested_class(place.layout)
            .is_some_and(|class| std::ptr::eq(class, typed.layout()))
            && typed.len() == typed.layout.fields.len()
    }

    fn fits(&self, place: Place, value: &Value) -> Result<(), String> {
        if self.is_box(place)
            || self.layout.optional(place.layout).is_some()
            || self.holds_laid_out(place, value)
            || (self.layout.ops.fits)(self.layout.table(), place.layout, value)
        {
            return Ok(());
        }
        Err(format!(
            "a `{}` value does not fit a field of type `{}` in class `{}`",
            super::value_type_name(value),
            self.layout.type_of(place.layout),
            self.layout.class_name
        ))
    }

    /// Replaces the value at `place`, dropping the one it held, or fills
    /// it when it is moved out. A value that does not fit is refused, and
    /// the place keeps its value.
    fn set(&mut self, place: Place, value: Value) -> Result<(), String> {
        self.fits(place, &value)?;
        let address = self.address_mut(place);
        if self.is_box(place) {
            // SAFETY: the slot holds a box pointer.
            match unsafe { field_box_mut(address) } {
                Some(boxed) => *boxed.value_mut() = value,
                // SAFETY: the slot is moved out, so its bytes are dead.
                None => unsafe { self.write_dead(place, value) },
            }
            return Ok(());
        }
        // SAFETY: the place holds a value of its layout, dead once dropped,
        // and the new value fits.
        unsafe {
            (self.layout.ops.drop)(self.layout.table(), place.layout, address);
            self.write_dead(place, value);
        }
        Ok(())
    }

    /// Moves the value at `place` out. A place held inline is left zeroed,
    /// so dropping the instance drops nothing of it again.
    fn take(&mut self, place: Place) -> Option<Value> {
        let address = self.address_mut(place);
        if self.is_box(place) {
            // SAFETY: the slot holds a box pointer.
            return unsafe { field_box_mut(address) }
                .take()
                .map(ElementBox::into_value);
        }
        if let Some((none, ty)) = self.layout.optional(place.layout) {
            // SAFETY: the slot holds a box pointer or null.
            let boxed = unsafe { field_box_mut(address) }.take();
            return Some(typed_layout::optional_value(ty.clone(), none, boxed));
        }
        let table = self.layout.table();
        // SAFETY: the place holds a value of its layout, and its bytes are
        // zeroed once it is taken.
        unsafe {
            let value = match self.layout.nested_class(place.layout) {
                Some(class) => crate::list_elements::instance_value(
                    class,
                    TypedFields::from_element(class, address, false),
                ),
                None => (self.layout.ops.take)(table, place.layout, address),
            };
            std::ptr::write_bytes(address, 0, table.get(place.layout).size as usize);
            Some(value)
        }
    }

    /// Runs `edit` on the value at `place`. A box is changed where it is,
    /// and its list view follows the change. A value held inline is moved
    /// out for the edit and written back after it; one the edit leaves
    /// `None`, as a move does, stays zeroed.
    fn edit<R>(&mut self, place: Place, edit: impl FnOnce(&mut Value) -> R) -> Result<R, String> {
        let address = self.address_mut(place);
        if self.is_box(place) {
            // SAFETY: the slot holds a box pointer.
            let boxed = unsafe { field_box_mut(address) }.as_mut().ok_or_else(|| {
                format!(
                    "a field of class `{}` was used after it moved out",
                    self.layout.class_name
                )
            })?;
            let mut value = boxed.value_mut();
            return Ok(edit(&mut value));
        }
        let mut value = self
            .take(place)
            .expect("an inline place always holds a value");
        let result = edit(&mut value);
        let unit = matches!(self.layout.table().get(place.layout).kind, LayoutKind::Unit);
        if matches!(value, Value::Unit) && !unit {
            return Ok(result);
        }
        self.set(place, value)?;
        Ok(result)
    }

    fn missing(&self, path: &str) -> String {
        format!("class `{}` has no field `{path}`", self.layout.class_name)
    }

    /// The fields that are not moved out.
    pub fn len(&self) -> usize {
        self.layout
            .fields
            .iter()
            .filter(|field| {
                self.is_present(Place {
                    offset: field.offset,
                    layout: field.layout,
                })
            })
            .count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn contains_key(&self, name: &str) -> bool {
        self.field_place(name)
            .is_some_and(|place| self.is_present(place))
    }

    /// The names of the fields that are not moved out, in name order.
    pub fn keys(&self) -> impl DoubleEndedIterator<Item = &str> + '_ {
        self.layout.by_name.iter().filter_map(|index| {
            let field = &self.layout.fields[*index];
            self.is_present(Place {
                offset: field.offset,
                layout: field.layout,
            })
            .then_some(field.name.as_str())
        })
    }

    /// Field `name`: borrowed from its box, or read out of the block.
    pub fn get(&self, name: &str) -> Option<FieldRead<'_>> {
        self.read(self.field_place(name)?)
    }

    /// Every field not moved out, with its value, in name order.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = (&str, FieldRead<'_>)> + '_ {
        self.layout.by_name.iter().filter_map(|index| {
            let field = &self.layout.fields[*index];
            self.read(Place {
                offset: field.offset,
                layout: field.layout,
            })
            .map(|value| (field.name.as_str(), value))
        })
    }

    /// Sets field `name`. A name the class has no field for, or a value
    /// that does not fit the field, is refused.
    pub fn insert(&mut self, name: &str, value: Value) -> Result<(), String> {
        let place = self.field_place(name).ok_or_else(|| self.missing(name))?;
        self.set(place, value)
    }

    /// Moves field `name` out.
    pub fn remove(&mut self, name: &str) -> Option<Value> {
        let place = self.field_place(name)?;
        self.take(place)
    }

    /// Runs `edit` on field `name` where it lies.
    pub fn with_field_mut<R>(
        &mut self,
        name: &str,
        edit: impl FnOnce(&mut Value) -> R,
    ) -> Result<R, String> {
        let place = self.field_place(name).ok_or_else(|| self.missing(name))?;
        self.edit(place, edit)
    }

    /// Moves out the value the field path `segments` reaches through
    /// classes and tuples held inline, as `take` of `meta.name` does, or
    /// `None` when the path leaves them.
    pub fn take_path(&mut self, segments: &[&str]) -> Option<Option<Value>> {
        let place = self.path_place(segments)?;
        Some(self.take(place))
    }

    /// Sets the value the field path `segments` reaches, as
    /// [`Self::take_path`] finds it, or gives the value back when the path
    /// leaves the block.
    pub fn set_path(
        &mut self,
        segments: &[&str],
        value: Value,
    ) -> Result<Result<(), String>, Value> {
        match self.path_place(segments) {
            Some(place) => Ok(self.set(place, value)),
            None => Err(value),
        }
    }

    /// Puts `stored` in the place the field path `segments` reaches through
    /// classes and tuples held inline, or moves its value out when `stored`
    /// is `None`, and returns the value the place held: `Unit` when a store
    /// drops it. A place held inline that is moved out stays zeroed until a
    /// store fills it, so nothing reads the instances around it as a value
    /// meanwhile. A box stays in its slot. `stored` comes back when the path
    /// leaves the block.
    pub fn exchange_path(
        &mut self,
        segments: &[&str],
        stored: Option<Value>,
    ) -> Result<Result<Value, String>, Option<Value>> {
        let Some(place) = self.path_place(segments) else {
            return Err(stored);
        };
        let held = if self.is_box(place) && self.is_present(place) {
            self.edit(place, |held| {
                std::mem::replace(held, stored.unwrap_or(Value::Unit))
            })
        } else if let Some(value) = stored {
            self.set(place, value).map(|()| Value::Unit)
        } else {
            self.take(place).ok_or_else(|| {
                format!(
                    "a field of class `{}` was used after it moved out",
                    self.layout.class_name
                )
            })
        };
        Ok(held)
    }

    /// The fields as a map, which [`Self::from_map`] turns back.
    pub fn into_map(self) -> BTreeMap<String, Value> {
        let mut this = std::mem::ManuallyDrop::new(self);
        let layout = this.layout;
        let mut fields = BTreeMap::new();
        for field in &layout.fields {
            if let Some(value) = this.remove(&field.name) {
                fields.insert(field.name.clone(), value);
            }
        }
        // A map has no layout to name the type arguments.
        if let Some(name) = layout.generic_type_name() {
            fields.insert(
                crate::runtime_value::DIRECT_RUNTIME_TYPE_FIELD.to_string(),
                Value::String(name.to_string().into()),
            );
        }
        // SAFETY: every field is moved out, so the block holds nothing to
        // drop.
        unsafe { this.release_storage() };
        fields
    }

    /// Brings the list view of every field box, nested classes included,
    /// up to date after the runtime changed the instance.
    pub fn refresh_views(&self) {
        for offset in &self.layout.boxes {
            // SAFETY: each offset is a box slot of the block.
            if let Some(boxed) = unsafe { field_box_ref(self.data().cast_const().add(*offset)) } {
                boxed.refresh_view();
            }
        }
    }
}

impl Clone for TypedFields {
    fn clone(&self) -> Self {
        let copy = Self::new(self.layout);
        // SAFETY: the block holds a value of the layout, the copy's bytes
        // are dead, and the two blocks are distinct.
        unsafe { self.layout.clone_element(self.data(), copy.data()) };
        copy
    }
}

impl Drop for TypedFields {
    fn drop(&mut self) {
        // The instance that holds the block drops what is in it.
        if self.is_lent() {
            return;
        }
        // SAFETY: the block holds a value of the layout, with null boxes
        // where fields are moved out, and nothing reads it again.
        unsafe {
            if self.layout.drops_boxes_only {
                // The same releases the layout's drop makes, without
                // walking its table.
                for offset in &self.layout.boxes {
                    let slot = self.data().add(*offset).cast::<*mut super::OpaqueValue>();
                    release_nested_box(slot.read());
                }
            } else {
                (self.layout.ops.drop)(self.layout.table(), self.layout.layout.root(), self.data());
            }
            self.release_storage();
        }
    }
}

impl fmt::Debug for TypedFields {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_map().entries(self.iter()).finish()
    }
}

#[cfg(test)]
#[path = "native_class_layouts_tests.rs"]
pub(super) mod tests;

#[cfg(test)]
#[path = "native_optional_fields_tests.rs"]
mod optional_fields_tests;
