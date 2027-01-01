//! Enum variants in their typed layouts (typed-layout step 2f).
//!
//! A variant generated code builds keeps its payloads in one heap block in
//! the layout the compiler computed for the enum in a box
//! ([`aura_core::layout::LayoutBuilder::boxed_enum_layout`]) rather than in
//! a vector of values: each payload generated code holds unboxed, a scalar
//! or a plain record, at its offset, and every other payload, a recursive
//! one included, in a box of its own that the block owns ([`ElementBox`]).
//! A payload box is null while its payload is moved out, and a variant with
//! no payloads has no block. The variant's box carries the enum's access
//! code, the variant's index, and the block's address in its list view, so
//! generated code tests a variant with two compares, reads a scalar payload
//! where it lies, and takes a new reference to a payload's box instead of
//! copying the payload.
//!
//! The rest of the runtime reaches a typed variant through
//! [`crate::runtime_value::VariantPayloads`], as it reaches one whose
//! payloads are values.
//!
//! The block is reached only through its variant, under the variant's
//! access. Generated code never changes a payload in place: a payload box
//! that another reference shares is copied before the runtime changes it
//! ([`ElementBox::value_mut`]), so a reference generated code took keeps
//! the payload it read.

use std::alloc::Layout as AllocLayout;
use std::any::Any;
use std::borrow::Cow;
use std::fmt;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicPtr, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock, RwLock};

use aura_core::layout::{LayoutId, LayoutKind, LayoutTable, ScalarLayout};
use aura_core::types::Type;

use super::typed_layout::{self, FieldOps, TypedLayout};
use super::{
    canonical_runtime_type_name, shared_runtime_type_tag, ElementBox, OpaqueValue, RuntimeTypeTag,
};
use crate::runtime_value::{RuntimeName, Value};

/// The access code of the first enum layout a program registers. Class
/// layouts take the codes from `FIRST_CLASS_ACCESS` up to this one.
pub const FIRST_ENUM_ACCESS: u32 = 0x6000_0000;

/// The layout of one enum type whose variants keep their payloads in
/// place. A generic enum has one per type it is used at.
pub struct EnumLayout {
    /// The access code of a variant box that keeps its payloads in this
    /// layout.
    access: u32,
    layout: TypedLayout,
    /// The name every variant of the layout carries: the enum's name, and
    /// for a generic enum the type it is used at, as tagging a variant
    /// gives it.
    enum_name: RuntimeName,
    /// The type tag of a box that holds a variant of the layout.
    runtime_type: RuntimeName,
    /// The same tag as the registry keeps it, which a new variant's box
    /// records as its shape so generated code does not tag it again.
    tag: Arc<RuntimeTypeTag>,
    variants: Vec<VariantPlan>,
    /// The one frozen box each variant with no payloads is built as, made
    /// on first use, by the variant's index. Zero while there is none.
    unit_boxes: Vec<AtomicUsize>,
    /// The tag of each handle layout's box, by layout id, looked up on
    /// first use so building a payload box compares no types.
    handle_tags: Vec<OnceLock<Option<Arc<RuntimeTypeTag>>>>,
    /// How values move in and out of a variant's block.
    ops: &'static FieldOps,
}

/// A hash is only an admission hint. The runtime compares every byte
/// with the published string before reusing the variant.
#[derive(Default)]
pub(super) struct TextSlot {
    seen: AtomicUsize,
    pub(super) string: AtomicUsize,
    pub(super) variant: AtomicUsize,
}

/// Where one variant keeps its payloads.
struct VariantPlan {
    /// Shared by every value of this variant. The back reference to the
    /// registered layout is available once registration has finished.
    key: OnceLock<VariantKey>,
    /// Initialized only for variants built with a small int64 payload.
    small_integers: OnceLock<Box<[AtomicUsize; 256]>>,
    /// An exact, bounded cache for one short string and no other fields.
    single_text: bool,
    text: OnceLock<Box<[TextSlot]>>,
    /// Bounded table of immutable variants made only of child handles.
    children: OnceLock<Box<[AtomicUsize; 128]>>,
    name: RuntimeName,
    payloads: Vec<Place>,
    /// The offset of each payload kept in a box of its own, in order.
    box_offsets: Vec<usize>,
    /// Whether every payload that needs a drop is one of those boxes, so
    /// releasing the boxes and freeing the block drops the variant.
    drops_boxes_only: bool,
    /// The block of a variant with payloads.
    block: Option<AllocLayout>,
    /// Whether every payload is held in place and needs no drop, so the
    /// block copies as bytes and drops by freeing it.
    bytes_only: bool,
    /// Whether the block is three words or less of bytes only, or of boxes
    /// and bytes only, which the variant keeps in its own
    /// [`TypedPayloads::words`] instead of on the heap: a JSON number or
    /// bool, or a tree node with two boxed children, costs no allocation
    /// beside its box.
    inline: bool,
}

/// A payload's offset in the block and its layout.
#[derive(Clone, Copy)]
struct Place {
    offset: usize,
    layout: LayoutId,
}

impl EnumLayout {
    pub fn access(&self) -> u32 {
        self.access
    }

    pub fn enum_name(&self) -> &RuntimeName {
        &self.enum_name
    }

    pub fn runtime_type(&self) -> &RuntimeName {
        &self.runtime_type
    }

    /// The registry's tag for the layout's type: the shape a variant's box
    /// has from the start.
    pub(crate) fn shape_tag(&self) -> *mut RuntimeTypeTag {
        Arc::as_ptr(&self.tag).cast_mut()
    }

    /// The variant named `name`, by its index.
    pub fn variant_index(&self, name: &str) -> Option<usize> {
        self.variants
            .iter()
            .position(|variant| variant.name.as_str() == name)
    }

    /// The name of variant `index`.
    pub fn variant_name(&self, index: usize) -> Option<&RuntimeName> {
        self.variants.get(index).map(|variant| &variant.name)
    }

    /// The frozen box [`Self::shared_box`] keeps for variant `index`, which
    /// takes no payloads, once the program has made one.
    #[inline]
    pub(crate) fn unit_box(&self, index: usize) -> Option<usize> {
        match self.unit_boxes[index].load(Ordering::Acquire) {
            0 => None,
            stored => Some(stored),
        }
    }

    pub(crate) fn has_single_int64(&self, index: usize) -> bool {
        self.variants.get(index).is_some_and(|plan| {
            matches!(plan.payloads.as_slice(), [Place { offset: 0, layout }]
                if matches!(self.table().get(*layout).kind, LayoutKind::Scalar(ScalarLayout::Int64)))
        })
    }

    /// A frozen box for a unit variant or one small int64. These values
    /// contain no references. Each layout, variant and payload has a
    /// separate slot, so all threads can read the box without retaining it.
    ///
    /// When another thread stores its box first, `discard` gets this
    /// thread's. `keep` gets the slot of a box this call stored, for
    /// freeing it when the program ends.
    pub(crate) fn shared_box(
        &'static self,
        index: usize,
        integer: Option<i64>,
        make: impl FnOnce() -> usize,
        discard: impl FnOnce(usize),
        keep: impl FnOnce(&'static AtomicUsize),
    ) -> Option<usize> {
        let plan = self.variants.get(index)?;
        let slot = match integer {
            None if plan.payloads.is_empty() => &self.unit_boxes[index],
            Some(word) if self.has_single_int64(index) => {
                let byte = u8::try_from(word).ok()?;
                let slots = plan
                    .small_integers
                    .get_or_init(|| Box::new([const { AtomicUsize::new(0) }; 256]));
                &slots[usize::from(byte)]
            }
            _ => return None,
        };
        let stored = slot.load(Ordering::Acquire);
        if stored != 0 {
            return Some(stored);
        }
        let made = make();
        match slot.compare_exchange(0, made, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => {
                keep(slot);
                Some(made)
            }
            Err(winner) => {
                discard(made);
                Some(winner)
            }
        }
    }

    #[inline]
    pub(super) fn has_single_text(&self, index: usize) -> bool {
        self.variants[index].single_text
    }

    /// Reserve at most 256 pairs per string variant. A first observation
    /// records only a hash, so unique text need not live past its owner.
    pub(super) fn repeated_text(
        &'static self,
        index: usize,
        text: &str,
    ) -> Option<&'static TextSlot> {
        debug_assert!(self.has_single_text(index));
        let slots = self.variants[index]
            .text
            .get_or_init(|| (0..256).map(|_| TextSlot::default()).collect());
        let hash = crate::collection_index::hash_str(text) as usize;
        let key = hash | 1;
        for offset in 0..8 {
            let slot = &slots[hash.wrapping_add(offset) % slots.len()];
            let seen = slot.seen.load(Ordering::Relaxed);
            if seen == key {
                return Some(slot);
            }
            if seen == 0
                && slot
                    .seen
                    .compare_exchange(0, key, Ordering::Relaxed, Ordering::Relaxed)
                    .is_ok()
            {
                return None;
            }
        }
        None
    }

    /// Only complete, contiguous handle blocks can be compared as
    /// pointer tuples. In particular a variant with inline scalar fields
    /// still awaits stores from generated code.
    pub(crate) fn child_slots(
        &'static self,
        index: usize,
        count: usize,
    ) -> Option<&'static [AtomicUsize; 128]> {
        let plan = self.variants.get(index)?;
        if !plan.inline
            || plan.payloads.len() != count
            || plan.box_offsets.len() != count
            || !plan
                .box_offsets
                .iter()
                .enumerate()
                .all(|(i, &offset)| offset == i * std::mem::size_of::<usize>())
        {
            return None;
        }
        Some(
            plan.children
                .get_or_init(|| Box::new([const { AtomicUsize::new(0) }; 128])),
        )
    }

    /// Where the tag of a value laid out inline ends, and where its payloads
    /// start.
    fn inline_offsets(&self) -> (u32, usize) {
        match &self.table().get(self.layout.root()).kind {
            LayoutKind::Tagged {
                tag_width,
                payload_offset,
                ..
            } => (u32::from(*tag_width), *payload_offset as usize),
            _ => unreachable!("an enum layout is tagged"),
        }
    }

    /// The bytes a value laid out inline takes.
    pub(crate) fn inline_size(&self) -> usize {
        self.table().get(self.layout.root()).size as usize
    }

    /// The variant of the value laid out inline at `src`, and the address of
    /// its payloads.
    ///
    /// # Safety
    ///
    /// `src` is the address of such a value.
    pub(crate) unsafe fn read_inline(&self, src: *const u8) -> (usize, *const u8) {
        let (width, payloads) = self.inline_offsets();
        // SAFETY: the caller's contract. A tag is little-endian, as every
        // target is.
        unsafe {
            let mut tag = [0u8; 8];
            std::ptr::copy_nonoverlapping(src, tag.as_mut_ptr(), width as usize);
            (u64::from_le_bytes(tag) as usize, src.add(payloads))
        }
    }

    /// Writes variant `index`, whose block is at `block`, inline at `dst`.
    ///
    /// # Safety
    ///
    /// `dst` has room for a value, `block` is the block of such a variant,
    /// and no payload of the enum needs a drop.
    pub(crate) unsafe fn write_inline(&self, index: usize, block: *const u8, dst: *mut u8) {
        let (width, payloads) = self.inline_offsets();
        // SAFETY: the caller's contract.
        unsafe {
            std::ptr::write_bytes(dst, 0, self.inline_size());
            std::ptr::copy_nonoverlapping(
                (index as u64).to_le_bytes().as_ptr(),
                dst,
                width as usize,
            );
            let bytes = self.payload_bytes(index);
            if bytes != 0 {
                std::ptr::copy_nonoverlapping(block, dst.add(payloads), bytes);
            }
        }
    }

    /// The bytes the payloads of variant `index` take, 0 when it has none.
    pub(crate) fn payload_bytes(&self, index: usize) -> usize {
        self.variants[index]
            .payloads
            .iter()
            .map(|place| place.offset + self.table().get(place.layout).size as usize)
            .max()
            .unwrap_or(0)
    }

    /// The offset in the block of each payload of variant `index` that is
    /// kept in a box of its own, in payload order.
    pub(crate) fn box_offsets(&self, index: usize) -> &[usize] {
        &self.variants[index].box_offsets
    }

    fn table(&self) -> &LayoutTable {
        self.layout.table()
    }

    /// The tag a payload box at `place` carries.
    fn handle_tag(&self, place: Place) -> Option<&RuntimeTypeTag> {
        self.handle_tags[place.layout.index()]
            .get_or_init(|| (self.ops.handle_tag)(self.type_of(place)))
            .as_deref()
    }

    fn is_box(&self, place: Place) -> bool {
        matches!(self.table().get(place.layout).kind, LayoutKind::Handle)
    }

    fn type_of(&self, place: Place) -> &Type {
        &self.table().get(place.layout).ty
    }

    fn from_descriptor(descriptor: &str, access: u32) -> Result<Self, String> {
        let layout = TypedLayout::from_descriptor(descriptor)?;
        let table = layout.table();
        let root = table.get(layout.root());
        let LayoutKind::Tagged {
            enum_name: Some(base),
            payload_offset,
            variants,
            ..
        } = &root.kind
        else {
            return Err(format!("`{}` is not an enum laid out in a box", root.ty));
        };
        if aura_core::layout::names_type_param(&root.ty) {
            return Err(format!("`{}` names a type parameter", root.ty));
        }
        // Every recursive payload is a box, so dropping or copying a
        // variant never recurses through the block.
        if table.holds_block(layout.root()) {
            return Err(format!("enum `{}` holds a heap block", root.ty));
        }
        let runtime_type = canonical_runtime_type_name(&root.ty);
        let tag = shared_runtime_type_tag(runtime_type.as_bytes());
        let enum_name = match (&root.ty, &tag.tagged_enum_name) {
            (Type::Named(_, args), Some(tagged)) if !args.is_empty() => tagged.clone(),
            _ => layout_name(base.as_str()),
        };
        let variants: Vec<VariantPlan> = variants
            .iter()
            .map(|variant| {
                let payloads = variant
                    .fields
                    .iter()
                    // The block holds the payloads without the tag, which
                    // the variant keeps beside it.
                    .map(|field| Place {
                        offset: (field.offset - payload_offset) as usize,
                        layout: field.layout,
                    })
                    .collect::<Vec<_>>();
                let end = payloads
                    .iter()
                    .map(|place| place.offset + table.get(place.layout).size as usize)
                    .max();
                let block = end.map(|end| {
                    AllocLayout::from_size_align(end.max(1), layout.align())
                        .expect("layouts keep sizes and alignments an allocation accepts")
                        .pad_to_align()
                });
                let box_offsets = payloads
                    .iter()
                    .filter(|place| matches!(table.get(place.layout).kind, LayoutKind::Handle))
                    .map(|place| place.offset)
                    .collect();
                let bytes_only = payloads.iter().all(|place| !table.needs_drop(place.layout));
                let drops_boxes_only = payloads.iter().all(|place| {
                    matches!(table.get(place.layout).kind, LayoutKind::Handle)
                        || !table.needs_drop(place.layout)
                });
                let inline = (bytes_only || drops_boxes_only)
                    && block.is_some_and(|block| {
                        block.size() <= std::mem::size_of::<InlineWords>()
                            && block.align() <= std::mem::align_of::<InlineWords>()
                    });
                VariantPlan {
                    key: OnceLock::new(),
                    small_integers: OnceLock::new(),
                    single_text: matches!(payloads.as_slice(), [Place {offset: 0, layout}]
                        if matches!(table.get(*layout).kind, LayoutKind::Handle)
                        && table.get(*layout).ty == Type::named("str")),
                    text: OnceLock::new(),
                    children: OnceLock::new(),
                    name: layout_name(variant.name.as_str()),
                    payloads,
                    box_offsets,
                    drops_boxes_only,
                    block,
                    bytes_only,
                    inline,
                }
            })
            .collect();
        let handle_tags = (0..table.len()).map(|_| OnceLock::new()).collect();
        Ok(Self {
            access,
            handle_tags,
            enum_name,
            runtime_type: tag.name.clone(),
            tag,
            layout,
            unit_boxes: variants.iter().map(|_| AtomicUsize::new(0)).collect(),
            variants,
            ops: &typed_layout::FIELD_OPS,
        })
    }
}

impl fmt::Debug for EnumLayout {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("EnumLayout")
            .field("access", &self.access)
            .field("runtime_type", &self.runtime_type)
            .finish_non_exhaustive()
    }
}

/// The enum layout `descriptor` describes, registered under access code
/// `access` on first use. A code another layout holds, or a descriptor
/// registered under another code, is refused.
pub fn register_enum_layout(descriptor: &str, access: u32) -> Result<&'static EnumLayout, String> {
    if !(FIRST_ENUM_ACCESS..super::FIRST_INSTANCE_LIST_ACCESS).contains(&access)
        || access == super::UNREGISTERED_PLAIN_ACCESS
    {
        return Err(format!("{access} is not an enum layout access code"));
    }
    static REGISTRY: OnceLock<RwLock<typed_layout::LayoutRegistry>> = OnceLock::new();
    let build = || {
        let layout: &'static EnumLayout =
            Box::leak(Box::new(EnumLayout::from_descriptor(descriptor, access)?));
        Ok(layout as &'static (dyn Any + Send + Sync))
    };
    let layout = typed_layout::register_layout(
        REGISTRY.get_or_init(Default::default),
        descriptor,
        access,
        &build,
    )?;
    let layout: &'static EnumLayout = layout
        .downcast_ref()
        .expect("the enum layout registry holds enum layouts");
    if layout.enum_name.as_str() == "json.Value" {
        // A test's layout serves only that test's thread (see
        // `TEST_JSON_VALUE_LAYOUT`), so the other tests keep parsing into
        // payloads kept as values.
        #[cfg(test)]
        TEST_JSON_VALUE_LAYOUT.with(|cell| cell.set(Some(layout)));
        #[cfg(not(test))]
        JSON_VALUE_LAYOUT.store(std::ptr::from_ref(layout).cast_mut(), Ordering::Release);
    }
    Ok(layout)
}

/// A name a layout keeps for as long as the program runs, as a static
/// name: every variant built in the layout copies it, and copying or
/// dropping a static name touches no count. A layout is built once per
/// program, so the leaked text is bounded by the program's enums.
fn layout_name(name: &str) -> RuntimeName {
    RuntimeName::from_static(Box::leak(name.to_owned().into_boxed_str()))
}

/// The layout of `json.Value` once the program registered it, which a
/// parse builds its values in.
static JSON_VALUE_LAYOUT: AtomicPtr<EnumLayout> = AtomicPtr::new(std::ptr::null_mut());

#[cfg(test)]
thread_local! {
    /// The `json.Value` layout a test registered on this thread.
    static TEST_JSON_VALUE_LAYOUT: std::cell::Cell<Option<&'static EnumLayout>> =
        const { std::cell::Cell::new(None) };
}

/// The layout of `json.Value`, when the program has registered one.
pub fn json_value_layout() -> Option<&'static EnumLayout> {
    #[cfg(test)]
    if let Some(layout) = TEST_JSON_VALUE_LAYOUT.with(std::cell::Cell::get) {
        return Some(layout);
    }
    // SAFETY: only registered layouts, which live for the rest of the
    // process, are stored.
    unsafe { JSON_VALUE_LAYOUT.load(Ordering::Acquire).as_ref() }
}

/// The cell generated code keeps for one enum layout: its access code and
/// the layout. It is laid out as a plain layout's cell, so one table
/// registers both.
#[repr(C)]
pub struct EnumLayoutCell {
    access: AtomicU32,
    layout: AtomicPtr<EnumLayout>,
}

impl EnumLayoutCell {
    pub const fn new() -> Self {
        Self {
            access: AtomicU32::new(super::UNREGISTERED_PLAIN_ACCESS),
            layout: AtomicPtr::new(std::ptr::null_mut()),
        }
    }
}

impl Default for EnumLayoutCell {
    fn default() -> Self {
        Self::new()
    }
}

/// The layout in `cell`, registered from `descriptor` under `access` and
/// stored there on first use.
///
/// # Safety
///
/// `cell` is null or points to an [`EnumLayoutCell`] that lives for the
/// rest of the process.
pub unsafe fn celled_enum_layout(
    cell: *const EnumLayoutCell,
    descriptor: &[u8],
    access: u32,
) -> Result<&'static EnumLayout, String> {
    let cell = unsafe { cell.as_ref() }.ok_or("direct runtime received a null layout cell")?;
    let stored = cell.layout.load(Ordering::Acquire);
    if !stored.is_null() {
        // SAFETY: only this function stores into the cell, and it stores a
        // registered layout, which lives for the rest of the process.
        return Ok(unsafe { &*stored });
    }
    let descriptor =
        std::str::from_utf8(descriptor).map_err(|_| "a layout descriptor is not UTF-8")?;
    let layout = register_enum_layout(descriptor, access)?;
    cell.access.store(layout.access, Ordering::Release);
    cell.layout
        .store(std::ptr::from_ref(layout).cast_mut(), Ordering::Release);
    Ok(layout)
}

/// The layout registered into `cell`.
///
/// # Safety
///
/// As for [`celled_enum_layout`].
///
/// Inlined into every caller, so a registered layout costs two loads and
/// two tests; the message of a missing one is built out of line.
#[inline(always)]
pub unsafe fn registered_enum_layout(
    cell: *const EnumLayoutCell,
) -> Result<&'static EnumLayout, String> {
    // SAFETY: the caller's contract.
    if let Some(cell) = unsafe { cell.as_ref() } {
        let stored = cell.layout.load(Ordering::Acquire);
        // SAFETY: as in `celled_enum_layout`.
        if let Some(layout) = unsafe { stored.as_ref() } {
            return Ok(layout);
        }
        return Err(missing_enum_layout(false));
    }
    Err(missing_enum_layout(true))
}

/// Why [`registered_enum_layout`] found no layout: a null `cell`, or one
/// nothing was registered into yet.
#[cold]
#[inline(never)]
fn missing_enum_layout(null_cell: bool) -> String {
    if null_cell {
        "direct runtime received a null layout cell".into()
    } else {
        "an enum layout was used before it was registered".into()
    }
}

/// The words a variant whose plan is `inline` keeps its block in.
type InlineWords = [u64; 3];

/// [`VariantKey::inline`] of a variant with a heap block or none.
const HEAP_BLOCK: u8 = 0;
/// [`VariantKey::inline`] of a variant whose block in its words holds
/// bytes only.
const INLINE_BYTES: u8 = 1;
/// [`VariantKey::inline`] of a variant whose block in its words holds
/// payload boxes, which its drop releases.
const INLINE_BOXES: u8 = 2;

/// One word per value identifies both the layout and the variant. This
/// leaves three words for payloads without growing `Value` or its box.
struct VariantKey {
    layout: &'static EnumLayout,
    plan: &'static VariantPlan,
    variant: usize,
    /// `HEAP_BLOCK`, `INLINE_BYTES` or `INLINE_BOXES`.
    inline: u8,
}

/// The payloads of one variant, in its enum's layout.
pub struct TypedPayloads {
    key: &'static VariantKey,
    /// For a variant whose plan is `inline`, its block. Its address is
    /// where the variant lies, so a box that holds the variant points its
    /// view here once the variant is in the box (see `allocate_box`), and
    /// any move of the variant refreshes the view of the box it lands in.
    /// For any other variant, the address of its heap block in the first
    /// word, or 0 for a variant with no payloads or whose block was freed.
    words: std::cell::UnsafeCell<InlineWords>,
}

// SAFETY: the block is reached only through its variant, under the
// variant's access (see the module documentation).
unsafe impl Send for TypedPayloads {}
unsafe impl Sync for TypedPayloads {}

/// The box a payload slot holds, null while its payload is moved out.
///
/// # Safety
///
/// `slot` is the address of a box slot in a live block, and nothing mutates
/// the slot for as long as the result lives.
unsafe fn payload_box_ref<'a>(slot: *const u8) -> &'a Option<ElementBox> {
    // SAFETY: a box slot holds a pointer that is null or owns its box, and
    // `ElementBox` is a transparent `NonNull`.
    unsafe { &*slot.cast::<Option<ElementBox>>() }
}

/// The box a payload slot holds, mutably, null while its payload is moved out.
///
/// # Safety
///
/// `slot` is the address of a box slot in a live block, and nothing else
/// borrows the slot for as long as the result lives.
unsafe fn payload_box_mut<'a>(slot: *mut u8) -> &'a mut Option<ElementBox> {
    // SAFETY: a box slot holds a pointer that is null or owns its box, and
    // `ElementBox` is a transparent `NonNull`.
    unsafe { &mut *slot.cast::<Option<ElementBox>>() }
}

impl TypedPayloads {
    /// Variant `variant` with its block, `data` when it lies on the heap.
    fn with_block(layout: &'static EnumLayout, variant: usize, data: Option<NonNull<u8>>) -> Self {
        let plan = &layout.variants[variant];
        let key = plan.key.get_or_init(|| VariantKey {
            layout,
            plan,
            variant,
            inline: match (plan.inline, plan.bytes_only) {
                (false, _) => HEAP_BLOCK,
                (true, true) => INLINE_BYTES,
                (true, false) => INLINE_BOXES,
            },
        });
        let first = data.map_or(0, |data| data.as_ptr() as usize as u64);
        Self {
            key,
            words: std::cell::UnsafeCell::new([first, 0, 0]),
        }
    }

    /// The heap block, for a variant that keeps one.
    #[inline]
    fn heap(&self) -> Option<NonNull<u8>> {
        if self.key.inline != HEAP_BLOCK {
            return None;
        }
        // SAFETY: nothing writes the words while `&self` lives.
        NonNull::new(unsafe { (*self.words.get())[0] } as usize as *mut u8)
    }

    /// The layout and index of a variant that takes no payloads, which are
    /// all there is to it. `None` for any other variant.
    #[inline]
    pub(crate) fn unit(&self) -> Option<(&'static EnumLayout, usize)> {
        self.key
            .plan
            .payloads
            .is_empty()
            .then_some((self.key.layout, self.key.variant))
    }

    /// Forgets the heap block, which the caller frees.
    fn forget_heap(&mut self) {
        if self.key.inline == HEAP_BLOCK {
            self.words.get_mut()[0] = 0;
        }
    }

    /// Variant `variant` with every payload moved out: scalars are zero and
    /// every box is null.
    ///
    /// Inlined, so a variant without a heap block is written in place
    /// with no call; a heap block still comes from its pool's call.
    #[inline(always)]
    pub fn new(layout: &'static EnumLayout, variant: usize) -> Self {
        let plan = &layout.variants[variant];
        let data = plan
            .block
            .filter(|_| !plan.inline)
            .map(|block| super::allocate_layout_block(block, true));
        Self::with_block(layout, variant, data)
    }

    /// The variant `variant_name` of `layout` holding `payloads`, when the
    /// variant takes that many and each fits its place. Otherwise the
    /// payloads come back.
    pub fn from_values(
        layout: &'static EnumLayout,
        variant_name: &str,
        payloads: Vec<Value>,
    ) -> Result<Self, Vec<Value>> {
        let Some(variant) = layout.variant_index(variant_name) else {
            return Err(payloads);
        };
        let plan = &layout.variants[variant];
        let fits = plan.payloads.len() == payloads.len()
            && plan.payloads.iter().zip(&payloads).all(|(place, value)| {
                layout.is_box(*place) || (layout.ops.fits)(layout.table(), place.layout, value)
            });
        if !fits {
            return Err(payloads);
        }
        // Every place is written below; track initialized count so an unwind
        // drops only slots already written before freeing the block.
        let mut partial = PartialTypedPayloads::new(Self::uninit(layout, variant));
        for value in payloads {
            // SAFETY: each place is dead, and the value fits it.
            unsafe { partial.write_next(value) };
        }
        Ok(partial.finish())
    }

    /// [`Self::from_values`] for a variant that takes one payload, with no
    /// vector of payloads to build: a parse makes every `json.Value` this
    /// way.
    pub fn from_value(
        layout: &'static EnumLayout,
        variant_name: &str,
        payload: Value,
    ) -> Result<Self, Value> {
        let Some(variant) = layout.variant_index(variant_name) else {
            return Err(payload);
        };
        let plan = &layout.variants[variant];
        let [place] = plan.payloads.as_slice() else {
            return Err(payload);
        };
        if !layout.is_box(*place) && !(layout.ops.fits)(layout.table(), place.layout, &payload) {
            return Err(payload);
        }
        let mut partial = PartialTypedPayloads::new(Self::uninit(layout, variant));
        // SAFETY: the place is dead, and the value fits it.
        unsafe { partial.write_next(payload) };
        Ok(partial.finish())
    }

    /// [`Self::from_value`] for the variant at index `variant`, which the
    /// caller looked up once.
    pub fn from_value_at(
        layout: &'static EnumLayout,
        variant: usize,
        payload: Value,
    ) -> Result<Self, Value> {
        let Some(plan) = layout.variants.get(variant) else {
            return Err(payload);
        };
        let [place] = plan.payloads.as_slice() else {
            return Err(payload);
        };
        if !layout.is_box(*place) && !(layout.ops.fits)(layout.table(), place.layout, &payload) {
            return Err(payload);
        }
        let mut partial = PartialTypedPayloads::new(Self::uninit(layout, variant));
        // SAFETY: the place is dead, and the value fits it.
        unsafe { partial.write_next(payload) };
        Ok(partial.finish())
    }

    /// Variant `variant` with a block whose bytes are dead. The caller
    /// writes every payload before the variant is read, copied, or dropped.
    fn uninit(layout: &'static EnumLayout, variant: usize) -> Self {
        let plan = &layout.variants[variant];
        let data = plan
            .block
            .filter(|_| !plan.inline)
            .map(|block| super::allocate_layout_block(block, false));
        Self::with_block(layout, variant, data)
    }

    pub fn layout(&self) -> &'static EnumLayout {
        self.key.layout
    }

    /// The variant's index in its enum.
    pub fn variant(&self) -> usize {
        self.key.variant
    }

    pub fn variant_name(&self) -> &'static RuntimeName {
        &self.key.plan.name
    }

    /// The block's address, which generated code reads payloads at, or 0
    /// for a variant with no payloads.
    pub fn data(&self) -> usize {
        self.block().map_or(0, |data| data as usize)
    }

    /// Whether the variant keeps its block in itself, so the block's
    /// address changes when the variant moves.
    pub fn is_inline(&self) -> bool {
        self.key.inline != HEAP_BLOCK
    }

    fn block(&self) -> Option<*const u8> {
        if self.is_inline() {
            return Some(self.words.get().cast_const().cast());
        }
        self.heap().map(|data| data.as_ptr().cast_const())
    }

    fn block_mut(&mut self) -> Option<*mut u8> {
        if self.is_inline() {
            return Some(self.words.get().cast());
        }
        self.heap().map(NonNull::as_ptr)
    }

    fn places(&self) -> &'static [Place] {
        &self.key.plan.payloads
    }

    fn place(&self, index: usize) -> Option<Place> {
        self.places().get(index).copied()
    }

    fn address(&self, place: Place) -> *const u8 {
        let data = self.block().expect("a variant with payloads has a block");
        // SAFETY: every place lies inside the block.
        unsafe { data.add(place.offset) }
    }

    fn address_mut(&mut self, place: Place) -> *mut u8 {
        let data = self
            .block_mut()
            .expect("a variant with payloads has a block");
        // SAFETY: every place lies inside the block.
        unsafe { data.add(place.offset) }
    }

    /// Writes `value` into the dead bytes of payload `index`.
    ///
    /// # Safety
    ///
    /// The payload's bytes are dead, and `value` fits its place.
    unsafe fn write_dead(&mut self, index: usize, value: Value) {
        let place = self.places()[index];
        let address = self.address_mut(place);
        if self.key.layout.is_box(place) {
            let boxed = (self.key.layout.ops.tagged_box)(value, self.key.layout.handle_tag(place));
            // SAFETY: the slot's pointer is dead.
            unsafe { std::ptr::write(address.cast::<Option<ElementBox>>(), Some(boxed)) };
        } else {
            // SAFETY: the caller's contract.
            unsafe {
                (self.key.layout.ops.write)(self.key.layout.table(), place.layout, value, address)
            };
        }
    }

    /// How many payloads the variant takes.
    pub fn len(&self) -> usize {
        self.places().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The box that holds payload `index`, when the payload is kept in one
    /// and is not moved out. A variant whose boxes were released with its
    /// block (see [`Self::release_boxes`]) holds none.
    pub fn payload_box(&self, index: usize) -> Option<&ElementBox> {
        let place = self.place(index)?;
        if !self.key.layout.is_box(place) || self.block().is_none() {
            return None;
        }
        // SAFETY: the slot holds a box pointer, and `&self` keeps the block.
        unsafe { payload_box_ref(self.address(place)) }.as_ref()
    }

    /// Whether the variant holds no box: its payloads are bytes only, or
    /// its boxes were released with its block (see
    /// [`Self::release_boxes`]). Such a variant has nothing to drop but
    /// its block, so its drop looks for no nested variant.
    #[inline]
    pub fn holds_no_box(&self) -> bool {
        match self.key.inline {
            // No heap block is no block, so the plan is read only for a
            // heap block.
            HEAP_BLOCK => self.heap().is_none() || self.key.plan.bytes_only,
            INLINE_BYTES => true,
            // Released boxes leave the words clear (see `release_boxes`),
            // which is tested first.
            // SAFETY: nothing writes the words while `&self` lives.
            _ => (unsafe { *self.words.get() }) == [0; 3] || self.inline_boxes_released(),
        }
    }

    /// Whether every box slot of a block kept in the words is null.
    #[inline(never)]
    fn inline_boxes_released(&self) -> bool {
        let plan = self.key.plan;
        let block = self.words.get().cast_const().cast::<u8>();
        plan.box_offsets.iter().all(|offset| {
            // SAFETY: the offset is a box slot of the block in the words,
            // and `&self` keeps it.
            unsafe { payload_box_ref(block.add(*offset)) }.is_none()
        })
    }

    /// Whether `leaf` holds for the value of every payload box that is not
    /// moved out. A payload held in place is a scalar or a plain record,
    /// which copies as bytes.
    pub fn boxed_payloads_all(&self, leaf: impl Fn(&Value) -> bool) -> bool {
        // A variant whose payloads need no drop holds no box.
        self.key.plan.bytes_only
            || (0..self.len()).all(|index| {
                self.payload_box(index)
                    .is_none_or(|boxed| leaf(boxed.value()))
            })
    }

    /// A copy of the variant whose payload boxes hold `values`, in order,
    /// one for each box that is not moved out, under the tags of the boxes
    /// they copy. The payloads held in place are copied from this block.
    /// A walk that copies a deep variant one box at a time builds the copy
    /// this way.
    ///
    /// # Panics
    ///
    /// When `values` runs out before the boxes do.
    pub fn copy_with_boxes(&self, mut values: impl Iterator<Item = Value>) -> Self {
        let mut copy = Self::new(self.key.layout, self.variant());
        let table = self.key.layout.table();
        for place in self.places() {
            let (source, target) = (self.address(*place), copy.address_mut(*place));
            if !self.key.layout.is_box(*place) {
                // SAFETY: the place holds a value of its layout, the copy's
                // bytes are dead, and the two blocks are distinct.
                unsafe { (self.key.layout.ops.clone)(table, place.layout, source, target) };
                continue;
            }
            // SAFETY: both slots hold box pointers, and the copy's is null.
            if let Some(boxed) = unsafe { payload_box_ref(source) }.as_ref() {
                let value = values.next().expect("one value for each payload box");
                *unsafe { payload_box_mut(target) } = Some(boxed.copy_with(value));
            }
        }
        copy
    }

    /// Payload `index`: borrowed from its box, or read out of the block. A
    /// moved-out payload reads as `None`, the unit value a moved-out payload
    /// of a vector of values holds.
    pub fn get(&self, index: usize) -> Option<Cow<'_, Value>> {
        let place = self.place(index)?;
        let address = self.address(place);
        if self.key.layout.is_box(place) {
            // SAFETY: the slot holds a box pointer.
            return Some(match unsafe { payload_box_ref(address) }.as_ref() {
                Some(boxed) => Cow::Borrowed(boxed.value()),
                None => Cow::Owned(Value::Unit),
            });
        }
        // SAFETY: the place holds a value of its layout.
        Some(Cow::Owned(unsafe {
            (self.key.layout.ops.read)(self.key.layout.table(), place.layout, address)
        }))
    }

    /// The bits of payload `index` when the block holds it in place as an
    /// `int64`, a `float64`, or a `bool`: the integer, the float's bits, or
    /// 0 or 1. `None` for any other payload.
    pub fn scalar_bits(&self, index: usize) -> Option<(ScalarLayout, i64)> {
        let place = self.place(index)?;
        let LayoutKind::Scalar(scalar) = self.key.layout.table().get(place.layout).kind else {
            return None;
        };
        let address = self.address(place);
        // SAFETY: the place holds a scalar of its layout, at its alignment.
        let bits = unsafe {
            match scalar {
                ScalarLayout::Int64 | ScalarLayout::Float64 => address.cast::<i64>().read(),
                ScalarLayout::Bool => i64::from(address.read() != 0),
                _ => return None,
            }
        };
        Some((scalar, bits))
    }

    /// Every payload, in order.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = Cow<'_, Value>> + '_ {
        (0..self.len()).map(|index| self.get(index).expect("index in range"))
    }

    /// Moves payload `index` out, leaving its place moved out: a null box,
    /// or zeroed bytes. A moved-out payload gives the unit value.
    pub fn take(&mut self, index: usize) -> Option<Value> {
        let place = self.place(index)?;
        let address = self.address_mut(place);
        if self.key.layout.is_box(place) {
            // SAFETY: the slot holds a box pointer.
            return Some(
                unsafe { payload_box_mut(address) }
                    .take()
                    .map_or(Value::Unit, ElementBox::into_value),
            );
        }
        let table = self.key.layout.table();
        // SAFETY: the place holds a value of its layout, and its bytes are
        // zeroed once it is taken.
        unsafe {
            let value = (self.key.layout.ops.take)(table, place.layout, address);
            std::ptr::write_bytes(address, 0, table.get(place.layout).size as usize);
            Some(value)
        }
    }

    /// Moves the box that holds payload `index` out, leaving its place
    /// moved out. `None` when the payload is held in place or already
    /// moved out.
    pub fn take_box(&mut self, index: usize) -> Option<ElementBox> {
        let place = self.place(index)?;
        if !self.key.layout.is_box(place) {
            return None;
        }
        // SAFETY: the slot holds a box pointer, and `&mut self` keeps the
        // block.
        unsafe { payload_box_mut(self.address_mut(place)) }.take()
    }

    /// The payloads as values, which [`Self::from_values`] turns back.
    pub fn into_vec(self) -> Vec<Value> {
        let mut this = std::mem::ManuallyDrop::new(self);
        let payloads = (0..this.len())
            .map(|index| this.take(index).expect("index in range"))
            .collect();
        if let (Some(data), Some(block)) = (this.heap(), this.key.plan.block) {
            // SAFETY: every payload is moved out, so the block holds nothing
            // to drop, and it came from the pool with this layout.
            unsafe { super::free_layout_block(data, block) };
        }
        payloads
    }

    /// Hands each payload box to `release`, which takes over its
    /// reference, and frees the block, when every payload that needs a drop
    /// is kept in a box, so the variant drops nothing more. Otherwise does
    /// nothing and gives false.
    pub(crate) fn release_boxes(&mut self, mut release: impl FnMut(*mut OpaqueValue)) -> bool {
        let plan = self.key.plan;
        if !plan.drops_boxes_only {
            return false;
        }
        let (Some(data), Some(block)) = (self.block_mut(), plan.block) else {
            return false;
        };
        for &offset in &plan.box_offsets {
            // SAFETY: the offset is a box slot of the block, and `&mut self`
            // keeps it.
            if let Some(boxed) = unsafe { payload_box_mut(data.add(offset)) }.take() {
                release(std::mem::ManuallyDrop::new(boxed).as_ptr());
            }
        }
        // A block kept in the words holds nothing to drop now, and is
        // cleared so its drop finds that at once; a heap block is freed.
        if self.is_inline() {
            *self.words.get_mut() = [0; 3];
        }
        if let Some(heap) = self.heap() {
            self.forget_heap();
            // SAFETY: the block holds nothing to drop now and came from the
            // pool with this layout.
            unsafe { super::free_layout_block(heap, block) };
        }
        true
    }

    /// Brings the list view of every payload box up to date after the
    /// runtime changed the variant.
    pub fn refresh_views(&self) {
        for index in 0..self.len() {
            if let Some(boxed) = self.payload_box(index) {
                boxed.refresh_view();
            }
        }
    }
}

impl Clone for TypedPayloads {
    fn clone(&self) -> Self {
        let plan = self.key.plan;
        if plan.bytes_only {
            if self.is_inline() {
                return Self {
                    key: self.key,
                    // SAFETY: nothing writes the words while `&self` lives.
                    words: std::cell::UnsafeCell::new(unsafe { *self.words.get() }),
                };
            }
            let data = self.heap().zip(plan.block).map(|(data, block)| {
                let copy = super::allocate_layout_block(block, false);
                // SAFETY: both blocks have this layout's size, every byte of
                // the source is initialized, and the blocks are distinct.
                unsafe {
                    std::ptr::copy_nonoverlapping(data.as_ptr(), copy.as_ptr(), block.size())
                };
                copy
            });
            return Self::with_block(self.key.layout, self.variant(), data);
        }
        let mut copy = Self::new(self.key.layout, self.variant());
        let table = self.key.layout.table();
        for place in self.places() {
            // SAFETY: each place of the block holds a value of its layout,
            // the copy's bytes are dead, and the two blocks are distinct.
            unsafe {
                (self.key.layout.ops.clone)(
                    table,
                    place.layout,
                    self.address(*place),
                    copy.address_mut(*place),
                )
            };
        }
        copy
    }
}

/// Tracks how many leading payload slots have been initialized during
/// [`TypedPayloads`] construction so an unwind drops only initialized slots
/// before releasing the backing block.
struct PartialTypedPayloads {
    typed: std::mem::ManuallyDrop<TypedPayloads>,
    initialized: usize,
}

impl PartialTypedPayloads {
    fn new(typed: TypedPayloads) -> Self {
        Self {
            typed: std::mem::ManuallyDrop::new(typed),
            initialized: 0,
        }
    }

    /// Writes `value` into the next uninitialized slot and advances the
    /// initialized count only after the write completes without unwinding.
    ///
    /// # Safety
    ///
    /// The next slot index is in bounds, its bytes are dead, and `value` fits.
    unsafe fn write_next(&mut self, value: Value) {
        let index = self.initialized;
        // SAFETY: caller's contract.
        unsafe { self.typed.write_dead(index, value) };
        self.initialized = index + 1;
    }

    fn finish(mut self) -> TypedPayloads {
        // SAFETY: all slots are initialized and `forget(self)` suppresses
        // `PartialTypedPayloads::drop`.
        let typed = unsafe { std::mem::ManuallyDrop::take(&mut self.typed) };
        std::mem::forget(self);
        typed
    }
}

impl Drop for PartialTypedPayloads {
    fn drop(&mut self) {
        let plan = self.typed.key.plan;
        let Some(block) = plan.block else {
            return;
        };
        if !plan.bytes_only {
            let table = self.typed.key.layout.table();
            for index in 0..self.initialized {
                let place = self.typed.places()[index];
                // SAFETY: slots `0..self.initialized` were written and are live.
                unsafe {
                    (self.typed.key.layout.ops.drop)(
                        table,
                        place.layout,
                        self.typed.address_mut(place),
                    );
                }
            }
        }
        if let Some(data) = self.typed.heap() {
            // SAFETY: initialized slots were dropped above and the block came
            // from the pool.
            unsafe { super::free_layout_block(data, block) };
        }
    }
}

impl Drop for TypedPayloads {
    // A variant with no heap block, which every variant freed from
    // generated code is once its boxes are released, drops nothing, so
    // that test inlines and the rest stays out of line.
    #[inline]
    fn drop(&mut self) {
        match self.key.inline {
            HEAP_BLOCK => {
                if let Some(data) = self.heap() {
                    self.drop_block(Some(data));
                }
            }
            // Cleared words hold no box, as a released variant's do.
            INLINE_BOXES if *self.words.get_mut() != [0; 3] => self.drop_block(None),
            _ => {}
        }
    }
}

impl TypedPayloads {
    /// [`Drop::drop`] of a variant whose payloads lie in the heap block
    /// `data`, or in its words when that is `None`: drops each payload and
    /// frees a heap block.
    #[inline(never)]
    fn drop_block(&mut self, data: Option<NonNull<u8>>) {
        let plan = self.key.plan;
        let Some(block) = plan.block else {
            return;
        };
        let Some(data) = data else {
            let table = self.key.layout.table();
            // SAFETY: each place holds a value of its layout, with null
            // boxes where payloads are moved out, and nothing reads the
            // block again.
            unsafe {
                for place in self.places() {
                    (self.key.layout.ops.drop)(table, place.layout, self.address_mut(*place));
                }
            }
            return;
        };
        if plan.bytes_only {
            // SAFETY: the block holds nothing to drop and came from the pool
            // with this layout.
            unsafe { super::free_layout_block(data, block) };
            return;
        }
        let table = self.key.layout.table();
        // SAFETY: each place holds a value of its layout, with null boxes
        // where payloads are moved out, and nothing reads the block again.
        unsafe {
            for place in self.places() {
                (self.key.layout.ops.drop)(table, place.layout, self.address_mut(*place));
            }
            super::free_layout_block(data, block);
        }
    }
}

impl fmt::Debug for TypedPayloads {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_list().entries(self.iter()).finish()
    }
}

#[cfg(test)]
#[path = "native_enum_layouts_tests.rs"]
mod tests;
