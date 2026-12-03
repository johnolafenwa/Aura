//! Refinement types (ADR-0229) and tensor shape types (ADR-0230): the
//! clauses the parser makes of them, and what `aura verify` proves of
//! those clauses.

use super::*;
use crate::ast::{ContractKind, Item};

/// The contract clauses of each function and class method of `source`,
/// as `name: kind text`.
fn clauses(source: &str) -> Vec<String> {
    let module = crate::parse_source(source).expect("the program parses");
    let mut out = Vec::new();
    let mut add = |name: &str, contracts: &[crate::ast::ContractClause]| {
        for clause in contracts {
            let kind = match clause.kind {
                ContractKind::Requires => "requires",
                ContractKind::Ensures => "ensures",
                ContractKind::Invariant => "invariant",
                _ => "other",
            };
            out.push(format!("{name}: {kind} {}", clause.text));
        }
    };
    for item in &module.items {
        match item {
            Item::Function(function) => add(&function.name, &function.contracts),
            Item::Class(class) => {
                for method in &class.methods {
                    add(
                        &format!("{}.{}", class.name, method.name),
                        &method.contracts,
                    );
                }
            }
            _ => {}
        }
    }
    out
}

fn parse_error(source: &str) -> String {
    crate::parse_source(source)
        .err()
        .map(|error| error.code.to_string())
        .unwrap_or_default()
}

fn run(source: &str) -> Report {
    let program = crate::check_source(source).expect("the program checks");
    let module = crate::mir::lower_for_verification(&program);
    verify_module(&program, &module, &Options::default()).expect("the verifier runs")
}

/// The statuses of the `requires` checks at calls, as `line status`.
fn call_checks(report: &Report) -> Vec<String> {
    report
        .obligations
        .iter()
        .filter(|obligation| obligation.kind.name() == "requires")
        .map(|obligation| {
            let status = match &obligation.status {
                Status::Proved => "proved",
                Status::Failed { .. } => "failed",
                _ => "open",
            };
            format!("{} {status}", obligation.span.line)
        })
        .collect()
}

#[test]
fn refinements_become_clauses() {
    let source = "type Percent = int64 where 0 <= self and self <= 100\n\ndef clamp(x: int64, lo: int64, hi: int64 where lo <= hi) -> int64 where lo <= result:\n    requires x >= 0\n    return x\n\ndef half(p: Percent) -> Percent:\n    return p // 2\n\nclass Meter:\n    reading: int64 where self >= 0\n    level: Percent\n";
    assert_eq!(
        clauses(source),
        [
            "clamp: requires lo <= hi",
            "clamp: requires x >= 0",
            "clamp: ensures lo <= result",
            "half: requires 0 <= p and p <= 100",
            "half: ensures 0 <= result and result <= 100",
            "Meter.__invariant__: invariant self.reading >= 0",
            "Meter.__invariant__: invariant 0 <= self.level and self.level <= 100",
        ]
    );
}

#[test]
fn shapes_become_clauses() {
    let source = "from tensor import Tensor\n\ndef product(a: Tensor[float32, (M, K)], b: Tensor[float32, (K, N)]) -> Tensor[float32, (M, N)]:\n    return a.matmul(b)\n\ndef rows(x: Tensor[float32, (n, 4, _)], n: int64) -> int64:\n    return n\n";
    assert_eq!(
        clauses(source),
        [
            "product: requires len(a.shape()) == 2",
            "product: requires len(b.shape()) == 2 and b.shape()[0] == a.shape()[1]",
            "product: ensures len(result.shape()) == 2 and result.shape()[0] == a.shape()[0] and result.shape()[1] == b.shape()[1]",
            "rows: requires len(x.shape()) == 3 and x.shape()[0] == n and x.shape()[1] == 4",
        ]
    );
}

#[test]
fn misplaced_refinements_and_shapes_are_rejected() {
    let local = "def outer() -> int64:\n    def inner(x: int64 where x > 0) -> int64:\n        return x\n    return inner(1)\n";
    assert_eq!(parse_error(local), "AU2160");
    let nested = "from tensor import Tensor\n\ndef f(xs: list[Tensor[float32, (N,)]]) -> int64:\n    return 0\n";
    assert_eq!(parse_error(nested), "AU2161");
    let field = "from tensor import Tensor\n\nclass Holder:\n    t: Tensor[float32, (N,)]\n";
    assert_eq!(parse_error(field), "AU2161");
    let union = "from tensor import Tensor\n\ndef f(x: Tensor[float32, (N,)] | None) -> int64:\n    return 0\n";
    assert_eq!(parse_error(union), "AU2161");
    let axis = "from tensor import Tensor\n\ndef f(x: Tensor[float32, (N + 1,)]) -> int64:\n    return 0\n";
    assert_eq!(parse_error(axis), "AU2162");
    let shaped_local = "from tensor import Tensor\n\ndef outer() -> int64:\n    def inner(x: Tensor[float32, (N,)]) -> int64:\n        return 0\n    return 1\n";
    assert_eq!(parse_error(shaped_local), "AU2161");
}

#[test]
fn the_verifier_proves_refinements_at_calls() {
    if smt::SolverCommand::find(None).is_err() {
        return;
    }
    let source = "type Percent = int64 where 0 <= self and self <= 100\n\ndef half(p: Percent) -> Percent:\n    return p // 2\n\ndef main():\n    print(half(half(40)))\n    print(half(150))\n";
    let report = run(source);
    // Line 7 passes 40 and then a `Percent` result; line 8 passes 150.
    let checks = call_checks(&report);
    assert!(checks.contains(&"7 proved".to_string()), "{checks:?}");
    assert!(
        checks
            .iter()
            .all(|check| check == "7 proved" || check == "8 failed"),
        "{checks:?}"
    );
    assert!(checks.contains(&"8 failed".to_string()), "{checks:?}");
}

#[test]
fn the_verifier_proves_shapes_at_calls() {
    if smt::SolverCommand::find(None).is_err() {
        return;
    }
    let source = "from tensor import Device, Tensor\n\ndef product(a: Tensor[float32, (M, K)], b: Tensor[float32, (K, N)]) -> Tensor[float32, (M, N)]:\n    return a.matmul(b)\n\ndef main():\n    device = Device.cpu()\n    a = Tensor[float32].zeros([2, 3], device)\n    b = Tensor[float32].zeros([3, 5], device)\n    c = Tensor[float32].zeros([4, 5], device)\n    print(product(a, b).shape())\n    print(product(a, c).shape())\n";
    let report = run(source);
    let checks = call_checks(&report);
    assert!(checks.contains(&"11 proved".to_string()), "{checks:?}");
    assert!(checks.contains(&"12 failed".to_string()), "{checks:?}");
    assert!(
        !checks
            .iter()
            .any(|check| check.starts_with("11 ") && !check.ends_with("proved")),
        "{checks:?}"
    );
}
