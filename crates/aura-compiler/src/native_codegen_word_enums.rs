//! Enums of numbers, kept as plain records.
//!
//! An enum whose payloads are all numbers, booleans, copy records of them, or
//! other such enums owns nothing, so it needs no box. It lives in generated
//! code as a tag and a few payload words: a local holds the words, a call
//! takes and returns them in registers, and a list or an object keeps the
//! value's bytes in place, all by the paths plain classes use (see
//! `native_codegen_plain.rs`).
//!
//! The words come from the enum's typed layout, where the payloads of
//! different variants share the bytes after the tag. Bytes that every variant
//! reads as the same scalar are a word of that scalar. Bytes that two variants
//! read differently, such as an `int64` in one and the tag of another enum in
//! the other, are one word of raw bits, and a payload is cut out of it. The
//! words of the variants a value does not hold are zero, so two equal values
//! have equal words.
//!
//! Where the runtime needs a value, such as a dict key or `print`, the words
//! are boxed as the variant they are.
//!
//! [`register`] finds the enums a module can keep this way and gives
//! [`direct_type`] a record for each. Any other enum stays a box.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use aura_core::layout::{LayoutBuilder, LayoutEnv, LayoutId, LayoutKind, LayoutTable};

use super::plain::PlainLeaf;
use super::*;
use crate::mir::{MirClassField, MirMatchArm};

/// The field that holds the variant's index.
const TAG: &str = "tag";

/// What the name of an enum's record starts with among the classes. No class
/// has a space in its name.
const RECORD_PREFIX: &str = "enum ";

/// The most types a module is searched for enums, and the longest text of
/// one. A generic type may hold itself made with a type that grows without
/// end.
const MAX_TYPES: usize = 100_000;
const MAX_TYPE_TEXT: usize = 1_000;

/// The most bytes an enum kept in words takes.
const MAX_BYTES: u64 = 64;

/// One word after the tag, or the tag itself.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Word {
    offset: u64,
    kind: ScalarKind,
    /// Whether the word is raw bits that variants read differently.
    raw: bool,
}

/// How an enum's layout is read as words.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct EnumWords {
    /// The tag, then the payload words by offset.
    words: Vec<Word>,
    /// Each variant's name and, for each of its payloads, the scalars the
    /// payload is made of.
    variants: Vec<(String, Vec<Vec<PlainLeaf>>)>,
}

pub(super) fn unsigned_of(bytes: u64) -> ScalarKind {
    match bytes {
        1 => ScalarKind::Uint8,
        2 => ScalarKind::Uint16,
        4 => ScalarKind::Uint32,
        _ => ScalarKind::Uint64,
    }
}

impl EnumWords {
    /// The words of the enum laid out as `id`, or `None` for a layout that
    /// holds anything but numbers and booleans.
    pub(super) fn of(table: &LayoutTable, id: LayoutId) -> Option<Self> {
        let LayoutKind::Tagged {
            enum_name: Some(_),
            tag_width,
            variants,
            ..
        } = &table.get(id).kind
        else {
            return None;
        };
        let variants = variants
            .iter()
            .map(|variant| {
                let payloads = variant
                    .fields
                    .iter()
                    .map(|field| {
                        let mut leaves = Vec::new();
                        scalars(table, field.layout, field.offset, &mut leaves).then_some(leaves)
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some((variant.name.clone(), payloads))
            })
            .collect::<Option<Vec<_>>>()?;
        // The scalars by where they start, the widest first. One that starts
        // inside another lies inside it, since each is aligned to its size.
        let mut leaves = variants
            .iter()
            .flat_map(|(_, payloads)| payloads.iter().flatten())
            .filter(|leaf| leaf.kind != ScalarKind::Unit)
            .map(|leaf| (leaf.offset as u64, plain::leaf_bytes(leaf.kind), leaf.kind))
            .collect::<Vec<_>>();
        leaves.sort_by_key(|(offset, bytes, _)| (*offset, std::cmp::Reverse(*bytes)));
        let mut words = vec![Word {
            offset: 0,
            kind: unsigned_of(u64::from(*tag_width)),
            raw: false,
        }];
        let mut end = 0;
        for (offset, bytes, kind) in leaves {
            if offset < end {
                let word = words.last_mut().expect("a word was pushed");
                if (offset, kind) != (word.offset, word.kind) {
                    word.raw = true;
                    word.kind = unsigned_of(end - word.offset);
                }
                continue;
            }
            end = offset + bytes;
            words.push(Word {
                offset,
                kind,
                raw: false,
            });
        }
        Some(Self { words, variants })
    }

    /// One leaf per word, for a value at `base`.
    pub(super) fn leaves(&self, base: u64) -> Option<Vec<PlainLeaf>> {
        self.words
            .iter()
            .map(|word| {
                Some(PlainLeaf {
                    offset: i32::try_from(base + word.offset).ok()?,
                    kind: word.kind,
                    bits: false,
                })
            })
            .collect()
    }

    /// The index of variant `name` and its payloads.
    fn variant(&self, name: &str) -> Option<(usize, &[Vec<PlainLeaf>])> {
        let index = self.variants.iter().position(|(held, _)| held == name)?;
        Some((index, &self.variants[index].1))
    }

    /// The word that holds `leaf`, and how far into its bits the leaf starts.
    fn word_of(&self, leaf: PlainLeaf) -> Option<(usize, u64)> {
        let offset = leaf.offset as u64;
        let index = self
            .words
            .iter()
            .rposition(|word| word.offset <= offset)
            .filter(|index| *index > 0)?;
        Some((index, 8 * (offset - self.words[index].offset)))
    }

    /// Whether a word of raw bits holds a float in some variant, so equal
    /// bits are not what makes two values equal.
    fn hides_float(&self) -> bool {
        self.variants
            .iter()
            .flat_map(|(_, payloads)| payloads.iter().flatten())
            .any(|leaf| {
                matches!(leaf.kind, ScalarKind::Float32 | ScalarKind::Float64)
                    && self
                        .word_of(*leaf)
                        .is_some_and(|(index, _)| self.words[index].raw)
            })
    }
}

/// Collects the scalars of a value laid out as `id` at `base`, one for each
/// word its direct type has.
pub(super) fn scalars(
    table: &LayoutTable,
    id: LayoutId,
    base: u64,
    leaves: &mut Vec<PlainLeaf>,
) -> bool {
    let Ok(offset) = i32::try_from(base) else {
        return false;
    };
    match &table.get(id).kind {
        LayoutKind::Unit => {
            leaves.push(PlainLeaf {
                offset,
                kind: ScalarKind::Unit,
                bits: false,
            });
            true
        }
        LayoutKind::Scalar(scalar) => match ScalarKind::of_name(scalar.name()) {
            Some(kind) => {
                leaves.push(PlainLeaf {
                    offset,
                    kind,
                    bits: false,
                });
                true
            }
            None => false,
        },
        LayoutKind::Struct { fields, .. } => fields
            .iter()
            .all(|field| scalars(table, field.layout, base + field.offset, leaves)),
        LayoutKind::Tagged { .. } => {
            let Some(words) = EnumWords::of(table, id).and_then(|words| words.leaves(base)) else {
                return false;
            };
            leaves.extend(words);
            true
        }
        _ => false,
    }
}

/// The layout and words of the enum type `ty`, when it is kept in words.
pub(super) fn enum_words(env: &LayoutEnv, ty: &Type) -> Option<EnumWords> {
    let mut builder = LayoutBuilder::new(env);
    let id = builder.layout(ty).ok()?;
    let table = builder.into_table();
    let layout = table.get(id);
    if layout.align > 8 || layout.size > MAX_BYTES || table.needs_drop(id) {
        return None;
    }
    EnumWords::of(&table, id)
}

/// The name of the record of the enum type `ty` among the classes.
fn record_name(ty: &Type) -> String {
    format!("{RECORD_PREFIX}{ty}")
}

/// Whether generated code may keep a value of the enum `name` in words. The
/// runtime builds and reads the others itself.
fn may_be_words(name: &str) -> bool {
    enums::program_defines(name) || matches!(name, "iter.Step" | "Lookup")
}

/// Every enum type of `module` with its type arguments, in the order of its
/// text.
fn enum_types(module: &MirModule) -> BTreeMap<String, Type> {
    fn visit(
        ty: &Type,
        enums: &HashMap<&str, &crate::mir::MirEnum>,
        classes: &HashMap<&str, &MirClass>,
        seen: &mut HashSet<String>,
        found: &mut BTreeMap<String, Type>,
    ) {
        if seen.len() > MAX_TYPES || aura_core::layout::names_type_param(ty) {
            return;
        }
        let text = ty.to_string();
        if text.len() > MAX_TYPE_TEXT || !seen.insert(text) {
            return;
        }
        let mut next = |ty: &Type| visit(ty, enums, classes, seen, found);
        match ty {
            Type::Tuple(elements) => elements.iter().for_each(next),
            Type::Union(union) => union.members.iter().for_each(next),
            Type::Function {
                params,
                return_type,
            } => {
                params.iter().for_each(|param| next(&param.ty));
                next(return_type);
            }
            Type::Closure {
                params,
                return_type,
                ..
            } => {
                params.iter().for_each(|param| next(&param.ty));
                next(return_type);
            }
            Type::Callable(callable) => {
                callable.params.iter().for_each(|param| next(&param.ty));
                next(&callable.return_type);
            }
            Type::Named(name, args) => {
                args.iter().for_each(&mut next);
                let bound = |params: &[String]| {
                    params
                        .iter()
                        .cloned()
                        .zip(args.iter().cloned())
                        .collect::<HashMap<_, _>>()
                };
                if let Some(declared) = enums.get(name.as_str()) {
                    let bound = bound(&declared.type_params);
                    for payload in declared.variants.iter().flat_map(|v| &v.payloads) {
                        next(&substitute_type(payload, &bound));
                    }
                    if declared.type_params.len() == args.len() && may_be_words(name) {
                        found.insert(ty.to_string(), ty.clone());
                    }
                } else if let Some(class) = classes.get(name.as_str()) {
                    let bound = bound(&class.type_params);
                    for field in &class.fields {
                        next(&substitute_type(&field.ty, &bound));
                    }
                }
            }
            _ => {}
        }
    }
    let enums = module
        .enums
        .iter()
        .map(|declared| (declared.name.as_str(), declared))
        .collect::<HashMap<_, _>>();
    let classes = module
        .classes
        .iter()
        .map(|class| (class.name.as_str(), class))
        .collect::<HashMap<_, _>>();
    let mut seen = HashSet::new();
    let mut found = BTreeMap::new();
    let mut note = |ty: &Type| visit(ty, &enums, &classes, &mut seen, &mut found);
    for class in module
        .classes
        .iter()
        .filter(|class| class.type_params.is_empty())
    {
        class.fields.iter().for_each(|field| note(&field.ty));
    }
    for constant in &module.constants {
        note(&constant.ty);
    }
    for function in module.functions.iter().chain(module.top_level.as_ref()) {
        function.params.iter().for_each(|param| note(&param.ty));
        function
            .local_types
            .iter()
            .for_each(|local| note(&local.ty));
        note(&function.return_type);
    }
    found
}

/// The payload types of each variant of the enum type `ty`.
fn payload_types(ty: &Type, declared: &crate::mir::MirEnum) -> Vec<(String, Vec<Type>)> {
    let args = match ty {
        Type::Named(_, args) => args.clone(),
        _ => Vec::new(),
    };
    let bound = declared
        .type_params
        .iter()
        .cloned()
        .zip(args)
        .collect::<HashMap<_, _>>();
    declared
        .variants
        .iter()
        .map(|variant| {
            let payloads = variant.payloads.iter();
            (
                variant.name.clone(),
                payloads.map(|ty| substitute_type(ty, &bound)).collect(),
            )
        })
        .collect()
}

/// Adds to `classes` a record for each enum type of `module` that generated
/// code keeps in words, for [`direct_type`] to find.
pub(super) fn register(module: &MirModule, classes: &mut HashMap<String, MirClass>) {
    if module.enums.is_empty() || crate::freestanding_mode::freestanding_check_target().is_some() {
        return;
    }
    let env = crate::mir::layout::layout_env(module);
    let enums = module
        .enums
        .iter()
        .map(|declared| (declared.name.as_str(), declared))
        .collect::<HashMap<_, _>>();
    let mut found = BTreeMap::new();
    for (name, ty) in enum_types(module) {
        let Type::Named(base, _) = &ty else {
            continue;
        };
        if let Some(words) = enum_words(&env, &ty) {
            let payloads = payload_types(&ty, enums[base.as_str()]);
            found.insert(name, (ty, payloads, words));
        }
    }
    if found.is_empty() {
        return;
    }
    // A view of a payload names the payload's place in the variant's box.
    let viewed = viewed_variants(module);
    found.retain(|_, (_, payloads, _)| !payloads.iter().any(|(name, _)| viewed.contains(name)));
    // An enum that holds one that stays in a box stays in a box too, as does
    // one whose payload lives in generated code as other words than its
    // layout's.
    loop {
        for (ty, _, words) in found.values() {
            classes.insert(record_name(ty), record_class(words));
        }
        let kept = found
            .iter()
            .filter(|(_, (_, payloads, words))| {
                let laid = words.variants.iter().flat_map(|(_, leaves)| leaves);
                let types = payloads.iter().flat_map(|(_, types)| types);
                types.zip(laid).all(|(ty, leaves)| {
                    let kinds = leaves.iter().map(|leaf| leaf.kind).collect::<Vec<_>>();
                    copies(ty, classes, &mut HashSet::new())
                        && direct_type(ty, classes).and_then(|ty| leaf_kinds(&ty)) == Some(kinds)
                })
            })
            .map(|(name, _)| name.clone())
            .collect::<HashSet<_>>();
        if kept.len() == found.len() {
            return;
        }
        found.retain(|name, (ty, ..)| {
            let keep = kept.contains(name);
            if !keep {
                classes.remove(&record_name(ty));
            }
            keep
        });
    }
}

/// Whether `ty` is a scalar, or a copy class or an enum in words of such
/// types.
fn copies(ty: &Type, classes: &HashMap<String, MirClass>, seen: &mut HashSet<String>) -> bool {
    match ty {
        Type::Unit => true,
        Type::Tuple(elements) => elements.iter().all(|ty| copies(ty, classes, seen)),
        ty if classes.contains_key(&record_name(ty)) => true,
        Type::Named(name, args) if args.is_empty() => {
            if ScalarKind::of_name(name).is_some() {
                return true;
            }
            classes.get(name).is_some_and(|class| {
                class.copy
                    && class.c_layout.is_none()
                    && (!seen.insert(name.clone())
                        || class
                            .fields
                            .iter()
                            .all(|field| copies(&field.ty, classes, seen)))
            })
        }
        _ => false,
    }
}

/// The scalar each word of a `ty` value holds.
fn leaf_kinds(ty: &DirectType) -> Option<Vec<ScalarKind>> {
    match ty {
        DirectType::Scalar(kind) => Some(vec![*kind]),
        DirectType::PlainClass(class) => {
            let mut kinds = Vec::new();
            for field in &class.fields {
                kinds.extend(leaf_kinds(&field.ty)?);
            }
            Some(kinds)
        }
        _ => None,
    }
}

/// The class whose fields are `words`.
fn record_class(words: &EnumWords) -> MirClass {
    MirClass {
        c_layout: None,
        name: String::new(),
        type_params: Vec::new(),
        fields: words
            .words
            .iter()
            .enumerate()
            .map(|(index, word)| MirClassField {
                name: match index {
                    0 => TAG.to_string(),
                    _ => format!("word {index}"),
                },
                ty: Type::named(word.kind.type_name()),
            })
            .collect(),
        methods: Vec::new(),
        copy: true,
    }
}

/// The names of the variants whose payload some place in `module` names.
fn viewed_variants(module: &MirModule) -> HashSet<String> {
    let mut names = HashSet::new();
    let mut note = |place: &str| {
        for segment in place.split('.') {
            if let Some((variant, _)) = crate::mir::enum_payload_projection(segment) {
                names.insert(variant.to_string());
            }
        }
    };
    for function in module.functions.iter().chain(module.top_level.as_ref()) {
        for block in &function.blocks {
            for instruction in &block.instructions {
                let mut places = Vec::new();
                crate::mir::instruction_place_mentions(instruction, &mut places);
                if let Instruction::BeginElementLoan { projection, .. }
                | Instruction::ReborrowElement { projection, .. } = instruction
                {
                    places.push(projection);
                }
                if let Instruction::Assign { target, .. } = instruction {
                    places.push(target);
                }
                places.into_iter().for_each(&mut note);
            }
            crate::mir::terminator_place_mentions(&block.terminator)
                .into_iter()
                .for_each(&mut note);
        }
    }
    names
}

/// The record that holds a value of the enum type `ty`, when it is kept in
/// words.
pub(super) fn direct_enum(ty: &Type, classes: &HashMap<String, MirClass>) -> Option<DirectType> {
    let Type::Named(name, args) = ty else {
        return None;
    };
    let class = record(ty, classes)?;
    Some(DirectType::PlainClass(PlainClassType {
        c_layout: None,
        class_name: name.to_string(),
        is_enum: true,
        args: args.clone(),
        fields: class
            .fields
            .iter()
            .map(|field| {
                let kind = match &field.ty {
                    Type::Named(name, _) => ScalarKind::of_name(name),
                    _ => None,
                };
                PlainClassField {
                    name: field.name.clone(),
                    ty: DirectType::Scalar(kind.expect("an enum's word is a scalar")),
                }
            })
            .collect(),
    }))
}

/// The class whose fields are the words of the enum type `ty`, when it is kept
/// in words.
pub(super) fn record<'c>(
    ty: &Type,
    classes: &'c HashMap<String, MirClass>,
) -> Option<&'c MirClass> {
    classes.get(&record_name(ty))
}

/// The names of the enums of `module` kept in words.
pub(super) fn names(module: &MirModule) -> HashSet<String> {
    let mut classes = module
        .classes
        .iter()
        .map(|class| (class.name.clone(), class.clone()))
        .collect::<HashMap<_, _>>();
    register(module, &mut classes);
    classes
        .keys()
        .filter_map(|name| name.strip_prefix(RECORD_PREFIX))
        .map(str::to_string)
        .collect()
}

/// Boxes the words of an enum, or of an instance of a generic class, in a
/// thunk.
pub(super) fn box_thunk_record(
    codegen: &mut NativeCodegen<'_>,
    builder: &mut dyn FunctionBackend,
    values: &[Val],
    class: &PlainClassType,
) -> std::result::Result<Val, String> {
    let record = codegen
        .plain_records
        .thunk_record(class, builder.module())?;
    let slot = builder.create_sized_stack_slot(record.stride() as u32, 3);
    let address = builder.stack_addr(types::I64, slot, 0);
    plain::store_leaves(builder, record.leaves(), values, address);
    let (cell, function) = match codegen
        .plain_records
        .boxed_enum_record(class, builder.module())?
    {
        Some(variant) => (variant.cell(), RuntimeFn::BoxEnum),
        None => (record.cell(), RuntimeFn::BoxPlain),
    };
    let cell = builder.import_data(cell);
    let cell = builder.symbol_value(types::I64, cell);
    let function = builder.import_function(codegen.runtime[function]);
    Ok(builder.call(function, &[address, cell]).results[0])
}

/// The words of the enum or the instance a thunk's box `raw` holds.
pub(super) fn unbox_thunk_record(
    codegen: &mut NativeCodegen<'_>,
    builder: &mut dyn FunctionBackend,
    raw: Val,
    class: &PlainClassType,
) -> std::result::Result<Vec<Val>, String> {
    let record = codegen
        .plain_records
        .thunk_record(class, builder.module())?;
    let slot = builder.create_sized_stack_slot(record.stride() as u32, 3);
    let address = builder.stack_addr(types::I64, slot, 0);
    let cell = builder.import_data(record.cell());
    let cell = builder.symbol_value(types::I64, cell);
    let variant = codegen
        .plain_records
        .boxed_enum_record(class, builder.module())?;
    if let Some(variant) = variant {
        let variant = builder.import_data(variant.cell());
        let variant = builder.symbol_value(types::I64, variant);
        let unbox = builder.import_function(codegen.runtime[RuntimeFn::UnboxEnum]);
        builder.call(unbox, &[raw, address, cell, variant]);
    } else {
        let unbox = builder.import_function(codegen.runtime[RuntimeFn::UnboxPlain]);
        builder.call(unbox, &[raw, address, cell]);
    }
    Ok(record
        .leaves()
        .iter()
        .map(|leaf| plain::load_scalar(builder, *leaf, address, MemFlags::trusted()))
        .collect())
}

impl DirectType {
    /// Whether this is an enum kept in words.
    pub(super) fn is_word_enum(&self) -> bool {
        matches!(self, DirectType::PlainClass(class) if class.is_enum)
    }
}

impl FunctionCompiler<'_> {
    fn enum_words_of(&self, ty: &DirectType) -> std::result::Result<Rc<EnumWords>, String> {
        let name = render_direct_type(ty);
        if let Some(words) = self.plain_records.enum_words.borrow().get(&name) {
            return Ok(words.clone());
        }
        let words = enum_words(&self.plain_records.env, &direct_type_to_type(ty))
            .map(Rc::new)
            .ok_or_else(|| format!("direct backend has no words for enum `{name}`"))?;
        self.plain_records
            .enum_words
            .borrow_mut()
            .insert(name, words.clone());
        Ok(words)
    }

    /// Branches from a `match` of `scrutinee`, an enum in words, to the arm of
    /// the variant it holds.
    pub(super) fn compile_word_enum_match(
        &mut self,
        block_label: &str,
        scrutinee: &ValueRef,
        arms: &[MirMatchArm],
        otherwise: &str,
    ) -> std::result::Result<(), String> {
        self.release_all_temporary_owned();
        for arm in arms {
            let label = self.compiled_block(&arm.label)?;
            if arm.wildcard {
                self.builder.jump(label, &[]);
                return Ok(());
            }
            let matched =
                self.word_enum_test(scrutinee, arm.variant_name.as_deref().unwrap_or_default())?;
            let next = self.builder.create_block();
            self.builder.brif(matched, label, &[], next, &[]);
            self.builder.switch_to_block(next);
            self.builder.seal_block(next);
        }
        if self.closed_matches.contains(block_label) {
            self.builder.trap(TrapCode::User(2));
        } else {
            let otherwise = self.compiled_block(otherwise)?;
            self.builder.jump(otherwise, &[]);
        }
        Ok(())
    }

    /// Builds variant `variant_name` of the enum in words `ty`.
    pub(super) fn word_enum_variant(
        &mut self,
        ty: &DirectType,
        variant_name: &str,
        payloads: &[Operand],
    ) -> std::result::Result<ValueRef, String> {
        let mut values = Vec::with_capacity(payloads.len());
        for (payload, ty) in payloads
            .iter()
            .zip(self.word_payload_types(ty, variant_name)?)
        {
            values.push(self.load_operand_for_target(payload, &ty)?);
        }
        self.word_enum_from_values(ty, variant_name, values)
    }

    /// Builds variant `variant_name` of the enum in words `ty` around
    /// `payloads`.
    pub(super) fn word_enum_from_values(
        &mut self,
        ty: &DirectType,
        variant_name: &str,
        payloads: Vec<ValueRef>,
    ) -> std::result::Result<ValueRef, String> {
        let words = self.enum_words_of(ty)?;
        let (index, places) = words
            .variant(variant_name)
            .filter(|(_, places)| places.len() == payloads.len())
            .ok_or_else(|| format!("direct backend does not know variant `{variant_name}`"))?;
        let payload_types = self.word_payload_types(ty, variant_name)?;
        let mut values = vec![None; words.words.len()];
        values[0] = Some(self.builder.iconst(types::I64, index as i64));
        for ((payload, payload_ty), leaves) in payloads.into_iter().zip(&payload_types).zip(places)
        {
            let value = self.coerce_value(payload, payload_ty)?;
            for (leaf, word) in leaves.iter().zip(value.values) {
                let Some((at, shift)) = words
                    .word_of(*leaf)
                    .filter(|_| leaf.kind != ScalarKind::Unit)
                else {
                    continue;
                };
                if !words.words[at].raw {
                    values[at] = Some(word);
                    continue;
                }
                let mut bits = self.raw_bits(leaf.kind, word);
                if shift > 0 {
                    let shift = self.builder.iconst(types::I64, shift as i64);
                    bits = self.builder.ishl(bits, shift);
                }
                values[at] = Some(match values[at] {
                    Some(held) => self.builder.bor(held, bits),
                    None => bits,
                });
            }
        }
        let values = values
            .into_iter()
            .zip(&words.words)
            .map(|(value, word)| {
                value.unwrap_or_else(|| match word.kind {
                    ScalarKind::Float32 | ScalarKind::Float64 => self.builder.f64const(0.0),
                    _ => self.builder.iconst(types::I64, 0),
                })
            })
            .collect();
        Ok(ValueRef {
            values,
            ty: ty.clone(),
        })
    }

    /// The direct types of the payloads of variant `variant_name` of `ty`.
    fn word_payload_types(
        &self,
        ty: &DirectType,
        variant_name: &str,
    ) -> std::result::Result<Vec<DirectType>, String> {
        let ty = direct_type_to_type(ty);
        let declared = match &ty {
            Type::Named(name, _) => self.enums.get(name),
            _ => None,
        };
        declared
            .and_then(|declared| {
                payload_types(&ty, declared)
                    .into_iter()
                    .find(|(name, _)| name == variant_name)
            })
            .ok_or_else(|| {
                format!("direct backend does not know variant `{variant_name}` of `{ty}`")
            })?
            .1
            .iter()
            .map(|ty| ensure_direct_type(ty, &self.classes, "enum payload"))
            .collect()
    }

    /// The bytes of the scalar `word` as an unsigned number.
    fn raw_bits(&mut self, kind: ScalarKind, word: Val) -> Val {
        match kind {
            ScalarKind::Float64 => self.builder.bitcast(types::I64, word),
            ScalarKind::Float32 => {
                let narrow = self.builder.fdemote(types::F32, word);
                let bits = self.builder.bitcast(types::I32, narrow);
                self.builder.uextend(types::I64, bits)
            }
            _ => match plain::leaf_bytes(kind) {
                8 => word,
                bytes => self.builder.band_imm(word, (1i64 << (8 * bytes)) - 1),
            },
        }
    }

    /// The scalar of `kind` whose bytes start `shift` bits into `word`.
    fn scalar_from_bits(&mut self, kind: ScalarKind, word: Val, shift: u64) -> Val {
        let mut bits = word;
        if shift > 0 {
            let shift = self.builder.iconst(types::I64, shift as i64);
            bits = self.builder.ushr(bits, shift);
        }
        let bytes = plain::leaf_bytes(kind);
        match kind {
            ScalarKind::Float64 => self.builder.bitcast(types::F64, bits),
            ScalarKind::Float32 => {
                let bits = self.builder.ireduce(types::I32, bits);
                let narrow = self.builder.bitcast(types::F32, bits);
                self.builder.fpromote(types::F64, narrow)
            }
            ScalarKind::Int8 | ScalarKind::Int16 | ScalarKind::Int32 => {
                let spare = self.builder.iconst(types::I64, 64 - 8 * bytes as i64);
                let high = self.builder.ishl(bits, spare);
                self.builder.sshr(high, spare)
            }
            _ if bytes == 8 => bits,
            _ => self.builder.band_imm(bits, (1i64 << (8 * bytes)) - 1),
        }
    }

    /// Whether `scrutinee`, an enum in words, holds variant `variant_name`.
    pub(super) fn word_enum_test(
        &mut self,
        scrutinee: &ValueRef,
        variant_name: &str,
    ) -> std::result::Result<Val, String> {
        let index = self
            .enum_words_of(&scrutinee.ty)?
            .variant(variant_name)
            .map(|(index, _)| index)
            .ok_or_else(|| format!("direct backend does not know variant `{variant_name}`"))?;
        Ok(self
            .builder
            .icmp_imm(IntCC::Equal, scrutinee.values[0], index as i64))
    }

    /// Payload `index` of `scrutinee`, an enum in words that holds variant
    /// `variant_name`.
    pub(super) fn word_enum_payload(
        &mut self,
        scrutinee: &ValueRef,
        variant_name: &str,
        index: usize,
    ) -> std::result::Result<ValueRef, String> {
        let words = self.enum_words_of(&scrutinee.ty)?;
        let missing =
            || format!("direct backend does not know payload {index} of `{variant_name}`");
        let leaves = words
            .variant(variant_name)
            .and_then(|(_, places)| places.get(index))
            .ok_or_else(missing)?;
        let ty = self
            .word_payload_types(&scrutinee.ty, variant_name)?
            .into_iter()
            .nth(index)
            .ok_or_else(missing)?;
        let mut values = Vec::with_capacity(leaves.len());
        for leaf in leaves {
            let place = words
                .word_of(*leaf)
                .filter(|_| leaf.kind != ScalarKind::Unit);
            values.push(match place {
                None => self.builder.iconst(types::I64, 0),
                Some((at, _)) if !words.words[at].raw => scrutinee.values[at],
                Some((at, shift)) => self.scalar_from_bits(leaf.kind, scrutinee.values[at], shift),
            });
        }
        Ok(ValueRef { values, ty })
    }

    /// Whether two values of the enum in words `ty` are equal when their words
    /// are.
    pub(super) fn word_enum_compares_by_word(
        &self,
        ty: &DirectType,
    ) -> std::result::Result<bool, String> {
        Ok(!self.enum_words_of(ty)?.hides_float())
    }

    /// Whether two values of one enum in words are equal: they are the same
    /// variant, and each of its payloads is equal. A payload read as a
    /// variant the value is not has some word, which the tag then rules out.
    pub(super) fn word_enum_equal(
        &mut self,
        left: &ValueRef,
        right: &ValueRef,
        span: Option<Span>,
    ) -> std::result::Result<Val, String> {
        let words = self.enum_words_of(&left.ty)?;
        let same = self
            .builder
            .icmp(IntCC::Equal, left.values[0], right.values[0]);
        let mut equal = self.builder.uextend(types::I64, same);
        for (variant, payloads) in &words.variants {
            if payloads.is_empty() {
                continue;
            }
            let held = self.word_enum_test(left, variant)?;
            let mut alike = self.builder.iconst(types::I64, 1);
            for index in 0..payloads.len() {
                let left = self.word_enum_payload(left, variant, index)?;
                let right = self.word_enum_payload(right, variant, index)?;
                let one =
                    self.compile_binary(BinaryOp::Eq, left, right, span, ArithmeticTrap::None)?;
                alike = self.builder.band(alike, one.values[0]);
            }
            let one = self.builder.iconst(types::I64, 1);
            let alike = self.builder.select(held, alike, one);
            equal = self.builder.band(equal, alike);
        }
        Ok(equal)
    }
}

#[cfg(test)]
#[path = "native_codegen_word_enums_tests.rs"]
mod tests;
