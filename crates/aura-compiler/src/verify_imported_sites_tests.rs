//! A build leaves out proved checks in every source module of the program,
//! and an erased check left open keeps all of them (ADR-0342).

use super::*;

/// How many bounds checks a build leaves out of the program whose entry is
/// `main` and whose module `parts` is imported, and the access forms of each
/// function. `None` without a solver, which CI must install.
fn removed_checks(
    test: &str,
    parts: &str,
    main: &str,
) -> Option<(crate::mir::ProvedChecks, BTreeMap<String, usize>)> {
    // The limits of a plain `aura build` whose checks at level `contracts`
    // are proved.
    let options = Options {
        undecided_limit: Some(3),
        timeout_ms: 1_000,
        passed_level: Some(Level::Contracts),
        ..Options::default()
    };
    removed_checks_with(test, parts, main, &options)
}

fn removed_checks_with(
    test: &str,
    parts: &str,
    main: &str,
    options: &Options,
) -> Option<(crate::mir::ProvedChecks, BTreeMap<String, usize>)> {
    if smt::SolverCommand::find(None).is_err() {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must install an SMT solver"
        );
        return None;
    }
    let dir = std::env::temp_dir().join(format!("aura-sites-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    std::fs::write(dir.join("parts.au"), parts).expect("writes");
    let entry = dir.join("main.au");
    std::fs::write(&entry, main).expect("writes");
    let program = crate::check_path(&entry).expect("checks");
    let _ = std::fs::remove_dir_all(&dir);
    let (module, removed) = crate::mir::lower_with_proved_checks(&program, false, |module| {
        let options = Options {
            prove_sites: true,
            sites_only: true,
            ..options.clone()
        };
        verify_module(&program, module, &options).map(|report| {
            // Printed with a failed test: what keeps every check.
            println!("open rules: {:?}", report.open_rules);
            report.proved_sites
        })
    })
    .expect("verifies");
    let marks = module
        .functions
        .iter()
        .map(|function| {
            let name = crate::mir::public_function_name(&function.name);
            let text = format!("{:?}", function.blocks);
            (
                name.rsplit(['.', ':']).next().unwrap_or(&name).to_string(),
                text.matches("%proved").count(),
            )
        })
        .collect();
    Some((removed, marks))
}

const PARTS: &str = r#"
public def fill(values: mut list[int64], at: int64):
    requires 0 <= at and at < len(values)
    values[at] = 7

public def last(values: mut list[int64]):
    requires len(values) > 0
    at = -1
    values[at] = 7

public def anywhere(values: mut list[int64], at: int64):
    values[at] = 7

@trusted("the test trusts it")
public def believed(values: mut list[int64], at: int64):
    requires 0 <= at and at < len(values)
    values[at] = 7
"#;

const MAIN: &str = r#"
from parts import anywhere, believed, fill, last

def main():
    mut values = [1, 2, 3]
    fill(values, 0)
    last(values)
    anywhere(values, 1)
    believed(values, 2)
    print(values)
"#;

#[test]
fn a_build_drops_the_proved_checks_of_imported_modules() {
    let Some((removed, marks)) = removed_checks("imported", PARTS, MAIN) else {
        return;
    };
    // `last` counts from the end, so its store still has to adjust the
    // index; `anywhere` may write past it; nothing proves `believed`.
    assert_eq!(marks["fill"], 1, "{marks:?}");
    assert_eq!(marks["last"], 0, "{marks:?}");
    assert_eq!(marks["anywhere"], 0, "{marks:?}");
    assert_eq!(marks["believed"], 0, "{marks:?}");
    assert_eq!(removed.bounds, 1, "{removed:?}");
}

#[test]
fn an_erased_check_left_open_keeps_the_checks_of_imported_modules() {
    // Nothing shows that `Positive` holds, and a build leaves its invariant
    // out, so no proof that may assume it counts.
    let parts = format!(
        r#"{PARTS}
public class Positive:
    public value: int64

    invariant self.value > 0

public def broken(value: int64) -> Positive:
    return Positive(value=value)
"#
    );
    let main = MAIN
        .replace("believed,", "believed, broken,")
        .replace("    print(values)", "    print(broken(1).value)");
    let Some((removed, marks)) = removed_checks("erased", &parts, &main) else {
        return;
    };
    assert_eq!(removed.bounds, 0, "{removed:?}");
    assert!(marks.values().all(|count| *count == 0), "{marks:?}");
}

#[test]
fn an_imported_module_reads_constants_it_imports() {
    let dir = std::env::temp_dir().join(format!("aura-constants-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    let write = |name: &str, text: &str| {
        std::fs::write(dir.join(name), text).expect("writes");
    };
    write("sizes.au", "public LIMIT: int64 = 41\n");
    write(
        "parts.au",
        "from sizes import LIMIT\n\npublic def above() -> int64:\n    \
         ensures result == LIMIT + 1\n    return LIMIT + 1\n",
    );
    write(
        "main.au",
        "from parts import above\n\ndef main():\n    print(above())\n",
    );
    let output = crate::run_path(&dir.join("main.au")).expect("runs");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(output.stdout.trim(), "42");
}

/// A step of a lemma that the encoding does not check, such as `4096 != 0`
/// for a division, leaves the lemma's other steps at the same place proved.
/// One of them marked open would keep every check of the program.
#[test]
fn a_constant_divisor_in_an_imported_lemma_removes_checks() {
    let parts = r#"
public def fill(values: mut list[int64], at: int64):
    requires 0 <= at and at < len(values)
    values[at] = 7

lemma def same_row(a: int64, b: int64, rows: list[int64]):
    requires 0 <= a and a < 4096 * len(rows) and a == b and len(rows) < 100
    requires rows[a // 4096] == 3
    ensures rows[b // 4096] == 3
    assert a % 4096 == b % 4096
"#;
    let main = "import parts\n\ndef main():\n    mut xs = [1, 2]\n    parts.fill(xs, 1)\n    print(xs[1])\n";
    let Some((_, marks)) = removed_checks("lemma-divisor", parts, main) else {
        return;
    };
    assert_eq!(marks["fill"], 1);
}

/// A generic function that is used with a class that has invariants gets them
/// back from the methods it calls through a trait, also when the trait, the
/// class and the function are in an imported module.
#[test]
fn a_generic_caller_keeps_the_invariant_of_an_imported_class() {
    let parts = r#"
public trait Runner:
    def begin(mut self, step: int64) -> Result[None, str]

public class Engine:
    public items: list[int64]
    public count: int64
    invariant 0 <= self.count and self.count < len(self.items)

impl Runner for Engine:
    def begin(mut self, step: int64) -> Result[None, str]:
        if step > 5:
            return Result.Err("no")
        self.count = 0
        return Result.Ok(None)

public def fill(values: mut list[int64], at: int64):
    requires 0 <= at and at < len(values)
    values[at] = 7

def turn[R: Runner](runner: mut R) -> Result[None, str]:
    for step in range(3):
        try runner.begin(step)
    return Result.Ok(None)

public def run[R: Runner](runner: mut R) -> Result[None, str]:
    for _ in range(3):
        try turn(runner)
    return Result.Ok(None)
"#;
    let main = r#"
import parts

def drive[R: parts.Runner](runner: mut R) -> Result[None, str]:
    return parts.run(runner)

def main():
    mut engine = parts.Engine(items=[1, 2], count=0)
    print(drive(engine).is_ok())
    mut xs = [1, 2]
    parts.fill(xs, 1)
    print(xs[1])
"#;
    let Some((_, marks)) = removed_checks("generic-caller", parts, main) else {
        return;
    };
    assert_eq!(marks["fill"], 1);
}

#[test]
fn a_check_the_passed_level_asks_about_gets_the_usual_limit() {
    let parts = r#"
public def powers(count: int64) -> list[int64]:
    requires 0 <= count and count < 100
    ensures forall(k in range(len(result)), result[k] == k * k)
    mut out: list[int64] = []
    for i in range(count):
        invariant len(out) == i
        invariant forall(k in range(len(out)), out[k] == k * k)
        out.append(i * i)
    return out
"#;
    let main = "from parts import powers\n\ndef main():\n    print(len(powers(9)))\n";
    // Nothing left to ask the solver: only a check that was proved before
    // may still go to it.
    let removed = |passed_level| {
        let options = Options {
            undecided_limit: Some(0),
            timeout_ms: 1_000,
            passed_level,
            ..Options::default()
        };
        removed_checks_with("passed", parts, main, &options).map(|(removed, _)| removed)
    };
    let (Some(unknown), Some(contracts), Some(strict)) = (
        removed(None),
        removed(Some(Level::Contracts)),
        removed(Some(Level::Strict)),
    ) else {
        return;
    };
    assert!(
        unknown.assertions < contracts.assertions,
        "{unknown:?} {contracts:?}"
    );
    assert_eq!(contracts.assertions, strict.assertions);
    assert!(
        contracts.arithmetic < strict.arithmetic,
        "{contracts:?} {strict:?}"
    );
}

#[test]
fn a_lemma_call_and_ghost_code_leave_the_checks_around_them_removable() {
    let program = |step: &str, index: &str| {
        format!(
            r#"
lemma def fine(xs: list[int64]):
    requires len(xs) > 2
    ensures len(xs) > 1

public def tail(xs: list[int64], at: int64) -> list[int64]:
    requires len(xs) > 2
    first = xs[0]
    {step}
    second = xs[{index}]
    mut out: list[int64] = []
    for i in range(first.wrapping_add(second)):
        invariant forall(k in range(len(out)), 0 <= out[k])
        out.append(i)
    return out
"#
        )
    };
    let main = "from parts import tail\n\ndef main():\n    print(len(tail([1, 2, 3], 1)))\n";
    let removed = |step: &str, index: &str| {
        removed_checks("ghost-code", &program(step, index), main).map(|(removed, _)| removed)
    };
    let Some(plain) = removed("pass", "1") else {
        return;
    };
    assert!(plain.assertions > 0 && plain.bounds > 0, "{plain:?}");
    for step in [
        "fine(xs)",
        "ghost size = len(xs)",
        "assert len(xs) > 1 by fine(xs)",
    ] {
        let with_step = removed(step, "1").expect("a solver");
        assert_eq!(with_step.bounds, plain.bounds, "{step}");
        assert_eq!(with_step.arithmetic, plain.arithmetic, "{step}");
        assert!(
            with_step.assertions >= plain.assertions,
            "{step}: {with_step:?} {plain:?}"
        );
        // A check of the program stays a check after ghost code: when it is
        // not proved, only it stays.
        let open = removed(step, "at").expect("a solver");
        assert_eq!(open.bounds, plain.bounds - 1, "{step}");
    }
}
