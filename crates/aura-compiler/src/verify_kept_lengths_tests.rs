//! What a write of an element of a row leaves known about the rows, and
//! what a write that replaces or resizes a row does not (ADR-0416).

use super::*;

/// Verifies `source` with the solver on this machine. Without one the test
/// is skipped, except under CI, which installs a pinned Z3.
fn verify(source: &str) -> Option<Report> {
    let options = Options::default();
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
    Some(verify_module(&program, &module, &options).expect("the verifier runs"))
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
fn assert_open(source: &str, expected: &[&str]) -> Option<Report> {
    let report = verify(source)?;
    assert_eq!(open_checks(&report), expected, "{report:#?}");
    Some(report)
}

fn assert_proved(source: &str) {
    if assert_open(source, &[]).is_some() {
        crate::run_source(source).expect("a proved program runs without a failed check");
    }
}

/// Asserts that the program fails when it runs, at a check on `line` that
/// the verifier leaves open.
fn assert_unsafe(source: &str, line: usize) {
    let error = crate::run_source(source).expect_err("the program reads past the end of a row");
    let failed = format!("{error:?}");
    assert!(failed.contains(&format!("line: {line},")), "{failed}");
    if let Some(report) = verify(source) {
        let open = open_checks(&report);
        assert!(
            open.contains(&format!("{line} index in range failed")),
            "{open:?}"
        );
    }
}

#[test]
fn a_loop_that_writes_elements_of_rows_keeps_the_length_of_each_row() {
    assert_proved(
        r#"
def fill(a: mut list[list[int64]], n: int64):
    requires len(a) == n
    requires forall(row in a, len(row) == n)
    ensures len(a) == n
    ensures forall(row in a, len(row) == n)
    for i in range(n):
        for j in range(n):
            a[i][j] = 1
            other = a[j][i]
            a[i][j] = other

def by_view(a: mut list[list[int64]], n: int64):
    requires len(a) == n and n > 0
    requires forall(row in a, len(row) == n)
    for i in range(n):
        view mut row = a[i]
        for j in range(n):
            row[j] = 1
        row[n - 1] = 2

class Grid:
    rows: list[list[int64]]
    last: int64

    def fill(mut self):
        requires len(self.rows) == 3 and forall(row in self.rows, len(row) == 4)
        for i in range(3):
            for j in range(4):
                self.rows[i][j] = 7
                self.last = j

def main():
    mut a = [[1, 2], [3, 4]]
    fill(a, 2)
    by_view(a, 2)
    mut grid = Grid(rows=[[1, 2, 3, 4], [1, 2, 3, 4], [1, 2, 3, 4]], last=0)
    grid.fill()
"#,
    );
}

#[test]
fn an_element_written_through_two_lists_holds_what_was_written() {
    assert_proved(
        r#"
def cells(a: mut list[list[int64]]):
    requires len(a) == 2 and len(a[0]) == 3 and len(a[1]) == 4
    a[0][2] = 1
    a[1][3] = a[0][2]
    assert a[1][3] == 1 and a[0][2] == 1
    assert len(a[0]) == 3 and len(a[1]) == 4

def main():
    mut a = [[1, 2, 3], [1, 2, 3, 4]]
    cells(a)
"#,
    );
}

#[test]
fn elimination_with_row_swaps_is_proved() {
    assert_proved(
        r#"
def factor(a: mut list[list[float64]], n: int64):
    requires len(a) == n
    requires forall(row in a, len(row) == n)
    for k in range(n):
        invariant len(a) == n
        invariant forall(row in a, len(row) == n)
        mut best = k
        for i in range(k + 1, n):
            invariant best >= 0 and best < n
            if abs(a[i][k]) > abs(a[best][k]):
                best = i
        if best != k:
            a.swap(k, best)
        pivot = a[k][k]
        for i in range(k + 1, n):
            scale = a[i][k] / pivot
            a[i][k] = scale
            for j in range(k + 1, n):
                value = a[i][j] - scale * a[k][j]
                a[i][j] = value

def main():
    mut a = [[1.0, 2.0], [3.0, 5.0]]
    factor(a, 2)
"#,
    );
}

#[test]
fn a_swap_puts_two_elements_in_each_others_place() {
    let source = r#"
def ends(xs: mut list[int64]):
    requires len(xs) == 3 and xs[0] == 5 and xs[1] == 6 and xs[2] == 7
    xs.swap(0, 2)
    assert xs[0] == 7 and xs[1] == 6 and xs[2] == 5
    xs.swap(1, 1)
    assert xs[1] == 6

def main():
    mut xs = [5, 6, 7]
    ends(xs)
"#;
    assert_proved(source);
    assert_open(
        &source.replace("assert xs[1] == 6", "assert xs[1] == 7"),
        &["7 assert failed"],
    );
}

#[test]
fn a_loop_that_only_swaps_rows_keeps_how_many_there_are() {
    assert_open(
        r#"
def turn(a: mut list[list[int64]], n: int64):
    requires len(a) == n and forall(row in a, len(row) == 2)
    for i in range(n):
        a.swap(0, i)
        a[i] = [1, 2]
        a[i][1] = 3
"#,
        &[],
    );
}

#[test]
fn a_loop_that_swaps_rows_forgets_the_length_of_each() {
    assert_unsafe(
        r#"
def turn(a: mut list[list[int64]]):
    requires len(a) == 2 and len(a[0]) == 3 and len(a[1]) == 1
    for i in range(1):
        a[0][0] = 1
        a.swap(0, 1)
    a[0][2] = 5

def main():
    mut a = [[1, 2, 3], [4]]
    turn(a)
"#,
        7,
    );
}

#[test]
fn a_loop_that_replaces_a_row_forgets_its_length() {
    assert_unsafe(
        r#"
def replace(a: mut list[list[int64]]):
    requires len(a) == 2 and forall(row in a, len(row) == 3)
    for i in range(2):
        for j in range(1):
            a[i][j] = 1
        a[i] = [1]
    a[0][2] = 5

def main():
    mut a = [[1, 2, 3], [4, 5, 6]]
    replace(a)
"#,
        8,
    );
}

#[test]
fn a_loop_that_replaces_the_list_forgets_it() {
    assert_unsafe(
        r#"
def replace(a: mut list[list[int64]]):
    requires len(a) == 2 and forall(row in a, len(row) == 3)
    for i in range(2):
        if len(a) == 2:
            a[0][0] = 1
            a = [[1, 2, 3]]
    a[1][0] = 5

def main():
    mut a = [[1, 2, 3], [4, 5, 6]]
    replace(a)
"#,
        8,
    );
}

#[test]
fn a_loop_that_resizes_a_row_forgets_its_length() {
    for shorten in [
        "a[0].pop()",
        "a[0].clear()",
        "shrink(a[0])",
        "shrink_first(a)",
        "a[0] = [1]",
    ] {
        assert_unsafe(
            &format!(
                r#"
def shrink(xs: mut list[int64]):
    if len(xs) > 0:
        xs.pop()

def shrink_first(a: mut list[list[int64]]):
    if len(a) > 0:
        shrink(a[0])

def resize(a: mut list[list[int64]]):
    requires len(a) == 1 and len(a[0]) == 3
    for i in range(3):
        if len(a[0]) == 3:
            a[0][i] = 1
            {shorten}
    a[0][2] = 5

def main():
    mut a = [[1, 2, 3]]
    resize(a)
"#
            ),
            16,
        );
    }
}

#[test]
fn a_view_that_resizes_a_row_in_or_after_a_loop_is_not_forgotten() {
    // After the loop, the view that began before it still names the row.
    assert_unsafe(
        r#"
def after(a: mut list[list[int64]]):
    requires len(a) == 1 and len(a[0]) == 3
    if len(a) == 1:
        view mut row = a[0]
        for j in range(3):
            row[j] = 1
        row.pop()
    a[0][2] = 5

def main():
    mut a = [[1, 2, 3]]
    after(a)
"#,
        9,
    );
    assert_unsafe(
        r#"
def within(a: mut list[list[int64]]):
    requires len(a) == 1 and len(a[0]) == 3
    if len(a) == 1:
        view mut row = a[0]
        for j in range(1):
            row[j] = 1
            row.pop()
    a[0][2] = 5

def main():
    mut a = [[1, 2, 3]]
    within(a)
"#,
        9,
    );
}

#[test]
fn a_view_one_of_two_rows_may_be_forgets_both() {
    assert_unsafe(
        r#"
def longest(a: mut list[list[int64]]) -> view mut list[int64] from a:
    requires len(a) == 2
    return view mut a[1]

def pick(a: mut list[list[int64]]):
    requires len(a) == 2 and forall(row in a, len(row) == 3)
    for i in range(1):
        a[0][0] = 1
        view mut row = longest(a)
        row.pop()
    a[1][2] = 5

def main():
    mut a = [[1, 2, 3], [4, 5, 6]]
    pick(a)
"#,
        12,
    );
}

#[test]
fn a_field_that_holds_the_list_is_replaced_whole() {
    assert_unsafe(
        r#"
class Grid:
    rows: list[list[int64]]

class Holder:
    grid: Grid

    def fill(mut self):
        requires len(self.grid.rows) == 1 and len(self.grid.rows[0]) == 3
        for i in range(1):
            self.grid.rows[0][i] = 7
            self.grid = Grid(rows=[[1]])
        self.grid.rows[0][2] = 5

def main():
    mut holder = Holder(grid=Grid(rows=[[1, 2, 3]]))
    holder.fill()
"#,
        13,
    );
}

/// A build leaves out the proved check of an element that is borrowed through
/// a view of its row, and keeps one that is not proved.
#[test]
fn a_build_drops_the_proved_check_of_an_element_of_a_row() {
    if smt::SolverCommand::find(None).is_err() {
        assert!(std::env::var_os("CI").is_none(), "CI must install a solver");
        return;
    }
    let proved = |bound: &str| {
        let source = format!(
            r#"
def fill(a: mut list[list[int64]], n: int64):
    requires len(a) == n and forall(row in a, len(row) == n)
    for i in range(n):
        view mut row = a[i]
        for j in range({bound}):
            view mut cell = row[j]
            cell = 1

def main():
    mut a = [[1]]
    fill(a, 1)
"#
        );
        let program = crate::check_source(&source).expect("the program checks");
        let (module, _) = crate::mir::lower_with_proved_checks(&program, false, |module| {
            let options = Options {
                prove_sites: true,
                ..Options::default()
            };
            verify_module(&program, module, &options).map(|report| report.proved_sites)
        })
        .expect("the program verifies");
        let fill = module.functions.iter().find(|f| f.name == "fill").unwrap();
        fill.blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .find_map(|instruction| match instruction {
                crate::mir::Instruction::ReborrowElement { proved, .. } => Some(*proved),
                _ => None,
            })
            .expect("`fill` borrows an element of a row")
    };
    assert!(proved("n"));
    assert!(!proved("n + 1"));
}
