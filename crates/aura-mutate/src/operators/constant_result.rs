use aura_compiler::ast::{Expr, ExprKind, Param, ParamMode, Stmt, TypeRef, TypeRefKind, UnaryOp};

use super::{Edits, Site};

pub(crate) const ID: &str = "constant-result";

pub(crate) fn visit(site: &Site<'_>, edits: &mut Edits<'_>) {
    let Site::Stmt(Stmt::Return(stmt)) = site else {
        return;
    };
    let Some(value) = &stmt.value else {
        return;
    };
    if stmt.view.is_some() || edits.function().view_return.is_some() {
        return;
    }
    let Some(range) = edits.expression(value) else {
        return;
    };
    let value = ungroup(value);
    let function = edits.function();
    let return_type = &function.return_type;
    let parameter = function
        .params
        .iter()
        .filter(|param| same_type(&param.ty, return_type))
        .find_map(parameter_value);

    for &literal in literals(return_type) {
        if !already_literal(value, literal) {
            edits.replace(range.clone(), literal);
        }
    }
    if let Some(parameter) = parameter {
        if !matches!(&value.kind, ExprKind::Name(name) if *name == parameter) {
            edits.replace(range, parameter);
        }
    }
}

fn scalar_name(ty: &TypeRef) -> Option<&str> {
    let (name, args) = ty.named_parts()?;
    (!ty.indirect && args.is_empty()).then_some(canonical_name(name))
}

fn canonical_name(name: &str) -> &str {
    if name == "int" {
        "int64"
    } else {
        name
    }
}

fn literals(ty: &TypeRef) -> &'static [&'static str] {
    if ty.indirect {
        return &[];
    }
    if let TypeRefKind::Union(members) = &ty.kind {
        if members
            .iter()
            .any(|member| scalar_name(member) == Some("None"))
        {
            return &["None"];
        }
    }
    if matches!(ty.named_parts(), Some(("list", [_]))) {
        return &["[]"];
    }
    match scalar_name(ty) {
        Some("int8" | "int16" | "int32" | "int64" | "int128" | "intsize") => &["0", "-1"],
        Some("uint8" | "uint16" | "uint32" | "uint64" | "uint128" | "uintsize") => &["0", "1"],
        Some("float32" | "float64") => &["0.0", "-1.0"],
        Some("bool") => &["true", "false"],
        Some("str") => &["\"\""],
        Some("None") => &["None"],
        _ => &[],
    }
}

fn parameter_value(param: &Param) -> Option<String> {
    if param.mode == ParamMode::Own || is_copy(&param.ty) {
        return Some(param.name.clone());
    }
    if scalar_name(&param.ty) == Some("str") {
        return Some(format!("{}.clone()", param.name));
    }
    if let Some(("list", [element])) = param.ty.named_parts() {
        if is_copy(element) || scalar_name(element) == Some("str") {
            return Some(format!("{}.copy()", param.name));
        }
    }
    None
}

fn is_copy(ty: &TypeRef) -> bool {
    if ty.indirect {
        return false;
    }
    match &ty.kind {
        TypeRefKind::Union(members) | TypeRefKind::Tuple(members) => members.iter().all(is_copy),
        _ => matches!(
            scalar_name(ty),
            Some(
                "bool"
                    | "None"
                    | "Duration"
                    | "int8"
                    | "int16"
                    | "int32"
                    | "int64"
                    | "int128"
                    | "intsize"
                    | "uint8"
                    | "uint16"
                    | "uint32"
                    | "uint64"
                    | "uint128"
                    | "uintsize"
                    | "float32"
                    | "float64"
            )
        ),
    }
}

fn same_type(left: &TypeRef, right: &TypeRef) -> bool {
    if left.indirect != right.indirect {
        return false;
    }
    let (left_args, right_args) = match (&left.kind, &right.kind) {
        (
            TypeRefKind::Named {
                name: a,
                args: left_args,
            },
            TypeRefKind::Named {
                name: b,
                args: right_args,
            },
        ) if canonical_name(a) == canonical_name(b) => (left_args, right_args),
        (TypeRefKind::Tuple(left), TypeRefKind::Tuple(right))
        | (TypeRefKind::Union(left), TypeRefKind::Union(right)) => (left, right),
        _ => return false,
    };
    left_args.len() == right_args.len()
        && left_args
            .iter()
            .zip(right_args)
            .all(|(a, b)| same_type(a, b))
}

fn ungroup(mut value: &Expr) -> &Expr {
    while let ExprKind::Group(inner) = &value.kind {
        value = inner;
    }
    value
}

fn already_literal(value: &Expr, replacement: &str) -> bool {
    match (&value.kind, replacement) {
        (ExprKind::Int(0), "0" | "0.0")
        | (ExprKind::Int(1), "1")
        | (ExprKind::Bool(true), "true")
        | (ExprKind::Bool(false), "false") => true,
        (ExprKind::Float(number), "0.0") => *number == 0.0 && number.is_sign_positive(),
        (ExprKind::String(text), "\"\"") => text.is_empty(),
        (ExprKind::List(items), "[]") => items.is_empty(),
        (ExprKind::Name(name), "None") => name == "None",
        (
            ExprKind::Unary {
                op: UnaryOp::Neg,
                expr,
            },
            "-1" | "-1.0",
        ) => {
            matches!(ungroup(expr).kind, ExprKind::Int(1))
                || (replacement == "-1.0"
                    && matches!(ungroup(expr).kind, ExprKind::Float(number) if number == 1.0))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::{generate, Mutant, Selection};

    fn mutants(source: &str) -> Vec<Mutant> {
        generate(
            Path::new("constant_result.au"),
            source,
            &Selection {
                operators: vec!["constant-result".to_owned()],
                ..Selection::default()
            },
        )
        .unwrap()
    }

    fn replacements(source: &str) -> Vec<String> {
        mutants(source)
            .into_iter()
            .map(|mutant| mutant.replacement)
            .collect()
    }

    #[test]
    fn edits_only_the_return_value_and_uses_the_first_compatible_parameter() {
        let source = concat!(
            "@decorate(3)\r\n",
            "def output(label: str, first: int64, second: int) -> int:\r\n",
            "    requires first >= 0\r\n",
            "    ensures result == 3\r\n",
            "    assert first >= 0\r\n",
            "    return (3 + 4)  # prêt\r\n",
        );
        let mutants = mutants(source);
        assert_eq!(mutants.len(), 3);
        for replacement in ["0", "-1", "first"] {
            let mutant = mutants
                .iter()
                .find(|mutant| mutant.replacement == replacement)
                .unwrap();
            assert_eq!((mutant.line, mutant.column), (6, 12));
            assert_eq!(mutant.original, "(3 + 4)");
            assert_eq!(
                mutant.apply(source),
                source.replace("return (3 + 4)", &format!("return {replacement}"))
            );
        }
    }

    #[test]
    fn chooses_constants_for_each_result_type() {
        assert_eq!(
            replacements("def text() -> str:\n    ensures len(result) >= 0\n    return 'hello'\n"),
            ["\"\""]
        );
        assert_eq!(
            replacements(
                "def items() -> list[int64]:\n    ensures len(result) >= 0\n    return [1]\n"
            ),
            ["[]"]
        );
        assert_eq!(
            replacements(
                "def flag() -> bool:\n    ensures result or not result\n    return (true)\n"
            ),
            ["false"]
        );
        assert_eq!(
            replacements("def count() -> uint8:\n    ensures result >= 0\n    return (0x00)\n"),
            ["1"]
        );
        assert_eq!(
            replacements(
                "def maybe() -> int64 | None:\n    ensures result is not None\n    return 1\n"
            ),
            ["None"]
        );
    }

    #[test]
    fn omits_trivial_rewrites_and_bare_returns() {
        assert!(
            replacements("def text() -> str:\n    ensures len(result) == 0\n    return ''\n")
                .is_empty()
        );
        assert!(replacements(
            "def items() -> list[int64]:\n    ensures len(result) == 0\n    return []\n"
        )
        .is_empty());
        assert!(replacements("def stop() -> None:\n    requires true\n    return\n").is_empty());
        assert_eq!(
            replacements(
                "def value(x: int64) -> int64:\n    ensures result == x\n    return (x)\n"
            ),
            ["-1", "0"]
        );
    }
}
