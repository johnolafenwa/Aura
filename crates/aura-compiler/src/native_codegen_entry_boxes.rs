//! Holds the value of a dictionary entry for as long as a mutable loan of
//! it lives.
//!
//! `view mut row = table[a]` lends the entry under `a`, and each use of
//! `row` used to walk to the entry again, hash the key, take the value out
//! into a box and store it back. [`hold_entries`] rewrites such a loan so
//! the entry is found once: the loan begins, a `Lend` moves the value into
//! a local of its own, every use names that local, and the `EndLend` before
//! the loan's end moves the value back. Everything generated code does with
//! a dict, a list, a set or an object in a local, it now does with one in
//! an entry, and a loan of an entry inside it is a loan of the local's
//! entry, which is held the same way in turn.
//!
//! `table[k].points.append(x)` lends a field of the entry's value. Its loan
//! becomes one of the whole value, and its uses name the field.
//!
//! While the value is out, its entry holds nothing. Nothing else can name
//! the dict before the loan ends, but a failure in between leaves the loan
//! and runs `with` exits and drop hooks, which may read the dict. The
//! runtime keeps the entries whose values are out in a list and moves the
//! values back before any of them runs (see `aura_direct_entry_open`).
//!
//! Some loans stay as they are:
//!
//! - one whose uses all have a cheaper form on the entry itself: it only
//!   appends scalars, or only reads and writes scalar fields of an object
//!   (see `begin_native_entry_loan`);
//! - one that is returned or leads to one that is, stored whole, captured,
//!   or alive at a `try`, which leaves without an `EndLoan`;
//! - one in a generator's body, which can stop for good at any `yield`;
//! - a shared loan, unless its entry is a list of objects, whose elements
//!   each read of a copy would copy again, and nothing the function names
//!   while the loan lives may lead to the dict (see [`alone_in_scope`]): two
//!   shared loans may be of one entry, and a second name of the dict would
//!   find the entry empty.
//!
//! It runs on validated MIR: the emitter alone reads these lends.

use std::collections::{HashMap, HashSet};

use super::element_loans::{field_entry_loans, push_entry_loans};
use super::inline_lends::Program;
use super::nested_reads::{leaves_alone, names_of, only_reads, operation};
use super::try_loans::loans_at_tries;
use super::view_locals::returned_paths;
use super::*;
use crate::mir::{instruction_place_mentions, terminator_place_mentions, MirLocalType};

/// The start of the names of the locals [`hold_entries`] makes.
const LOCAL_PREFIX: &str = "%entry";

/// Whether `local` holds the value of an entry [`hold_entries`] lends.
pub(super) fn is_entry_local(local: &str) -> bool {
    local.starts_with(LOCAL_PREFIX)
}

/// The loans of `function` whose entries' values locals hold.
pub(super) fn held_entry_loans(function: &MirFunction) -> HashSet<String> {
    function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter_map(|instruction| match instruction {
            Instruction::Lend { place, temp, .. } if is_entry_local(temp) => Some(place.clone()),
            _ => None,
        })
        .collect()
}

pub(super) fn hold_entries(module: &mut MirModule) {
    if module.ownership != crate::mir::MirOwnership::Explicit {
        return;
    }
    let rewrites = {
        let program = Program::of(module);
        module
            .functions
            .iter()
            .chain(module.top_level.iter())
            .map(|function| rewrite(&program, function))
            .collect::<Vec<_>>()
    };
    for (function, rewrite) in module
        .functions
        .iter_mut()
        .chain(module.top_level.as_mut())
        .zip(rewrites)
    {
        if let Some(rewritten) = rewrite {
            *function = rewritten;
        }
    }
}

/// `function` with every loan it can hold held, or `None` when it has none.
fn rewrite(program: &Program<'_>, function: &MirFunction) -> Option<MirFunction> {
    let begins = |function: &MirFunction| {
        function
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .any(|instruction| matches!(instruction, Instruction::BeginElementLoan { .. }))
    };
    if !begins(function) || yields(function) {
        return None;
    }
    let mut current: Option<MirFunction> = None;
    let mut refused = HashSet::new();
    let mut made = 0;
    // Holding an entry turns the loans inside it into loans of a local's
    // entries, so each round looks again.
    loop {
        let function = current.as_ref().unwrap_or(function);
        let Some(entry) = next_entry(program, function, &refused) else {
            break;
        };
        let loan = entry.loan.clone();
        match hold(function, entry, &format!("{LOCAL_PREFIX}{made}")) {
            Some(held) => {
                made += 1;
                current = Some(held);
            }
            None => {
                refused.insert(loan);
            }
        }
    }
    let mut held = current?;
    read_in_place(&mut held);
    held.local_types
        .sort_by(|left, right| left.name.cmp(&right.name));
    Some(held)
}

/// Gives each operation that reads a held collection the local itself. A
/// read of the loan became a copy of the local, which counts a second holder
/// of the collection and hides from the emitter which list an element is of,
/// so `entries[i].expires` copied the whole object.
fn read_in_place(function: &mut MirFunction) {
    let mut mentions = HashMap::new();
    for block in &function.blocks {
        for name in block
            .instructions
            .iter()
            .flat_map(names_of)
            .chain(terminator_place_mentions(&block.terminator))
        {
            *mentions.entry(root(name).to_string()).or_insert(0) += 1;
        }
    }
    for block in &mut function.blocks {
        let instructions = &mut block.instructions;
        let mut index = 0;
        while index < instructions.len() {
            if let Some((read, copy, place)) = read_copy(&instructions[index..], &mentions) {
                let names = HashMap::from([(copy, place)]);
                rename_instruction(&mut instructions[index + read], &names);
                instructions.remove(index + read + 1);
                instructions.drain(index..index + 2);
            } else {
                index += 1;
            }
        }
    }
}

/// The copy of a held collection that `instructions` start with: where the
/// one operation that reads it stands, the copy, and the held local. The
/// copy is released right after, and nothing in between names the local.
fn read_copy(
    instructions: &[Instruction],
    mentions: &HashMap<String, usize>,
) -> Option<(usize, String, String)> {
    let [Instruction::Retain { place }, Instruction::Assign {
        target,
        value: Rvalue::Use(Operand::Place(source)),
    }, rest @ ..] = instructions
    else {
        return None;
    };
    if source != place || !is_entry_local(place) || place.contains('.') || target.contains('.') {
        return None;
    }
    let at = rest.iter().position(|instruction| {
        names_of(instruction)
            .iter()
            .any(|name| root(name) == target)
    })?;
    let read = operation(&rest[at])?;
    // The assignment, the read, which names its receiver twice, and the
    // release.
    let named = names_of(&rest[at])
        .iter()
        .filter(|name| root(name) == target)
        .count();
    let released = matches!(
        rest.get(at + 1),
        Some(Instruction::Release { place }) if place == target
    );
    (read.receiver == target
        && only_reads(read.op)
        && read.stays_away_from(target)
        && read.stays_away_from(place)
        && released
        && mentions.get(target.as_str()) == Some(&(named + 2))
        && rest[..at]
            .iter()
            .all(|between| leaves_alone(between, place)))
    .then(|| (at + 2, target.clone(), place.clone()))
}

/// Whether `function` is a generator's body.
fn yields(function: &MirFunction) -> bool {
    function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .any(|instruction| {
            matches!(
                instruction,
                Instruction::Assign {
                    value: Rvalue::Call {
                        callee: CallTarget::Name(name),
                        ..
                    },
                    ..
                } if name.contains("__aura_generator_yield")
            )
        })
}

/// A loan to hold, the type of its entry's value, and the field path from
/// that value to what the loan names.
struct Entry {
    loan: String,
    value: Type,
    projection: String,
    /// Whether the loan may change the entry.
    mutable: bool,
}

fn root(place: &str) -> &str {
    place.split(['.', '[']).next().unwrap_or(place)
}

fn is_collection(ty: &Type) -> bool {
    matches!(ty, Type::Named(name, _) if matches!(name.as_str(), "list" | "dict" | "set"))
}

/// The first loan of a dict's entry in `function` worth holding.
fn next_entry(
    program: &Program<'_>,
    function: &MirFunction,
    refused: &HashSet<String>,
) -> Option<Entry> {
    let instructions = || function.blocks.iter().flat_map(|block| &block.instructions);
    let mut begun = HashMap::<&str, usize>::new();
    for instruction in instructions() {
        if let Some(loan) = begun_loan(instruction) {
            *begun.entry(loan).or_default() += 1;
        }
    }
    let held = held_entry_loans(function);
    let pushes = push_entry_loans(function);
    let fields = field_entry_loans(function);
    let returned = returned_paths(function);
    let at_tries = loans_at_tries(function)
        .into_values()
        .flatten()
        .collect::<HashSet<_>>();
    instructions().find_map(|instruction| {
        let Instruction::BeginElementLoan {
            loan,
            source,
            projection,
            mutable,
            ..
        } = instruction
        else {
            return None;
        };
        if refused.contains(loan)
            || begun.get(loan.as_str()) != Some(&1)
            || pushes.contains(loan)
            || at_tries.contains(loan)
            || returned.contains(loan)
            || held.contains(loan)
        {
            return None;
        }
        let Some(Type::Named(name, args)) = program.place_type(function, source) else {
            return None;
        };
        let ("dict", [_, value]) = (name.as_str(), args.as_slice()) else {
            return None;
        };
        let object = program.inline_class(value).is_some() && !program.is_words(value);
        let holds = if projection.is_empty() {
            is_collection(value) || object
        } else {
            object
                && program
                    .field_type(value, projection)
                    .is_some_and(|ty| is_collection(&ty))
        };
        if !(*mutable
            || projection.is_empty()
                && lists_objects(value)
                && alone_in_scope(program, function, loan, source))
        {
            return None;
        }
        // Scalar fields of an object are read and written where they lie.
        let only_scalars = fields.get(loan).is_some_and(|places| {
            places.iter().all(|place| {
                let path = place.split_once('.').map_or("", |(_, path)| path);
                program.field_type(value, path).is_some_and(|ty| {
                    matches!(
                        direct_type(&ty, program.classes()),
                        Some(DirectType::Scalar(_) | DirectType::PlainClass(_))
                    )
                })
            })
        });
        (holds && !only_scalars).then(|| Entry {
            loan: loan.clone(),
            value: value.clone(),
            projection: projection.clone(),
            mutable: *mutable,
        })
    })
}

/// Whether `ty` is a list whose elements a read of one copies.
fn lists_objects(ty: &Type) -> bool {
    matches!(ty, Type::Named(name, args) if name == "list"
        && args.iter().all(|element| !is_scalar(element) && *element != Type::named("str")))
}

/// Whether nothing `function` names while the shared loan `loan` of an entry
/// of the dict at `source` lives may lead to that dict: another parameter
/// may name the same one, and so may what a call takes.
fn alone_in_scope(program: &Program<'_>, function: &MirFunction, loan: &str, source: &str) -> bool {
    let Some(dict) = program.place_type(function, source) else {
        return false;
    };
    let apart = |name: &str| {
        root(name) == loan
            || (!name.contains('[')
                && program
                    .place_type(function, name)
                    .is_some_and(|ty| !program.may_reach(&ty, &dict)))
    };
    let begins = function.blocks.iter().enumerate().find_map(|(at, block)| {
        block
            .instructions
            .iter()
            .position(|instruction| begun_loan(instruction) == Some(loan))
            .map(|index| (at, index + 1))
    });
    let labels = function
        .blocks
        .iter()
        .enumerate()
        .map(|(at, block)| (block.label.as_str(), at))
        .collect::<HashMap<_, _>>();
    let mut work = begins.into_iter().collect::<Vec<_>>();
    let mut seen = HashSet::new();
    while let Some((at, start)) = work.pop() {
        let block = &function.blocks[at];
        let mut ended = false;
        for instruction in &block.instructions[start..] {
            if matches!(instruction, Instruction::EndLoan { loan: ended } if ended == loan) {
                ended = true;
                break;
            }
            if !names_of(instruction).into_iter().all(apart) {
                return false;
            }
        }
        if ended {
            continue;
        }
        if !terminator_place_mentions(&block.terminator)
            .into_iter()
            .all(apart)
        {
            return false;
        }
        for next in direct_terminator_successors(&block.terminator) {
            if let Some(&next) = labels.get(next) {
                if seen.insert(next) {
                    work.push((next, 0));
                }
            }
        }
    }
    true
}

fn begun_loan(instruction: &Instruction) -> Option<&str> {
    match instruction {
        Instruction::BeginLoan { loan, .. }
        | Instruction::BeginElementLoan { loan, .. }
        | Instruction::BeginReturnedLoan { loan, .. }
        | Instruction::Reborrow { loan, .. }
        | Instruction::ReborrowElement { loan, .. } => Some(loan),
        _ => None,
    }
}

/// `function` with `entry`'s value held in `local` while its loan lives, or
/// `None` when a use of the loan has no form on a local.
fn hold(function: &MirFunction, entry: Entry, local: &str) -> Option<MirFunction> {
    let Entry {
        loan,
        value,
        projection,
        mutable: changes,
    } = entry;
    let held = if projection.is_empty() {
        local.to_string()
    } else {
        format!("{local}.{projection}")
    };
    let mut names = HashMap::from([(loan.clone(), held.clone())]);
    // A lend of the whole value to one call names the local itself: the
    // call takes a local's value where it is.
    if projection.is_empty() {
        for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
            if let Instruction::Lend { place, temp, .. } = instruction {
                if *place == loan {
                    names.insert(temp.clone(), held.clone());
                }
            }
        }
    }
    let loan_type = |name: &str| {
        function
            .local_types
            .iter()
            .find(|local| local.name == name)
            .map(|local| &local.ty)
    };
    let mut rewritten = function.clone();
    for block in &mut rewritten.blocks {
        let instructions = std::mem::take(&mut block.instructions);
        for mut instruction in instructions {
            match &mut instruction {
                Instruction::BeginElementLoan {
                    loan: begun,
                    projection,
                    mutable,
                    ..
                } if *begun == loan => {
                    projection.clear();
                    // The value moves out of its entry and back.
                    *mutable = true;
                    block.instructions.push(instruction);
                    block.instructions.push(Instruction::Lend {
                        place: loan.clone(),
                        temp: local.to_string(),
                        mutable: changes,
                    });
                    continue;
                }
                Instruction::EndLoan { loan: ended } if *ended == loan => {
                    block.instructions.push(Instruction::EndLend {
                        place: loan.clone(),
                        temp: local.to_string(),
                        mutable: changes,
                    });
                    block.instructions.push(instruction);
                    continue;
                }
                Instruction::Lend { temp, .. } | Instruction::EndLend { temp, .. }
                    if names.contains_key(temp.as_str()) =>
                {
                    continue;
                }
                Instruction::ReadLoan { target, loan: read } if root(read) == loan => {
                    let place = renamed(read, &names);
                    // The loan's own type says whether a read holds a box.
                    if !matches!(loan_type(target), Some(ty) if is_scalar(ty)) {
                        block.instructions.push(Instruction::Retain {
                            place: place.clone(),
                        });
                    }
                    instruction = Instruction::Assign {
                        target: target.clone(),
                        value: Rvalue::Use(Operand::Place(place)),
                    };
                }
                Instruction::WriteLoan {
                    loan: written,
                    value,
                } if root(written) == loan => {
                    let target = renamed(written, &names);
                    // A store of the whole value would leave the local
                    // holding two.
                    if !target.contains('.') {
                        return None;
                    }
                    rename_rvalue(value, &names);
                    instruction = Instruction::Assign {
                        target,
                        value: value.clone(),
                    };
                }
                Instruction::Reborrow {
                    loan: begun,
                    parent,
                    projection,
                    mutable,
                } if root(parent) == loan => {
                    let parent = renamed(parent, &names);
                    instruction = Instruction::BeginLoan {
                        loan: begun.clone(),
                        source: if projection.is_empty() {
                            parent
                        } else {
                            format!("{parent}.{projection}")
                        },
                        mutable: *mutable,
                    };
                }
                Instruction::ReborrowElement {
                    loan: begun,
                    parent,
                    selector,
                    projection,
                    mutable,
                    span,
                    proved,
                } if root(parent) == loan => {
                    let mut selector = selector.clone();
                    rename_operand(&mut selector, &names);
                    instruction = Instruction::BeginElementLoan {
                        loan: begun.clone(),
                        source: renamed(parent, &names),
                        selector,
                        projection: projection.clone(),
                        mutable: *mutable,
                        span: *span,
                        checked: true,
                        proved: *proved,
                    };
                }
                other => rename_instruction(other, &names),
            }
            block.instructions.push(instruction);
        }
        rename_terminator(&mut block.terminator, &names);
    }
    // Only the loan's own instructions still name it.
    for block in &rewritten.blocks {
        for instruction in &block.instructions {
            let own = match instruction {
                Instruction::EndLoan { loan: ended } => *ended == loan,
                Instruction::Lend { place, temp, .. }
                | Instruction::EndLend { place, temp, .. } => *place == loan && temp == local,
                _ => false,
            };
            let mut mentions = Vec::new();
            instruction_place_mentions(instruction, &mut mentions);
            if !own && mentions.iter().any(|name| names.contains_key(root(name))) {
                return None;
            }
        }
        if terminator_place_mentions(&block.terminator)
            .iter()
            .any(|name| names.contains_key(root(name)))
        {
            return None;
        }
    }
    for declared in &mut rewritten.local_types {
        if declared.name == loan {
            declared.ty = value.clone();
        }
    }
    rewritten.local_types.push(MirLocalType {
        name: local.to_string(),
        ty: value,
    });
    Some(rewritten)
}

fn is_scalar(ty: &Type) -> bool {
    matches!(
        direct_type(ty, &HashMap::new()),
        Some(DirectType::Scalar(_))
    )
}

fn renamed(place: &str, names: &HashMap<String, String>) -> String {
    let local = root(place);
    match names.get(local) {
        Some(name) => format!("{name}{}", &place[local.len()..]),
        None => place.to_string(),
    }
}

fn rename(place: &mut String, names: &HashMap<String, String>) {
    if names.contains_key(root(place)) {
        *place = renamed(place, names);
    }
}

fn rename_operand(operand: &mut Operand, names: &HashMap<String, String>) {
    if let Operand::Place(place) | Operand::MovePlace(place) = operand {
        rename(place, names);
    }
}

/// Renames the places of `instruction` in the forms a local's uses take.
/// [`hold`] looks for a name any other form still has.
fn rename_instruction(instruction: &mut Instruction, names: &HashMap<String, String>) {
    match instruction {
        Instruction::Assign { target, value } => {
            rename(target, names);
            rename_rvalue(value, names);
        }
        Instruction::WriteLoan { value, .. } => rename_rvalue(value, names),
        Instruction::Eval { value } => rename_operand(value, names),
        Instruction::Release { place } | Instruction::Retain { place } => rename(place, names),
        Instruction::Lend { place, .. } | Instruction::EndLend { place, .. } => {
            rename(place, names);
        }
        Instruction::IndexInRange { list, index } => {
            rename(list, names);
            rename(index, names);
        }
        Instruction::BeginLoan { source, .. } => rename(source, names),
        Instruction::BeginElementLoan {
            source, selector, ..
        } => {
            rename(source, names);
            rename_operand(selector, names);
        }
        Instruction::ReborrowElement { selector, .. } => rename_operand(selector, names),
        _ => {}
    }
}

fn rename_rvalue(value: &mut Rvalue, names: &HashMap<String, String>) {
    let each = |operands: &mut Vec<Operand>| {
        for operand in operands {
            rename_operand(operand, names);
        }
    };
    match value {
        Rvalue::Use(operand)
        | Rvalue::TraitObject { value: operand, .. }
        | Rvalue::UnionInject { value: operand, .. }
        | Rvalue::NoneTest { value: operand }
        | Rvalue::Unary { value: operand, .. }
        | Rvalue::Cast { value: operand, .. }
        | Rvalue::TupleElement { tuple: operand, .. }
        | Rvalue::VariantPayload {
            scrutinee: operand, ..
        }
        | Rvalue::Member {
            object: operand, ..
        } => rename_operand(operand, names),
        Rvalue::Binary { left, right, .. } => {
            rename_operand(left, names);
            rename_operand(right, names);
        }
        Rvalue::VecLiteral { elements, .. }
        | Rvalue::TupleLiteral { elements, .. }
        | Rvalue::SetLiteral { elements, .. }
        | Rvalue::EnumVariant {
            payloads: elements, ..
        } => each(elements),
        Rvalue::Construct { fields, .. } => {
            for field in fields {
                rename_operand(&mut field.value, names);
            }
        }
        Rvalue::FormatString { parts } => {
            for part in parts {
                match part {
                    MirFormatPart::Literal(_) => {}
                    MirFormatPart::Value(value)
                    | MirFormatPart::Int64(value)
                    | MirFormatPart::Formatted { value, .. } => rename_operand(value, names),
                    MirFormatPart::Dynamic { value, spec, .. } => {
                        rename_operand(value, names);
                        rename_operand(spec, names);
                    }
                }
            }
        }
        Rvalue::Call { callee, args, .. } => {
            match callee {
                CallTarget::Value(operand) => rename_operand(operand, names),
                CallTarget::Member {
                    object,
                    receiver_place,
                    ..
                }
                | CallTarget::TraitMember {
                    object,
                    receiver_place,
                    ..
                } => {
                    rename_operand(object, names);
                    if let Some(place) = receiver_place {
                        rename(place, names);
                    }
                }
                CallTarget::Runtime {
                    receiver,
                    receiver_place,
                    ..
                } => {
                    if let Some(receiver) = receiver {
                        rename_operand(receiver, names);
                    }
                    if let Some(place) = receiver_place {
                        rename(place, names);
                    }
                }
                CallTarget::Name(_) | CallTarget::Extern(_) => {}
            }
            for MirArg {
                value,
                writeback_place,
                ..
            } in args
            {
                rename_operand(value, names);
                if let Some(place) = writeback_place {
                    rename(place, names);
                }
            }
        }
        _ => {}
    }
}

/// A returned value leaves the function after its loans end, so only a
/// branch or a match may name one.
fn rename_terminator(terminator: &mut Terminator, names: &HashMap<String, String>) {
    match terminator {
        Terminator::Branch { condition, .. } => rename_operand(condition, names),
        Terminator::Match { scrutinee, .. } => rename_operand(scrutinee, names),
        _ => {}
    }
}

impl FunctionCompiler<'_> {
    /// Lowers the `Lend` that moves an entry's value into a local of
    /// [`hold_entries`]: from the slot the loan's probe found, or, when it
    /// found none it could follow, from the one the runtime walks to. A
    /// loan that only reads gets a copy there instead: another thread may
    /// read the entry too.
    pub(super) fn open_entry(
        &mut self,
        loan: &str,
        local: &str,
        mutable: bool,
    ) -> std::result::Result<(), String> {
        let ty = self.local_type(local)?;
        let local_var = self.local_vars(local)?[0];
        let join_block = match self.entry_slot(loan) {
            Some(slot) => {
                let slot = self.builder.use_var(slot);
                let slot_block = self.builder.create_block();
                let walk_block = self.builder.create_block();
                let join_block = self.builder.create_block();
                self.builder.set_cold_block(walk_block);
                self.builder.brif(slot, slot_block, &[], walk_block, &[]);
                self.builder.switch_to_block(slot_block);
                self.builder.seal_block(slot_block);
                let held = self
                    .builder
                    .call(self.runtime[RuntimeFn::EntryOpen], &[slot])
                    .results[0];
                self.builder.def_var(local_var, held);
                self.builder.jump(join_block, &[]);
                self.builder.switch_to_block(walk_block);
                self.builder.seal_block(walk_block);
                Some(join_block)
            }
            None => None,
        };
        if !matches!(ty, DirectType::Opaque(_)) {
            return Err(format!(
                "direct backend held the entry of loan `{loan}` as more than a box"
            ));
        }
        let caller_owned = self.layout_scratch.clone();
        let held = if mutable {
            self.walk_to_entry(loan)?
        } else {
            let copy = self.load_view_place(loan)?;
            let copy = self.transfer_owned_opaque_value(&copy);
            self.builder
                .call(self.runtime[RuntimeFn::EntryHoldCopy], &[copy])
                .results[0]
        };
        self.builder.def_var(local_var, held);
        self.release_temporary_owned_since(&caller_owned);
        self.layout_scratch = caller_owned;
        if let Some(join_block) = join_block {
            self.builder.jump(join_block, &[]);
            self.builder.switch_to_block(join_block);
            self.builder.seal_block(join_block);
        }
        Ok(())
    }

    /// Lowers the `EndLend` of a lend [`Self::open_entry`] lowered: the
    /// value goes back to the entry it came from.
    pub(super) fn close_entry(&mut self, local: &str) -> std::result::Result<(), String> {
        let local_var = self.local_vars(local)?[0];
        let held = self.builder.use_var(local_var);
        self.builder
            .call(self.runtime[RuntimeFn::EntryClose], &[held]);
        let zero = self.builder.iconst(types::I64, 0);
        self.builder.def_var(local_var, zero);
        Ok(())
    }
}

#[cfg(test)]
#[path = "native_codegen_entry_boxes_tests.rs"]
mod tests;
