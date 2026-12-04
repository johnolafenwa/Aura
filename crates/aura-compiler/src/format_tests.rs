use std::path::{Path, PathBuf};

use super::{format_source, verify, FormatError, LINE_WIDTH};
use crate::lexer::lex;

fn format(source: &str) -> String {
    match format_source(source) {
        Ok(formatted) => formatted,
        Err(FormatError::Syntax(error)) => panic!("syntax error: {}", error.message),
        Err(FormatError::Unstable(message)) => panic!("{message}"),
    }
}

fn assert_formats(source: &str, expected: &str) {
    let formatted = format(source);
    assert_eq!(formatted, expected, "formatted output differs");
    assert_eq!(
        format(&formatted),
        formatted,
        "formatting is not idempotent"
    );
}

fn collect_sources(directory: &Path, extension: &str, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_sources(&path, extension, found);
        } else if path.extension().and_then(|value| value.to_str()) == Some(extension) {
            found.push(path);
        }
    }
}

fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every ```aura block in a Markdown page that is a complete program.
fn aura_blocks(markdown: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut current: Option<String> = None;
    for line in markdown.lines() {
        match current.as_mut() {
            Some(block) if line.trim_start().starts_with("```") => {
                blocks.push(std::mem::take(block));
                current = None;
            }
            Some(block) => {
                block.push_str(line);
                block.push('\n');
            }
            None if line.trim() == "```aura" => current = Some(String::new()),
            None => {}
        }
    }
    blocks
}

fn assert_stable(label: &str, source: &str) {
    let formatted = match format_source(source) {
        Ok(formatted) => formatted,
        Err(FormatError::Syntax(_)) => return,
        Err(FormatError::Unstable(message)) => panic!("{label}: {message}"),
    };
    let again = format_source(&formatted).unwrap_or_else(|_| panic!("{label}: reformat failed"));
    assert_eq!(again, formatted, "{label}: formatting is not idempotent");
}

#[test]
fn every_example_and_tutorial_program_formats_idempotently() {
    let root = repository_root();
    let mut sources = Vec::new();
    collect_sources(&root.join("examples"), "au", &mut sources);
    assert!(sources.len() > 50, "expected the example corpus");
    for path in &sources {
        let source = std::fs::read_to_string(path).unwrap();
        let label = path.display().to_string();
        let formatted =
            format_source(&source).unwrap_or_else(|_| panic!("{label}: example must format"));
        let again = format_source(&formatted).unwrap();
        assert_eq!(again, formatted, "{label}: formatting is not idempotent");
    }
    let mut pages = Vec::new();
    collect_sources(&root.join("docs/manual"), "md", &mut pages);
    collect_sources(&root.join("docs/book"), "md", &mut pages);
    for page in &pages {
        let markdown = std::fs::read_to_string(page).unwrap();
        for (position, block) in aura_blocks(&markdown).iter().enumerate() {
            assert_stable(&format!("{} block {position}", page.display()), block);
        }
    }
}

#[test]
fn every_compiler_fixture_that_parses_formats_idempotently() {
    let mut sources = Vec::new();
    collect_sources(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests"),
        "au",
        &mut sources,
    );
    assert!(sources.len() > 500, "expected the fixture corpus");
    for path in &sources {
        let source = std::fs::read_to_string(path).unwrap();
        assert_stable(&path.display().to_string(), &source);
    }
}

#[test]
fn indentation_becomes_four_spaces_per_level() {
    assert_formats(
        "def main() -> int32:\n  if true:\n        print(1)\n  return 0\n",
        "def main() -> int32:\n    if true:\n        print(1)\n    return 0\n",
    );
}

#[test]
fn spacing_follows_operators_commas_and_colons() {
    assert_formats(
        "def f(a:int32,b:int32=2)->int32:\n    x=a+b*-a\n    y = f( a , b = 3 )\n    z={ 'k' :x }\n    return x**2\n",
        "def f(a: int32, b: int32 = 2) -> int32:\n    x = a + b * -a\n    y = f(a, b=3)\n    z = {'k': x}\n    return x ** 2\n",
    );
}

#[test]
fn spacing_distinguishes_slices_type_parameters_and_keyword_names() {
    assert_formats(
        "trait Show:\n    def show(self) -> str\n\n\ndef first[T : Show](items: list[T]) -> list[T]:\n    print(items [1 : 2])\n    print(items[ : -1])\n    return items\n",
        "trait Show:\n    def show(self) -> str\n\n\ndef first[T: Show](items: list[T]) -> list[T]:\n    print(items[1:2])\n    print(items[:-1])\n    return items\n",
    );
    assert_formats(
        "trait Twice[T]:\n    def twice(self) -> T\n\n\nclass Box[T]:\n    value: T\n\n\nimpl [T] Twice[T] for Box[T]:\n    def twice(self) -> T:\n        return self.value\n",
        "trait Twice[T]:\n    def twice(self) -> T\n\n\nclass Box[T]:\n    value: T\n\n\nimpl[T] Twice[T] for Box[T]:\n    def twice(self) -> T:\n        return self.value\n",
    );
    assert_formats(
        "class Celsius:\n    value: int32\n\n    def from (value: int32) -> Celsius:\n        return Celsius(value = value)\n",
        "class Celsius:\n    value: int32\n\n    def from(value: int32) -> Celsius:\n        return Celsius(value=value)\n",
    );
}

#[test]
fn spacing_keeps_a_slice_after_a_comma_apart_from_it() {
    assert_formats(
        "def main() -> None:\n    mut grid = Array[int32].zeros([3, 4])\n    print(grid[1,:])\n    print(grid[ : : 2 , 1 : 3])\n    grid[0 ,  ::-1]=grid[1, : ]\n    pair = {'k' : grid[:,0]}\n",
        "def main() -> None:\n    mut grid = Array[int32].zeros([3, 4])\n    print(grid[1, :])\n    print(grid[::2, 1:3])\n    grid[0, ::-1] = grid[1, :]\n    pair = {'k': grid[:, 0]}\n",
    );
}

#[test]
fn spacing_keeps_function_types_lambdas_and_captures_readable() {
    assert_formats(
        "def main() -> None:\n    factor: int32 = 2\n    scale: def (int32)->int32 = lambda [own factor] value : value*factor\n    print(scale (3) if true else 0)\n",
        "def main() -> None:\n    factor: int32 = 2\n    scale: def(int32) -> int32 = lambda [own factor] value: value * factor\n    print(scale(3) if true else 0)\n",
    );
}

#[test]
fn blank_lines_are_capped_and_declarations_get_two() {
    assert_formats(
        "\n\nimport math\nimport text\n\n\n\n\nx: int32 = 1\ndef helper() -> int32:\n\n    a = 1\n\n\n\n    return a\n# about main\ndef main() -> int32:\n    return helper()\n\n\n\n",
        "import math\nimport text\n\n\nx: int32 = 1\n\n\ndef helper() -> int32:\n    a = 1\n\n    return a\n\n\n# about main\ndef main() -> int32:\n    return helper()\n",
    );
}

#[test]
fn statements_after_a_declaration_are_separated_by_two_blank_lines() {
    assert_formats(
        "def helper() -> int32:\n    return 1\nprint(helper())\n# trailing note\n",
        "def helper() -> int32:\n    return 1\n\n\nprint(helper())\n# trailing note\n",
    );
}

#[test]
fn empty_and_comment_only_sources_format() {
    assert_formats("", "");
    assert_formats("\n\n   \n", "");
    assert_formats("# only a comment   \n\n\n", "# only a comment\n");
}

#[test]
fn a_line_that_fits_is_joined() {
    assert_formats(
        "def main() -> None:\n    total = max(\n        1,\n        2\n    )\n    print(\n        total\n    )\n",
        "def main() -> None:\n    total = max(1, 2)\n    print(total)\n",
    );
}

#[test]
fn a_long_line_breaks_its_outermost_bracket_first() {
    let source = "def main() -> None:\n    print(combine(first_value_name, second_value_name), combine(third_value_name, fourth_value))\n";
    assert_formats(
        source,
        "def main() -> None:\n    print(\n        combine(first_value_name, second_value_name),\n        combine(third_value_name, fourth_value),\n    )\n",
    );
}

#[test]
fn reflow_repeats_inward_until_lines_fit() {
    let source = "def main() -> None:\n    print(combine(first_value_name_that_is_long, second_value_name_that_is_long, third_value_name_long))\n";
    assert_formats(
        source,
        "def main() -> None:\n    print(\n        combine(\n            first_value_name_that_is_long,\n            second_value_name_that_is_long,\n            third_value_name_long,\n        )\n    )\n",
    );
}

#[test]
fn a_signature_breaks_its_parameters_before_its_result_type() {
    let source = "def dispatch(request_value: Request, registry_value: dict[str, Tool]) -> Result[Answer, Error]:\n    pass\n";
    assert_formats(
        source,
        "def dispatch(\n    request_value: Request,\n    registry_value: dict[str, Tool],\n) -> Result[Answer, Error]:\n    pass\n",
    );
}

#[test]
fn only_a_signature_prefers_its_parameters_over_its_result_type() {
    let source = "def main() -> None:\n    handler: def(int64) -> None = lambda [mut profile] amount: profile.add_visits(amount + 1)\n";
    assert_formats(
        source,
        "def main() -> None:\n    handler: def(int64) -> None = lambda [mut profile] amount: profile.add_visits(\n        amount + 1\n    )\n",
    );
}

#[test]
fn a_line_without_brackets_stays_long() {
    let long_name = "a".repeat(LINE_WIDTH);
    let source = format!("{long_name} = 1\n");
    assert_formats(&source, &source);
}

#[test]
fn deep_nesting_breaks_level_by_level() {
    let mut expression = "value".to_string();
    for level in 0..30 {
        expression = format!("wrap{level}({expression}, {level})");
    }
    let source = format!("def main() -> None:\n    print({expression})\n");
    let formatted = format(&source);
    assert_eq!(format(&formatted), formatted);
    assert!(formatted.lines().count() > 30);
    for line in formatted.lines() {
        assert!(
            line.trim_start().len() <= LINE_WIDTH,
            "line too long: {line}"
        );
    }
}

#[test]
fn comments_stay_on_their_lines() {
    assert_formats(
        "# heading\nimport math   \n\n\ndef main() -> None:\n        # first comment in body\n        x = 1    # trailing\n        # before return\n        print(x)\n    # dedented comment\n",
        "# heading\nimport math\n\n\ndef main() -> None:\n    # first comment in body\n    x = 1  # trailing\n    # before return\n    print(x)\n    # dedented comment\n",
    );
}

#[test]
fn a_comment_inside_brackets_keeps_the_list_exploded() {
    assert_formats(
        "def main() -> None:\n    values = [1,   # one\n        # the second\n        2,\n        3]\n    print(max(1, 2  # pick\n    ))\n",
        "def main() -> None:\n    values = [\n        1,  # one\n        # the second\n        2,\n        3,\n    ]\n    print(\n        max(\n            1,\n            2,  # pick\n        )\n    )\n",
    );
    assert_formats(
        "def main() -> None:\n    print(len([  # empty\n    ]))\n",
        "def main() -> None:\n    print(\n        len(\n            [  # empty\n            ]\n        )\n    )\n",
    );
    assert_formats(
        "def main() -> None:\n    print(max(1,\n        2\n        # closing note\n    ))\n",
        "def main() -> None:\n    print(\n        max(\n            1,\n            2,\n            # closing note\n        )\n    )\n",
    );
}

#[test]
fn a_comment_that_cannot_move_keeps_the_original_lines() {
    let source = "def main() -> None:\n  print(max(1, 2)  # after call\n    + 3)\n";
    assert_formats(
        source,
        "def main() -> None:\n    print(max(1, 2)  # after call\n      + 3)\n",
    );
}

#[test]
fn string_literals_are_copied_byte_for_byte() {
    let source = "def main() -> None:\n  text = \"\"\"line one   \n\tindented with a tab  \n    \"\"\"\n  print(text, 'single  quoted', r\"raw\\d\", f\"{text}  {1+2}\")\n";
    assert_formats(
        source,
        "def main() -> None:\n    text = \"\"\"line one   \n\tindented with a tab  \n    \"\"\"\n    print(text, 'single  quoted', r\"raw\\d\", f\"{text}  {1+2}\")\n",
    );
}

#[test]
fn docstrings_keep_their_bytes_when_the_body_is_reindented() {
    let source = "def main() -> None:\n  '''Docstring   \n     keeps this indentation\n  '''\n  print(\"\"\"a\n  b\"\"\", 1)\n";
    assert_formats(
        source,
        "def main() -> None:\n    '''Docstring   \n     keeps this indentation\n  '''\n    print(\"\"\"a\n  b\"\"\", 1)\n",
    );
}

#[test]
fn a_block_match_inside_brackets_keeps_its_layout() {
    let source = "def emit(value: int32) -> None:\n  print(value)\n\n\ndef main() -> None:\n  value: int32 = 1\n  emit(match value:\n      case 1: 10   \n      case _: 20)\n";
    assert_formats(
        source,
        "def emit(value: int32) -> None:\n    print(value)\n\n\ndef main() -> None:\n    value: int32 = 1\n    emit(match value:\n        case 1: 10\n        case _: 20)\n",
    );
}

#[test]
fn line_endings_and_byte_order_marks_are_normalized() {
    assert_formats(
        "\u{feff}x: int32 = 1\r\nprint(x)",
        "x: int32 = 1\nprint(x)\n",
    );
}

#[test]
fn numbers_and_durations_keep_their_spelling() {
    assert_formats(
        "def main() -> None:\n    print(0xFF, 1_000, 1.5e-3, 2E+2, 10ms, 3s, 2m)\n",
        "def main() -> None:\n    print(0xFF, 1_000, 1.5e-3, 2E+2, 10ms, 3s, 2m)\n",
    );
}

#[test]
fn invalid_source_is_a_syntax_error() {
    assert!(matches!(
        format_source("def main(:\n"),
        Err(FormatError::Syntax(_))
    ));
    assert!(matches!(
        format_source("x = \"open\n"),
        Err(FormatError::Syntax(_))
    ));
}

#[test]
fn the_token_guard_rejects_changed_output() {
    let original = lex("print(1)\n").unwrap();
    assert!(verify(&original, "print(1)\n").is_ok());
    for (output, expected) in [
        ("print(2)\n", "changes the token stream at formatted line 1"),
        (
            "print(1)\nprint(1)\n",
            "changes the token stream at formatted line 2",
        ),
        ("print(1\n", "does not lex"),
        ("print(1))\n", "does not lex"),
        ("print(1) 2\n", "does not parse"),
    ] {
        match verify(&original, output) {
            Err(FormatError::Unstable(message)) => {
                assert!(message.contains(expected), "{output:?}: {message}");
                assert!(message.contains("the source was left unchanged"));
            }
            other => panic!("{output:?}: expected a guard failure, got {other:?}"),
        }
    }
}

#[test]
fn the_token_guard_ignores_trailing_commas_except_one_element_tuples() {
    let original = lex("print([1, 2], (3, 4))\n").unwrap();
    assert!(verify(&original, "print([1, 2,], (3, 4,),)\n").is_ok());
    let tuple = lex("x = (1,)\n").unwrap();
    assert!(matches!(
        verify(&tuple, "x = (1)\n"),
        Err(FormatError::Unstable(message)) if message.contains("changes the token stream")
    ));
    assert!(verify(&tuple, "x = (\n    1,\n)\n").is_ok());
}

#[test]
fn a_magic_trailing_comma_keeps_a_list_exploded() {
    assert_formats(
        "def main() -> None:\n    values = [1, 2,]\n    pair = (1,)\n    print(values, pair, max(3, 4,),)\n",
        "def main() -> None:\n    values = [\n        1,\n        2,\n    ]\n    pair = (1,)\n    print(\n        values,\n        pair,\n        max(\n            3,\n            4,\n        ),\n    )\n",
    );
}

#[test]
fn a_comprehension_never_gains_a_trailing_comma() {
    let source = "def main() -> None:\n    pairs = [(1, 2)]\n    print([first_value_name + second_value_name for first_value_name, second_value_name in pairs])\n";
    assert_formats(
        source,
        "def main() -> None:\n    pairs = [(1, 2)]\n    print(\n        [\n            first_value_name + second_value_name for first_value_name, second_value_name in pairs\n        ]\n    )\n",
    );
}

#[test]
fn a_parenthesized_lambda_stays_one_element_when_it_breaks() {
    let source = "def main():\n    callback: def(int64, int64) -> int64 = (lambda first_parameter, second_parameter: first_parameter + second_parameter)\n    print(callback(1, 2))\n";
    let expected = "def main():\n    callback: def(int64, int64) -> int64 = (\n        lambda first_parameter, second_parameter: first_parameter + second_parameter\n    )\n    print(callback(1, 2))\n";
    assert_formats(source, expected);
    crate::check_source(expected)
        .unwrap_or_else(|error| panic!("formatted lambda should check: {}", error.message));
}

#[test]
fn lambda_parameter_commas_do_not_separate_list_elements() {
    let source = "def main():\n    print(apply_both(lambda left_value, right_value: left_value + right_value, first_input, second_input))\n    table = {\"first_entry_name\": lambda first, second: lambda third, fourth: first, \"second_entry_name\": 1}\n";
    assert_formats(
        source,
        "def main():\n    print(\n        apply_both(\n            lambda left_value, right_value: left_value + right_value,\n            first_input,\n            second_input,\n        )\n    )\n    table = {\n        \"first_entry_name\": lambda first, second: lambda third, fourth: first,\n        \"second_entry_name\": 1,\n    }\n",
    );
    // A one-element tuple that holds a lambda keeps its comma and its layout.
    assert_formats(
        "def main():\n    pair = (lambda first, second: first,)\n",
        "def main():\n    pair = (lambda first, second: first,)\n",
    );
    // A field named `lambda` does not start a parameter list.
    assert_formats(
        "def main():\n    print(holder.lambda, first_value_name_that_is_long, second_value_name_that_is_long_too)\n",
        "def main():\n    print(\n        holder.lambda,\n        first_value_name_that_is_long,\n        second_value_name_that_is_long_too,\n    )\n",
    );
}

#[test]
fn the_token_guard_does_not_count_lambda_parameter_commas_as_tuple_commas() {
    for (source, changed) in [
        (
            "x = (lambda a, b: a + b)\n",
            "x = (\n    lambda a, b: a + b,\n)\n",
        ),
        (
            "x = (lambda a: lambda b, c: a)\n",
            "x = (lambda a: lambda b, c: a,)\n",
        ),
        (
            "x = (lambda [a, b] c, *, d: c)\n",
            "x = (lambda [a, b] c, *, d: c,)\n",
        ),
    ] {
        let original = lex(source).unwrap();
        assert!(
            matches!(
                verify(&original, changed),
                Err(FormatError::Unstable(message)) if message.contains("changes the token stream")
            ),
            "{changed:?} must not pass for {source:?}"
        );
    }
    // A comma that separates tuple elements still allows a trailing comma, and
    // a field named `lambda` does not start a parameter list.
    let pair = lex("x = (lambda a, b: a, 2)\n").unwrap();
    assert!(verify(&pair, "x = (lambda a, b: a, 2,)\n").is_ok());
    let field = lex("x = (item.lambda, 2)\n").unwrap();
    assert!(verify(&field, "x = (item.lambda, 2,)\n").is_ok());
}

#[test]
fn trailing_tabs_and_spaces_are_removed_outside_strings() {
    assert_formats(
        "def main() -> None:\t \n    text = \"\"\"keep\t \n\"\"\"\t\n    print(text)\t\n",
        "def main() -> None:\n    text = \"\"\"keep\t \n\"\"\"\n    print(text)\n",
    );
}

#[test]
fn f_string_escapes_and_nested_literals_keep_their_text() {
    let source = r#"def main():
    name = "a"
    print(f"\u{263A} {{literal}}\t{name}")
    print(f"{name + "x\"y"}")
    print(f"{name + '''z'''}")
    print(f"{name + 'q\'r'}")
"#;
    assert_formats(source, source);
}

#[test]
fn decorators_attach_to_their_definition() {
    assert_formats(
        "x = 1\n@ tag( \"outer\" )\n\n# kept\n@traced\n\n\ndef run(n: int64) -> int64:\n    return n\nclass Grid:\n    width: int64\n\n    @ property\n\n    def area(self) -> int64:\n        return self.width\n",
        "x = 1\n\n\n@tag(\"outer\")\n# kept\n@traced\ndef run(n: int64) -> int64:\n    return n\n\n\nclass Grid:\n    width: int64\n\n    @property\n    def area(self) -> int64:\n        return self.width\n",
    );
}

#[test]
fn loop_clauses_keep_the_space_after_their_keyword() {
    assert_formats(
        "def f(k: int64):\n    while k > 0:\n        invariant (k)>=0\n        decreases -(-k)\n        k -= 1\n",
        "def f(k: int64):\n    while k > 0:\n        invariant (k) >= 0\n        decreases -(-k)\n        k -= 1\n",
    );
}

#[test]
fn contract_clauses_keep_the_space_after_their_keyword() {
    assert_formats(
        "def f(a: bool, b: bool):\n    requires (a or b) and a\n    requires [1][0] == 1\n    requires -1 < 0\n    ensures   a==a\n    requires(a)\n    print(a)\n",
        "def f(a: bool, b: bool):\n    requires (a or b) and a\n    requires [1][0] == 1\n    requires -1 < 0\n    ensures a == a\n    requires(a)\n    print(a)\n",
    );
}

#[test]
fn statement_yield_of_a_tuple_keeps_its_space() {
    assert_formats(
        "def pairs(n: int64) -> Generator[(int64, int64)]:\n    yield (n, n)\n    yield -n\n",
        "def pairs(n: int64) -> Generator[(int64, int64)]:\n    yield (n, n)\n    yield -n\n",
    );
}

#[test]
fn trait_object_casts_keep_one_space_around_as_and_dyn() {
    assert_formats(
        "def main()->None:\n    shapes=[Square(side=1)  as   dyn   Shape,Rect(w=1,h=2)]\n    print((shapes[0]  as dyn Shape).area())\n",
        "def main() -> None:\n    shapes = [Square(side=1) as dyn Shape, Rect(w=1, h=2)]\n    print((shapes[0] as dyn Shape).area())\n",
    );
}

#[test]
fn trait_object_types_keep_one_space_after_dyn() {
    assert_formats(
        "def total(shapes:list[dyn   Shape],extra:dyn Shape|None)->dyn Shape:\n    first:dyn Shape=pick(shapes)\n    return first\n",
        "def total(shapes: list[dyn Shape], extra: dyn Shape | None) -> dyn Shape:\n    first: dyn Shape = pick(shapes)\n    return first\n",
    );
}

#[test]
fn an_exported_function_formats_as_a_declaration() {
    assert_formats(
        "export   \"C\"   def kernel_main( magic:uint32,info:uint64 )->None:\n    pass\ndef next()->None:\n    pass\n",
        "export \"C\" def kernel_main(magic: uint32, info: uint64) -> None:\n    pass\n\n\ndef next() -> None:\n    pass\n",
    );
    let long = "export \"C\" def a_rather_long_exported_function_name(first_parameter: uint64, second_parameter: uint64, third: uint64) -> uint64:\n    return first_parameter\n";
    let formatted = format(long);
    assert!(
        formatted.lines().all(|line| line.len() <= LINE_WIDTH),
        "{formatted}"
    );
    assert_eq!(format(&formatted), formatted);
}

#[test]
fn byte_strings_keep_their_spelling() {
    assert_formats(
        "def main():\n    data=b\"a\\x00 b\"+b'c\"'\n    b=1\n    print(b)\n",
        "def main():\n    data = b\"a\\x00 b\" + b'c\"'\n    b = 1\n    print(b)\n",
    );
}

#[test]
fn formatting_preserves_both_conditional_declaration_suites() {
    assert_formats(
        "import build\nif build.os==\"none\":\n  import board\nelse:\n  const number:int64= 2+3\n",
        "import build\nif build.os == \"none\":\n    import board\nelse:\n    const number: int64 = 2 + 3\n",
    );
}

#[test]
fn settings_adjust_layout_and_quote_style_without_changing_values() {
    let settings: super::FormatSettings = toml::from_str(
        "line_width = 24\nindent_width = 2\nquote_style = \"single\"\ntrailing_commas = \"never\"\n",
    )
    .unwrap();
    let source = r#"def show():
    values = ["it's", "a longer string",]
    print(("one",), r"raw", b"bytes", """triple""")
"#;
    let formatted = super::format_source_with_settings(source, &settings).unwrap();
    assert!(formatted.contains("  values = [\n    'it\\'s',\n    'a longer string'\n  ]"));
    assert!(formatted.contains("('one',)"));
    assert!(formatted.contains(r#"r"raw""#));
    assert!(formatted.contains(r#"b"bytes""#));
    assert!(formatted.contains(r#""""triple""""#));
    assert_eq!(
        super::format_source_with_settings(&formatted, &settings).unwrap(),
        formatted
    );
}

#[test]
fn format_imports_only_sorts_adjacent_top_level_statements_without_comments() {
    let source = "import zed\nfrom alpha import Entry\n# barrier\nimport zulu  # keep\nimport beta\nimport alpha\n\nfrom other import (\n    One,\n    Two,\n)\nimport gamma\n";
    let settings: super::FormatSettings = toml::from_str("sort_imports = true").unwrap();
    let formatted = super::format_source_with_settings(source, &settings).unwrap();
    assert_eq!(
        formatted,
        "from alpha import Entry\nimport zed\n# barrier\nimport zulu  # keep\nimport alpha\nimport beta\n\nfrom other import (\n    One,\n    Two,\n)\nimport gamma\n"
    );
    assert_eq!(
        super::format_source_with_settings(&formatted, &settings).unwrap(),
        formatted
    );
}

#[test]
fn format_settings_resolve_the_example_package_and_bound_widths() {
    let package = repository_root()
        .join("examples")
        .join("tooling")
        .join("package_docs");
    let settings = super::FormatSettings::for_path(&package.join("src").join("main.au")).unwrap();
    assert_eq!(settings.line_width, 72);
    assert_eq!(settings.indent_width, 2);

    let preview =
        super::FormatSettings::for_directory(&package.join("new").join("nested")).unwrap();
    assert_eq!(preview.line_width, 72);
    for invalid in [
        "line_width = 19",
        "indent_width = 17",
        "quote_style = \"wrong\"",
        "sort_imports = \"true\"",
        "unknown = true",
    ] {
        assert!(
            toml::from_str::<super::FormatSettings>(invalid).is_err(),
            "{invalid}"
        );
    }
}

#[test]
fn a_lambda_with_an_indented_body_keeps_its_layout() {
    assert_formats(
        "def main() -> None:\n  values = [1]\n  print(values.map(lambda (value: int64) -> int64:\n      doubled = value * 2\n      return doubled\n  ))\n  square = lambda (value: int64) -> int64:\n      return value*value\n  print(square(3))\n",
        "def main() -> None:\n    values = [1]\n    print(values.map(lambda (value: int64) -> int64:\n        doubled = value * 2\n        return doubled\n    ))\n    square = lambda (value: int64) -> int64:\n        return value * value\n    print(square(3))\n",
    );
}
