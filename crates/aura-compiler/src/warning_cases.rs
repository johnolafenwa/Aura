use super::*;
use crate::diag::DiagnosticSeverity;

#[test]
fn local_import_and_unreachable_warnings_are_shared_with_analysis() {
    let source =
        "import fs\r\ndef main() -> int32:\r\n    unused = 2\r\n    return 0\r\n    print(3)\r\n";
    let warnings = source_warnings(Path::new("main.au"), source);
    let codes = warnings
        .iter()
        .map(|warning| warning.code.as_str())
        .collect::<Vec<_>>();
    assert_eq!(codes, ["AU2200", "AU5001", "AU2201"]);
    assert!(warnings
        .iter()
        .all(|warning| warning.severity == DiagnosticSeverity::Warning));
    let unused = &warnings[1];
    assert_eq!(unused.edits[0].start, Span::new(3, 5));
    assert_eq!(unused.edits[0].end, Span::new(3, 11));
    assert_eq!(unused.edits[0].replacement, "_");
    let output = crate::analysis::analyze_source(source);
    assert_eq!(output.diagnostics.len(), warnings.len());
    for (actual, expected) in output.diagnostics.iter().zip(&warnings) {
        assert_eq!(actual.severity, 2);
        assert_eq!(actual.code, expected.code);
    }
    assert_eq!(output.diagnostics[1].end_character, 10);
    let fixed = source
        .replace("unused", "_")
        .replace("import fs\r\n", "")
        .replace("    print(3)\r\n", "");
    crate::check_source(&fixed).unwrap();
    assert!(source_warnings(Path::new("main.au"), &fixed).is_empty());
}

#[test]
fn allow_applies_to_one_code_on_one_line() {
    let source = "import fs as files  # allow(AU2200)\ndef main():\n    ignored = 2  # allow(AU5001)\n    warned = 3  # allow(AU2200)\n    print(42)\n";
    let warnings = source_warnings(Path::new("main.au"), source);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert_eq!(warnings[0].span, Some(Span::new(4, 5)));
}

#[test]
fn unreachable_warnings_stop_at_suite_boundaries() {
    let source = "def run(flag: bool) -> int32:
    if flag:
        return 1
        print(2)
        print(3)
    else:
        return 4
    return 5

def main():
    for _index in range(2):
        continue
        print(6)
    while false:
        break
        print(7)
    print(run(true))
";
    crate::check_source(source).unwrap();
    let warnings = source_warnings(Path::new("main.au"), source);
    assert_eq!(
        warnings
            .iter()
            .map(|d| (d.code.as_str(), d.span.unwrap().line))
            .collect::<Vec<_>>(),
        [("AU2201", 4), ("AU2201", 8), ("AU2201", 13), ("AU2201", 16)]
    );
}

#[test]
fn import_uses_ignore_comments_and_string_literals() {
    let source =
        "from io import Error as Failure\nimport fs\ndef main():\n    print(\"Failure\")  # fs\n";
    crate::check_source(source).unwrap();
    let warnings = source_warnings(Path::new("main.au"), source);
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    assert!(warnings.iter().all(|warning| warning.code == "AU2200"));
    let used = "import math as m\ndef main():\n    print(f\"{m.pi}\")\n";
    crate::check_source(used).unwrap();
    assert!(source_warnings(Path::new("main.au"), used).is_empty());
}

#[test]
fn checking_errors_do_not_invent_unused_names() {
    let source = "def main():\n    x = 2\n    print(broken(x))\n";
    assert!(crate::check_source(source).is_err());
    assert!(source_warnings(Path::new("main.au"), source).is_empty());
}

#[test]
fn a_use_in_a_loop_contract_keeps_the_binding() {
    let source = "def main():
    expected = 1
    while false:
        invariant expected == 1
        pass
    for _i in range(1):
        invariant expected == 1
        pass
";
    crate::check_source(source).unwrap();
    assert!(source_warnings(Path::new("main.au"), source).is_empty());
}

#[test]
fn checked_matches_and_managed_bindings_do_not_warn() {
    let source = include_str!("../tests/fixtures/check-pass/with_resource.au");
    let unused_handle = source.replace("print(file.read())", "pass");
    crate::check_source(&unused_handle).unwrap();
    assert!(source_warnings(Path::new("main.au"), &unused_handle).is_empty());
}

#[test]
fn typed_bindings_keep_contextual_typing() {
    let source = "def main():\n    unused: int32 = 2\n";
    let warnings = source_warnings(Path::new("main.au"), source);
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].edits.is_empty());
}

#[test]
fn generated_generator_bindings_are_not_source_locals() {
    let source = include_str!("../tests/fixtures/run-fail/generator_copy_trap.au");
    let warnings = source_warnings(Path::new("main.au"), source);
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[test]
fn a_bound_of_an_imported_function_is_not_an_unused_import() {
    let dir = std::env::temp_dir().join(format!("aura-imported-bound-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("smallest.au"),
        "public def is_first[T: Ord[T]](items: list[T], value: T) -> bool:\n    view item = items[0]\n    return not (item < value) and not (value < item)\n",
    )
    .unwrap();
    let main = dir.join("main.au");
    let source = "from smallest import is_first\n\ndef main():\n    print(is_first([1, 2], 1))\n";
    std::fs::write(&main, source).unwrap();
    crate::check_path(&main).unwrap();
    let warnings = source_warnings(&main, source);
    assert!(warnings.is_empty(), "{warnings:?}");
    let _ = std::fs::remove_dir_all(&dir);
}
