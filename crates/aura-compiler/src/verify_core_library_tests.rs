//! Contracts of the core library modules (ADR-0202): `time` host
//! contracts and `DateTime` invariants, the members of `random.Rng`, and
//! the shapes of the `tensor` and `Array` members `verify_members.rs`
//! models.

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

fn verify(source: &str) -> Option<Report> {
    if !solver_available() {
        return None;
    }
    let program = crate::check_source(source).expect("the program checks");
    let module = crate::mir::lower_for_verification(&program);
    Some(verify_module(&program, &module, &Options::default()).expect("the verifier runs"))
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

/// The `line kind` of each check that is not proved.
fn open(report: &Report) -> Vec<String> {
    report
        .obligations
        .iter()
        .filter(|obligation| obligation.status != Status::Proved)
        .map(|obligation| format!("{} {:?}", obligation.span.line, obligation.kind))
        .collect()
}

#[test]
fn date_fields_reach_callers_through_the_time_contracts() {
    let Some(report) = verify(
        r#"
import time

def month_index(moment: time.DateTime) -> int64:
    ensures 0 <= result and result < 12
    return moment.month() - 1

def clock(moment: time.DateTime) -> int64:
    ensures 0 <= result and result < 86400
    return moment.hour() * 3600 + moment.minute() * 60 + moment.second()

def week(moment: time.DateTime) -> int64:
    ensures 0 <= result and result <= 53
    return (moment.day_of_year() - 1) // 7

def millis(moment: time.DateTime) -> int64:
    ensures result >= -62135596800000
    return moment.unix_ms() + 0
"#,
    ) else {
        return;
    };
    assert_eq!(
        statuses(&report),
        [
            "month_index proved 5/5",
            "clock proved 12/12",
            "week proved 7/7",
            "millis proved 6/6",
        ],
        "{:#?}",
        report.obligations
    );
}

#[test]
fn a_time_contract_does_not_promise_more_than_the_runtime() {
    // The day of the month can be 31 and the year 0 or 10000 at an
    // offset, so neither tighter claim is proved.
    let Some(report) = verify(
        r#"
import time

def short(moment: time.DateTime) -> int64:
    ensures result <= 30
    return moment.day()

def years(moment: time.DateTime) -> int64:
    ensures 1 <= result and result <= 9999
    return moment.year()
"#,
    ) else {
        return;
    };
    assert_eq!(
        open(&report),
        ["5 Ensures", "9 Ensures"],
        "{:#?}",
        report.obligations
    );
}

#[test]
fn rng_members_have_contracts() {
    let Some(report) = verify(
        r#"
import random

def roll(rng: mut random.Rng) -> int64:
    ensures 1 <= result and result <= 6
    return rng.next_int(1, 7)

def unit(rng: mut random.Rng) -> float64:
    ensures 0.0 <= result and result < 1.0
    return rng.next_float()

def keep(rng: mut random.Rng, values: mut list[int64]) -> int64:
    requires values.len() == 3
    ensures result == 3
    rng.shuffle(values)
    return values.len()

def empty(rng: mut random.Rng, n: int64) -> int64:
    return rng.next_int(n, n)
"#,
    ) else {
        return;
    };
    assert_eq!(
        statuses(&report),
        [
            "roll proved 2/2",
            "unit proved 1/1",
            "keep proved 1/1",
            "empty runtime-checked 0/1",
        ],
        "{:#?}",
        report.obligations
    );
    let empty = report
        .obligations
        .iter()
        .find(|obligation| obligation.function == "empty")
        .expect("the range is a check");
    assert!(empty.library);
    assert!(matches!(empty.status, Status::Failed { .. }));
}

#[test]
fn rng_contracts_are_not_stronger_than_the_runtime() {
    // `next_int` may return `lo`, `next_float` 0.0, and `shuffle` may
    // move the first element.
    let Some(report) = verify(
        r#"
import random

def above(rng: mut random.Rng) -> int64:
    ensures result > 1
    return rng.next_int(1, 7)

def positive(rng: mut random.Rng) -> float64:
    ensures result > 0.0
    return rng.next_float()

def first(rng: mut random.Rng, values: mut list[int64]) -> int64:
    requires values.len() == 3 and values[0] == 5
    ensures result == 5
    rng.shuffle(values)
    return values[0]
"#,
    ) else {
        return;
    };
    let statuses = statuses(&report);
    assert!(statuses[0].starts_with("above failed"), "{statuses:?}");
    assert!(statuses[1].starts_with("positive failed"), "{statuses:?}");
    assert!(!statuses[2].contains("proved"), "{statuses:?}");
}

#[test]
fn tensor_members_keep_their_shapes() {
    let Some(report) = verify(
        r#"
from tensor import Device, Tensor

def shapes() -> None:
    d = Device.cpu()
    a = Tensor[float32].zeros([2, 3, 4], d)
    p = a.permute([2, 0, -2])
    assert p.shape()[0] == 4 and p.shape()[1] == 2 and p.shape()[2] == 3
    r = a.permute(list[int64]())
    assert r.shape()[0] == 4 and r.shape()[2] == 2
    s = a.slice(2, 1, 4, 2)
    assert s.shape()[2] == 2 and s.shape()[0] == 2
    n = a.slice(-1, -3, 100)
    assert n.shape()[2] == 3
    e = Tensor[float32].zeros([3, 1], d).expand([2, 3, 5])
    assert len(e.shape()) == 3 and e.shape()[2] == 5
    m = a.log_softmax(1)
    assert m.shape()[1] == 3
    x = a.max(1)
    assert x.shape()[1] == 4
"#,
    ) else {
        return;
    };
    assert_eq!(
        open(&report),
        Vec::<String>::new(),
        "{:#?}",
        report.obligations
    );
}

#[test]
fn a_wrong_tensor_member_call_is_shown() {
    let Some(report) = verify(
        r#"
from tensor import Device, Tensor

def repeated(t: Tensor[float32]) -> int64:
    return t.permute([0, 0]).len()

def step(t: Tensor[float32]) -> int64:
    return t.slice(0, 0, 1, 0).len()

def narrow(t: Tensor[float32]) -> int64:
    return Tensor[float32].zeros([3, 2], Device.cpu()).expand([3, 5]).len()

def empty() -> int64:
    return Tensor[float32].zeros([0], Device.cpu()).max(0).len()

def whole() -> int64:
    return Tensor[float32].zeros([2, 0], Device.cpu()).mean().len()
"#,
    ) else {
        return;
    };
    for (function, status) in report
        .function_reports
        .iter()
        .map(|function| (function.name.as_str(), function.status.name()))
    {
        assert_eq!(
            status, "runtime-checked",
            "{function}: {:#?}",
            report.obligations
        );
    }
    for obligation in &report.obligations {
        if obligation.status != Status::Proved {
            assert!(obligation.library, "{obligation:#?}");
            assert!(
                matches!(obligation.status, Status::Failed { .. }),
                "{obligation:#?}"
            );
        }
    }
    assert_eq!(report.function_reports.len(), 5);
}

#[test]
fn array_permute_and_axis_reductions_keep_their_shapes() {
    let Some(report) = verify(
        r#"
def shapes(values: Array[float64]) -> None:
    requires len(values.shape()) == 2
    requires values.shape()[0] == 3 and values.shape()[1] == 5
    t = values.permute([1, 0])
    assert t.shape()[0] == 5 and t.shape()[1] == 3
    s = values.sum(0)
    assert len(s.shape()) == 1 and s.shape()[0] == 5
    m = values.max(1)
    assert m.shape()[0] == 3
    k = values.mean(-1)
    assert k.shape()[0] == 3

def bad(values: Array[float64]) -> None:
    print(values.permute([0]).len())
    print(values.max(0).len())
"#,
    ) else {
        return;
    };
    assert_eq!(
        open(&report),
        ["15 Requires", "16 Requires"],
        "{:#?}",
        report.obligations
    );
    assert!(statuses(&report)[1].starts_with("bad runtime-checked"));
}

/// `time` and `sync` keep their contracts: no function is failed.
#[test]
fn the_core_library_modules_prove_their_contracts() {
    if !solver_available() {
        return;
    }
    for module in ["time", "sync"] {
        let report = crate::verify_std_module(module, &Options::default())
            .expect("the module has Aura source")
            .expect("the verifier runs");
        let failed: Vec<_> = report
            .function_reports
            .iter()
            .filter(|function| function.status == FunctionStatus::Failed)
            .map(|function| function.name.clone())
            .collect();
        assert!(
            failed.is_empty(),
            "`{module}` breaks a contract in {failed:?}"
        );
    }
}

#[test]
fn a_library_object_a_loop_carries_keeps_its_invariants() {
    // `DateTime.add` assumes the invariants of `self`. Code outside `time`
    // cannot write a `DateTime`'s private fields, so the object a loop
    // carries still holds them.
    let Some(report) = verify(
        r#"
import time

def later(start: time.DateTime, steps: int64) -> time.DateTime:
    mut moment = start
    for i in range(steps):
        moment = moment.add(Duration.seconds(1))
    return moment
"#,
    ) else {
        return;
    };
    assert!(
        !report.obligations.iter().any(|obligation| obligation.kind
            == ObligationKind::ClassInvariant
            && obligation.status != Status::Proved),
        "{:#?}",
        report.obligations
    );
}

#[test]
fn a_users_own_class_a_loop_carries_is_not_assumed_to_keep_its_invariants() {
    // In the class's own module fields can be written directly, so a
    // loop-carried object proves nothing about them.
    let Some(report) = verify(
        r#"
class Counter:
    count: int64
    invariant self.count >= 0

    def value(self) -> int64:
        return self.count

def drift(counter: mut Counter, steps: int64) -> int64:
    for i in range(steps):
        counter.count = counter.count - 1
    assert counter.count >= 0
    return counter.count
"#,
    ) else {
        return;
    };
    assert!(
        report
            .obligations
            .iter()
            .any(|obligation| obligation.kind == ObligationKind::Assert
                && obligation.status != Status::Proved),
        "{:#?}",
        report.obligations
    );
}

#[test]
fn modeled_tensor_members_run_as_their_model_says() {
    // Over a spread of shapes, `permute`, `slice`, `expand` and `max` trap
    // exactly where the model's check fails, and otherwise give the shape
    // the model gives.
    crate::run_source(
        r#"
import control
from tensor import Device, Tensor

def zeros(shape: list[int64]) -> Tensor[float32]:
    return Tensor[float32].zeros(shape, Device.cpu())

def permuted(a: list[int64], axes: list[int64]) -> list[int64]:
    return zeros(a).permute(axes).shape()

def sliced(a: list[int64], dim: int64, start: int64, stop: int64, step: int64) -> list[int64]:
    return zeros(a).slice(dim, start, stop, step).shape()

def expanded(a: list[int64], b: list[int64]) -> list[int64]:
    return zeros(a).expand(b).shape()

def largest(a: list[int64], axis: int64) -> list[int64]:
    return zeros(a).max(axis).shape()

def inside(axis: int64, rank: int64) -> bool:
    return -rank <= axis and axis < rank

def norm(axis: int64, rank: int64) -> int64:
    if axis < 0:
        return axis + rank
    return axis

def permute_shape(a: list[int64], axes: list[int64]) -> list[int64] | None:
    rank = len(a)
    mut out = list[int64]()
    if len(axes) == 0:
        for at in range(rank):
            out.append(a[rank - 1 - at])
        return out
    if len(axes) != rank:
        return None
    mut seen = list[bool]()
    for at in range(rank):
        seen.append(false)
    for axis in axes:
        if not inside(axis, rank):
            return None
        at = norm(axis, rank)
        if seen[at]:
            return None
        seen[at] = true
        out.append(a[at])
    return out

def clamp(value: int64, length: int64) -> int64:
    mut at = value
    if at < 0:
        at += length
    if at < 0:
        return 0
    if at > length:
        return length
    return at

def slice_shape(a: list[int64], dim: int64, start: int64, stop: int64, step: int64) -> list[int64] | None:
    rank = len(a)
    if not inside(dim, rank) or step < 1:
        return None
    at = norm(dim, rank)
    low = clamp(start, a[at])
    high = clamp(stop, a[at])
    mut out = a.copy()
    if high <= low:
        out[at] = 0
    else:
        out[at] = 1 + (high - low - 1) // step
    return out

def expand_shape(a: list[int64], b: list[int64]) -> list[int64] | None:
    if len(b) < len(a):
        return None
    for d in b:
        if d < 0:
            return None
    for back in range(len(a)):
        mine = a[len(a) - 1 - back]
        want = b[len(b) - 1 - back]
        if mine != want and mine != 1:
            return None
    return b.copy()

def max_shape(a: list[int64], axis: int64) -> list[int64] | None:
    rank = len(a)
    if not inside(axis, rank):
        return None
    at = norm(axis, rank)
    if a[at] == 0:
        return None
    if rank == 1:
        return [1]
    mut out = a.copy()
    _ = out.pop(at)
    return out

def same(got: Result[list[int64], control.Trap], want: list[int64] | None) -> bool:
    match got:
        case Ok(shape):
            match want:
                case None:
                    return false
                case list[int64] as expected:
                    return shape == expected
        case Err(trap):
            return want is None

def main():
    shapes = [[1], [3], [2, 3], [3, 1], [1, 3], [2, 1, 3], [4, 2, 3], [2, 3, 0], [0, 3]]
    orders = [list[int64](), [0], [1, 0], [-1, 0], [0, 0], [2, 0, 1], [0, -2, 1], [1, 2], [0, 1, 2, 3]]
    targets = [[3], [2, 3], [4, 2, 3], [2, 1], [3, 3], [5, 1, 3], [2, 3, 0], [-1, 3]]
    mut checked = 0
    for a in shapes:
        for axes in orders:
            assert same(control.recover(permuted, a.copy(), axes.copy()), permute_shape(a, axes))
            checked += 1
        for b in targets:
            assert same(control.recover(expanded, a.copy(), b.copy()), expand_shape(a, b))
            checked += 1
        for dim in range(-4, 4):
            assert same(control.recover(largest, a.copy(), dim), max_shape(a, dim))
            for bounds in [[0, 2, 1], [1, 100, 2], [-2, -1, 1], [5, 1, 1], [-100, 100, 3], [0, 1, 0]]:
                want = slice_shape(a, dim, bounds[0], bounds[1], bounds[2])
                got = control.recover(sliced, a.copy(), dim, bounds[0], bounds[1], bounds[2])
                assert same(got, want)
                checked += 1
    assert checked > 400
"#,
    )
    .expect("the tensor member models hold at run time");
}
