//! Adjacent literal replacements whose intermediate values never escape.
//! The runtime encodes the composed mapping and checks its size bound.

use super::*;

struct Step<'a> {
    source: &'a str,
    target: &'a str,
    from: &'a str,
    to: &'a str,
}

fn step(instruction: &Instruction) -> Option<Step<'_>> {
    let Instruction::Assign {
        target,
        value:
            Rvalue::Call {
                callee:
                    CallTarget::Runtime {
                        op: RuntimeOp::Str(StrOp::Replace),
                        receiver: Some(Operand::Place(source)),
                        ..
                    },
                args,
                ..
            },
    } = instruction
    else {
        return None;
    };
    let [MirArg {
        value: Operand::String(from),
        writeback_place: None,
        ..
    }, MirArg {
        value: Operand::String(to),
        writeback_place: None,
        ..
    }] = args.as_slice()
    else {
        return None;
    };
    if !target.starts_with('%') || target.contains('.') || from.len() != 1 || to.is_empty() {
        return None;
    }
    Some(Step {
        source,
        target,
        from,
        to,
    })
}

impl FunctionCompiler<'_> {
    /// Return the number of instructions after the first that this call
    /// covers. An ordinary borrowed string starts the chain. Every next
    /// call must take its input from the previous call and release it.
    pub(super) fn replace_chain(&mut self, instructions: &[Instruction]) -> Result<usize, String> {
        let Some(first) = step(&instructions[0]) else {
            return Ok(0);
        };
        let source = first.source;
        let ordinary = |name: &str| {
            !self.str_slots.contains_key(name)
                && !self.deferred_str_copies.contains_key(name)
                && !self.deferred_reads.contains(name)
                && !self.split_part_locals.contains(name)
                && !self.spliced_formats.contains_key(name)
                && !self.view_places.contains_key(name)
                && !self.loan_locals.contains(name)
                && !self.lent_places.contains(name)
                && !self.lent_elements.contains_key(name)
        };
        if !ordinary(source)
            || source.contains('.')
            || source == first.target
            || self.deferred_element_retain.is_some()
            || self.variable_types.get(source) != Some(&DirectType::Opaque(Type::named("str")))
        {
            return Ok(0);
        }
        let mut target = first.target;
        let mut steps = vec![(first.from, first.to)];
        let mut rest = &instructions[1..];
        while let [call, Instruction::Release { place }, tail @ ..] = rest {
            let Some(next) = step(call) else { break };
            if target != place
                || next.source != target
                || next.target == source
                || next.target == target
                || !ordinary(target)
                || !self.owns_str_temporary(target)
                || steps.len() == 16
            {
                break;
            }
            steps.push((next.from, next.to));
            target = next.target;
            rest = tail;
        }
        if steps.len() == 1 || !ordinary(target) || !self.owns_str_temporary(target) {
            return Ok(0);
        }
        let Some(table) = aura_runtime::text_methods::literal_replace_table(&steps) else {
            return Ok(0);
        };
        let input = self.load_root(source)?.values[0];
        let (ptr, len) = self.string_constant(&table)?;
        let result = self.builder.call(
            self.runtime[RuntimeFn::StringReplaceTable],
            &[input, ptr, len],
        );
        let text = self.owned_opaque_result(result.results, Type::named("str"));
        self.store_root(target, text)?;
        self.release_all_temporary_owned();
        Ok(instructions.len() - rest.len() - 1)
    }
}
