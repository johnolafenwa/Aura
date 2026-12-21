use super::*;

fn session() -> Session {
    let directory = std::env::temp_dir();
    Session::new(directory.join("__aura_repl__.au"))
}

fn ok(session: &mut Session, input: &str) -> String {
    let outcome = session.eval(input);
    assert!(
        outcome.errors.is_empty(),
        "`{input}` failed:\n{}",
        outcome.errors
    );
    outcome.output
}

#[test]
fn expressions_print_their_values_and_bindings_persist() {
    let mut session = session();
    assert_eq!(ok(&mut session, "x = 41\n"), "");
    assert_eq!(ok(&mut session, "x + 1\n"), "42\n");
    assert_eq!(ok(&mut session, "print(\"hi\")\n"), "hi\n");
    // Earlier output is not shown again.
    assert_eq!(ok(&mut session, "x\n"), "41\n");
}

#[test]
fn declarations_blocks_and_imports_join_the_session() {
    let mut session = session();
    ok(
        &mut session,
        "def square(n: int64) -> int64:\n    return n * n\n",
    );
    assert_eq!(ok(&mut session, "square(7)\n"), "49\n");
    ok(&mut session, "mut total = 0\n");
    ok(&mut session, "for i in range(4):\n    total += i\n");
    assert_eq!(ok(&mut session, "total\n"), "6\n");
    ok(&mut session, "import math\n");
    ok(&mut session, "import math\n");
    assert_eq!(ok(&mut session, "math.floor(2.5)\n"), "2\n");
    let shown = ok(&mut session, ":show");
    assert_eq!(shown.matches("import math").count(), 1, "{shown}");
    assert!(shown.contains("def square"), "{shown}");
}

#[test]
fn a_new_declaration_replaces_the_old_one() {
    let mut session = session();
    ok(&mut session, "def answer() -> int64:\n    return 1\n");
    ok(&mut session, "def answer() -> int64:\n    return 2\n");
    assert_eq!(ok(&mut session, "answer()\n"), "2\n");
}

#[test]
fn side_effects_of_echoed_expressions_survive_replays() {
    let mut session = session();
    ok(&mut session, "mut items = [1, 2, 3]\n");
    assert_eq!(ok(&mut session, "items.pop()\n"), "3\n");
    ok(&mut session, "items.append(9)\n");
    assert_eq!(ok(&mut session, "items\n"), "[1, 2, 9]\n");
}

#[test]
fn errors_leave_the_session_unchanged() {
    let mut session = session();
    ok(&mut session, "x = 1\n");
    let outcome = session.eval("y: int64 = \"text\"\n");
    assert!(outcome.errors.contains("error["), "{outcome:?}");
    let outcome = session.eval("def broken(:\n");
    assert!(outcome.errors.contains("error["), "{outcome:?}");
    let outcome = session.eval("class Bad:\n    field: Missing\n");
    assert!(outcome.errors.contains("Missing"), "{outcome:?}");
    // A trap at run time keeps the output printed before it.
    let outcome = session.eval("print(\"before\")\nvalues = [1]\nprint(values[5])\n");
    assert_eq!(outcome.output, "before\n");
    assert!(outcome.errors.contains("AU40"), "{outcome:?}");
    let outcome = session.eval("[1][3]\n");
    assert!(outcome.errors.contains("AU40"), "{outcome:?}");
    let shown = ok(&mut session, ":show");
    assert!(
        !shown.contains("values") && !shown.contains("Bad"),
        "{shown}"
    );
    assert_eq!(ok(&mut session, "x\n"), "1\n");
}

#[test]
fn commands_show_help_types_undo_reset_and_quit() {
    let mut session = session();
    assert!(ok(&mut session, ":help").contains(":quit"));
    ok(&mut session, "x = 3\n");
    assert_eq!(ok(&mut session, ":type x * 2"), "int64\n");
    let outcome = session.eval(":type missing_name");
    assert!(!outcome.errors.is_empty());
    ok(&mut session, ":undo");
    assert!(!session.eval("x\n").errors.is_empty());
    assert_eq!(ok(&mut session, ":undo"), "nothing to undo\n");
    ok(&mut session, "y = 1\n");
    ok(&mut session, ":reset");
    assert!(!session.eval("y\n").errors.is_empty());
    assert!(session.eval(":quit").quit);
    assert!(session.eval(":q").quit);
    let unknown = session.eval(":frobnicate now");
    assert!(unknown.errors.contains("AU1231"), "{unknown:?}");
    assert!(unknown
        .errors
        .contains("unknown REPL command `:frobnicate now`"));
    assert_eq!(session.eval("   \n"), Outcome::default());
}

#[test]
fn load_reads_a_file_into_the_session() {
    let path = std::env::temp_dir().join(format!("aura-repl-load-{}.au", std::process::id()));
    std::fs::write(
        &path,
        "def triple(n: int64) -> int64:\n    return n * 3\n\nstart = 2\n",
    )
    .expect("write file");
    let mut session = session();
    ok(&mut session, &format!(":load {}", path.display()));
    assert_eq!(ok(&mut session, "triple(start)\n"), "6\n");
    std::fs::remove_file(&path).expect("cleanup");
    let missing = session.eval(&format!(":load {}", path.display()));
    assert!(missing.errors.starts_with("could not read"), "{missing:?}");
}

#[test]
fn needs_more_waits_for_brackets_strings_and_blocks() {
    assert!(!needs_more("x = 1\n"));
    assert!(needs_more("values = [\n"));
    assert!(!needs_more("values = [\n    1,\n]\n"));
    assert!(needs_more("text = \"\"\"start\n"));
    assert!(!needs_more("text = \"\"\"start\nend\"\"\"\n"));
    assert!(!needs_more("label = \"(\"  # (\n"));
    assert!(!needs_more("label = 'it\\'s ('\n"));
    assert!(needs_more("def f():\n    return 1\n"));
    assert!(!needs_more("def f():\n    return 1\n\n"));
    assert!(needs_more("@allow(\"todo-stub\")\n"));
    assert!(!needs_more(":load x.au\n"));
    assert!(buffer_closed("def f():\n    return 1\n"));
    assert!(!buffer_closed("values = [\n"));
}
