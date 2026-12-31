//! Enum variants in their typed layouts (typed-layout step 2f).
//!
//! A variant generated code builds keeps its payloads in one heap block in
//! the layout the compiler computes for its enum in a box
//! ([`aura_core::layout::LayoutBuilder::boxed_enum_layout`]), which the
//! runtime registers from a cell under an enum access code,
//! `FIRST_ENUM_ACCESS` plus the layout's position (see
//! `native_enum_layouts.rs` in the runtime). A scalar payload lies in the
//! block, and every other payload, a recursive one included, in a box the
//! block owns. The variant's box shows the code, the variant's index, and
//! the block's address in its list view while it is confined to its thread
//! and keeps its payloads in place, so generated code checks one code and
//! then:
//!
//! - tests a variant by comparing its index;
//! - reads a scalar payload where it lies;
//! - reads any other payload by taking a new reference to its box, so a
//!   recursive enum's subtree is shared, not copied;
//! - builds a variant with one call and stores each payload.
//!
//! Any other variant, such as a shared one or one the runtime built with its
//! payloads as values, takes the runtime call the code made before.
//!
//! The enums a program defines and `Result` are kept this way. A `Result`
//! the runtime returns keeps its payloads as values, and generated code
//! reads it through the runtime. The runtime builds and reads the
//! compiler's other enums, such as `Lookup`, and the library's, such as
//! `json.Value`, with their payloads as values.

use std::rc::Rc;

use aura_core::layout::{encode_layouts, LayoutBuilder, LayoutId, LayoutKind, LayoutTable};
use aura_runtime::native_runtime::FIRST_ENUM_ACCESS;

use super::classes::{ClassSlot, SlotKind};
use super::plain::{collect_leaves, PlainRecords};
use super::*;

/// Each variant's name and its payloads' offsets in the block and layouts.
type VariantPayloadPlaces = Vec<(String, Vec<(u64, LayoutId)>)>;

/// The layout of one enum type whose variants generated code keeps in
/// place.
#[derive(Clone, Debug)]
pub(super) struct EnumRecord {
    cell: DataHandle,
    pub(super) access: i64,
    table: Rc<LayoutTable>,
    variants: Rc<VariantPayloadPlaces>,
    /// Whether this is `json.Value`, whose variants may also lie in a
    /// parsed document's tape (see `aura_runtime::json_tape`).
    pub(super) json: bool,
}

impl EnumRecord {
    pub(super) fn cell(&self) -> DataHandle {
        self.cell
    }

    /// The index of variant `name`.
    pub(super) fn variant_index(&self, name: &str) -> Option<usize> {
        self.variants
            .iter()
            .position(|(variant, _)| variant == name)
    }

    /// How many payloads variant `variant` takes.
    pub(super) fn payload_count(&self, variant: usize) -> usize {
        self.variants[variant].1.len()
    }

    /// The type of payload `index` of variant `variant`.
    pub(super) fn payload_type(&self, variant: usize, index: usize) -> &Type {
        &self.table.get(self.variants[variant].1[index].1).ty
    }

    /// Where payload `index` of variant `variant` lies in the block, and its
    /// generated-code form for a place of direct type `ty`: scalars, or
    /// one box.
    pub(super) fn payload_slot(
        &self,
        variant: usize,
        index: usize,
        ty: &DirectType,
    ) -> Option<ClassSlot> {
        let (offset, id) = *self.variants.get(variant)?.1.get(index)?;
        let kind = match (&self.table.get(id).kind, ty) {
            (LayoutKind::Handle, _) => SlotKind::Handle,
            (_, DirectType::Scalar(_) | DirectType::PlainClass(_)) => {
                let mut leaves = Vec::new();
                if !collect_leaves(&self.table, id, ty, offset, &mut leaves) {
                    return None;
                }
                SlotKind::Leaves(leaves)
            }
            _ => return None,
        };
        Some(ClassSlot {
            access: self.access,
            offset: i32::try_from(offset).ok()?,
            kind,
        })
    }
}

/// Only a class keeps a field as an optional box.
const OPTIONAL_PAYLOAD: &str = "direct backend found an optional box in a variant";

/// Whether the variants of `enum_name` may keep their payloads in a layout:
/// an enum the program defines, or `Result`, not one only the runtime
/// builds or reads.
pub(super) fn program_defines(enum_name: &str) -> bool {
    if matches!(
        enum_name,
        "Lookup"
            | "Poll"
            | "SendError"
            | "QueueReceive"
            | "TaskResult"
            | "WaitAny"
            | "WaitAll"
            | "SelectOutcome"
    ) {
        return false;
    }
    if enum_name == "json.Value" {
        return true;
    }
    match enum_name.rsplit_once('.') {
        Some((module, _)) => {
            let path = module.split('.').map(str::to_string).collect::<Vec<_>>();
            crate::builtin_modules::builtin_module_namespace(&path).is_none()
        }
        None => true,
    }
}

/// Whether a payload of type `ty` lies in its variant's block rather than
/// in a box of its own: a scalar, or `None`, which takes no room there. An
/// enum kept in words lies there too.
fn payload_lies_inline(ty: &Type) -> bool {
    matches!(ty, Type::Unit)
        || matches!(
            ty,
            Type::Named(name, args) if args.is_empty() && matches!(
                name.as_str(),
                "int8" | "int16" | "int32" | "int64" | "uint8" | "uint16" | "uint32" | "uint64"
                    | "float32" | "float64" | "bool"
            )
        )
}

impl PlainRecords {
    /// The record of the box of `class`, when that is an enum in words the
    /// program defines.
    pub(super) fn boxed_enum_record(
        &mut self,
        class: &PlainClassType,
        object: &mut dyn ModuleBackend,
    ) -> std::result::Result<Option<EnumRecord>, String> {
        if !class.is_enum {
            return Ok(None);
        }
        self.enum_record(&class.ty(), object)
    }

    /// The record of the enum type `ty`, made on first use. An enum the
    /// runtime builds, or a type that names a type parameter, has none.
    pub(super) fn enum_record(
        &mut self,
        ty: &Type,
        object: &mut dyn ModuleBackend,
    ) -> std::result::Result<Option<EnumRecord>, String> {
        let key = aura_core::type_descriptor::encode(ty);
        if let Some(record) = self.enums.get(&key) {
            return Ok(record.clone());
        }
        let record = match self.enum_layout(ty) {
            Some((table, root)) => {
                let index = self
                    .enums
                    .values()
                    .filter(|record| record.is_some())
                    .count();
                let access = u64::from(FIRST_ENUM_ACCESS) + index as u64;
                let descriptor = encode_layouts(&table, root);
                let cell = self.declare_cell_for(descriptor, access, object)?;
                let LayoutKind::Tagged {
                    payload_offset,
                    variants,
                    ..
                } = &table.get(root).kind
                else {
                    unreachable!("an enum in a box is laid out tagged");
                };
                let variants = variants
                    .iter()
                    .map(|variant| {
                        let payloads = variant
                            .fields
                            .iter()
                            .map(|field| (field.offset - payload_offset, field.layout))
                            .collect();
                        (variant.name.clone(), payloads)
                    })
                    .collect();
                Some(EnumRecord {
                    cell,
                    access: access as i64,
                    table: Rc::new(table),
                    variants: Rc::new(variants),
                    json: matches!(ty, Type::Named(name, args) if name == "json.Value" && args.is_empty()),
                })
            }
            None => None,
        };
        self.enums.insert(key, record.clone());
        Ok(record)
    }

    fn enum_layout(&self, ty: &Type) -> Option<(LayoutTable, LayoutId)> {
        let Type::Named(enum_name, _) = ty else {
            return None;
        };
        if !program_defines(enum_name) {
            return None;
        }
        let in_words = |ty: &Type| self.word_enums.contains(&ty.to_string());
        // The box of an enum in words holds the bytes of its words, so one
        // copy turns either into the other.
        let whole = in_words(ty);
        let mut builder = LayoutBuilder::new(&self.env);
        let root = builder
            .boxed_enum_layout(ty, |payload| {
                whole || payload_lies_inline(payload) || in_words(payload)
            })
            .ok()??;
        let table = builder.into_table();
        (!table.holds_block(root)).then_some((table, root))
    }
}

impl FunctionCompiler<'_> {
    /// The record of `ty`, when it is an enum generated code keeps in place.
    pub(super) fn enum_record_of(
        &mut self,
        ty: &DirectType,
    ) -> std::result::Result<Option<EnumRecord>, String> {
        let DirectType::Opaque(ty @ Type::Named(..)) = ty else {
            return Ok(None);
        };
        self.plain_records.enum_record(ty, self.builder.module())
    }

    /// The index of a checked variant box, which its view shows as a
    /// length.
    pub(super) fn variant_index_of(&mut self, variant: Val) -> Val {
        let layout = aura_runtime::native_runtime::direct_list_layout();
        self.builder
            .load(types::I64, MemFlags::trusted(), variant, layout.len_offset)
    }

    /// The tags of the tape nodes that are `json.Value` variant `name`, as
    /// an inclusive range.
    pub(super) fn json_tape_tags(name: &str) -> Option<(i64, i64)> {
        use aura_runtime::json_tape::JsonTag;
        let tags = match name {
            "Null" => (JsonTag::Null, JsonTag::Null),
            "Bool" => (JsonTag::False, JsonTag::True),
            "Int" => (JsonTag::Int, JsonTag::Int),
            "Float" => (JsonTag::Float, JsonTag::Float),
            "String" => (JsonTag::String, JsonTag::String),
            "Array" => (JsonTag::Array, JsonTag::Array),
            "Object" => (JsonTag::Object, JsonTag::Object),
            _ => return None,
        };
        Some((tags.0 as i64, tags.1 as i64))
    }

    /// Branches to `tape_block` when the box `variant` holds a `json.Value`
    /// in a tape, and to `slow_block` otherwise.
    fn emit_json_tape_check(&mut self, variant: Val, slow_block: Blk, tape_block: Blk) {
        let layout = aura_runtime::native_runtime::direct_list_layout();
        let access = self.emit_list_access(variant, &layout);
        let in_tape = self.builder.icmp_imm(
            IntCC::Equal,
            access,
            i64::from(aura_runtime::native_runtime::JSON_TAPE_ACCESS),
        );
        self.builder.brif(in_tape, tape_block, &[], slow_block, &[]);
    }

    /// Continues `untyped_block` into a new block that the box `variant`
    /// reaches only when it holds a `json.Value` in a tape whose node has a
    /// tag in `tags`. Any other box goes to `slow_block`.
    fn emit_json_tape_node_check(
        &mut self,
        variant: Val,
        tags: (i64, i64),
        untyped_block: Blk,
        slow_block: Blk,
    ) {
        let tape_block = self.builder.create_block();
        let tag_block = self.builder.create_block();
        self.builder.switch_to_block(untyped_block);
        self.builder.seal_block(untyped_block);
        self.emit_json_tape_check(variant, slow_block, tape_block);
        self.builder.switch_to_block(tape_block);
        self.builder.seal_block(tape_block);
        let matches = self.json_tape_tag_in(variant, tags);
        self.builder.brif(matches, tag_block, &[], slow_block, &[]);
        self.builder.switch_to_block(tag_block);
        self.builder.seal_block(tag_block);
    }

    /// Whether the node of a checked tape box `variant` has a tag in
    /// `tags`, as a flag.
    fn json_tape_tag_in(&mut self, variant: Val, tags: (i64, i64)) -> Val {
        let node = self.class_block(variant);
        self.json_node_tag_in(node, tags)
    }

    /// Branches to `fast_block` when the variant box `variant` keeps its
    /// payloads in `record`'s layout and is variant `index`, and to
    /// `slow_block` otherwise: `untyped_block` when the box does not keep
    /// its payloads in the layout at all.
    pub(super) fn emit_variant_check(
        &mut self,
        variant: Val,
        record: &EnumRecord,
        index: usize,
        slow_block: Blk,
        untyped_block: Blk,
        fast_block: Blk,
    ) {
        let checked = self.builder.create_block();
        self.emit_class_check(variant, record.access, untyped_block, checked);
        self.builder.switch_to_block(checked);
        self.builder.seal_block(checked);
        let actual = self.variant_index_of(variant);
        let matches = self.builder.icmp_imm(IntCC::Equal, actual, index as i64);
        self.builder.brif(matches, fast_block, &[], slow_block, &[]);
    }

    /// Builds variant `variant_name` of the enum type `ty` in its layout:
    /// one call makes the block, then each scalar payload is stored at its
    /// offset and each box is put into its slot. `None` when the enum is not
    /// kept in place.
    pub(super) fn construct_variant_in_place(
        &mut self,
        ty: &Type,
        variant_name: &str,
        payloads: &[Operand],
    ) -> std::result::Result<Option<ValueRef>, String> {
        self.construct_variant_in_place_with(
            ty,
            variant_name,
            payloads.len(),
            |this, index, direct| this.load_operand_for_target(&payloads[index], direct),
        )
    }

    /// As `construct_variant_in_place`, with payloads that are already
    /// values of this function.
    pub(super) fn construct_variant_in_place_from_values(
        &mut self,
        ty: &Type,
        variant_name: &str,
        payloads: &[ValueRef],
    ) -> std::result::Result<Option<ValueRef>, String> {
        self.construct_variant_in_place_with(ty, variant_name, payloads.len(), |_, index, _| {
            Ok(payloads[index].clone())
        })
    }

    fn construct_variant_in_place_with(
        &mut self,
        ty: &Type,
        variant_name: &str,
        payload_count: usize,
        mut payload: impl FnMut(&mut Self, usize, &DirectType) -> std::result::Result<ValueRef, String>,
    ) -> std::result::Result<Option<ValueRef>, String> {
        let Some(record) = self.enum_record_of(&DirectType::Opaque(ty.clone()))? else {
            return Ok(None);
        };
        let Some(variant) = record.variant_index(variant_name) else {
            return Ok(None);
        };
        if record.payload_count(variant) != payload_count {
            return Ok(None);
        }
        let mut slots = Vec::with_capacity(payload_count);
        for index in 0..payload_count {
            let payload_ty = record.payload_type(variant, index).clone();
            let direct =
                direct_type(&payload_ty, &self.classes).unwrap_or(DirectType::Opaque(payload_ty));
            let Some(slot) = record.payload_slot(variant, index, &direct) else {
                return Ok(None);
            };
            slots.push((direct, slot));
        }
        let cell = self.builder.import_data(record.cell);
        let cell = self.builder.symbol_value(types::I64, cell);
        if payload_count == 0 {
            return self.unit_variant_from_cell(cell, ty, variant).map(Some);
        }
        let index = self.builder.iconst(types::I64, variant as i64);
        let handles = slots
            .iter()
            .filter(|(_, slot)| matches!(slot.kind, SlotKind::Handle))
            .count();
        if handles > 0 {
            return self
                .construct_variant_with_boxes(ty, cell, index, slots, handles, payload)
                .map(Some);
        }
        // The runtime owns initialization when the new box may be shared.
        // In particular, never store the word through a cached pointer.
        if !self.debugged
            && self.freestanding.is_none()
            && payload_count == 1
            && slots[0].0 == DirectType::Scalar(ScalarKind::Int64)
            && record.payload_type(variant, 0) == &Type::named("int64")
        {
            let direct = &slots[0].0;
            let loaded = payload(self, 0, direct)?;
            let word = self.coerce_value(loaded, direct)?.values[0];
            let init = self
                .builder
                .call(self.runtime[RuntimeFn::EnumNewInt64], &[cell, index, word]);
            let built = self.owned_opaque_result(init.results, ty.clone());
            self.last_runtime_type_tag = Some((
                init.inst,
                built.values[0],
                crate::native_runtime::canonical_runtime_type_name(ty),
            ));
            return Ok(Some(built));
        }
        let init = self
            .builder
            .call(self.runtime[RuntimeFn::EnumNewTyped], &[cell, index]);
        let mut last_call = init.inst;
        let built = self.owned_opaque_result(init.results, ty.clone());
        let object = built.values[0];
        // A new variant is confined and keeps its payloads in place.
        let block = self.class_block(object);
        for (index, (direct, slot)) in slots.into_iter().enumerate() {
            let loaded = payload(self, index, &direct)?;
            let loaded = self.coerce_value(loaded, &direct)?;
            match slot.kind {
                SlotKind::Leaves(leaves) => {
                    for (leaf, word) in leaves.iter().zip(&loaded.values) {
                        self.store_leaf(*leaf, *word, block);
                    }
                }
                SlotKind::Handle => {
                    let boxed = self.ensure_opaque(loaded)?;
                    let boxed = self.transfer_owned_opaque_value(&boxed);
                    let payload_slot = self.builder.iadd_imm(block, i64::from(slot.offset));
                    let put = self.builder.call(
                        self.runtime[RuntimeFn::InstancePutField],
                        &[payload_slot, boxed],
                    );
                    last_call = put.inst;
                }
                SlotKind::Optional { .. } => return Err(OPTIONAL_PAYLOAD.to_string()),
            }
        }
        // The box already carries the enum's type, so tagging it with that
        // type again does nothing.
        self.last_runtime_type_tag = Some((
            last_call,
            object,
            crate::native_runtime::canonical_runtime_type_name(ty),
        ));
        Ok(Some(built))
    }

    /// As `construct_variant_in_place_with`, for a variant `index` in the
    /// layout in `cell` that keeps `handles` of its payloads in boxes of
    /// their own: the payloads are read first, and one call makes the block
    /// and puts each box into its slot. Then each scalar payload is stored
    /// at its offset.
    fn construct_variant_with_boxes(
        &mut self,
        ty: &Type,
        cell: Val,
        index: Val,
        slots: Vec<(DirectType, ClassSlot)>,
        handles: usize,
        mut payload: impl FnMut(&mut Self, usize, &DirectType) -> std::result::Result<ValueRef, String>,
    ) -> std::result::Result<ValueRef, String> {
        // A node whose only payloads are recursive handles is complete
        // when the runtime returns. An inline field, even one, still
        // needs a store and must never point into a shared value.
        let children = !self.debugged
            && self.freestanding.is_none()
            && handles <= 3
            && slots.len() == handles
            && slots
                .iter()
                .all(|(direct, _)| matches!(direct, DirectType::Opaque(child) if child == ty));
        let boxes = self
            .builder
            .create_sized_stack_slot((8 * handles) as u32, 3);
        let mut leaves = Vec::new();
        let mut position = 0;
        for (index, (direct, slot)) in slots.into_iter().enumerate() {
            let loaded = payload(self, index, &direct)?;
            let loaded = self.coerce_value(loaded, &direct)?;
            match slot.kind {
                SlotKind::Leaves(slot_leaves) => leaves.push((slot_leaves, loaded)),
                SlotKind::Handle => {
                    let boxed = self.ensure_opaque(loaded)?;
                    let boxed = self.transfer_owned_opaque_value(&boxed);
                    let address = self.builder.stack_addr(types::I64, boxes, 8 * position);
                    self.builder.store(MemFlags::trusted(), boxed, address, 0);
                    position += 1;
                }
                SlotKind::Optional { .. } => return Err(OPTIONAL_PAYLOAD.to_string()),
            }
        }
        let address = self.builder.stack_addr(types::I64, boxes, 0);
        let count = self.builder.iconst(types::I64, handles as i64);
        let constructor = if children {
            RuntimeFn::EnumNewChildren
        } else {
            RuntimeFn::EnumNewTypedBoxes
        };
        let init = self
            .builder
            .call(self.runtime[constructor], &[cell, index, address, count]);
        let built = self.owned_opaque_result(init.results, ty.clone());
        let object = built.values[0];
        let block = self.class_block(object);
        for (slot_leaves, loaded) in leaves {
            for (leaf, word) in slot_leaves.iter().zip(&loaded.values) {
                self.store_leaf(*leaf, *word, block);
            }
        }
        // The box already carries the enum's type, so tagging it with that
        // type again does nothing.
        self.last_runtime_type_tag = Some((
            init.inst,
            object,
            crate::native_runtime::canonical_runtime_type_name(ty),
        ));
        Ok(built)
    }

    /// Variant `variant` of the enum type `ty`, which takes no payloads, and
    /// whose layout is in `cell`: the one frozen box every build of it
    /// shares, read from a word of the program's data that the runtime
    /// fills on first use. The box carries the enum's type, and retains and
    /// releases skip it.
    fn unit_variant_from_cell(
        &mut self,
        cell: Val,
        ty: &Type,
        variant: usize,
    ) -> std::result::Result<ValueRef, String> {
        let type_name = crate::native_runtime::canonical_runtime_type_name(ty);
        let slot = super::word_cell(
            self.tag_cells,
            &mut *self.builder,
            &format!("\0unit variant {type_name} {variant}"),
        )?;
        let kept = self
            .builder
            .memory_access(
                crate::native_backend::MemoryAccess::AtomicLoad,
                types::I64,
                &[slot],
            )
            .expect("an atomic load gives a word");
        let fill_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        self.builder.append_block_param(join_block, types::I64);
        self.builder
            .brif(kept, join_block, &[kept], fill_block, &[]);
        self.builder.switch_to_block(fill_block);
        self.builder.seal_block(fill_block);
        self.builder.set_cold_block(fill_block);
        let index = self.builder.iconst(types::I64, variant as i64);
        let filled = self
            .builder
            .call(self.runtime[RuntimeFn::EnumUnitCell], &[cell, index, slot]);
        self.builder.jump(join_block, &filled.results);
        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        let built = self.owned_opaque_result(self.builder.block_params(join_block), ty.clone());
        self.shaped_boxes.insert(built.values[0]);
        Ok(built)
    }

    /// Tests whether the variant box `variant`, of static type `ty`, is
    /// variant `variant_name`: by its index when it keeps its payloads in
    /// place, and with `slow` otherwise. `None` when the enum is not kept in
    /// place.
    pub(super) fn typed_variant_test(
        &mut self,
        variant: Val,
        ty: &DirectType,
        variant_name: &str,
        slow: impl FnOnce(&mut Self) -> std::result::Result<Val, String>,
    ) -> std::result::Result<Option<Val>, String> {
        let Some(record) = self.enum_record_of(ty)? else {
            return Ok(None);
        };
        let Some(index) = record.variant_index(variant_name) else {
            return Ok(None);
        };
        let checked = self.builder.create_block();
        let slow_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        self.builder.append_block_param(join_block, types::I64);
        // A `json.Value` in a tape is tested by its node's tag.
        let tape_tags = record
            .json
            .then(|| Self::json_tape_tags(variant_name))
            .flatten();
        let untyped_block = match tape_tags {
            Some(_) => self.builder.create_block(),
            None => slow_block,
        };
        // Without a tape, the join's second parameter is 1 where the box
        // is in its layout and of the variant (see `tested_variant`).
        let plain = tape_tags.is_none();
        if plain {
            self.builder.append_block_param(join_block, types::I64);
        }
        self.emit_class_check(variant, record.access, untyped_block, checked);

        self.builder.switch_to_block(checked);
        self.builder.seal_block(checked);
        let actual = self.variant_index_of(variant);
        let matches = self.builder.icmp_imm(IntCC::Equal, actual, index as i64);
        let matches = self.builder.uextend(types::I64, matches);
        if plain {
            self.builder.jump(join_block, &[matches, matches]);
        } else {
            self.builder.jump(join_block, &[matches]);
        }

        if let Some(tags) = tape_tags {
            let tape_block = self.builder.create_block();
            self.builder.switch_to_block(untyped_block);
            self.builder.seal_block(untyped_block);
            self.emit_json_tape_check(variant, slow_block, tape_block);
            self.builder.switch_to_block(tape_block);
            self.builder.seal_block(tape_block);
            let matches = self.json_tape_tag_in(variant, tags);
            let matches = self.builder.uextend(types::I64, matches);
            self.builder.jump(join_block, &[matches]);
        }

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let matched = slow(self)?;
        if plain {
            let untyped = self.builder.iconst(types::I64, 0);
            self.builder.jump(join_block, &[matched, untyped]);
        } else {
            self.builder.jump(join_block, &[matched]);
        }

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        let params = self.builder.block_params(join_block).to_vec();
        if plain {
            self.tested_variant = Some((index, params[1]));
        }
        Ok(Some(params[0]))
    }

    /// An independent copy of a typed variant's string payload. A frozen
    /// string can serve as its own copy.
    ///
    /// A `str` box confined to its thread, or frozen, keeps the address
    /// and length of its text in its view, so the copy is made from those
    /// two words. A `str` takes no type tag (see `emit_runtime_type_tag`),
    /// so the new box needs none. Any other box, one another thread may be
    /// writing among them, takes the runtime's copy, which locks it.
    fn copy_str_payload(&mut self, boxed: Val) -> Val {
        use aura_runtime::native_runtime::TEXT_VIEW_ACCESS;
        let layout = aura_runtime::native_runtime::direct_list_layout();
        let flags = MemFlags::trusted_in;
        let view_block = self.builder.create_block();
        let call_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        self.builder.append_block_param(join_block, types::I64);
        let access =
            self.builder
                .uload32(flags(AliasClass::BoxAccess), boxed, layout.access_offset);
        let viewed = self
            .builder
            .icmp_imm(IntCC::Equal, access, i64::from(TEXT_VIEW_ACCESS));
        self.builder.brif(viewed, view_block, &[], call_block, &[]);

        self.builder.switch_to_block(view_block);
        self.builder.seal_block(view_block);
        // A view with a lock can be frozen. Ask the runtime to
        // distinguish its immutable box from an ordinary shared one.
        let lock = self.builder.load(
            types::I64,
            MemFlags::trusted(),
            boxed,
            ownership_layout().shared_lock_offset,
        );
        let shared = self.builder.create_block();
        let confined = self.builder.create_block();
        self.builder.brif(lock, shared, &[], confined, &[]);

        self.builder.switch_to_block(shared);
        self.builder.seal_block(shared);
        let copy = self
            .builder
            .call(self.runtime[RuntimeFn::StringClone], &[boxed])
            .results[0];
        self.builder.jump(join_block, &[copy]);

        self.builder.switch_to_block(confined);
        self.builder.seal_block(confined);
        let ptr = self.builder.load(
            types::I64,
            flags(AliasClass::BoxElements),
            boxed,
            layout.elements_offset,
        );
        let len = self.builder.load(
            types::I64,
            flags(AliasClass::BoxLen),
            boxed,
            layout.len_offset,
        );
        let copy = self
            .builder
            .call(self.runtime[RuntimeFn::StringFromView], &[ptr, len])
            .results[0];
        self.builder.jump(join_block, &[copy]);

        self.builder.switch_to_block(call_block);
        self.builder.seal_block(call_block);
        self.builder.set_cold_block(call_block);
        let copy = self
            .builder
            .call(self.runtime[RuntimeFn::InstanceCopyField], &[boxed])
            .results[0];
        self.builder.jump(join_block, &[copy]);

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        self.builder.block_params(join_block)[0]
    }

    /// Reads payload `index` of variant `variant_name` from the variant box
    /// `scrutinee` into a value of direct type `target`: a scalar where it
    /// lies, or a fresh copy of the payload's box, when the variant keeps
    /// its payloads in place, and with `slow` otherwise. `None` when the
    /// enum is not kept in place or generated code cannot read the payload
    /// as `target`. A read for a lent payload (see `lend_element`) holds the
    /// payload's box without a reference and sets `lent_element_flag`. A
    /// read for a view (see `lend_json_view`) of an object in a tape holds
    /// the scrutinee's own box instead, with flag 2.
    pub(super) fn typed_variant_payload(
        &mut self,
        scrutinee: &ValueRef,
        variant_name: &str,
        index: usize,
        target: &DirectType,
        slow: impl FnOnce(&mut Self) -> std::result::Result<ValueRef, String>,
    ) -> std::result::Result<Option<ValueRef>, String> {
        let Some(record) = self.enum_record_of(&scrutinee.ty)? else {
            return Ok(None);
        };
        let Some(variant) = record.variant_index(variant_name) else {
            return Ok(None);
        };
        let Some(slot) = record.payload_slot(variant, index, target) else {
            return Ok(None);
        };
        let handle = matches!(slot.kind, SlotKind::Handle);
        // A box read as the type its variant declares carries that type's
        // tag from when the variant was built, so it keeps the static type
        // and is not tagged again.
        let declared = record.payload_type(variant, index);
        let shaped = handle
            && matches!(target, DirectType::Opaque(ty) if !runtime_type_is_wildcard(ty)
                && crate::native_runtime::canonical_runtime_type_name(ty)
                    == crate::native_runtime::canonical_runtime_type_name(declared));
        let object = scrutinee.values[0];
        let slow_block = self.builder.create_block();
        let fast_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        let result_ty = if handle && !shaped {
            DirectType::Opaque(Type::named("Unknown"))
        } else {
            target.clone()
        };
        for abi in result_ty.abi_types() {
            self.builder.append_block_param(join_block, abi);
        }
        // The join's last parameter is the lent flag: 1 for the variant's
        // own box, 0 for a box the slow read made.
        let lend = shaped && self.lend_element && !self.temporary_owns_opaque(scrutinee);
        if lend {
            self.builder.append_block_param(join_block, types::I64);
        }
        // A scalar payload of a `json.Value` in a tape is read from its
        // node.
        let tape_read = match (&slot.kind, record.json) {
            (SlotKind::Leaves(leaves), true) => match leaves.as_slice() {
                [leaf]
                    if matches!(
                        leaf.kind,
                        ScalarKind::Int64 | ScalarKind::Float64 | ScalarKind::Bool
                    ) =>
                {
                    Self::json_tape_tags(variant_name).map(|tags| (tags, leaf.kind))
                }
                _ => None,
            },
            _ => None,
        };
        // A view of a `json.Value` object in a tape holds the value's own
        // box, with flag 2 (see `json_views`).
        let view = lend && self.lend_json_view && record.json && variant_name == "Object";
        let untyped_block = if tape_read.is_some() || view {
            self.builder.create_block()
        } else {
            slow_block
        };
        // A plain check is kept for the next read of the same box (see
        // `checked_variant`): the join's last parameter says which way
        // this read went.
        let read_place = self.variant_read_place.take();
        let plain = untyped_block == slow_block && read_place.is_some();
        if plain {
            self.builder.append_block_param(join_block, types::I64);
        }
        match self.checked_variant.take() {
            Some((checked, checked_index, typed))
                if plain && read_place.as_ref() == Some(&checked) && checked_index == variant =>
            {
                self.builder.brif(typed, fast_block, &[], slow_block, &[]);
            }
            _ => self.emit_variant_check(
                object,
                &record,
                variant,
                slow_block,
                untyped_block,
                fast_block,
            ),
        }
        if view {
            use aura_runtime::json_tape::JsonTag;
            let tags = (JsonTag::Object as i64, JsonTag::Object as i64);
            self.emit_json_tape_node_check(object, tags, untyped_block, slow_block);
            let aliased = self.builder.iconst(types::I64, 2);
            self.builder.jump(join_block, &[object, aliased]);
        }
        if let Some((tags, kind)) = tape_read {
            self.emit_json_tape_node_check(object, tags, untyped_block, slow_block);
            let node = self.class_block(object);
            let flags = MemFlags::trusted();
            let offset = aura_runtime::json_tape::NODE_SCALAR_OFFSET;
            let value = match kind {
                ScalarKind::Int64 => self.builder.load(types::I64, flags, node, offset),
                ScalarKind::Float64 => self.builder.load(types::F64, flags, node, offset),
                _ => {
                    let tag = self.builder.uload8(
                        types::I64,
                        flags,
                        node,
                        aura_runtime::json_tape::NODE_TAG_OFFSET,
                    );
                    let truth = self.builder.icmp_imm(
                        IntCC::Equal,
                        tag,
                        aura_runtime::json_tape::JsonTag::True as i64,
                    );
                    self.builder.uextend(types::I64, truth)
                }
            };
            self.builder.jump(join_block, &[value]);
        }

        self.builder.switch_to_block(fast_block);
        self.builder.seal_block(fast_block);
        let block = self.class_block(object);
        let values = match &slot.kind {
            SlotKind::Leaves(leaves) => leaves
                .iter()
                .map(|leaf| self.load_leaf(*leaf, block))
                .collect::<Vec<_>>(),
            SlotKind::Optional { .. } => return Err(OPTIONAL_PAYLOAD.to_string()),
            SlotKind::Handle => {
                let boxed = self
                    .builder
                    .load(types::I64, MemFlags::trusted(), block, slot.offset);
                // A moved-out payload takes the runtime read, which reports
                // it.
                let present_block = self.builder.create_block();
                self.builder
                    .brif(boxed, present_block, &[], slow_block, &[]);
                self.builder.switch_to_block(present_block);
                self.builder.seal_block(present_block);
                if lend {
                    vec![boxed, self.builder.iconst(types::I64, 1)]
                } else if self.take_payload {
                    // The function gives up its reference to the scrutinee
                    // after this read: the payload's box moves out of a
                    // variant that reference is the last to, as the
                    // runtime's read of an owned result takes it, and is
                    // copied out of any other.
                    let taken = self
                        .builder
                        .call(self.runtime[RuntimeFn::OwnLentPayload], &[boxed, object]);
                    vec![taken.results[0]]
                } else if std::mem::take(&mut self.share_payload) && *declared != Type::named("str")
                {
                    let shared = self
                        .builder
                        .call(self.runtime[RuntimeFn::SharePayload], &[boxed, object]);
                    vec![shared.results[0]]
                } else if shaped && *declared == Type::named("str") {
                    vec![self.copy_str_payload(boxed)]
                } else {
                    let copy = self
                        .builder
                        .call(self.runtime[RuntimeFn::InstanceCopyField], &[boxed]);
                    vec![copy.results[0]]
                }
            }
        };
        let mut values = values;
        if plain {
            values.push(self.builder.iconst(types::I64, 1));
        }
        self.builder.jump(join_block, &values);

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let caller_owned = self.layout_scratch.clone();
        let loaded = slow(self)?;
        let loaded = if handle && !shaped {
            loaded
        } else {
            self.coerce_value(loaded, target)?
        };
        let loaded = if handle && !self.temporary_owns_opaque(&loaded) {
            // The join owns the payload's reference on both paths.
            let retained = self.retain_opaque_handle(loaded.values[0]);
            ValueRef {
                values: vec![retained],
                ty: loaded.ty,
            }
        } else {
            loaded
        };
        self.clear_temporary_opaque_owned(&loaded);
        self.release_temporary_owned_since(&caller_owned);
        let mut values = loaded.values;
        if lend {
            values.push(self.builder.iconst(types::I64, 0));
        }
        if plain {
            values.push(self.builder.iconst(types::I64, 0));
        }
        self.builder.jump(join_block, &values);
        self.layout_scratch = caller_owned;

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        let mut values = self.builder.block_params(join_block).to_vec();
        if let Some(place) = read_place.filter(|_| plain) {
            let typed = values.pop().expect("the check's flag");
            self.checked_variant = Some((place, variant, typed));
        }
        if lend {
            self.lent_element_flag = values.pop();
        }
        let value = ValueRef {
            values,
            ty: result_ty,
        };
        if handle && !lend {
            self.mark_temporary_opaque_owned(&value);
        }
        if shaped {
            self.shaped_boxes.insert(value.values[0]);
        }
        Ok(Some(value))
    }
}
