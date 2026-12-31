use super::*;

/// Verifies `source` with the solver on this machine. Without one the test
/// is skipped, except under CI, which installs a pinned Z3.
fn verify(source: &str) -> Option<Report> {
    verify_with(source, &Options::default())
}

fn verify_with(source: &str, options: &Options) -> Option<Report> {
    if smt::SolverCommand::find(options.solver.as_deref()).is_err() {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must install an SMT solver for the verifier tests"
        );
        eprintln!("skipping: no SMT solver on PATH");
        return None;
    }
    let program = crate::check_source(source).expect("the program checks");
    let module = crate::mir::lower_for_verification(&program);
    Some(verify_module(&program, &module, options).expect("the verifier runs"))
}

/// The proved sites that are not the code of a check: accesses, and
/// arithmetic that may trap. `source` is the program `report` is about.
pub(super) fn step_sites(source: &str, report: &Report) -> Vec<(String, usize, usize)> {
    let program = crate::check_source(source).expect("the program checks");
    let module = crate::mir::lower_for_verification(&program);
    module_step_sites(&module, report)
}

fn module_step_sites(
    module: &crate::mir::MirModule,
    report: &Report,
) -> Vec<(String, usize, usize)> {
    let is_step = |(name, block, position): &&(String, usize, usize)| {
        let function = module.functions.iter().find(|f| &f.name == name);
        let instruction = function.and_then(|f| f.blocks[*block].instructions.get(*position));
        instruction.is_some_and(|found| !matches!(found, crate::mir::Instruction::ProofStep(_)))
    };
    report
        .proved_sites
        .iter()
        .filter(is_step)
        .cloned()
        .collect()
}

/// Each obligation that was not proved, as `line kind status`.
fn open_checks(report: &Report) -> Vec<String> {
    report
        .obligations
        .iter()
        .filter(|obligation| obligation.status != Status::Proved)
        .map(|obligation| {
            let status = match &obligation.status {
                Status::Proved => "proved",
                Status::Failed { .. } => "failed",
                Status::Unknown => "unknown",
                Status::Unsupported(_) => "unsupported",
            };
            format!(
                "{} {} {status}",
                obligation.span.line,
                obligation.kind.name()
            )
        })
        .collect()
}

/// Verifies a program that must prove completely, and runs it to show the
/// interpreter agrees that no check fails.
fn assert_proved(source: &str) {
    let Some(report) = verify(source) else {
        return;
    };
    assert_eq!(open_checks(&report), Vec::<String>::new(), "{report:#?}");
    assert!(report.is_proved());
    assert!(!report.obligations.is_empty());
    crate::run_source(source).expect("a proved program runs without a failed check");
}

fn assert_open(source: &str, expected: &[&str]) -> Option<Report> {
    let report = verify(source)?;
    assert_eq!(open_checks(&report), expected, "{report:#?}");
    Some(report)
}

#[test]
fn proves_contracts_traps_and_loop_invariants() {
    assert_proved(
        r#"
def find(xs: list[int64], key: int64) -> int64:
    ensures result >= -1 and result < len(xs)
    mut lo = 0
    mut hi = len(xs)
    while lo < hi:
        invariant 0 <= lo and lo <= hi and hi <= len(xs)
        decreases hi - lo
        mid = lo + (hi - lo) // 2
        if xs[mid] < key:
            lo = mid + 1
        elif xs[mid] > key:
            hi = mid
        else:
            return mid
    return -1

def clamp(x: int64, lo: int64, hi: int64) -> int64:
    requires lo <= hi
    ensures lo <= result and result <= hi
    if x < lo:
        return lo
    if x > hi:
        return hi
    return x

def use_clamp(x: int64) -> int64:
    y = clamp(x, 0, 10)
    assert y >= 0
    return y * 2

def sum_to(n: int64) -> int64:
    requires 0 <= n and n <= 1000
    mut i = 0
    mut acc = 0
    while i < n:
        invariant 0 <= i and i <= n
        invariant 0 <= acc and acc <= i * 1000
        acc += i
        i += 1
    return acc

def push(xs: mut list[int64], x: int64):
    ensures len(xs) == len(old(xs)) + 1
    ensures xs[len(xs) - 1] == x
    xs.append(x)

def use_push():
    mut xs = [1, 2]
    push(xs, 3)
    assert len(xs) == 3
    assert xs[2] == 3

def safe_div(a: int64, b: int64) -> int64:
    requires b != 0
    requires not (a == -9223372036854775807 - 1 and b == -1)
    return a // b

def last(xs: list[int64]) -> int64:
    requires len(xs) > 0
    return xs[-1]

def first_zero(xs: list[int64]) -> int64:
    mut i = 0
    while true:
        if i >= len(xs):
            break
        if xs[i] == 0:
            return i
        i += 1
    return -1

def main():
    print(find([1, 3, 5], 3))
    print(use_clamp(5))
    print(sum_to(10))
    use_push()
    print(safe_div(7, 2))
    print(last([4]))
    print(first_zero([1, 0]))
"#,
    );
}

#[test]
fn integer_division_and_negative_indexing_follow_the_language() {
    assert_proved(
        r#"
def main():
    assert -7 // 2 == -4
    assert -7 % 2 == 1
    assert 7 % -2 == -1
    assert 7 // -2 == -4
    assert 7 // 2 == 3
    xs = [10, 20, 30]
    assert xs[-1] == 30
    assert xs[-3] == 10
    assert len(xs) == 3
    mut ys = [1]
    ys.append(2)
    ys[0] = 5
    assert ys[0] + ys[1] == 7
    assert ys.pop() == 2
    assert len(ys) == 1
"#,
    );
    assert_open(
        r#"
def main():
    assert -7 // 2 == -3
"#,
        &["3 assert failed"],
    );
}

#[test]
fn a_call_proves_requires_and_assumes_ensures_only_after_it() {
    let report = assert_open(
        r#"
def clamp(x: int64, lo: int64, hi: int64) -> int64:
    requires lo <= hi
    ensures lo <= result and result <= hi
    if x < lo:
        return lo
    if x > hi:
        return hi
    return x

def bad(x: int64) -> int64:
    return clamp(x, 10, 0)

def main():
    print(bad(1))
"#,
        &["12 requires failed"],
    );
    if let Some(report) = report {
        let failed = report
            .obligations
            .iter()
            .find(|obligation| obligation.kind == ObligationKind::Requires)
            .expect("the requires obligation");
        assert_eq!(failed.function, "bad");
        assert!(failed.message.contains("`requires` of `clamp`"));
        let diagnostics = report.diagnostics();
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].code, "AU5101");
    }
}

#[test]
fn reports_overflow_with_a_counterexample() {
    let Some(report) = assert_open(
        r#"
def double(x: int64) -> int64:
    return x * 2

def main():
    print(double(2))
"#,
        &["3 overflow failed"],
    ) else {
        return;
    };
    let Status::Failed { counterexample, .. } = &report.obligations[0].status else {
        panic!("a failed overflow");
    };
    assert_eq!(counterexample.len(), 1);
    assert_eq!(counterexample[0].0, "x");
    let x: i128 = counterexample[0].1.parse().expect("an integer");
    assert!(x * 2 > i64::MAX as i128 || x * 2 < i64::MIN as i128);
    let rendered = report.diagnostics()[0].render_with_source("double.au", "");
    assert!(rendered.contains("counterexample: x = "), "{rendered}");
}

#[test]
fn loop_invariants_must_hold_on_entry_and_be_preserved() {
    assert_open(
        r#"
def entry(n: int64) -> int64:
    mut i = 1
    while i < n:
        invariant i == 0
        i += 1
    return i

def kept(n: int64) -> int64:
    requires n >= 0
    mut i = 0
    while i < n:
        invariant i <= 5
        i += 1
    return i

def main():
    print(entry(1))
    print(kept(3))
"#,
        &["5 loop invariant failed", "13 loop invariant failed"],
    );
}

#[test]
fn decreases_must_shrink_and_stay_non_negative() {
    assert_open(
        r#"
def stuck(n: int64) -> int64:
    requires n >= 0
    mut i = n
    while i > 0:
        invariant i >= 0
        decreases i
        if i > 100:
            i -= 1
    return i

def main():
    print(stuck(0))
"#,
        &["7 decreases failed"],
    );
}

#[test]
fn models_enums_tuples_classes_and_unions() {
    assert_proved(
        r#"
enum Shape:
    Circle(int64)
    Rect(int64, int64)

def width(s: Shape) -> int64:
    match s:
        case Circle(r):
            return r // 2
        case Rect(w, h):
            return w // 2

def tag(s: Shape) -> int64:
    ensures result == 1
    match Shape.Rect(1, 2):
        case Circle(_):
            return 0
        case Rect(w, h):
            return w

def maybe(xs: list[int64], i: int64) -> int64 | None:
    if 0 <= i and i < len(xs):
        return xs[i]
    return None

def use_maybe(xs: list[int64]) -> int64:
    v = maybe(xs, 0)
    if v is None:
        return 0
    return v // 2

def pair_sum(p: (int32, int32)) -> int64:
    a, b = p
    return (a as int64) + (b as int64)

class Point:
    x: int32
    y: int32

def norm1(p: Point) -> int64:
    return abs(p.x as int64) + abs(p.y as int64)

def moved(p: Point) -> Point:
    ensures result.x == 0
    return Point(x=0, y=p.y)

def main():
    print(width(Shape.Circle(1)))
    print(tag(Shape.Circle(1)))
    print(use_maybe([3]))
    print(pair_sum((1, 2)))
    print(norm1(Point(x=1, y=-2)))
    print(moved(Point(x=1, y=2)).x)
"#,
    );
}

#[test]
fn class_invariants_hold_at_construction_and_around_public_methods() {
    assert_open(
        r#"
class Account:
    balance: int64
    invariant self.balance >= 0
    invariant self.balance <= 1000000

    public def deposit(mut self, amount: int64):
        requires amount > 0 and amount <= 1000
        if self.balance + amount <= 1000000:
            self.balance += amount

    public def drain(mut self):
        self.balance -= 1

def main():
    mut a = Account(balance=1)
    a.deposit(5)
    b = Account(balance=-1)
    print(a.balance + b.balance)
"#,
        &["13 class invariant failed", "18 class invariant failed"],
    );
}

#[test]
fn reports_steps_outside_the_modeled_subset() {
    assert_open(
        r#"
def power(a: float64, b: float64) -> float64:
    return a ** b

def main():
    print(power(1.0, 2.0))
"#,
        &["3 overflow unsupported"],
    );
}

#[test]
fn a_missing_solver_is_au5103() {
    let program = crate::check_source("def main():\n    print(1)\n").expect("checks");
    let module = crate::mir::lower_for_verification(&program);
    let options = Options {
        solver: Some("/nonexistent/z3".to_string()),
        ..Options::default()
    };
    let error = verify_module(&program, &module, &options).expect_err("no solver");
    assert_eq!(error.code, "AU5103");
    let options = Options {
        solver: Some("/bin/sh".to_string()),
        ..Options::default()
    };
    let error = verify_module(&program, &module, &options).expect_err("not a solver");
    assert_eq!(error.code, "AU5103");
}

#[test]
fn the_function_filter_limits_the_report() {
    let options = Options {
        function_filter: Some("double".to_string()),
        ..Options::default()
    };
    let Some(report) = verify_with(
        "def double(x: int64) -> int64:\n    return x * 2\n\ndef main():\n    print(1 + 1)\n",
        &options,
    ) else {
        return;
    };
    assert_eq!(report.functions, 1);
    assert_eq!(report.obligations.len(), 1);
}

#[test]
fn solver_answers_parse() {
    assert_eq!(smt::render_int("(- 5)"), "-5");
    assert_eq!(smt::render_int(" 7 "), "7");
    assert_eq!(
        smt::render_int("(fp #b0 #b01111111111 #x0000000000000)"),
        "1"
    );
    assert_eq!(
        smt::render_int("(fp #b1 #b10000000 #b10000000000000000000000)"),
        "-3"
    );
    // A value with a long decimal expansion is written with an exponent.
    let fp64 = |value: f64| {
        let bits = value.to_bits();
        format!(
            "(fp #b{} #b{:011b} #b{:052b})",
            bits >> 63,
            (bits >> 52) & 0x7ff,
            bits & ((1 << 52) - 1)
        )
    };
    for (value, rendered) in [
        (5e-324, "5e-324"),
        (-2.5e300, "-2.5e300"),
        (0.00001, "0.00001"),
        (1234567.5, "1234567.5"),
        (1e16, "1e16"),
    ] {
        assert_eq!(smt::render_int(&fp64(value)), rendered);
    }
    assert_eq!(
        smt::render_int("(fp #b0 #b11111110 #b00000000000000000000000)"),
        "1.7014118e38"
    );
    for (special, rendered) in [
        ("(_ +zero 11 53)", "0.0"),
        ("(_ -zero 11 53)", "-0.0"),
        ("(_ +oo 8 24)", "inf"),
        ("(_ -oo 8 24)", "-inf"),
        ("(_ NaN 11 53)", "nan"),
        ("(_ bv5 8)", "(_ bv5 8)"),
        ("(fp #b0 #b01 #b1)", "(fp #b0 #b01 #b1)"),
        ("(fq #b0 #b0 #b0)", "(fq #b0 #b0 #b0)"),
    ] {
        assert_eq!(smt::render_int(special), rendered);
    }
}

#[test]
fn proves_spec_defs_methods_loans_merges_and_list_operations() {
    assert_proved(
        r#"
enum Res:
    Good(int64)
    Bad

class Box:
    v: int64

    def set(mut self, x: int64):
        ensures self.v == x
        self.v = x

spec def small(x: int64) -> bool:
    return -100 <= x and x <= 100

spec def both_small(a: int64, b: int64) -> bool:
    return small(a) and small(b)

def add_small(a: int64, b: int64) -> int64:
    requires both_small(a, b)
    ensures result == a + b
    return a + b

def pick(c: bool, a: int64, b: int64) -> int64:
    ensures result == (a if c else b)
    if c:
        return a
    return b

def chain(x: int64) -> int64:
    requires 0 <= x < 10
    ensures 0 <= result <= 20
    return x * 2

def fancy(xs: list[int64], t: (int64, int64), b: Box) -> int64:
    requires len(xs) > 2 and xs[0] == 1 and t[0] == 3 and b.v == 4
    requires abs(t[1]) < 10 and min(t[1], 0) <= 0 and max(t[1], 0) >= 0
    requires not (xs[1] == 5)
    return xs[0] + t[0] + b.v

def bump_all(xs: mut list[int64]):
    for x in mut xs:
        if x < 100 and x > -100:
            x += 1

def merges(c: bool) -> int64:
    mut t = (1, 2)
    mut r = Res.Bad
    mut p = Box(v=1)
    mut u: int64 | None = None
    if c:
        t = (3, 4)
        r = Res.Good(5)
        p = Box(v=2)
        u = 7
    match r:
        case Good(v):
            assert v == 5
        case Bad:
            pass
    a, b = t
    if u is not None:
        return u + a + b + p.v
    return a + b + p.v

def results(x: int64) -> Result[int64, str]:
    if x > 0:
        return Ok(x)
    return Err("neg")

def uses_try(x: int64) -> Result[int64, str]:
    v = try results(x)
    return Ok(v // 1)

def lists():
    mut xs: list[int64] = []
    assert xs.is_empty()
    xs.append(3)
    xs.append(1)
    assert not xs.is_empty()
    assert 3 in xs or true
    xs.sort()
    assert len(xs) == 2
    xs.reverse()
    xs.clear()
    assert len(xs) == 0
    mut ys = [1, 2, 3]
    ys.extend([4])
    zs = ys.copy()
    assert len(zs) == len(ys)
    print(2 ** 3)
    flags = [true, false]
    assert flags[0]
    assert not flags[1]

def methods():
    mut b = Box(v=0)
    b.set(5)
    assert b.v == 5
    print(add_small(b=2, a=1))

def negs(x: int64) -> int64:
    requires x > -1000 and x < 1000
    y = -x
    return -y

def main():
    print(add_small(1, 2))
    print(pick(true, 1, 2))
    print(chain(3))
    print(fancy([1, 2, 3], (3, 4), Box(v=4)))
    mut xs = [1, 2]
    bump_all(xs)
    print(merges(true))
    print(uses_try(3))
    lists()
    methods()
    print(negs(4))
"#,
    );
}

#[test]
fn every_kind_and_status_has_a_report() {
    let kinds = [
        ObligationKind::Overflow,
        ObligationKind::DivisionByZero,
        ObligationKind::IndexInRange,
        ObligationKind::Assert,
        ObligationKind::Requires,
        ObligationKind::Ensures,
        ObligationKind::LoopInvariant,
        ObligationKind::Decreases,
        ObligationKind::ClassInvariant,
        ObligationKind::KeyPresent,
    ];
    let names: Vec<&str> = kinds.iter().map(|kind| kind.name()).collect();
    assert_eq!(
        names,
        [
            "overflow",
            "division by zero",
            "index in range",
            "assert",
            "requires",
            "ensures",
            "loop invariant",
            "decreases",
            "class invariant",
            "key present"
        ]
    );
    let statuses = [
        Status::Proved,
        Status::Unsupported("floats".to_string()),
        Status::Unknown,
        Status::Failed {
            counterexample: Vec::new(),
            path: Vec::new(),
        },
    ];
    let ranks: Vec<u8> = statuses.iter().map(Status::rank).collect();
    assert_eq!(ranks, [0, 1, 2, 3]);
    let report = Report {
        solver: "z3".to_string(),
        functions: 1,
        cached: 0,
        proved_sites: BTreeSet::new(),
        obligations: statuses
            .into_iter()
            .zip(kinds)
            .map(|(status, kind)| ObligationReport {
                kind,
                function: "f".to_string(),
                span: Span { line: 1, column: 1 },
                message: "the check".to_string(),
                status,
                fix: Fix::None,
                id: String::new(),
                library: false,
            })
            .collect(),
        ..Report::default()
    };
    assert_eq!(report.proved(), 1);
    assert!(!report.is_proved());
    let codes: Vec<String> = report
        .diagnostics()
        .into_iter()
        .map(|diagnostic| diagnostic.code.to_string())
        .collect();
    assert_eq!(codes, ["AU5104", "AU5102", "AU5101"]);
}

#[test]
fn trace_prints_the_queries() {
    let options = Options {
        trace: true,
        ..Options::default()
    };
    let Some(report) = verify_with(
        "def double(x: int64) -> int64:\n    requires 0 <= x and x < 10\n    return x * 2\n\ndef main():\n    print(double(2))\n",
        &options,
    ) else {
        return;
    };
    assert!(report.is_proved());
}

/// Every run-pass fixture verifies without the verifier failing, whatever
/// it proves. The short limit keeps the sweep fast; a check the solver
/// cannot decide in time is only reported as unknown.
#[test]
fn every_run_pass_fixture_verifies_without_an_internal_error() {
    if smt::SolverCommand::find(None).is_err() {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must install an SMT solver"
        );
        return;
    }
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/run-pass");
    let mut paths: Vec<_> = std::fs::read_dir(&dir)
        .expect("fixtures")
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "au"))
        .collect();
    paths.sort();
    let options = Options {
        timeout_ms: 200,
        trace: false,
        ..Options::default()
    };
    let mut verified = 0;
    for path in &paths {
        let Ok(program) = crate::check_path(path) else {
            continue;
        };
        let module = crate::mir::lower_for_verification(&program);
        let report = verify_module(&program, &module, &options)
            .unwrap_or_else(|error| panic!("{}: {error:?}", path.display()));
        assert!(report.proved() <= report.obligations.len());
        verified += 1;
    }
    assert!(verified > 500, "only {verified} fixtures checked");
}

/// A directory of stand-in solver scripts for this test.
fn script_dir(test: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("aura-verify-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

#[cfg(unix)]
fn script(dir: &std::path::Path, name: &str, body: &str, executable: bool) -> String {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let path = dir.join(name);
    // A child process writes the file. Were it written here, a process
    // another test forks at that moment would hold it open for writing
    // until its own exec, and running the script meanwhile fails with
    // "Text file busy".
    let mut writer = Command::new("sh")
        .args(["-c", "cat > \"$1\" && chmod \"$2\" \"$1\"", "sh"])
        .arg(&path)
        .arg(if executable { "755" } else { "644" })
        .stdin(Stdio::piped())
        .spawn()
        .expect("sh");
    let mut input = writer.stdin.take().expect("piped stdin");
    input
        .write_all(format!("#!/bin/sh\n{body}").as_bytes())
        .expect("script");
    drop(input);
    assert!(writer.wait().expect("sh").success());
    path.to_string_lossy().into_owned()
}

#[test]
fn solvers_are_found_by_name_path_and_environment() {
    let empty = std::ffi::OsStr::new("");
    let error = smt::SolverCommand::find_in(None, None, empty).expect_err("nothing on PATH");
    assert!(error.contains("no SMT solver found"), "{error}");
    let error = smt::SolverCommand::find_in(None, Some("z3"), empty).expect_err("not on PATH");
    assert!(error.contains("was not found"), "{error}");
    // Any program that exists and is not a solver: this test's own.
    let other = std::env::current_exe().expect("test program path");
    let other = other.to_string_lossy();
    let error = smt::SolverCommand::find_in(Some(&other), None, empty).expect_err("not a solver");
    assert!(error.contains("not a supported SMT solver"), "{error}");
    #[cfg(windows)]
    {
        // A program on Windows is found by its name with `.exe` added.
        let dir = script_dir("find");
        std::fs::write(dir.join("cvc5.exe"), b"").expect("stand-in solver");
        let found = smt::SolverCommand::find_in(None, None, dir.as_os_str()).expect("cvc5");
        assert_eq!(found.kind, smt::SolverKind::Cvc5);
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[cfg(unix)]
    {
        let dir = script_dir("find");
        script(&dir, "cvc5", "exit 0\n", true);
        let found = smt::SolverCommand::find_in(None, Some(""), dir.as_os_str()).expect("cvc5");
        assert_eq!(found.kind, smt::SolverKind::Cvc5);
        script(&dir, "z3", "echo 'Z3 version 0'\n", true);
        let found = smt::SolverCommand::find_in(None, None, dir.as_os_str()).expect("z3");
        assert_eq!(found.kind, smt::SolverKind::Z3);
        assert_eq!(found.version(), "Z3 version 0");
        let named = dir.join("z3").to_string_lossy().into_owned();
        let found = smt::SolverCommand::find_in(None, Some(&named), empty).expect("by path");
        assert_eq!(found.kind, smt::SolverKind::Z3);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A stand-in solver that answers every query `unknown` and has no model.
#[cfg(unix)]
const UNKNOWN_SOLVER: &str = r#"while IFS= read -r line; do
  case "$line" in
    *check-sat*) echo unknown ;;
    *get-value*) echo '(error "no model")' ;;
    *echo*) echo "$line" | sed 's/.*echo "\(.*\)".*/\1/' ;;
  esac
done
"#;

#[cfg(unix)]
#[test]
fn solver_failures_and_unknown_answers_are_reported() {
    let dir = script_dir("answers");
    let program = crate::check_source(
        "def double(x: int64) -> int64:\n    return x * 2\n\ndef main():\n    print(double(2))\n",
    )
    .expect("checks");
    let module = crate::mir::lower_for_verification(&program);
    let run = |solver: String| {
        let options = Options {
            solver: Some(solver),
            ..Options::default()
        };
        verify_module(&program, &module, &options)
    };
    // A solver that answers `unknown` leaves the check undecided.
    let report = run(script(&dir, "cvc5", UNKNOWN_SOLVER, true)).expect("runs");
    assert_eq!(open_checks(&report), ["2 overflow unknown"]);
    // A query stopped at the time limit is undecided too.
    let canceled = UNKNOWN_SOLVER.replace(
        "echo unknown",
        "echo '(error \"line 1 column 7: canceled\")'; echo unknown",
    );
    let report = run(script(&dir, "cvc5", &canceled, true)).expect("runs");
    assert_eq!(open_checks(&report), ["2 overflow unknown"]);
    // An answer after a canceled `push` is for other facts, so it is not
    // taken as a proof.
    let canceled_push = UNKNOWN_SOLVER.replace(
        "echo unknown",
        "echo '(error \"line 9 column 7: push canceled\")'; echo unsat",
    );
    let report = run(script(&dir, "cvc5", &canceled_push, true)).expect("runs");
    assert_eq!(open_checks(&report), ["2 overflow unknown"]);
    let command = smt::SolverCommand {
        kind: smt::SolverKind::Z3,
        program: dir.join("cvc5"),
    };
    let mut solver = smt::Solver::start(&command, 100).expect("starts");
    assert_eq!(solver.check(), Ok(smt::SatResult::Unknown));
    assert_eq!(solver.values(&["x".to_string()]), None);
    assert_eq!(solver.values(&[]), Some(Vec::new()));
    // A solver that stops before answering, and one that cannot start.
    let error = run(script(
        &dir,
        "z3",
        "while IFS= read -r line; do case \"$line\" in *check-sat*) exit 0 ;; esac; done\n",
        true,
    ))
    .expect_err("stops");
    assert_eq!(error.code, "AU5103");
    let error = run(script(&dir, "z3-locked", "exit 0\n", false)).expect_err("cannot start");
    assert_eq!(error.code, "AU5103");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn a_solver_that_dies_once_is_restarted_and_one_that_keeps_dying_is_an_error() {
    let dir = script_dir("restart");
    let program = crate::check_source(
        "def double(x: int64) -> int64:\n    return x * 2\n\ndef main():\n    print(double(2))\n",
    )
    .expect("checks");
    let module = crate::mir::lower_for_verification(&program);
    let run = |solver: String| {
        let options = Options {
            solver: Some(solver),
            ..Options::default()
        };
        verify_module(&program, &module, &options)
    };
    // The first process dies at its first query; the second answers.
    let flaky = format!(
        "[ \"$1\" = --version ] && exit 0\nif [ ! -e '{flag}' ]; then : > '{flag}'; while IFS= read -r line; do case \"$line\" in *check-sat*) kill -SEGV $$ ;; esac; done; fi\n{UNKNOWN_SOLVER}",
        flag = dir.join("died").display(),
    );
    let report = run(script(&dir, "z3", &flaky, true)).expect("restarted");
    assert_eq!(open_checks(&report), ["2 overflow unknown"]);
    // A solver that dies every time is reported, with how it ended.
    let error = run(script(
        &dir,
        "z3-dies",
        "while IFS= read -r line; do case \"$line\" in *check-sat*) exit 3 ;; esac; done\n",
        true,
    ))
    .expect_err("keeps dying");
    assert_eq!(error.code, "AU5103");
    assert!(
        error.message.contains("exit status: 3"),
        "{}",
        error.message
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A stand-in solver that takes a `push` and then neither reads nor
/// answers, as Z3 5.3.3 does when its text theory loops inside a `push`,
/// where its time limit is not in force.
#[cfg(unix)]
const STUCK_SOLVER: &str = r#"[ "$1" = --version ] && exit 0
while IFS= read -r line; do
  case "$line" in
    *push*) exec sleep 600 ;;
  esac
done
"#;

#[cfg(unix)]
#[test]
fn a_solver_that_never_answers_is_stopped_and_its_query_is_undecided() {
    let dir = script_dir("stuck");
    let stuck = script(&dir, "z3", STUCK_SOLVER, true);
    let command = smt::SolverCommand::find(Some(&stuck)).expect("found");
    // The query is undecided once the limit and the watchdog's margin
    // have passed, and the solver is stopped.
    let begun = std::time::Instant::now();
    let mut solver = smt::Solver::start(&command, 50).expect("starts");
    assert!(!solver.stopped());
    solver.send("(push 1)\n(assert false)").expect("is written");
    assert_eq!(solver.check(), Ok(smt::SatResult::Unknown));
    assert!(solver.stopped());
    let waited = begun.elapsed();
    assert!(
        waited >= std::time::Duration::from_millis(50 + smt::WATCHDOG_MARGIN_MS),
        "{waited:?}"
    );
    assert!(waited < std::time::Duration::from_secs(60), "{waited:?}");
    drop(solver);

    // `aura verify` reports the check as undecided instead of waiting.
    let program = crate::check_source(
        "def double(x: int64) -> int64:\n    return x * 2\n\ndef main():\n    print(double(2))\n",
    )
    .expect("checks");
    let module = crate::mir::lower_for_verification(&program);
    let options = Options {
        solver: Some(stuck),
        timeout_ms: 50,
        ..Options::default()
    };
    let begun = std::time::Instant::now();
    let report = verify_module(&program, &module, &options).expect("runs");
    assert_eq!(open_checks(&report), ["2 overflow unknown"]);
    let waited = begun.elapsed();
    assert!(
        waited >= std::time::Duration::from_millis(50 + smt::WATCHDOG_MARGIN_MS),
        "{waited:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A stand-in solver that answers one query `unsat` and exits.
#[cfg(unix)]
const ONE_ANSWER_SOLVER: &str = r#"while IFS= read -r line; do
  case "$line" in
    *check-sat*) echo unsat ;;
    *echo*) echo "$line" | sed 's/.*echo "\(.*\)".*/\1/'; exit 0 ;;
  esac
done
"#;

#[cfg(unix)]
#[test]
fn a_solver_that_dies_between_queries_is_replaced() {
    let dir = script_dir("replace");
    let command = |name: &str, body: &str| {
        smt::SolverCommand::find(Some(&script(&dir, name, body, true))).expect("found")
    };
    // Each process answers one query and exits, so every later step meets
    // a dead solver: closing the query's scope, the next fact, the next
    // query. Whichever step notices, the answers are the same.
    let one_answer = command("z3", ONE_ANSWER_SOLVER);
    let start = || smt::Solver::start(&one_answer, 1000);
    let mut slot = None;
    let mut lane = Lane::new(&mut slot, &start);
    lane.send("(declare-const x Int)").expect("sent");
    for _ in 0..3 {
        assert_eq!(
            lane.ask("(push 1)\n(assert false)\n", None),
            Ok(Status::Proved)
        );
        lane.send("(assert (> x 0))")
            .expect("sent to a fresh solver");
    }
    lane.close();

    // A solver known to be dead before anything more is sent: it read its
    // setup and exited. A process another test forks at that moment holds
    // the dead solver's pipe open until its own exec, and a write then
    // still succeeds, so each case is tried until the write fails.
    let gone = command("z3-gone", "read -r line\n");
    let dead = || {
        let mut dead = smt::Solver::start(&gone, 1000).expect("starts");
        while dead.exit_status().is_none() {}
        assert!(!dead.stopped());
        Some(dead)
    };
    let starts = std::cell::Cell::new(0);
    let counted_start = || {
        starts.set(starts.get() + 1);
        start()
    };
    // The next fact goes to a fresh solver, and so does the query.
    while starts.get() == 0 {
        let mut slot = dead();
        let mut lane = Lane::new(&mut slot, &counted_start);
        lane.send("(declare-const y Int)").expect("replaced");
        assert_eq!(
            lane.ask("(push 1)\n(assert false)\n", None),
            Ok(Status::Proved)
        );
        lane.close();
    }
    // One found dead when its scope is closed is dropped.
    let mut slot = dead();
    while slot.is_some() {
        slot = dead();
        Lane::new(&mut slot, &start).close();
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_query_the_solver_refuses_is_an_error() {
    let Ok(command) = smt::SolverCommand::find(None) else {
        return;
    };
    let mut solver = smt::Solver::start(&command, 1000).expect("starts");
    solver.send("(assert (undeclared_name))").expect("sent");
    let error = solver.check().expect_err("refused");
    assert!(error.contains("refused"), "{error}");
}

#[test]
fn an_irreducible_body_is_reported_unsupported() {
    use crate::mir::{BasicBlock, Operand, Terminator};
    if smt::SolverCommand::find(None).is_err() {
        return;
    }
    let program =
        crate::check_source("def spin(flag: bool):\n    print(1)\n\ndef main():\n    spin(true)\n")
            .expect("checks");
    let mut module = crate::mir::lower_for_verification(&program);
    let function = module
        .functions
        .iter_mut()
        .find(|function| function.name.ends_with("spin"))
        .expect("spin");
    // Two blocks that jump to each other, both entered from the entry.
    let entry = function.entry.clone();
    let block = |label: &str, terminator: Terminator| BasicBlock {
        label: label.to_string(),
        instructions: Vec::new(),
        terminator,
    };
    function.blocks = vec![
        block(
            &entry,
            Terminator::Branch {
                condition: Operand::Place("flag".to_string()),
                then_label: "a".to_string(),
                else_label: "b".to_string(),
            },
        ),
        block("a", Terminator::Goto("b".to_string())),
        block("b", Terminator::Goto("a".to_string())),
    ];
    let report = verify_module(&program, &module, &Options::default()).expect("runs");
    assert_eq!(open_checks(&report), ["1 function body unsupported"]);
}

#[cfg(unix)]
#[test]
fn a_solver_that_stops_or_prints_garbage_is_an_error() {
    let dir = script_dir("garbage");
    let command = |name: &str, body: &str| smt::SolverCommand {
        kind: smt::SolverKind::Z3,
        program: script(&dir, name, body, true).into(),
    };
    // Bytes that are not UTF-8 cannot be read as an answer.
    let mut solver = smt::Solver::start(
        &command("z3-garbage", "while IFS= read -r line; do case \"$line\" in *check-sat*) printf '\\377\\n' ;; esac; done\n"),
        100,
    )
    .expect("starts");
    let error = solver.check().expect_err("garbage");
    assert!(error.contains("could not read"), "{error}");
    // Writing to a solver that has exited fails.
    let mut solver =
        smt::Solver::start(&command("z3-exit", "read -r line\nexit 0\n"), 100).expect("starts");
    let text = "(assert true)\n".repeat(10_000);
    let mut failed = None;
    for _ in 0..200 {
        if let Err(error) = solver.send(&text) {
            failed = Some(error);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let error = failed.expect("a write to an exited solver fails");
    assert!(error.contains("stopped"), "{error}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn models_generic_types_function_values_and_boolean_operators() {
    assert_open(
        r#"
class Box[T]:
    value: T

enum Maybe[T]:
    Some(T)
    Nothing

def half(x: int64) -> int64:
    requires x >= 0
    return x // 2

def apply(f: def(int64) -> int64, x: int64) -> int64:
    return f(x)

def bits(a: bool, b: bool) -> bool:
    c = a and b
    d = a or b
    e = a != b
    f = a == b
    return c or d or e or f

def powers(x: int64) -> int64:
    requires 0 <= x and x <= 100
    return x ** 0 + x ** 1 + x ** 2

def unbox(b: Box[int64]) -> int64:
    requires 0 <= b.value and b.value < 1000
    return b.value + 1

def pick(m: Maybe[int64]) -> int64:
    match m:
        case Maybe.Some(v):
            if v > 0 and v < 100:
                return v * 2
            return 0
        case Maybe.Nothing:
            return 1

def main():
    print(apply(half, 4))
    print(bits(true, false))
    print(powers(3))
    print(unbox(Box[int64](value=5)))
    print(pick(Maybe[int64].Some(4)))
"#,
        &["41 requires unsupported"],
    );
}

#[test]
fn contracts_report_what_the_model_does_not_read() {
    assert_open(
        r#"
spec def twice(v: int64) -> int64:
    return v * 2

class P:
    x: int64

def f1(a: int64, b: int64) -> int64:
    requires 0 <= a and a < 100 and 0 <= b and b < 100
    requires a == b or a > b or a < b
    requires (a * 2) // 3 >= 0
    requires 2 * a >= 0
    requires a % 3 != 5
    requires (1 if a > 0 else 2) > 0
    requires (true if a > 0 else false) == (a > 0)
    requires -a <= 0
    requires (~a) < 0
    requires not (a < 0 and b < 0)
    ensures result >= 0
    return a

def f2(xs: list[int64], names: list[str], name: str, p: P, t: (int64, int64)) -> int64:
    requires 3 in xs
    requires (name if len(xs) > 0 else "x") == name
    requires names[0] == "a"
    requires t[0] >= 0
    requires p.x >= 0
    requires xs.contains(3)
    requires str(p.x) == "1"
    requires twice(v=len(xs)) == 2
    return 0

def main():
    print(f1(5, 3))
    print(f2([3], ["a"], "A", P(x=1), (1, 2)))
"#,
        &["22 assert unsupported", "35 requires unsupported"],
    );
}

#[test]
fn contract_terms_outside_the_model_are_reported_as_unsupported() {
    let report = verify(
        r#"
def g1(a: int64) -> int64:
    requires a ** 2 >= 0
    return a

def g2(t: (int64, int64), a: int64) -> int64:
    requires (a, a)[0] >= 0
    return a

def g3(flags: list[bool]) -> int64:
    requires all(flags)
    return 0

def g4(s: str) -> int64:
    requires s.find("a") != None
    return 0

def g5(d: set[int64]) -> int64:
    requires all([k > 0 for k, v in enumerate(d)])
    return 0

def g6(d: set[int64], xs: list[int64]) -> int64:
    requires all([a == b for a, b in zip(d, xs)])
    return 0

def g7(xs: list[float64], n: int64) -> int64:
    requires all([i >= 0 for i, x in enumerate(xs, n ** 2)])
    return 0

def main():
    print(g1(2))
    print(g2((1, 2), 0))
    print(g3([true]))
    print(g4("A"))
    print(g5({1}))
    print(g6({1}, [1]))
    print(g7([1.0], 1))
"#,
    );
    let Some(report) = report else {
        return;
    };
    assert_eq!(
        open_checks(&report),
        [
            "32 requires unsupported",
            "33 requires unsupported",
            "34 requires unsupported",
        ],
        "{report:#?}"
    );
}

#[test]
fn comparison_chains_are_modeled() {
    assert_open(
        r#"
def f(a: int64, xs: list[int64]) -> int64:
    requires 0 <= a < 100
    requires 100 > a >= 0
    requires a == a != a + 1
    requires 0 <= a in xs
    return a

def main():
    print(f(1, [1]))
"#,
        &[],
    );
}

#[test]
fn models_wildcard_arms_unary_operators_and_field_writes_through_mut() {
    assert_proved(
        r#"
class Bag:
    items: list[int64]
    count: int64

def flip(x: int64) -> int64:
    return ~x

def classify(n: int64) -> int64:
    match n:
        case 0:
            return 10
        case _:
            return 20

def fill(bag: mut Bag, x: int64):
    bag.items.append(x)
    bag.items[0] = x
    bag.count = len(bag.items)

def main():
    print(flip(3))
    print(classify(0))
    mut bag = Bag(items=[1], count=1)
    fill(bag, 4)
    print(bag.count)
"#,
    );
}

#[test]
fn the_proof_cache_answers_unchanged_functions() {
    let dir = std::env::temp_dir().join(format!("aura-verify-cache-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let options = Options {
        cache_dir: Some(dir.clone()),
        ..Options::default()
    };
    let source =
        "def double(x: int64) -> int64:\n    return x * 2\n\ndef main():\n    print(double(2))\n";
    let Some(first) = verify_with(source, &options) else {
        return;
    };
    assert_eq!(first.cached, 0);
    let second = verify_with(source, &options).expect("a solver");
    assert_eq!(second.cached, 2);
    assert_eq!(open_checks(&second), open_checks(&first));
    assert!(matches!(
        &second.obligations[0].status,
        Status::Failed { counterexample, .. } if !counterexample.is_empty()
    ));
    // An entry that does not parse, or does not match the function, is
    // solved again and replaced.
    let entries: Vec<_> = std::fs::read_dir(&dir)
        .expect("cache")
        .map(|entry| entry.expect("entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    assert_eq!(entries.len(), 2);
    std::fs::write(&entries[0], "not json").expect("corrupt");
    // One status more than the entry holds, whichever function it is.
    let mut held: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&entries[1]).expect("entry")).expect("json");
    held["statuses"]
        .as_array_mut()
        .expect("statuses")
        .push(serde_json::to_value(Status::Proved).expect("json"));
    std::fs::write(&entries[1], serde_json::to_string(&held).expect("json")).expect("wrong length");
    let third = verify_with(source, &options).expect("a solver");
    assert_eq!(third.cached, 0);
    assert_eq!(verify_with(source, &options).expect("a solver").cached, 2);
    // A cache that cannot be written only loses its entries.
    let blocked = dir.join("blocked");
    std::fs::write(&blocked, "a file, not a directory").expect("blocker");
    let options = Options {
        cache_dir: Some(blocked),
        ..Options::default()
    };
    assert_eq!(verify_with(source, &options).expect("a solver").cached, 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_proof_cache_entry_the_verifier_did_not_write_is_solved_again() {
    let dir = std::env::temp_dir().join(format!("aura-verify-forged-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let options = Options {
        cache_dir: Some(dir.clone()),
        ..Options::default()
    };
    let source =
        "def double(x: int64) -> int64:\n    return x * 2\n\ndef main():\n    print(double(2))\n";
    let Some(first) = verify_with(source, &options) else {
        return;
    };
    assert!(!open_checks(&first).is_empty(), "the overflow is open");
    // Rewrite every entry so that each of its statuses says proved, in
    // whatever shape the entry has.
    let proved = serde_json::to_value(Status::Proved).expect("json");
    fn forge(value: &mut serde_json::Value, proved: &serde_json::Value) {
        match value {
            serde_json::Value::Array(items) => {
                for item in items.iter_mut() {
                    *item = proved.clone();
                }
            }
            serde_json::Value::Object(fields) => {
                if let Some(statuses) = fields.get_mut("statuses") {
                    forge(statuses, proved);
                }
            }
            _ => {}
        }
    }
    let entries: Vec<_> = std::fs::read_dir(&dir)
        .expect("cache")
        .map(|entry| entry.expect("entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    assert!(!entries.is_empty());
    let mut forged = 0;
    for entry in &entries {
        let held: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(entry).expect("entry")).expect("json");
        let mut value = held.clone();
        forge(&mut value, &proved);
        if value != held {
            forged += 1;
            std::fs::write(entry, serde_json::to_string(&value).expect("json")).expect("forge");
        }
    }
    assert!(forged > 0, "some entry holds an open check");
    let second = verify_with(source, &options).expect("a solver");
    // Only the entries left as written answer; a forged one is solved again.
    assert_eq!(second.cached, entries.len() - forged);
    assert_eq!(open_checks(&second), open_checks(&first));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_proof_cache_signs_entries_with_hmac_sha256() {
    // RFC 4231, test case 2.
    let mac = cache::hmac_sha256(b"Jefe", b"what do ya want for nothing?");
    let hex: String = mac.iter().map(|byte| format!("{byte:02x}")).collect();
    assert_eq!(
        hex,
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );
}

#[cfg(unix)]
#[test]
fn the_proof_cache_refuses_a_shared_directory_and_symlinked_entries() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("aura-verify-shared-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("cache dir");
    let source = "def double(x: int64) -> int64:\n    return x * 2\n";
    // A directory others can write to is not used.
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).expect("chmod");
    let options = Options {
        cache_dir: Some(dir.clone()),
        ..Options::default()
    };
    let Some(_) = verify_with(source, &options) else {
        let _ = std::fs::remove_dir_all(&dir);
        return;
    };
    assert!(
        std::fs::read_dir(&dir).expect("cache").next().is_none(),
        "nothing is written to a shared cache directory"
    );
    assert_eq!(verify_with(source, &options).expect("a solver").cached, 0);
    // A private directory is used, and the entries it writes are private.
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).expect("chmod");
    verify_with(source, &options).expect("a solver");
    let entries: Vec<_> = std::fs::read_dir(&dir)
        .expect("cache")
        .map(|entry| entry.expect("entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    assert_eq!(entries.len(), 1);
    let mode = std::fs::metadata(&entries[0])
        .expect("entry")
        .permissions()
        .mode();
    assert_eq!(mode & 0o077, 0, "entry mode {mode:o}");
    assert_eq!(verify_with(source, &options).expect("a solver").cached, 1);
    // An entry that is a symlink is neither read nor written through.
    let target = dir.join("elsewhere.txt");
    std::fs::write(&target, "keep").expect("target");
    std::fs::remove_file(&entries[0]).expect("remove entry");
    std::os::unix::fs::symlink(&target, &entries[0]).expect("symlink");
    assert_eq!(verify_with(source, &options).expect("a solver").cached, 0);
    assert_eq!(std::fs::read_to_string(&target).expect("target"), "keep");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn undecided_answers_are_not_cached() {
    let dir = script_dir("cache-unknown");
    let options = Options {
        solver: Some(script(&dir, "z3", UNKNOWN_SOLVER, true)),
        cache_dir: Some(dir.join("cache")),
        ..Options::default()
    };
    let program =
        crate::check_source("def double(x: int64) -> int64:\n    return x * 2\n").expect("checks");
    let module = crate::mir::lower_for_verification(&program);
    for _ in 0..2 {
        let report = verify_module(&program, &module, &options).expect("runs");
        assert_eq!(report.cached, 0);
        assert_eq!(open_checks(&report), ["2 overflow unknown"]);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// How many element reads and loans of each function skip their check.
fn unchecked_accesses(module: &crate::mir::MirModule) -> BTreeMap<String, usize> {
    module
        .functions
        .iter()
        .map(|function| {
            let text = format!("{:?}", function.blocks);
            let count = ["Unchecked", "checked: false", "%proved", "proved: true"]
                .iter()
                .map(|mark| text.matches(mark).count())
                .sum();
            (crate::mir::public_function_name(&function.name), count)
        })
        .collect()
}

#[test]
fn builds_drop_only_the_bounds_checks_proved_in_range() {
    if smt::SolverCommand::find(None).is_err() {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must install an SMT solver"
        );
        return;
    }
    let source = r#"
class Cell:
    value: int64

def middle(xs: list[int64]) -> int64:
    requires len(xs) > 2
    i = len(xs) // 2
    return xs[i]

def last(xs: list[int64]) -> int64:
    requires len(xs) > 0
    i = -1
    return xs[i]

def pick(xs: list[int64], i: int64) -> int64:
    return xs[i]

def bump(cells: mut list[Cell], i: int64):
    requires 0 <= i and i < len(cells)
    view mut cell = cells[i]
    cell.value += 1

def main():
    xs = [1, 2, 3]
    print(middle(xs))
    print(last(xs))
    print(pick(xs, 0))
    mut cells = [Cell(value=1)]
    bump(cells, 0)
    print(cells[0].value)
"#;
    let program = crate::check_source(source).expect("checks");
    let plain = unchecked_accesses(&crate::mir::lower(&program));
    for debug in [false, true] {
        let (module, removed) = crate::mir::lower_with_proved_checks(&program, debug, |module| {
            let options = Options {
                prove_sites: true,
                ..Options::default()
            };
            verify_module(&program, module, &options).map(|report| report.proved_sites)
        })
        .expect("verifies");
        let proved = unchecked_accesses(&module);
        // `middle` reads in range, and `bump` borrows in range; `last`
        // counts from the end, and `pick` may read anywhere.
        assert_eq!(proved["middle"], plain["middle"] + 1, "{proved:?}");
        assert_eq!(proved["last"], plain["last"], "{proved:?}");
        assert_eq!(proved["pick"], plain["pick"], "{proved:?}");
        assert!(proved["bump"] > plain["bump"], "{proved:?}");
        assert!(removed.bounds >= 2, "{removed:?}");
    }
}

#[test]
fn a_proved_access_keeps_the_form_of_a_checked_one() {
    if smt::SolverCommand::find(None).is_err() {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must install an SMT solver"
        );
        return;
    }
    // A fact before the access, or an unchecked op, would hide the shapes of
    // code the ownership pass and native code make faster.
    let source = r#"
def pick(name: str) -> int64:
    r = len(name)
    words = ["let", "value", "return"]
    view word = words[r % 3]
    sizes = [3, 5, 6]
    return word.len() + sizes[r % 3]

def main():
    print(pick("aura"))
"#;
    let program = crate::check_source(source).expect("checks");
    let (module, removed) = crate::mir::lower_with_proved_checks(&program, false, |module| {
        let options = Options {
            prove_sites: true,
            ..Options::default()
        };
        verify_module(&program, module, &options).map(|report| report.proved_sites)
    })
    .expect("verifies");
    assert_eq!(removed.bounds, 2, "{removed:?}");
    let blocks = |module: &crate::mir::MirModule| {
        let pick = module
            .functions
            .iter()
            .find(|function| function.name == "pick")
            .expect("the function");
        format!("{:?}", pick.blocks)
    };
    let proved = blocks(&module);
    assert_eq!(proved.matches("%proved").count(), 1, "{proved}");
    assert_eq!(proved.matches("proved: true").count(), 1, "{proved}");
    // Without the marks, the code is that of a build that keeps its checks.
    let unmarked = proved
        .replace("Some(\"%proved\")", "None")
        .replace("proved: true", "proved: false")
        .replace("trap: Proved", "trap: _");
    let kept = blocks(&crate::mir::lower(&program))
        .replace("trap: DivisionByZero", "trap: _")
        .replace("trap: Overflow", "trap: _");
    let unmarked = unmarked.replace("trap: Overflow", "trap: _");
    assert_eq!(unmarked, kept);
}

#[test]
fn quantified_contracts_are_proved_and_assumed() {
    assert_proved(
        r#"
def cart_total(prices: list[int64]) -> int64:
    requires len(prices) <= 10_000
    requires all([0 <= p and p <= 1_000_000 for p in prices])
    mut total = 0
    for i in range(len(prices)):
        invariant 0 <= total and total <= i * 1_000_000
        total += prices[i]
    return total

def first_positive(xs: list[int64]) -> int64:
    requires exists(x in xs, x > 0)
    requires len(xs) <= 100
    ensures result >= 0
    for i in range(len(xs)):
        if xs[i] > 0:
            return i
    return 0

def squares(n: int64) -> list[int64]:
    requires 0 <= n and n <= 1000
    ensures len(result) == n
    ensures forall(i in range(n), result[i] == i * i)
    mut out: list[int64] = []
    mut i = 0
    while i < n:
        invariant 0 <= i and i <= n
        invariant len(out) == i
        invariant forall(j in range(i), out[j] == j * j)
        out.append(i * i)
        i += 1
    return out

def main():
    print(cart_total([1250, 499, 2000]))
    print(first_positive([-1, 0, 3]))
    print(squares(4))
"#,
    );
}

#[test]
fn quantified_contracts_report_what_fails_and_what_is_not_modeled() {
    let Some(report) = verify(
        r#"
def evens(n: int64) -> list[int64]:
    requires 0 <= n and n <= 100
    ensures forall(i in range(n), result[i] % 2 == 0)
    mut out: list[int64] = []
    mut i = 0
    while i < n:
        invariant 0 <= i and i <= n and len(out) == i
        invariant forall(j in range(i), out[j] % 2 == 0)
        out.append(i)
        i += 1
    return out

def window(xs: list[int64], lo: int64, hi: int64) -> int64:
    requires all([x >= 0 for x in xs if x > 10])
    requires all([xs[k] < 50 for k in range(lo, hi)])
    requires any([x == y for x in xs for y in xs])
    requires all([len(name) > 0 for name in ["a"]])
    requires all([x > 0 for (x, y) in [(1, 2)]])
    assert all([x < 1000 for x in xs])
    return 0

def main():
    print(evens(1))
    print(window([1, 20], 0, 2))
"#,
    ) else {
        return;
    };
    // Z3 finds the counterexample to the `assert` on line 20 near the
    // limit: within it on a fast machine, or gives up on a slow one. Both
    // are honest outcomes, and neither may count as proved.
    let mut open = open_checks(&report);
    for check in &mut open {
        if check == "20 assert unknown" {
            *check = "20 assert failed".to_string();
        }
    }
    assert_eq!(
        open,
        [
            "9 loop invariant failed",
            "20 assert failed",
            "25 requires unsupported",
            "25 requires unsupported",
        ],
        "{report:#?}"
    );
}

#[test]
fn mut_parameters_change_only_what_their_contracts_say() {
    assert_proved(
        r#"
def bump(xs: mut list[int64], k: int64):
    requires 0 <= k and k < len(xs)
    requires xs[k] < 100
    ensures len(xs) == len(old(xs))
    ensures xs[k] == old(xs[k]) + 1
    ensures forall(i in range(len(xs)), i == k or xs[i] == old(xs)[i])
    xs[k] += 1

def push_one(xs: mut list[int64]):
    requires len(xs) < 1000
    ensures len(xs) == len(old(xs)) + 1
    ensures forall(i in range(len(old(xs))), xs[i] == old(xs)[i])
    xs.append(1)

def main():
    mut xs = [1, 2, 3]
    n = 7
    bump(xs, 1)
    assert xs[1] == 3
    assert n == 7
    assert len(xs) == 3
    push_one(xs)
    assert len(xs) == 4
    assert xs[0] == 1 and xs[1] == 3
"#,
    );
}

#[test]
fn recursive_functions_are_proved_to_end() {
    assert_proved(
        r#"
def gcd(a: int64, b: int64) -> int64:
    requires a >= 0 and b >= 0
    decreases b
    ensures result >= 0
    if b == 0:
        return a
    return gcd(b, a % b)

def count(n: int64, step: int64 = 1) -> int64:
    requires 0 <= n and n <= 1000 and step == 1
    decreases n
    ensures 0 <= result and result <= n
    if n == 0:
        return 0
    return 1 + count(n - step)

def main():
    print(gcd(84, 36))
    print(count(10))
"#,
    );
    assert_open(
        r#"
def spin(n: int64, step: int64) -> int64:
    decreases n
    if n <= 0:
        return 0
    return spin(n - step, step)

def main():
    print(spin(3, 1))
"#,
        &[
            "3 decreases failed",
            "6 decreases failed",
            "6 overflow failed",
        ],
    );
}

#[test]
fn trait_contracts_hold_for_every_implementation_and_generic_calls_rely_on_them() {
    assert_open(
        r#"
trait Shape:
    def area(self) -> int64:
        ensures result >= 0
    def scaled(self, k: int64) -> int64:
        requires 1 <= k and k <= 10
        ensures result >= 0
        return min(self.area(), 1000) * k

class Square:
    side: int64

class Sheet:
    w: int64

impl Shape for Square:
    def area(self) -> int64:
        return min(max(self.side, 0), 1000) * 2

impl Shape for Sheet:
    def area(self) -> int64:
        return self.w

def first_area[T: Shape](items: list[T]) -> int64:
    ensures result >= 0
    for item in items:
        return item.area()
    return 0

def main():
    print(Square(side=3).scaled(2))
    print(first_area([Square(side=1), Square(side=2)]))
    print(first_area([Sheet(w=4)]))
"#,
        &["4 ensures failed"],
    );
}

#[test]
fn lemmas_are_proved_once_and_relied_on_at_each_call() {
    let source = r#"
spec def tri(n: int64) -> int64:
    return n * (n + 1) // 2

lemma def tri_bounded(n: int64):
    requires 0 <= n and n <= 1000
    decreases n
    ensures 0 <= tri(n) and tri(n) <= 500500
    if n > 0:
        tri_bounded(n - 1)

def sum_to(n: int64) -> int64:
    requires 0 <= n and n <= 1000
    ensures result == tri(n)
    mut total = 0
    mut i = 0
    while i < n:
        invariant 0 <= i and i <= n
        invariant total == tri(i)
        tri_bounded(i)
        i += 1
        total += i
    return total

def main():
    print(sum_to(10))
"#;
    assert_proved(source);
    // A call written as a statement is erased, so a run does not check its
    // `requires`, and a lemma the verifier cannot prove leaves every
    // access checked.
    let erased = r#"
lemma def big(n: int64):
    requires n > 100
    assert n > 50

def main():
    xs = [1, 2]
    big(1)
    print(xs[0])
"#;
    let output = crate::run_source(erased).expect("an erased lemma call does not run");
    assert_eq!(output.stdout, "1\n");
    let options = Options {
        prove_sites: true,
        ..Options::default()
    };
    let Some(report) = verify_with(erased, &options) else {
        return;
    };
    assert_eq!(open_checks(&report), ["8 requires failed"]);
    assert!(report.proved_sites.is_empty());
    let proved = erased.replace("big(1)", "big(101)");
    let report = verify_with(&proved, &options).expect("a solver ran above");
    assert!(report.is_proved());
    let steps = step_sites(&proved, &report);
    assert_eq!(steps.len(), 1, "{steps:?}");
}

#[test]
fn a_range_loop_invariant_holds_when_the_loop_ends() {
    assert_proved(
        r#"
def fill(n: int64) -> list[int64]:
    requires 0 <= n and n <= 100
    ensures len(result) == n
    ensures forall(i in range(n), result[i] == i)
    mut out: list[int64] = []
    for i in range(n):
        invariant len(out) == i
        invariant forall(j in range(i), out[j] == j)
        out.append(i)
    return out

def count(a: int64, b: int64) -> int64:
    requires 0 <= a and a <= 100 and 0 <= b and b <= 100
    ensures result == 0 or result == b - a
    mut c = 0
    for i in range(a, b):
        invariant c == i - a
        c += 1
    return c

def main():
    print(fill(3))
    print(count(3, 7))
    print(count(7, 3))
"#,
    );
    // The last check runs with the target at the end of the range.
    assert_open(
        r#"
def steps(n: int64) -> int64:
    requires 0 <= n and n <= 10
    mut s = 0
    for i in range(n):
        invariant s == i
        invariant i < n
        s += 1
    return s

def main():
    print(steps(2))
"#,
        &["7 loop invariant failed"],
    );
}

#[test]
fn lists_of_tuples_and_classes_model_their_elements() {
    assert_proved(
        r#"
class Point:
    x: int64
    y: int64

def first_x(ps: list[Point]) -> int64:
    requires len(ps) > 0 and ps[0].x == 3
    ensures result == 3
    return ps[0].x

def bump(ps: mut list[Point]):
    requires len(ps) > 1
    requires forall(p in ps, 0 <= p.x and p.x < 1000)
    ensures ps[1].x == old(ps[1].x) + 1
    ensures ps[0].y == old(ps[0].y)
    ps[1].x = ps[1].x + 1

def pairs(n: int64) -> list[(int64, bool)]:
    requires 0 <= n and n <= 100
    ensures len(result) == n
    ensures forall(p in result, p[0] >= 0 and p[1])
    mut out: list[(int64, bool)] = []
    for i in range(n):
        invariant len(out) == i
        invariant forall(q in out, q[0] >= 0 and q[1])
        out.append((i, true))
    return out

def sum_x(ps: list[Point]) -> int64:
    requires len(ps) <= 100
    requires forall(p in ps, 0 <= p.x and p.x <= 10)
    ensures 0 <= result and result <= 1000
    mut t = 0
    for i in range(len(ps)):
        invariant 0 <= t and t <= 10 * i
        t += ps[i].x
    return t

def main():
    mut ps = [Point(x=3, y=4), Point(x=5, y=6)]
    print(first_x(ps))
    bump(ps)
    print(ps[1].x)
    print(len(pairs(3)))
"#,
    );
}

#[test]
fn quantifiers_take_several_clauses_and_tuple_targets() {
    assert_proved(
        r#"
def first_le_last(xs: list[int64]) -> bool:
    requires len(xs) > 1
    requires all([xs[i] <= xs[j] for i in range(len(xs)) for j in range(len(xs)) if i <= j])
    ensures result
    return xs[0] <= xs[len(xs) - 1]

def third(xs: list[int64]) -> int64:
    requires len(xs) > 3
    requires forall((i, x) in enumerate(xs), x == i)
    ensures result == 3
    return xs[3]

def ordered(xs: list[int64], ys: list[int64]) -> bool:
    requires len(xs) > 0 and len(ys) > 0
    requires forall((x, y) in zip(xs, ys), x < y)
    ensures result
    return xs[0] < ys[0]

def total(ps: list[(int64, int64)]) -> int64:
    requires len(ps) > 0
    requires forall((a, b) in ps, 0 <= a and a <= 5 and b == 10 - a)
    ensures result == 10
    return ps[0][0] + ps[0][1]

def main():
    print(first_le_last([1, 2, 3]))
    print(third([0, 1, 2, 3]))
    print(ordered([1], [2]))
    print(total([(4, 6)]))
"#,
    );
}

#[test]
fn class_invariants_hold_where_objects_cross_function_boundaries() {
    let source = r#"
class Account:
    balance: int64
    limit: int64 = 1000
    invariant 0 <= self.balance and self.balance <= self.limit
    invariant self.limit <= 1_000_000

    public def headroom(self) -> int64:
        ensures result >= 0
        return self.limit - self.balance

def outside(a: Account) -> int64:
    ensures result >= 0
    return a.headroom()

def make() -> Account:
    return Account(balance=3)

def chain() -> int64:
    ensures result >= 0
    return make().headroom()

def broken() -> int64:
    mut a = Account(balance=3)
    a.balance = -1
    return outside(a)

def main():
    print(outside(Account(balance=10)))
    print(chain())
    xs = [1, 2]
    print(xs[min(outside(Account(balance=1000)), 1)])
"#;
    let options = Options {
        prove_sites: true,
        ..Options::default()
    };
    let Some(report) = verify_with(source, &options) else {
        return;
    };
    assert_eq!(open_checks(&report), ["26 class invariant failed"]);
    // No run checks an object passed to a function, so while that check is
    // open a build removes no check.
    assert!(report.proved_sites.is_empty());
    let fixed = source.replace("a.balance = -1", "a.balance = 4");
    let report = verify_with(&fixed, &options).expect("a solver ran above");
    assert!(report.is_proved(), "{report:#?}");
    assert!(!report.proved_sites.is_empty());
    crate::run_source(&fixed).expect("the program runs");
}

#[test]
fn measures_cover_methods_and_mutual_recursion() {
    assert_proved(
        r#"
def is_even(n: int64) -> bool:
    requires n >= 0
    decreases n
    if n == 0:
        return true
    return is_odd(n - 1)

def is_odd(n: int64) -> bool:
    requires n >= 0
    decreases n
    if n == 0:
        return false
    return is_even(n - 1)

def countdown(k: int64) -> int64:
    requires 0 <= k and k <= 1000
    decreases k
    ensures result == 0
    if k == 0:
        return 0
    return countdown(k - 1)

def start(n: int64) -> int64:
    requires 0 <= n and n <= 10
    decreases n
    ensures result == 0
    # Not a cycle: `countdown` never calls back, so its larger measure is
    # fine here.
    return countdown(100)

class Counter:
    depth: int64

    def down(self, k: int64) -> int64:
        requires k >= 0
        decreases k
        if k == 0:
            return self.depth
        return self.down(k - 1)

def main():
    print(is_even(10))
    print(start(3))
    c = Counter(depth=4)
    print(c.down(3))
"#,
    );
    assert_open(
        r#"
def ping(n: int64) -> int64:
    requires n >= 0
    decreases n
    if n == 0:
        return 0
    return pong(n)

def pong(n: int64) -> int64:
    requires n >= 0
    decreases n
    return ping(n - 1)

def main():
    print(ping(0))
"#,
        &["7 decreases failed", "12 requires failed"],
    );
}

#[test]
fn spec_methods_and_spec_requires_are_unfolded() {
    assert_proved(
        r#"
class Account:
    balance: int64
    limit: int64 = 1000

    spec def headroom(self) -> int64:
        return self.limit - self.balance

    public def deposit(mut self, amount: int64):
        requires 0 <= self.balance and self.balance <= self.limit
        requires amount > 0 and amount <= self.headroom()
        ensures self.headroom() == old(self.headroom()) - amount
        self.balance += amount

spec def ratio(a: int64, b: int64) -> int64:
    requires b > 0
    return a // b

def half(n: int64) -> int64:
    requires 0 <= n and n <= 100
    ensures result == ratio(n, 2)
    return n // 2

def main():
    mut a = Account(balance=10)
    a.deposit(5)
    print(a.headroom())
    print(half(7))
"#,
    );
    assert_open(
        r#"
spec def ratio(a: int64, b: int64) -> int64:
    requires b > 0
    return a // b

def zero(n: int64, d: int64) -> int64:
    requires n >= 0
    ensures ratio(n, d) >= 0 or result == 0
    return 0

def main():
    print(zero(1, 1))
"#,
        &["8 ensures failed", "9 assert failed"],
    );
}

#[test]
fn spec_methods_with_arguments_and_shifted_enumerate_are_modeled() {
    assert_proved(
        r#"
class Box:
    n: int64

    spec def plus(self, extra: int64) -> int64:
        return self.n + extra

    public def grow(mut self, k: int64):
        requires 0 <= self.n and self.n <= 100 and 0 <= k and k <= 100
        ensures self.n == old(self.plus(k))
        self.n = self.plus(k)

def second(xs: list[int64]) -> int64:
    requires len(xs) > 2
    requires forall((i, x) in enumerate(xs, 0), x == i + 1)
    ensures result == 2
    return xs[1]

def pairs(xs: list[int64], ys: list[int64]) -> int64:
    mut n = 0
    for (x, y) in zip(xs, ys):
        if 0 <= x and x <= 10 and 0 <= y and y <= 10 and n < 1000:
            n += x * y
    return n

def main():
    mut b = Box(n=1)
    b.grow(2)
    print(b.n)
    print(second([1, 2, 3]))
    print(pairs([1, 2], [3, 4]))
"#,
    );
    assert_proved(
        r#"
class Node:
    depth: int64

    def count(self, n: int64) -> int64:
        requires n >= 0
        decreases n
        if n == 0:
            return 0
        return (self).count(n - 1)

class Tree:
    root: Node

    def walk(self, n: int64) -> int64:
        requires n >= 0
        decreases n
        if n == 0:
            return self.root.count(3)
        return self.walk(n - 1)

def down(n: int64) -> int64:
    requires n >= 0
    decreases n
    if n == 0:
        return 0
    return (down)(n - 1)

def main():
    t = Tree(root=Node(depth=1))
    print(t.walk(2))
    print(down(3))
"#,
    );
    assert_open(
        r#"
class Box:
    n: int64

    spec def plus(self, extra: int64) -> int64:
        return self.n + extra

def kw(b: Box) -> int64:
    requires b.plus(extra=1) > 0
    return 0

def meth(xs: list[int64]) -> int64:
    requires all([x > 0 for x in xs.copy()])
    return 0

def strs(xs: list[str]) -> int64:
    requires all([len(x) > i for (i, x) in enumerate(xs, start=1)])
    return 0

def shifted(xs: list[int64]) -> int64:
    requires forall((i, x) in enumerate(xs, 1), x == i)
    return 0

def main():
    print(kw(Box(n=1)))
"#,
        &["8 assert failed", "25 requires unsupported"],
    );
}

#[test]
fn trait_implementations_may_weaken_requires_and_strengthen_ensures() {
    let source = r#"
trait Scaler:
    def scale(self, x: int64) -> int64:
        requires 0 <= x and x <= 100
        ensures result >= 0

class Double:
    pad: int64

impl Scaler for Double:
    def scale(self, x: int64) -> int64:
        requires 0 <= x and x <= 1000
        ensures result == 2 * x
        return 2 * x

class Narrow:
    pad: int64

impl Scaler for Narrow:
    def scale(self, x: int64) -> int64:
        requires x == 5
        return x

def through[T: Scaler](s: T) -> int64:
    ensures result >= 0
    return s.scale(50)

def direct(d: Double) -> int64:
    ensures result == 1000
    return d.scale(500)

def main():
    print(through(Double(pad=0)))
    print(direct(Double(pad=0)))
"#;
    assert_open(source, &["21 requires failed"]);
}

#[test]
fn ghost_locals_are_verified_and_erased_when_the_program_runs() {
    let source = r#"
spec def sq(n: int64) -> int64:
    return n * n

def total(xs: list[int64]) -> int64:
    requires len(xs) <= 100
    requires all([0 <= x and x <= 10 for x in xs])
    ensures result <= 1000
    mut s = 0
    ghost mut steps = 0
    for i in range(len(xs)):
        invariant steps == i and 0 <= s and s <= 10 * i
        s += xs[i]
        ghost steps = steps + 1
    assert steps == len(xs)
    return s

def square(n: int64) -> int64:
    requires 0 <= n and n <= 10
    ghost k: int64 = sq(n)
    ghost mut seen = n
    ghost seen += 1
    mut j = 0
    while j < 3:
        invariant 0 <= j and j <= 3 and seen == n + 1 + j and k == n * n
        decreases 3 - j
        ghost seen = seen + 1
        j += 1
    assert seen == n + 4
    return n * n

def main():
    print(total([1, 2, 3]))
    print(square(4))
"#;
    assert_proved(source);
    let program = crate::check_source(source).expect("checks");
    // The program's own lowering has no trace of the ghost locals.
    let plain = format!("{:?}", crate::mir::lower(&program));
    assert!(!plain.contains("ghost"), "{plain}");
    if smt::SolverCommand::find(None).is_ok() {
        let (_, removed) = crate::mir::lower_with_proved_checks(&program, false, |module| {
            let options = Options {
                prove_sites: true,
                ..Options::default()
            };
            verify_module(&program, module, &options).map(|report| report.proved_sites)
        })
        .expect("verifies");
        // The read of `xs[i]` maps across the ghost code around it.
        assert!(removed.bounds >= 1, "{removed:?}");
    }

    // A ghost `assert` no run checks: until it is proved, nothing counts as
    // proved.
    let Some(report) = assert_open(
        r#"
def f(n: int64) -> int64:
    requires 0 <= n and n <= 10
    ghost mut seen = n * 2
    ghost seen = seen + 1
    assert seen == 2 * n + 1
    assert seen > 100
    return n

def main():
    print(f(3))
"#,
        &["7 assert failed"],
    ) else {
        return;
    };
    assert!(report.proved_sites.is_empty());
}

#[test]
fn proved_arithmetic_and_assertions_lose_their_checks_in_a_build() {
    let source = r#"
def total(xs: list[int64]) -> int64:
    requires len(xs) <= 100
    requires all([0 <= x and x <= 10 for x in xs])
    ensures result <= 1000
    mut s = 0
    for i in range(len(xs)):
        invariant 0 <= s and s <= 10 * i
        s += xs[i]
    assert s >= 0
    return s

def avg(a: int64, b: int64) -> int64:
    requires 0 <= a and a <= 1000 and 1 <= b and b <= 10
    return a // b + (a % b) * 2 - -a

def unproved(n: int64, d: int64) -> int64:
    assert n < 5
    return n * 2 + n // d

def main():
    print(total([1, 2, 3]))
    print(avg(17, 4))
    print(unproved(3, 1))
"#;
    if smt::SolverCommand::find(None).is_err() {
        return;
    }
    let program = crate::check_source(source).expect("checks");
    let (module, removed) = crate::mir::lower_with_proved_checks(&program, false, |module| {
        let options = Options {
            prove_sites: true,
            ..Options::default()
        };
        verify_module(&program, module, &options).map(|report| report.proved_sites)
    })
    .expect("verifies");
    assert!(removed.bounds >= 1, "{removed:?}");
    assert!(removed.arithmetic >= 6, "{removed:?}");
    assert!(removed.assertions >= 3, "{removed:?}");
    assert_eq!(
        removed.total(),
        removed.bounds + removed.arithmetic + removed.assertions
    );
    crate::mir::checks::validate_checks(&module).expect("proved traps validate");
    let function = |name: &str| {
        module
            .functions
            .iter()
            .find(|function| function.name == name)
            .expect("the function")
    };
    let traps = |name: &str| {
        let mut traps = Vec::new();
        for block in &function(name).blocks {
            for instruction in &block.instructions {
                if let crate::mir::Instruction::Assign {
                    value:
                        crate::mir::Rvalue::Binary { trap, .. } | crate::mir::Rvalue::Unary { trap, .. },
                    ..
                } = instruction
                {
                    traps.push(*trap);
                }
            }
        }
        traps
    };
    use crate::mir::ArithmeticTrap;
    assert!(
        traps("avg").contains(&ArithmeticTrap::Proved),
        "{:?}",
        traps("avg")
    );
    assert!(!traps("avg")
        .iter()
        .any(|trap| trap.checks_overflow() || trap.checks_divisor()));
    // What is not proved keeps its checks: the `assert`, and `n * 2` and
    // `n // d`.
    let unproved = traps("unproved");
    assert!(!unproved.contains(&ArithmeticTrap::Proved), "{unproved:?}");
    let fails = function("unproved")
        .blocks
        .iter()
        .filter(|block| matches!(block.terminator, crate::mir::Terminator::AssertFail { .. }))
        .count();
    assert!(fails >= 1);
    assert_eq!(
        crate::run_source(source).expect("runs").stdout,
        "6\n23\n9\n"
    );
}

#[test]
fn strings_dicts_and_sets_are_modeled() {
    assert_proved(
        r#"
def greet(name: str) -> str:
    requires len(name) > 0
    ensures len(result) == len(name) + 7
    ensures result == "hello, " + name
    ensures result.starts_with("hello, ") and result.ends_with(name) and "llo" in result
    assert len("a\\b") == 3 and len("\"") == 1 and len("é") == 1
    return "hello, " + name

def order(a: str, b: str) -> bool:
    requires a < b
    ensures result
    ensures not (b <= a) and b > a and b >= a and a != b
    return a.contains("") and a.starts_with("") and b.ends_with("")

def lookup(d: dict[str, int64], k: str) -> int64:
    requires k in d
    requires all([d[v] >= 0 for v in d.keys()])
    ensures result == d[k] and result >= 0
    return d[k]

def counts() -> int64:
    mut d = {"a": 1, "b": 2}
    d["c"] = 3
    d["a"] = 4
    assert len(d) == 3 and not d.is_empty()
    assert "a" in d and not ("z" in d)
    assert d["a"] == 4 and d["b"] == 2
    mut total = 0
    for k in d.keys():
        total = 0 if k == "" else 1
    for v in d.values():
        assert v >= 0 or v < 0
    for (k, v) in d.items():
        assert k in d and d[k] == v
    d.clear()
    assert len(d) == 0 and not ("a" in d)
    return total

def by_number() -> None:
    mut d: dict[int64, bool] = {1: true}
    assert d[1]
    d[2] = false
    assert 2 in d and not d[2] and len(d) == 2
    names = {7: "seven"}
    assert names[7] == "seven" and len(names[7]) == 5

def total(s: set[int64]) -> int64:
    requires 3 in s and len(s) >= 1
    requires all([x > 0 for x in s])
    ensures result == len(s)
    assert 3 in s and not (0 in s)
    mut seen = 0
    for x in s:
        assert x > 0
        seen = x
    return len(s)

def adds(t: mut set[int64]) -> None:
    requires len(t) < 100
    n = len(t)
    t.add(7)
    assert 7 in t and len(t) <= n + 1 and len(t) >= n
    t.remove(7)
    assert not (7 in t)
    t.discard(7)
    t.clear()
    assert len(t) == 0 and t.is_empty()

def words() -> None:
    mut w = {"a", "b"}
    w.add("a")
    assert len(w) == 2 and "b" in w
    same = {"b", "a"}
    assert w == same
    assert {"x": 1} == {"x": 1}
    xs = ["p", "q"]
    assert "q" in xs

def pick(flag: bool) -> str:
    ensures len(result) == 1
    mut s = "a"
    mut d = {1: 1}
    mut t = {1}
    if flag:
        s = "b"
        d[2] = 2
        t.add(2)
    assert 1 in d and 1 in t
    return s

def main():
    print(greet("ada"))
    print(order("a", "b"))
    print(lookup({"x": 1}, "x"))
    print(counts())
    by_number()
    print(total({3, 4}))
    mut s = {1}
    adds(s)
    words()
    print(pick(true))
"#,
    );
    let Some(report) = assert_open(
        r#"
def bad(d: dict[str, int64]) -> int64:
    requires "k" in d
    return d["missing"]

def drop():
    mut t = {1}
    t.remove(2)

def caller(d: dict[str, int64]) -> int64:
    return bad(d)

def main():
    drop()
    print(caller({"k": 1}))
"#,
        &[
            "4 key present failed",
            "8 key present failed",
            "11 requires failed",
        ],
    ) else {
        return;
    };
    assert!(report
        .obligations
        .iter()
        .any(|o| o.message == "key is in the dict"));
}

#[test]
fn collections_outside_the_model_stay_open() {
    assert_open(
        r#"
class P:
    x: int64

def edges(a: str, b: str, d: dict[str, int64], e: dict[str, int64], s: set[str], t: set[str], xs: list[str]) -> bool:
    requires d == e and s == t
    requires "a" in xs and xs.contains("a") and not ("zz" in xs) or true
    requires "b" in "abc" and "a" not in s or true
    requires (a if len(a) > 0 else b) == a or true
    requires a + b == a + b
    requires a <= b or a >= b or a > b
    ensures result == (a >= b)
    return a >= b or (a > b and a <= b)

def unmodeled(m: dict[(int64, int64), int64], q: set[float64], flag: bool) -> int64:
    requires len(m) >= 0
    mut c = {2: P(x=0)}
    if flag:
        c[1] = P(x=1)
    mut w = {(1, 2): 3}
    w[(3, 4)] = 5
    mut z = {1.0}
    z.add(2.0)
    return len(c)

def unsupported(a: str, d: dict[str, P]) -> int64:
    requires "k" in d and d["k"].x >= 0
    requires a.split(",") == []
    return 0

def main():
    print(edges("a", "b", {"x": 1}, {"x": 1}, {"a"}, {"a"}, ["a"]))
    print(unmodeled({(1, 1): 1}, {1.0}, true))
    print(unsupported("ax", {"k": P(x=1)}))
"#,
        &["33 requires unsupported", "34 requires unsupported"],
    );
    // Characters past what SMT strings hold leave a literal unmodeled.
    assert_eq!(
        exec::smt_string("a\"\\\u{e9}"),
        Some("\"a\"\"\\u{5c}\\u{e9}\"".to_string())
    );
    assert_eq!(exec::smt_string("\u{10FFFF}"), None);
}

#[test]
fn contracts_read_float_and_str_values() {
    assert_proved(
        r#"
def scale(a: float64, b: float64) -> float64:
    requires a >= 1.0 and a <= 2.0 and b >= 1.0 and b <= 2.0
    ensures result == a * b and result - a * b == 0.0
    ensures result == (a + b) - (a + b) + a * b
    return a * b

def halve(x: float64) -> float64:
    requires x >= 1.0 and x <= 2.0
    ensures result == x / 2.0
    return x / 2.0

def join(a: str, b: str) -> str:
    ensures result == a + b
    ensures len(result) == len(a) + len(b)
    return a + b

def choose(flag: bool, a: str, b: str) -> str:
    ensures result == (a if flag else b)
    if flag:
        return a.clone()
    return b.clone()

def fchoose(flag: bool, x: float64) -> float64:
    requires x >= 1.0 and x <= 2.0
    ensures result == (x if flag else 1.0)
    if flag:
        return x
    return 1.0

def back(x: float32) -> int32:
    requires 0.0 <= x and x <= 10.0
    return x as int32

def main():
    print(scale(1.5, 1.5))
    print(halve(1.5))
    print(join("a", "b"))
    print(choose(true, "a", "b"))
    print(fchoose(false, 1.5))
    print(back(2.5))
"#,
    );
}

#[test]
fn float64_literals_in_a_dict_of_float32_round_to_the_value_type() {
    // A dict literal once stored the `float64` term of `0.1` in an array
    // of `float32` values, and the solver refused the query.
    assert_proved(
        r#"
def single() -> float32:
    ensures result == 2.5
    singles: dict[int64, float32] = {7: 0.1, 8: 2.5}
    return singles[8]

def main():
    print(single())
"#,
    );
}

#[test]
fn float64_literals_a_loop_appends_to_a_list_of_float32_round_to_the_element_type() {
    // The fact about what each pass appended once compared the `float64`
    // term of `0.1` with a `float32` element, and the solver refused the
    // query.
    assert_proved(
        r#"
def singles(n: int64) -> list[float32]:
    requires n >= 0
    ensures len(result) == n
    ensures forall(k in range(n), result[k] < 0.25)
    mut out: list[float32] = []
    for i in range(n):
        out.append(0.1)
    return out

def main():
    print(len(singles(3)))
"#,
    );
}

#[test]
fn float32_bounds_are_not_taken_from_float64_literals_that_round_away() {
    // `1e-300` is zero and `1e300` is infinite as a float32. Bounds computed
    // from them once made the first, weaker query contradict itself, which
    // proved each of these false claims.
    let Some(report) = assert_open(
        r#"
def div_tiny(x: float32, y: float32, w: float64) -> float32:
    requires w >= 1e-300 and x >= 0.0 and y > 0.0
    ensures x > 0.0
    return x / y

def mul_zero(x: float32, y: float32, w: float64) -> float32:
    requires w <= 1e300 and x >= 0.0 and y == 0.0
    ensures result > 1.0
    return x * y

def sub_huge(x: float32, y: float32, w: float64) -> float32:
    requires w <= 1e300 and x == 0.0 and y > 3.4028235e38
    ensures result > 5.0
    return x - y

def main():
    print(div_tiny(1.0, 5.0, 1.0))
"#,
        &["4 ensures failed", "9 ensures failed", "14 ensures failed"],
    ) else {
        return;
    };
    assert!(report.obligations.len() > 3);
}

#[test]
fn floats_are_ieee_754_values() {
    let Some(report) = assert_open(
        r#"
def half(x: float64) -> float64:
    requires 0.0 <= x and x <= 100.0
    ensures 0.0 <= result and result <= 50.0
    return x / 2.0

def bad(a: int64, b: int64) -> int64:
    return a % b

def conv(n: int64, x: float64) -> int64:
    requires 0 <= n and n <= 1000
    requires 0.0 <= x and x < 10.0
    f = n as float64
    assert f >= 0.0
    g = n.to_float()
    assert g == f
    return x as int64

def small(x: float32) -> float32:
    requires x >= 1.0
    y = x * 2.0
    assert y >= 2.0
    assert -y <= -2.0 and abs(-y) == y
    return y

def mean(xs: list[float64]) -> float64:
    requires len(xs) == 2
    requires all([0.0 <= x and x <= 1.0 for x in xs])
    ensures 0.0 <= result
    return (xs[0] + xs[1]) * 0.5

def narrow(x: float64) -> float32:
    requires 0.0 <= x and x <= 1.0
    ensures result >= 0.0
    ys: list[float32] = [1.5, 2.5]
    assert ys[0] < ys[1]
    return x as float32

def pick(flag: bool, x: float64) -> float64:
    requires x > 1.0
    ensures result > 0.0
    mut y = 1.0
    if flag:
        y = x
    return y

def root(x: float64) -> float64:
    requires x >= 4.0 and x <= 100.0
    return x.sqrt()

def main():
    print(half(3.0))
    print(bad(1, 2))
    print(conv(3, 2.5))
    print(small(1.5))
    print(mean([0.5, 0.25]))
    print(narrow(0.5))
    print(pick(true, 2.0))
    print(root(9.0))
"#,
        &["8 division by zero failed"],
    ) else {
        return;
    };
    let failed = report
        .obligations
        .iter()
        .find_map(|obligation| match &obligation.status {
            Status::Failed { counterexample, .. } => Some(counterexample.clone()),
            _ => None,
        })
        .expect("a failed check");
    assert!(
        failed
            .iter()
            .any(|(name, value)| name == "b" && value.contains('0')),
        "{failed:?}"
    );
}

#[test]
fn a_call_through_a_function_value_that_names_a_function_is_a_call_of_it() {
    assert_open(
        r#"
def inc(n: int64) -> int64:
    requires n < 100
    ensures result == n + 1
    return n + 1

def apply(f: def(n: int64) -> int64, x: int64) -> int64:
    return f(x)

def direct() -> int64:
    g = inc
    y = g(5)
    assert y == 6
    return g(y)

def wrong() -> int64:
    g = inc
    return g(500)

def escapes() -> int64:
    return apply(inc, 3)


def keep(n: int64) -> int64:
    return n

def chosen(flag: bool) -> int64:
    mut g = keep
    if flag:
        g = inc
    return g(1)

def stored() -> int64:
    fs = [inc]
    return fs[0](2)

def main():
    print(direct())
    print(escapes())
    print(chosen(true))
    print(stored())
"#,
        &[
            "18 requires failed",
            "21 requires unsupported",
            "30 requires unsupported",
            "34 requires unsupported",
        ],
    );
}

#[test]
fn a_task_start_proves_its_target_requires_and_its_result_has_the_ensures() {
    assert_open(
        r#"
def work(n: int64) -> int64:
    requires 0 <= n and n < 1000
    ensures result == n * 2
    return n * 2

def run() -> int64:
    mut out = 0
    with group = TaskGroup():
        task = group.start(work, 21)
        group.start_soon(work, 3)
        match task.result():
            case TaskResult.Ready(value):
                assert value == 42
                out = value
            case _:
                out = 0
    return out

def fallback() -> int64:
    mut v = 0
    with group = TaskGroup():
        task = group.start(work, 5)
        v = task.result_or(10)
    assert v == 10
    return v

def bad() -> int64:
    mut v = 0
    with group = TaskGroup():
        task = group.start(work, 5000)
        v = task.result_or(0)
    return v

def main():
    print(run())
    print(fallback())
"#,
        &["31 requires failed"],
    );
}

#[test]
fn recover_checks_its_targets_preconditions() {
    assert_open(
        r#"
import control

def work(n: int64) -> int64:
    requires n >= 0
    return n

def main():
    _ = control.recover(work, 4)
    _ = control.recover(work, -1)
"#,
        &["10 requires failed"],
    );
}

#[test]
fn extern_functions_have_trusted_contracts() {
    let dir = script_dir("extern-contract");
    std::fs::write(
        dir.join("Aura.toml"),
        "[package]\nname = \"ffi_spec\"\nversion = \"0.1.0\"\nedition = \"2026\"\nallow_ffi = true\n",
    )
    .expect("manifest");
    std::fs::create_dir_all(dir.join("src")).expect("src");
    let main = dir.join("src/main.au");
    std::fs::write(
        &main,
        r#"extern "C" def abs_value(x: int32) -> int32:
    requires x > -2147483648
    ensures result >= 0
    ensures result == x or result == -x

extern "C" def plain(x: int32) -> int32

extern "C" def fill(data: mut list[uint8], n: int64) -> None:
    requires n <= len(data)
    ensures len(data) >= n

def use_it(x: int32) -> int32:
    requires x > -100
    y = abs_value(x)
    assert y >= 0
    return plain(y)

def bad() -> int32:
    return abs_value(-2147483648)

def buffers() -> int64:
    mut data: list[uint8] = [0, 0, 0]
    fill(data, 2)
    assert len(data) >= 2
    fill(data, 9)
    return len(data)

def main():
    print(use_it(-5))

extern "C" opaque class Store drop close_store
extern "C" class Div:
    quot: int32
    rem: int32

extern "C" def magnitude(x: int32) -> int32 symbol "abs":
    requires x > -2147483648
    ensures result >= 0
extern "C" def div(numerator: int32, denominator: int32) -> Div:
    requires denominator != 0
    ensures result.quot * denominator + result.rem == numerator
extern "C" def open_store(path: cstr, out: mut Store | None) -> int32:
    ensures result >= 0
extern "C" def close_store(store: own Store) -> int32
extern "C" def apply(f: def(value: int64) -> int64, value: int64) -> int64:
    requires value >= 0
extern "C" def total(values: ptr[float64], count: int64) -> float64:
    requires 0 <= count and count <= len(values)

def renamed(x: int32) -> int32:
    requires x > -100
    ensures result >= 0
    return magnitude(x)

def halves(total: int32) -> int32:
    requires total >= 0
    ensures result * 2 + (total - result * 2) == total
    parts = div(total, 2)
    return parts.quot

def by_itself(total: int32) -> int32:
    return div(total, total).rem

def same(value: int64) -> int64:
    return value

def applied(start: int64) -> int64:
    return apply(same, start)

def opened() -> int32:
    ensures result >= 0
    mut slot: Store | None = None
    return open_store(":memory:", slot)

def summed() -> float64:
    values: list[float64] = [1.0, 2.0]
    return total(values, 3)
"#,
    )
    .expect("source");
    let program = crate::check_path(&main).expect("an extern contract checks");
    if smt::SolverCommand::find(None).is_ok() {
        let module = crate::mir::lower_for_verification(&program);
        let report = verify_module(&program, &module, &Options::default()).expect("verifies");
        assert_eq!(
            open_checks(&report),
            // A contract is found by the declared name, not the C symbol,
            // and covers struct results, callbacks, and array pointers.
            [
                "19 requires failed",
                "25 requires failed",
                "62 requires failed",
                "68 requires failed",
                "77 requires failed"
            ],
            "{report:#?}"
        );
    }
    // The contract checks like a function's.
    std::fs::write(
        &main,
        "extern \"C\" def f(x: int32) -> int32:\n    ensures result > y\n\ndef main():\n    print(f(1))\n",
    )
    .expect("source");
    let error = crate::check_path(&main).expect_err("an unknown name");
    assert!(error.message.contains("`y`"), "{}", error.message);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn callable_aliases_carry_contracts() {
    assert_open(
        r#"
type Step = def(n: int64) -> int64:
    requires 0 <= n and n < 100
    ensures result > n

type Boxed = Callable[def(n: int64) -> int64]:
    requires 0 <= n and n < 500
    ensures result >= n

def inc(n: int64) -> int64:
    requires n < 1000
    ensures result == n + 1
    return n + 1

def jump(n: int64) -> int64:
    requires n < 10
    return n + 5

def odd(n: int64) -> int64:
    requires n ** 2 >= 0
    return n + 1

def apply_twice(f: Step, x: int64) -> int64:
    requires 0 <= x and x < 50
    ensures result > x
    y = f(x)
    if y < 100:
        return f(y)
    return y

def again(f: Step) -> int64:
    return apply_twice(f, 1)

def plain(f: def(n: int64) -> int64) -> int64:
    return f(1)

def leak(f: Step) -> int64:
    return plain(f)

def boxed(g: Boxed) -> int64:
    ensures result >= 2
    return g(2)

def main():
    print(apply_twice(inc, 3))
    print(apply_twice(jump, 3))
    print(again(inc))
    print(apply_twice(lambda n: n + 1, 3))
    print(boxed(Boxed(inc)))
    print(leak(inc))
    print(apply_twice(odd, 3))
"#,
        &[
            "38 requires unsupported",
            "46 requires failed",
            "46 ensures failed",
            "48 requires unsupported",
            "48 overflow failed",
            "51 ensures failed",
        ],
    );
    for (source, message) in [
        (
            "type S[T] = def(n: T) -> T:\n    requires true\n",
            "a contract on a generic type alias is not supported yet",
        ),
        (
            "type S = int64:\n    requires true\n",
            "only a callable type such as `Callable[def(n: int64) -> int64]` can have a contract",
        ),
        (
            "type S = def(int64) -> int64:\n    requires true\n",
            "a callable type with a contract names each parameter, as in `def(n: int64)`",
        ),
        (
            "type S = def(n: mut list[int64]) -> int64:\n    requires true\n",
            "a callable type with a contract cannot take a `mut` parameter yet",
        ),
        (
            "type S = def(n: int64) -> int64:\n    ensures result > m\n",
            "unknown name `m`",
        ),
        (
            "type S = def(n: int64) -> int64:\n    decreases n\n",
            "a callable type states only `requires` and `ensures`",
        ),
    ] {
        let error = crate::check_source(&format!("{source}\ndef main():\n    pass\n"))
            .expect_err("a contract the checker refuses");
        assert_eq!(error.message, message, "{source}");
    }
}

#[test]
fn operator_trait_calls_on_type_parameters_rely_on_the_implementations() {
    let source = r#"
class Meters:
    v: int64

impl Ord[Meters] for Meters:
    def lt(self, rhs: Meters) -> bool:
        ensures result == (self.v < rhs.v)
        return self.v < rhs.v
    def le(self, rhs: Meters) -> bool:
        return self.v <= rhs.v
    def gt(self, rhs: Meters) -> bool:
        return self.v > rhs.v
    def ge(self, rhs: Meters) -> bool:
        return self.v >= rhs.v

def smaller[T: Ord[T]](a: T, b: T) -> bool:
    return a < b

def main():
    print(smaller(Meters(v=1), Meters(v=2)))
    print(smaller(1, 2))
"#;
    assert_proved(source);
}

#[test]
fn record_equality_lookups_and_unmodeled_spec_methods() {
    let Some(report) = verify(
        r#"
class P:
    x: int64
    y: int64

    spec def power(self) -> int64:
        return self.x ** 2

def same(a: P) -> bool:
    b = P(x=a.x, y=a.y)
    assert a == b
    return a == b

def at(xs: list[int64]) -> int64:
    requires len(xs) >= 1
    match xs.lookup(0):
        case Lookup.Found(v):
            return v
        case Lookup.Missing:
            assert false
            return 0

def squared(p: P) -> int64:
    requires p.x == 3
    ensures result >= 0
    return p.power()

def main():
    print(same(P(x=1, y=2)))
    print(at([1]))
"#,
    ) else {
        return;
    };
    assert_eq!(open_checks(&report), Vec::<String>::new(), "{report:#?}");
}

#[test]
fn dict_get_and_remove_are_lookups_of_the_modeled_dict() {
    assert_open(
        r#"
def price_or(prices: dict[str, int64], item: str) -> int64:
    requires all([prices[k] >= 0 for k in prices.keys()])
    ensures result >= 0
    match prices.get(item):
        case Lookup.Found(p):
            return p
        case Lookup.Missing:
            return 0

def found_when_present(m: dict[int64, int64], k: int64) -> bool:
    requires k in m
    ensures result
    match m.get(k):
        case Lookup.Found(v):
            return true
        case Lookup.Missing:
            return false

def take(m: dict[int64, int64], k: int64) -> int64:
    requires k in m and len(m) == 3
    ensures result == 2
    mut mm = m.copy()
    mm.remove(k)
    assert not (k in mm)
    return len(mm)

def removed_value(k: int64) -> int64:
    ensures result == 7
    mut m: dict[int64, int64] = {}
    m[k] = 7
    match m.remove(k):
        case Lookup.Found(v):
            assert len(m) == 0
            return v
        case Lookup.Missing:
            return 0

def missing(m: dict[int64, int64], k: int64) -> int64:
    ensures result > 0
    match m.get(k):
        case Lookup.Found(v):
            return 1
        case Lookup.Missing:
            return 0

def main():
    print(price_or({"a": 1}, "a"))
    print(found_when_present({1: 2}, 1))
    print(take({1: 1, 2: 2, 3: 3}, 1))
    print(removed_value(3))
    print(missing({1: 1}, 1))
"#,
        &["40 ensures failed"],
    );
}

#[test]
fn callable_fields_and_results_carry_their_alias_contract() {
    assert_open(
        r#"
type Step = def(n: int64) -> int64:
    requires 0 <= n and n < 100
    ensures result > n

def inc(n: int64) -> int64:
    requires n < 1000
    ensures result == n + 1
    return n + 1

def dec(n: int64) -> int64:
    requires n > -1000
    ensures result == n - 1
    return n - 1

class Stepper:
    step: Step
    count: int64

    def advance(self, n: int64) -> int64:
        requires 0 <= n and n < 100
        ensures result > n
        return self.step(n)

def make() -> Step:
    return inc

def make_bad() -> Step:
    return dec

def pass_on(f: Step) -> Step:
    return f

def unknown(f: def(n: int64) -> int64) -> Step:
    return f

def use_made() -> int64:
    ensures result > 5
    s = make()
    return s(5)

def build() -> Stepper:
    return Stepper(step=inc, count=0)

def build_bad() -> Stepper:
    return Stepper(step=dec, count=0)

def reset(s: mut Stepper):
    s.step = dec

def run(s: Stepper) -> int64:
    ensures result > 3
    return s.step(3)

def main():
    print(use_made())
    print(build().advance(1))
    print(run(build()))
    print(make_bad()(1))
    print(pass_on(inc)(1))
    print(unknown(inc)(1))
    print(build_bad().count)
    mut s = build()
    reset(s)
"#,
        &[
            "29 ensures failed",
            "35 requires unsupported",
            "46 ensures failed",
            "49 ensures failed",
            "61 requires unsupported",
        ],
    );
}

#[test]
fn float_division_and_square_roots_prove_from_their_rounding_facts() {
    let started = std::time::Instant::now();
    let Some(report) = assert_open(
        r#"
def ratio(x: float64, y: float64) -> float64:
    requires 0.0 <= x and x <= 100.0
    requires 1.0 <= y and y <= 10.0
    ensures 0.0 <= result and result <= x
    return x / y

def share(part: float64, total: float64) -> float64:
    requires 0.0 <= part and part <= total and total > 0.0 and total <= 1000000.0
    ensures 0.0 <= result and result <= 1.0
    return part / total

def bounded(x: float64, y: float64) -> float64:
    requires 0.0 <= x and x <= 8.0
    requires 2.0 <= y and y <= 4.0
    ensures 0.25 <= result or x < 1.0
    ensures result <= 4.0
    return x / y

def negative(x: float64, y: float64) -> float64:
    requires -8.0 <= x and x <= 0.0 and 2.0 <= y
    ensures -4.0 <= result and result <= 0.0
    return x / y

def root(x: float64) -> float64:
    requires 1.0 <= x and x <= 100.0
    ensures 1.0 <= result and result <= 10.0 and result <= x
    return x.sqrt()

def small_root(x: float32) -> float32:
    requires 0.0 <= x and x <= 1.0
    ensures x <= result and result <= 1.0
    return sqrt(x)

def mean(total: float64, n: int64) -> float64:
    requires 1 <= n and n <= 1000
    requires 0.0 <= total and total <= 1000.0
    ensures 0.0 <= result and result <= 1000.0
    return total / n.to_float()

def same(x: float64) -> float64:
    requires 1.0 <= x and x <= 2.0
    ensures result < x
    return x / 1.0

def main():
    print(ratio(3.0, 2.0))
    print(share(1.0, 2.0))
    print(bounded(4.0, 2.0))
    print(negative(-4.0, 2.0))
    print(root(4.0))
    print(small_root(0.25))
    print(mean(10.0, 3))
    print(same(1.5))
"#,
        &["43 ensures failed"],
    ) else {
        return;
    };
    assert!(report.obligations.len() > 10);
    // Each of these took the exact query past its time limit.
    assert!(
        started.elapsed() < std::time::Duration::from_secs(60),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn steps_outside_the_model_stay_open_with_site_proofs_and_in_the_cache() {
    let dir = std::env::temp_dir().join(format!("aura-verify-open-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let source = r#"
def invert(a: int64) -> int64:
    return ~a

def power(a: float64, b: float64) -> float64:
    return a ** b

def shift(a: int64, b: int64) -> int64:
    return a << b

def int_power(a: int64, b: int64) -> int64:
    return a ** b

def main():
    print(invert(1))
    print(power(2.0, 2.0))
    print(shift(3, 1))
    print(int_power(3, 1))
"#;
    let plain = Options {
        cache_dir: Some(dir.clone()),
        ..Options::default()
    };
    let Some(first) = verify_with(source, &plain) else {
        return;
    };
    let open = open_checks(&first);
    assert_eq!(
        open,
        [
            "6 overflow unsupported",
            "9 overflow failed",
            "9 overflow failed",
            "12 overflow failed",
            "12 overflow unsupported"
        ],
        "{first:#?}"
    );
    // An open step is part of the function's cache key, and its answer is
    // never stored as a proof.
    let again = verify_with(source, &plain).expect("a solver");
    assert_eq!(open_checks(&again), open);
    // Asking for site proofs, as a build does, leaves the same steps open.
    let sites = Options {
        prove_sites: true,
        ..Options::default()
    };
    let report = verify_with(source, &sites).expect("a solver");
    assert_eq!(open_checks(&report), open, "{report:#?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn false_float_claims_fail_with_inputs_the_program_can_have() {
    // Each claim holds for many inputs and fails for many. The search for
    // a failing input can outlast the time limit; an input tried directly
    // shows the failure at once.
    let Some(report) = assert_open(
        r#"
def roots(a: float64) -> float64:
    requires a >= 1.0 and a <= 1000000.0
    ensures result == a
    return a.sqrt() * a.sqrt()

def thirds(a: float64, b: float64) -> float64:
    requires a >= 1.0 and a <= 1000.0 and b >= 1.0 and b <= 1000.0
    ensures result == a
    return a / b * b

def narrow(a: float32) -> float32:
    requires a >= 1.0 and a <= 1000.0
    ensures result == a
    return a / 3.0 * 3.0

def branch(a: float64, n: int64) -> float64:
    requires a >= 1.0 and a <= 1000.0 and n >= 1 and n <= 10
    ensures result == a
    if n > 5:
        return a * 0.1 / 0.1
    return a

def main():
    print(roots(4.0))
    print(thirds(1.0, 2.0))
    print(narrow(3.0))
    print(branch(1.0, 1))
"#,
        &[
            "4 ensures failed",
            "9 ensures failed",
            "14 ensures failed",
            "19 ensures failed",
        ],
    ) else {
        return;
    };
    let values = |line: usize| -> Vec<(String, String)> {
        let obligation = report
            .obligations
            .iter()
            .find(|obligation| obligation.span.line == line)
            .expect("a check on the line");
        let Status::Failed { counterexample, .. } = &obligation.status else {
            panic!("{obligation:?}");
        };
        counterexample.clone()
    };
    let float = |pairs: &[(String, String)], name: &str| -> f64 {
        let (_, value) = pairs
            .iter()
            .find(|(input, _)| input == name)
            .unwrap_or_else(|| panic!("no `{name}` in {pairs:?}"));
        value.parse().expect("a float")
    };
    // Every reported input is inside the `requires` and breaks the claim.
    let a = float(&values(4), "a");
    assert!((1.0..=1e6).contains(&a) && a.sqrt() * a.sqrt() != a, "{a}");
    let pairs = values(9);
    let (a, b) = (float(&pairs, "a"), float(&pairs, "b"));
    assert!((1.0..=1000.0).contains(&a) && (1.0..=1000.0).contains(&b));
    assert!(a / b * b != a, "{a} {b}");
    let a = float(&values(14), "a") as f32;
    assert!((1.0..=1000.0).contains(&a) && a / 3.0 * 3.0 != a, "{a}");
    let pairs = values(19);
    let a = float(&pairs, "a");
    let n: i64 = pairs
        .iter()
        .find(|(input, _)| input == "n")
        .expect("n")
        .1
        .parse()
        .expect("an integer");
    assert!((1.0..=1000.0).contains(&a) && (6..=10).contains(&n));
    assert!(a * 0.1 / 0.1 != a, "{a}");
}

/// A stand-in solver for checks whose float inputs are fixed. It answers
/// `RANGE` when asked whether the function can have the inputs and `ANSWER`
/// when asked a check with them, counts both in `LOG`, and answers every
/// other check `unknown`.
#[cfg(unix)]
const SAMPLED_SOLVER: &str = r#"fixed=0
range=0
while IFS= read -r line; do
  case "$line" in
    *define-fun*) fixed=1 ;;
    *"inputs the function can have"*) range=1 ;;
  esac
  case "$line" in
    *check-sat*)
      if [ "$fixed" = 0 ]; then echo unknown
      elif [ "$range" = 1 ]; then echo range >> "LOG"; echo RANGE
      else echo check >> "LOG"; echo ANSWER; fi
      fixed=0
      range=0 ;;
    *get-value*) echo '(error "no model")' ;;
    *echo*) echo "$line" | sed 's/.*echo "\(.*\)".*/\1/' ;;
  esac
done
"#;

#[cfg(unix)]
#[test]
fn a_float_check_is_tried_with_fixed_inputs_before_the_exact_search() {
    let dir = script_dir("samples");
    let program = crate::check_source(
        "def thirds(a: float64) -> float64:\n    requires a >= 1.0 and a <= 8.0\n    ensures result == a\n    return a / 3.0 * 3.0\n\ndef whole(n: int64) -> int64:\n    requires n >= 0 and n <= 8\n    ensures result == n\n    return n + 0\n\ndef main():\n    print(thirds(3.0))\n    print(whole(1))\n",
    )
    .expect("checks");
    let module = crate::mir::lower_for_verification(&program);
    let run = |name: &str, range: &str, answer: &str, function: &str| {
        let log = dir.join(format!("{name}.log"));
        let body = SAMPLED_SOLVER
            .replace("LOG", &log.to_string_lossy())
            .replace("RANGE", range)
            .replace("ANSWER", answer);
        let options = Options {
            solver: Some(script(&dir, "z3", &body, true)),
            function_filter: Some(function.to_string()),
            ..Options::default()
        };
        let report = verify_module(&program, &module, &options).expect("runs");
        let log = std::fs::read_to_string(&log).unwrap_or_default();
        let count = |kind: &str| log.lines().filter(|line| *line == kind).count();
        (
            open_checks(&report),
            report.obligations.len(),
            count("range"),
            count("check"),
        )
    };
    let all = |open: &[String], status: &str| open.iter().all(|check| check.ends_with(status));
    // A check that fails with its inputs fixed has failed: the exact
    // search, which this solver cannot finish, is not asked. The allowed
    // inputs are found once for the function.
    let (open, checks, ranged, fixed) = run("fails", "sat", "sat", "thirds");
    assert!(checks > 0);
    assert!(all(&open, "failed"), "{open:?}");
    assert_eq!(
        (open.len(), ranged, fixed),
        (checks, float::SAMPLES, checks)
    );
    // Inputs that satisfy a check decide nothing: every allowed row is
    // tried, up to the function's allowance, and the exact search answers.
    let (open, checks, ranged, fixed) = run("holds", "sat", "unsat", "thirds");
    assert!(all(&open, "unknown"), "{open:?}");
    assert_eq!((open.len(), ranged), (checks, float::SAMPLES));
    assert_eq!(
        fixed,
        (checks * float::SAMPLES).min(SAMPLE_CHECKS * float::SAMPLES)
    );
    // A solver that cannot compute a fixed check is not asked for another.
    let (open, checks, ranged, fixed) = run("slow", "sat", "unknown", "thirds");
    assert!(all(&open, "unknown"), "{open:?}");
    assert_eq!((open.len(), ranged, fixed), (checks, float::SAMPLES, 1));
    // When the function can have none of the candidates, no check is tried.
    let (open, checks, ranged, fixed) = run("none", "unsat", "sat", "thirds");
    assert!(all(&open, "unknown"), "{open:?}");
    assert_eq!((open.len(), ranged, fixed), (checks, float::CANDIDATES, 0));
    // Nor when the solver cannot say whether it can have one.
    let (open, _, ranged, fixed) = run("undecided", "unknown", "sat", "thirds");
    assert!(all(&open, "unknown"), "{open:?}");
    assert_eq!((ranged, fixed), (1, 0));
    // A function without float arithmetic has no fixed checks.
    let (_, checks, ranged, fixed) = run("whole", "sat", "sat", "whole");
    assert!(checks > 0);
    assert_eq!((ranged, fixed), (0, 0));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn only_declared_float_inputs_are_fixed() {
    let program = crate::check_source(
        "def mix(a: float64, b: float32, n: int64, xs: list[float64]) -> float64:\n    requires len(xs) > 0 and b >= 0.0 and n >= 0\n    return a / 2.0 + xs[0]\n\ndef plain(n: int64) -> int64:\n    return n\n\ndef main():\n    print(mix(1.0, 1.0, 1, [1.0]))\n    print(plain(1))\n",
    )
    .expect("checks");
    let module = crate::mir::lower_for_verification(&program);
    let cx = VerifyContext::new(&program, &module);
    let preludes = |name: &str| {
        let function = module
            .functions
            .iter()
            .find(|function| function.name.ends_with(name))
            .expect("the function");
        let mut exec = exec::Exec::new(&cx, function);
        let entry = exec.entry_state();
        exec.assume_entry_requires(&entry);
        exec.assume_entry_parameters(&entry);
        exec.run(entry);
        let fixed = sample_preludes(&exec, &[2.0]);
        (fixed, exec.decls.len())
    };
    let (fixed, decls) = preludes("mix");
    assert_eq!(fixed.len(), float::CANDIDATES);
    for text in &fixed {
        // Both float parameters are defined, each in its own type, and
        // everything else is declared as before.
        assert_eq!(text.lines().count(), decls, "{text}");
        let defined: Vec<&str> = text
            .lines()
            .filter(|line| line.starts_with("(define-fun "))
            .collect();
        assert_eq!(defined.len(), 2, "{text}");
        assert!(defined[0].contains("() Float64 (fp #b"), "{text}");
        assert!(defined[1].contains("() Float32 (fp #b"), "{text}");
    }
    // No float input, no samples.
    assert!(preludes("plain").0.is_empty());
}

#[test]
fn cross_module_contracts_invariants_specs_and_lemmas_are_verified() {
    if smt::SolverCommand::find(None).is_err() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("aura_verify_xmod_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).expect("src");
    std::fs::write(
        dir.join("Aura.toml"),
        "[package]\nname = \"xmod\"\nversion = \"0.1.0\"\nedition = \"2026\"\nallow_ffi = true\n",
    )
    .expect("manifest");
    std::fs::write(
        dir.join("src/bank.au"),
        r#"spec def private_positive(x: int64) -> bool:
    return x > 0

public spec def within_limit(amount: int64, balance: int64) -> bool:
    return private_positive(amount) and amount <= balance

public class Account:
    public balance: int64
    invariant self.balance >= 0

    public spec def ok_balance(self) -> bool:
        return self.balance >= 0

    public def deposit(mut self, amount: int64):
        requires amount > 0
        ensures self.balance == old(self.balance) + amount
        self.balance += amount

public def withdraw(balance: int64, amount: int64) -> int64:
    requires within_limit(amount, balance)
    ensures result == balance - amount
    return balance - amount

public lemma def bogus_bounds(xs: list[int64]):
    ensures len(xs) >= 5
    pass

public extern "C" def clamp_idx(i: int64, n: int64) -> int64 symbol "c_clamp_idx":
    requires n > 0
    ensures 0 <= result and result < n
"#,
    )
    .expect("bank.au");

    let main = dir.join("src/main.au");
    std::fs::write(
        &main,
        r#"import bank
from bank import Account, withdraw, within_limit, bogus_bounds, clamp_idx

def bad_invariant() -> bool:
    bad_acc = Account(balance=-5)
    return bad_acc.ok_balance()

def bad_extern_requires() -> int64:
    return clamp_idx(0, 0)

def bad_fn_requires() -> int64:
    return withdraw(10, 99)

def good_calls() -> int64:
    requires within_limit(3, 10)
    requires bank.within_limit(4, 10)
    mut acc = Account(balance=10)
    acc.deposit(5)
    assert acc.balance == 15
    idx = clamp_idx(99, 4)
    xs = [10, 20, 30, 40]
    return xs[idx] + withdraw(10, 3)

def uses_unproved_imported_lemma(xs: list[int64]) -> int64:
    bogus_bounds(xs)
    return xs[0]

def main():
    print(good_calls())
"#,
    )
    .expect("main.au");

    let program = crate::check_path(&main).expect("cross-module contracts check");
    let module = crate::mir::lower_for_verification(&program);
    let options = Options {
        prove_sites: true,
        ..Default::default()
    };
    let report = verify_module(&program, &module, &options).expect("verifies");
    let open = open_checks(&report);
    assert!(
        open.iter()
            .any(|item| item.starts_with("5 class invariant failed")),
        "imported class invariant violation must fail verification: {open:?}"
    );
    assert!(
        open.iter()
            .any(|item| item.starts_with("9 requires failed")),
        "imported extern with symbol requires violation must fail verification: {open:?}"
    );
    assert!(
        open.iter()
            .any(|item| item.starts_with("12 requires failed")),
        "imported function requires violation must fail verification: {open:?}"
    );
    assert!(
        open.iter().any(|item| item.contains("ensures failed")),
        "unproved imported lemma must surface an open obligation: {open:?}"
    );
    assert!(
        report.proved_sites.is_empty(),
        "an unproved imported lemma must clear proved_sites: {:?}",
        report.proved_sites
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn default_argument_well_definedness_is_verified() {
    assert_open(
        r#"
def boom(x: int64 = 1 // 0) -> int64:
    return x

def main():
    print(boom())
"#,
        &["2 division by zero failed"],
    );
}

#[test]
fn recursive_spec_defs_verify_for_concrete_and_bounded_inputs_and_reject_unbounded() {
    assert_proved(
        r#"
spec def tri_rec(n: int64) -> int64:
    return 0 if n <= 0 else n + tri_rec(n - 1)

def concrete_tri() -> int64:
    ensures result == tri_rec(4)
    return 10

def bounded_tri(n: int64) -> int64:
    requires 0 <= n and n <= 5
    ensures result == tri_rec(n)
    mut i = 0
    mut acc = 0
    while i < n:
        invariant 0 <= i and i <= n
        invariant acc == tri_rec(i)
        decreases n - i
        i += 1
        acc += i
    return acc

def main():
    print(concrete_tri())
    print(bounded_tri(4))
"#,
    );

    assert_open(
        r#"
spec def loop_forever(n: int64) -> int64:
    return loop_forever(n)

def impossible(n: int64) -> int64:
    ensures result == loop_forever(n)
    return 0

def main():
    print(impossible(1))
"#,
        &["6 ensures unsupported", "7 assert unsupported"],
    );
}

const TRAIT_OBJECT_SHAPES: &str = r#"
trait Shape:
    def area(self) -> int64:
        ensures result >= 0

    def grow(mut self, by: int64) -> None:
        requires by >= 0 and by < 100

class Square:
    side: int64

class Slab:
    width: int64

impl Shape for Square:
    def area(self) -> int64:
        ensures result == 9
        return 9

    def grow(mut self, by: int64) -> None:
        if self.side < 1000:
            self.side = by

impl Shape for Slab:
    def area(self) -> int64:
        ensures result == 2
        return 2

    def grow(mut self, by: int64) -> None:
        self.width = 0
"#;

#[test]
fn a_trait_object_made_from_a_known_type_keeps_that_type_and_its_value() {
    let source = format!(
        r#"{TRAIT_OBJECT_SHAPES}
def received(shape: dyn Shape) -> int64:
    ensures result >= 0
    return shape.area()

def first(shapes: list[dyn Shape]) -> int64:
    requires len(shapes) > 0
    ensures result >= 0
    return shapes[0].area()

def exact() -> int64:
    ensures result == 9
    shape: dyn Shape = Square(side=3)
    return shape.area()

def grown() -> int64:
    ensures result == 9
    mut shape: dyn Shape = Square(side=3)
    shape.grow(5)
    return shape.area()

def merged(flag: bool) -> int64:
    ensures result == 2
    mut shape: dyn Shape = Square(side=1)
    if flag:
        shape = Square(side=2)
    match shape:
        case Square as square:
            return 2
        case _:
            return 0

def arm(shape: dyn Shape) -> int64:
    ensures result >= 0
    match shape:
        case Square as square:
            return square.area()
        case _:
            return shape.area()

def known() -> int64:
    ensures result == 4
    shape = Square(side=4) as dyn Shape
    match shape:
        case Square as square:
            return square.side
        case _:
            return 0

def changed() -> int64:
    ensures result == 7
    mut shape: dyn Shape = Square(side=3)
    match mut shape:
        case Square as square:
            square.side = 7
        case _:
            pass
    match shape:
        case Slab as slab:
            return slab.width
        case Square as square:
            return square.side
        case _:
            return 0

def main():
    print(received(Slab(width=1)))
    print(first([Square(side=1)]))
    print(exact())
    print(grown())
    print(arm(Slab(width=1)))
    print(known())
    print(changed())
    print(merged(true))
"#
    );
    assert_proved(&source);
}

#[test]
fn a_trait_object_of_an_unknown_type_gives_only_the_trait_contract() {
    // The held type decides the call, so a wrong claim about it stays
    // open. Two paths that hold different types merge to an unknown one,
    // and a trait object the function receives may hold any type.
    let source = format!(
        r#"{TRAIT_OBJECT_SHAPES}
def wrong() -> int64:
    ensures result == 2
    shape: dyn Shape = Square(side=3)
    return shape.area()

def either(flag: bool) -> int64:
    ensures result == 9
    mut shape: dyn Shape = Square(side=1)
    if flag:
        shape = Slab(width=1)
    return shape.area()

def received(shape: dyn Shape) -> int64:
    ensures result == 9
    match shape:
        case Slab as slab:
            return 9
        case _:
            return shape.area()

def main():
    print(wrong())
    print(either(false))
    print(received(Square(side=1)))
"#
    );
    assert_open(
        &source,
        &[
            "33 ensures failed",
            "38 ensures failed",
            "45 ensures failed",
        ],
    );
}

#[test]
fn a_recursive_spec_def_past_its_unfolding_limit_says_so() {
    let Some(report) = verify(
        r#"
spec def tri(n: int64) -> int64:
    return 0 if n <= 0 else n + tri(n - 1)

def total(n: int64) -> int64:
    requires n >= 0
    ensures result == tri(n)
    return 0

def main():
    print(total(3))
"#,
    ) else {
        return;
    };
    let messages: Vec<&str> = report
        .obligations
        .iter()
        .filter(|obligation| obligation.status != Status::Proved)
        .map(|obligation| obligation.message.as_str())
        .collect();
    assert!(
        messages.contains(&"`spec def tri` needs at most 8 levels of recursion here"),
        "{messages:?}"
    );
}

#[test]
fn a_spec_def_unfolds_for_concrete_arguments_of_every_plain_kind() {
    assert_proved(
        r#"
spec def pick(n: int64, flag: bool, label: str, pair: (int64, int64), nothing: None) -> int64:
    return 0 if n >= 0 else pick(n + 1, not flag, label, pair, nothing) + pair[0]

def run() -> int64:
    ensures result == pick(-3, true, "a", (2, 5), None)
    return 6

def main():
    print(run())
"#,
    );
}

#[test]
fn a_for_invariant_that_ignores_the_target_holds_after_the_loop() {
    // The clause is checked before the loop asks for each element, so the
    // code after the loop keeps it, whatever the loop runs over.
    assert_proved(
        r#"
def total(values: list[int64]) -> int64:
    ensures result >= 0
    mut sum = 0
    for value in values:
        invariant 0 <= sum and sum <= 1000000
        if 0 <= value and value <= 100 and sum < 1000:
            sum += value
    return sum

def adults(ages: dict[str, int64]) -> int64:
    ensures 0 <= result and result <= 1000
    mut count = 0
    for name, age in ages.items():
        invariant 0 <= count and count <= 1000
        if age >= 18 and count < 1000:
            count += 1
    return count

def positives(values: list[int64]) -> int64:
    ensures result >= 0
    mut hits = 0
    for index, value in enumerate(values):
        invariant 0 <= hits and hits <= 1000
        invariant index >= 0
        if value > 0 and hits < 1000:
            hits += 1
    return hits

def skips(values: set[int64]) -> int64:
    ensures result >= 0
    mut count = 0
    for value in values:
        invariant 0 <= count and count <= 1000
        if value == 2:
            continue
        if count < 1000:
            count += 1
    return count

def main():
    print(total([1, 2, 3]))
    print(adults({"a": 20, "b": 3}))
    print(positives([1, -2, 3]))
    print(skips({1, 2, 5}))
"#,
    );
}

#[test]
fn contracts_and_defaults_of_a_nested_module_are_verified_through_its_dotted_path() {
    if smt::SolverCommand::find(None).is_err() {
        assert!(std::env::var_os("CI").is_none());
        return;
    }
    let dir = std::env::temp_dir().join(format!("aura_verify_nested_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("geo")).expect("geo");
    std::fs::write(
        dir.join("geo/limits.au"),
        r#"public spec def small(n: int64) -> bool:
    return n < 10

public def clamp(n: int64, top: int64 = 100) -> int64:
    requires small(n)
    ensures result <= top
    return n if n < top else top

public def boom(x: int64 = 1 // 0) -> int64:
    return x
"#,
    )
    .expect("limits.au");
    let main = dir.join("main.au");
    std::fs::write(
        &main,
        r#"import geo.limits

def good() -> int64:
    requires geo.limits.small(3)
    return geo.limits.clamp(3)

def bad() -> int64:
    return geo.limits.clamp(30)

def defaulted() -> int64:
    return geo.limits.boom()

def main():
    print(good())

def first(xs: list[int64]) -> int64:
    requires xs.contains(1)
    return 1
"#,
    )
    .expect("main.au");
    let program = crate::check_path(&main).expect("the nested module checks");
    let module = crate::mir::lower_for_verification(&program);
    let report = verify_module(&program, &module, &Options::default()).expect("verifies");
    let open = open_checks(&report);
    assert!(
        open.iter()
            .any(|item| item.starts_with("8 requires failed")),
        "{open:?}"
    );
    assert!(
        !open.iter().any(|item| item.starts_with("5 ")),
        "the call that keeps the contract proves: {open:?}"
    );
    assert!(
        open.iter().any(|item| item.starts_with("11 ")),
        "the imported default is checked at the call: {open:?}"
    );

    // Ordinary code cannot call the imported `spec def`.
    std::fs::write(
        &main,
        "import geo.limits\n\ndef main():\n    print(geo.limits.small(3))\n",
    )
    .expect("main.au");
    let error = crate::check_path(&main).expect_err("a spec def is not callable from code");
    assert!(
        error.message.contains("`geo.limits.small` is a `spec def`"),
        "{error:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_for_invariant_the_last_iteration_breaks_stays_open() {
    // The check on the edge back to the loop fails, and so does the claim
    // that relied on the invariant after the loop.
    assert_open(
        r#"
def last_of(values: list[int64]) -> int64:
    ensures result >= 0
    mut last = 0
    for value in values:
        invariant last >= 0
        last = value
    return last

def main():
    print(last_of([1, 2]))
"#,
        &["6 loop invariant failed"],
    );
}

#[test]
fn local_function_bodies_have_independent_verification_conditions() {
    let source = r#"
def main() -> None:
    base: int64 = 7
    def pick(value: int64) -> int64:
        if value == 0:
            assert value == 0
            return base
        assert value != 0
        return value
    print(pick(2))
"#;
    if let Some(report) = verify(source) {
        assert!(report.is_proved(), "{report:#?}");
        assert_eq!(report.obligations.len(), 2);
    }
    // A local function is checked where it is called, so the call must
    // reach the branch.
    let bad = source
        .replace("assert value == 0", "assert value != 0")
        .replace("pick(2)", "pick(0)");
    if let Some(report) = verify(&bad) {
        assert!(!report.is_proved(), "the branch violates its assertion");
    }
}

#[test]
fn fresh_sync_reads_do_not_preserve_a_previous_observation() {
    let source = r#"import sync

def observe(counter: sync.AtomicInt, guard: sync.Mutex[int64]):
    first = counter.load()
    second = counter.load()
    assert first == second
    with value = guard.lock():
        value = 17
    with next_value = guard.lock():
        assert next_value == 17

def observe_map(cache: sync.Map[int64, int64]):
    first = cache.get(1)
    second = cache.get(1)
    assert first == second

def main():
    pass
"#;
    let Some(report) = verify(source) else { return };
    for line in [6, 10, 15] {
        assert!(
            report
                .obligations
                .iter()
                .any(|check| check.span.line == line
                    && check.kind.name() == "assert"
                    && check.status != Status::Proved),
            "shared read at line {line} must stay unproved: {report:#?}",
        );
    }
}

#[test]
fn trait_weakened_requires_does_not_leak_into_impl_body() {
    let source = r#"
trait Reader:
    def pick(self, x: int64, xs: list[int64]) -> int64:
        requires x > 0
        requires len(xs) > x

class Boxed:
    pass

impl Reader for Boxed:
    def pick(self, x: int64, xs: list[int64]) -> int64:
        requires x >= -10
        requires len(xs) > 0
        ensures x > 0
        return xs[x]

def main():
    pass
"#;
    let Some(report) = verify(source) else { return };
    assert!(
        report.obligations.iter().any(|check| {
            check.kind == ObligationKind::IndexInRange
                && matches!(check.status, Status::Failed { .. })
        }),
        "impl body bounds check must fail under weakened requires: {report:#?}",
    );
    assert!(
        report.obligations.iter().any(|check| {
            check.kind == ObligationKind::Ensures && matches!(check.status, Status::Failed { .. })
        }),
        "impl body ensures must fail under weakened requires: {report:#?}",
    );
    let program = crate::check_source(source).expect("checks");
    let (_, removed) = crate::mir::lower_with_proved_checks(&program, false, |module| {
        let options = Options {
            prove_sites: true,
            ..Options::default()
        };
        verify_module(&program, module, &options).map(|report| report.proved_sites)
    })
    .expect("verifies");
    assert_eq!(
        removed.bounds, 0,
        "unproved bounds check must not be removed"
    );
    assert_eq!(
        removed.assertions, 0,
        "unproved ensures check must not be removed"
    );

    // Weakening all the way to `requires true` must keep the trait's
    // `requires` out of the body's assumptions.
    let trivial_requires = r#"
trait Reader:
    def pick(self, x: int64, xs: list[int64]) -> int64:
        requires x >= 0 and x < len(xs)

class Boxed:
    pass

impl Reader for Boxed:
    def pick(self, x: int64, xs: list[int64]) -> int64:
        requires true
        return xs[x]

def main():
    pass
"#;
    let Some(report) = verify(trivial_requires) else {
        return;
    };
    assert!(
        report.obligations.iter().any(|check| {
            check.kind == ObligationKind::IndexInRange
                && matches!(check.status, Status::Failed { .. })
        }),
        "impl body with `requires true` must not inherit trait requires: {report:#?}",
    );

    // Strengthening `requires` in an impl must still fail the weakening obligation.
    let strengthened = r#"
trait Reader:
    def pick(self, x: int64) -> int64:
        requires x >= 0

class Boxed:
    pass

impl Reader for Boxed:
    def pick(self, x: int64) -> int64:
        requires x > 10
        return x

def main():
    pass
"#;
    let Some(report) = verify(strengthened) else {
        return;
    };
    assert!(
        report.obligations.iter().any(|check| {
            check.kind == ObligationKind::Requires && matches!(check.status, Status::Failed { .. })
        }),
        "strengthened impl requires must fail weakening check: {report:#?}",
    );
}

#[test]
fn loan_aliasing_and_framing_subcases() {
    let cases: [(&str, usize, &str); 9] = [
        (
            "whole-place view mut clear",
            0,
            r#"
def f(xs: mut list[int64]) -> int64:
    requires len(xs) > 0
    view mut v = xs
    v.clear()
    return xs[0]

def main():
    pass
"#,
        ),
        (
            "mut call on list element",
            // Only the two `idx[0]` accesses may be proved (`len(idx) > 0`); `ys[idx[0]]` must remain checked.
            2,
            r#"
def set_neg(x: mut int64):
    x = -1

def f(idx: mut list[int64], ys: list[int64]) -> int64:
    requires len(idx) > 0 and len(ys) > 0 and idx[0] == 0
    set_neg(idx[0])
    return ys[idx[0]]

def main():
    pass
"#,
        ),
        (
            "element view append then WriteLoan reset then pop",
            // Only `grid[0]` may be proved (`len(grid) > 0`); `v.pop()` must remain open.
            1,
            r#"
def f(grid: mut list[list[int64]]) -> int64:
    requires len(grid) > 0
    view mut v = grid[0]
    v.append(1)
    v = []
    return v.pop()

def main():
    pass
"#,
        ),
        (
            "element view append then WriteLoan reset then is_empty",
            1,
            r#"
def f(grid: mut list[list[int64]]):
    requires len(grid) > 0
    view mut v = grid[0]
    v.append(1)
    v = []
    assert not v.is_empty()

def main():
    pass
"#,
        ),
        (
            "closure capturing live view mut",
            0,
            r#"
def f(xs: mut list[int64]) -> int64:
    requires len(xs) > 0
    view mut v = xs
    mut clear_it: def(int64) -> None = lambda [mut v] _: v.clear()
    clear_it(0)
    _ = len(v)
    return xs[0]

def main():
    pass
"#,
        ),
        (
            "closure capturing returned view mut",
            0,
            r#"
def pick(xs: mut list[int64]) -> view mut list[int64] from xs:
    return view mut xs

def f(xs: mut list[int64]) -> int64:
    requires len(xs) > 0
    view mut v = pick(xs)
    mut clear_it: def(int64) -> None = lambda [mut v] _: v.clear()
    clear_it(0)
    return xs[0]

def main():
    pass
"#,
        ),
        (
            "merged loan WriteLoan via or-pattern",
            0,
            r#"
enum Two:
    A(int64 | str)
    B(int64 | str)

def f(xs: list[int64]) -> int64:
    requires len(xs) > 0
    mut t = Two.A(0)
    match mut t:
        case Two.A(int64 as v) | Two.B(int64 as v):
            v = -10
        case _:
            pass
    match t:
        case Two.A(int64 as idx):
            return xs[idx]
        case _:
            return 0

def main():
    pass
"#,
        ),
        (
            "loop multi-origin loan",
            0,
            r#"
def f(flag: bool, xs: mut list[int64], ys: mut list[int64]) -> int64:
    requires len(xs) > 0 and len(ys) > 0
    mut i = 0
    while i < 2:
        if flag:
            view mut v = xs
            v = []
        else:
            view mut v = ys
            v = []
        i = i + 1
    return xs[0] + ys[0]

def main():
    pass
"#,
        ),
        (
            "callee frame multi-origin loan",
            0,
            r#"
def maybe_clear(flag: bool, xs: mut list[int64], ys: mut list[int64]):
    if flag:
        view mut v = xs
        v = []
    else:
        view mut v = ys
        v = []

def caller(flag: bool, xs: mut list[int64], ys: mut list[int64]) -> int64:
    requires len(xs) > 0 and len(ys) > 0
    maybe_clear(flag, xs, ys)
    return xs[0] + ys[0]

def main():
    pass
"#,
        ),
    ];
    for (label, max_removed_bounds, source) in cases {
        let Some(report) = verify(source) else {
            return;
        };
        assert!(!report.is_proved(), "{label} must not prove: {report:#?}");
        let program = crate::check_source(source).expect("checks");
        let (_, removed) = crate::mir::lower_with_proved_checks(&program, false, |module| {
            let options = Options {
                prove_sites: true,
                ..Options::default()
            };
            verify_module(&program, module, &options).map(|report| report.proved_sites)
        })
        .expect("verifies");
        assert!(
            removed.bounds <= max_removed_bounds,
            "{label} removed too many bounds checks: {removed:?} (max {max_removed_bounds})"
        );
    }
}

#[test]
fn float32_literal_comparison_and_arithmetic_match_verifier_and_runtime() {
    let source = r#"
def check_all(xs: list[int64]) -> int64:
    requires len(xs) > 0
    x: float32 = 0.1
    assert x <= 0.1
    assert 0.1 <= x <= 0.1
    y: float32 = -0.1
    assert y + 0.1 == 0.0
    assert y >= -0.1
    if x > 0.1:
        return xs[999]
    return xs[0]

def main():
    print(check_all([42]))
"#;
    let Some(report) = verify(source) else {
        return;
    };
    assert!(
        report.is_proved(),
        "verifier should prove float32 literal checks: {report:#?}"
    );
    let output = crate::run_source(source).expect("runtime must agree with verifier on float32");
    assert_eq!(output.stdout.trim(), "42");
}

#[test]
fn loop_counter_monotonicity_rejects_preloop_and_captured_mutations() {
    let cases: [(&str, &str); 4] = [
        (
            "pre-loop negative step variable assigned after use",
            r#"
def f(n: int64, xs: list[int64]) -> int64:
    requires len(xs) > 0
    mut i = 0
    mut k = -100
    while i < n:
        i = i + k
        k = 1
    assert i >= 0
    return xs[0]

def main():
    pass
"#,
        ),
        (
            "pre-loop negative temp variable assigned after use",
            r#"
def f(n: int64) -> int64:
    mut i = 0
    mut t = -999
    while i < n:
        i = t + 1
        t = i
    assert i >= 0
    return i

def main():
    pass
"#,
        ),
        (
            "conditionally assigned step variable",
            r#"
def f(n: int64, flag: bool) -> int64:
    mut i = 0
    mut k = -100
    while i < n:
        if flag:
            k = 1
        i = i + k
    assert i >= 0
    return i

def main():
    pass
"#,
        ),
        (
            "closure-mutated loop counter",
            r#"
def set_neg(x: mut int64):
    x = -100

def f(n: int64, xs: list[int64]) -> int64:
    requires n >= 0 and len(xs) == n
    mut i = 0
    mut total = 0
    while i < n:
        assert i >= 0
        total = xs[i]
        mut corrupt: def(int64) -> None = lambda [mut i] _: set_neg(i)
        corrupt(0)
        i = i + 1
    return total

def main():
    pass
"#,
        ),
    ];
    let mut falsely_proved = Vec::new();
    for (label, source) in cases {
        let Some(report) = verify(source) else {
            return;
        };
        let assert_open = report
            .obligations
            .iter()
            .any(|ob| ob.kind == ObligationKind::Assert && !matches!(ob.status, Status::Proved));
        if !assert_open {
            falsely_proved.push(label);
        }
    }
    assert!(
        falsely_proved.is_empty(),
        "loop counter monotonicity falsely proved: {falsely_proved:?}"
    );
}

#[test]
fn recover_and_task_start_do_not_assume_trapping_callee_ensures() {
    let recover_source = r#"
import control

def guard(x: int64) -> int64:
    ensures x > 0
    assert x > 0
    return x

def caller_assert(x: int64) -> int64:
    _ = control.recover(guard, x)
    assert x > 0
    return x

def caller_index(x: int64, xs: list[int64]) -> int64:
    requires len(xs) > 0 and x < len(xs)
    _ = control.recover(guard, x)
    return xs[x]

def main():
    pass
"#;
    let Some(report) = verify(recover_source) else {
        return;
    };
    assert!(
        report.obligations.iter().any(|ob| {
            ob.function == "caller_assert"
                && ob.kind == ObligationKind::Assert
                && matches!(ob.status, Status::Failed { .. })
        }),
        "assert after control.recover must fail: {report:#?}"
    );
    assert!(
        report.obligations.iter().any(|ob| {
            ob.function == "caller_index"
                && ob.kind == ObligationKind::IndexInRange
                && matches!(ob.status, Status::Failed { .. })
        }),
        "bounds check after control.recover must fail: {report:#?}"
    );
    let program = crate::check_source(recover_source).expect("checks");
    let (_, removed) = crate::mir::lower_with_proved_checks(&program, false, |module| {
        let options = Options {
            prove_sites: true,
            ..Options::default()
        };
        verify_module(&program, module, &options).map(|report| report.proved_sites)
    })
    .expect("verifies");
    assert_eq!(
        removed.bounds, 0,
        "bounds check after control.recover must not be removed"
    );

    let task_source = r#"
def guard(x: int64) -> int64:
    ensures x > 0
    assert x > 0
    return x

def before_ready_assert(x: int64) -> int64:
    with group = TaskGroup():
        _ = group.start(guard, x)
        assert x > 0
    return x

def before_ready_index(x: int64, xs: list[int64]) -> int64:
    requires len(xs) > 0 and x < len(xs)
    with group = TaskGroup():
        _ = group.start(guard, x)
        return xs[x]
    return 0

def on_failure(x: int64) -> int64:
    with group = TaskGroup():
        task = group.start(guard, x)
        match task.result():
            case TaskResult.Ready(v):
                assert x > 0
                return v
            case _:
                assert x > 0
                return 0
    return 0

def main():
    pass
"#;
    let Some(report) = verify(task_source) else {
        return;
    };
    assert!(
        report.obligations.iter().any(|ob| {
            ob.function == "before_ready_assert"
                && ob.kind == ObligationKind::Assert
                && matches!(ob.status, Status::Failed { .. })
        }),
        "assert before TaskResult.Ready must fail: {report:#?}"
    );
    assert!(
        report.obligations.iter().any(|ob| {
            ob.function == "before_ready_index"
                && ob.kind == ObligationKind::IndexInRange
                && matches!(ob.status, Status::Failed { .. })
        }),
        "bounds check before TaskResult.Ready must fail: {report:#?}"
    );
    assert!(
        report.obligations.iter().any(|ob| {
            ob.function == "on_failure"
                && ob.kind == ObligationKind::Assert
                && matches!(ob.status, Status::Failed { .. })
        }),
        "assert in non-Ready arm must fail: {report:#?}"
    );
    assert!(
        report.obligations.iter().any(|ob| {
            ob.function == "on_failure"
                && ob.kind == ObligationKind::Assert
                && matches!(ob.status, Status::Proved)
        }),
        "assert in Ready arm should still prove: {report:#?}"
    );
}

#[test]
fn contracted_callable_keyword_arguments_bind_by_name() {
    let source = r#"
type PickFirst = def(a: int64, b: int64) -> int64:
    requires b > 0
    ensures result == a

def bad_index(f: PickFirst, xs: list[int64]) -> int64:
    requires len(xs) > 1
    idx = f(b=1, a=-10)
    return xs[idx]

def bad_requires(f: PickFirst) -> int64:
    return f(b=-1, a=10)

def main():
    pass
"#;
    let Some(report) = verify(source) else {
        return;
    };
    assert!(
        report.obligations.iter().any(|ob| {
            ob.function == "bad_index"
                && ob.kind == ObligationKind::IndexInRange
                && matches!(ob.status, Status::Failed { .. })
        }),
        "reordered kwargs must bind `a = -10` so `xs[idx]` fails: {report:#?}"
    );
    assert!(
        report.obligations.iter().any(|ob| {
            ob.function == "bad_requires"
                && ob.kind == ObligationKind::Requires
                && matches!(ob.status, Status::Failed { .. })
        }),
        "reordered kwargs must bind `b = -1` so `requires b > 0` fails: {report:#?}"
    );
    let program = crate::check_source(source).expect("checks");
    let (_, removed) = crate::mir::lower_with_proved_checks(&program, false, |module| {
        let options = Options {
            prove_sites: true,
            ..Options::default()
        };
        verify_module(&program, module, &options).map(|report| report.proved_sites)
    })
    .expect("verifies");
    assert_eq!(
        removed.bounds, 0,
        "unproved bounds check after reordered kwargs must not be removed"
    );
}

#[test]
fn callable_alias_contracts_enforce_erased_open_writeloan_toplevel_and_imports() {
    // 1. Failed callable refinement must mark `erased_open` so `--remove-proved-checks`
    //    does not remove bounds checks inside the callee assuming the alias contract.
    let bad_call = r#"
type PosFn = def(x: int64) -> int64:
    ensures result >= 0 and result < 10

def bad(x: int64) -> int64:
    return -10

def read(f: PosFn, xs: list[int64]) -> int64:
    requires len(xs) >= 10
    idx = f(0)
    return xs[idx]

def main():
    print(read(bad, [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]))
"#;
    let program = crate::check_source(bad_call).expect("checks");
    let (_, removed) = crate::mir::lower_with_proved_checks(&program, false, |module| {
        let options = Options {
            prove_sites: true,
            ..Options::default()
        };
        verify_module(&program, module, &options).map(|report| report.proved_sites)
    })
    .expect("verifies");
    assert_eq!(
        removed.bounds, 0,
        "failed callable refinement must block bounds check removal: {removed:?}"
    );

    // 2. Writing a non-conforming function to a contracted field through `view mut` (`WriteLoan`)
    //    must fail verification and block check removal.
    let write_loan = r#"
type PosFn = def(x: int64) -> int64:
    ensures result >= 0 and result < 10

def good(x: int64) -> int64:
    ensures result == 0
    return 0

def bad(x: int64) -> int64:
    return -10

class Holder:
    cb: PosFn

def use_holder(h: mut Holder, xs: list[int64]) -> int64:
    requires len(xs) >= 10
    view mut slot = h.cb
    slot = bad
    idx = h.cb(0)
    return xs[idx]

def main():
    mut h = Holder(cb=good)
    print(use_holder(h, [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]))
"#;
    let Some(report) = verify(write_loan) else {
        return;
    };
    assert!(
        !report.is_proved(),
        "WriteLoan storing non-conforming callable must fail verification: {report:#?}"
    );
    let program = crate::check_source(write_loan).expect("checks");
    let (_, removed) = crate::mir::lower_with_proved_checks(&program, false, |module| {
        let options = Options {
            prove_sites: true,
            ..Options::default()
        };
        verify_module(&program, module, &options).map(|report| report.proved_sites)
    })
    .expect("verifies");
    assert_eq!(
        removed.bounds, 0,
        "WriteLoan callable failure must block bounds check removal: {removed:?}"
    );

    // 3. Top-level code passing a non-conforming function must be verified and block removal.
    let top_level = r#"
type PosFn = def(x: int64) -> int64:
    ensures result >= 0 and result < 10

def bad(x: int64) -> int64:
    return -10

def read(f: PosFn, xs: list[int64]) -> int64:
    requires len(xs) >= 10
    idx = f(0)
    return xs[idx]

print(read(bad, [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]))
"#;
    let Some(report) = verify(top_level) else {
        return;
    };
    assert!(
        !report.is_proved(),
        "top-level non-conforming callable call must fail verification: {report:#?}"
    );
    let program = crate::check_source(top_level).expect("checks");
    let (_, removed) = crate::mir::lower_with_proved_checks(&program, false, |module| {
        let options = Options {
            prove_sites: true,
            ..Options::default()
        };
        verify_module(&program, module, &options).map(|report| report.proved_sites)
    })
    .expect("verifies");
    assert_eq!(
        removed.bounds, 0,
        "top-level callable failure must block bounds check removal: {removed:?}"
    );

    // 4. Cross-module imported function supplying a non-conforming callable must block removal.
    let dir = script_dir("callable-cross-module");
    std::fs::create_dir_all(dir.join("src")).expect("src");
    std::fs::write(
        dir.join("Aura.toml"),
        "[package]\nname = \"cbmod\"\nversion = \"0.1.0\"\nedition = \"2026\"\n",
    )
    .expect("manifest");
    std::fs::write(
        dir.join("src/helper.au"),
        r#"public type PosFn = def(x: int64) -> int64:
    ensures result >= 0 and result < 10

def bad(x: int64) -> int64:
    return -10

public def supply() -> PosFn:
    return bad
"#,
    )
    .expect("helper.au");
    let main = dir.join("src/main.au");
    std::fs::write(
        &main,
        r#"from helper import PosFn, supply

def read(f: PosFn, xs: list[int64]) -> int64:
    requires len(xs) >= 10
    idx = f(0)
    return xs[idx]

def main():
    print(read(supply(), [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]))
"#,
    )
    .expect("main.au");
    let program = crate::check_path(&main).expect("cross-module checks");
    let (_, removed) = crate::mir::lower_with_proved_checks(&program, false, |module| {
        let options = Options {
            prove_sites: true,
            ..Options::default()
        };
        verify_module(&program, module, &options).map(|report| report.proved_sites)
    })
    .expect("verifies");
    assert_eq!(
        removed.bounds, 0,
        "unverified imported callable supplier must block bounds check removal: {removed:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn class_invariants_and_function_escapes_are_enforced() {
    // 1. Escaping function whose parameter has a class invariant (and no `requires`)
    //    called indirectly on a broken object.
    let indirect_inv = r#"
class Pos:
    n: int64
    invariant self.n >= 0 and self.n < 10

def read_at(p: Pos) -> int64:
    xs = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]
    return xs[p.n]

def invoke(f: def(Pos) -> int64) -> int64:
    mut p = Pos(n=0)
    p.n = -10
    return f(p)

def main():
    print(invoke(read_at))
"#;
    let Some(report) = verify(indirect_inv) else {
        return;
    };
    assert!(
        !report.is_proved(),
        "indirect call to function assuming parameter class invariant must not prove: {report:#?}"
    );
    let program = crate::check_source(indirect_inv).expect("checks");
    let (_, removed) = crate::mir::lower_with_proved_checks(&program, false, |module| {
        let options = Options {
            prove_sites: true,
            ..Options::default()
        };
        verify_module(&program, module, &options).map(|report| report.proved_sites)
    })
    .expect("verifies");
    assert_eq!(
        removed.bounds, 0,
        "indirect class-invariant escape must block bounds check removal: {removed:?}"
    );

    // 2. Function with `requires` escaping inside an uncontracted struct field (via field assignment).
    let field_escape = r#"
def needs_pos(x: int64) -> int64:
    requires x > 0
    return x

def nop(x: int64) -> int64:
    return x

class Boxed:
    cb: def(int64) -> int64

def run_box(b: Boxed) -> int64:
    return b.cb(-5)

def main():
    mut b = Boxed(cb=nop)
    b.cb = needs_pos
    print(run_box(b))
"#;
    let Some(report) = verify(field_escape) else {
        return;
    };
    assert!(
        !report.is_proved(),
        "`requires` function escaping in struct field must not prove: {report:#?}"
    );

    // 3. Top-level code mutating a class field to break its invariant before calling a function.
    let top_level_inv = r#"
class Pos:
    n: int64
    invariant self.n >= 0 and self.n < 10

def read_at(p: Pos, xs: list[int64]) -> int64:
    requires len(xs) >= 10
    return xs[p.n]

mut p = Pos(n=0)
p.n = -10
print(read_at(p, [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]))
"#;
    let Some(report) = verify(top_level_inv) else {
        return;
    };
    assert!(
        !report.is_proved(),
        "top-level broken class invariant must not prove: {report:#?}"
    );
    let program = crate::check_source(top_level_inv).expect("checks");
    let (_, removed) = crate::mir::lower_with_proved_checks(&program, false, |module| {
        let options = Options {
            prove_sites: true,
            ..Options::default()
        };
        verify_module(&program, module, &options).map(|report| report.proved_sites)
    })
    .expect("verifies");
    assert_eq!(
        removed.bounds, 0,
        "top-level broken invariant must block bounds check removal: {removed:?}"
    );

    // 4. `with` block cleanup (`PopCleanup`) must check `__exit__` contracts/invariants
    //    and havoc captured locals.
    let cleanup_contract = r#"
class Guard:
    n: int64
    invariant self.n >= 0

    def __enter__(mut self) -> None:
        pass

    def __exit__(mut self) -> None:
        requires self.n > 0
        pass

def f():
    with g = Guard(n=0):
        pass

def main():
    f()
"#;
    let Some(report) = verify(cleanup_contract) else {
        return;
    };
    assert!(
        !report.is_proved(),
        "`PopCleanup` must prove `__exit__` requires: {report:#?}"
    );
}

#[test]
fn narrow_integer_widths_are_preserved_in_specs_minmax_and_writeloan() {
    let cases: [(&str, &str); 5] = [
        (
            "negated literal + int8 in callee requires",
            r#"
def callee(x: int8) -> int8:
    requires (-1) + x <= 127
    return x

def caller(x: int8) -> int8:
    return callee(x)

def main():
    pass
"#,
        ),
        (
            "grouped literal + int8 in callee requires",
            r#"
def callee(x: int8) -> int8:
    requires (1) + x >= -128
    return x

def caller(x: int8) -> int8:
    return callee(x)

def main():
    pass
"#,
        ),
        (
            "min(0, x) - 1 via spec def returning int8",
            r#"
spec def clamp_zero(x: int8) -> int8:
    return min(x, 0)

def callee(x: int8) -> int8:
    requires clamp_zero(x) - 1 <= 127
    return x

def caller(x: int8) -> int8:
    return callee(x)

def main():
    pass
"#,
        ),
        (
            "conditional (0 if flag else x) - 1 with int8 in callee requires",
            r#"
def callee(flag: bool, x: int8) -> int8:
    requires (0 if flag else x) - 1 <= 127
    return x

def caller(flag: bool, x: int8) -> int8:
    return callee(flag, x)

def main():
    pass
"#,
        ),
        (
            "WriteLoan literal addition overflowing int8",
            r#"
def f() -> int8:
    mut x: int8 = 0
    view mut v = x
    v = 100 + 100
    return x

def main():
    pass
"#,
        ),
    ];
    for (label, source) in cases {
        let Some(report) = verify(source) else {
            return;
        };
        let open = report.obligations.iter().any(|ob| {
            (ob.function == "caller" || ob.function == "f") && !matches!(ob.status, Status::Proved)
        });
        assert!(
            open,
            "narrow integer width overflow `{label}` must stay open: {report:#?}"
        );
    }
}

#[test]
fn spec_def_cutoff_inside_assumed_quantifier_does_not_prove_false_ensures() {
    let cases: [(&str, &str); 3] = [
        (
            "recursive spec def past depth limit in assumed quantifier",
            r#"
spec def id_rec(n: int64) -> int64:
    return 0 if n <= 0 else 1 + id_rec(n - 1)

def f(xs: list[int64]) -> int64:
    requires all([id_rec(i) == i for i in range(9, 11)])
    ensures result == 999
    _ = xs[999]
    return 0

def main():
    pass
"#,
        ),
        (
            "cyclic spec def in assumed quantifier",
            r#"
spec def loop_rec(n: int64) -> int64:
    return loop_rec(n)

def f(xs: list[int64]) -> int64:
    requires all([loop_rec(i) == i for i in range(9, 11)])
    ensures result == 999
    _ = xs[999]
    return 0

def main():
    pass
"#,
        ),
        (
            "tuple-returning recursive spec def in assumed quantifier",
            r#"
spec def pair_rec(n: int64) -> (int64, int64):
    return (0, 0) if n <= 0 else (1 + pair_rec(n - 1)[0], 0)

def f(xs: list[int64]) -> int64:
    requires all([pair_rec(i)[0] == i for i in range(9, 11)])
    ensures result == 999
    _ = xs[999]
    return 0

def main():
    pass
"#,
        ),
    ];
    for (label, source) in cases {
        let Some(report) = verify(source) else {
            return;
        };
        let ensures_open = report.obligations.iter().any(|ob| {
            ob.function == "f"
                && ob.kind == ObligationKind::Ensures
                && !matches!(ob.status, Status::Proved)
        });
        assert!(
            ensures_open,
            "`{label}` must not prove `ensures result == 999`: {report:#?}"
        );
        let index_open = report.obligations.iter().any(|ob| {
            ob.function == "f"
                && ob.kind == ObligationKind::IndexInRange
                && !matches!(ob.status, Status::Proved)
        });
        assert!(
            index_open,
            "`{label}` must not prove `xs[999]`: {report:#?}"
        );
        assert!(
            report.obligations.iter().all(|ob| {
                ob.function != "f"
                    || ob.kind != ObligationKind::Satisfiable
                    || matches!(ob.status, Status::Proved)
            }),
            "`{label}` must not turn a satisfiable `requires` into UNSAT: {report:#?}"
        );
    }

    assert_proved(
        r#"
spec def id_rec(n: int64) -> int64:
    return 0 if n <= 0 else 1 + id_rec(n - 1)

def f(x: int64) -> int64:
    requires all([id_rec(i) == i for i in range(0, 5)])
    requires 0 <= x and x < 5
    ensures result == x
    return x

def main():
    pass
"#,
    );
}

#[test]
fn inherited_default_methods_of_imported_traits_are_verified_for_local_impls() {
    if smt::SolverCommand::find(None).is_err() {
        assert!(std::env::var_os("CI").is_none());
        return;
    }
    let dir = std::env::temp_dir().join(format!(
        "aura_verify_imported_trait_default_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    std::fs::write(
        dir.join("base.au"),
        r#"public spec def nonneg(v: int64) -> bool:
    return v >= 0

public trait T:
    def helper(self) -> int64

    def f(self) -> int64:
        ensures nonneg(result)
        return self.helper()
"#,
    )
    .expect("base.au");

    let main_bad = dir.join("main.au");
    std::fs::write(
        &main_bad,
        r#"import base

class Bad:
    x: int64

impl base.T for Bad:
    def helper(self) -> int64:
        return -1

def call_dyn(t: dyn base.T) -> int64:
    ensures result >= 0
    return t.f()

def main():
    b = Bad(x=0)
    print(call_dyn(b))
"#,
    )
    .expect("main.au bad");
    let program = crate::check_path(&main_bad).expect("bad program checks");
    let module = crate::mir::lower_for_verification(&program);
    let report = verify_module(&program, &module, &Options::default()).expect("verifies");
    let failed_default = report.obligations.iter().any(|ob| {
        ob.kind == ObligationKind::Ensures
            && ob.function.contains("Bad.f")
            && matches!(ob.status, Status::Failed { .. })
    });
    assert!(
        failed_default,
        "inherited default method `base.T for Bad.f` must fail verification: {report:#?}"
    );

    std::fs::write(
        &main_bad,
        r#"import base

class Good:
    x: int64

impl base.T for Good:
    def helper(self) -> int64:
        ensures result >= 0
        return 0

def main():
    g = Good(x=0)
    print(g.f())
"#,
    )
    .expect("main.au good");
    let program = crate::check_path(&main_bad).expect("good program checks");
    let module = crate::mir::lower_for_verification(&program);
    let report = verify_module(&program, &module, &Options::default()).expect("verifies");
    assert!(
        report.is_proved(),
        "valid inherited default method should prove cleanly: {report:#?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn trapping_swap_and_opaque_collection_or_arithmetic_ops_emit_obligations() {
    let cases: [(&str, &str); 17] = [
        (
            "ListOp::Swap out of bounds",
            r#"
def f(xs: mut list[int64]) -> None:
    xs.swap(999, 999)

def main():
    pass
"#,
        ),
        (
            "dict[bool, int64] index on opaque dict",
            r#"
def f(d: dict[bool, int64]) -> int64:
    return d[true]

def main():
    pass
"#,
        ),
        (
            "set[bool] remove on opaque set",
            r#"
def f(s: mut set[bool]) -> None:
    s.remove(true)

def main():
    pass
"#,
        ),
        (
            "deeply nested list index on Val::Opaque",
            r#"
class D:
    xs: list[int64]
class C:
    d: D
class B:
    c: C
class A:
    b: B

def f(a: A) -> int64:
    return a.b.c.d.xs[999]

def main():
    pass
"#,
        ),
        (
            "deeply nested list pop on Val::Opaque",
            r#"
class D:
    xs: list[int64]
class C:
    d: D
class B:
    c: C
class A:
    b: B

def f(a: mut A) -> int64:
    return a.b.c.d.xs.pop()

def main():
    pass
"#,
        ),
        (
            "deeply nested BeginElementLoan on Val::Opaque",
            r#"
class D:
    xs: list[int64]
class C:
    d: D
class B:
    c: C
class A:
    b: B

def f(a: A) -> bool:
    view v = a.b.c.d.xs[999]
    return v == 0

def main():
    pass
"#,
        ),
        (
            "ReborrowElement on Val::Opaque list",
            r#"
class D:
    xs: list[int64]
class C:
    d: D
class B:
    c: C
class A:
    b: B

def f(a: A) -> bool:
    view xs_ref = a.b.c.d.xs
    view v = xs_ref[999]
    return v == 0

def main():
    pass
"#,
        ),
        (
            "BeginElementLoan on modeled dict missing key",
            r#"
def f(d: dict[int64, int64]) -> bool:
    view v = d[999]
    return v == 0

def main():
    pass
"#,
        ),
        (
            "ListOp::Remove",
            r#"
def f(xs: mut list[int64]) -> None:
    xs.remove(999)

def main():
    pass
"#,
        ),
        (
            "ListOp::Set out of bounds",
            r#"
def f(xs: mut list[int64]) -> int64:
    return xs.set(999, 1)

def main():
    pass
"#,
        ),
        (
            "ListOp::Slice out of bounds",
            r#"
def f(xs: list[int64]) -> list[int64]:
    return xs[0:999]

def main():
    pass
"#,
        ),
        (
            "StrOp::Slice out of bounds",
            r#"
def f(s: str) -> str:
    return s[0:999]

def main():
    pass
"#,
        ),
        (
            "Array division by zero",
            r#"
def f(arr: Array[float64]) -> Array[float64]:
    return arr / 0.0

def main():
    pass
"#,
        ),
        (
            "Array reshape unmodeled precondition",
            r#"
def f(arr: Array[float64]) -> Array[float64]:
    return arr.reshape([999])

def main():
    pass
"#,
        ),
        (
            "a negative wait",
            r#"
def f(n: int64):
    sleep(Duration.ms(n))

def main():
    pass
"#,
        ),
        (
            "deeply nested integer overflow on Val::Opaque",
            r#"
class D:
    x: int64
class C:
    d: D
class B:
    c: C
class A:
    b: B

def f(a: A) -> int64:
    return a.b.c.d.x + 1

def main():
    pass
"#,
        ),
        (
            "deeply nested integer unary neg and int-to-float cast on Val::Opaque",
            r#"
class D:
    x: int64
class C:
    d: D
class B:
    c: C
class A:
    b: B

def f(a: A) -> float32:
    y = -a.b.c.d.x
    return y as float32

def main():
    pass
"#,
        ),
    ];
    for (label, source) in cases {
        let Some(report) = verify(source) else {
            return;
        };
        assert!(
            !report.is_proved(),
            "`{label}` must emit an open obligation and not report proved: {report:#?}"
        );
    }

    assert_proved(
        r#"
def safe_swap(xs: mut list[int64]) -> None:
    requires len(xs) >= 2
    xs.swap(0, 1)

def safe_dict_loan(d: dict[int64, int64], k: int64) -> bool:
    requires k in d
    view v = d[k]
    return v == 0

def safe_array_mean(a: Array[float64]) -> float64:
    requires len(a) > 0
    return a.mean()

def safe_duration() -> Duration:
    return Duration.ms(10)

def main():
    pass
"#,
    );
}

#[test]
fn extern_contracts_keyed_by_qualified_declaration_not_c_symbol() {
    if smt::SolverCommand::find(None).is_err() {
        assert!(std::env::var_os("CI").is_none());
        return;
    }
    let dir = std::env::temp_dir().join(format!(
        "aura_verify_extern_symbol_collision_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).expect("src");
    std::fs::write(
        dir.join("Aura.toml"),
        "[package]\nname = \"extsym\"\nversion = \"0.1.0\"\nedition = \"2026\"\nallow_ffi = true\n",
    )
    .expect("manifest");
    std::fs::write(
        dir.join("src/checked_mod.au"),
        r#"public extern "C" def probe() -> int64 symbol "c_shared_probe":
    ensures result == 0
"#,
    )
    .expect("checked_mod.au");
    std::fs::write(
        dir.join("src/raw_mod.au"),
        r#"public extern "C" def probe() -> int64 symbol "c_shared_probe"
"#,
    )
    .expect("raw_mod.au");

    let main = dir.join("src/main.au");
    std::fs::write(
        &main,
        r#"import checked_mod
import raw_mod

extern "C" def checked_local() -> int64 symbol "c_local_probe":
    ensures result == 0

extern "C" def raw_local() -> int64 symbol "c_local_probe"

def use_raw_local(xs: list[int64]) -> int64:
    requires len(xs) > 0
    ensures result == 123
    idx = raw_local()
    return xs[idx]

def use_checked_local(xs: list[int64]) -> int64:
    requires len(xs) > 0
    idx = checked_local()
    return xs[idx]

def use_raw_imported(xs: list[int64]) -> int64:
    requires len(xs) > 0
    idx = raw_mod.probe()
    return xs[idx]

def use_checked_imported(xs: list[int64]) -> int64:
    requires len(xs) > 0
    idx = checked_mod.probe()
    return xs[idx]

def main():
    pass
"#,
    )
    .expect("main.au");

    let program = crate::check_path(&main).expect("program checks");
    let verified = crate::mir::lower_for_verification(&program);
    let report = verify_module(
        &program,
        &verified,
        &Options {
            prove_sites: true,
            ..Options::default()
        },
    )
    .expect("verifies");

    let raw_local_index_open = report.obligations.iter().any(|ob| {
        ob.function == "use_raw_local"
            && ob.kind == ObligationKind::IndexInRange
            && !matches!(ob.status, Status::Proved)
    });
    assert!(
        raw_local_index_open,
        "uncontracted `raw_local` must not inherit `checked_local` ensures: {report:#?}"
    );
    let raw_local_ensures_open = report.obligations.iter().any(|ob| {
        ob.function == "use_raw_local"
            && ob.kind == ObligationKind::Ensures
            && !matches!(ob.status, Status::Proved)
    });
    assert!(
        raw_local_ensures_open,
        "uncontracted `raw_local` must not prove ensures: {report:#?}"
    );
    let raw_imported_index_open = report.obligations.iter().any(|ob| {
        ob.function == "use_raw_imported"
            && ob.kind == ObligationKind::IndexInRange
            && !matches!(ob.status, Status::Proved)
    });
    assert!(
        raw_imported_index_open,
        "uncontracted `raw_mod.probe` must not inherit `checked_mod.probe` ensures: {report:#?}"
    );
    assert!(
        report
            .obligations
            .iter()
            .filter(|ob| ob.function == "use_checked_local" || ob.function == "use_checked_imported")
            .all(|ob| ob.status == Status::Proved),
        "contracted extern calls must still prove: {report:#?}"
    );
    assert!(
        !module_step_sites(&verified, &report)
            .iter()
            .any(|(f, _, _)| f == "use_raw_local" || f == "use_raw_imported"),
        "uncontracted extern callers must not record proved sites: {:?}",
        report.proved_sites
    );
    let (lowered, _) = crate::mir::lower_with_proved_checks(&program, false, |module| {
        verify_module(
            &program,
            module,
            &Options {
                prove_sites: true,
                ..Options::default()
            },
        )
        .map(|report| report.proved_sites)
    })
    .expect("lowers with proved checks");
    let unchecked = unchecked_accesses(&lowered);
    assert_eq!(unchecked.get("use_raw_local"), Some(&0));
    assert_eq!(unchecked.get("use_raw_imported"), Some(&0));
    assert_eq!(unchecked.get("use_checked_local"), Some(&1));
    assert_eq!(unchecked.get("use_checked_imported"), Some(&1));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn len_after_add_assumption_is_guarded_by_path_condition() {
    let source = r#"
def f(d: mut dict[int64, int64], flag: bool) -> int64:
    requires len(d) == 9223372036854775807
    requires not (1 in d)
    if flag:
        d[1] = 2
    if not flag:
        assert false
    return 0

def main():
    pass
"#;
    let Some(report) = verify(source) else {
        return;
    };
    let assert_failed = report.obligations.iter().any(|ob| {
        ob.function == "f"
            && ob.kind == ObligationKind::Assert
            && matches!(ob.status, Status::Failed { .. })
    });
    assert!(
        assert_failed,
        "`assert false` in the else branch must fail when `d[1] = 2` only runs in the then branch: {report:#?}"
    );
}

/// A list nested deeper than the verifier models is opaque: each op on it that can
/// trap is reported as not modeled, and a capacity is still checked.
#[test]
fn ops_on_a_list_the_verifier_does_not_model_stay_open() {
    let source = r#"
class D:
    xs: list[int64]
    m: dict[int64, int64]
    t: set[int64]
    arr: Array[float64]
class C:
    d: D
class B:
    c: C
class A:
    b: B

def put(a: mut A, i: int64):
    a.b.c.d.xs[i] = 5

def cut(a: A) -> list[int64]:
    return a.b.c.d.xs[1:2]

def skip(a: A) -> list[int64]:
    return a.b.c.d.xs[0:4:2]

def drop(a: mut A):
    a.b.c.d.xs.remove(3)

def find(a: A) -> int64:
    return a.b.c.d.xs.index(3)

def grow(a: mut A, n: int64):
    a.b.c.d.xs.reserve(n)

def grow_some(a: mut A):
    a.b.c.d.xs.reserve(4)

def window(a: A) -> int64:
    view s = a.b.c.d.xs[1:3]
    return s[0] + 0

def mean(a: A) -> float64:
    return a.b.c.d.arr.mean()

def main():
    pass
"#;
    assert_open(
        source,
        &[
            "15 index in range unsupported",
            "18 index in range unsupported",
            "21 index in range unsupported",
            "24 key present unsupported",
            "27 key present unsupported",
            "30 overflow failed",
            "36 index in range failed",
            "40 index in range unsupported",
        ],
    );
}

/// A `dict` or `set` nested too deep to model still has its capacity checked, and a
/// key the solver cannot spell (a string past U+2FFFF) leaves the lookup open.
#[test]
fn dict_and_set_ops_the_verifier_does_not_model_stay_open() {
    let source = r#"
class D:
    xs: list[int64]
    m: dict[int64, int64]
    t: set[int64]
    arr: Array[float64]
class C:
    d: D
class B:
    c: C
class A:
    b: B

def grow_map(a: mut A, n: int64):
    a.b.c.d.m.reserve(n)

def grow_map_some(a: mut A):
    a.b.c.d.m.reserve(2)

def grow_set(a: mut A, n: int64):
    a.b.c.d.t.reserve(n)

def grow_set_some(a: mut A):
    a.b.c.d.t.reserve(2)

def lookup(m: dict[str, int64]) -> int64:
    return m["WIDE"]

def lookup_view(m: dict[str, int64]) -> bool:
    view v = m["WIDE"]
    return v == 0

def forget(t: mut set[str]):
    t.remove("WIDE")

def main():
    pass
"#
    .replace("WIDE", "\u{30000}");
    assert_open(
        &source,
        &[
            "15 overflow failed",
            "21 overflow failed",
            "27 key present unsupported",
            "30 key present unsupported",
            "34 key present unsupported",
        ],
    );
}

/// A string literal the solver cannot spell is opaque: its slices are open, and a
/// repeat count is still checked.
#[test]
fn ops_on_a_string_the_verifier_cannot_spell_stay_open() {
    let source = r#"
def cut() -> str:
    return "WIDEab"[0:1]

def skip() -> str:
    return "WIDEab"[0:4:2]

def many(n: int64) -> str:
    return "WIDE".repeat(n)

def twice() -> str:
    return "WIDE".repeat(2)

def main():
    pass
"#
    .replace("WIDE", "\u{30000}");
    assert_open(
        &source,
        &[
            "3 index in range unsupported",
            "6 index in range unsupported",
            "9 overflow failed",
        ],
    );
}

/// Stepped slices, searches and `reserve` on a list the verifier models.
#[test]
fn stepped_slices_searches_and_reserve_on_a_modeled_list() {
    let source = r#"
def skip(xs: list[int64]) -> list[int64]:
    return xs[0:4:2]

def skip_safe(xs: list[int64]) -> list[int64]:
    requires len(xs) >= 4
    return xs[0:4:2]

def back(xs: list[int64]) -> list[int64]:
    return xs[::-1]

def drop(xs: mut list[int64]):
    xs.remove(3)

def find(xs: list[int64]) -> int64:
    return xs.index(3)

def grow(xs: mut list[int64], n: int64):
    xs.reserve(n)

def grow_some(xs: mut list[int64]):
    xs.reserve(8)

def main():
    pass
"#;
    assert_open(
        source,
        &[
            "3 index in range failed",
            "13 key present unsupported",
            "16 key present unsupported",
            "19 overflow failed",
        ],
    );
}

/// Indexing through a view of a whole collection checks the key or index of the
/// collection the view borrows.
#[test]
fn element_reborrows_through_a_view_of_a_collection() {
    let source = r#"
class D:
    m: dict[int64, int64]
class C:
    d: D
class B:
    c: C
class A:
    b: B

def known(m: dict[int64, int64], k: int64) -> int64:
    view mm = m
    view v = mm[k]
    return v + 0

def present(m: dict[int64, int64], k: int64) -> int64:
    requires k in m
    view mm = m
    view v = mm[k]
    return v + 0

def odd_key(m: dict[str, int64]) -> int64:
    view mm = m
    view v = mm["WIDE"]
    return v + 0

def deep(a: A) -> int64:
    view mm = a.b.c.d.m
    view v = mm[1]
    return v + 0

def nested(xs: list[list[int64]]) -> int64:
    view row = xs[0]
    view v = row[1]
    return v + 0

def main():
    pass
"#
    .replace("WIDE", "\u{30000}");
    assert_open(
        &source,
        &[
            "13 key present failed",
            "24 key present unsupported",
            "29 key present unsupported",
            "33 index in range failed",
            "34 index in range unsupported",
        ],
    );
}

/// A recursive `spec def` returning `bool` or `str` cut off under a quantifier is
/// a fresh function of the bound variables.
#[test]
fn a_scalar_spec_def_cut_off_under_a_binder_is_not_modeled() {
    let source = r#"
spec def even(n: int64) -> bool:
    requires 0 <= n and n <= 1000
    return true if n == 0 else not even(n - 1)

spec def word(n: int64) -> str:
    requires 0 <= n and n <= 1000
    return "" if n == 0 else word(n - 1) + "a"

def f(xs: list[int64]) -> int64:
    requires forall(x in xs, 0 <= x and x <= 1000)
    ensures forall(x in xs, even(x) or not even(x))
    ensures forall(x in xs, len(word(x)) >= 0)
    return 0

def main():
    pass
"#;
    assert_open(
        source,
        &[
            "12 ensures unsupported",
            "13 ensures unsupported",
            "14 assert unsupported",
            "14 assert unsupported",
        ],
    );
}

/// A float `abs` needs no check, and `with` blocks over a generic manager
/// prove, also in a function that makes a closure over a local.
#[test]
fn float_abs_and_generic_managers_prove() {
    assert_proved(
        r#"
class D:
    f: float64
class C:
    d: D
class B:
    c: C
class A:
    b: B

class Guard[T]:
    v: T

    def __enter__(mut self) -> None:
        pass

    def __exit__(mut self) -> None:
        pass

def size(a: A) -> float64:
    return abs(a.b.c.d.f)

def guarded() -> int64:
    mut n = 0
    with g = Guard[int64](v=1):
        n = 1
    return n

def captured() -> int64:
    mut n = 0
    bump = lambda: n + 1
    with g = Guard[int64](v=1):
        n = 2
    return bump()

def main():
    pass
"#,
    );
}

/// A loop that calls a method on an object keeps what is known of the object
/// when the method only reads `self`, and forgets it when it may write.
#[test]
fn a_loop_keeps_an_object_that_its_calls_only_read() {
    assert_proved(
        r#"
class Table:
    size: int64
    items: list[int64]
    invariant 0 < self.size and len(self.items) == self.size

    public def at(self, i: int64) -> int64:
        requires 0 <= i and i < self.size
        return self.items[i]

    public def largest(self) -> int64:
        mut found = self.at(0)
        for i in range(self.size):
            found = max(found, self.at(i))
        return found

def is_positive(table: Table, k: int64) -> bool:
    requires 0 <= k and k < table.size
    mut found = false
    mut left = 3
    while left > 0:
        decreases left
        found = table.at(k) > 0
        left -= 1
    return found

def main():
    table = Table(size=2, items=[3, 5])
    print(table.largest())
    print(is_positive(table, 1))
"#,
    );
    assert_open(
        r#"
class Counter:
    size: int64

    public def grow(mut self):
        ensures self.size >= 0
        self.size = 0

    public def read(self) -> int64:
        requires self.size > 0
        return self.size

def use(counter: mut Counter):
    requires counter.size > 0
    for i in range(3):
        print(counter.read())
        counter.grow()
"#,
        &["16 requires failed"],
    );
}

/// An object that a loop changes only through calls keeps its class
/// invariant, and nothing else that was known of it.
#[test]
fn a_loop_keeps_the_invariant_of_an_object_its_calls_change() {
    assert_proved(
        r#"
class Counter:
    size: int64
    invariant 0 < self.size and self.size < 1000

    public def grow(mut self):
        self.size = min(self.size + 1, 999)

    public def read(self) -> int64:
        ensures result > 0
        return self.size

def twice(counter: mut Counter):
    counter.grow()
    counter.grow()

def use(counter: mut Counter):
    for i in range(3):
        assert counter.read() > 0
        counter.grow()
        twice(counter)

def main():
    mut counter = Counter(size=1)
    use(counter)
    while counter.size < 9:
        invariant true
        twice(counter)
    assert counter.size > 0

class Meter:
    counter: Counter
    reads: int64
    invariant 0 <= self.reads

    public def step(mut self):
        self.counter.grow()

    public def run(mut self):
        for i in range(3):
            for k in range(2):
                self.step()
            assert self.counter.read() > 0 and self.reads >= 0
"#,
    );
    assert_open(
        r#"
class Counter:
    size: int64
    invariant 0 < self.size and self.size < 1000

    public def grow(mut self):
        self.size = min(self.size + 1, 999)

def grows(counter: mut Counter):
    requires counter.size == 1
    for i in range(3):
        counter.grow()
    assert counter.size == 1

def writes(counter: mut Counter):
    for i in range(3):
        counter.grow()
        counter.size -= 1
    assert counter.size > 0
"#,
        // `writes` changes a field itself, so its loop keeps nothing.
        &[
            "13 assert failed",
            "17 class invariant failed",
            "19 assert failed",
            "19 class invariant failed",
        ],
    );
}

/// A write through a view of an element's field checks the contract of a
/// callable field, writes a tuple item in place, and a view taken in either
/// branch of an `if` is still a view into the same list after it.
#[test]
fn writes_through_element_views_keep_field_contracts() {
    assert_open(
        r#"
type Step = def(n: int64) -> int64:
    requires 0 <= n and n < 100
    ensures result > n

def inc(n: int64) -> int64:
    requires 0 <= n and n < 100
    ensures result > n
    return n + 1

def stay(n: int64) -> int64:
    return n

class Holder:
    f: Step
    k: int64

def set_good(hs: mut list[Holder]):
    requires len(hs) > 0
    view mut h = hs[0].f
    h = inc

def set_bad(hs: mut list[Holder]):
    requires len(hs) > 0
    view mut h = hs[0].f
    h = stay

def set_pair(ps: mut list[(int64, int64)]):
    requires len(ps) > 0
    view mut p = ps[0][1]
    p = 5
    assert ps[0][1] == 5

def set_k(hs: mut list[Holder]):
    requires len(hs) > 0
    view mut k = hs[0].k
    k = 5

def either(xs: list[int64], c: bool) -> int64:
    requires len(xs) > 1
    mut t = 0
    if c:
        view v = xs[0]
        t = v + 0
    else:
        view v = xs[1]
        t = v + 0
    return t

def main():
    pass
"#,
        &["26 ensures failed"],
    );
}

/// The cleanup of a `with` block runs the resource's `close`, generic or not,
/// and a closure that changes a captured local still counts after the block.
#[test]
fn with_blocks_close_generic_resources_and_keep_captured_writes() {
    assert_proved(
        r#"
class Res[T]:
    v: T

    def close(mut self) -> None:
        pass

class Plain:
    v: int64

    def close(mut self) -> None:
        pass

def captured() -> int64:
    mut n = 0
    def bump[mut n]() -> None:
        n += 1
    with r = Plain(v=1):
        bump()
    return n

def generic() -> int64:
    with r = Res[int64](v=1):
        pass
    return 0

def main():
    print(captured())
    print(generic())
"#,
    );
}

/// Recursive `spec def`s returning a float or a list under a quantifier: the
/// float clause holds without the cut-off value, and the list one with it,
/// since no list has a negative length.
#[test]
fn float_and_list_spec_defs_under_a_binder() {
    assert_open(
        r#"
spec def half(n: int64) -> float64:
    requires 0 <= n and n <= 1000
    return 0.0 if n == 0 else half(n - 1) + 0.5

spec def ones(n: int64) -> list[int64]:
    requires 0 <= n and n <= 1000
    return [] if n == 0 else ones(n - 1) + [1]

def f(xs: list[int64]) -> int64:
    requires forall(x in xs, 0 <= x and x <= 1000)
    ensures forall(x in xs, x >= 0 or half(x) > 0.0)
    return 0

def g(xs: list[int64]) -> int64:
    requires forall(x in xs, 0 <= x and x <= 1000)
    ensures forall(x in xs, len(ones(x)) >= 0)
    return 0

def main():
    pass
"#,
        &[],
    );
}

/// The payload of a generic class's `V | None` field, once narrowed, is a
/// value the verifier does not model. Every check that reads such an index,
/// bound, count or capacity is reported as not modeled instead of proved.
#[test]
fn checks_on_an_integer_the_verifier_does_not_model_stay_open() {
    let source = r#"
class Slot[V]:
    value: V | None

class D:
    xs: list[int64]
    m: dict[int64, int64]
    t: set[int64]
class C:
    d: D
class B:
    c: C
class A:
    b: B

def get(xs: list[int64], slot: Slot[int64]) -> int64:
    if slot.value is not None:
        i = slot.value
        return xs[i]
    return 0

def put(xs: mut list[int64], slot: Slot[int64]):
    if slot.value is not None:
        i = slot.value
        xs[i] = 1

def swap(xs: mut list[int64], slot: Slot[int64]):
    if slot.value is not None:
        i = slot.value
        xs.swap(i, 0)

def cut(xs: list[int64], slot: Slot[int64]) -> list[int64]:
    if slot.value is not None:
        i = slot.value
        return xs[i:2]
    return []

def skip(xs: list[int64], slot: Slot[int64]) -> list[int64]:
    if slot.value is not None:
        i = slot.value
        return xs[0:i:2]
    return []

def grow(xs: mut list[int64], a: mut A, slot: Slot[int64]):
    if slot.value is not None:
        i = slot.value
        xs.reserve(i)
        a.b.c.d.xs.reserve(i)
        a.b.c.d.m.reserve(i)
        a.b.c.d.t.reserve(i)

def grow_maps(m: mut dict[int64, int64], t: mut set[int64], slot: Slot[int64]):
    if slot.value is not None:
        i = slot.value
        m.reserve(i)
        t.reserve(i)

def loan(xs: list[int64], slot: Slot[int64]) -> int64:
    if slot.value is not None:
        i = slot.value
        view v = xs[i]
        return v + 0
    return 0

def reborrow(xs: list[int64], slot: Slot[int64]) -> int64:
    if slot.value is not None:
        i = slot.value
        view ys = xs
        view v = ys[i]
        return v + 0
    return 0

def text(s: str, slot: Slot[int64]) -> str:
    if slot.value is not None:
        i = slot.value
        return s[i:2] + s.repeat(i) + "WIDE".repeat(i)
    return ""

def window(xs: list[int64], slot: Slot[int64]) -> int64:
    if slot.value is not None:
        i = slot.value
        view s = xs[i:3]
        return s[0] + 0
    return 0

def window_index(xs: list[int64], slot: Slot[int64]) -> int64:
    requires len(xs) >= 3
    if slot.value is not None:
        i = slot.value
        view s = xs[0:3]
        return s[i] + 0
    return 0

def numbers(slot: Slot[int64]) -> Duration:
    if slot.value is not None:
        i = slot.value
        xs = list[int64].with_capacity(i)
        y = abs(i)
        z = i as float64
        w = i + 1
        sleep(Duration.ms(i))
    return Duration.ms(0)

def floats(slot: Slot[float64]) -> float64:
    if slot.value is not None:
        f = slot.value
        return abs(f)
    return 0.0

def main():
    pass
"#
    .replace("WIDE", "\u{30000}");
    assert_open(
        &source,
        &[
            "19 index in range unsupported",
            "25 index in range unsupported",
            "30 index in range unsupported",
            "35 index in range unsupported",
            "41 index in range unsupported",
            "47 overflow unsupported",
            "48 overflow unsupported",
            "49 overflow unsupported",
            "50 overflow unsupported",
            "55 overflow unsupported",
            "56 overflow unsupported",
            "61 index in range unsupported",
            "69 index in range unsupported",
            "76 overflow unsupported",
            "76 index in range unsupported",
            "82 overflow unsupported",
            "82 index in range unsupported",
            "83 index in range unsupported",
            "91 index in range unsupported",
            "91 index in range unsupported",
            "97 overflow unsupported",
            "98 overflow unsupported",
            "99 overflow unsupported",
            "100 overflow unsupported",
            "101 requires unsupported",
        ],
    );
}

/// Ops the verifier passes over on values it does not model, a division and
/// a branch on such values, a tuple `spec def` cut off under a binder, loop
/// counters stepped through temporaries, and an element view rebound on each
/// pass of a loop.
#[test]
fn unmodeled_values_loop_counters_and_rebound_views() {
    let source = r#"
class Slot[V]:
    value: V | None

class D:
    xs: list[int64]
class C:
    d: D
class B:
    c: C
class A:
    b: B

def push(a: mut A):
    a.b.c.d.xs.append(1)

def size() -> int64:
    return len("WIDE")

def compare(slot: Slot[int64]) -> bool:
    if slot.value is not None:
        i = slot.value
        j = i // 2
        return i < 3
    return false

def branch(slot: Slot[bool]) -> int64:
    if slot.value is not None:
        b = slot.value
        if b:
            return 1
    return 0

spec def pairs(n: int64) -> (int64, int64):
    requires 0 <= n and n <= 1000
    return (0, 0) if n == 0 else pairs(n - 1)

def spec_pairs(xs: list[int64]) -> int64:
    requires forall(x in xs, 0 <= x and x <= 1000)
    ensures forall(x in xs, pairs(x)[0] == 0)
    return 0

def up(n: int64) -> int64:
    requires 0 <= n and n < 100
    mut i = 0
    mut t = 0
    while i < n:
        t = i + 1
        i = t
        t = 0
    return i

def down(n: int64) -> int64:
    requires 0 <= n and n < 100
    mut i = n
    mut k = 1
    while i > 0:
        k = 1
        i = i - k
        k = 2
    return i

def pick(xs: list[int64]) -> int64:
    requires len(xs) > 2
    mut t = 0
    for i in range(2):
        view v = xs[i]
        t = v + 0
    return t

def minmax(n: int64):
    min(1, 2)
    max(n, 3)

def main():
    pass
"#
    .replace("WIDE", "\u{30000}");
    assert_open(
        &source,
        &["23 division by zero unsupported", "40 ensures unsupported"],
    );
}

/// A loop whose counter is copied through a temporary that the same block
/// sets again later does not count as stepping that counter: `gcd` still
/// proves, and the Fibonacci loop's sums and counter may overflow `int32`.
#[test]
fn loop_counters_read_through_temporaries_set_again_later() {
    assert_open(
        r#"
def gcd(a: int32, b: int32) -> int32:
    mut x: int32 = a
    mut y: int32 = b
    while y != 0:
        mut temp: int32 = y
        y = x % y
        x = temp
    return x

class Fib:
    n: int32

    def compute(self) -> int32:
        mut prev2: int32 = 0
        mut prev1: int32 = 1
        mut i: int32 = 2
        mut current: int32 = 0
        while i <= self.n:
            current = prev1 + prev2
            prev2 = prev1
            prev1 = current
            i += 1
        return current

def main():
    print(gcd(12, 8))
    print(Fib(n=10).compute())
"#,
        &["20 overflow failed", "23 overflow failed"],
    );
}

#[test]
fn integer_bit_methods_use_the_declared_width_in_proofs() {
    assert_proved(include_str!(
        "../tests/fixtures/systems-integers/verify_bits.au"
    ));
}

#[test]
fn rotation_requires_a_nonnegative_count() {
    let Some(report) =
        verify("def rotate(x: uint8, n: int64) -> uint8:\n    return x.rotate_left(n)\n")
    else {
        return;
    };
    assert!(report
        .obligations
        .iter()
        .any(|check| matches!(check.status, Status::Failed { .. })
            && check.message.contains("rotation count")));
}

#[test]
fn proofs_stop_at_raw_writes_and_their_callers() {
    if smt::SolverCommand::find(None).is_err() {
        assert!(std::env::var_os("CI").is_none());
        return;
    }
    let package = script_dir("typed-pointer-effects");
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/typed-pointers/verify");
    std::fs::create_dir(package.join("src")).unwrap();
    std::fs::copy(fixture.join("Aura.toml"), package.join("Aura.toml")).unwrap();
    let path = package.join("src/main.au");
    std::fs::copy(fixture.join("src/main.au"), &path).unwrap();
    let options = Options {
        prove_sites: true,
        ..Options::default()
    };
    let report = crate::verify_path(&path, &options).expect("the pointer program checks");
    std::fs::remove_dir_all(package).unwrap();
    for name in [
        "write_raw",
        "relay",
        "use_cell",
        "replace_counter",
        "use_counter",
        "arm_a_store",
        "drop_owned_value",
    ] {
        assert!(
            report.obligations.iter().any(|obligation| {
                obligation.function == name
                    && matches!(&obligation.status,
                Status::Unsupported(reason) if reason.contains("raw memory"))
            }),
            "{name}: {report:#?}"
        );
        assert!(!report.proved_sites.iter().any(|site| site.0 == name));
    }
    assert!(report.obligations.iter().any(
        |obligation| obligation.function == "untouched" && obligation.status == Status::Proved
    ));
}

#[test]
fn fixed_arrays_have_constant_lengths_and_zero_based_bounds() {
    let source = r#"
def pick(i: int64) -> uint8:
    requires 0 <= i and i < 3
    row: fixed[uint8, 3] = [4] * 3
    assert len(row) == 3
    assert row[i] == 4
    return row[i]

def bad() -> uint8:
    row: fixed[uint8, 2] = [1, 2]
    return row[-1]
"#;
    let Some(report) = verify(source) else { return };
    assert_eq!(open_checks(&report), ["11 index in range failed"]);
}

#[test]
fn wide_float_conversion_uses_finite_bounds() {
    assert_proved(
        "def signed(x: float64) -> int128:\n    requires -1.0 <= x and x <= 1.0\n    return x as int128\n\ndef unsigned(x: float64) -> uint128:\n    requires 0.0 <= x and x <= 1.0\n    return x as uint128\n\ndef main() -> None:\n    signed(-1.0)\n    unsigned(1.0)\n"
    );
}

#[test]
fn fixed_array_build_drops_only_proved_access_checks() {
    let source = r#"
def checked(a: mut fixed[uint16, 4], i: int64) -> uint16:
    requires 0 <= i and i < 4
    a[i] = 22
    return a[i]

def dynamic(a: fixed[uint16, 4], i: int64) -> uint16:
    return a[i]
"#;
    if smt::SolverCommand::find(None).is_err() {
        assert!(std::env::var_os("CI").is_none());
        return;
    }
    let program = crate::check_source(source).unwrap();
    let (module, removed) = crate::mir::lower_with_proved_checks(&program, false, |module| {
        verify_module(
            &program,
            module,
            &Options {
                prove_sites: true,
                ..Options::default()
            },
        )
        .map(|report| report.proved_sites)
    })
    .unwrap();
    assert_eq!(removed.bounds, 2);
    let accesses = unchecked_accesses(&module);
    assert_eq!(accesses["checked"], 2);
    assert_eq!(accesses["dynamic"], 0);
}

#[test]
fn delegated_contract_is_proved_at_the_field_call_and_at_callers() {
    let source = include_str!("../tests/fixtures/run-pass/delegated_contract.au");
    assert_proved(source);

    let invalid = source.replace("car.echo(2)", "car.echo(-2)");
    if let Some(report) = verify(&invalid) {
        assert!(report.obligations.iter().any(|obligation| {
            obligation.kind == ObligationKind::Requires
                && matches!(obligation.status, Status::Failed { .. })
        }));
    }

    let invalid = source.replace("return n\n", "return 0\n");
    if let Some(report) = verify(&invalid) {
        assert!(report.obligations.iter().any(|obligation| {
            obligation.kind == ObligationKind::Ensures
                && matches!(obligation.status, Status::Failed { .. })
        }));
    }
}

#[test]
fn class_drop_postcondition_holds_for_every_initialized_owner() {
    assert_proved(include_str!(
        "../tests/fixtures/check-pass/class_drop_postcondition.au"
    ));
}

#[test]
fn removing_proved_checks_keeps_the_owned_match_tag_tests() {
    // An owned match tests the tag again after it selects an arm, and the
    // payload take relies on that test as its proof of the tag. The verifier
    // proves the recheck, but removing it would leave the take unproved
    // (missing-union-tag-proof, missing-tuple-union-tag-proof).
    for source in [
        r#"
class Box[T]:
    pass

def take(b: own Box[int64] | Box[str] | None):
    match own b:
        case Box():
            pass
        case None:
            pass

def main():
    take(None)
"#,
        r#"
def main():
    pair: (int64, int64 | str) = (1, "a")
    match own pair:
        case (_, str as right):
            print(right)
        case _:
            pass
"#,
    ] {
        let program = crate::check_source(source).expect("checks");
        let (mut module, removed) =
            crate::mir::lower_with_proved_checks(&program, false, |module| {
                let options = Options {
                    prove_sites: true,
                    ..Options::default()
                };
                verify_module(&program, module, &options).map(|report| report.proved_sites)
            })
            .expect("verifies");
        assert_eq!(removed.assertions, 0, "{removed:?}");
        if let Err(error) = crate::mir::validate_at_boundary(&mut module) {
            let message = match error {
                crate::mir::BoundaryError::LoanFlow(message)
                | crate::mir::BoundaryError::Ownership(message)
                | crate::mir::BoundaryError::Checks(message) => message,
            };
            panic!("the module should validate: {message}");
        }
    }
}

#[test]
fn float_range_proofs() {
    assert_proved(include_str!(
        "../tests/fixtures/run-pass/verified_float_ranges.au"
    ));
}

#[test]
fn float_range_refutations() {
    assert_open(
        include_str!("../tests/fixtures/verify-fail/float_ranges.au"),
        &[
            "5 ensures failed",
            "10 ensures failed",
            "15 ensures failed",
            "20 overflow failed",
        ],
    );
}

#[test]
fn float_range_predicates_only_admit_the_math_module() {
    let bad = r#"
class Counter:
    value: int64

    def is_finite(self) -> bool:
        return self.value > 0

def inspect(c: Counter) -> bool:
    requires c.is_finite()
    return true
"#;
    assert_eq!(
        crate::check_source(bad)
            .expect_err("impure")
            .code
            .to_string(),
        "AU2048"
    );
}

#[test]
fn float_range_signed_arithmetic() {
    assert_proved(
        r#"
def sum_bound(x: float64, y: float64) -> float64:
    requires x >= -2.0 and x <= 2.0
    requires y >= -5.0 and y <= 5.0
    ensures result >= -7.0 and result <= 7.0
    return x + y

def difference(x: float32, y: float32) -> float32:
    requires x >= -2.0 and x <= 2.0
    requires y >= -5.0 and y <= 5.0
    ensures result >= -7.0 and result <= 7.0
    return x - y

def main():
    print(sum_bound(-2.0, 1.0))
    print(difference(0.0, -1.0))
"#,
    );
}

#[test]
fn float_range_unordered_selection_and_signed_zero() {
    assert_proved(
        r#"
import math as m

def choose(x: float64) -> float64:
    requires m.is_nan(x)
    ensures m.is_nan(result)
    return min(0.0, x)

def zero(x: float32) -> float32:
    requires x == 0.0
    ensures result == 0.0
    return max(x, 0.0)

def main():
    print(choose(sqrt(-1.0)))
    print(zero(-0.0))
"#,
    );
}

#[test]
fn float_range_example() {
    assert_proved(include_str!("../../../examples/numbers/float_ranges.au"));
}

#[test]
fn float_range_division_uses_the_mir_trap_policy() {
    use crate::ast::BinaryOp;
    use crate::mir::{ArithmeticTrap, Instruction, Rvalue};

    if smt::SolverCommand::find(None).is_err() {
        return;
    }
    let source = r#"
import math

def reciprocal() -> float64:
    ensures math.is_inf(result) and result < 0.0
    return 1.0 / min(-0.0, 0.0)

def ratio(x: float64) -> float64:
    requires x == 0.0
    ensures math.is_nan(result)
    return x / x

def main():
    pass
"#;
    let program = crate::check_source(source).expect("checks");
    for policy in [ArithmeticTrap::DivisionByZero, ArithmeticTrap::None] {
        let mut module = crate::mir::lower_for_verification(&program);
        for instruction in module
            .functions
            .iter_mut()
            .flat_map(|f| &mut f.blocks)
            .flat_map(|b| &mut b.instructions)
        {
            if let Instruction::Assign {
                value:
                    Rvalue::Binary {
                        op: BinaryOp::Div,
                        trap,
                        ..
                    },
                ..
            } = instruction
            {
                *trap = policy;
            }
        }
        let report = verify_module(&program, &module, &Options::default()).expect("verifies");
        let failed = report
            .obligations
            .iter()
            .filter(|o| o.status != Status::Proved)
            .collect::<Vec<_>>();
        assert_eq!(
            failed.len(),
            if policy.checks_divisor() { 2 } else { 0 },
            "{report:#?}"
        );
        assert!(failed
            .iter()
            .all(|o| o.kind == ObligationKind::DivisionByZero
                && matches!(o.status, Status::Failed { .. })));
    }
}

#[test]
fn tuple_ordering_proves_the_lexicographic_order() {
    assert_proved(
        r#"
def earlier(a: (int64, int64), b: (int64, int64)) -> bool:
    ensures result == (a[0] < b[0] or (a[0] == b[0] and a[1] < b[1]))
    return a < b

def at_most(a: (int64, (int64, int64)), b: (int64, (int64, int64))) -> bool:
    ensures result == (a[0] < b[0] or (a[0] == b[0] and a[1] <= b[1]))
    return a <= b

def main():
    print(earlier((1, 2), (1, 3)))
    print(at_most((1, (2, 3)), (1, (2, 3))))
"#,
    );
}

#[test]
fn a_wrong_claim_about_tuple_ordering_fails() {
    // The first elements tie, so the second decides: a claim that only
    // the first element matters has a counterexample.
    assert_open(
        r#"
def wrong(a: (int64, int64), b: (int64, int64)) -> bool:
    ensures result == (a[0] < b[0])
    return a < b

def main():
    print(wrong((1, 2), (1, 3)))
"#,
        &["3 ensures failed"],
    );
}

#[test]
fn ordering_of_tuples_with_durations_is_not_modeled() {
    let Some(report) = verify(
        r#"
def earlier(a: (Duration, int64), b: (Duration, int64)) -> bool:
    ensures result == (a[1] < b[1])
    return a < b

def main():
    print(earlier((Duration.ms(1), 1), (Duration.ms(2), 2)))
"#,
    ) else {
        return;
    };
    assert!(!report.is_proved(), "{report:#?}");
}

#[test]
fn float_division_by_zero_needs_no_check() {
    // IEEE 754 division gives inf or NaN for a zero divisor, so no check
    // guards it; an integer division still has one.
    assert_open(
        r#"
def ratio(a: float64, b: float64) -> float64:
    return a / b

def share(a: int64, b: int64) -> int64:
    requires a >= 0
    return a // b

def main():
    print(ratio(1.0, 0.0))
    print(share(1, 1))
"#,
        &["7 division by zero failed"],
    );
}
