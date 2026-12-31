//! Calls through a module constant whose callable is known while compiling.
//!
//! A decorated function is a module constant that holds a closure (see
//! `sema/decorators.rs`), and a call of the function calls that value. The
//! value is made once when the program starts, and what it calls rarely
//! depends on anything the program computes: `limited(shifted(rule))` is a
//! lambda of `limited` that holds a lambda of `shifted` that holds `rule`.
//!
//! [`specialize`] works out such a value from the code of the constant's
//! initializer and calls a copy of each lambda with its captured callables
//! written into it, so `rule(3)` runs three ordinary functions. A captured
//! number is written into the copy as a constant. Any other captured value,
//! such as a label or a table a decorator makes, is taken out of the closure
//! once and kept as a module constant of its own, which the copy reads. A
//! captured callable that the lambda does more with than call it or hand it to
//! a function that calls it leaves the call as it was.
//!
//! The constant is still made when the program starts, with every effect its
//! decorators have. A call reads it first unless its initializer has none,
//! because a read during start-up makes it.
//!
//! This runs on MIR the compiler made, after method resolution and before
//! the ownership pass, which reads the copies as it reads any function.

use super::*;
use crate::runtime_ops::FunctionOp;

/// The most instructions a function that is copied may hold.
const MAX_COPIED_INSTRUCTIONS: usize = 400;

/// How deep one initializer's calls are followed.
const MAX_CALL_DEPTH: usize = 16;

/// How many locals are followed from one value to where it was made.
const MAX_DEFINITIONS: usize = 64;

/// The bits that hold one position on the path to a captured value.
const CAPTURE_BITS: u32 = 10;

/// A value known while compiling.
#[derive(Clone, Debug)]
enum Known {
    Function(String),
    /// A closure that keeps its captures as they were made, by the function
    /// that takes them first.
    Closure {
        function: String,
        captures: Vec<Known>,
    },
    Constant(Operand),
    /// A captured value that only the running program knows.
    Unknown,
    /// Such a value, read from the module constant of this key, which the
    /// function of the second name makes.
    Kept(String, String),
}

impl Known {
    /// Spells the value inside the name of a copy.
    fn key(&self) -> String {
        match self {
            Known::Function(name) => name.clone(),
            Known::Closure { function, captures } => format!(
                "{function}({})",
                captures.iter().map(Known::key).collect::<Vec<_>>().join(", ")
            ),
            Known::Constant(value) => format!("{value:?}"),
            Known::Unknown => "?".to_string(),
            Known::Kept(key, _) => key.clone(),
        }
    }
}

/// How a local gets its one value.
enum Definition<'m> {
    Argument(Known),
    Value(&'m Rvalue),
}

/// Calls the callables of `module`'s constants by name where it can.
pub(super) fn specialize(module: &mut MirModule) {
    let slots = module
        .constants
        .iter()
        .filter(|constant| constant.frozen.is_none() && matches!(constant.ty, Type::Callable(_)))
        .map(|constant| (constant.key.clone(), constant.initializer.clone()))
        .collect::<Vec<_>>();
    if slots.is_empty() {
        return;
    }
    let mut copies = Copies {
        indexes: module
            .functions
            .iter()
            .enumerate()
            .map(|(index, function)| (function.name.clone(), index))
            .collect(),
        functions: &module.functions,
        made: Vec::new(),
        constants: Vec::new(),
    };
    let mut known = BTreeMap::new();
    for (key, initializer) in slots {
        let mut effects = false;
        if let Some(value) = copies.result(&initializer, Vec::new(), 0, &mut effects) {
            if let Some(value) = copies.kept(value, &key, &initializer) {
                known.insert(key, (value, effects));
            }
        }
    }
    let mut rewrites = Vec::new();
    for (index, function) in module
        .functions
        .iter()
        .chain(module.top_level.iter())
        .enumerate()
    {
        let mut rewritten = None;
        for (slot, value, effects) in constant_reads(function, &known) {
            let subject = rewritten.as_ref().unwrap_or(function);
            if let Some(next) = copies.call_slot(subject, &slot, value, effects) {
                rewritten = Some(next);
            }
        }
        rewrites.extend(rewritten.map(|function| (index, function)));
    }
    // A captured value is taken out of its closure only for a copy.
    let read = copies
        .made
        .iter()
        .flat_map(|function| &function.blocks)
        .flat_map(|block| &block.instructions)
        .filter_map(|instruction| match instruction {
            Instruction::Assign {
                value: Rvalue::ModuleConstant { key, .. },
                ..
            } => Some(key.clone()),
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    let mut made = copies.made;
    let mut constants = Vec::new();
    for (constant, initializer) in copies.constants {
        if read.contains(&constant.key) {
            constants.push(constant);
            made.push(initializer);
        }
    }
    let count = module.functions.len();
    for (index, function) in rewrites {
        if index < count {
            module.functions[index] = function;
        } else {
            module.top_level = Some(function);
        }
    }
    module.functions.extend(made);
    module.constants.extend(constants);
}

/// The temporaries of `function` that hold one of the constants `known`
/// and nothing else.
fn constant_reads<'k>(
    function: &MirFunction,
    known: &'k BTreeMap<String, (Known, bool)>,
) -> Vec<(String, &'k Known, bool)> {
    let mut reads: BTreeMap<&str, Option<&'k (Known, bool)>> = BTreeMap::new();
    for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
        let Instruction::Assign { target, value } = instruction else {
            continue;
        };
        let value = match value {
            Rvalue::ModuleConstant { key, .. } if target.starts_with("%t") => known.get(key),
            _ => None,
        };
        reads
            .entry(target)
            .and_modify(|read| *read = None)
            .or_insert(value);
    }
    reads
        .into_iter()
        .filter_map(|(slot, read)| read.map(|(value, effects)| (slot.to_string(), value, *effects)))
        .collect()
}

/// The functions a module holds and the copies made of them so far.
struct Copies<'m> {
    functions: &'m [MirFunction],
    indexes: BTreeMap<String, usize>,
    made: Vec<MirFunction>,
    /// The constants that keep captured values, with their initializers.
    constants: Vec<(MirConstant, MirFunction)>,
}

impl Copies<'_> {
    fn function(&self, name: &str) -> Option<&MirFunction> {
        match self.indexes.get(name) {
            Some(index) => self.functions.get(*index),
            None => self.made.iter().find(|function| function.name == name),
        }
    }

    /// `value`, held by the module constant `slot`, with each captured value
    /// that is not known given a constant of its own.
    fn kept(&mut self, value: Known, slot: &str, initializer: &str) -> Option<Known> {
        let holder = self.function(initializer)?.clone();
        match self.keep(value, slot, &holder, &mut Vec::new())? {
            Known::Constant(_) | Known::Unknown | Known::Kept(..) => None,
            value => Some(value),
        }
    }

    /// [`Self::kept`] for the value captured at `path` inside the one `slot`
    /// holds, outermost position first.
    fn keep(
        &mut self,
        value: Known,
        slot: &str,
        holder: &MirFunction,
        path: &mut Vec<usize>,
    ) -> Option<Known> {
        let Known::Closure { function, captures } = value else {
            return Some(value);
        };
        let types = self
            .function(&function)?
            .params
            .iter()
            .map(|param| param.ty.clone())
            .collect::<Vec<_>>();
        let mut kept = Vec::new();
        for (index, capture) in captures.into_iter().enumerate() {
            path.push(index);
            kept.push(match capture {
                Known::Unknown => {
                    let key = format!("{slot}::__captured_{}", self.constants.len());
                    let made = kept_constant(&key, slot, holder, path, types.get(index)?)?;
                    let initializer = made.1.name.clone();
                    self.constants.push(made);
                    Known::Kept(key, initializer)
                }
                capture => self.keep(capture, slot, holder, path)?,
            });
            path.pop();
        }
        Some(Known::Closure {
            function,
            captures: kept,
        })
    }

    /// What a call of `name` with `args` returns, when that is known. Sets
    /// `effects` when the call may do anything besides make its result.
    fn result(
        &self,
        name: &str,
        args: Vec<Option<Known>>,
        depth: usize,
        effects: &mut bool,
    ) -> Option<Known> {
        let function = self
            .function(name)
            .filter(|function| {
                depth < MAX_CALL_DEPTH
                    && function.receiver.is_none()
                    && function.params.len() == args.len()
            });
        let Some(function) = function else {
            *effects = true;
            return None;
        };
        // What each local holds, for a local with one value in all of the
        // function: a parameter, or the target of one instruction.
        let mut definitions: BTreeMap<&str, Option<Definition>> = function
            .params
            .iter()
            .zip(args)
            .map(|(param, value)| {
                let definition = Definition::Argument(value.unwrap_or(Known::Unknown));
                (param.name.as_str(), Some(definition))
            })
            .collect();
        let mut returned = Vec::new();
        for block in &function.blocks {
            for instruction in &block.instructions {
                let changed = match instruction {
                    Instruction::Assign { target, value } => {
                        definitions
                            .entry(place_root(target))
                            .and_modify(|definition| *definition = None)
                            .or_insert(
                                (!target.contains('.')).then_some(Definition::Value(value)),
                            );
                        *effects |= !self.quiet(value, depth);
                        // A call may write back into its arguments.
                        match value {
                            Rvalue::Call { args, .. } => args
                                .iter()
                                .filter_map(|arg| arg.writeback_place.as_deref())
                                .collect(),
                            _ => Vec::new(),
                        }
                    }
                    Instruction::Safepoint
                    | Instruction::SourceLocation { .. }
                    | Instruction::SourceName { .. }
                    | Instruction::EndOwner { .. } => Vec::new(),
                    other => {
                        *effects = true;
                        let mut mentions = Vec::new();
                        instruction_place_mentions(other, &mut mentions);
                        mentions
                    }
                };
                for place in changed {
                    definitions.insert(place_root(place), None);
                }
            }
            match &block.terminator {
                Terminator::Return(value) => returned.push(value),
                Terminator::Goto(_) => {}
                _ => *effects = true,
            }
        }
        if function.blocks.len() > 1 {
            *effects = true;
        }
        let mut results = returned
            .into_iter()
            .map(|value| self.operand_value(value, &definitions, depth, MAX_DEFINITIONS));
        let first = results.next()??;
        results
            .all(|value| value.is_some_and(|value| value.key() == first.key()))
            .then_some(first)
    }

    /// Whether `value` does nothing besides make its result.
    fn quiet(&self, value: &Rvalue, depth: usize) -> bool {
        match value {
            Rvalue::Use(_) | Rvalue::CallableAdapt { .. } | Rvalue::Closure { .. } => true,
            Rvalue::Call {
                callee: CallTarget::Name(name),
                args,
                ..
            } => {
                let mut effects = false;
                self.result(name, vec![None; args.len()], depth + 1, &mut effects);
                !effects
            }
            _ => false,
        }
    }

    fn operand_value(
        &self,
        operand: &Operand,
        definitions: &BTreeMap<&str, Option<Definition>>,
        depth: usize,
        steps: usize,
    ) -> Option<Known> {
        let place = match operand {
            Operand::Place(place) | Operand::MovePlace(place) => place,
            Operand::Function { name, .. } => return Some(Known::Function(name.clone())),
            Operand::Int(_) | Operand::Float(_) | Operand::Bool(_) => {
                return Some(Known::Constant(operand.clone()))
            }
            _ => return None,
        };
        let value = match definitions.get(place.as_str())?.as_ref()? {
            Definition::Argument(value) => return Some(value.clone()),
            Definition::Value(value) => value,
        };
        let steps = steps.checked_sub(1)?;
        let read = |operand: &Operand| self.operand_value(operand, definitions, depth, steps);
        match value {
            Rvalue::Use(value) | Rvalue::CallableAdapt { value, .. } => read(value),
            Rvalue::Closure {
                function,
                captures,
                consuming: false,
                mutable: false,
                ..
            } => {
                let captures = captures
                    .iter()
                    .map(|capture| {
                        (capture.passing != MirReceiverKind::BorrowMut
                            && !capture.mutated
                            && capture.source_place.is_none()
                            && !capture.resolve_source_at_capture)
                            .then(|| read(&capture.value).unwrap_or(Known::Unknown))
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some(Known::Closure {
                    function: function.clone(),
                    captures,
                })
            }
            Rvalue::Call { callee, args, .. } => {
                let (name, leading) = match callee {
                    CallTarget::Name(name) => (name.clone(), Vec::new()),
                    CallTarget::Value(callee) => match read(callee)? {
                        Known::Function(name) => (name, Vec::new()),
                        Known::Closure { function, captures } => (function, captures),
                        _ => return None,
                    },
                    _ => return None,
                };
                if args
                    .iter()
                    .any(|arg| arg.name.is_some() || arg.writeback_place.is_some())
                {
                    return None;
                }
                let args = leading
                    .into_iter()
                    .map(Some)
                    .chain(args.iter().map(|arg| read(&arg.value)))
                    .collect();
                self.result(&name, args, depth + 1, &mut false)
            }
            _ => None,
        }
    }

    /// `function` with each call through the temporary `slot`, which holds
    /// `value`, made by name.
    fn call_slot(
        &mut self,
        function: &MirFunction,
        slot: &str,
        value: &Known,
        effects: bool,
    ) -> Option<MirFunction> {
        let mut function = function.clone();
        let mut read = None;
        for block in &mut function.blocks {
            if let Some(at) = block.instructions.iter().position(
                |instruction| matches!(instruction, Instruction::Assign { target, .. } if target == slot),
            ) {
                read = Some((block.label.clone(), at, block.instructions.remove(at)));
            }
        }
        let (label, at, read) = read?;
        let ty = function
            .local_types
            .iter()
            .find(|local| local.name == slot)?
            .clone();
        let made = self.made.len();
        if self
            .write_in(&mut function, &[(slot.to_string(), value.clone())])
            .is_none()
        {
            self.made.truncate(made);
            return None;
        }
        if effects {
            let block = function
                .blocks
                .iter_mut()
                .find(|block| block.label == label)?;
            block.instructions.insert(at, read);
            function.local_types.push(ty);
        }
        Some(function)
    }

    /// The function a call of `value` runs, when it takes and returns what
    /// `contract` states.
    fn callee(&mut self, value: &Known, contract: &Type) -> Option<String> {
        let name = match value {
            Known::Function(name) => name.clone(),
            Known::Closure { function, captures } => {
                let params = &self.function(function)?.params;
                if params.len() < captures.len() {
                    return None;
                }
                let bound = (0..captures.len()).zip(captures.iter().cloned()).collect();
                self.copy(function, bound)?
            }
            Known::Constant(_) | Known::Unknown | Known::Kept(..) => return None,
        };
        let (params, return_type) = match contract {
            Type::Callable(callable) if !callable.task => {
                (&callable.params, &callable.return_type)
            }
            Type::Function {
                params,
                return_type,
            } => (params, return_type.as_ref()),
            _ => return None,
        };
        let function = self.function(&name)?;
        let same = function.receiver.is_none()
            && !matches!(return_type, Type::ReturnedView(_))
            && function.return_type == *return_type
            && function.params.len() == params.len()
            && function.params.iter().zip(params).all(|(param, stated)| {
                param.ty == stated.ty
                    && matches!(
                        (param.passing, stated.passing),
                        (MirReceiverKind::Borrow, ReceiverKind::Borrow)
                            | (MirReceiverKind::Value, ReceiverKind::Value)
                    )
                    && (stated.name.is_empty() || stated.name == param.name)
            });
        same.then_some(name)
    }

    /// A copy of the function `name` with the parameters `bound` written
    /// into it.
    fn copy(&mut self, name: &str, bound: Vec<(usize, Known)>) -> Option<String> {
        if bound.is_empty() {
            return Some(name.to_string());
        }
        let copied = format!(
            "{name}[with {}]",
            bound
                .iter()
                .map(|(index, value)| format!("{index}: {}", value.key()))
                .collect::<Vec<_>>()
                .join(", ")
        );
        if self.function(&copied).is_some() {
            return Some(copied);
        }
        let mut function = self.function(name)?.clone();
        let instructions = function
            .blocks
            .iter()
            .map(|block| block.instructions.len())
            .sum::<usize>();
        if instructions > MAX_COPIED_INSTRUCTIONS || function.receiver.is_some() {
            return None;
        }
        let names = bound
            .iter()
            .map(|(index, _)| function.params.get(*index).map(|param| param.name.clone()))
            .collect::<Option<Vec<_>>>()?;
        function.name = copied.clone();
        function
            .params
            .retain(|param| !names.contains(&param.name));
        // The copy may call itself, so its name is taken before its calls
        // are read. What it makes goes with it when it cannot be made.
        let made = self.made.len();
        self.made.push(function.clone());
        let values = names
            .into_iter()
            .zip(bound)
            .map(|(name, (_, value))| (name, value))
            .collect::<Vec<_>>();
        if self.write_in(&mut function, &values).is_none() {
            self.made.truncate(made);
            return None;
        }
        self.made[made] = function;
        Some(copied)
    }

    /// Writes `values` into `function`, whose locals of those names nothing
    /// else assigns.
    fn write_in(&mut self, function: &mut MirFunction, values: &[(String, Known)]) -> Option<()> {
        let mut callables = BTreeMap::new();
        let mut constants = Vec::new();
        for (name, value) in values {
            match value {
                Known::Unknown => return None,
                Known::Constant(value) => constants.push((
                    name.as_str(),
                    Rvalue::Use(value.clone()),
                )),
                Known::Kept(key, initializer) => constants.push((
                    name.as_str(),
                    Rvalue::ModuleConstant {
                        key: key.clone(),
                        initializer: initializer.clone(),
                    },
                )),
                value => {
                    let ty = function
                        .local_types
                        .iter()
                        .find(|local| local.name == *name)?
                        .ty
                        .clone();
                    callables.insert(name.as_str(), (value, ty));
                }
            }
        }
        let written = |place: &str| constants.iter().any(|(name, _)| *name == place_root(place));
        for block in &mut function.blocks {
            if matches!(&block.terminator, Terminator::Return(Operand::MovePlace(place)) if written(place))
            {
                return None;
            }
            if terminator_place_mentions(&block.terminator)
                .into_iter()
                .any(|place| callables.contains_key(place_root(place)))
            {
                return None;
            }
            block.instructions.retain(|instruction| {
                !matches!(
                    instruction,
                    Instruction::EndOwner { place } | Instruction::SourceName { local: place, .. }
                        if callables.contains_key(place.as_str())
                )
            });
            for instruction in &mut block.instructions {
                self.write_in_call(instruction, &callables)?;
                let mut mentions = Vec::new();
                instruction_place_mentions(instruction, &mut mentions);
                if let Instruction::Assign { target, .. } = &*instruction {
                    mentions.push(target);
                }
                if mentions
                    .into_iter()
                    .any(|place| callables.contains_key(place_root(place)))
                {
                    return None;
                }
                // A constant is read and never moved or changed.
                if let Instruction::Assign { target, value } = instruction {
                    if written(target) || takes(value, &written) {
                        return None;
                    }
                }
            }
        }
        if !constants.is_empty() {
            let entry = function.entry.clone();
            let block = function
                .blocks
                .iter_mut()
                .find(|block| block.label == entry)?;
            block.instructions.splice(
                0..0,
                constants
                    .into_iter()
                    .map(|(name, value)| Instruction::Assign {
                        target: name.to_string(),
                        value,
                    }),
            );
        }
        function
            .local_types
            .retain(|local| !callables.contains_key(local.name.as_str()));
        Some(())
    }

    /// Writes the callables a call names or passes on into the call.
    fn write_in_call(
        &mut self,
        instruction: &mut Instruction,
        callables: &BTreeMap<&str, (&Known, Type)>,
    ) -> Option<()> {
        let Instruction::Assign {
            value: Rvalue::Call { callee, args, .. },
            ..
        } = instruction
        else {
            return Some(());
        };
        let named = |operand: &Operand| match operand {
            Operand::Place(place) | Operand::MovePlace(place) => callables.get(place.as_str()),
            _ => None,
        };
        if let CallTarget::Value(value) = callee {
            if let Some((value, contract)) = named(value) {
                let name = self.callee(value, contract)?;
                // A call that leaves an argument out takes the default the
                // value holds.
                if args.len() != self.function(&name)?.params.len() {
                    return None;
                }
                *callee = CallTarget::Name(name);
            }
            return Some(());
        }
        let CallTarget::Name(name) = callee else {
            return Some(());
        };
        if !args.iter().any(|arg| named(&arg.value).is_some()) {
            return Some(());
        }
        let params = self.function(name)?.params.clone();
        let mut bound = Vec::new();
        let mut kept = Vec::new();
        for (position, arg) in args.iter().enumerate() {
            let Some((value, ty)) = named(&arg.value) else {
                kept.push(arg.clone());
                continue;
            };
            let index = match &arg.name {
                Some(name) => params.iter().position(|param| param.name == *name)?,
                None => position,
            };
            let param = params.get(index)?;
            if arg.writeback_place.is_some()
                || param.passing == MirReceiverKind::BorrowMut
                || param.ty != *ty
            {
                return None;
            }
            bound.push((index, (*value).clone()));
        }
        *name = self.copy(name, bound)?;
        *args = kept;
        Some(())
    }
}

/// The constant `key` of type `ty` that keeps the value captured at `path`
/// inside the callable of the constant `slot`, and the function that makes
/// it. `holder` is the function that makes `slot`.
fn kept_constant(
    key: &str,
    slot: &str,
    holder: &MirFunction,
    path: &[usize],
    ty: &Type,
) -> Option<(MirConstant, MirFunction)> {
    // Each position takes some bits, the outermost the lowest, and is
    // counted from one so the path ends at the first zero.
    let mut code = 0u64;
    for position in path.iter().rev() {
        let position = u64::try_from(position + 1).ok()?;
        if position >= 1 << CAPTURE_BITS || code >= 1 << (63 - CAPTURE_BITS) {
            return None;
        }
        code = code << CAPTURE_BITS | position;
    }
    let local = |name: &str, ty: &Type| MirLocalType {
        name: name.to_string(),
        ty: ty.clone(),
    };
    let assign = |target: &str, value| Instruction::Assign {
        target: target.to_string(),
        value,
    };
    let mut function = holder.clone();
    function.name = format!("__aura_const_init::{key}");
    function.return_type = ty.clone();
    function.local_types = vec![local("%t0", &holder.return_type), local("%t1", ty)];
    function.entry = "entry".to_string();
    function.blocks = vec![BasicBlock {
        label: "entry".to_string(),
        instructions: vec![
            assign(
                "%t0",
                Rvalue::ModuleConstant {
                    key: slot.to_string(),
                    initializer: holder.name.clone(),
                },
            ),
            assign(
                "%t1",
                Rvalue::Call {
                    callee: CallTarget::Runtime {
                        op: RuntimeOp::Function(FunctionOp::CapturedValue),
                        receiver: None,
                        receiver_place: None,
                    },
                    args: [Operand::Place("%t0".to_string()), Operand::Int(code.into())]
                        .map(|value| MirArg {
                            name: None,
                            value,
                            writeback_place: None,
                        })
                        .to_vec(),
                    type_args: Default::default(),
                },
            ),
        ],
        terminator: Terminator::Return(Operand::MovePlace("%t1".to_string())),
    }];
    let constant = MirConstant {
        frozen: None,
        state: None,
        key: key.to_string(),
        initializer: function.name.clone(),
        ty: ty.clone(),
    };
    Some((constant, function))
}

/// Whether `value` moves out of a place `written` accepts, or a call in it
/// writes back into one.
fn takes(value: &mut Rvalue, written: impl Fn(&str) -> bool) -> bool {
    if let Rvalue::Call { args, .. } = value {
        if args
            .iter()
            .any(|arg| arg.writeback_place.as_deref().is_some_and(&written))
        {
            return true;
        }
    }
    let mut operands = Vec::new();
    ownership::rvalue_operands_mut(value, &mut operands);
    operands
        .into_iter()
        .any(|operand| matches!(operand, Operand::MovePlace(place) if written(place)))
}

fn place_root(place: &str) -> &str {
    place.split('.').next().unwrap_or(place)
}

#[cfg(test)]
#[path = "static_callables_tests.rs"]
mod tests;
