//! Class instances in their typed layouts (typed-layout step 2e).
//!
//! An instance generated code builds keeps its fields in one heap block in
//! the class's layout, which the runtime registers from a cell under a
//! class access code, `FIRST_CLASS_ACCESS` plus the class's position (see
//! `native_class_layouts.rs` in the runtime). The instance's box shows that
//! code and the block's address in its list view while the instance is
//! confined to its thread and keeps its fields in place, so generated code
//! checks one code and then reads or writes a field at its offset:
//!
//! - a scalar or plain-record field, at any path through classes and tuples
//!   held inline, is loaded or stored where it lies;
//! - a field that is a box is copied with one call when it is read, and a
//!   new box is put into its slot with one call when it is written;
//! - a field box lent to a runtime operation is lent as it is, with no
//!   take, no new box, and no store back, unless the operation left it
//!   shared or replaced it;
//! - a field of `None` or one member that lies in a box is that member's box
//!   itself, or null, so reading, moving out, and writing such a field makes
//!   no union around the member;
//! - a class literal builds the block with one call and stores each field.
//!
//! Any other instance, such as a shared one or one the runtime built with
//! its fields in a map, takes the runtime call the code made before, and so
//! does any other place.

use std::rc::Rc;

use aura_core::layout::{
    encode_layouts, optional_none, FieldForm, LayoutBuilder, LayoutId, LayoutKind, LayoutTable,
    ScalarLayout,
};
use aura_runtime::native_runtime::{
    EMPTY_LIST_FIELD, FIRST_CLASS_ACCESS, FIRST_INSTANCE_LIST_ACCESS,
};

use super::plain::{collect_leaves, PlainLeaf, PlainRecords};
use super::*;
use crate::mir::ownership::{instruction_accesses, Access};

/// The layout of one class whose instances generated code keeps in place.
#[derive(Clone, Debug)]
pub(super) struct ClassRecord {
    cell: DataHandle,
    access: i64,
    table: Rc<LayoutTable>,
    root: LayoutId,
}

/// A place inside an instance that generated code reads and writes where it
/// lies.
#[derive(Clone, Debug)]
pub(super) struct ClassSlot {
    pub(super) access: i64,
    pub(super) offset: i32,
    pub(super) kind: SlotKind,
}

#[derive(Clone, Debug)]
pub(super) enum SlotKind {
    /// Scalars, one per word of the place's direct type.
    Leaves(Vec<PlainLeaf>),
    /// One box, null while the field is moved out.
    Handle,
    /// The box of the member that is not `None`, or null for `None`, which
    /// is member `none` of the union.
    Optional { none: i64 },
}

/// How [`FunctionCompiler::load_class_slot`] reads a field of an instance
/// that is not in its layout: by its place, by its place through the views
/// it may name, or as the named field of the instance box it was given.
pub(super) enum SlowFieldRead {
    Place,
    View,
    Field(ValueRef),
}

/// A field box lent as it is: the variable that is 1 while the temporary
/// holds the field's own box, and the one that holds the slot's address.
#[derive(Clone, Copy, Debug)]
pub(super) struct FieldLend {
    pub(super) lent: Var,
    pub(super) slot: Var,
}

/// Where a field of an instance is read: in an instance box, whose layout
/// the read checks, or in the block of one already found in its layout.
#[derive(Clone, Copy, Debug)]
pub(super) enum FieldBlock {
    Object(Val),
    Block(Val),
}

impl PlainRecords {
    /// The record of the class type `ty`, made on first use. Each concrete
    /// use of a generic class has a record of its own. A type that names a
    /// type parameter keeps its fields in a map and has none.
    pub(super) fn class_record(
        &mut self,
        ty: &Type,
        object: &mut dyn ModuleBackend,
    ) -> std::result::Result<Option<ClassRecord>, String> {
        let Type::Named(class_name, args) = ty else {
            return Ok(None);
        };
        let key = if args.is_empty() {
            std::borrow::Cow::Borrowed(class_name.as_str())
        } else {
            std::borrow::Cow::Owned(aura_core::type_descriptor::encode(ty))
        };
        if let Some(record) = self.classes.get(key.as_ref()) {
            return Ok(record.clone());
        }
        let record = match self.class_layout(ty) {
            Some((table, root)) => {
                let index = self
                    .classes
                    .values()
                    .filter(|record| record.is_some())
                    .count();
                let access = u64::from(FIRST_CLASS_ACCESS) + index as u64;
                // The descriptor of the layout itself, which a field held in
                // a box makes differ from the type's own.
                let descriptor = encode_layouts(&table, root);
                let cell = self.declare_cell_for(descriptor, access, object)?;
                Some(ClassRecord {
                    cell,
                    access: access as i64,
                    table: Rc::new(table),
                    root,
                })
            }
            None => None,
        };
        self.classes.insert(key.into_owned(), record.clone());
        Ok(record)
    }

    pub(super) fn class_layout(&self, ty: &Type) -> Option<(LayoutTable, LayoutId)> {
        let Type::Named(class_name, args) = ty else {
            return None;
        };
        if self.hooked_classes.contains(class_name) {
            return None;
        }
        let class = self.env.classes.get(class_name)?;
        // The runtime makes the handle a class such as `sync.Mutex[T]`
        // wraps, so only its own calls reach the field.
        if class.type_params.len() != args.len()
            || (!args.is_empty() && crate::runtime_value::sync_host::is_handle_class(class_name))
        {
            return None;
        }
        let in_place = |table: &LayoutTable, root: LayoutId| {
            matches!(
                table.get(root).kind,
                LayoutKind::Struct { class: Some(_), .. }
            ) && !table.holds_block(root)
        };
        if self.copy_classes.contains(class_name) {
            let mut builder = LayoutBuilder::new(&self.env);
            let root = builder.layout(ty).ok()?;
            let table = builder.into_table();
            return in_place(&table, root).then_some((table, root));
        }
        // An enum or union field lies in a box of its own, which a read
        // copies as generated code holds it, instead of a value built from
        // the field's bytes.
        let mut builder = LayoutBuilder::new(&self.env);
        let root = builder
            .boxed_class_layout(
                ty,
                |field| {
                    if self.field_lies_inline(field) {
                        FieldForm::Inline
                    } else if self.field_is_optional_box(field) {
                        FieldForm::Optional
                    } else {
                        FieldForm::Boxed
                    }
                },
                |field| match field {
                    Type::Named(name, args) => args.is_empty() && !self.copy_classes.contains(name),
                    _ => false,
                },
            )
            .ok()??;
        let table = builder.into_table();
        in_place(&table, root).then_some((table, root))
    }

    /// Whether a list may keep the instances of `class_name` in place, one
    /// block's bytes after another, as the runtime's
    /// `ClassLayout::keeps_in_list` decides for the same layout: every field
    /// is a scalar, a `str` in a box, or a class or tuple of such fields.
    pub(super) fn keeps_in_list(&self, class_name: &str) -> bool {
        let Some((table, root)) = self.class_layout(&Type::named(class_name)) else {
            return false;
        };
        let layout = table.get(root);
        layout.size > 0 && layout.align <= 8 && fits_list(&table, root)
    }

    /// Whether a field of type `ty` of a class that is not Copy lies in the
    /// instance's block in its own layout rather than in a box. A class
    /// field stays inline, where generated code reads its scalars, unless
    /// it leads back to itself: a recursive value is always in a box.
    fn field_lies_inline(&self, ty: &Type) -> bool {
        if !self.owner_types.is_empty() && super::class_drop::can_hold_owner(ty, &self.owner_types)
        {
            return false;
        }
        match ty {
            Type::Union(_) => {
                let mut builder = LayoutBuilder::new(&self.env);
                builder
                    .layout(ty)
                    .is_ok_and(|id| super::plain::union_in_words(builder.table(), id))
            }
            Type::Named(name, _) => {
                if self.env.classes.contains_key(name) {
                    !self.holds_block(ty)
                } else {
                    !self.env.enums.contains_key(name) || self.word_enums.contains(&ty.to_string())
                }
            }
            Type::Tuple(_) => !self.holds_block(ty),
            _ => true,
        }
    }

    /// Whether a field of type `ty` is the box of the one member that is not
    /// `None`, or null. Generated code holds such a member as a box, so the
    /// field is that box itself.
    fn field_is_optional_box(&self, ty: &Type) -> bool {
        let (Type::Union(union), Some(none)) = (ty, optional_none(ty)) else {
            return false;
        };
        if !self.owner_types.is_empty() && super::class_drop::can_hold_owner(ty, &self.owner_types)
        {
            return false;
        }
        match &union.members[1 - none] {
            Type::Named(name, args) => {
                if self.env.classes.contains_key(name) {
                    !self.copy_classes.contains(name)
                } else {
                    !args.is_empty()
                        || (ScalarLayout::of_name(name).is_none()
                            && (name == "str" || self.env.enums.contains_key(name)))
                }
            }
            _ => false,
        }
    }

    /// Whether the layout of `ty` keeps part of a value behind a pointer to
    /// a block, as the layout of a recursive type does.
    fn holds_block(&self, ty: &Type) -> bool {
        let mut builder = LayoutBuilder::new(&self.env);
        builder
            .layout(ty)
            .is_ok_and(|root| builder.into_table().holds_block(root))
    }
}

/// Whether a list may keep values of `id` in place (see
/// [`PlainRecords::keeps_in_list`]).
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

/// The temporaries of `function` that one `Construct` of a class fills and
/// the next instruction appends to a list by moving them, and that nothing
/// else names: `list.append(Class(...))`. Generated code may build such an
/// instance straight into the list (see `push_constructed_instance`).
pub(super) fn instance_append_temps(function: &MirFunction) -> HashSet<String> {
    use crate::mir::{instruction_place_mentions, terminator_place_mentions};
    let mut mentions = HashMap::<&str, usize>::new();
    for block in &function.blocks {
        for instruction in &block.instructions {
            let mut places = Vec::new();
            instruction_place_mentions(instruction, &mut places);
            if let Instruction::Assign { target, .. } = instruction {
                places.push(target);
            }
            for place in places {
                *mentions.entry(place_root(place)).or_default() += 1;
            }
        }
        for place in terminator_place_mentions(&block.terminator) {
            *mentions.entry(place_root(place)).or_default() += 1;
        }
    }
    let mut temps = HashSet::new();
    for block in &function.blocks {
        for pair in block.instructions.windows(2) {
            let [Instruction::Assign {
                target: temp,
                value: Rvalue::Construct { .. },
            }, Instruction::Assign {
                value:
                    Rvalue::Call {
                        callee:
                            CallTarget::Runtime {
                                op:
                                    crate::runtime_ops::RuntimeOp::List(
                                        crate::runtime_ops::ListOp::Push,
                                    ),
                                receiver: Some(Operand::Place(_)),
                                ..
                            },
                        args,
                        ..
                    },
                ..
            }] = pair
            else {
                continue;
            };
            let moved = matches!(
                args.as_slice(),
                [MirArg {
                    value: Operand::MovePlace(moved),
                    writeback_place: None,
                    ..
                }] if moved == temp
            );
            if moved && !temp.contains('.') && mentions.get(temp.as_str()) == Some(&2) {
                temps.insert(temp.clone());
            }
        }
    }
    temps
}

/// The locals of `function` that an empty list literal fills and the
/// class literal right after it moves into a field, with nothing between
/// them but other such literals, and that nothing else names:
/// `Class(items=[], ...)`. Generated code may make such a list in the call
/// that builds the instance (see `defer_empty_list_literal`).
pub(super) fn empty_list_field_temps(function: &MirFunction) -> HashSet<String> {
    use crate::mir::{instruction_place_mentions, terminator_place_mentions};
    let empty_literal = |instruction: &Instruction| match instruction {
        Instruction::Assign {
            target,
            value: Rvalue::VecLiteral { elements, .. },
        } if elements.is_empty() && !target.contains('.') => Some(target.clone()),
        _ => None,
    };
    let mut temps = HashSet::new();
    for block in &function.blocks {
        for (index, instruction) in block.instructions.iter().enumerate() {
            let Some(temp) = empty_literal(instruction) else {
                continue;
            };
            let Some(Instruction::Assign {
                value: Rvalue::Construct { fields, .. },
                ..
            }) = block.instructions[index + 1..]
                .iter()
                .find(|later| empty_literal(later).is_none())
            else {
                continue;
            };
            if fields
                .iter()
                .filter(|field| matches!(&field.value, Operand::MovePlace(moved) if *moved == temp))
                .count()
                == 1
            {
                temps.insert(temp);
            }
        }
    }
    if temps.is_empty() {
        return temps;
    }
    let mut mentions = HashMap::<&str, usize>::new();
    for block in &function.blocks {
        for instruction in &block.instructions {
            let mut places = Vec::new();
            instruction_place_mentions(instruction, &mut places);
            if let Instruction::Assign { target, .. } = instruction {
                places.push(target);
            }
            for place in places {
                *mentions.entry(place_root(place)).or_default() += 1;
            }
        }
        for place in terminator_place_mentions(&block.terminator) {
            *mentions.entry(place_root(place)).or_default() += 1;
        }
    }
    temps.retain(|temp| mentions.get(temp.as_str()) == Some(&2));
    temps
}

/// The locals of `function` that hold an element of a list of instances
/// of a class a list keeps in place, which generated code may read where
/// the list keeps the element (see `emit_list_lend`). Each candidate,
/// with its class, is one `lents` reads from a list, and `scalar_field`
/// says whether a field of its class is a scalar, and `text_field`
/// whether it is a `str`. A local qualifies when its only assignment is
/// one read, the only other mention of the bare local is its `Release`,
/// and every other mention reads a scalar field (`local.field`) or clones
/// a `str` field (`local.field.clone()`), which borrows the field's box
/// where it lies, so nothing needs the element's box.
pub(super) fn instance_element_locals(
    function: &MirFunction,
    candidates: &HashMap<String, String>,
    scalar_field: impl Fn(&str, &str) -> bool,
    text_field: impl Fn(&str, &str) -> bool,
) -> HashSet<String> {
    use crate::mir::{instruction_place_mentions, terminator_place_mentions};
    // The clone of a `str` field of a candidate into a temporary.
    let text_clone = |instruction: &Instruction| match instruction {
        Instruction::Assign {
            target,
            value:
                Rvalue::Call {
                    callee:
                        CallTarget::Runtime {
                            op: RuntimeOp::Value(ValueOp::Clone | ValueOp::Copy),
                            receiver: Some(Operand::Place(place)),
                            receiver_place,
                        },
                    args,
                    ..
                },
        } if args.is_empty()
            && !candidates.contains_key(place_root(target))
            && receiver_place.as_deref().is_none_or(|other| other == place) =>
        {
            place.split_once('.').is_some_and(|(root, field)| {
                !field.contains('.')
                    && candidates
                        .get(root)
                        .is_some_and(|class| text_field(class, field))
            })
        }
        _ => false,
    };
    let mut refused = HashSet::<String>::new();
    let mut assigned = HashMap::<String, usize>::new();
    let check = |place: &str, refused: &mut HashSet<String>| {
        let root = place_root(place);
        let Some(class) = candidates.get(root) else {
            return;
        };
        let fine = match place.split_once('.') {
            Some((_, field)) => !field.contains('.') && scalar_field(class, field),
            None => false,
        };
        if !fine {
            refused.insert(root.to_string());
        }
    };
    for block in &function.blocks {
        for instruction in &block.instructions {
            match instruction {
                Instruction::Release { place } if candidates.contains_key(place.as_str()) => {
                    continue
                }
                Instruction::Assign {
                    target,
                    value: Rvalue::Call { callee, args, .. },
                } if candidates.contains_key(target.as_str()) => {
                    *assigned.entry(target.clone()).or_default() += 1;
                    if let CallTarget::Runtime {
                        receiver: Some(Operand::Place(place) | Operand::MovePlace(place)),
                        ..
                    } = callee
                    {
                        check(place, &mut refused);
                    }
                    for arg in args {
                        if let Operand::Place(place) | Operand::MovePlace(place) = &arg.value {
                            check(place, &mut refused);
                        }
                    }
                    continue;
                }
                _ if text_clone(instruction) => continue,
                _ => {}
            }
            let mut places = Vec::new();
            instruction_place_mentions(instruction, &mut places);
            if let Instruction::Assign { target, .. } = instruction {
                places.push(target);
            }
            for place in places {
                check(place, &mut refused);
            }
        }
        for place in terminator_place_mentions(&block.terminator) {
            check(place, &mut refused);
        }
    }
    candidates
        .keys()
        .filter(|local| {
            !refused.contains(local.as_str()) && assigned.get(local.as_str()) == Some(&1)
        })
        .cloned()
        .collect()
}

impl ClassRecord {
    /// The bytes one instance's block takes.
    pub(super) fn size(&self) -> u64 {
        self.table.get(self.root).size
    }

    pub(super) fn cell(&self) -> DataHandle {
        self.cell
    }

    pub(super) fn access(&self) -> i64 {
        self.access
    }

    /// The offset of the object `segments` reach through fields of classes
    /// and tuples held inline, when its bytes there are those of an instance
    /// of `inner` in a box of its own.
    pub(super) fn inline_object_offset(
        &self,
        segments: &[&str],
        inner: &ClassRecord,
    ) -> Option<i64> {
        let mut offset = 0u64;
        let mut id = self.root;
        for segment in segments {
            let LayoutKind::Struct { fields, .. } = &self.table.get(id).kind else {
                return None;
            };
            let field = fields.iter().find(|field| field.name == *segment)?;
            offset += field.offset;
            id = field.layout;
        }
        self.table
            .same_bytes(id, &inner.table, inner.root)
            .then(|| i64::try_from(offset).ok())?
    }

    /// The place `segments` reach through fields of classes and tuples held
    /// inline, as `meta.count` reaches `count` inside `meta`, and the
    /// generated-code form of a place of direct type `ty` there.
    fn slot(&self, segments: &[&str], ty: &DirectType) -> Option<ClassSlot> {
        let mut offset = 0u64;
        let mut id = self.root;
        for segment in segments {
            let LayoutKind::Struct { fields, .. } = &self.table.get(id).kind else {
                return None;
            };
            let field = fields.iter().find(|field| field.name == *segment)?;
            offset += field.offset;
            id = field.layout;
        }
        let kind = match (&self.table.get(id).kind, ty) {
            (LayoutKind::Handle, DirectType::Opaque(_)) => SlotKind::Handle,
            (LayoutKind::Optional { none }, DirectType::Union(union))
                if union.members.len() == 2
                    && matches!(union.members[1 - none].ty, DirectType::Opaque(_)) =>
            {
                SlotKind::Optional { none: *none as i64 }
            }
            (_, DirectType::Scalar(_) | DirectType::PlainClass(_) | DirectType::Union(_)) => {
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

/// The temporaries of `function`'s lends of a field to one runtime
/// operation, which may lend the field's box as it is. Between the lend
/// and its end, only that operation, with the temporary as its receiver,
/// and facts about the temporary may name the temporary or the instance.
///
/// The operation may also be a call that passes the temporary to a
/// parameter its callee borrows, when `borrows` says the call only borrows
/// its arguments: the callee reads the field's box where it lies, and can
/// reach the instance through nothing it is passed.
pub(super) fn field_lend_temps(
    function: &MirFunction,
    borrows: impl Fn(&Instruction) -> bool,
) -> HashSet<String> {
    let mut temps = HashSet::new();
    for block in &function.blocks {
        for (index, instruction) in block.instructions.iter().enumerate() {
            let Instruction::Lend { place, temp, .. } = instruction else {
                continue;
            };
            let Some((root, _)) = place.split_once('.') else {
                continue;
            };
            let end = block.instructions[index + 1..].iter().position(
                |later| matches!(later, Instruction::EndLend { temp: ended, .. } if ended == temp),
            );
            let Some(end) = end else {
                continue;
            };
            let body = &block.instructions[index + 1..index + 1 + end];
            let receives = |instruction: &Instruction| {
                receives_lent_field(instruction, temp, root)
                    || (borrows(instruction) && passes_lent_field(instruction, temp, root))
            };
            let calls = body
                .iter()
                .filter(|instruction| receives(instruction))
                .count();
            let rest_stays_away = body.iter().all(|instruction| {
                receives(instruction)
                    || matches!(
                        instruction,
                        Instruction::IndexInRange { list, index }
                            if list == temp && !names_root(index, temp, root)
                    )
            });
            if calls == 1 && rest_stays_away {
                temps.insert(temp.clone());
            }
        }
    }
    temps
}

/// An owning match may drop the wrapper between the operation and
/// `EndLend`. If its only payload already moved out, the wrapper has
/// nothing left to drop that could reach the instance. Keep the release
/// at its original site. A second payload or another use needs the
/// ordinary take and restore.
pub(super) fn include_empty_variant_releases(
    function: &MirFunction,
    types: &HashMap<String, DirectType>,
    enums: &HashMap<String, MirEnum>,
    temps: &mut HashSet<String>,
) {
    for block in &function.blocks {
        for (index, window) in block.instructions.windows(4).enumerate() {
            let [Instruction::Lend { place, temp, .. }, call, Instruction::Release { place: wrapper }, Instruction::EndLend {
                place: restored,
                temp: ended,
                ..
            }] = window
            else {
                continue;
            };
            let Some((root, _)) = place.split_once('.') else {
                continue;
            };
            if ended != temp
                || restored != place
                || !wrapper.starts_with("%t")
                || names_root(wrapper, temp, root)
                || !receives_lent_field(call, temp, root)
                || instruction_accesses(call)
                    .iter()
                    .any(|(p, _)| place_root(p) == wrapper)
            {
                continue;
            }
            let Some(DirectType::Opaque(Type::Named(ty, _))) = types.get(wrapper) else {
                continue;
            };
            let last = block.instructions[..index].iter().rev().find(|i| {
                instruction_accesses(i)
                    .iter()
                    .any(|(p, _)| place_root(p) == wrapper)
            });
            let Some(Instruction::Assign {
                value:
                    Rvalue::VariantPayload {
                        scrutinee: Operand::MovePlace(source),
                        variant_name,
                        index: 0,
                    },
                ..
            }) = last
            else {
                continue;
            };
            if source == wrapper
                && enums.get(ty).is_some_and(|e| {
                    e.variants
                        .iter()
                        .any(|v| &v.name == variant_name && v.payloads.len() == 1)
                })
            {
                temps.insert(temp.clone());
            }
        }
    }
}

fn place_root(place: &str) -> &str {
    place.split('.').next().unwrap_or(place)
}

pub(super) fn names_root(place: &str, temp: &str, root: &str) -> bool {
    let named = place_root(place);
    named == temp || named == root
}

/// Whether `instruction` is a call of a function by name that passes the
/// lent temporary `temp` as one argument and names neither it elsewhere
/// nor the instance `root`.
fn passes_lent_field(instruction: &Instruction, temp: &str, root: &str) -> bool {
    let Instruction::Assign {
        target,
        value:
            Rvalue::Call {
                callee: CallTarget::Name(_),
                args,
                ..
            },
    } = instruction
    else {
        return false;
    };
    let passed = args
        .iter()
        .filter(|arg| matches!(&arg.value, Operand::Place(place) if place == temp))
        .count();
    passed == 1
        && !names_root(target, temp, root)
        && args
            .iter()
            .all(|arg| arg.writeback_place.is_none() && !reaches_lent_field(&arg.value, temp, root))
}

/// Whether the argument `value` moves the lent temporary `temp` or names
/// it, or the instance `root`, as any place other than `temp` itself.
fn reaches_lent_field(value: &Operand, temp: &str, root: &str) -> bool {
    match value {
        Operand::Place(place) => place != temp && names_root(place, temp, root),
        Operand::MovePlace(place) => names_root(place, temp, root),
        _ => false,
    }
}

/// The temporaries of `temps` (see [`field_lend_temps`]) whose lend only
/// reads the list it lends: its one operation reads an element scalar or
/// the length. Such an operation neither keeps the box nor puts another in
/// the temporary, so the box comes back to its field as it went.
pub(super) fn read_only_field_lends(
    function: &MirFunction,
    temps: &HashSet<String>,
) -> HashSet<String> {
    let mut read_only = HashSet::new();
    for block in &function.blocks {
        for (index, instruction) in block.instructions.iter().enumerate() {
            let Instruction::Lend { temp, .. } = instruction else {
                continue;
            };
            if !temps.contains(temp) {
                continue;
            }
            let body = block.instructions[index + 1..].iter().take_while(
                |later| !matches!(later, Instruction::EndLend { temp: ended, .. } if ended == temp),
            );
            let reads_only = body.into_iter().all(|instruction| match instruction {
                Instruction::IndexInRange { .. } => true,
                Instruction::Assign {
                    value:
                        Rvalue::Call {
                            callee:
                                CallTarget::Runtime {
                                    op: RuntimeOp::List(op),
                                    receiver: Some(Operand::Place(receiver)),
                                    ..
                                },
                            ..
                        },
                    ..
                } => {
                    receiver == temp
                        && matches!(
                            op,
                            ListOp::IndexScalar(_)
                                | ListOp::IndexScalarUnchecked(_)
                                | ListOp::Len
                                | ListOp::IsEmpty
                        )
                }
                _ => false,
            });
            if reads_only {
                read_only.insert(temp.clone());
            }
        }
    }
    read_only
}

/// Whether `instruction` is a runtime operation on the lent temporary
/// `temp` as its receiver, which only reads the temporary or changes it in
/// place, and which names neither it elsewhere nor the instance `root`.
pub(super) fn receives_lent_field(instruction: &Instruction, temp: &str, root: &str) -> bool {
    let Instruction::Assign {
        target,
        value:
            Rvalue::Call {
                callee:
                    CallTarget::Runtime {
                        receiver: Some(Operand::Place(receiver)),
                        receiver_place,
                        ..
                    },
                args,
                ..
            },
    } = instruction
    else {
        return false;
    };
    receiver == temp
        && receiver_place.as_deref().is_none_or(|place| place == temp)
        && !names_root(target, temp, root)
        && args.iter().all(|arg| {
            arg.writeback_place.is_none()
                && !matches!(
                    &arg.value,
                    Operand::Place(place) | Operand::MovePlace(place)
                        if names_root(place, temp, root)
                )
        })
        && instruction_accesses(instruction)
            .into_iter()
            .filter(|(place, _)| names_root(place, temp, root))
            .all(|(place, access)| match access {
                Access::Read | Access::Writeback => place == temp,
                _ => false,
            })
}

impl FunctionCompiler<'_> {
    /// The slot of field path `segments` of a `root_ty` instance, when the
    /// class is kept in place and generated code reaches the place there.
    pub(super) fn class_slot(
        &mut self,
        root_ty: &DirectType,
        segments: &[&str],
        ty: &DirectType,
    ) -> std::result::Result<Option<(ClassRecord, ClassSlot)>, String> {
        let DirectType::Opaque(class_ty @ Type::Named(class_name, _)) = root_ty else {
            return Ok(None);
        };
        if !self.classes.contains_key(class_name) {
            return Ok(None);
        }
        let Some(record) = self
            .plain_records
            .class_record(class_ty, self.builder.module())?
        else {
            return Ok(None);
        };
        Ok(record.slot(segments, ty).map(|slot| (record, slot)))
    }

    /// The root, path, and slot of a static field place of a root that
    /// holds a class kept in place.
    pub(super) fn class_place(
        &mut self,
        place: &str,
    ) -> std::result::Result<Option<(String, ClassSlot, DirectType)>, String> {
        let Some((root, path)) = place.split_once('.') else {
            return Ok(None);
        };
        // A view's place lies in what it views, which the view code reaches.
        if self.view_places.contains_key(root) {
            return Ok(None);
        }
        let Some(root_ty) = self.variable_types.get(root).cloned() else {
            return Ok(None);
        };
        if !matches!(&root_ty, DirectType::Opaque(Type::Named(class_name, _))
            if self.classes.contains_key(class_name))
        {
            return Ok(None);
        }
        // A place this code cannot type takes the runtime path, which
        // reports it.
        let Ok(ty) = self.type_of_place(place) else {
            return Ok(None);
        };
        let segments = path.split('.').collect::<Vec<_>>();
        Ok(self
            .class_slot(&root_ty, &segments, &ty)?
            .map(|(_, slot)| (root.to_string(), slot, ty)))
    }

    /// The root and slot of a static field place of a class kept in place
    /// whose field lies in a box, whatever generated code holds the field
    /// as. A callable field is such a place: its box holds a function value.
    pub(super) fn boxed_class_place(
        &mut self,
        place: &str,
    ) -> std::result::Result<Option<(String, ClassSlot)>, String> {
        let found = self.typed_class_place(place, &DirectType::Opaque(Type::Unit))?;
        Ok(found.filter(|(_, slot)| matches!(slot.kind, SlotKind::Handle)))
    }

    /// The root and slot of a static field place of a class kept in place,
    /// for a value generated code holds as `ty`.
    fn typed_class_place(
        &mut self,
        place: &str,
        ty: &DirectType,
    ) -> std::result::Result<Option<(String, ClassSlot)>, String> {
        let Some((root, path)) = place.split_once('.') else {
            return Ok(None);
        };
        if self.view_places.contains_key(root) {
            return Ok(None);
        }
        let Some(root_ty) = self.variable_types.get(root).cloned() else {
            return Ok(None);
        };
        let segments = path.split('.').collect::<Vec<_>>();
        Ok(self
            .class_slot(&root_ty, &segments, ty)?
            .map(|(_, slot)| (root.to_string(), slot)))
    }

    /// Branches to `fast_block` when the instance box `object` keeps its
    /// fields in the layout `access` names, which also means it is confined
    /// to this thread, and to `slow_block` otherwise.
    pub(super) fn emit_class_check(
        &mut self,
        object: Val,
        access: i64,
        slow_block: Blk,
        fast_block: Blk,
    ) {
        // An instance only this function builds and reaches through its
        // fields keeps its layout (see `confined_instances`).
        if std::mem::take(&mut self.skip_class_check) {
            self.class_check_snapshot = None;
            self.builder.jump(fast_block, &[]);
            return;
        }
        let snapshot = self.class_check_snapshot.take();
        // A box an earlier check found in the layout keeps it until a call
        // that may share it.
        let kept = self.box_keeping_calls();
        let earlier = snapshot.is_none().then(|| {
            self.layout_checks
                .iter()
                .find(|(check, taken, then, checked, _)| {
                    *checked == access
                        && self
                            .builder
                            .holds_since(*check, *taken, *then, object, &kept)
                })
                .map(|check| check.4)
        });
        let matches = match earlier.flatten() {
            Some(matches) => matches,
            None => {
                let layout = aura_runtime::native_runtime::direct_list_layout();
                let actual = self.emit_list_access(object, &layout);
                let matches = self.builder.icmp_imm(IntCC::Equal, actual, access);
                // The copy of a loop that reads a field's list once runs
                // while the instance keeps its layout.
                match snapshot {
                    Some(snapshot) => self.holds_in_copy(snapshot, matches),
                    None => {
                        let check = self.builder.current_block().expect("a check's block");
                        self.layout_checks
                            .insert(0, (check, fast_block, object, access, matches));
                        self.layout_checks.truncate(8);
                        matches
                    }
                }
            }
        };
        // An instance is out of its layout only while it is shared, so
        // the runtime's way lies out of line.
        self.builder.set_cold_block(slow_block);
        self.builder.brif(matches, fast_block, &[], slow_block, &[]);
    }

    /// The address of the block of a checked instance box.
    pub(super) fn class_block(&mut self, object: Val) -> Val {
        let layout = aura_runtime::native_runtime::direct_list_layout();
        self.builder.load(
            types::I64,
            MemFlags::trusted_in(AliasClass::BoxElements),
            object,
            layout.elements_offset,
        )
    }

    /// Reads a static field place of an instance kept in place where it
    /// lies, with the runtime read for any other instance. `None` when
    /// generated code cannot reach the place in the block.
    pub(super) fn load_class_place(
        &mut self,
        place: &str,
    ) -> std::result::Result<Option<ValueRef>, String> {
        let Some((root, slot, ty)) = self.class_place(place)? else {
            return self.load_union_class_place(place);
        };
        if let (Some(block_var), SlotKind::Leaves(leaves)) =
            (self.instance_element_blocks.get(&root).copied(), &slot.kind)
        {
            // An element a list keeps in place is read where it lies.
            let leaves = leaves.clone();
            let element_block = self.builder.create_block();
            let boxed_block = self.builder.create_block();
            let join_block = self.builder.create_block();
            for abi in ty.abi_types() {
                self.builder.append_block_param(join_block, abi);
            }
            let address = self.builder.use_var(block_var);
            self.builder
                .brif(address, element_block, &[], boxed_block, &[]);
            self.builder.switch_to_block(element_block);
            self.builder.seal_block(element_block);
            let values = leaves
                .iter()
                .map(|leaf| self.load_leaf(*leaf, address))
                .collect::<Vec<_>>();
            self.builder.jump(join_block, &values);
            self.builder.switch_to_block(boxed_block);
            self.builder.seal_block(boxed_block);
            let loaded = self.load_boxed_class_place(place, &root, &slot, ty.clone())?;
            self.builder.jump(join_block, &loaded.values);
            self.builder.switch_to_block(join_block);
            self.builder.seal_block(join_block);
            let values = self.builder.block_params(join_block).to_vec();
            return Ok(Some(ValueRef { values, ty }));
        }
        if let (Some(block_var), SlotKind::Handle) =
            (self.instance_element_blocks.get(&root).copied(), &slot.kind)
        {
            // A `str` field of an element a list keeps in place is the box
            // the list holds at its offset, which the clone that reads it
            // borrows (see `instance_element_locals`); a box the element's
            // read lent takes the instance's way.
            if !(self.borrow_field_reads && self.field_read_copies.len() > self.field_read_count) {
                return Err(format!(
                    "direct backend copies `{place}` out of a kept element"
                ));
            }
            let element_block = self.builder.create_block();
            let boxed_block = self.builder.create_block();
            let join_block = self.builder.create_block();
            self.builder.append_block_param(join_block, types::I64);
            let address = self.builder.use_var(block_var);
            self.builder
                .brif(address, element_block, &[], boxed_block, &[]);
            self.builder.switch_to_block(element_block);
            self.builder.seal_block(element_block);
            let boxed = self
                .builder
                .load(types::I64, MemFlags::trusted(), address, slot.offset);
            self.builder.jump(join_block, &[boxed]);
            self.builder.switch_to_block(boxed_block);
            self.builder.seal_block(boxed_block);
            let loaded = self.load_boxed_class_place(place, &root, &slot, ty.clone())?;
            self.builder.jump(join_block, &loaded.values);
            self.builder.switch_to_block(join_block);
            self.builder.seal_block(join_block);
            let values = self.builder.block_params(join_block).to_vec();
            return Ok(Some(ValueRef { values, ty }));
        }
        self.load_boxed_class_place(place, &root, &slot, ty)
            .map(Some)
    }

    /// [`Self::load_class_place`] for a root that holds an instance box.
    fn load_boxed_class_place(
        &mut self,
        place: &str,
        root: &str,
        slot: &ClassSlot,
        ty: DirectType,
    ) -> std::result::Result<ValueRef, String> {
        let object = self.load_root(root)?.values[0];
        let slow_block = self.builder.create_block();
        self.skip_class_check = self.confined_instances.contains(root);
        self.class_check_snapshot = self.instance_snapshot(root);
        let loaded =
            self.load_class_slot(place, object, slow_block, slot, ty, SlowFieldRead::Place);
        self.skip_class_check = false;
        loaded
    }

    /// The words of the union field `place` for a read that ends with the
    /// statement: a payload in a box is the field's own, where it lies, and
    /// not a copy of everything it holds. The copies the slow paths make,
    /// or null, are released with the statement's temporaries. `None` when
    /// the field lies in no box or a member needs a value of its own.
    pub(super) fn lend_union_field(
        &mut self,
        place: &str,
        union: &DirectUnionType,
    ) -> std::result::Result<Option<ValueRef>, String> {
        if let Some(lent) = self.lend_optional_field(place, union)? {
            return Ok(Some(lent));
        }
        let lends = |member: &DirectType| matches!(member, DirectType::Opaque(_));
        if !union.members.iter().any(|member| lends(&member.ty))
            || !union
                .members
                .iter()
                .all(|member| lends(&member.ty) || matches!(member.ty, DirectType::Scalar(_)))
            || self.type_of_place(place).ok() != Some(DirectType::Union(union.clone()))
        {
            return Ok(None);
        }
        let Some(handle) = self.lend_union_box(place, union)? else {
            return Ok(None);
        };
        let null = self.builder.iconst(types::I64, 0);
        let payload_copy = self.declare_word_var();
        self.builder.def_var(payload_copy, null);
        let tag = self
            .builder
            .call(self.runtime[RuntimeFn::UnionTag], &[handle])
            .results[0];
        let mut probe = vec![tag];
        probe.resize(union.payload_words + 1, null);
        let result_ty = DirectType::Union(union.clone());
        let lent = self.switch_on_union_tag(union, &probe, &result_ty, |codegen, index, _| {
            let member_ty = union.member(index)?.clone();
            let index_value = codegen.builder.iconst(types::I64, index as i64);
            let member = match &member_ty {
                DirectType::Scalar(ScalarKind::Unit) => ValueRef {
                    values: vec![null; member_ty.abi_types().len()],
                    ty: member_ty,
                },
                DirectType::Opaque(_) => ValueRef {
                    values: vec![codegen.lend_union_payload(handle, index_value, payload_copy)],
                    ty: member_ty,
                },
                _ => {
                    let copy = codegen.builder.call(
                        codegen.runtime[RuntimeFn::UnionPayloadCopy],
                        &[handle, index_value],
                    );
                    let payload =
                        codegen.owned_opaque_result(copy.results, direct_type_to_type(&member_ty));
                    codegen.coerce_value(payload, &member_ty)?
                }
            };
            let words = codegen.union_words_from_member(union, index, member)?;
            Ok(ValueRef {
                values: words,
                ty: DirectType::Union(union.clone()),
            })
        })?;
        let copy = self.builder.use_var(payload_copy);
        self.layout_scratch.opaque.insert(copy);
        Ok(Some(lent))
    }

    /// [`Self::lend_union_field`] for a field that keeps its member's box in
    /// its slot: the words of the union around that box.
    fn lend_optional_field(
        &mut self,
        place: &str,
        union: &DirectUnionType,
    ) -> std::result::Result<Option<ValueRef>, String> {
        let Some((held, object, slot)) = self.optional_field_object(place, union)? else {
            return Ok(None);
        };
        let null = self.builder.iconst(types::I64, 0);
        let copy = self.declare_word_var();
        self.builder.def_var(copy, null);
        let slow_block = self.builder.create_block();
        self.skip_class_check = self.confined_instances.contains(place_root(&held));
        let lent = self.load_optional_slot(
            &held,
            object,
            slow_block,
            &slot,
            union,
            SlowFieldRead::Place,
            Some(copy),
        );
        self.skip_class_check = false;
        let copy = self.builder.use_var(copy);
        self.layout_scratch.opaque.insert(copy);
        lent.map(Some)
    }

    /// Whether `place` is an optional field that generated code reads where
    /// its instance keeps it.
    pub(super) fn is_optional_field(&mut self, place: &str) -> std::result::Result<bool, String> {
        let Ok(ty @ DirectType::Union(_)) = self.type_of_place(place) else {
            return Ok(false);
        };
        Ok(self
            .typed_class_place(place, &ty)?
            .is_some_and(|(_, slot)| matches!(slot.kind, SlotKind::Optional { .. })))
    }

    /// The words of the optional field at `slot` of the instance box
    /// `object`. The union owns a copy of the member, or, with `lent`,
    /// borrows the member where the field keeps it, and `lent` then holds the
    /// copy the slow way made, or null.
    #[allow(clippy::too_many_arguments)]
    fn load_optional_slot(
        &mut self,
        place: &str,
        object: Val,
        slow_block: Blk,
        slot: &ClassSlot,
        union: &DirectUnionType,
        slow_read: SlowFieldRead,
        lent: Option<Var>,
    ) -> std::result::Result<ValueRef, String> {
        let SlotKind::Optional { none } = slot.kind else {
            return Err(format!(
                "direct backend reads `{place}` as an optional field"
            ));
        };
        let ty = DirectType::Union(union.clone());
        let fast_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        for _ in 0..2 + usize::from(lent.is_some()) {
            self.builder.append_block_param(join_block, types::I64);
        }
        self.emit_class_check(object, slot.access, slow_block, fast_block);
        self.builder.switch_to_block(fast_block);
        self.builder.seal_block(fast_block);
        let block = self.class_block(object);
        let fields = MemFlags::trusted_in(AliasClass::ClassFields);
        let boxed = self.builder.load(types::I64, fields, block, slot.offset);
        let null = self.builder.iconst(types::I64, 0);
        let tag = self.optional_tag(boxed, none);
        if lent.is_some() {
            self.builder.jump(join_block, &[tag, boxed, null]);
        } else {
            let copy_block = self.builder.create_block();
            self.builder
                .brif(boxed, copy_block, &[], join_block, &[tag, null]);
            self.builder.switch_to_block(copy_block);
            self.builder.seal_block(copy_block);
            let copy = self
                .builder
                .call(self.runtime[RuntimeFn::InstanceCopyField], &[boxed])
                .results[0];
            self.builder.jump(join_block, &[tag, copy]);
        }

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let caller_owned = self.layout_scratch.clone();
        let loaded = self.load_field_slowly(place, slow_read)?;
        let loaded = self.coerce_value(loaded, &ty)?;
        let loaded = self.owned_union_words(loaded);
        let member = self.optional_member_box(&loaded.values, none);
        self.release_temporary_owned_since(&caller_owned);
        let mut values = vec![loaded.values[0], member];
        if lent.is_some() {
            values.push(member);
        }
        self.builder.jump(join_block, &values);
        self.layout_scratch = caller_owned;

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        let mut values = self.builder.block_params(join_block).to_vec();
        if let Some(lent) = lent {
            let copy = values.pop().expect("a borrowed read passes its copy");
            self.builder.def_var(lent, copy);
            return Ok(ValueRef { values, ty });
        }
        let value = ValueRef { values, ty };
        self.mark_temporary_union_owned(&value);
        Ok(value)
    }

    /// The tag of an optional field that holds `boxed`.
    fn optional_tag(&mut self, boxed: Val, none: i64) -> Val {
        let empty = self.builder.icmp_imm(IntCC::Equal, boxed, 0);
        let none_tag = self.builder.iconst(types::I64, none);
        let member_tag = self.builder.iconst(types::I64, 1 - none);
        self.builder.select(empty, none_tag, member_tag)
    }

    /// The box an optional field keeps for the union `words`.
    fn optional_member_box(&mut self, words: &[Val], none: i64) -> Val {
        let empty = self.builder.icmp_imm(IntCC::Equal, words[0], none);
        let null = self.builder.iconst(types::I64, 0);
        self.builder.select(empty, null, words[1])
    }

    /// `value`, an inline union, with a reference of its own to its member,
    /// which leaves the statement's temporaries.
    pub(super) fn owned_union_words(&mut self, value: ValueRef) -> ValueRef {
        if self.temporary_owns_union(&value) {
            self.clear_temporary_union_owned(&value);
            return value;
        }
        let Some(union) = value.ty.owned_union() else {
            return value;
        };
        self.retain_union_words(&union.clone(), &value.values);
        let fresh = self.fresh_words(value);
        self.retained_unions.insert(fresh.values[0]);
        fresh
    }

    /// Moves a field of an instance kept in place out of its slot, which
    /// stays null, with the runtime take for any other instance. `None` when
    /// the field is no box in the block.
    pub(super) fn take_class_place(
        &mut self,
        place: &str,
    ) -> std::result::Result<Option<ValueRef>, String> {
        let Some((root, slot, ty)) = self.class_place(place)? else {
            return Ok(None);
        };
        let none = match slot.kind {
            SlotKind::Leaves(_) => return Ok(None),
            SlotKind::Handle => None,
            SlotKind::Optional { none } => Some(none),
        };
        let object = self.load_root(&root)?.values[0];
        let slow_block = self.builder.create_block();
        let fast_block = self.builder.create_block();
        let own_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        for _ in 0..1 + usize::from(none.is_some()) {
            self.builder.append_block_param(join_block, types::I64);
        }
        self.skip_class_check = self.confined_instances.contains(&root);
        self.emit_class_check(object, slot.access, slow_block, fast_block);
        self.skip_class_check = false;
        self.builder.switch_to_block(fast_block);
        self.builder.seal_block(fast_block);
        let block = self.class_block(object);
        let fields = MemFlags::trusted_in(AliasClass::ClassFields);
        let boxed = self.builder.load(types::I64, fields, block, slot.offset);
        let null = self.builder.iconst(types::I64, 0);
        // A box moved out before takes the runtime's way, which reports it.
        match none {
            Some(none) => {
                let none = self.builder.iconst(types::I64, none);
                self.builder
                    .brif(boxed, own_block, &[], join_block, &[none, null])
            }
            None => self.builder.brif(boxed, own_block, &[], slow_block, &[]),
        };
        self.builder.switch_to_block(own_block);
        self.builder.seal_block(own_block);
        self.builder.store(fields, null, block, slot.offset);
        let owned = self
            .builder
            .call(self.runtime[RuntimeFn::InstanceOwnField], &[boxed])
            .results[0];
        match none {
            Some(none) => {
                let tag = self.builder.iconst(types::I64, 1 - none);
                self.builder.jump(join_block, &[tag, owned]);
            }
            None => self.builder.jump(join_block, &[owned]),
        }

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let caller_owned = self.layout_scratch.clone();
        let (_, path) = place.split_once('.').expect("a field place");
        let taken = self.emit_take_field(object, path, &ty)?;
        let values = if none.is_some() {
            self.owned_union_words(taken).values
        } else {
            self.clear_temporary_opaque_owned(&taken);
            taken.values
        };
        self.release_temporary_owned_since(&caller_owned);
        self.builder.jump(join_block, &values);
        self.layout_scratch = caller_owned;

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        let value = ValueRef {
            values: self.builder.block_params(join_block).to_vec(),
            ty,
        };
        self.mark_temporary_opaque_owned(&value);
        self.mark_temporary_union_owned(&value);
        Ok(Some(value))
    }

    /// Moves field path `path` of `object` out through the runtime.
    pub(super) fn emit_take_field(
        &mut self,
        object: Val,
        path: &str,
        ty: &DirectType,
    ) -> std::result::Result<ValueRef, String> {
        let (field_ptr, field_len) = self.string_constant(path.as_bytes())?;
        let inst = self.builder.call(
            self.runtime[RuntimeFn::InstanceTakeField],
            &[object, field_ptr, field_len],
        );
        let moved = ValueRef {
            values: inst.results,
            ty: DirectType::Opaque(direct_type_to_type(ty)),
        };
        self.mark_temporary_opaque_owned(&moved);
        self.coerce_value(moved, ty)
    }

    /// The static place `place` names through any views, the box of the
    /// instance that holds its field, and the slot of that field, when the
    /// class keeps the field in a box. The instance is a local, or the
    /// payload of a local union, as in a match on `Node | None`.
    fn boxed_field_object(
        &mut self,
        place: &str,
    ) -> std::result::Result<Option<(String, Val, ClassSlot)>, String> {
        let found = self.field_object(place, &DirectType::Opaque(Type::Unit))?;
        Ok(found.filter(|(_, _, slot)| matches!(slot.kind, SlotKind::Handle)))
    }

    /// As [`Self::boxed_field_object`], for an optional field, whose slot
    /// holds the box of the member of `union` that is not `None`, or null.
    fn optional_field_object(
        &mut self,
        place: &str,
        union: &DirectUnionType,
    ) -> std::result::Result<Option<(String, Val, ClassSlot)>, String> {
        let found = self.field_object(place, &DirectType::Union(union.clone()))?;
        Ok(found.filter(|(_, _, slot)| matches!(slot.kind, SlotKind::Optional { .. })))
    }

    /// The static place `place` names through any views, the box of the
    /// instance that holds its field, and the slot of that field for a value
    /// of type `ty`.
    fn field_object(
        &mut self,
        place: &str,
        ty: &DirectType,
    ) -> std::result::Result<Option<(String, Val, ClassSlot)>, String> {
        let resolved = self.resolve_view_place(place)?;
        let [alternative] = resolved.alternatives.as_slice() else {
            return Ok(None);
        };
        if !alternative.conditions.is_empty() || !alternative.elements.is_empty() {
            return Ok(None);
        }
        let held = alternative.place.clone();
        if let Some((root, slot)) = self.typed_class_place(&held, ty)? {
            let object = self.load_root(&root)?.values[0];
            return Ok(Some((held, object, slot)));
        }
        let mut segments = held.split('.');
        let (Some(root), Some(member)) = (segments.next(), segments.next()) else {
            return Ok(None);
        };
        let path = segments.collect::<Vec<_>>();
        let Some(DirectType::Union(union)) = self.variable_types.get(root).cloned() else {
            return Ok(None);
        };
        let member = crate::mir::union_payload_projection_index(member)
            .and_then(|index| union.members.get(index));
        let Some(member) = member.filter(|_| !path.is_empty()) else {
            return Ok(None);
        };
        let Some((_, slot)) = self.class_slot(&member.ty, &path, ty)? else {
            return Ok(None);
        };
        // The payload words follow the tag; an instance is one box.
        let object = self.load_root(root)?.values[1];
        Ok(Some((held, object, slot)))
    }

    /// The box of the union field `place` where its instance keeps it, for a
    /// read that ends with the statement. `None` when the field lies in no
    /// box.
    fn lend_union_box(
        &mut self,
        place: &str,
        union: &DirectUnionType,
    ) -> std::result::Result<Option<Val>, String> {
        let Some((held, object, slot)) = self.boxed_field_object(place)? else {
            return Ok(None);
        };
        let null = self.builder.iconst(types::I64, 0);
        let field_copy = self.declare_word_var();
        self.builder.def_var(field_copy, null);
        let copies = std::mem::replace(&mut self.field_read_copies, vec![field_copy]);
        let count = std::mem::take(&mut self.field_read_count);
        let borrowing = std::mem::replace(&mut self.borrow_field_reads, true);
        let boxed_ty = DirectType::Opaque(union.union_type.clone());
        let slow_block = self.builder.create_block();
        let boxed = self.load_class_slot(
            &held,
            object,
            slow_block,
            &slot,
            boxed_ty,
            SlowFieldRead::Place,
        );
        self.borrow_field_reads = borrowing;
        self.field_read_count = count;
        self.field_read_copies = copies;
        let handle = boxed?.values[0];
        let copy = self.builder.use_var(field_copy);
        self.layout_scratch.opaque.insert(copy);
        Ok(Some(handle))
    }

    /// The tag of the union field `place`, read where its instance keeps the
    /// union. `None` when the field lies in no box.
    pub(super) fn union_field_tag(
        &mut self,
        place: &str,
    ) -> std::result::Result<Option<Val>, String> {
        let Ok(DirectType::Union(union)) = self.type_of_place(place) else {
            return Ok(None);
        };
        if let Some(lent) = self.lend_optional_field(place, &union)? {
            return Ok(Some(lent.values[0]));
        }
        let Some(handle) = self.lend_union_box(place, &union)? else {
            return Ok(None);
        };
        let call = self
            .builder
            .call(self.runtime[RuntimeFn::UnionTag], &[handle]);
        Ok(Some(call.results[0]))
    }

    /// Reads `field.__union_payload_N`, or a field of that payload, where a
    /// union held in a field of an instance keeps its payload. Any other
    /// instance or union takes the runtime read. `None` when generated code
    /// cannot reach the place this way.
    fn load_field_payload_place(
        &mut self,
        place: &str,
    ) -> std::result::Result<Option<ValueRef>, String> {
        let segments = place.split('.').collect::<Vec<_>>();
        let payload = segments
            .iter()
            .rposition(|segment| crate::mir::union_payload_projection_index(segment).is_some());
        let Some(at) = payload.filter(|at| *at >= 2) else {
            return Ok(None);
        };
        let index = crate::mir::union_payload_projection_index(segments[at]).expect("found above");
        let field = segments[..at].join(".");
        let Ok(DirectType::Union(union)) = self.type_of_place(&field) else {
            return Ok(None);
        };
        let member_ty = match union.members.get(index).map(|member| member.ty.clone()) {
            Some(DirectType::Opaque(member_ty)) => member_ty,
            // The words of a union that owns nothing hold the payload.
            Some(_) if !union.owns_handles() => {
                let mut value = self.load_place(&field)?;
                for segment in &segments[at..] {
                    value = self.extract_field(value, segment)?;
                }
                return Ok(Some(value));
            }
            _ => return Ok(None),
        };
        let member_ty = DirectType::Opaque(member_ty);
        let Ok(ty) = self.type_of_place(place) else {
            return Ok(None);
        };
        let path = &segments[at + 1..];
        let inner = if path.is_empty() {
            None
        } else {
            match self.class_slot(&member_ty, path, &ty)? {
                Some((_, slot)) => Some(slot),
                None => return Ok(None),
            }
        };
        let optional = self.optional_field_object(&field, &union)?;
        let is_optional = optional.is_some();
        let found = match optional {
            Some(found) => Some(found),
            None => self.boxed_field_object(&field)?,
        };
        let Some((_, object, slot)) = found else {
            return Ok(None);
        };

        let slow_block = self.builder.create_block();
        let kept_block = self.builder.create_block();
        self.emit_class_check(object, slot.access, slow_block, kept_block);
        self.builder.switch_to_block(kept_block);
        self.builder.seal_block(kept_block);
        let block = self.class_block(object);
        let fields = MemFlags::trusted_in(AliasClass::ClassFields);
        let handle = self.builder.load(types::I64, fields, block, slot.offset);
        let index = self.builder.iconst(types::I64, index as i64);
        // A moved-out field is null, which lends nothing either. An optional
        // field is the payload's box itself.
        let lent = if is_optional {
            handle
        } else {
            self.builder
                .call(self.runtime[RuntimeFn::UnionPayloadLend], &[handle, index])
                .results[0]
        };
        let lent_block = self.builder.create_block();
        self.builder.brif(lent, lent_block, &[], slow_block, &[]);
        self.builder.switch_to_block(lent_block);
        self.builder.seal_block(lent_block);
        if let Some(inner) = inner {
            return self
                .load_class_slot(place, lent, slow_block, &inner, ty, SlowFieldRead::Place)
                .map(Some);
        }

        // The payload itself: its own box for a borrowed read, or a copy.
        let borrowed = self.next_field_read_copy();
        let join_block = self.builder.create_block();
        self.builder.append_block_param(join_block, types::I64);
        self.builder.append_block_param(join_block, types::I64);
        let null = self.builder.iconst(types::I64, 0);
        if borrowed.is_some() {
            self.builder.jump(join_block, &[lent, null]);
        } else {
            let copy = self
                .builder
                .call(self.runtime[RuntimeFn::InstanceCopyField], &[lent])
                .results[0];
            self.builder.jump(join_block, &[copy, null]);
        }
        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let caller_owned = self.layout_scratch.clone();
        let loaded = self.load_static_place_slowly(place)?;
        let mut boxed = self.coerce_value(loaded, &ty)?.values[0];
        let loaded = ValueRef {
            values: vec![boxed],
            ty: ty.clone(),
        };
        if !self.temporary_owns_opaque(&loaded) {
            boxed = self.retain_opaque_handle(boxed);
        }
        self.clear_temporary_opaque_owned(&loaded);
        self.release_temporary_owned_since(&caller_owned);
        self.builder.jump(join_block, &[boxed, boxed]);
        self.layout_scratch = caller_owned;
        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        let [value, copy] = self.builder.block_params(join_block)[..] else {
            return Err("a payload read passes two words".to_string());
        };
        let value = ValueRef {
            values: vec![value],
            ty,
        };
        match borrowed {
            Some(held) => self.builder.def_var(held, copy),
            None => self.mark_temporary_opaque_owned(&value),
        }
        Ok(Some(value))
    }

    /// The box of the active payload of the boxed union `handle` where it
    /// lies, or a copy of it, which `copy` then also holds.
    fn lend_union_payload(&mut self, handle: Val, index: Val, copy: Var) -> Val {
        let copy_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        self.builder.append_block_param(join_block, types::I64);
        let lent = self
            .builder
            .call(self.runtime[RuntimeFn::UnionPayloadLend], &[handle, index])
            .results[0];
        self.builder
            .brif(lent, join_block, &[lent], copy_block, &[]);
        self.builder.switch_to_block(copy_block);
        self.builder.seal_block(copy_block);
        let copied = self
            .builder
            .call(self.runtime[RuntimeFn::UnionPayloadCopy], &[handle, index])
            .results[0];
        self.builder.def_var(copy, copied);
        self.builder.jump(join_block, &[copied]);
        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        self.builder.block_params(join_block)[0]
    }

    /// Reads `field` of the instance box `object` a `Member` rvalue reads,
    /// where the class's layout keeps it, with the runtime read as before
    /// for an instance out of its layout or a null box. `None` when
    /// generated code cannot reach the field in the block. The read copies
    /// a box field, as the runtime read does, since the value outlives the
    /// rvalue.
    pub(super) fn extract_class_field(
        &mut self,
        object: &ValueRef,
        field: &str,
    ) -> std::result::Result<Option<ValueRef>, String> {
        if sync::handle_class_field(&object.ty, &self.classes).is_some() {
            return Ok(None);
        }
        let Some(ty) = direct_field_type_with_enums(&object.ty, field, &self.classes, &self.enums)
        else {
            return Ok(None);
        };
        if self.plain_record(&ty)?.is_some() {
            return Ok(None);
        }
        let Some((_, slot)) = self.class_slot(&object.ty, &[field], &ty)? else {
            return Ok(None);
        };
        let slow_block = self.builder.create_block();
        let check_block = self.builder.create_block();
        let boxed = object.values[0];
        self.builder.brif(boxed, check_block, &[], slow_block, &[]);
        self.builder.switch_to_block(check_block);
        self.builder.seal_block(check_block);
        let borrowing = std::mem::replace(&mut self.borrow_field_reads, false);
        let loaded = self.load_class_slot(
            field,
            boxed,
            slow_block,
            &slot,
            ty,
            SlowFieldRead::Field(object.clone()),
        );
        self.borrow_field_reads = borrowing;
        loaded.map(Some)
    }

    /// The list access code of a list that keeps instances of `ty` in
    /// place, and the bytes one takes there, when its class may be kept so.
    pub(super) fn instance_list_slot(
        &mut self,
        ty: &DirectType,
    ) -> std::result::Result<Option<(i64, i64)>, String> {
        let DirectType::Opaque(class_ty @ Type::Named(class_name, args)) = ty else {
            return Ok(None);
        };
        if !args.is_empty() || !self.plain_records.keeps_in_list(class_name) {
            return Ok(None);
        }
        let Some(record) = self
            .plain_records
            .class_record(class_ty, self.builder.module())?
        else {
            return Ok(None);
        };
        let size = record.table.get(record.root).size as i64;
        let access =
            i64::from(FIRST_INSTANCE_LIST_ACCESS) + record.access - i64::from(FIRST_CLASS_ACCESS);
        Ok(Some((access, (size + 7) / 8 * 8)))
    }

    /// Whether `instruction` is the `Construct` of one of
    /// `instance_appends` for a list that may keep the class in place, which
    /// then waits for the append that follows (see
    /// [`Self::push_constructed_instance`]).
    pub(super) fn defer_instance_construct(
        &mut self,
        instructions: &[Instruction],
    ) -> std::result::Result<bool, String> {
        let [Instruction::Assign {
            target,
            value: Rvalue::Construct { class_name, fields },
        }, Instruction::Assign {
            value:
                Rvalue::Call {
                    callee:
                        CallTarget::Runtime {
                            receiver: Some(Operand::Place(list)),
                            ..
                        },
                    ..
                },
            ..
        }, ..] = instructions
        else {
            return Ok(false);
        };
        if !self.instance_appends.contains(target) {
            return Ok(false);
        }
        let element = match self.type_of_place(list)? {
            DirectType::Opaque(Type::Named(name, args)) if name == "list" && args.len() == 1 => {
                args[0].clone()
            }
            _ => return Ok(false),
        };
        let Some(class) = self.classes.get(class_name).cloned() else {
            return Ok(false);
        };
        let named_once = fields.len() == class.fields.len()
            && class
                .fields
                .iter()
                .all(|field| fields.iter().filter(|init| init.name == field.name).count() == 1);
        let built = Type::named(class_name);
        if element != built
            || !named_once
            || !matches!(self.type_of_place(target)?, DirectType::Opaque(ty) if ty == built)
            || sync::handle_class_field(&DirectType::Opaque(built.clone()), &self.classes).is_some()
            || self
                .instance_list_slot(&DirectType::Opaque(built))?
                .is_none()
            || !self.places_every_field(class_name, &class)?
        {
            return Ok(false);
        }
        self.deferred_instance = Some((target.clone(), class_name.clone(), fields.clone()));
        Ok(true)
    }

    /// Whether generated code can write each field of `class` into the
    /// class's block. It cannot write a field that keeps a class or tuple
    /// with a box, such as one with a `str` field, inside the block.
    fn places_every_field(
        &mut self,
        class_name: &str,
        class: &MirClass,
    ) -> std::result::Result<bool, String> {
        let Some(record) = self
            .plain_records
            .class_record(&Type::named(class_name), self.builder.module())?
        else {
            return Ok(false);
        };
        for field in &class.fields {
            let field_ty = ensure_direct_type(
                &field.ty,
                &self.classes,
                &format!("field `{}` on class `{class_name}`", field.name),
            )?;
            if record.slot(&[field.name.as_str()], &field_ty).is_none() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether `instruction` is the literal of one of `empty_list_fields`,
    /// whose list the class literal that follows then makes in the call
    /// that builds the instance (see `construct_class_with_boxes`), or the
    /// first read of the temporary makes as the literal would have. A list
    /// of a type with no tag of its own, or of the type that takes the
    /// function's kept spare list, is made here as before.
    pub(super) fn defer_empty_list_literal(
        &mut self,
        instruction: &Instruction,
    ) -> std::result::Result<bool, String> {
        let Instruction::Assign {
            target,
            value: Rvalue::VecLiteral { .. },
        } = instruction
        else {
            return Ok(false);
        };
        if !self.empty_list_fields.contains(target) {
            return Ok(false);
        }
        let (list_type, element) = match self.local_type(target)? {
            DirectType::Opaque(Type::Named(name, args)) if args.len() == 1 => {
                let element = args[0].clone();
                (Type::Named(name, args), element)
            }
            _ => return Ok(false),
        };
        let spare = self
            .spare_lists
            .as_ref()
            .is_some_and(|(plan, _)| plan.element == element);
        if spare || runtime_type_is_wildcard(&list_type) {
            return Ok(false);
        }
        self.last_runtime_type_tag = None;
        self.deferred_empty_lists
            .insert(target.clone(), (list_type, element));
        Ok(true)
    }

    /// The empty list a deferred literal of `list_type` with `element`s
    /// makes (see `defer_empty_list_literal`), made where it is first read.
    pub(super) fn empty_list_literal(
        &mut self,
        (list_type, element): (Type, Type),
    ) -> std::result::Result<ValueRef, String> {
        self.compile_vec_literal_for_target(&[], &element, Some(&DirectType::Opaque(list_type)))
    }

    /// Appends the instance a deferred `Construct` describes to `list`:
    /// the fields go into a buffer laid out as the instance's block, each
    /// box as the reference the instance would own, and one call hands the
    /// buffer to the list (see `aura_direct_vec_push_instance`). `false`
    /// when `temp` is not the deferred instance's temporary.
    pub(super) fn push_constructed_instance(
        &mut self,
        list: Val,
        temp: &str,
    ) -> std::result::Result<bool, String> {
        let Some((deferred, class_name, fields)) = self.deferred_instance.take() else {
            return Ok(false);
        };
        if deferred != temp {
            self.deferred_instance = Some((deferred, class_name, fields));
            return Ok(false);
        }
        let class = self
            .classes
            .get(&class_name)
            .cloned()
            .ok_or(format!("direct backend does not know class `{class_name}`"))?;
        let record = self
            .plain_records
            .class_record(&Type::named(&class_name), self.builder.module())?
            .ok_or_else(|| format!("direct backend has no layout for class `{class_name}`"))?;
        let size = record.table.get(record.root).size;
        let words = size.div_ceil(8) as i32;
        let slot = self.builder.create_sized_stack_slot((words * 8) as u32, 3);
        let buffer = self.builder.stack_addr(types::I64, slot, 0);
        let zero = self.builder.iconst(types::I64, 0);
        for word in 0..words {
            self.builder
                .store(MemFlags::trusted(), zero, buffer, word * 8);
        }
        for field in &fields {
            let field_ty = class
                .fields
                .iter()
                .find(|candidate| candidate.name == field.name)
                .map(|candidate| candidate.ty.clone())
                .expect("every field is named");
            let field_ty = ensure_direct_type(
                &field_ty,
                &self.classes,
                &format!("field `{}` on class `{}`", field.name, class_name),
            )?;
            let slot = record
                .slot(&[field.name.as_str()], &field_ty)
                .ok_or_else(|| {
                    format!(
                        "direct backend cannot place field `{}` of class `{class_name}`",
                        field.name
                    )
                })?;
            let loaded = self.load_operand_for_target(&field.value, &field_ty)?;
            let loaded = self.coerce_value(loaded, &field_ty)?;
            match slot.kind {
                SlotKind::Leaves(leaves) => {
                    for (leaf, word) in leaves.iter().zip(&loaded.values) {
                        self.store_leaf(*leaf, *word, buffer);
                    }
                }
                SlotKind::Handle => {
                    let boxed = self.ensure_opaque(loaded)?;
                    let boxed = self.transfer_owned_opaque_value(&boxed);
                    self.builder
                        .store(MemFlags::trusted(), boxed, buffer, slot.offset);
                }
                SlotKind::Optional { .. } => {
                    return Err(format!(
                        "direct backend builds `{class_name}` with an optional field in a list"
                    ))
                }
            }
        }
        let cell = self.builder.import_data(record.cell);
        let cell = self.builder.symbol_value(types::I64, cell);
        self.builder.call(
            self.runtime[RuntimeFn::VecPushInstance],
            &[list, cell, buffer],
        );
        Ok(true)
    }

    /// Reads `root.__union_payload_N.field...` where it lies when member
    /// `N` of the union `root` holds is an instance of a class kept in
    /// place: the member's payload word is the instance box, which the
    /// class check reads as any other. `None` for any other place.
    fn load_union_class_place(
        &mut self,
        place: &str,
    ) -> std::result::Result<Option<ValueRef>, String> {
        let mut segments = place.split('.');
        let (Some(root), Some(member), Some(_)) =
            (segments.next(), segments.next(), segments.clone().next())
        else {
            return Ok(None);
        };
        if self.view_places.contains_key(root) {
            return Ok(None);
        }
        let Some(DirectType::Union(union)) = self.variable_types.get(root).cloned() else {
            return self.load_field_payload_place(place);
        };
        let Some(member_ty) = crate::mir::union_payload_projection_index(member)
            .and_then(|index| union.members.get(index))
            .map(|member| member.ty.clone())
        else {
            return Ok(None);
        };
        let Ok(ty) = self.type_of_place(place) else {
            return Ok(None);
        };
        let path = segments.collect::<Vec<_>>();
        let Some((_, slot)) = self.class_slot(&member_ty, &path, &ty)? else {
            return Ok(None);
        };
        // The payload words follow the tag; an instance is one box.
        let object = self.load_root(root)?.values[1];
        let slow_block = self.builder.create_block();
        self.load_class_slot(place, object, slow_block, &slot, ty, SlowFieldRead::Place)
            .map(Some)
    }

    /// Reads a field of an instance that is not in its layout.
    fn load_field_slowly(
        &mut self,
        place: &str,
        slow_read: SlowFieldRead,
    ) -> std::result::Result<ValueRef, String> {
        match slow_read {
            SlowFieldRead::View => self.load_view_place(place),
            SlowFieldRead::Place => self.load_static_place_slowly(place),
            SlowFieldRead::Field(object) => self.extract_field(object, place),
        }
    }

    /// Reads the field at `slot` of the instance box `object` where it lies
    /// when the box keeps its fields in place, and `place` the slow way,
    /// branching to `slow_block`, otherwise. The slow way is the view walk
    /// when `through_view`, and the runtime read of a static place when not.
    /// Other code may already branch to `slow_block`.
    pub(super) fn load_class_slot(
        &mut self,
        place: &str,
        object: Val,
        slow_block: Blk,
        slot: &ClassSlot,
        ty: DirectType,
        slow_read: SlowFieldRead,
    ) -> std::result::Result<ValueRef, String> {
        self.load_field_slot(
            place,
            FieldBlock::Object(object),
            slow_block,
            slot,
            ty,
            slow_read,
        )
    }

    /// The block to read a field in, once the instance box is found in the
    /// layout `access` names.
    fn checked_block(&mut self, object: FieldBlock, access: i64, slow_block: Blk) -> Val {
        match object {
            FieldBlock::Block(block) => block,
            FieldBlock::Object(object) => {
                let fast_block = self.builder.create_block();
                self.emit_class_check(object, access, slow_block, fast_block);
                self.builder.switch_to_block(fast_block);
                self.builder.seal_block(fast_block);
                self.class_block(object)
            }
        }
    }

    /// [`Self::load_class_slot`] in an instance box or a block. An optional
    /// field is read from a box only.
    pub(super) fn load_field_slot(
        &mut self,
        place: &str,
        object: FieldBlock,
        slow_block: Blk,
        slot: &ClassSlot,
        ty: DirectType,
        slow_read: SlowFieldRead,
    ) -> std::result::Result<ValueRef, String> {
        if let (FieldBlock::Object(object), SlotKind::Optional { .. }, DirectType::Union(union)) =
            (object, &slot.kind, &ty)
        {
            return self
                .load_optional_slot(place, object, slow_block, slot, union, slow_read, None);
        }
        let join_block = self.builder.create_block();
        for abi in ty.abi_types() {
            self.builder.append_block_param(join_block, abi);
        }
        // A borrowed read also passes the copy the slow path made, or null.
        let borrowed = if matches!(slot.kind, SlotKind::Handle) {
            self.next_field_read_copy()
        } else {
            None
        };
        if borrowed.is_some() {
            self.builder.append_block_param(join_block, types::I64);
        }
        let block = self.checked_block(object, slot.access, slow_block);
        let fields = MemFlags::trusted_in(AliasClass::ClassFields);
        let values = match &slot.kind {
            SlotKind::Leaves(leaves) => leaves
                .iter()
                .map(|leaf| self.load_leaf_in(*leaf, block, fields))
                .collect::<Vec<_>>(),
            SlotKind::Handle => {
                let boxed = self.builder.load(types::I64, fields, block, slot.offset);
                // A moved-out field takes the runtime read, which reports it.
                let present_block = self.builder.create_block();
                self.builder
                    .brif(boxed, present_block, &[], slow_block, &[]);
                self.builder.switch_to_block(present_block);
                self.builder.seal_block(present_block);
                if borrowed.is_some() {
                    let null = self.builder.iconst(types::I64, 0);
                    vec![boxed, null]
                } else {
                    let copy = self
                        .builder
                        .call(self.runtime[RuntimeFn::InstanceCopyField], &[boxed]);
                    vec![copy.results[0]]
                }
            }
            SlotKind::Optional { .. } => {
                return Err(format!(
                    "direct backend reads `{place}` as an optional field"
                ))
            }
        };
        self.builder.jump(join_block, &values);

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let caller_owned = self.layout_scratch.clone();
        let loaded = self.load_field_slowly(place, slow_read)?;
        let loaded = self.coerce_value(loaded, &ty)?;
        let loaded =
            if matches!(slot.kind, SlotKind::Handle) && !self.temporary_owns_opaque(&loaded) {
                // The join owns the field's copy on both paths.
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
        if borrowed.is_some() {
            values.push(values[0]);
        }
        self.builder.jump(join_block, &values);
        self.layout_scratch = caller_owned;

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        let mut values = self.builder.block_params(join_block).to_vec();
        if let Some(variable) = borrowed {
            let copy = values.pop().expect("a borrowed read passes its copy");
            self.builder.def_var(variable, copy);
            return Ok(ValueRef { values, ty });
        }
        let value = ValueRef { values, ty };
        if matches!(slot.kind, SlotKind::Handle) {
            self.mark_temporary_opaque_owned(&value);
        }
        Ok(value)
    }

    /// Writes a static field place of an instance kept in place where it
    /// lies, with the runtime write for any other instance. The value comes
    /// back when generated code cannot reach the place in the block.
    pub(super) fn store_class_place(
        &mut self,
        place: &str,
        value: ValueRef,
    ) -> std::result::Result<Option<ValueRef>, String> {
        let Some((root, slot, ty)) = self.class_place(place)? else {
            return Ok(Some(value));
        };
        let path = place
            .split_once('.')
            .map_or("", |(_, path)| path)
            .to_string();
        let object = self.load_root(&root)?;
        let object = self.ensure_opaque(object)?.values[0];
        let value = self.coerce_value(value, &ty)?;
        let slow_block = self.builder.create_block();
        let fast_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        match &slot.kind {
            SlotKind::Leaves(leaves) => {
                self.skip_class_check = self.confined_instances.contains(&root);
                self.class_check_snapshot = self.instance_snapshot(&root);
                self.emit_class_check(object, slot.access, slow_block, fast_block);
                self.builder.switch_to_block(fast_block);
                self.builder.seal_block(fast_block);
                let block = self.class_block(object);
                let fields = MemFlags::trusted_in(AliasClass::ClassFields);
                for (leaf, word) in leaves.iter().zip(&value.values) {
                    self.store_leaf_in(*leaf, *word, block, fields);
                }
                self.builder.jump(join_block, &[]);

                self.builder.switch_to_block(slow_block);
                self.builder.seal_block(slow_block);
                let caller_owned = self.layout_scratch.clone();
                let boxed = self.ensure_opaque(value)?;
                let boxed = self.transfer_owned_opaque_value(&boxed);
                self.emit_set_field_owned(object, &path, boxed)?;
                self.release_temporary_owned_since(&caller_owned);
                self.builder.jump(join_block, &[]);
                self.layout_scratch = caller_owned;
            }
            SlotKind::Handle => {
                let boxed = self.ensure_opaque(value)?;
                let boxed = self.transfer_owned_opaque_value(&boxed);
                self.skip_class_check = self.confined_instances.contains(&root);
                self.emit_class_check(object, slot.access, slow_block, fast_block);
                self.builder.switch_to_block(fast_block);
                self.builder.seal_block(fast_block);
                let block = self.class_block(object);
                let field_slot = self.builder.iadd_imm(block, i64::from(slot.offset));
                self.builder.call(
                    self.runtime[RuntimeFn::InstancePutField],
                    &[field_slot, boxed],
                );
                self.builder.jump(join_block, &[]);

                self.builder.switch_to_block(slow_block);
                self.builder.seal_block(slow_block);
                self.emit_set_field_owned(object, &path, boxed)?;
                self.builder.jump(join_block, &[]);
            }
            SlotKind::Optional { none } => {
                let none = *none;
                let value = self.owned_union_words(value);
                self.skip_class_check = self.confined_instances.contains(&root);
                self.emit_class_check(object, slot.access, slow_block, fast_block);
                self.builder.switch_to_block(fast_block);
                self.builder.seal_block(fast_block);
                let member = self.optional_member_box(&value.values, none);
                let block = self.class_block(object);
                let field_slot = self.builder.iadd_imm(block, i64::from(slot.offset));
                self.builder.call(
                    self.runtime[RuntimeFn::InstancePutOptional],
                    &[field_slot, member],
                );
                self.builder.jump(join_block, &[]);

                self.builder.switch_to_block(slow_block);
                self.builder.seal_block(slow_block);
                let caller_owned = self.layout_scratch.clone();
                self.mark_temporary_union_owned(&value);
                let boxed = self.ensure_opaque(value)?;
                let boxed = self.transfer_owned_opaque_value(&boxed);
                self.emit_set_field_owned(object, &path, boxed)?;
                self.release_temporary_owned_since(&caller_owned);
                self.builder.jump(join_block, &[]);
                self.layout_scratch = caller_owned;
            }
        }
        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        Ok(None)
    }

    /// Hands the owned box `value` to field path `path` of `object` through
    /// the runtime.
    pub(super) fn emit_set_field_owned(
        &mut self,
        object: Val,
        path: &str,
        value: Val,
    ) -> std::result::Result<(), String> {
        let (field_ptr, field_len) = self.string_constant(path.as_bytes())?;
        self.builder.call(
            self.runtime[RuntimeFn::InstanceSetFieldOwned],
            &[object, field_ptr, field_len, value],
        );
        Ok(())
    }

    /// Lowers MIR `Lend` of a field box to one runtime operation: an
    /// instance kept in place lends the box in its slot as it is, and any
    /// other instance takes the field out as before. Returns false when the
    /// lend is not one of these.
    pub(super) fn lend_class_field(
        &mut self,
        place: &str,
        temp: &str,
        mutable: bool,
    ) -> std::result::Result<bool, String> {
        if !self.field_lend_temps.contains(temp) {
            return Ok(false);
        }
        let slow_block;
        let mut snapshot = None;
        let mut instance = None;
        let (object, slot) = if let Some((root, slot, _)) = self.class_place(place)? {
            if !matches!(slot.kind, SlotKind::Handle) {
                return Ok(false);
            }
            slow_block = self.builder.create_block();
            snapshot = self.field_snapshot(place);
            // The copy of a method's body that keeps its receiver knows
            // the receiver's layout too.
            instance = self.instance_snapshot(&root);
            (FieldBlock::Object(self.load_root(&root)?.values[0]), slot)
        } else if let Some((address, slot, _)) = self.entry_field(place)? {
            slow_block = self.builder.create_block();
            (
                FieldBlock::Block(self.entry_block(address, slow_block)),
                slot,
            )
        } else {
            // The operation takes a list whose storage is shared a copy of
            // its own, as it does for a field of a local instance.
            match self.native_loan_projection(place)? {
                Some((slot, _)) if matches!(slot.kind, SlotKind::Handle) => {
                    slow_block = self.builder.create_block();
                    let element = self.native_loan_element(place, slow_block)?;
                    (FieldBlock::Object(element), slot)
                }
                _ => return Ok(false),
            }
        };
        let lent = self.declare_word_var();
        let slot_var = self.declare_word_var();
        let temp_var = self.local_vars(temp)?[0];
        self.lent_temps.insert(temp.to_string(), mutable);
        let lent_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        self.class_check_snapshot = snapshot.or(instance);
        let block = self.checked_block(object, slot.access, slow_block);
        let field_slot = self.builder.iadd_imm(block, i64::from(slot.offset));
        let fields = MemFlags::trusted_in(AliasClass::ClassFields);
        let mut boxed = self.builder.load(types::I64, fields, field_slot, 0);
        let mut present = self.builder.icmp_imm(IntCC::NotEqual, boxed, 0);
        if let Some(snapshot) = snapshot {
            // The loop's copy knows the box its entry found in the field.
            let field_box = self.list_snapshots[snapshot]
                .field_box
                .expect("a field's loop keeps its box");
            let kept = self.builder.use_var(field_box);
            boxed = self.keep_in_copy(snapshot, kept, boxed);
            present = self.holds_in_copy(snapshot, present);
        }
        self.builder.brif(present, lent_block, &[], slow_block, &[]);

        self.builder.switch_to_block(lent_block);
        self.builder.seal_block(lent_block);
        self.builder.def_var(temp_var, boxed);
        let one = self.builder.iconst(types::I64, 1);
        self.builder.def_var(lent, one);
        self.builder.def_var(slot_var, field_slot);
        self.builder.jump(join_block, &[]);

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let caller_owned = self.layout_scratch.clone();
        self.lend_on_runtime_path(place, temp, mutable)?;
        self.release_temporary_owned_since(&caller_owned);
        let zero = self.builder.iconst(types::I64, 0);
        self.builder.def_var(lent, zero);
        self.builder.def_var(slot_var, zero);
        self.builder.jump(join_block, &[]);
        self.layout_scratch = caller_owned;

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        self.field_lends.insert(
            temp.to_string(),
            FieldLend {
                lent,
                slot: slot_var,
            },
        );
        Ok(true)
    }

    /// Lowers MIR `EndLend` of a field lend [`Self::lend_class_field`]
    /// lowered. A box lent as it is stays in its slot when the slot still
    /// holds it and nothing else does; otherwise the runtime puts the
    /// temporary's box back. A field taken out is stored back as before.
    pub(super) fn end_class_field_lend(
        &mut self,
        place: &str,
        temp: &str,
        mutable: bool,
    ) -> std::result::Result<bool, String> {
        let Some(lend) = self.field_lends.remove(temp) else {
            return Ok(false);
        };
        let ownership = ownership_layout();
        let temp_var = self.local_vars(temp)?[0];
        let lent_block = self.builder.create_block();
        let restore_block = self.builder.create_block();
        let slow_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        let lent = self.builder.use_var(lend.lent);
        // The field's box was lent as it is unless the instance is out of
        // its layout, and it comes back as it went unless the operation
        // replaced it.
        self.builder.set_cold_block(slow_block);
        self.builder.set_cold_block(restore_block);
        self.builder.brif(lent, lent_block, &[], slow_block, &[]);

        self.builder.switch_to_block(lent_block);
        self.builder.seal_block(lent_block);
        let flags = MemFlags::trusted();
        let boxed = self.builder.use_var(temp_var);
        let field_slot = self.builder.use_var(lend.slot);
        // A lend that only read the list left the box as it went.
        let unchanged = if self.read_only_field_lends.contains(temp) {
            self.builder.iconst(types::I8, 1)
        } else {
            let fields = MemFlags::trusted_in(AliasClass::ClassFields);
            let held = self.builder.load(types::I64, fields, field_slot, 0);
            let kept = self.builder.icmp(IntCC::Equal, held, boxed);
            let count = self
                .builder
                .uload32(flags, boxed, ownership.ref_count_offset);
            let alone = self.builder.icmp_imm(IntCC::Equal, count, 1);
            let mut unchanged = self.builder.band(kept, alone);
            if let Some(snapshot) = self.field_snapshot(place) {
                // The loop's copy only reads the list, which leaves the box
                // in its field with the one holder the loop's entry found.
                unchanged = self.holds_in_copy(snapshot, unchanged);
            }
            unchanged
        };
        // The temporary never owned the box.
        let zero = self.builder.iconst(types::I64, 0);
        self.builder.def_var(temp_var, zero);
        self.builder
            .brif(unchanged, join_block, &[], restore_block, &[]);

        self.builder.switch_to_block(restore_block);
        self.builder.seal_block(restore_block);
        self.builder.call(
            self.runtime[RuntimeFn::InstanceRestoreField],
            &[field_slot, boxed],
        );
        self.builder.jump(join_block, &[]);

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let caller_owned = self.layout_scratch.clone();
        self.end_lend_on_runtime_path(place, temp, mutable)?;
        self.release_temporary_owned_since(&caller_owned);
        self.builder.jump(join_block, &[]);
        self.layout_scratch = caller_owned;

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        Ok(true)
    }

    /// The layout of a copy-class record's class and the scalars of the
    /// whole record in its block, so a box of the record can hold the
    /// record's bytes. `None` for a record of any other type, or of a class
    /// generated code does not keep in place.
    pub(super) fn record_class_leaves(
        &mut self,
        ty: &DirectType,
    ) -> std::result::Result<Option<(ClassRecord, Vec<PlainLeaf>)>, String> {
        let DirectType::PlainClass(class) = ty else {
            return Ok(None);
        };
        // A boxed tuple holds its values one by one, not a block.
        if class.is_tuple() {
            return Ok(None);
        }
        let Some(record) = self
            .plain_records
            .class_record(&class.ty(), self.builder.module())?
        else {
            return Ok(None);
        };
        Ok(match record.slot(&[], ty) {
            Some(ClassSlot {
                kind: SlotKind::Leaves(leaves),
                ..
            }) => Some((record, leaves)),
            _ => None,
        })
    }

    /// Builds an instance of `class_name` in its layout: one call makes the
    /// block, then each scalar or plain-record field is stored at its
    /// offset and each box is put into its slot. An initializer's object,
    /// which names no field, starts as an empty block. `None` when the class
    /// is not kept in place or any other literal does not name every field
    /// once.
    pub(super) fn construct_class_in_place(
        &mut self,
        class_name: &str,
        fields: &[crate::mir::MirFieldInit],
        target_ty: &Type,
        class: &MirClass,
    ) -> std::result::Result<Option<ValueRef>, String> {
        let Type::Named(name, args) = target_ty else {
            return Ok(None);
        };
        if name != class_name || args.len() != class.type_params.len() {
            return Ok(None);
        }
        let substitutions = class
            .type_params
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect::<HashMap<_, _>>();
        // An initializer's object starts with no field, and MIR validation
        // proves that nothing reads one before it is assigned, so the block
        // starts with every scalar zero and every box null.
        let named_once = class.fields.iter().all(|field| {
            fields.iter().filter(|init| init.name == field.name).count()
                == usize::from(!fields.is_empty())
        });
        if !named_once || fields.len() > class.fields.len() {
            return Ok(None);
        }
        let Some(record) = self
            .plain_records
            .class_record(target_ty, self.builder.module())?
        else {
            return Ok(None);
        };
        let mut slots = Vec::with_capacity(fields.len());
        for field in fields {
            let field_ty = class
                .fields
                .iter()
                .find(|candidate| candidate.name == field.name)
                .map(|candidate| substitute_type(&candidate.ty, &substitutions))
                .expect("every field is named");
            let field_ty = ensure_direct_type(
                &field_ty,
                &self.classes,
                &format!("field `{}` on class `{}`", field.name, class_name),
            )?;
            // An enum or union field lies in a box of its own, which the
            // literal puts into its slot as it would a box field.
            let slot = record.slot(&[field.name.as_str()], &field_ty).or_else(|| {
                record
                    .slot(&[field.name.as_str()], &DirectType::Opaque(Type::Unit))
                    .filter(|slot| matches!(slot.kind, SlotKind::Handle))
            });
            slots.push((field, field_ty, slot));
        }
        let cell = self.builder.import_data(record.cell);
        let cell = self.builder.symbol_value(types::I64, cell);
        let handles = slots
            .iter()
            .filter(
                |(_, _, slot)| matches!(slot, Some(slot) if !matches!(slot.kind, SlotKind::Leaves(_))),
            )
            .count();
        if handles > 0 && slots.iter().all(|(_, _, slot)| slot.is_some()) {
            return self
                .construct_class_with_boxes(cell, slots, handles, target_ty)
                .map(Some);
        }
        let init = self
            .builder
            .call(self.runtime[RuntimeFn::InstanceNewTyped], &[cell]);
        let current = self.owned_opaque_result(init.results, target_ty.clone());
        let object = current.values[0];
        // A new instance is confined and keeps its fields in place.
        let block = self.class_block(object);
        for (field, field_ty, slot) in slots {
            let loaded = self.load_operand_for_target(&field.value, &field_ty)?;
            let loaded = self.coerce_value(loaded, &field_ty)?;
            match slot.map(|slot| (slot.offset, slot.kind)) {
                Some((_, SlotKind::Leaves(leaves))) => {
                    for (leaf, word) in leaves.iter().zip(&loaded.values) {
                        self.store_leaf(*leaf, *word, block);
                    }
                }
                Some((offset, SlotKind::Handle)) => {
                    let boxed = self.ensure_opaque(loaded)?;
                    let boxed = self.transfer_owned_opaque_value(&boxed);
                    let field_slot = self.builder.iadd_imm(block, i64::from(offset));
                    self.builder.call(
                        self.runtime[RuntimeFn::InstancePutField],
                        &[field_slot, boxed],
                    );
                }
                Some((offset, SlotKind::Optional { none })) => {
                    let value = self.owned_union_words(loaded);
                    let member = self.optional_member_box(&value.values, none);
                    let field_slot = self.builder.iadd_imm(block, i64::from(offset));
                    self.builder.call(
                        self.runtime[RuntimeFn::InstancePutOptional],
                        &[field_slot, member],
                    );
                }
                None => {
                    let boxed = self.ensure_opaque(loaded)?;
                    let boxed = self.transfer_owned_opaque_value(&boxed);
                    self.emit_set_field_owned(object, &field.name, boxed)?;
                }
            }
        }
        Ok(Some(current))
    }

    /// As `construct_class_in_place`, for a literal whose every field has a
    /// slot in the layout in `cell` and `handles` of them lie in boxes of
    /// their own: the fields are read first, and one call makes the block
    /// and puts each box into its slot, given as pairs of the slot's offset
    /// and the box (see `aura_direct_instance_new_typed_boxes`). Then each
    /// scalar field is stored at its offset.
    fn construct_class_with_boxes(
        &mut self,
        cell: Val,
        slots: Vec<(&crate::mir::MirFieldInit, DirectType, Option<ClassSlot>)>,
        handles: usize,
        target_ty: &Type,
    ) -> std::result::Result<ValueRef, String> {
        let pairs = self
            .builder
            .create_sized_stack_slot((16 * handles) as u32, 3);
        let mut leaves = Vec::new();
        let mut position = 0;
        for (field, field_ty, slot) in slots {
            let slot = slot.expect("every field has a slot");
            // An empty list literal deferred for this field is made in the
            // call, from the words its tag call would take: the tag cell
            // and the tag's bytes, at an offset marked as an empty list's.
            let deferred = match &field.value {
                Operand::MovePlace(temp) => self
                    .deferred_empty_lists
                    .get(temp)
                    .filter(|(list_type, _)| DirectType::Opaque(list_type.clone()) == field_ty)
                    .map(|(list_type, _)| (temp.clone(), list_type.clone())),
                _ => None,
            };
            if let (Some((temp, list_type)), SlotKind::Handle) = (deferred, &slot.kind) {
                self.deferred_empty_lists.remove(&temp);
                let encoded = crate::native_runtime::canonical_runtime_type_name(&list_type);
                let (type_ptr, type_len) = self.string_constant(encoded.as_bytes())?;
                let tag_cell = self.tag_cell(&encoded)?;
                let words = self.builder.create_sized_stack_slot(24, 3);
                let spec = self.builder.stack_addr(types::I64, words, 0);
                for (index, word) in [tag_cell, type_ptr, type_len].into_iter().enumerate() {
                    self.builder
                        .store(MemFlags::trusted(), word, spec, (8 * index) as i32);
                }
                let offset = self.builder.iconst(
                    types::I64,
                    (i64::from(slot.offset) as u64 | EMPTY_LIST_FIELD) as i64,
                );
                let address = self.builder.stack_addr(types::I64, pairs, 16 * position);
                self.builder.store(MemFlags::trusted(), offset, address, 0);
                self.builder.store(MemFlags::trusted(), spec, address, 8);
                position += 1;
                continue;
            }
            let loaded = self.load_operand_for_target(&field.value, &field_ty)?;
            let loaded = self.coerce_value(loaded, &field_ty)?;
            match slot.kind {
                SlotKind::Leaves(slot_leaves) => leaves.push((slot_leaves, loaded)),
                kind => {
                    let boxed = if let SlotKind::Optional { none } = kind {
                        let value = self.owned_union_words(loaded);
                        self.optional_member_box(&value.values, none)
                    } else {
                        let boxed = self.ensure_opaque(loaded)?;
                        self.transfer_owned_opaque_value(&boxed)
                    };
                    let offset = self.builder.iconst(types::I64, i64::from(slot.offset));
                    let address = self.builder.stack_addr(types::I64, pairs, 16 * position);
                    self.builder.store(MemFlags::trusted(), offset, address, 0);
                    self.builder.store(MemFlags::trusted(), boxed, address, 8);
                    position += 1;
                }
            }
        }
        let address = self.builder.stack_addr(types::I64, pairs, 0);
        let count = self.builder.iconst(types::I64, handles as i64);
        let init = self.builder.call(
            self.runtime[RuntimeFn::InstanceNewTypedBoxes],
            &[cell, address, count],
        );
        let current = self.owned_opaque_result(init.results, target_ty.clone());
        // A new instance is confined and keeps its fields in place.
        let block = self.class_block(current.values[0]);
        for (slot_leaves, loaded) in leaves {
            for (leaf, word) in slot_leaves.iter().zip(&loaded.values) {
                self.store_leaf(*leaf, *word, block);
            }
        }
        Ok(current)
    }

    /// A new `i64` variable.
    pub(super) fn declare_word_var(&mut self) -> Var {
        let variable = Var(self.next_variable_index as u32);
        self.next_variable_index += 1;
        self.builder.declare_var(variable, types::I64);
        variable
    }
}

/// The class locals of `function` whose every value this function builds
/// in place and reaches only through field places, so each keeps its
/// layout's access code and stays confined to this thread for as long as
/// the local holds it: a field read or write needs no check.
///
/// A local qualifies when each assignment of it moves in a temporary that
/// one `Construct` naming every field of its class built (or is that
/// `Construct`), the only other mention of the bare local is its `Release`,
/// and every other mention is a field place (`local.field`). Nothing then
/// passes, shares, sends, or lends the instance itself, which is what
/// changes an access code.
pub(super) fn confined_instances(
    function: &MirFunction,
    classes: &HashMap<String, MirClass>,
) -> HashSet<String> {
    use crate::mir::{Instruction, Operand, Rvalue};
    let constructs = |value: &Rvalue, ty: Option<&Type>| match value {
        Rvalue::Construct { class_name, fields } => {
            let Some(class) = classes.get(class_name) else {
                return false;
            };
            class.type_params.is_empty()
                && matches!(ty, Some(Type::Named(name, args)) if name == class_name && args.is_empty())
                && fields.len() == class.fields.len()
                && class
                    .fields
                    .iter()
                    .all(|field| fields.iter().filter(|init| init.name == field.name).count() == 1)
        }
        _ => false,
    };
    let types = function
        .local_types
        .iter()
        .map(|local| (local.name.as_str(), &local.ty))
        .collect::<HashMap<_, _>>();
    let mut candidates = function
        .local_types
        .iter()
        .filter(|local| {
            matches!(&local.ty, Type::Named(name, args)
                if args.is_empty() && classes.contains_key(name))
        })
        .map(|local| local.name.clone())
        .collect::<HashSet<_>>();
    candidates.remove("self");
    for param in &function.params {
        candidates.remove(&param.name);
    }
    if candidates.is_empty() {
        return candidates;
    }
    // Every string each instruction and terminator mentions.
    fn strings<'v>(value: &'v serde_json::Value, out: &mut Vec<&'v str>) {
        match value {
            serde_json::Value::String(text) => out.push(text),
            serde_json::Value::Array(items) => items.iter().for_each(|item| strings(item, out)),
            serde_json::Value::Object(map) => map.values().for_each(|item| strings(item, out)),
            _ => {}
        }
    }
    let mut bare = HashMap::<String, usize>::new();
    let mut allowed = HashMap::<String, usize>::new();
    let mut built = HashMap::<String, usize>::new();
    let mut moved_in = Vec::new();
    let mut assigned = HashSet::new();
    let count = |value: serde_json::Value, bare: &mut HashMap<String, usize>| {
        let mut found = Vec::new();
        strings(&value, &mut found);
        for text in found {
            let root = text.split(['.', '[']).next().unwrap_or(text);
            if text == root {
                *bare.entry(root.to_string()).or_default() += 1;
            }
        }
    };
    for block in &function.blocks {
        for instruction in &block.instructions {
            if let Instruction::Assign { target, value } = instruction {
                if constructs(value, types.get(target.as_str()).copied()) {
                    *built.entry(target.clone()).or_default() += 1;
                }
            }
            match instruction {
                Instruction::Assign { target, value } if candidates.contains(target) => {
                    assigned.insert(target.clone());
                    *allowed.entry(target.clone()).or_default() += 1;
                    match value {
                        Rvalue::Use(Operand::MovePlace(temp)) => {
                            moved_in.push((target.clone(), temp.clone()));
                        }
                        _ if constructs(value, types.get(target.as_str()).copied()) => {}
                        _ => {
                            candidates.remove(target);
                        }
                    }
                }
                Instruction::Release { place } => {
                    *allowed.entry(place.clone()).or_default() += 1;
                }
                _ => {}
            }
            let Ok(value) = serde_json::to_value(instruction) else {
                return HashSet::new();
            };
            count(value, &mut bare);
        }
        let Ok(value) = serde_json::to_value(&block.terminator) else {
            return HashSet::new();
        };
        count(value, &mut bare);
    }
    // The moved temporary is built once and mentioned only by its build
    // and the move.
    for (local, temp) in moved_in {
        if built.get(&temp) != Some(&1) || bare.get(&temp) != Some(&2) {
            candidates.remove(&local);
        }
    }
    candidates.retain(|local| {
        assigned.contains(local) && bare.get(local).copied().unwrap_or(0) == allowed[local]
    });
    candidates
}
