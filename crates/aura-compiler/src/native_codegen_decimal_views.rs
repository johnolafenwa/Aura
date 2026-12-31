//! A small formatter that returns its sole int64 argument in decimal,
//! possibly after choosing a literal prefix, needs no intermediate box
//! when its caller can hold the bytes in an integer format slot.

use super::range_loops::assigned;
use super::*;

#[derive(Clone)]
pub(super) struct Prefix {
    literal: String,
    otherwise: Option<(IntCC, i64, String)>,
}

/// The fixed buffer has room for twelve literal bytes and the signed
/// decimal spelling of any int64. The bound counts bytes, not characters.
fn decimal(parts: &[MirFormatPart]) -> Option<(&str, &Operand)> {
    match parts {
        [MirFormatPart::Int64(value)] => Some(("", value)),
        [MirFormatPart::Literal(prefix), MirFormatPart::Int64(value)] if prefix.len() <= 12 => {
            Some((prefix, value))
        }
        _ => None,
    }
}

fn helper(f: &MirFunction) -> Option<Prefix> {
    let [arg] = f.params.as_slice() else {
        return None;
    };
    if f.receiver.is_some()
        || takes_mutable(f)
        || arg.ty != Type::named("int64")
        || f.return_type != Type::named("str")
        || f.blocks.len() > 5
    {
        return None;
    }
    let block = |label: &str| f.blocks.iter().find(|b| b.label == label);
    let argument = |inst: &Instruction| matches!(assigned(inst), Some((_, Rvalue::Use(Operand::Place(name)))) if name == &arg.name);
    let arm = |label: &str| {
        let mut b = block(label)?;
        if let ([], Terminator::Goto(next)) = (b.instructions.as_slice(), &b.terminator) {
            b = block(next)?;
        }
        let [copy, format] = b.instructions.as_slice() else {
            return None;
        };
        let (word, _) = assigned(copy)?;
        let (text, Rvalue::FormatString { parts }) = assigned(format)? else {
            return None;
        };
        let (literal, Operand::Place(number)) = decimal(parts)? else {
            return None;
        };
        (argument(copy)
            && word == number
            && matches!(&b.terminator,
            Terminator::Return(Operand::MovePlace(result)) if result == text))
        .then(|| literal.to_owned())
    };
    let entry = block(&f.entry)?;
    if let Some(literal) = arm(&f.entry) {
        return Some(Prefix {
            literal,
            otherwise: None,
        });
    }
    // A signed comparison is the only work allowed before the two
    // returns. Exclude arithmetic, contracts, calls and cleanup.
    let [copy, constant, test] = entry.instructions.as_slice() else {
        return None;
    };
    let (word, _) = assigned(copy)?;
    let (bound, Rvalue::Use(Operand::Int(limit))) = assigned(constant)? else {
        return None;
    };
    let (
        flag,
        Rvalue::Binary {
            op,
            left: Operand::Place(left),
            right: Operand::Place(right),
            trap: ArithmeticTrap::None,
            ..
        },
    ) = assigned(test)?
    else {
        return None;
    };
    let Terminator::Branch {
        condition: Operand::Place(condition),
        then_label,
        else_label,
    } = &entry.terminator
    else {
        return None;
    };
    if !argument(copy)
        || left != word
        || right != bound
        || condition != flag
        || ![word, bound, flag].iter().all(|p| p.starts_with("%t"))
        || word == bound
        || !f
            .local_types
            .iter()
            .any(|v| v.name == bound && v.ty == arg.ty)
    {
        return None;
    }
    let cc = match op {
        BinaryOp::Eq => IntCC::Equal,
        BinaryOp::NotEq => IntCC::NotEqual,
        BinaryOp::Less => IntCC::SignedLessThan,
        BinaryOp::LessEq => IntCC::SignedLessThanOrEqual,
        BinaryOp::Greater => IntCC::SignedGreaterThan,
        BinaryOp::GreaterEq => IntCC::SignedGreaterThanOrEqual,
        _ => return None,
    };
    Some(Prefix {
        literal: arm(then_label)?,
        otherwise: Some((cc, i64::try_from(*limit).ok()?, arm(else_label)?)),
    })
}

pub(super) fn helpers(module: &MirModule) -> HashMap<String, Prefix> {
    module
        .functions
        .iter()
        .filter_map(|f| helper(f).map(|prefix| (f.name.clone(), prefix)))
        .collect()
}

pub(super) fn format<'a>(
    value: &'a Rvalue,
    helpers: &HashMap<String, Prefix>,
) -> Option<(Prefix, &'a Operand)> {
    match value {
        Rvalue::FormatString { parts } => {
            let (literal, number) = decimal(parts)?;
            Some((
                Prefix {
                    literal: literal.to_owned(),
                    otherwise: None,
                },
                number,
            ))
        }
        Rvalue::Call {
            callee: CallTarget::Name(name),
            args,
            type_args,
        } if type_args.is_empty() => {
            let [arg] = args.as_slice() else { return None };
            if arg.writeback_place.is_some() {
                return None;
            }
            Some((helpers.get(name)?.clone(), &arg.value))
        }
        _ => None,
    }
}

impl FunctionCompiler<'_> {
    pub(super) fn decimal_prefix(
        &mut self,
        prefix: Prefix,
        word: Val,
    ) -> Result<(Val, Val), String> {
        let (ptr, len) = self.string_constant(prefix.literal.as_bytes())?;
        let Some((cc, limit, other)) = prefix.otherwise else {
            return Ok((ptr, len));
        };
        let (other_ptr, other_len) = self.string_constant(other.as_bytes())?;
        let choose = self.builder.icmp_imm(cc, word, limit);
        Ok((
            self.builder.select(choose, ptr, other_ptr),
            self.builder.select(choose, len, other_len),
        ))
    }
}
