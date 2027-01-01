use super::entry_read_tests;
use crate::lower_source_to_mir;

const SOURCE: &str = r#"
def looked_up(ages: dict[int64, int64], id: int64) -> int64:
    match ages.lookup(id):
        case Lookup.Found(age):
            return age
        case Lookup.Missing:
            return 0

def tested(ages: dict[str, int64], name: str) -> int64:
    if name in ages:
        age = ages[name]
        return age
    return 0

def other_key(ages: dict[int64, int64], id: int64, next: int64) -> int64:
    if id in ages:
        return ages[next]
    return 0

def other_dict(ages: dict[int64, int64], sizes: dict[int64, int64], id: int64) -> int64:
    if id in ages:
        return sizes[id]
    return 0

def written_first(id: int64) -> int64:
    mut ages: dict[int64, int64] = {}
    if id in ages:
        ages[id] = 4
        return ages[id]
    return 0

def reached_twice(ages: dict[int64, int64], id: int64, always: bool) -> int64:
    if always or id in ages:
        return ages[id]
    return 0

def main():
    ages = {1: 2}
    print(looked_up(ages, 1) + tested({"a": 1}, "a") + other_key(ages, 1, 1))
    print(other_dict(ages, ages, 1) + written_first(1) + reached_twice(ages, 1, true))
"#;

fn tests_of(name: &str) -> usize {
    let module = lower_source_to_mir(SOURCE).expect("the source should lower");
    let function = module
        .functions
        .iter()
        .find(|function| function.name == name)
        .expect("the function should exist");
    entry_read_tests(function).len()
}

#[test]
fn a_test_finds_the_value_the_read_after_it_takes() {
    assert_eq!(tests_of("looked_up"), 1);
    assert_eq!(tests_of("tested"), 1);
}

#[test]
fn a_read_of_another_entry_or_after_a_write_probes_for_itself() {
    for name in ["other_key", "other_dict", "written_first", "reached_twice"] {
        assert_eq!(tests_of(name), 0, "{name}");
    }
}
