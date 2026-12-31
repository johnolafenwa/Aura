//! Contracts of standard library calls (ADR-0238): host contracts that
//! callers assume, `requires` of the library at a call, and the Aura source
//! of the library proved against its own contracts.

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

#[test]
fn a_host_contract_is_assumed_at_the_call_and_its_requires_proved() {
    let Some(report) = verify(
        r#"
import random

def pick(lo: int64, hi: int64) -> int64:
    requires lo < hi
    ensures lo <= result and result < hi
    return random.secure_int(lo, hi)

def key(n: int64) -> list[uint8]:
    requires n >= 0
    ensures result.len() == n
    return random.secure_bytes(n)
"#,
    ) else {
        return;
    };
    assert_eq!(
        statuses(&report),
        ["pick proved 2/2", "key proved 2/2"],
        "{:#?}",
        report.obligations
    );
}

#[test]
fn an_unproved_library_requires_is_runtime_checked_not_failed() {
    let Some(report) = verify(
        r#"
import random

def roll(hi: int64) -> int64:
    return random.secure_int(1, hi)

def empty() -> int64:
    return random.secure_int(5, 5)
"#,
    ) else {
        return;
    };
    assert_eq!(
        statuses(&report),
        ["roll runtime-checked 0/1", "empty runtime-checked 0/1"],
        "{:#?}",
        report.obligations
    );
    let empty = report
        .obligations
        .iter()
        .find(|obligation| obligation.function == "empty")
        .expect("the call's requires is a check");
    assert_eq!(empty.kind, ObligationKind::Requires);
    assert!(empty.library);
    // The solver still shows the call breaks the library's contract.
    assert!(matches!(empty.status, Status::Failed { .. }));
}

#[test]
fn an_array_shape_check_is_a_library_requires() {
    let Some(report) = verify(
        r#"
def first(values: Array[float64]) -> float64:
    return values[0]
"#,
    ) else {
        return;
    };
    assert!(
        !statuses(&report)
            .iter()
            .any(|status| status.contains("failed")),
        "{:?} {:#?}",
        statuses(&report),
        report.obligations
    );
}

#[test]
fn a_users_own_requires_still_fails_its_caller() {
    let Some(report) = verify(
        r#"
def positive(x: int64) -> int64:
    requires x > 0
    return x

def caller(x: int64) -> int64:
    return positive(x)
"#,
    ) else {
        return;
    };
    assert!(
        statuses(&report).contains(&"caller failed 0/1".to_string()),
        "{:?}",
        statuses(&report)
    );
}

#[test]
fn library_ensures_reach_callers_of_numbers_collections_and_simd() {
    let Some(report) = verify(
        r#"
import collections
import numbers
import simd

def order(a: numbers.BigInt, b: numbers.BigInt) -> int64:
    ensures -1 <= result and result <= 1
    return a.compare(b)

def bits(a: numbers.BigInt) -> int64:
    ensures result >= 0
    return a.bit_length()

def size(queue: collections.Deque[int64]) -> int64:
    ensures result >= 0
    return queue.len()

def lowest(a: simd.I64x2, b: simd.I64x2) -> int64:
    ensures result <= a.l0 and result <= b.l0
    return a.min(b).l0

def lanes(a: simd.F64x4) -> int64:
    ensures result == 4
    return len(a.to_list())
"#,
    ) else {
        return;
    };
    assert_eq!(
        statuses(&report),
        [
            "order proved 2/2",
            "bits proved 1/1",
            "size proved 1/1",
            "lowest proved 1/1",
            "lanes proved 1/1",
        ],
        "{:#?}",
        report.obligations
    );
}

#[test]
fn a_list_len_method_in_a_clause_is_its_length() {
    let Some(report) = verify(
        r#"
def grow(items: list[int64]) -> list[int64]:
    ensures result.len() == items.len() + 1
    mut out = items.copy()
    out.append(0)
    return out
"#,
    ) else {
        return;
    };
    let ensures = report
        .obligations
        .iter()
        .find(|obligation| obligation.kind == ObligationKind::Ensures)
        .expect("the clause is a check");
    assert_eq!(ensures.status, Status::Proved, "{:#?}", report.obligations);
}

/// The Aura source of each standard library module with contracts keeps
/// them: no function of it is failed.
#[test]
fn the_standard_library_proves_its_contracts() {
    if !solver_available() {
        return;
    }
    // `numbers` is limited to the functions with contracts: its whole body
    // takes minutes to verify (`aura verify --std numbers` covers it).
    let runs: [(&str, Option<&str>); 8] = [
        ("prelude", None),
        ("numbers", Some("sign")),
        ("numbers", Some("compare")),
        ("numbers", Some("bit_length")),
        ("numbers", Some("pow")),
        ("numbers", Some("factorial")),
        ("collections", None),
        ("simd", None),
    ];
    for (module, filter) in runs {
        let options = Options {
            function_filter: filter.map(str::to_string),
            ..Options::default()
        };
        let report = crate::verify_std_module(module, &options)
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
            "`{module}` ({filter:?}) breaks a contract in {failed:?}"
        );
        if filter.is_none() {
            assert!(
                report
                    .obligations
                    .iter()
                    .any(|obligation| obligation.kind == ObligationKind::Ensures
                        && obligation.status == Status::Proved),
                "`{module}` proves no `ensures`"
            );
        }
    }
}

#[test]
fn format_contracts_reach_their_callers() {
    let Some(report) = verify(
        r#"
import csv
import http
import toml

def csv_limit() -> int64:
    ensures result == 67108864
    return csv.max_record_bytes()

def pool_size() -> int64:
    ensures 0 <= result and result <= 64
    return http.idle_connections()

def success(r: http.Response) -> bool:
    ensures result == (200 <= r.status and r.status < 300)
    return r.ok()

def empty_document() -> bool:
    ensures result
    return toml.is_valid("")
"#,
    ) else {
        return;
    };
    assert_eq!(report.functions, 4);
    assert!(
        report.proved() >= 4 && report.is_proved(),
        "{:#?}",
        report.obligations
    );
}

#[test]
fn format_calls_still_check_a_broken_trusted_postcondition() {
    for (module, body, bad) in [
        ("csv", "return csv.max_record_bytes()", "result < 0"),
        ("http", "return http.idle_connections()", "result < 0"),
        (
            "toml",
            "return 1 if toml.is_valid(\"\") else 0",
            "result == 0",
        ),
        (
            "regex",
            r#"match own regex.compile("a"):
        case Result.Ok(pattern):
            return pattern.count("aba")
        case Result.Err(_):
            return -1"#,
            "result < 0",
        ),
    ] {
        let source = format!(
            r#"import {module}

@trusted("exercise an incorrect promise")
def caller() -> int64:
    ensures {bad}
    {body}

def main():
    print(caller())
"#
        );
        let error = crate::run_source(&source).unwrap_err();
        assert_eq!(error.code, "AU4009", "{source} {error:?}");
        assert!(error.message.contains(bad), "{error:?}");
    }
}

// Public imports hide the raw regex searches. Exercise callers of the
// actual declarations, filling the missing host bodies with trusted stubs.
#[test]
fn regex_search_contracts_reach_their_callers() {
    let source = include_str!("../std/contracts/regex.au");
    let mut lines = source.lines().collect::<Vec<_>>();
    for item in crate::parse_source(source).unwrap().items.iter().rev() {
        let crate::ast::Item::Function(function) = item else {
            panic!("expected a host declaration")
        };
        lines.insert(function.contracts.last().unwrap().end_line, "    todo");
    }
    lines.push(
        r#"
def count(pattern: int64, text: str) -> int64:
    ensures result >= 0
    return __aura_count(pattern, text)

def split_size(pattern: int64, text: str) -> int64:
    ensures result > 0
    return len(__aura_split(pattern, text))

def lengths_size(pattern: int64, text: str) -> int64:
    ensures result > 0
    return len(__aura_split_lengths(pattern, text))

def packed_size(pattern: int64, text: str) -> int64:
    ensures result % 2 == 0
    return len(__aura_matches(pattern, text))
"#,
    );
    let Some(report) = verify(&lines.join("\n")) else {
        return;
    };
    assert!(
        report.proved() >= 4 && report.is_proved(),
        "{:#?}",
        report.obligations
    );
}

// The entry module may have the same name as a builtin without importing
// it. Its forwarding bodies must still have valid MIR in that namespace.
#[test]
fn format_module_names_do_not_require_self_imports() {
    let dir = std::env::temp_dir().join(format!("aura-format-names-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for module in ["json", "csv", "http", "regex", "toml", "xml", "yaml"] {
        let path = dir.join(format!("{module}.au"));
        let source = "def main():\n    print(42)\n";
        std::fs::write(&path, source).unwrap();
        let output = crate::run_path_with_source(&path, source)
            .unwrap_or_else(|error| panic!("{module}: {error:?}"));
        assert_eq!(output.stdout, "42\n");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn data_module_contracts_reach_callers() {
    let Some(report) = verify(
        r#"
import fs
import sqlite
import zip
import tar
import image
import tz
from time import DateTime

def readonly(flag: bool) -> bool:
    ensures result == flag
    return fs.Permissions.from_readonly(flag).readonly

def columns(row: sqlite.Row) -> int64:
    ensures result >= 0
    return row.len()

def column(row: sqlite.Row, name: str) -> int64 | None:
    ensures result is None or result >= 0
    return row.column_index(name)

def zip_read(stream: mut zip.EntryReader, count: int64):
    requires count >= 0
    _ = stream.read_all(count)

def tar_read(entry: mut tar.Entry, count: int64):
    requires count >= 0
    _ = entry.read_all(count)

def samples() -> int64:
    ensures result == 24
    return image.Image.new(2, 4, 3).pixels.len()

def offset(zone: tz.TimeZone, instant: DateTime) -> int64:
    ensures -93599 <= result and result <= 93599
    return zone.offset_seconds(instant)
"#,
    ) else {
        return;
    };
    for name in [
        "readonly", "columns", "column", "zip_read", "tar_read", "samples", "offset",
    ] {
        let function = report
            .function_reports
            .iter()
            .find(|function| function.name == name)
            .expect("caller in report");
        assert!(
            function.checks > 0 && function.status == FunctionStatus::Proved,
            "{name}: {:?} {:#?}",
            statuses(&report),
            report.obligations
        );
    }
}

// Bind the internal host namespace as the library's Aura source does.
// Public imports hide these functions.
fn data_host_program(module: &str, source: &str) -> crate::sema::Program {
    let parsed = crate::parse_source(source).unwrap();
    let mut namespace = crate::builtin_modules::builtin_module_namespace(&[module.to_string()])
        .expect("host namespace");
    crate::host_contracts::attach(&mut namespace);
    let mut registry = crate::builtin_modules::builtin_registry_for_imports(false);
    registry.insert(module.to_string(), namespace.clone().into());
    crate::sema::check_with_context(
        parsed,
        crate::sema::ModuleContext {
            module_name: "<main>".to_string(),
            imported_bindings: std::collections::BTreeMap::from([(
                module.to_string(),
                crate::sema::ImportedBinding::Module(namespace.into()),
            )]),
            module_registry: registry,
            is_entry_module: true,
        },
    )
    .unwrap()
}

#[test]
fn archive_host_contracts_bound_the_status_for_library_callers() {
    if !solver_available() {
        return;
    }
    for module in ["zip", "tar"] {
        let source = format!(
            r#"
import {module}

def status(handle: int64) -> int64:
    ensures 0 <= result and result <= 9
    return {module}.__aura_entry_read_all(handle, 64)[0]
"#
        );
        let program = data_host_program(module, &source);
        let report = crate::verify_program(&program, &Options::default()).unwrap();
        assert!(
            report
                .obligations
                .iter()
                .any(|obligation| obligation.kind == ObligationKind::Ensures
                    && obligation.status == Status::Proved),
            "{module}: {:#?}",
            report.obligations
        );
    }
}

#[test]
fn data_module_host_preconditions_trap_at_the_boundary() {
    for (module, call) in [
        ("fs", r#"__aura_set_permissions("", false, false, 1)"#),
        ("sqlite", r#"__aura_open("", -1)"#),
        ("zip", "__aura_entry_read_all(0, -1)"),
        ("tar", "__aura_entry_read_all(0, -1)"),
        ("image", "__aura_resize(list[uint8](), 1, 1, 1, 1, 1, -1)"),
        ("tz", "__aura_local(-1)"),
    ] {
        let source = format!("import {module}\n\ndef main():\n    _ = {module}.{call}\n");
        let program = data_host_program(module, &source);
        let error = crate::run_mir(&crate::mir::lower_implicit(&program))
            .expect_err("the host precondition fails");
        assert_eq!(error.code, "AU4009", "{module}: {error:?}");
        assert!(
            error.message.contains("`requires` clause failed"),
            "{error:?}"
        );
    }
}

#[test]
fn image_contract_example_proves_and_runs() {
    let source = include_str!("../../../examples/io/image_contracts.au");
    if let Some(report) = verify(source) {
        assert!(
            statuses(&report).contains(&"grayscale_samples proved 1/1".to_string()),
            "{:?}",
            statuses(&report)
        );
    }
    assert_eq!(crate::run_source(source).unwrap().stdout.trim(), "12");
}

#[test]
fn data_module_contracts_validate_at_the_native_boundary() {
    let program = crate::check_source(
        r#"
import fs
import sqlite
import zip
import tar
import image
import tz

def main():
    permissions = fs.Permissions.from_mode(420)
    print(permissions.mode is not None)
"#,
    )
    .unwrap();
    let mut module = crate::mir::lower_implicit(&program);
    crate::mir::validate_at_boundary(&mut module).expect("the data module contracts lower");
}

#[test]
fn simd_integer_lane_operators_check_each_lane_for_overflow() {
    // ADR-0285: an unbounded lane add stays a run-time check (it was
    // "proved 0 of 0"); bounded lanes prove, and the result lanes are exact.
    let Some(report) = verify(
        r#"
import simd

def add_lanes(a: simd.I64x4, b: simd.I64x4) -> simd.I64x4:
    return a + b

def small_sum(a: simd.I64x2, b: simd.I64x2) -> int64:
    requires 0 <= a.l0 and a.l0 <= 10 and 0 <= b.l0 and b.l0 <= 10
    requires 0 <= a.l1 and a.l1 <= 10 and 0 <= b.l1 and b.l1 <= 10
    ensures result == a.l0 + b.l0
    return (a + b).l0

def flipped(a: simd.I64x2) -> simd.I64x2:
    return -a
"#,
    ) else {
        return;
    };
    assert_eq!(
        statuses(&report),
        [
            "add_lanes runtime-checked 0/1",
            "small_sum proved 3/3",
            "flipped runtime-checked 0/1",
        ],
        "{:#?}",
        report.obligations
    );
}
