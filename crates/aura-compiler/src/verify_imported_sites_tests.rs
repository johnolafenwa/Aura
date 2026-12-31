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
        // The options of a plain `aura build`.
        let options = Options {
            prove_sites: true,
            sites_only: true,
            undecided_limit: Some(3),
            timeout_ms: 1_000,
            ..Options::default()
        };
        verify_module(&program, module, &options).map(|report| report.proved_sites)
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
