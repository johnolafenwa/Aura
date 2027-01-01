//! Plain records in their typed layouts (typed-layout step 2c).
//!
//! A plain class, one whose fields own no handle, lives in generated code
//! as words: one per scalar field, with nested plain classes flattened.
//! Where such a value meets the runtime it crosses in its typed layout (see
//! `architecture_docs/24-typed-layouts-design-note.md`). A list of them
//! keeps each value's bytes in place, and generated code loads and stores
//! the fields at their layout offsets. A box is made or read, and a field
//! of a boxed instance is read, with one call that copies the bytes rather
//! than one call per field.
//!
//! Each record type gets a cell, a data object the runtime fills with the
//! registered layout, and a list access code, `FIRST_PLAIN_ACCESS` plus the
//! cell's position. The main wrapper registers every layout under its code
//! before the program's first call, so generated code compares a list's
//! code against a constant.

use aura_core::layout::{
    encode_descriptor, LayoutBuilder, LayoutEnv, LayoutId, LayoutKind, LayoutTable, ScalarLayout,
};
use aura_runtime::native_runtime::{
    FIRST_CLASS_ACCESS, FIRST_PLAIN_ACCESS, PLAIN_LAYOUT_CELL_ACCESS_OFFSET,
    PLAIN_LAYOUT_CELL_BYTES, UNREGISTERED_PLAIN_ACCESS,
};

use super::*;

/// One scalar of a record: its byte offset in the layout and its kind, in
/// the order of the record's words.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct PlainLeaf {
    pub(super) offset: i32,
    pub(super) kind: ScalarKind,
    /// Whether the word is the bits of a float, as a union keeps one, and not
    /// the float.
    pub(super) bits: bool,
}

/// The typed layout of a plain class whose fields are all scalars or
/// nested plain classes, as generated code reads and writes it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct PlainRecord {
    cell: DataHandle,
    /// The list access code of a list that keeps these values in place.
    access: i64,
    /// One leaf per word of the record's direct type.
    leaves: Vec<PlainLeaf>,
    /// The layout's size in bytes.
    size: u32,
    /// The bytes one element takes in a list: the size rounded up to whole
    /// words.
    stride: i64,
    /// The byte offsets of the stride's words that no 8-byte leaf fills,
    /// which a store into a list zeroes first.
    partial_words: Vec<i32>,
}

impl PlainRecord {
    /// Whether copying whole list elements, including their stride, produces
    /// the bytes that C expects. Distinct native and C padding take the
    /// field-by-field conversion path.
    pub(super) fn matches_c_layout(&self, layout: &crate::c_layout::CStruct) -> bool {
        if layout.has_controlled_layout() {
            return false;
        }
        if !layout.is_plain() || layout.size() as i64 != self.stride {
            return false;
        }
        let leaves = layout.leaves();
        leaves.len() == self.leaves.len()
            && leaves.iter().zip(&self.leaves).all(|(c, native)| {
                c.offset == native.offset as usize
                    && super::foreign::foreign_scalar(c.scalar.ffi_type())
                        .is_some_and(|scalar| scalar.kind == native.kind)
            })
    }
}

/// The records a module's code uses, by class name, and their cells.
pub(super) struct PlainRecords {
    pub(super) env: LayoutEnv,
    by_class: HashMap<String, Option<PlainRecord>>,
    /// The class layouts the module's code uses, by class name (see
    /// `native_codegen_classes.rs`).
    pub(super) classes: HashMap<String, Option<super::classes::ClassRecord>>,
    /// The enum layouts the module's code uses, by the type's descriptor
    /// (see `native_codegen_enums.rs`).
    pub(super) enums: HashMap<String, Option<super::enums::EnumRecord>>,
    /// The module's Copy classes, whose instances keep every field inline.
    pub(super) copy_classes: HashSet<String>,
    pub(super) hooked_classes: HashSet<String>,
    pub(super) owner_types: HashSet<String>,
    /// The enums kept in words, which a class keeps inline.
    pub(super) word_enums: HashSet<String>,
    /// The words of each such enum asked about.
    pub(super) enum_words:
        std::cell::RefCell<HashMap<String, std::rc::Rc<super::word_enums::EnumWords>>>,
    /// The plain records made so far, which number their access codes.
    plain_count: u32,
    /// Each cell with its type's descriptor and access code, in the order
    /// they were made.
    cells: Vec<(DataHandle, String, u64)>,
}

impl PlainRecord {
    /// The cell of the record's layout.
    pub(super) fn cell(&self) -> DataHandle {
        self.cell
    }

    /// The bytes one element takes in a list.
    pub(super) fn stride(&self) -> i64 {
        self.stride
    }

    /// One leaf per word of the record.
    pub(super) fn leaves(&self) -> &[PlainLeaf] {
        &self.leaves
    }
}

/// The leaves of the place `projection` names inside a `direct` value whose
/// leaves are `leaves`, the whole value for an empty projection, when the
/// place is a `place_ty`.
pub(super) fn place_leaves(
    leaves: &[PlainLeaf],
    direct: &DirectType,
    projection: &str,
    place_ty: &DirectType,
) -> Option<Vec<PlainLeaf>> {
    let mut current = direct;
    let mut start = 0;
    for segment in projection.split('.').filter(|segment| !segment.is_empty()) {
        let DirectType::PlainClass(class) = current else {
            return None;
        };
        let mut found = None;
        for field in &class.fields {
            if field.name == segment {
                found = Some(&field.ty);
                break;
            }
            start += field.ty.abi_types().len();
        }
        current = found?;
    }
    let end = start + current.abi_types().len();
    (current == place_ty)
        .then(|| leaves.get(start..end).map(<[PlainLeaf]>::to_vec))
        .flatten()
}

impl PlainRecords {
    pub(super) fn new(module: &MirModule) -> Self {
        Self {
            env: crate::mir::layout::layout_env(module),
            by_class: HashMap::new(),
            classes: HashMap::new(),
            enums: HashMap::new(),
            owner_types: super::class_drop::owner_types(module),
            word_enums: super::word_enums::names(module),
            enum_words: Default::default(),
            hooked_classes: module
                .classes
                .iter()
                .filter(|class| {
                    class
                        .methods
                        .iter()
                        .any(|m| m.name == crate::sema::DROP_HOOK)
                })
                .map(|c| c.name.clone())
                .collect(),
            copy_classes: module
                .classes
                .iter()
                .filter(|class| class.copy)
                .map(|class| class.name.clone())
                .collect(),
            plain_count: 0,
            cells: Vec::new(),
        }
    }

    /// The cells the main wrapper registers, with their descriptors and
    /// access codes.
    pub(super) fn cells(&self) -> &[(DataHandle, String, u64)] {
        &self.cells
    }

    /// Declares a cell for the layout of `ty`, which the main wrapper
    /// registers under `access`. The access code reads as unregistered
    /// until the runtime fills the cell.
    pub(super) fn declare_cell(
        &mut self,
        ty: &Type,
        access: u64,
        object: &mut dyn ModuleBackend,
    ) -> std::result::Result<DataHandle, String> {
        let descriptor = match encode_descriptor(ty, &self.env) {
            Ok(descriptor) => descriptor,
            Err(error) => return Err(error.0),
        };
        self.declare_cell_for(descriptor, access, object)
    }

    /// Declares a cell for the layout `descriptor` describes, which the main
    /// wrapper registers under `access`.
    pub(super) fn declare_cell_for(
        &mut self,
        descriptor: String,
        access: u64,
        object: &mut dyn ModuleBackend,
    ) -> std::result::Result<DataHandle, String> {
        // Named by its layout, and by its place among equal ones, so a cell
        // keeps its symbol whatever others the program has.
        let equal = self.cells.iter().filter(|(_, held, _)| *held == descriptor);
        let name = format!(
            "aura_plain_layout_{}_{}",
            &crate::sha256_hex(descriptor.as_bytes())[..32],
            equal.count()
        );
        let cell = try_or_string_error!(
            object.declare_data(&name, Linkage::Local, true),
            "failed to declare a plain layout cell: {}"
        );
        let mut bytes = vec![0u8; PLAIN_LAYOUT_CELL_BYTES];
        let at = PLAIN_LAYOUT_CELL_ACCESS_OFFSET as usize;
        bytes[at..at + 4].copy_from_slice(&UNREGISTERED_PLAIN_ACCESS.to_le_bytes());
        let mut data = DataDescription::new(bytes);
        data.align = Some(8);
        try_or_string_error!(
            object.define_data(cell, data),
            "failed to define a plain layout cell: {}"
        );
        self.cells.push((cell, descriptor, access));
        Ok(cell)
    }

    /// The record of `class`, made on first use, for code that has no
    /// function compiler.
    pub(super) fn thunk_record(
        &mut self,
        class: &PlainClassType,
        object: &mut dyn ModuleBackend,
    ) -> std::result::Result<PlainRecord, String> {
        self.record(&DirectType::PlainClass(class.clone()), object)?
            .ok_or_else(|| format!("direct backend has no layout for `{}`", class.class_name))
    }

    /// The record of `ty`, when it is a plain class whose values a queue
    /// takes and gives as their words.
    pub(super) fn queue_record(
        &mut self,
        ty: &DirectType,
        object: &mut dyn ModuleBackend,
    ) -> std::result::Result<Option<PlainRecord>, String> {
        match ty {
            DirectType::PlainClass(class) if !class.is_enum => self.record(ty, object),
            _ => Ok(None),
        }
    }

    /// The record of a plain class or a union in words, made on first use. A
    /// union whose members keep a word in different bytes, a class with such
    /// a field, or one whose layout the runtime cannot keep in place, has
    /// none and keeps its boxed paths.
    fn record(
        &mut self,
        direct: &DirectType,
        object: &mut dyn ModuleBackend,
    ) -> std::result::Result<Option<PlainRecord>, String> {
        let name = render_direct_type(direct);
        if let Some(record) = self.by_class.get(&name) {
            return Ok(record.clone());
        }
        let ty = direct_type_to_type(direct);
        let record = match self.layout_of(&ty, direct) {
            Some((leaves, size)) => Some(self.declare_record(&ty, leaves, size, object)?),
            None => None,
        };
        self.by_class.insert(name, record.clone());
        Ok(record)
    }

    /// The leaves and size of `ty`'s layout, when it is one generated
    /// code reads in place. A layout over 4 GiB keeps the boxed paths.
    fn layout_of(&self, ty: &Type, direct: &DirectType) -> Option<(Vec<PlainLeaf>, u32)> {
        let mut builder = LayoutBuilder::new(&self.env);
        let id = builder.layout(ty).ok()?;
        let table = builder.into_table();
        let layout = table.get(id);
        if table.needs_drop(id) || layout.size == 0 || layout.align > 8 {
            return None;
        }
        let mut leaves = Vec::new();
        collect_leaves(&table, id, direct, 0, &mut leaves)
            .then_some((leaves, u32::try_from(layout.size).ok()?))
    }

    fn declare_record(
        &mut self,
        ty: &Type,
        leaves: Vec<PlainLeaf>,
        size: u32,
        object: &mut dyn ModuleBackend,
    ) -> std::result::Result<PlainRecord, String> {
        let access = i64::from(FIRST_PLAIN_ACCESS) + i64::from(self.plain_count);
        if access >= i64::from(FIRST_CLASS_ACCESS) {
            return Err("direct backend made too many plain layouts".to_string());
        }
        self.plain_count += 1;
        let cell = self.declare_cell(ty, access as u64, object)?;
        let stride = u64::from(size).div_ceil(8) * 8;
        let partial_words = (0..stride)
            .step_by(8)
            .filter(|word| {
                !leaves
                    .iter()
                    .any(|leaf| leaf.offset as u64 == *word && leaf_bytes(leaf.kind) == 8)
            })
            .map(|word| word as i32)
            .collect();
        Ok(PlainRecord {
            cell,
            access,
            leaves,
            size,
            stride: stride as i64,
            partial_words,
        })
    }
}

/// Collects the leaves of `direct`, laid out as `id` at `base`, or returns
/// false when the two do not match leaf for leaf.
pub(super) fn collect_leaves(
    table: &LayoutTable,
    id: LayoutId,
    direct: &DirectType,
    base: u64,
    leaves: &mut Vec<PlainLeaf>,
) -> bool {
    let Ok(offset) = i32::try_from(base) else {
        return false;
    };
    match (direct, &table.get(id).kind) {
        (DirectType::PlainClass(class), LayoutKind::Tagged { .. }) if class.is_enum => {
            let words = super::word_enums::EnumWords::of(table, id);
            let Some(words) = words.and_then(|words| words.leaves(base)) else {
                return false;
            };
            if words.len() != class.fields.len() {
                return false;
            }
            leaves.extend(words);
            true
        }
        (DirectType::Union(union), LayoutKind::Tagged { variants, .. })
            if !union.owns_handles() && variants.len() == union.members.len() =>
        {
            let members = union.members.iter().zip(variants).map(|(member, variant)| {
                let [field] = variant.fields.as_slice() else {
                    return None;
                };
                let mut leaves = Vec::new();
                collect_leaves(
                    table,
                    field.layout,
                    &member.ty,
                    base + field.offset,
                    &mut leaves,
                )
                .then_some(leaves)
            });
            let Some(words) = members
                .collect::<Option<Vec<_>>>()
                .and_then(|members| union_leaves(table, id, base, &members))
                .filter(|words| words.len() == union.payload_words + 1)
            else {
                return false;
            };
            leaves.extend(words);
            true
        }
        (DirectType::Scalar(ScalarKind::Unit), LayoutKind::Unit) => {
            leaves.push(PlainLeaf {
                offset,
                kind: ScalarKind::Unit,
                bits: false,
            });
            true
        }
        (DirectType::Scalar(kind), LayoutKind::Scalar(scalar))
            if scalar_layout(*kind) == Some(*scalar) =>
        {
            leaves.push(PlainLeaf {
                offset,
                kind: *kind,
                bits: false,
            });
            true
        }
        (
            DirectType::PlainClass(class),
            LayoutKind::Struct {
                class: named,
                fields,
            },
        ) if !class.is_enum
            && fields.len() == class.fields.len()
            && named.is_none() == class.is_tuple() =>
        {
            class.fields.iter().zip(fields).all(|(direct, field)| {
                (class.is_tuple() || direct.name == field.name)
                    && collect_leaves(table, field.layout, &direct.ty, base + field.offset, leaves)
            })
        }
        _ => false,
    }
}

/// One leaf per word of a union laid out as `id` at `base`, whose members'
/// scalars are `members`: its tag, then each payload word. `None` when two
/// members keep one word in different bytes, or as scalars of different
/// sizes, so that the tag alone says how to read it.
fn union_leaves(
    table: &LayoutTable,
    id: LayoutId,
    base: u64,
    members: &[Vec<PlainLeaf>],
) -> Option<Vec<PlainLeaf>> {
    let LayoutKind::Tagged {
        enum_name: None,
        tag_width,
        ..
    } = &table.get(id).kind
    else {
        return None;
    };
    let mut words = vec![PlainLeaf {
        offset: i32::try_from(base).ok()?,
        kind: super::word_enums::unsigned_of(u64::from(*tag_width)),
        bits: false,
    }];
    let count = members.iter().map(Vec::len).max().unwrap_or(0);
    for index in 0..count {
        let mut word = None;
        for leaf in members.iter().filter_map(|leaves| leaves.get(index)) {
            // Eight bytes are the word itself, whatever they stand for.
            let leaf = match leaf.kind {
                ScalarKind::Unit => continue,
                kind if leaf_bytes(kind) == 8 => PlainLeaf {
                    kind: ScalarKind::Int64,
                    bits: false,
                    ..*leaf
                },
                kind => PlainLeaf {
                    bits: kind.is_float(),
                    ..*leaf
                },
            };
            match word {
                Some(held) if held != leaf => return None,
                _ => word = Some(leaf),
            }
        }
        words.push(word.unwrap_or(PlainLeaf {
            offset: words[0].offset,
            kind: ScalarKind::Unit,
            bits: false,
        }));
    }
    Some(words)
}

/// Whether the union laid out as `id` is words that own nothing, each read
/// the same way whichever member the union holds.
pub(super) fn union_in_words(table: &LayoutTable, id: LayoutId) -> bool {
    let LayoutKind::Tagged {
        enum_name: None,
        variants,
        ..
    } = &table.get(id).kind
    else {
        return false;
    };
    let members = variants.iter().map(|variant| {
        let mut leaves = Vec::new();
        variant
            .fields
            .iter()
            .all(|field| super::word_enums::scalars(table, field.layout, field.offset, &mut leaves))
            .then_some(leaves)
    });
    members
        .collect::<Option<Vec<_>>>()
        .and_then(|members| union_leaves(table, id, 0, &members))
        .is_some()
}

/// The layout scalar a direct scalar kind is kept as.
fn scalar_layout(kind: ScalarKind) -> Option<ScalarLayout> {
    Some(match kind {
        ScalarKind::Int8 => ScalarLayout::Int8,
        ScalarKind::Int16 => ScalarLayout::Int16,
        ScalarKind::Int32 => ScalarLayout::Int32,
        ScalarKind::Int64 => ScalarLayout::Int64,
        ScalarKind::Uint8 => ScalarLayout::Uint8,
        ScalarKind::Uint16 => ScalarLayout::Uint16,
        ScalarKind::Uint32 => ScalarLayout::Uint32,
        ScalarKind::Uint64 => ScalarLayout::Uint64,
        ScalarKind::Float32 => ScalarLayout::Float32,
        ScalarKind::Float64 => ScalarLayout::Float64,
        ScalarKind::Bool => ScalarLayout::Bool,
        ScalarKind::Unit => return None,
    })
}

/// The bytes a leaf of `kind` takes.
pub(super) fn leaf_bytes(kind: ScalarKind) -> u64 {
    scalar_layout(kind).map_or(0, ScalarLayout::size)
}

/// The word of the scalar `leaf` names, read from its bytes at `address`
/// plus its offset.
pub(super) fn load_scalar(
    builder: &mut dyn FunctionBackend,
    leaf: PlainLeaf,
    address: Val,
    flags: MemFlags,
) -> Val {
    if leaf.bits {
        let value = load_scalar(
            builder,
            PlainLeaf {
                bits: false,
                ..leaf
            },
            address,
            flags,
        );
        return builder.bitcast(types::I64, value);
    }
    match leaf.kind {
        // Integers narrower than a word widen by their signedness.
        ScalarKind::Int8 => builder.sload8(flags, address, leaf.offset),
        ScalarKind::Int16 => builder.sload16(flags, address, leaf.offset),
        ScalarKind::Int32 => builder.sload32(flags, address, leaf.offset),
        ScalarKind::Uint8 => builder.uload8(types::I64, flags, address, leaf.offset),
        ScalarKind::Uint16 => builder.uload16(flags, address, leaf.offset),
        ScalarKind::Uint32 => builder.uload32(flags, address, leaf.offset),
        ScalarKind::Int64 | ScalarKind::Uint64 => {
            builder.load(types::I64, flags, address, leaf.offset)
        }
        ScalarKind::Float64 => builder.load(types::F64, flags, address, leaf.offset),
        ScalarKind::Float32 => {
            let narrow = builder.load(types::F32, flags, address, leaf.offset);
            builder.fpromote(types::F64, narrow)
        }
        ScalarKind::Bool => builder.uload8(types::I64, flags, address, leaf.offset),
        ScalarKind::Unit => builder.iconst(types::I64, 0),
    }
}

/// Stores `word` as the scalar bytes `leaf` names at `address` plus its
/// offset.
fn store_scalar(
    builder: &mut dyn FunctionBackend,
    leaf: PlainLeaf,
    word: Val,
    address: Val,
    flags: MemFlags,
) {
    let word = if leaf.bits {
        builder.bitcast(types::F64, word)
    } else {
        word
    };
    let stored = match leaf.kind {
        ScalarKind::Int8 | ScalarKind::Uint8 => builder.ireduce(types::I8, word),
        ScalarKind::Int16 | ScalarKind::Uint16 => builder.ireduce(types::I16, word),
        ScalarKind::Int32 | ScalarKind::Uint32 => builder.ireduce(types::I32, word),
        ScalarKind::Int64 | ScalarKind::Uint64 | ScalarKind::Float64 => word,
        ScalarKind::Float32 => builder.fdemote(types::F32, word),
        // A `bool` is one byte that holds 0 or 1.
        ScalarKind::Bool => builder.icmp_imm(IntCC::NotEqual, word, 0),
        ScalarKind::Unit => return,
    };
    builder.store(flags, stored, address, leaf.offset);
}

/// Stores a record's `words` as its layout bytes at `address`.
pub(super) fn store_leaves(
    builder: &mut dyn FunctionBackend,
    leaves: &[PlainLeaf],
    words: &[Val],
    address: Val,
) {
    for (leaf, word) in leaves.iter().zip(words) {
        store_scalar(builder, *leaf, *word, address, MemFlags::trusted());
    }
}

impl FunctionCompiler<'_> {
    /// The record of `ty`, when it is a plain class, or a union that owns
    /// nothing, that generated code keeps in its typed layout.
    pub(super) fn plain_record(
        &mut self,
        ty: &DirectType,
    ) -> std::result::Result<Option<PlainRecord>, String> {
        match ty {
            DirectType::PlainClass(_) => {}
            DirectType::Union(union) if !union.owns_handles() => {}
            _ => return Ok(None),
        }
        self.plain_records.record(ty, self.builder.module())
    }

    /// The address of `record`'s cell.
    pub(super) fn plain_cell(&mut self, record: &PlainRecord) -> Val {
        let cell = self.builder.import_data(record.cell);
        self.builder.symbol_value(types::I64, cell)
    }

    /// A stack slot for one value of `record`'s layout, and its address.
    pub(super) fn plain_slot(&mut self, record: &PlainRecord) -> Val {
        // A whole stride, so the slot can hold a record as a list element.
        let slot = self
            .builder
            .create_sized_stack_slot(record.stride as u32, 3);
        self.builder.stack_addr(types::I64, slot, 0)
    }

    /// The words of a `ty` value whose layout bytes are at `address`.
    pub(super) fn load_plain_record(
        &mut self,
        record: &PlainRecord,
        address: Val,
        ty: &DirectType,
    ) -> ValueRef {
        let values = record
            .leaves
            .iter()
            .map(|leaf| self.load_leaf(*leaf, address))
            .collect();
        ValueRef {
            values,
            ty: ty.clone(),
        }
    }

    /// The word of the scalar `leaf` names, read from its bytes at
    /// `address` plus its offset.
    pub(super) fn load_leaf(&mut self, leaf: PlainLeaf, address: Val) -> Val {
        self.load_leaf_in(leaf, address, MemFlags::trusted())
    }

    /// [`Self::load_leaf`] with the memory class of `flags`.
    pub(super) fn load_leaf_in(&mut self, leaf: PlainLeaf, address: Val, flags: MemFlags) -> Val {
        load_scalar(&mut *self.builder, leaf, address, flags)
    }

    /// Stores `word` as the scalar bytes `leaf` names at `address` plus its
    /// offset.
    pub(super) fn store_leaf(&mut self, leaf: PlainLeaf, word: Val, address: Val) {
        self.store_leaf_in(leaf, word, address, MemFlags::trusted());
    }

    /// [`Self::store_leaf`] with the memory class of `flags`.
    pub(super) fn store_leaf_in(
        &mut self,
        leaf: PlainLeaf,
        word: Val,
        address: Val,
        flags: MemFlags,
    ) {
        store_scalar(&mut *self.builder, leaf, word, address, flags);
    }

    /// Stores the words of a record value as its layout bytes at `address`.
    /// For a list element, or a slot the runtime copies into a list word for
    /// word, the words that no leaf fills are zeroed first, so a list never
    /// holds uninitialized padding.
    pub(super) fn store_plain_record(
        &mut self,
        record: &PlainRecord,
        words: &[Val],
        address: Val,
        element: bool,
    ) {
        let flags = MemFlags::trusted();
        if element && !record.partial_words.is_empty() {
            let zero = self.builder.iconst(types::I64, 0);
            for offset in &record.partial_words {
                self.builder.store(flags, zero, address, *offset);
            }
        }
        for (leaf, word) in record.leaves.iter().zip(words) {
            self.store_leaf(*leaf, *word, address);
        }
    }

    /// Boxes a record value. A record of a class with a layout is an
    /// instance kept in that layout: one call makes the block and each leaf
    /// is stored where it lies, so the box holds the record's bytes. Any
    /// other record takes one call that reads its layout bytes.
    pub(super) fn box_plain_record(
        &mut self,
        record: &PlainRecord,
        value: &ValueRef,
        class: &PlainClassType,
    ) -> std::result::Result<ValueRef, String> {
        let boxed_ty = class.ty();
        if let Some((class, leaves)) = self.record_class_leaves(&value.ty)? {
            let cell = self.builder.import_data(class.cell());
            let cell = self.builder.symbol_value(types::I64, cell);
            let init = self
                .builder
                .call(self.runtime[RuntimeFn::InstanceNewTyped], &[cell]);
            let object = init.results[0];
            // A new instance is confined and keeps its fields in place.
            let block = self.class_block(object);
            for (leaf, word) in leaves.iter().zip(&value.values) {
                self.store_leaf(*leaf, *word, block);
            }
            let boxed = ValueRef {
                values: vec![object],
                ty: DirectType::Opaque(boxed_ty),
            };
            self.mark_temporary_opaque_owned(&boxed);
            return Ok(boxed);
        }
        let slot = self.plain_slot(record);
        self.store_plain_record(record, &value.values, slot, false);
        let variant = self
            .plain_records
            .boxed_enum_record(class, self.builder.module())?;
        let (cell, function) = match variant {
            Some(record) => {
                let cell = self.builder.import_data(record.cell());
                (
                    self.builder.symbol_value(types::I64, cell),
                    RuntimeFn::BoxEnum,
                )
            }
            None => (self.plain_cell(record), RuntimeFn::BoxPlain),
        };
        let inst = self.builder.call(self.runtime[function], &[slot, cell]);
        let boxed = ValueRef {
            values: inst.results,
            ty: DirectType::Opaque(boxed_ty),
        };
        self.mark_temporary_opaque_owned(&boxed);
        Ok(boxed)
    }

    /// The words of the record a box holds. An instance kept in its class's
    /// layout, which also means it is confined to this thread, is read
    /// where it lies. Any other box takes one call that writes the words.
    pub(super) fn unbox_plain_record(
        &mut self,
        record: &PlainRecord,
        boxed: Val,
        ty: &DirectType,
    ) -> std::result::Result<ValueRef, String> {
        let Some((class, leaves)) = self.record_class_leaves(ty)? else {
            return self.unbox_plain_record_by_call(record, boxed, ty);
        };
        let slow_block = self.builder.create_block();
        let fast_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        for abi in ty.abi_types() {
            self.builder.append_block_param(join_block, abi);
        }
        self.emit_class_check(boxed, class.access(), slow_block, fast_block);

        self.builder.switch_to_block(fast_block);
        self.builder.seal_block(fast_block);
        let block = self.class_block(boxed);
        let values = leaves
            .iter()
            .map(|leaf| self.load_leaf(*leaf, block))
            .collect::<Vec<_>>();
        self.builder.jump(join_block, &values);

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let loaded = self.unbox_plain_record_by_call(record, boxed, ty)?;
        self.builder.jump(join_block, &loaded.values);

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        Ok(ValueRef {
            values: self.builder.block_params(join_block).to_vec(),
            ty: ty.clone(),
        })
    }

    fn unbox_plain_record_by_call(
        &mut self,
        record: &PlainRecord,
        boxed: Val,
        ty: &DirectType,
    ) -> std::result::Result<ValueRef, String> {
        let slot = self.plain_slot(record);
        let cell = self.plain_cell(record);
        let variant = match ty {
            DirectType::PlainClass(class) => self
                .plain_records
                .boxed_enum_record(class, self.builder.module())?,
            _ => None,
        };
        if let Some(variant) = variant {
            let variant = self.builder.import_data(variant.cell());
            let variant = self.builder.symbol_value(types::I64, variant);
            self.builder.call(
                self.runtime[RuntimeFn::UnboxEnum],
                &[boxed, slot, cell, variant],
            );
        } else {
            self.builder
                .call(self.runtime[RuntimeFn::UnboxPlain], &[boxed, slot, cell]);
        }
        Ok(self.load_plain_record(record, slot, ty))
    }

    /// The words of record field `field` of the boxed value `object`,
    /// written by one call with no clone and no box.
    pub(super) fn read_plain_field(
        &mut self,
        record: &PlainRecord,
        object: Val,
        field: &str,
        ty: &DirectType,
    ) -> std::result::Result<ValueRef, String> {
        let (field_ptr, field_len) = self.string_constant(field.as_bytes())?;
        let slot = self.plain_slot(record);
        let cell = self.plain_cell(record);
        self.builder.call(
            self.runtime[RuntimeFn::InstanceReadPlain],
            &[object, field_ptr, field_len, slot, cell],
        );
        Ok(self.load_plain_record(record, slot, ty))
    }

    /// Branches to `fast_block` when `list` keeps `record`'s values in
    /// place, which also means the list is confined to this thread, and to
    /// `slow_block` otherwise.
    pub(super) fn emit_plain_list_check(
        &mut self,
        list: Val,
        record: &PlainRecord,
        layout: &aura_runtime::native_runtime::DirectListLayout,
        slow_block: Blk,
        fast_block: Blk,
    ) {
        self.expect_list_access(list, record.access);
        let actual = self.emit_list_access(list, layout);
        let matches = self.builder.icmp_imm(IntCC::Equal, actual, record.access);
        self.builder.brif(matches, fast_block, &[], slow_block, &[]);
    }

    /// Reads element `index` of a list of records. A confined list that
    /// keeps the records in place is read where the element lies, with one
    /// bounds check, or none when the loop proves the index. Any other list
    /// writes the element into a stack slot with one call, which reports
    /// the list-index diagnostic for an index out of range.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_plain_list_read(
        &mut self,
        record: &PlainRecord,
        list: Val,
        index: Val,
        proven: bool,
        line: Val,
        column: Val,
        ty: &DirectType,
    ) -> ValueRef {
        let layout = aura_runtime::native_runtime::direct_list_layout();
        let slow_block = self.builder.create_block();
        let fast_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        self.builder.append_block_param(join_block, types::I64);
        self.emit_plain_list_check(list, record, &layout, slow_block, fast_block);

        self.builder.switch_to_block(fast_block);
        self.builder.seal_block(fast_block);
        let elements = self.list_view_word(list, super::list_snapshots::ViewWord::Elements);
        let position = if proven {
            index
        } else {
            self.emit_list_view_bounds_check(list, index, &layout, slow_block)
        };
        let offset = self.builder.imul_imm(position, record.stride);
        let element = self.builder.iadd(elements, offset);
        self.builder.jump(join_block, &[element]);

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let slot = self.plain_slot(record);
        let cell = self.plain_cell(record);
        self.builder.call(
            self.runtime[RuntimeFn::VecReadPlain],
            &[list, index, line, column, slot, cell],
        );
        self.builder.jump(join_block, &[slot]);

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        let address = self.builder.block_params(join_block)[0];
        self.load_plain_record(record, address, ty)
    }

    /// Appends a record to `list`. A confined list that keeps the records
    /// in place and has room stores the element past the end and raises
    /// the view's length, and the runtime takes the element in at its next
    /// access. Any other list, or a full one, takes one call that reads the
    /// record from a stack slot.
    pub(super) fn emit_plain_list_push(
        &mut self,
        record: &PlainRecord,
        list: Val,
        value: &ValueRef,
    ) {
        let layout = aura_runtime::native_runtime::direct_list_layout();
        let slow_block = self.builder.create_block();
        let fast_block = self.builder.create_block();
        let room_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        self.emit_plain_list_check(list, record, &layout, slow_block, fast_block);

        self.builder.switch_to_block(fast_block);
        self.builder.seal_block(fast_block);
        let flags = MemFlags::trusted();
        let len = self
            .builder
            .load(types::I64, flags, list, layout.len_offset);
        let capacity = self.builder.uload32(flags, list, layout.capacity_offset);
        let full = self
            .builder
            .icmp(IntCC::UnsignedGreaterThanOrEqual, len, capacity);
        self.builder.brif(full, slow_block, &[], room_block, &[]);

        self.builder.switch_to_block(room_block);
        self.builder.seal_block(room_block);
        let elements = self
            .builder
            .load(types::I64, flags, list, layout.elements_offset);
        let offset = self.builder.imul_imm(len, record.stride);
        let element = self.builder.iadd(elements, offset);
        self.store_plain_record(record, &value.values, element, true);
        let grown = self.builder.iadd_imm(len, 1);
        self.builder.store(flags, grown, list, layout.len_offset);
        self.builder.jump(join_block, &[]);

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        self.push_plain_record_by_call(record, list, value);
        self.builder.jump(join_block, &[]);

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
    }

    /// Appends a record to `list` with one call that reads the record from
    /// a stack slot, as a list literal builds its list.
    pub(super) fn push_plain_record_by_call(
        &mut self,
        record: &PlainRecord,
        list: Val,
        value: &ValueRef,
    ) {
        let slot = self.plain_slot(record);
        self.store_plain_record(record, &value.values, slot, true);
        let cell = self.plain_cell(record);
        self.builder
            .call(self.runtime[RuntimeFn::VecPushPlain], &[list, slot, cell]);
    }

    /// Replaces element `index` of a list of records. A confined list that
    /// keeps the records in place and shares its storage with no other list
    /// is written where the element lies. Any other list, or an index out
    /// of range, takes one call, which reports the list-index diagnostic.
    pub(super) fn emit_plain_list_set(
        &mut self,
        record: &PlainRecord,
        list: Val,
        index: Val,
        value: &ValueRef,
        (line, column): (Val, Val),
    ) {
        let layout = aura_runtime::native_runtime::direct_list_layout();
        let slow_block = self.builder.create_block();
        let fast_block = self.builder.create_block();
        let unshared_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        self.emit_plain_list_check(list, record, &layout, slow_block, fast_block);

        self.builder.switch_to_block(fast_block);
        self.builder.seal_block(fast_block);
        let flags = MemFlags::trusted();
        // A view's room is 0 while another list shares the storage.
        let capacity = self.builder.uload32(flags, list, layout.capacity_offset);
        let shared = self.builder.icmp_imm(IntCC::Equal, capacity, 0);
        self.builder
            .brif(shared, slow_block, &[], unshared_block, &[]);

        self.builder.switch_to_block(unshared_block);
        self.builder.seal_block(unshared_block);
        let elements = self
            .builder
            .load(types::I64, flags, list, layout.elements_offset);
        let position = self.emit_list_view_bounds_check(list, index, &layout, slow_block);
        let offset = self.builder.imul_imm(position, record.stride);
        let element = self.builder.iadd(elements, offset);
        self.store_plain_record(record, &value.values, element, true);
        self.builder.jump(join_block, &[]);

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let slot = self.plain_slot(record);
        self.store_plain_record(record, &value.values, slot, true);
        let cell = self.plain_cell(record);
        self.builder.call(
            self.runtime[RuntimeFn::VecSetPlain],
            &[list, index, line, column, slot, cell],
        );
        self.builder.jump(join_block, &[]);

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
    }

    /// Swaps elements `first` and `second` of a list of records. A confined
    /// list that keeps the records in place and shares its storage with no
    /// other list exchanges the two elements' words where they lie. Any
    /// other list, or an index out of range, calls `function`, which
    /// reports the list-index diagnostic.
    pub(super) fn emit_plain_list_swap(
        &mut self,
        record: &PlainRecord,
        list: Val,
        first: Val,
        second: Val,
        function: FuncRef,
    ) {
        let layout = aura_runtime::native_runtime::direct_list_layout();
        let slow_block = self.builder.create_block();
        let fast_block = self.builder.create_block();
        self.emit_plain_list_check(list, record, &layout, slow_block, fast_block);
        self.builder.switch_to_block(fast_block);
        self.builder.seal_block(fast_block);
        self.emit_list_swap(list, first, second, record.stride, slow_block, function);
    }

    /// [`Self::emit_plain_list_swap`] for a list that may keep its elements
    /// in boxes of its own: the two boxes change places.
    pub(super) fn emit_box_list_swap(
        &mut self,
        list: Val,
        first: Val,
        second: Val,
        function: FuncRef,
    ) {
        use aura_runtime::native_runtime::DirectListAccess;
        let layout = aura_runtime::native_runtime::direct_list_layout();
        let slow_block = self.builder.create_block();
        let fast_block = self.builder.create_block();
        self.emit_list_access_check(
            list,
            DirectListAccess::Boxes,
            &layout,
            slow_block,
            fast_block,
        );
        self.builder.switch_to_block(fast_block);
        self.builder.seal_block(fast_block);
        self.emit_list_swap(list, first, second, 8, slow_block, function);
    }

    /// Swaps two elements of `stride` bytes of `list`, which keeps them in
    /// its view, in the current block. A list with no room, or an index out
    /// of range, goes to `slow_block`, which calls `function`.
    fn emit_list_swap(
        &mut self,
        list: Val,
        first: Val,
        second: Val,
        stride: i64,
        slow_block: Blk,
        function: FuncRef,
    ) {
        let layout = aura_runtime::native_runtime::direct_list_layout();
        let unshared_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        let flags = MemFlags::trusted();
        // A view's room is 0 while another list shares the storage.
        let capacity = self.list_view_word(list, super::list_snapshots::ViewWord::Room);
        let shared = self.builder.icmp_imm(IntCC::Equal, capacity, 0);
        self.builder
            .brif(shared, slow_block, &[], unshared_block, &[]);

        self.builder.switch_to_block(unshared_block);
        self.builder.seal_block(unshared_block);
        let elements = self.list_view_word(list, super::list_snapshots::ViewWord::Elements);
        let left = self.emit_list_view_bounds_check(list, first, &layout, slow_block);
        let right = self.emit_list_view_bounds_check(list, second, &layout, slow_block);
        let left = self.builder.imul_imm(left, stride);
        let left = self.builder.iadd(elements, left);
        let right = self.builder.imul_imm(right, stride);
        let right = self.builder.iadd(elements, right);
        // An element is whole words, padding included, so the words are
        // exchanged as they are. Both are read before either is written,
        // so swapping an element with itself keeps it.
        for offset in (0..stride as i32).step_by(8) {
            let a = self.builder.load(types::I64, flags, left, offset);
            let b = self.builder.load(types::I64, flags, right, offset);
            self.builder.store(flags, b, left, offset);
            self.builder.store(flags, a, right, offset);
        }
        self.builder.jump(join_block, &[]);

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        self.builder.call(function, &[list, first, second]);
        self.builder.jump(join_block, &[]);

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
    }

    /// The kind word of the elements of a list of scalars or of `None`, for
    /// the runtime's inserts and removals of them.
    fn unboxed_element_kind(&self, element_ty: &Type, element: &DirectType) -> Option<i64> {
        if *element == DirectType::Scalar(ScalarKind::Unit) {
            return Some(aura_runtime::native_runtime::DIRECT_NONE_KIND);
        }
        crate::runtime_ops::ScalarElement::of(element_ty)
            .map(|kind| ScalarKind::of_element(kind).direct_kind_word())
    }

    /// `list.insert(index, value)` of a record, a scalar or `None`, which
    /// makes no box. Returns false, with nothing compiled, for a list of
    /// anything else.
    pub(super) fn emit_unboxed_list_insert(
        &mut self,
        list: Val,
        index: Val,
        value: &Operand,
        element_ty: &Type,
        element: &DirectType,
    ) -> std::result::Result<bool, String> {
        let record = self.plain_record(element)?;
        let kind = self.unboxed_element_kind(element_ty, element);
        if record.is_none() && kind.is_none() {
            return Ok(false);
        }
        let value = self.load_operand_for_target(value, element)?;
        let value = self.coerce_value(value, element)?;
        if let Some(record) = record {
            let slot = self.plain_slot(&record);
            self.store_plain_record(&record, &value.values, slot, true);
            let cell = self.plain_cell(&record);
            self.builder.call(
                self.runtime[RuntimeFn::VecInsertPlain],
                &[list, index, slot, cell],
            );
            return Ok(true);
        }
        let mut bits = value.values[0];
        if self.builder.value_type(bits) != types::I64 {
            bits = self.builder.bitcast(types::I64, bits);
        }
        let kind = self.builder.iconst(types::I64, kind.unwrap_or_default());
        self.builder.call(
            self.runtime[RuntimeFn::VecInsertScalar],
            &[list, index, bits, kind],
        );
        Ok(true)
    }

    /// `list.pop(index)` of a record, a scalar or `None`, which makes no
    /// box. `None`, with nothing compiled, for a list of anything else.
    pub(super) fn emit_unboxed_list_remove(
        &mut self,
        list: Val,
        index: Val,
        element_ty: &Type,
        element: &DirectType,
    ) -> std::result::Result<Option<ValueRef>, String> {
        if let Some(record) = self.plain_record(element)? {
            let slot = self.plain_slot(&record);
            let cell = self.plain_cell(&record);
            self.builder.call(
                self.runtime[RuntimeFn::VecRemovePlain],
                &[list, index, slot, cell],
            );
            return Ok(Some(self.load_plain_record(&record, slot, element)));
        }
        let Some(kind) = self.unboxed_element_kind(element_ty, element) else {
            return Ok(None);
        };
        let kind = self.builder.iconst(types::I64, kind);
        let call = self.builder.call(
            self.runtime[RuntimeFn::VecRemoveScalar],
            &[list, index, kind],
        );
        let mut value = call.results[0];
        if element.abi_types() == [types::F64] {
            value = self.builder.bitcast(types::F64, value);
        }
        Ok(Some(ValueRef {
            values: vec![value],
            ty: element.clone(),
        }))
    }

    /// Removes the last record of `list`. A confined list that keeps the
    /// records in place in storage no other list shares lowers the view's
    /// length and reads the record where it lay, and the runtime drops the
    /// element at its next access. Any other list, or an empty one, takes
    /// one call that writes the record into a stack slot, which reports
    /// the diagnostic of `pop()`.
    pub(super) fn emit_plain_list_pop(
        &mut self,
        record: &PlainRecord,
        list: Val,
        ty: &DirectType,
    ) -> ValueRef {
        let layout = aura_runtime::native_runtime::direct_list_layout();
        let slow_block = self.builder.create_block();
        let fast_block = self.builder.create_block();
        let pop_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        self.builder.append_block_param(join_block, types::I64);
        self.emit_plain_list_check(list, record, &layout, slow_block, fast_block);

        self.builder.switch_to_block(fast_block);
        self.builder.seal_block(fast_block);
        let flags = MemFlags::trusted();
        let len = self
            .builder
            .load(types::I64, flags, list, layout.len_offset);
        let capacity = self.builder.uload32(flags, list, layout.capacity_offset);
        // Room means unshared storage, and it is at least the length.
        let empty = self.builder.icmp_imm(IntCC::Equal, len, 0);
        let no_room = self.builder.icmp_imm(IntCC::Equal, capacity, 0);
        let slow = self.builder.bor(empty, no_room);
        self.builder.brif(slow, slow_block, &[], pop_block, &[]);

        self.builder.switch_to_block(pop_block);
        self.builder.seal_block(pop_block);
        let last = self.builder.iadd_imm(len, -1);
        let elements = self
            .builder
            .load(types::I64, flags, list, layout.elements_offset);
        let offset = self.builder.imul_imm(last, record.stride);
        let element = self.builder.iadd(elements, offset);
        self.builder.store(flags, last, list, layout.len_offset);
        self.builder.jump(join_block, &[element]);

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let slot = self.call_plain_list_pop(record, list);
        self.builder.jump(join_block, &[slot]);

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        let address = self.builder.block_params(join_block)[0];
        self.load_plain_record(record, address, ty)
    }

    /// Pops the last record of `list` into a stack slot, whose address it
    /// gives, with one call.
    fn call_plain_list_pop(&mut self, record: &PlainRecord, list: Val) -> Val {
        let slot = self.plain_slot(record);
        let cell = self.plain_cell(record);
        self.builder
            .call(self.runtime[RuntimeFn::VecPopPlain], &[list, slot, cell]);
        slot
    }
}

/// Declares a table the main wrapper registers, under the symbol `name`:
/// one entry per cell, with the cell's address, its descriptor's address
/// and length, and its access code, as
/// `aura_runtime::native_runtime::DirectPlainLayoutEntry` lays them out.
pub(super) fn declare_plain_layout_table(
    object: &mut dyn ModuleBackend,
    string_data: &mut HashMap<Vec<u8>, DataHandle>,
    name: &str,
    cells: &[&(DataHandle, String, u64)],
) -> std::result::Result<DataHandle, String> {
    use aura_runtime::native_runtime::DirectPlainLayoutEntry as Entry;
    const ENTRY_BYTES: usize = std::mem::size_of::<Entry>();
    let mut entries = Vec::new();
    for (cell, descriptor, access) in cells {
        let text = string_data_id(object, string_data, descriptor.as_bytes())?;
        entries.push((*cell, text, descriptor.len(), *access));
    }
    let table = try_or_string_error!(
        object.declare_data(name, Linkage::Local, false),
        "failed to declare a layout table: {}"
    );
    let mut bytes = vec![0u8; ENTRY_BYTES * entries.len().max(1)];
    for (index, (_, _, len, access)) in entries.iter().enumerate() {
        let entry = ENTRY_BYTES * index;
        let at = entry + std::mem::offset_of!(Entry, len);
        bytes[at..at + 8].copy_from_slice(&(*len as u64).to_le_bytes());
        let at = entry + std::mem::offset_of!(Entry, access);
        bytes[at..at + 8].copy_from_slice(&access.to_le_bytes());
    }
    let mut data = DataDescription::new(bytes);
    data.align = Some(8);
    for (index, (cell, text, _, _)) in entries.iter().enumerate() {
        let entry = ENTRY_BYTES * index;
        data.write_data_addr((entry + std::mem::offset_of!(Entry, cell)) as u32, *cell);
        data.write_data_addr(
            (entry + std::mem::offset_of!(Entry, descriptor)) as u32,
            *text,
        );
    }
    try_or_string_error!(
        object.define_data(table, data),
        "failed to define a layout table: {}"
    );
    Ok(table)
}
