use super::*;

fn lint(source: &str) -> Vec<Diagnostic> {
    lint_source(source, &LintSettings::default())
}

fn lint_with(source: &str, changes: &[(&str, LintLevel)]) -> Vec<Diagnostic> {
    let mut settings = LintSettings::default();
    for (name, level) in changes {
        settings.set(name, *level).expect("known rule");
    }
    lint_source(source, &settings)
}

fn codes(findings: &[Diagnostic]) -> Vec<String> {
    findings
        .iter()
        .map(|finding| {
            let span = finding.span.expect("a lint finding has a place");
            format!("{} {}:{}", finding.code, span.line, span.column)
        })
        .collect()
}

fn fixed(source: &str, changes: &[(&str, LintLevel)]) -> String {
    let findings = lint_with(source, changes);
    apply_fixes(source, &findings).unwrap_or_else(|| source.to_string())
}

#[test]
fn a_clean_program_has_no_findings() {
    let source = "def double(value: int64) -> int64:\n    return value * 2\n\ndef main():\n    print(double(4))\n";
    assert!(lint(source).is_empty(), "{:?}", lint(source));
}

#[test]
fn a_program_that_does_not_check_reports_its_error_only() {
    let findings = lint("def main():\n    x: int64 = \"text\"\n    print(x)\n");
    assert_eq!(findings.len(), 1);
    assert!(lint_rule(&findings[0].code).is_none());
    assert_eq!(findings[0].severity, DiagnosticSeverity::Error);
}

#[test]
fn unused_imports_are_reported_and_removed() {
    let source = "import math\nimport json\nfrom math import sqrt, floor\n\ndef main():\n    print(math.pi)\n    print(sqrt(4.0))\n";
    let findings = lint(source);
    assert_eq!(codes(&findings), ["AU2200 2:1", "AU2200 3:24"]);
    assert_eq!(findings[0].message, "`import json` is never used");
    assert_eq!(
        findings[1].message,
        "`floor` imported from `math` is never used"
    );
    assert_eq!(findings[1].help, ["remove the name from the import"]);
    assert!(findings[1].edits.is_empty());
    assert_eq!(
        fixed(source, &[]),
        "import math\nfrom math import sqrt, floor\n\ndef main():\n    print(math.pi)\n    print(sqrt(4.0))\n"
    );
}

#[test]
fn a_wholly_unused_from_import_is_removed_and_aliases_count() {
    let source = "from math import sqrt as root\nfrom math import floor\n\ndef main():\n    print(root(9.0))\n";
    let findings = lint(source);
    assert_eq!(codes(&findings), ["AU2200 2:18"]);
    assert_eq!(findings[0].help, ["remove the import"]);
    assert_eq!(
        fixed(source, &[]),
        "from math import sqrt as root\n\ndef main():\n    print(root(9.0))\n"
    );
}

#[test]
fn an_import_used_only_inside_an_f_string_counts_as_used() {
    let source = "import math\n\ndef main():\n    print(f\"{math.pi}\")\n";
    assert!(lint(source).is_empty(), "{:?}", lint(source));
}

#[test]
fn a_multi_line_import_is_confirmed_before_it_is_reported() {
    let source =
        "from math import (\n    sqrt,\n    floor,\n)\n\ndef main():\n    print(sqrt(4.0))\n";
    let findings = lint(source);
    assert_eq!(codes(&findings), ["AU2200 3:5"]);
}

#[test]
fn unused_private_functions_are_reported_but_entry_points_are_not() {
    let source = concat!(
        "def helper() -> int64:\n    return 1\n\n",
        "def used() -> int64:\n    return 2\n\n",
        "def test_case():\n    pass\n\n",
        "def bench_case() -> None:\n    pass\n\n",
        "public def api() -> int64:\n    return 3\n\n",
        "def main():\n    print(used())\n",
    );
    let findings = lint(source);
    assert_eq!(codes(&findings), ["AU2271 1:5"]);
    assert_eq!(findings[0].message, "function `helper` is never used");
}

#[test]
fn unused_parameters_are_off_by_default_and_skip_stubs_and_underscores() {
    let source = concat!(
        "def scale(value: int64, factor: int64, _spare: int64) -> int64:\n    return value\n\n",
        "def stub(value: int64) -> None:\n    pass\n\n",
        "class Box:\n    size: int64\n    def grow(self, amount: int64) -> int64:\n        return self.size\n\n",
        "def main():\n    print(scale(1, 2, 3))\n    stub(1)\n    print(Box(size=1).grow(2))\n",
    );
    assert!(lint(source).is_empty(), "{:?}", lint(source));
    let findings = lint_with(source, &[("unused-parameter", LintLevel::Warn)]);
    assert_eq!(codes(&findings), ["AU2272 1:25", "AU2272 9:20"]);
    assert_eq!(findings[0].message, "parameter `factor` is never read");
}

#[test]
fn trait_and_impl_parameters_are_never_unused() {
    let source = concat!(
        "trait Greeter:\n    def greet(self, name: str) -> str\n\n",
        "class Plain:\n    tag: int64\n\n",
        "impl Greeter for Plain:\n    def greet(self, name: str) -> str:\n        return \"hi\"\n\n",
        "def main():\n    print(Plain(tag=1).greet(\"x\"))\n",
    );
    let findings = lint_with(source, &[("unused-parameter", LintLevel::Warn)]);
    assert!(findings.is_empty(), "{findings:?}");
}

#[test]
fn unreachable_code_points_at_the_first_dead_statement() {
    let source = concat!(
        "def first(values: list[int64]) -> int64:\n",
        "    for value in values:\n",
        "        if value > 2:\n",
        "            break\n",
        "            print(value)\n",
        "        continue\n",
        "        print(0)\n",
        "    return 0\n",
        "    print(1)\n\n",
        "def main():\n    print(first([1, 2, 3]))\n",
    );
    let findings = lint(source);
    assert_eq!(
        codes(&findings),
        ["AU2201 5:13", "AU2201 7:9", "AU2201 9:5"]
    );
    // The compiler finds these; `aura check` reports the same code.
    assert!(findings
        .iter()
        .all(|finding| finding.message == "unreachable statement"));
}

#[test]
fn bool_comparisons_are_rewritten_to_plain_tests() {
    let source = concat!(
        "def check(flag: bool, other: bool) -> int64:\n",
        "    if flag == true:\n        return 1\n",
        "    if flag != true:\n        return 2\n",
        "    if flag == false:\n        return 3\n",
        "    if flag and other != false:\n        return 4\n",
        "    if true == flag:\n        return 5\n",
        "    if false == flag:\n        return 6\n",
        "    return 0\n\n",
        "def main():\n    print(check(true, false))\n",
    );
    let findings = lint(source);
    assert_eq!(
        codes(&findings),
        [
            "AU2274 2:8",
            "AU2274 4:8",
            "AU2274 6:8",
            "AU2274 8:17",
            "AU2274 10:8",
            "AU2274 12:8"
        ]
    );
    assert_eq!(findings[0].message, "comparing with `true` is redundant");
    assert_eq!(findings[1].help, ["write `not flag`"]);
    assert_eq!(
        fixed(source, &[]),
        concat!(
            "def check(flag: bool, other: bool) -> int64:\n",
            "    if flag:\n        return 1\n",
            "    if not flag:\n        return 2\n",
            "    if not flag:\n        return 3\n",
            "    if flag and other:\n        return 4\n",
            "    if flag:\n        return 5\n",
            "    if not flag:\n        return 6\n",
            "    return 0\n\n",
            "def main():\n    print(check(true, false))\n",
        )
    );
}

#[test]
fn a_negated_compound_operand_is_parenthesized() {
    let source = "def check(a: int64) -> bool:\n    return (a > 1) == false\n\ndef main():\n    print(check(2))\n";
    let findings = lint(source);
    assert_eq!(findings[0].help, ["write `not ((a > 1))`"]);
}

#[test]
fn constant_conditions_are_reported_but_while_true_is_not() {
    let source = concat!(
        "def main():\n",
        "    if true:\n        print(1)\n",
        "    elif false:\n        print(2)\n",
        "    while false:\n        print(3)\n",
        "    mut count = 0\n",
        "    while true:\n        count += 1\n        if count > 2:\n            break\n",
        "    print(count)\n",
    );
    let findings = lint(source);
    assert_eq!(
        codes(&findings),
        ["AU2275 2:8", "AU2275 4:10", "AU2275 6:11"]
    );
    assert_eq!(findings[0].notes[0], "its body always runs");
    assert_eq!(findings[1].notes[0], "its body never runs");
}

#[test]
fn self_assignment_is_removed() {
    let source = "def main():\n    mut value = 1\n    value = value\n    print(value)\n";
    let findings = lint(source);
    assert_eq!(codes(&findings), ["AU2276 3:5"]);
    assert_eq!(
        fixed(source, &[]),
        "def main():\n    mut value = 1\n    print(value)\n"
    );
}

#[test]
fn plain_f_strings_lose_their_prefix() {
    let source =
        "def main():\n    print(f\"plain\")\n    print(f\"{1 + 1}\")\n    print(f\"{{braces}}\")\n";
    let findings = lint(source);
    assert_eq!(codes(&findings), ["AU2277 2:11", "AU2277 4:11"]);
    assert!(findings[1].edits.is_empty());
    assert!(fixed(source, &[]).starts_with("def main():\n    print(\"plain\")\n"));
}

#[test]
fn a_redundant_pass_is_removed() {
    let source = "def main():\n    pass\n    print(1)\n";
    let findings = lint(source);
    assert_eq!(codes(&findings), ["AU2278 2:5"]);
    assert_eq!(fixed(source, &[]), "def main():\n    print(1)\n");
}

#[test]
fn names_follow_the_naming_style() {
    let source = concat!(
        "class bad_box:\n    size: int64\n\n",
        "enum shade:\n    Light\n    dark_grey\n\n",
        "trait greets:\n    def hello(self) -> str\n\n",
        "type small_int = int64\n\n",
        "def MakeBox(SizeHint: int64) -> bad_box:\n    return bad_box(size=SizeHint)\n\n",
        "def main():\n",
        "    MAX_SIZE = 3\n",
        "    camelValue = MakeBox(MAX_SIZE)\n",
        "    for (Index, item) in enumerate([1]):\n        print(Index + item)\n",
        "    print(camelValue.size)\n",
        "    tone: small_int = 1\n",
        "    print(tone)\n",
        "    print(shade.Light)\n",
        "    print(shade.dark_grey)\n",
    );
    let findings = lint(source);
    let naming = findings
        .iter()
        .filter(|finding| finding.code == NAMING_CONVENTION)
        .map(|finding| finding.message.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        naming,
        [
            "class `bad_box` is not written in PascalCase",
            "enum `shade` is not written in PascalCase",
            "enum variant `dark_grey` is not written in PascalCase",
            "trait `greets` is not written in PascalCase",
            "type alias `small_int` is not written in PascalCase",
            "function `MakeBox` is not written in snake_case",
            "parameter `SizeHint` is not written in snake_case",
            "local `camelValue` is not written in snake_case",
            "loop variable `Index` is not written in snake_case",
        ]
    );
    let helps = findings
        .iter()
        .filter(|finding| finding.code == NAMING_CONVENTION)
        .map(|finding| finding.help[0].clone())
        .collect::<Vec<_>>();
    assert_eq!(helps[0], "rename it to `BadBox`");
    assert_eq!(helps[2], "rename it to `DarkGrey`");
    assert_eq!(helps[5], "rename it to `make_box`");
    assert_eq!(helps[7], "rename it to `camel_value`");
}

#[test]
fn todo_stubs_are_reported() {
    let source = "def later() -> int64:\n    todo\n\ndef main():\n    print(later())\n";
    let findings = lint(source);
    assert_eq!(codes(&findings), ["AU2280 2:5"]);
}

#[test]
fn unused_locals_come_from_the_editor_analysis() {
    let source = "def main():\n    spare = 1\n    _quiet = 2\n    print(3)\n";
    let findings = lint(source);
    assert_eq!(codes(&findings), ["AU5001 2:5"]);
    assert_eq!(findings[0].edits[0].applicability, "maybe-incorrect");
    assert_eq!(fixed(source, &[]), source);
}

#[test]
fn rules_inside_local_functions_and_lambdas_run() {
    let source = concat!(
        "def main():\n",
        "    def inner(flag: bool) -> int64:\n",
        "        if flag == true:\n            return 1\n",
        "        return 0\n",
        "    print(inner(true))\n",
    );
    assert_eq!(codes(&lint(source)), ["AU2274 3:12"]);
}

#[test]
fn a_comparison_of_a_value_that_can_be_none_is_kept() {
    let source = concat!(
        "def low(a: int64) -> bool | None:\n",
        "    return a < 1 if a >= 0 else None\n\n",
        "def main():\n",
        "    if low(0) == true:\n        print(1)\n",
        "    x = low(2)\n",
        "    if x != false:\n        print(2)\n",
        "    if true == x:\n        print(3)\n",
        "    same = low(1) == false\n",
        "    if x is not None and x == true:\n        print(4)\n",
        "    print(same == true)\n",
    );
    assert_eq!(codes(&lint(source)), ["AU2274 13:26", "AU2274 15:11"]);
}

#[test]
fn levels_turn_rules_off_and_make_them_errors() {
    let source = "import json\n\ndef main():\n    print(f\"x\")\n";
    assert_eq!(codes(&lint(source)), ["AU2200 1:1", "AU2277 4:11"]);
    let allowed = lint_with(source, &[("unused-import", LintLevel::Allow)]);
    assert_eq!(codes(&allowed), ["AU2277 4:11"]);
    let denied = lint_with(source, &[("AU2277", LintLevel::Deny)]);
    assert_eq!(denied[1].severity, DiagnosticSeverity::Error);
    assert_eq!(denied[0].severity, DiagnosticSeverity::Warning);
    assert!(denied[1]
        .notes
        .contains(&"`plain-fstring` is set to `deny`".to_string()));
    let all_off = lint_with(source, &[("all", LintLevel::Allow)]);
    assert!(all_off.is_empty());
    let warnings_denied = lint_with(source, &[("warnings", LintLevel::Deny)]);
    assert!(warnings_denied
        .iter()
        .all(|finding| finding.severity == DiagnosticSeverity::Error));
    let mut settings = LintSettings::default();
    settings.set("warnings", LintLevel::Deny).expect("valid");
    assert_eq!(settings.level(UNUSED_PARAMETER), LintLevel::Allow);
    assert_eq!(settings.level("AU9999"), LintLevel::Allow);
}

#[test]
fn an_unknown_rule_is_refused_with_the_rule_names() {
    let error = LintSettings::default()
        .set("no-such-rule", LintLevel::Warn)
        .expect_err("unknown rule");
    assert_eq!(error.code, INVALID_LINT_SETTINGS);
    assert_eq!(error.message, "there is no lint rule `no-such-rule`");
    assert!(error.help[0].contains("`unused-import`"));
}

#[test]
fn allow_decorators_and_comments_turn_rules_off_locally() {
    let source = concat!(
        "@allow(\"bool-comparison\")\n",
        "def check(flag: bool) -> bool:\n",
        "    return flag == true\n\n",
        "def other(flag: bool) -> bool:\n",
        "    # aura: allow(bool-comparison)\n",
        "    first = flag == true\n",
        "    second = flag == true  # aura: allow(\"all\")\n",
        "    third = flag == true\n",
        "    return first and second and third\n\n",
        "def main():\n    print(check(true))\n    print(other(true))\n",
    );
    assert_eq!(codes(&lint(source)), ["AU2274 9:13"]);
}

#[test]
fn a_code_comment_above_does_not_suppress() {
    let source =
        "def main():\n    flag = true  # aura: allow(bool-comparison)\n    print(flag == true)\n";
    assert_eq!(codes(&lint(source)), ["AU2274 3:11"]);
}

#[test]
fn allow_comment_names_are_parsed_loosely() {
    assert_eq!(
        allow_comment_names("x = 1  # aura: allow(a, \"b\")"),
        ["a", "b"]
    );
    assert!(allow_comment_names("x = 1").is_empty());
    assert!(allow_comment_names("# note").is_empty());
    assert!(allow_comment_names("# aura: deny(a)").is_empty());
    assert!(allow_comment_names("# aura: allow(a").is_empty());
}

#[test]
fn the_manifest_lint_section_sets_levels() {
    let manifest = Path::new("Aura.toml");
    let settings = LintSettings::from_manifest(
        manifest,
        "[package]\nname = \"demo\"\n\n[lint]\nallow = [\"naming-convention\"]\nwarn = [\"unused-parameter\"]\ndeny = [\"AU2200\"]\n",
    )
    .expect("valid section");
    assert_eq!(settings.level(NAMING_CONVENTION), LintLevel::Allow);
    assert_eq!(settings.level(UNUSED_PARAMETER), LintLevel::Warn);
    assert_eq!(settings.level(UNUSED_IMPORT), LintLevel::Deny);
    assert_eq!(settings.manifest.as_deref(), Some(manifest));
    let plain =
        LintSettings::from_manifest(manifest, "[package]\nname = \"demo\"\n").expect("no section");
    assert_eq!(plain.levels, LintSettings::default().levels);
    for bad in [
        "[lint]\nallow = [\"nope\"]\n",
        "[lint]\nsilence = [\"unused-import\"]\n",
        "[lint\n",
    ] {
        let error = LintSettings::from_manifest(manifest, bad).expect_err("invalid section");
        assert_eq!(error.code, INVALID_LINT_SETTINGS);
        assert!(error
            .message
            .starts_with("invalid `[lint]` section in `Aura.toml`"));
    }
}

#[test]
fn settings_are_read_from_the_nearest_manifest() {
    let root = std::env::temp_dir().join(format!("aura-lint-settings-{}", std::process::id()));
    let source_dir = root.join("src");
    fs::create_dir_all(&source_dir).expect("temp dirs");
    fs::write(
        root.join("Aura.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[lint]\ndeny = [\"all\"]\n",
    )
    .expect("manifest");
    let settings = LintSettings::for_path(&source_dir.join("main.au")).expect("settings");
    assert_eq!(settings.level(UNUSED_PARAMETER), LintLevel::Deny);
    fs::write(root.join("Aura.toml"), "[lint]\nallow = 3\n").expect("manifest");
    assert!(LintSettings::for_path(&source_dir.join("main.au")).is_err());
    fs::remove_dir_all(&root).expect("cleanup");
    let lonely = std::env::temp_dir()
        .join(format!("aura-lint-none-{}", std::process::id()))
        .join("x")
        .join("y.au");
    let settings = LintSettings::for_path(&lonely).expect("defaults");
    assert_eq!(settings.level(UNUSED_IMPORT), LintLevel::Warn);
    let relative = LintSettings::for_path(Path::new("main.au")).expect("relative path");
    assert_eq!(relative.level(UNUSED_PARAMETER), LintLevel::Allow);
}

#[test]
fn fixes_skip_overlaps_bad_places_and_suggestions() {
    let mut first = Diagnostic::coded("AU2277", "one");
    first = first.with_edit(Span::new(1, 1), Span::new(1, 3), "X");
    let mut second = Diagnostic::coded("AU2277", "two");
    second = second.with_edit(Span::new(1, 2), Span::new(1, 4), "Y");
    let mut far = Diagnostic::coded("AU2277", "far");
    far = far.with_edit(Span::new(9, 1), Span::new(9, 2), "Z");
    let mut backwards = Diagnostic::coded("AU2277", "backwards");
    backwards = backwards.with_edit(Span::new(1, 4), Span::new(1, 3), "W");
    let mut suggested = Diagnostic::coded("AU5001", "maybe");
    suggested = suggested.with_edit(Span::new(1, 5), Span::new(1, 5), "_");
    suggested.edits[0].applicability = "maybe-incorrect".to_string();
    assert_eq!(
        apply_fixes("abcdef\n", &[first, second, far, backwards, suggested]).as_deref(),
        Some("Xcdef\n")
    );
    assert_eq!(apply_fixes("abc\n", &[]), None);
}

#[test]
fn rule_lookup_and_name_helpers() {
    assert_eq!(
        lint_rule("unused-import").map(|rule| rule.code),
        Some("AU2200")
    );
    assert_eq!(lint_rule("AU2280").map(|rule| rule.name), Some("todo-stub"));
    assert!(lint_rule("nope").is_none());
    assert!(is_lint_name("plain-fstring"));
    assert!(!is_lint_name("AU2277"));
    assert_eq!(LintLevel::Deny.name(), "deny");
    assert!(is_snake_case("_"));
    assert!(is_snake_case("__private_2"));
    assert!(!is_snake_case("Camel"));
    assert!(is_pascal_case("Http2Server"));
    assert!(!is_pascal_case("Http_Server"));
    assert!(is_upper_snake_case("MAX_2"));
    assert!(!is_upper_snake_case("Max"));
    assert_eq!(restyle("HTTPServer", "snake_case"), "httpserver");
    assert_eq!(restyle("_myValue", "snake_case"), "_my_value");
    assert_eq!(restyle("my_type", "PascalCase"), "MyType");
    assert_eq!(split_words("a__b"), ["a", "b"]);
}

#[test]
fn every_rule_has_a_registered_code() {
    let mut seen = BTreeSet::new();
    for rule in LINT_RULES {
        assert!(seen.insert(rule.code), "duplicate {}", rule.code);
        assert!(
            crate::diag::DIAGNOSTIC_CODE_REGISTRY
                .iter()
                .any(|entry| entry.code == rule.code),
            "{} is not in the registry",
            rule.code
        );
        assert!(is_lint_name(rule.name));
    }
}

#[test]
fn the_parsed_module_entry_point_runs_the_fixed_rules() {
    let source = "import json\n\ndef main():\n    print(f\"x\")\n";
    let module = crate::parse_source(source).expect("parses");
    assert_eq!(codes(&lint_parsed_module(source, &module)), ["AU2277 4:11"]);
}

#[test]
fn top_level_statements_and_methods_are_linted() {
    let source = concat!(
        "class Counter:\n",
        "    value: int64\n",
        "    def bump(self) -> int64:\n",
        "        if (self.value == 0) == false:\n",
        "            return 0\n",
        "        return self.value + 1\n\n",
        "flag = true\n",
        "if flag == true:\n",
        "    print(Counter(value=1).bump())\n",
    );
    let findings = lint(source);
    assert!(
        codes(&findings).contains(&"AU2274 9:4".to_string()),
        "{findings:?}"
    );
}

#[test]
fn the_allow_decorator_accepts_lint_names() {
    let source = "@allow(\"naming-convention\")\ndef MakeIt() -> int64:\n    return 1\n\ndef main():\n    print(MakeIt())\n";
    assert!(lint(source).is_empty(), "{:?}", lint(source));
    let error = crate::check_source("@allow(\"nonsense\")\ndef f() -> int64:\n    return 1\n")
        .expect_err("unknown lint");
    assert!(error.help[0].contains("`naming-convention`"), "{error:?}");
}

#[test]
fn every_statement_form_is_walked() {
    let source = concat!(
        "class Cell:\n",
        "    value: int64\n\n",
        "def main():\n",
        "    mut cells = [Cell(value=1)]\n",
        "    cells[0].value = 2\n",
        "    mut grid = [0, 1]\n",
        "    grid[0] = 3\n",
        "    (left, right) = (1, 2)\n",
        "    assert left < right, f\"plain\"\n",
        "    view first = grid[0:1]\n",
        "    print(first[0])\n",
        "    match left:\n",
        "        case 1 if right > 0:\n",
        "            print(1)\n",
        "        case _:\n",
        "            print(2)\n",
        "    for (Index, item) in enumerate(grid):\n",
        "        print(Index + item)\n",
        "    print(cells[0].value)\n",
    );
    let findings = lint(source);
    let found = codes(&findings);
    assert!(found.contains(&"AU2277 10:26".to_string()), "{findings:?}");
    assert!(
        found.iter().any(|code| code.starts_with("AU2279 18:")),
        "{findings:?}"
    );
}

#[test]
fn a_real_file_is_linted_with_its_package_settings() {
    let root = std::env::temp_dir().join(format!("aura-lint-file-{}", std::process::id()));
    fs::create_dir_all(&root).expect("temp dir");
    fs::write(
        root.join("Aura.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2026\"\n\n[lint]\nallow = [\"plain-fstring\"]\n",
    )
    .expect("manifest");
    fs::create_dir_all(root.join("src")).expect("src dir");
    let path = root.join("src").join("main.au");
    let source = "import json\n\ndef main():\n    print(f\"x\")\n";
    fs::write(&path, source).expect("source");
    let settings = LintSettings::for_path(&path).expect("settings");
    assert_eq!(
        codes(&lint_path_source(&path, source, &settings)),
        ["AU2200 1:1"]
    );
    fs::remove_dir_all(&root).expect("cleanup");
}

#[test]
fn names_are_found_past_partial_matches() {
    let source = "def main():\n    xValue_x = 1\n    xValue = xValue_x\n    print(xValue)\n";
    let findings = lint(source);
    assert_eq!(codes(&findings), ["AU2279 2:5", "AU2279 3:5"]);
    let linter = Linter::new("def ab_cd(ab: int64) -> None:\n");
    assert_eq!(linter.name_span(Span::new(1, 1), "ab"), Span::new(1, 11));
    assert_eq!(linter.name_span(Span::new(1, 1), "zz"), Span::new(1, 1));
    assert_eq!(linter.line(0), "");
}

#[test]
fn with_blocks_and_aliased_imports_are_handled() {
    let source = concat!(
        "from math import sqrt as root, floor\n\n",
        "def main():\n",
        "    with group = TaskGroup():\n",
        "        if true:\n",
        "            print(root(4.0))\n",
    );
    let findings = lint(source);
    assert_eq!(codes(&findings), ["AU2200 1:32", "AU2275 5:12"]);
}

#[test]
fn compiler_warnings_appear_once_under_the_compiler_codes() {
    let source = concat!(
        "import json\n",
        "from math import sqrt, floor\n\n",
        "def sign(value: int64) -> int64:\n",
        "    if value < 0:\n",
        "        return -1\n",
        "    else:\n",
        "        return 1\n",
        "    print(value)\n\n",
        "def main():\n",
        "    unused = 3\n",
        "    print(sqrt(4.0))\n",
        "    print(sign(2))\n",
    );
    let findings = lint(source);
    assert_eq!(
        codes(&findings),
        ["AU2200 1:1", "AU2200 2:24", "AU2201 9:5", "AU5001 12:5"]
    );
    // `aura check` reports the same findings with the same codes, so a
    // tool that reads both sees each finding under one code.
    let mut compiler = crate::warnings::source_warnings(Path::new("__dup__.au"), source)
        .iter()
        .map(|warning| {
            let span = warning.span.unwrap();
            format!("{} {}:{}", warning.code, span.line, span.column)
        })
        .collect::<Vec<_>>();
    compiler.sort();
    assert_eq!(compiler, codes(&findings));
}

#[test]
fn one_comment_silences_a_warning_in_check_and_lint() {
    let source = concat!(
        "import json  # aura: allow(unused-import)\n",
        "import fs  # allow(AU2200)\n",
        "# aura: allow(AU5001)\n",
        "def main():\n",
        "    flag = true\n",
        "    unused = 3\n",
        "    if flag == true:  # allow(AU2274)\n",
        "        print(stop())\n",
        "\n",
        "@allow(\"unreachable-code\")\n",
        "def stop() -> int64:\n",
        "    return 1\n",
        "    print(2)\n",
    );
    let findings = lint(source);
    assert_eq!(codes(&findings), ["AU5001 6:5"]);
    let compiler = crate::warnings::source_warnings(Path::new("__allow__.au"), source)
        .iter()
        .map(|warning| warning.code.clone())
        .collect::<Vec<_>>();
    assert_eq!(compiler, ["AU5001"]);
}

#[test]
fn a_package_lint_table_turns_compiler_warnings_off() {
    let root = std::env::temp_dir().join(format!("aura-lint-allow-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        root.join("Aura.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2026\"\n\n[lint]\nallow = [\"unused-import\"]\n",
    )
    .unwrap();
    let entry = root.join("src").join("main.au");
    let source = "import json\n\ndef main():\n    unused = 1\n";
    std::fs::write(&entry, source).unwrap();
    let codes = crate::warnings::source_warnings(&entry, source)
        .iter()
        .map(|warning| warning.code.clone())
        .collect::<Vec<_>>();
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(codes, ["AU5001"]);
}
