use super::regions;
use crate::mir::{Instruction, MirFunction, MirModule, ProofStep};
use crate::verify::{verify_module, Options};

/// `source` lowered for a build that leaves out what is proved, or `None`
/// without a solver.
fn removed(source: &str) -> Option<MirModule> {
    removed_from(&crate::check_source(source).expect("checks"))
}

fn removed_from(program: &crate::Program) -> Option<MirModule> {
    let options = Options {
        prove_sites: true,
        ..Options::default()
    };
    let lowered = crate::mir::lower_with_proved_checks(program, false, |module| {
        verify_module(program, module, &options).map(|report| report.proved_sites)
    });
    let Ok((module, _)) = lowered else {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must install an SMT solver"
        );
        return None;
    };
    assert!(
        !format!("{module:?}").contains("ProofStep"),
        "the marks are gone"
    );
    Some(module)
}

fn function<'m>(module: &'m MirModule, name: &str) -> &'m MirFunction {
    module
        .functions
        .iter()
        .find(|function| function.name == name)
        .unwrap_or_else(|| panic!("no function `{name}`"))
}

/// The code of function `name`, as text.
fn code(module: &MirModule, name: &str) -> String {
    format!("{:?}", function(module, name).blocks)
}

const LEDGER: &str = r#"
spec def total(xs: list[int64], n: int64) -> int64:
    requires 0 <= n and n <= len(xs)
    decreases n
    return 0 if n == 0 else total(xs, n - 1) + xs[n - 1]

class Ledger:
    cents: list[int64]
    invariant len(self.cents) <= 1000
    invariant forall(c in self.cents, 0 <= c and c <= 1000)

    spec def money(self) -> int64:
        return total(self.cents, len(self.cents))

    public def set(mut self, i: int64, c: int64):
        requires 0 <= i and i < len(self.cents)
        requires 0 <= c and c <= 1000
        ensures len(self.cents) == len(old(self.cents))
        ensures forall(j in range(len(self.cents)), j == i or self.cents[j] == old(self.cents)[j])
        self.cents[i] = c

    public def touch(mut self) -> int64:
        ensures self.money() == old(self.money())
        return len(self.cents)
"#;

#[test]
fn a_proved_condition_and_the_copies_it_reads_are_left_out() {
    let source = format!(
        "{LEDGER}
def main():
    mut ledger = Ledger(cents=[1, 2, 3])
    ledger.set(0, 5)
    print(ledger.touch())
"
    );
    let Some(module) = removed(&source) else {
        return;
    };
    for name in ["Ledger.set", "Ledger.touch"] {
        let code = code(&module, name);
        for gone in [
            "AssertFail",
            "__invariant__",
            "total",
            "money",
            "Copy",
            "Branch",
        ] {
            assert!(!code.contains(gone), "{name} still has {gone}: {code}");
        }
        assert_eq!(function(&module, name).blocks.len(), 1, "{code}");
    }
    assert!(!code(&module, "main").contains("__invariant__"));
}

#[test]
fn entry_checks_stay_while_one_call_is_not_proved() {
    // Each program calls `set` once more, in a way that proves nothing.
    let unproved = [
        (
            "an argument that may be out of range",
            "def more(ledger: mut Ledger, i: int64):\n    ledger.set(i, 1)\n",
            "more(ledger, 1)",
        ),
        (
            "a trusted caller",
            "@trusted(\"for the test\")\ndef more(ledger: mut Ledger):\n    ledger.set(0, 1)\n",
            "more(ledger)",
        ),
    ];
    for (what, caller, call) in unproved {
        let source = format!(
            "{LEDGER}
{caller}
def main():
    mut ledger = Ledger(cents=[1, 2, 3])
    ledger.set(0, 5)
    {call}
"
        );
        let Some(module) = removed(&source) else {
            return;
        };
        let code = code(&module, "Ledger.set");
        assert!(code.contains("kind: Requires"), "{what}: {code}");
        assert!(code.contains("__invariant__"), "{what}: {code}");
    }
}

#[test]
fn a_function_used_as_a_value_keeps_its_requires() {
    let source = r#"
def half(n: int64) -> int64:
    requires n > 1
    return n // 2

def third(n: int64) -> int64:
    requires n > 2
    return n // 3

def main():
    print(half(4))
    print(third(9))
    f = half
    print(f(6))
"#;
    let Some(module) = removed(source) else {
        return;
    };
    assert!(code(&module, "half").contains("kind: Requires"));
    assert!(!code(&module, "third").contains("kind: Requires"));
}

#[test]
fn a_condition_that_does_more_than_read_still_runs() {
    let source = r#"
def noisy(n: int64) -> bool:
    ensures result
    print(n)
    return true

def count(xs: mut list[int64]) -> int64:
    ensures result > 0
    xs.append(1)
    return 1

def main():
    mut xs = [1]
    assert noisy(3)
    assert count(xs) > 0
    assert len(xs) >= 0
    print(xs)
"#;
    let Some(module) = removed(source) else {
        return;
    };
    let code = code(&module, "main");
    assert!(code.contains("Name(\"noisy\")"), "{code}");
    assert!(code.contains("Name(\"count\")"), "{code}");
    assert!(!code.contains("AssertFail"), "{code}");
}

#[test]
fn a_condition_with_a_step_that_may_fail_still_runs() {
    // Past the `assert`, `i` is in range because its read did not stop the
    // program. Leaving out that read would let the next one go unchecked.
    let source = r#"
def pick(xs: list[int64], i: int64) -> int64:
    assert xs[i] == xs[i]
    return xs[i]

def main():
    print(pick([1, 2, 3], 1))
"#;
    let Some(module) = removed(source) else {
        return;
    };
    let code = code(&module, "pick");
    assert!(code.matches("IndexScalar").count() >= 3, "{code}");
}

#[test]
fn a_proved_measure_is_left_out() {
    let source = r#"
def steps(n: int64) -> int64:
    requires 0 <= n and n <= 100
    mut left = n
    mut done = 0
    while left > 0:
        invariant 0 <= left and left <= n and done == n - left
        decreases left * 3 + 1
        left -= 1
        done += 1
    return done

def down(n: int64) -> int64:
    requires 0 <= n
    decreases n * 1
    return 0 if n == 0 else down(n - 1)

def main():
    print(steps(5) + down(3))
"#;
    let Some(module) = removed(source) else {
        return;
    };
    for name in ["steps", "down"] {
        let code = code(&module, name);
        assert!(!code.contains("op: Mul"), "{code}");
        assert!(!code.contains("AssertFail"), "{code}");
    }
}

#[test]
fn code_that_something_else_may_run_keeps_its_requires() {
    // Each program calls the function once with a proved argument, and can
    // also reach it in a way that no direct call shows.
    let half = "def half(n: int64) -> int64:\n    requires n > 1\n    return n // 2\n";
    let programs = [
        (
            "a task",
            "half",
            format!(
                "{half}
def main():
    print(half(4))
    with TaskGroup() as group:
        task = group.start(half, 6)
        print(task.result())
"
            ),
        ),
        (
            "a C caller",
            "half",
            format!("export \"C\" {half}\ndef main():\n    print(half(4))\n"),
        ),
        (
            "a trait",
            "Halve",
            "trait Halve:
    def half(self, n: int64) -> int64:
        requires n > 1

class Tool:
    size: int64

impl Halve for Tool:
    def half(self, n: int64) -> int64:
        return n // 2

def main():
    print(Tool(size=1).half(4))
"
            .to_string(),
        ),
    ];
    for (what, name, source) in programs {
        let Some(module) = removed(&source) else {
            return;
        };
        let kept = module.functions.iter().any(|function| {
            function.name.contains(name)
                && format!("{:?}", function.blocks).contains("kind: Requires")
        });
        assert!(kept, "{what}: {module:?}");
    }
}

#[test]
fn an_imported_function_loses_the_requires_its_callers_prove() {
    let dir = std::env::temp_dir().join(format!("aura-entry-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    std::fs::write(
        dir.join("parts.au"),
        r#"
public def first(xs: list[int64]) -> int64:
    requires len(xs) > 0
    return xs[0]

public def second(xs: list[int64]) -> int64:
    requires len(xs) > 1
    return xs[1]

public def guess(xs: list[int64]) -> int64:
    return second(xs)
"#,
    )
    .expect("writes");
    let main = dir.join("main.au");
    std::fs::write(
        &main,
        r#"
from parts import first, guess, second

def main():
    xs = [1, 2, 3]
    print(first(xs))
    print(second(xs))
    print(guess(xs))
"#,
    )
    .expect("writes");
    let program = crate::check_path(&main).expect("checks");
    let _ = std::fs::remove_dir_all(&dir);
    let Some(module) = removed_from(&program) else {
        return;
    };
    let keeps = |name: &str| {
        let found = module
            .functions
            .iter()
            .find(|function| function.name.ends_with(name))
            .expect("the function");
        format!("{:?}", found.blocks).contains("kind: Requires")
    };
    assert!(!keeps("first"));
    // `guess` proves nothing about its list.
    assert!(keeps("second"));
}

#[test]
fn an_old_copy_of_a_mut_parameter_is_left_out() {
    let source = r#"
def mark(data: mut list[uint8], at: int64):
    ensures len(data) == len(old(data))
    data[at] = 1

def main():
    mut data: list[uint8] = [0] * 8
    mark(data, 3)
    print(data)
"#;
    let Some(module) = removed(source) else {
        return;
    };
    let code = code(&module, "mark");
    assert!(!code.contains("Copy") && !code.contains("Clone"), "{code}");
    assert!(!code.contains("Len"), "{code}");
    assert!(code.contains("SetIndexScalar"), "{code}");
}

#[test]
fn a_condition_that_borrows_an_element_is_left_out_with_its_loan() {
    let source = r#"
class Item:
    name: str
    price: int64

def cheap(items: list[Item], at: int64) -> int64:
    requires 0 <= at and at < len(items)
    requires items[at].price >= 0 and len(items[at].name) > 0
    ensures result >= 0 and len(items[at].name) > 0
    assert len(items[at].name) > 0
    return items[at].price

def main():
    items = [Item(name="a", price=3), Item(name="b", price=4)]
    print(cheap(items, 1))
"#;
    let Some(module) = removed(source) else {
        return;
    };
    let code = code(&module, "cheap");
    for gone in ["Len", "AssertFail", "Branch", "\"name\""] {
        assert!(!code.contains(gone), "{gone}: {code}");
    }
}

#[test]
fn a_loop_invariant_over_every_element_is_left_out() {
    let source = r#"
def zeros(n: int64) -> list[int64]:
    requires 0 <= n and n <= 100
    ensures forall(x in result, x == 0)
    mut out = list[int64]()
    for i in range(n):
        invariant len(out) == i
        invariant forall(x in out, x == 0)
        out.append(0)
    return out

def main():
    print(len(zeros(5)))
"#;
    let Some(module) = removed(source) else {
        return;
    };
    let code = code(&module, "zeros");
    assert!(!code.contains("Index"), "{code}");
    assert!(!code.contains("AssertFail"), "{code}");
    // One loop is left.
    assert_eq!(code.matches("Branch {").count(), 1, "{code}");
}

#[test]
fn each_mark_pairs_with_its_end() {
    let program = crate::check_source(&format!(
        "{LEDGER}
def main():
    mut ledger = Ledger(cents=[1])
    ledger.set(0, 5)
"
    ))
    .expect("checks");
    let module = crate::mir::lower_for_verification(&program);
    let mut marks = 0;
    for function in &module.functions {
        let begins = function
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .filter(|instruction| {
                matches!(instruction, Instruction::ProofStep(ProofStep::Begin { .. }))
            })
            .count();
        assert_eq!(regions(function).len(), begins, "{}", function.name);
        marks += begins;
    }
    assert!(marks > 8, "{marks}");
    // A program that keeps its checks has no marks.
    assert!(!format!("{:?}", crate::mir::lower(&program)).contains("ProofStep"));
}
