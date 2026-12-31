use super::*;
use crate::lower_source_to_mir;

fn has_solver() -> bool {
    if crate::verify::smt::SolverCommand::find(None).is_err() {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must install an SMT solver"
        );
        return false;
    }
    true
}

fn prove(source: &str) -> MirModule {
    let program = crate::check_source(source).unwrap();
    let (module, _) = crate::mir::lower_with_proved_checks(&program, false, |module| {
        let options = crate::verify::Options {
            prove_sites: true,
            ..crate::verify::Options::default()
        };
        crate::verify::verify_module(&program, module, &options).map(|report| report.proved_sites)
    })
    .unwrap();
    module
}

#[test]
fn proved_range_sums_require_proved_arithmetic_and_one_pure_update() {
    if !has_solver() {
        return;
    }
    let source = include_str!("../tests/fixtures/run-pass/proved_range_sums.au");
    let names = ["linear", "squares", "cubes", "wide_stride", "loop_sum"];
    let raw = lower_source_to_mir(source).unwrap();
    for f in raw
        .functions
        .iter()
        .filter(|f| names.contains(&f.name.as_str()))
    {
        assert!(plans(&raw, f).is_empty(), "checked {}", f.name);
    }
    let module = prove(source);
    for name in names {
        let f = module.functions.iter().find(|f| f.name == name).unwrap();
        assert_eq!(plans(&module, f).len(), 1, "{name}");
        // Losing a single arithmetic proof keeps the original loop.
        let mut checked = f.clone();
        let update = checked
            .blocks
            .iter_mut()
            .find(|b| {
                b.label.contains("_comprehension_filter_")
                    || b.label.contains("_if_then_")
                    || name == "linear" && b.label.contains("_for_body_")
            })
            .unwrap();
        let mut changed = false;
        for ins in &mut update.instructions {
            if let Instruction::Assign {
                value: Rvalue::Binary { trap, .. },
                ..
            } = ins
            {
                if *trap == crate::mir::ArithmeticTrap::Proved {
                    *trap = crate::mir::ArithmeticTrap::Overflow;
                    changed = true;
                    break;
                }
            }
        }
        assert!(changed);
        assert!(
            plans(&module, &checked).is_empty(),
            "missing proof for {name}"
        );
    }
    let plain = source
        .split("def loop_sum")
        .nth(1)
        .unwrap()
        .split("def main")
        .next()
        .unwrap();
    let plain = format!("def loop_sum{plain}");
    for rejected in [
        plain.replace("i % 3 == 0", "i % 3 < 2"),
        plain.replace("total += i * i", "print(i)\n            total += i * i"),
        plain.replace("total += i * i", "total += i * i\n            total += 0"),
        plain.replace("total += i * i", "total += total"),
        plain.replace(
            "total += i * i",
            "assert i < 20\n            total += i * i",
        ),
        plain.replace("range(n)", "range(1, n)"),
        plain.replace("range(n)", "range(0, n, 2)"),
    ] {
        let module = prove(&rejected);
        let f = module
            .functions
            .iter()
            .find(|f| f.name == "loop_sum")
            .unwrap();
        assert!(plans(&module, f).is_empty(), "{rejected}");
    }
}

#[test]
fn proved_range_sums_guard_every_scalar_helper_and_reject_unresolved_paths() {
    if !has_solver() {
        return;
    }
    // An endpoint above the helper's bound can still be valid when
    // the filter excludes the last value. Keep the original loop there.
    let proved = include_str!("../tests/fixtures/run-pass/generator_scalar_helpers.au");
    // A function value may pass anything, so `square` keeps its
    // `requires` and the sum needs the guard.
    let helper = format!("{proved}    f: def(int64) -> int64 = square\n    print(f(3))\n");
    let helpers = prove(&helper.replace("x < 1_000_000", "x < 999_999"));
    let sums = |module: &crate::mir::MirModule| {
        let f = module
            .functions
            .iter()
            .find(|f| f.name == "squares")
            .unwrap();
        plans(module, f)
    };
    assert_eq!(sums(&helpers).len(), 1, "sum through two helpers");
    for callee in ["square", "keep"] {
        let mut effect = helpers.clone();
        let helper = effect
            .functions
            .iter_mut()
            .find(|f| f.name == callee)
            .unwrap();
        let entry = helper
            .blocks
            .iter_mut()
            .find(|b| b.label == helper.entry)
            .unwrap();
        entry.instructions.push(Instruction::Safepoint);
        assert!(sums(&effect).is_empty(), "poll in {callee}");
        let mut trap = helpers.clone();
        let helper = trap
            .functions
            .iter_mut()
            .find(|f| f.name == callee)
            .unwrap();
        for block in &mut helper.blocks {
            for inst in &mut block.instructions {
                if let Instruction::Assign {
                    value: Rvalue::Binary { trap, .. },
                    ..
                } = inst
                {
                    if *trap == crate::mir::ArithmeticTrap::Proved {
                        *trap = crate::mir::ArithmeticTrap::Overflow;
                    }
                }
            }
        }
        assert!(sums(&trap).is_empty(), "runtime check in {callee}");
    }
    for (condition, bound) in [
        ("x < 999_999", 999_999),
        ("x <= 999_999", 1_000_000),
        ("x < 1_000_000", 1_000_000),
    ] {
        let module = prove(&helper.replace("x < 1_000_000", condition));
        let plans = sums(&module);
        let series = plans.values().next().expect("guarded sum");
        assert_eq!(
            series.guard.as_ref().map(|(_, n)| *n),
            Some(bound),
            "{condition}"
        );
    }
    // This precondition depends on the filter. A single upper bound
    // does not imply it, so the call must remain in the loop.
    let filtered = helper.replace("x < 1_000_000", "x < 1_000_000 and x % 3 != 0");
    assert!(sums(&prove(&filtered)).is_empty());
    // With only proved calls the `requires` is gone. Every selected index
    // then meets it, so the sum needs no guard.
    for condition in ["x < 1_000_000", "x < 999_999"] {
        let module = prove(&proved.replace("x < 1_000_000", condition));
        let plans = sums(&module);
        let series = plans.values().next().expect("sum without a guard");
        assert!(series.guard.is_none(), "{condition}");
    }
}

#[test]
fn scalar_fill_accepts_a_proved_length_invariant_and_keeps_checked_loops() {
    if !has_solver() {
        return;
    }
    let source = r#"
def filled(n: int64, x: int64) -> list[int64]:
    requires n >= 0
    ensures result.len() == n
    mut values: list[int64] = []
    for i in range(n):
        invariant values.len() == i
        values.append(x)
    return values

def main():
    print(filled(1000, 3).len())
"#;
    let count = |module: &MirModule| {
        let f = module
            .functions
            .iter()
            .find(|f| f.name == "filled")
            .unwrap();
        super::super::fills::plans(f).len()
    };
    assert_eq!(count(&lower_source_to_mir(source).unwrap()), 0);
    assert_eq!(count(&prove(source)), 1);
    assert_eq!(
        count(&prove(
            &source.replace("values.append(x)", "values.append(i)")
        )),
        0
    );
    assert_eq!(
        count(&prove(
            &source.replace("values.len() == i", "values.len() < 5")
        )),
        0
    );
    assert_eq!(
        count(&prove(&source.replace(
            "values.append(x)",
            "print(i)\n        values.append(x)"
        ))),
        0
    );
}
