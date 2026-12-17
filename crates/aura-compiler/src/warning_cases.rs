use super::*;

#[test]
fn local_import_and_unreachable_warnings_are_shared_with_analysis() {
    let source = "import fs\r\ndef main() -> int32:\r\n    unused = 2\r\n    return 0\r\n    print(3)\r\n";
    let warnings = source_warnings(Path::new("main.au"), source);
    let codes = warnings.iter().map(|warning| warning.code.as_str()).collect::<Vec<_>>();
    assert_eq!(codes, ["AU2200", "AU5001", "AU2201"]);
    assert!(warnings.iter().all(|warning| warning.severity == DiagnosticSeverity::Warning));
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
    let fixed = source.replace("unused", "_").replace("import fs\r\n", "").replace("    print(3)\r\n", "");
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
