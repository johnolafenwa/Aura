use std::cell::Cell;
use std::collections::HashSet;
use std::fmt::Write as _;

use crate::native_backend::DevObject;
use crate::native_codegen::emit_host_dev_objects;

/// The development objects of `source`, compiled except for the keys in
/// `held`.
fn objects(source: &str, compiler: &str, held: &HashSet<String>) -> Vec<DevObject> {
    let mir = crate::lower_source_to_mir(source).expect("the source should lower");
    emit_host_dev_objects(&mir, "main.au", source, compiler, &|key| held.contains(key))
        .expect("the program should compile")
}

fn keys(source: &str) -> HashSet<String> {
    // Holding every key compiles nothing.
    let mir = crate::lower_source_to_mir(source).expect("the source should lower");
    emit_host_dev_objects(&mir, "main.au", source, "test", &|_| true)
        .expect("the program should split")
        .into_iter()
        .map(|object| {
            assert!(object.bytes.is_none(), "a held unit has no bytes");
            object.key
        })
        .collect()
}

/// How many units of `after` a build that holds those of `before` compiles.
fn compiled(before: &str, after: &str) -> usize {
    keys(after).difference(&keys(before)).count()
}

/// A program large enough to split into many units. Each function can
/// trap, prints a string and indexes a list, so it names data and passes
/// source lines.
fn program(functions: usize) -> String {
    let mut source = String::new();
    for index in 0..functions {
        let _ = write!(
            source,
            "def step_{index}(items: list[int64], at: int64) -> int64:\n    print(\"step {index}\")\n    return items[at] + items[at + 1] * {index}\n\n"
        );
    }
    source.push_str("def main():\n    items = [1, 2, 3]\n    mut total = 0\n");
    for index in 0..functions {
        let _ = writeln!(source, "    total = total + step_{index}(items, 1)");
    }
    source.push_str("    print(total)\n");
    source
}

#[test]
fn the_same_program_has_the_same_keys() {
    let source = program(60);
    assert!(keys(&source).len() > 8, "the program should split");
    assert_eq!(compiled(&source, &source), 0);
}

#[test]
fn an_edit_in_one_function_leaves_the_other_units_alone() {
    let source = program(60);
    let edited = source.replace("at + 1] * 30\n", "at + 1] * 31\n");
    assert_ne!(source, edited);
    // The function's unit, and the two that carry the program's source: the
    // data, and the entry point that names it.
    assert!(compiled(&source, &edited) <= 3);
}

#[test]
fn lines_added_above_the_code_compile_only_the_data() {
    let source = program(60);
    // The data holds each function's line and the program's source, which
    // the entry point names.
    assert!(compiled(&source, &format!("# One\n# Two\n\n{source}")) <= 2);
}

#[test]
fn an_added_function_and_string_leave_the_other_units_alone() {
    let source = program(60);
    let added = "def fresh() -> int64:\n    print(\"a new string\")\n    return 7\n\n";
    let edited =
        format!("{added}{source}").replace("    print(total)\n", "    print(total + fresh())\n");
    // The new function's unit, the unit of `main`, the data, and the entry
    // point's.
    assert!(compiled(&source, &edited) <= 4);
}

#[test]
fn a_function_nothing_calls_adds_no_code() {
    let source = program(20);
    let edited = format!("{source}\ndef unused() -> str:\n    return \"never\"\n");
    // Its frame descriptor and the program's source change the data.
    assert!(compiled(&source, &edited) <= 2);
}

#[test]
fn another_compiler_shares_no_key() {
    let source = program(5);
    let key = |compiler| {
        objects(&source, compiler, &HashSet::new())
            .into_iter()
            .map(|object| object.key)
            .collect::<HashSet<_>>()
    };
    assert_eq!(key("one"), key("one"));
    assert!(key("one").is_disjoint(&key("two")));
}

#[test]
fn only_the_units_not_held_are_compiled() {
    let source = program(60);
    let all = objects(&source, "test", &HashSet::new());
    assert!(all.iter().all(|object| object.bytes.is_some()));
    let held = HashSet::from([all[0].key.clone()]);
    let again = objects(&source, "test", &held);
    assert_eq!(again.len(), all.len());
    for (first, second) in all.iter().zip(&again) {
        assert_eq!(first.key, second.key);
        if held.contains(&second.key) {
            assert!(second.bytes.is_none());
        } else {
            assert_eq!(first.bytes, second.bytes, "a key names one object");
        }
    }
}

#[test]
fn a_changed_constant_changes_the_key_whatever_its_kind() {
    let source = |value: &str| format!("def main():\n    print({value})\n");
    for (one, other) in [
        ("1.5", "1.25"),
        ("\"one\"", "\"two\""),
        ("1", "2"),
        ("true", "false"),
    ] {
        assert!(compiled(&source(one), &source(other)) > 0, "{one}");
    }
}

#[test]
fn the_check_for_a_held_unit_runs_once_for_each_unit() {
    let source = program(5);
    let mir = crate::lower_source_to_mir(&source).expect("the source should lower");
    let asked = std::sync::Mutex::new(Cell::new(0));
    let objects = emit_host_dev_objects(&mir, "main.au", &source, "test", &|_| {
        let asked = asked.lock().expect("lock");
        asked.set(asked.get() + 1);
        true
    })
    .expect("the program should split");
    assert_eq!(asked.into_inner().expect("lock").get(), objects.len());
}
