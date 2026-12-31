//! Per-function proof statuses, `@verified`, `@trusted`, and `todo` stubs
//! (ADR-0221).

use super::*;

fn solver_available() -> bool {
    let found = smt::SolverCommand::find(None).is_ok();
    assert!(
        found || std::env::var_os("CI").is_none(),
        "CI must install an SMT solver for the verifier tests"
    );
    if !found {
        eprintln!("skipping: no SMT solver on PATH");
    }
    found
}

fn verify_with(source: &str, options: &Options) -> Option<Report> {
    if !solver_available() {
        return None;
    }
    let program = crate::check_source(source).expect("the program checks");
    let module = crate::mir::lower_for_verification(&program);
    Some(verify_module(&program, &module, options).expect("the verifier runs"))
}

fn verify(source: &str) -> Option<Report> {
    verify_with(source, &Options::default())
}

/// Each function of the report as `name status proved/checks`.
fn statuses(report: &Report) -> Vec<String> {
    report
        .function_reports
        .iter()
        .map(|function| {
            format!(
                "{} {} {}/{}",
                function.name,
                function.status.name(),
                function.proved,
                function.checks
            )
        })
        .collect()
}

fn check_error(source: &str) -> crate::diag::Diagnostic {
    match crate::check_source(source) {
        Ok(_) => panic!("the program must not check:\n{source}"),
        Err(error) => error,
    }
}

const STATUSES: &str = r#"
def clamp(x: int64, lo: int64, hi: int64) -> int64:
    requires lo <= hi
    ensures lo <= result and result <= hi
    if x < lo:
        return lo
    if x > hi:
        return hi
    return x

def add(a: int64, b: int64) -> int64:
    return a + b

def bad(x: int64) -> int64:
    ensures result > x
    return x

@trusted("reads the host clock")
def later(x: int64) -> int64:
    ensures result > x
    assert x < 0
    return x + 1

def stub(x: int64) -> int64:
    requires x > 0
    ensures result > x
    todo

def uses(x: int64) -> int64:
    requires 0 < x and x < 100
    ensures result > x + 1
    return later(stub(x))

def main():
    print(clamp(5, 0, 10))
"#;

#[test]
fn every_function_gets_one_of_four_statuses() {
    let Some(report) = verify(STATUSES) else {
        return;
    };
    assert_eq!(
        statuses(&report),
        [
            "clamp proved 1/1",
            "add runtime-checked 0/1",
            "bad failed 0/1",
            "later trusted 0/0",
            "stub runtime-checked 0/1",
            // The stub's and the trusted function's `ensures` prove the
            // caller's, and the stub's `requires` is proved at the call.
            "uses proved 3/3",
            "main proved 1/1",
        ],
        "{report:#?}"
    );
    let later = &report.function_reports[3];
    assert_eq!(
        later.marker,
        Some(crate::ast::ProofMarker::Trusted {
            reason: "reads the host clock".to_string(),
            span: Span::new(18, 1),
        })
    );
    assert_eq!(report.count_status(FunctionStatus::Proved), 3);
    assert_eq!(report.count_status(FunctionStatus::RuntimeChecked), 2);
    assert_eq!(report.count_status(FunctionStatus::Trusted), 1);
    assert_eq!(report.count_status(FunctionStatus::Failed), 1);
    assert_eq!(report.todos(), 1);
    assert_eq!(report.not_modeled(), 0);
}

#[test]
fn a_trusted_body_holds_no_checks_of_its_own() {
    let Some(report) = verify(STATUSES) else {
        return;
    };
    // The `assert x < 0` of `later` would fail; the body is not checked.
    assert!(
        report
            .obligations
            .iter()
            .all(|obligation| obligation.function != "later"),
        "{report:#?}"
    );
}

#[test]
fn a_lambda_in_a_trusted_body_shares_its_trust() {
    let source = r#"
@trusted("the values are small")
def doubled(values: list[int64]) -> int64:
    lazy = (v * 2 for v in values)
    return sum(lazy.collect())

def tripled(values: list[int64]) -> int64:
    lazy = (v * 3 for v in values)
    return sum(lazy.collect())

@trusted("the values are small")
def doubler() -> def(int64) -> int64:
    return lambda v: v * 2

def tripler() -> def(int64) -> int64:
    return lambda v: v * 3

@trusted("the values are small")
def stored_doubled(values: list[int64]) -> int64:
    stored = (v * 2 for v in values)
    return sum(stored)

def stored_tripled(values: list[int64]) -> int64:
    stored = (v * 3 for v in values)
    return sum(stored)

@trusted("the values are small")
def fused_doubled(values: list[int64]) -> int64:
    return sum(v * 2 for v in values)

def fused_tripled(values: list[int64]) -> int64:
    return sum(v * 3 for v in values)

def main():
    print(doubled([1, 2]))
    print(tripled([1, 2]))
    print(doubler()(1))
    print(tripler()(1))
    print(stored_doubled([1, 2]))
    print(stored_tripled([1, 2]))
    print(fused_doubled([1, 2]))
    print(fused_tripled([1, 2]))
"#;
    let Some(report) = verify(source) else {
        return;
    };
    let open = |function: &str| {
        report.obligations.iter().any(|obligation| {
            obligation.function.starts_with(function) && obligation.status != Status::Proved
        })
    };
    assert!(!open("doubled"), "{report:#?}");
    assert!(!open("doubler"), "{report:#?}");
    assert!(open("tripler::__lambda_"), "{report:#?}");
    assert!(open("tripled"), "{report:#?}");
    // A fused producer's overflow belongs to the enclosing function, also
    // when a variable holds the generator first.
    assert!(!open("stored_doubled"), "{report:#?}");
    assert!(open("stored_tripled"), "{report:#?}");
    assert!(!open("stored_tripled::__lambda_"), "{report:#?}");
    assert!(!open("fused_doubled"), "{report:#?}");
    assert!(
        report
            .obligations
            .iter()
            .any(|check| { check.function == "fused_tripled" && check.status != Status::Proved }),
        "{report:#?}"
    );
}

#[test]
fn a_todo_stub_is_reported_and_ends_its_path() {
    let Some(report) = verify(STATUSES) else {
        return;
    };
    let todo = report
        .obligations
        .iter()
        .find(|obligation| obligation.kind == ObligationKind::Todo)
        .expect("the stub has a todo check");
    assert_eq!(todo.function, "stub");
    assert_eq!(todo.span, Span::new(27, 5));
    // The `ensures` past the stub is not a check: no path reaches it.
    assert!(!report
        .obligations
        .iter()
        .any(|obligation| obligation.function == "stub"
            && obligation.kind == ObligationKind::Ensures));
    let diagnostic = report
        .diagnostics()
        .into_iter()
        .find(|diagnostic| diagnostic.code == "AU5150")
        .expect("the stub has a diagnostic");
    assert_eq!(diagnostic.message, "`stub` is a `todo` stub");
}

#[test]
fn a_written_check_that_is_not_modeled_fails_its_function() {
    let source = r#"
def parts(x: float64) -> float64:
    ensures result >= 0.0
    return x ** 2.0

def main():
    print(parts(1.5))
"#;
    let Some(report) = verify(source) else {
        return;
    };
    assert_eq!(
        statuses(&report),
        ["parts failed 0/2", "main proved 0/0"],
        "{report:#?}"
    );
}

#[test]
fn a_verified_function_with_an_open_implicit_check_fails() {
    let source = r#"
@verified
def add(a: int64, b: int64) -> int64:
    return a + b

@verified
def stub(x: int64) -> int64:
    todo

@verified
def half(x: int64) -> int64:
    requires x >= 0
    ensures result <= x
    return x // 2

def main():
    print(half(4))
"#;
    let Some(report) = verify(source) else {
        return;
    };
    assert_eq!(
        statuses(&report),
        [
            "add failed 0/1",
            "stub failed 0/1",
            "half proved 3/3",
            "main proved 1/1"
        ],
        "{report:#?}"
    );
    let unverified: Vec<&str> = report
        .unverified()
        .map(|marked| marked.function.as_str())
        .collect();
    assert_eq!(unverified, ["add", "stub"]);
}

#[test]
fn markers_on_methods_are_read() {
    let source = r#"
class Counter:
    count: int64

    @trusted("the count is bounded elsewhere")
    def bump(mut self):
        self.count = self.count + 1

    @verified
    def read(self) -> int64:
        return self.count

def main():
    mut counter = Counter(count=0)
    counter.bump()
    print(counter.read())
"#;
    let Some(report) = verify(source) else {
        return;
    };
    let methods: Vec<(&str, &str)> = report
        .function_reports
        .iter()
        .filter(|function| function.name.starts_with("Counter."))
        .map(|function| (function.name.as_str(), function.status.name()))
        .collect();
    assert_eq!(
        methods,
        [("Counter.bump", "trusted"), ("Counter.read", "proved")],
        "{report:#?}"
    );
}

#[test]
fn a_build_proves_no_access_in_a_trusted_body() {
    let source = r#"
@trusted("the index comes from the host")
def first(xs: list[int64]) -> int64:
    requires len(xs) > 0
    return xs[0]

def also_first(xs: list[int64]) -> int64:
    requires len(xs) > 0
    return xs[0]

def main():
    print(first([1, 2]))
    print(also_first([1, 2]))
"#;
    let options = Options {
        prove_sites: true,
        ..Options::default()
    };
    let Some(report) = verify_with(source, &options) else {
        return;
    };
    assert!(
        report
            .proved_sites
            .iter()
            .any(|(function, _, _)| function == "also_first"),
        "{:?}",
        report.proved_sites
    );
    assert!(
        report
            .proved_sites
            .iter()
            .all(|(function, _, _)| function != "first"),
        "{:?}",
        report.proved_sites
    );
}

/// The proved sites of each function in `names`, counted.
fn sites_of(report: &Report, names: &[&str]) -> Vec<usize> {
    names
        .iter()
        .map(|name| {
            report
                .proved_sites
                .iter()
                .filter(|(function, _, _)| function == name)
                .count()
        })
        .collect()
}

#[test]
fn a_build_asks_only_the_engine_past_the_undecided_limit() {
    let source = r#"
def next(x: int64) -> int64:
    requires 0 <= x and x < 100
    return x + 1

def square(x: int64) -> int64:
    requires -100 <= x and x <= 100
    return x * x

def main():
    print(next(1) + square(2))
"#;
    let build = |undecided_limit| {
        let options = Options {
            prove_sites: true,
            sites_only: true,
            undecided_limit,
            ..Options::default()
        };
        verify_with(source, &options)
    };
    let (Some(all), Some(engine_only)) = (build(None), build(Some(0))) else {
        return;
    };
    let names = ["next", "square"];
    assert_eq!(sites_of(&all, &names), [1, 1]);
    // The product needs the solver, which is not asked.
    assert_eq!(sites_of(&engine_only, &names), [1, 0]);
}

#[test]
fn a_build_keeps_a_check_that_one_path_leaves_open() {
    // `at` may read one past the end when `wrap` is false.
    let source = r#"
def at(xs: list[int64], i: int64, wrap: bool) -> int64:
    requires 0 <= i and i <= len(xs)
    mut k = i
    if wrap:
        k = 0
    return xs[k]

def safe(xs: list[int64], i: int64, wrap: bool) -> int64:
    requires 0 <= i and i < len(xs)
    mut k = i
    if wrap:
        k = 0
    return xs[k]

def main():
    print(at([1], 0, false) + safe([1], 0, true))
"#;
    let options = Options {
        prove_sites: true,
        sites_only: true,
        ..Options::default()
    };
    let Some(report) = verify_with(source, &options) else {
        return;
    };
    assert_eq!(sites_of(&report, &["at", "safe"]), [0, 1]);
    // A build reads the sites and nothing else.
    assert!(report.obligations.is_empty(), "{:?}", report.obligations);
}

#[test]
fn a_trusted_lemma_call_keeps_every_check_in_a_build() {
    let source = r#"
lemma def positive(x: int64):
    requires x > 0
    ensures x >= 1
    pass

@trusted("the caller is not proved")
def risky(x: int64) -> int64:
    positive(x)
    return x

def at(xs: list[int64]) -> int64:
    requires len(xs) > 0
    return xs[0]

def main():
    print(risky(0))
    print(at([1]))
"#;
    let options = Options {
        prove_sites: true,
        ..Options::default()
    };
    let Some(report) = verify_with(source, &options) else {
        return;
    };
    // The lemma call's `requires` is erased at run time, and nothing
    // proves it in a trusted body, so no access counts as proved.
    assert!(report.proved_sites.is_empty(), "{:?}", report.proved_sites);
}

#[test]
fn a_todo_stub_checks_and_runs_as_a_stop() {
    let source = "def later(x: int64) -> int64:\n    requires x > 0\n    todo\n\n\
def maybe(x: int64) -> int64:\n    if x > 0:\n        todo\n    return x\n\n\
def main():\n    print(maybe(0))\n";
    crate::check_source(source).expect("a todo stub stands in for a body");
}

#[test]
fn proof_markers_reject_wrong_forms() {
    let cases = [
        (
            "@trusted\ndef f() -> int64:\n    return 1\n",
            "`@trusted` needs a reason",
        ),
        (
            "@trusted(\"  \")\ndef f() -> int64:\n    return 1\n",
            "`@trusted` needs a reason that is not empty",
        ),
        (
            "@trusted(1)\ndef f() -> int64:\n    return 1\n",
            "the reason of `@trusted` must be a string literal",
        ),
        (
            "@trusted(\"a\", \"b\")\ndef f() -> int64:\n    return 1\n",
            "`@trusted` takes one string",
        ),
        (
            "@verified(1)\ndef f() -> int64:\n    return 1\n",
            "`@verified` takes no arguments",
        ),
        (
            "@verified\n@trusted(\"x\")\ndef f() -> int64:\n    return 1\n",
            "either `@verified` or `@trusted`, not both",
        ),
        (
            "@verified\n@verified\ndef f() -> int64:\n    return 1\n",
            "only once",
        ),
    ];
    for (source, expected) in cases {
        let error = check_error(source);
        assert_eq!(error.code, "AU2150", "{source}: {error:?}");
        assert!(
            error.message.contains(expected),
            "{source}: {}",
            error.message
        );
    }
    // A `spec def` or `lemma def` takes no decorator line at all.
    for source in [
        "@verified\nspec def f(x: int64) -> bool:\n    return x > 0\n",
        "@trusted(\"x\")\nlemma def f(x: int64):\n    requires x > 0\n    ensures x >= 1\n    pass\n",
    ] {
        assert_eq!(check_error(source).code, "AU2047", "{source}");
    }
}

#[test]
fn markers_mix_with_ordinary_decorators() {
    let source = r#"
def traced(f: own Callable[def(x: int64) -> int64]) -> Callable[def(x: int64) -> int64]:
    return f

@verified
@traced
def double(x: int64) -> int64:
    requires 0 <= x and x < 1000
    return x * 2

def main():
    print(double(3))
"#;
    let program = crate::check_source(source).expect("the program checks");
    let marked = program
        .functions
        .values()
        .find(|function| function.decl.name.ends_with("double"))
        .expect("the body function");
    assert!(matches!(
        marked.decl.proof,
        Some(crate::ast::ProofMarker::Verified { .. })
    ));
    assert!(marked.decl.decorators.iter().all(|d| d.text != "@verified"));
}

#[test]
fn a_trusted_body_with_raw_memory_effects_is_skipped() {
    if !solver_available() {
        return;
    }
    let package =
        std::env::temp_dir().join(format!("aura-verify-trusted-raw-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&package);
    std::fs::create_dir_all(package.join("src")).expect("temp dir");
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/typed-pointers/verify");
    std::fs::copy(fixture.join("Aura.toml"), package.join("Aura.toml")).expect("manifest");
    let source = std::fs::read_to_string(fixture.join("src/main.au"))
        .expect("the fixture")
        .replace(
            "def write_raw(",
            "@trusted(\"writes through a raw address\")\ndef write_raw(",
        );
    let path = package.join("src/main.au");
    std::fs::write(&path, source).expect("write main.au");
    let options = Options {
        prove_sites: true,
        ..Options::default()
    };
    let report = crate::verify_path(&path, &options).expect("the pointer program checks");
    std::fs::remove_dir_all(package).expect("remove the package");
    let write_raw = report
        .function_reports
        .iter()
        .find(|function| function.name == "write_raw")
        .expect("write_raw is reported");
    assert_eq!(write_raw.status, FunctionStatus::Trusted);
    assert!(report
        .obligations
        .iter()
        .all(|obligation| obligation.function != "write_raw"));
    // Its callers still cannot be followed.
    assert!(report.obligations.iter().any(|obligation| {
        obligation.function == "relay"
            && matches!(&obligation.status, Status::Unsupported(reason) if reason.contains("raw memory"))
    }));
}

#[test]
fn impl_and_property_methods_take_proof_markers() {
    // A trait implementation cannot add a `requires`, so `@trusted` is how
    // a method that may trap reports that its checks stay (ADR-0290).
    let source = r#"
class Money:
    cents: int64

    @property
    @allow("missing-contract")
    public def doubled(self) -> int64:
        return self.cents * 2

impl Add[Money, Money] for Money:
    @trusted("cents of one ledger stay far below the int64 limit")
    def add(self, rhs: Money) -> Money:
        return Money(cents=self.cents + rhs.cents)

def main():
    total = Money(cents=1) + Money(cents=2)
    print(total.cents + total.doubled)
"#;
    let program = crate::check_source(source).expect("markers on impl and property methods");
    let add = program
        .module
        .items
        .iter()
        .find_map(|item| match item {
            crate::ast::Item::Impl(implementation) => implementation.methods.first(),
            _ => None,
        })
        .expect("the impl method");
    assert!(add.proof.as_ref().is_some_and(|marker| marker.is_trusted()));
    let Some(report) = verify(source) else {
        return;
    };
    let shown = statuses(&report);
    assert!(
        shown
            .iter()
            .any(|line| line.starts_with("Add for Money.add trusted")),
        "{shown:?}"
    );
    // Any other decorator on an impl method is still refused.
    let error = check_error(
        "class C:\n    x: int64\n\nimpl Display for C:\n    @trusted(\"r\")\n    @cached\n    def display(self) -> str:\n        return \"c\"\n",
    );
    assert!(
        error
            .message
            .contains("only `@trusted`, `@verified` and `@allow`"),
        "{error:?}"
    );
}

#[test]
fn an_impl_method_takes_no_decorator_but_a_proof_marker() {
    let source = r#"
class Money:
    cents: int64

impl Add[Money, Money] for Money:
    @trusted("cents stay small")
    @inline
    def add(self, rhs: Money) -> Money:
        return Money(cents=self.cents + rhs.cents)
"#;
    let error = crate::parse_source(source).expect_err("only proof markers");
    assert!(
        format!("{error:?}").contains("takes only `@trusted`, `@verified` and `@allow`"),
        "{error:?}"
    );
}

#[test]
fn a_build_keeps_the_checks_that_evaluate_a_requires() {
    // The walk assumes `g`'s `requires`, which also says its sum does not
    // overflow. A call from a trusted function relies on the run-time
    // check of the clause, so the sum's own check must stay: without it,
    // `g(1)` would wrap to a negative sum and pass.
    let source = r#"
def g(x: int64) -> int64:
    requires x + 9223372036854775807 < 0
    return 0

def h(x: int64) -> int64:
    requires x < 100
    return x + 1

@trusted("calls g against its contract")
def main():
    print(g(1))
    print(h(1))
"#;
    let options = Options {
        prove_sites: true,
        ..Options::default()
    };
    let Some(report) = verify_with(source, &options) else {
        return;
    };
    assert!(
        report
            .proved_sites
            .iter()
            .all(|(function, _, _)| function != "g"),
        "{:?}",
        report.proved_sites
    );
    assert!(
        report
            .proved_sites
            .iter()
            .any(|(function, _, _)| function == "h"),
        "{:?}",
        report.proved_sites
    );
}
