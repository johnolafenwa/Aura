use crate::lower_source_to_mir;

use super::nonnegative_locals;

const SOURCE: &str = r#"
def adler(data: list[uint8]) -> int64:
    mut a = 1
    mut b = 0
    for x in data:
        a = (a + (x as int64)) % 65521
        b = (b + a) % 65521
    return b * 65536 + a

def mixed(n: int64, xs: list[int64]) -> int64:
    mut h = 0
    mut d = 0
    mut negative = 5
    low = n & 255
    rest = n % 7
    half = n // 2
    count = xs.len()
    quarter = count // 4
    either = low | quarter
    other = low ^ rest
    shifted = count >> 1
    for x in xs:
        h = (h * 31 + low) % 1000003
        d = h - x
        negative = -1
    return h + d + negative + rest + half + quarter + either + other + shifted

def main():
    print(adler([1, 2, 3]))
    print(mixed(10, [1, 2]))
"#;

fn found(name: &str) -> Vec<String> {
    let module = lower_source_to_mir(SOURCE).expect("the source should lower");
    let function = module
        .functions
        .iter()
        .find(|function| function.name == name)
        .expect("the function should exist");
    let mut found = nonnegative_locals(function)
        .into_iter()
        .filter(|local| !local.starts_with('%'))
        .collect::<Vec<_>>();
    found.sort();
    found
}

#[test]
fn locals_fed_only_remainders_and_sums_of_such_locals_are_never_negative() {
    assert_eq!(found("adler"), vec!["a", "b"]);
}

#[test]
fn a_difference_a_negation_a_parameter_and_their_quotients_may_be_negative() {
    assert_eq!(
        found("mixed"),
        vec!["count", "either", "h", "low", "other", "quarter", "rest", "shifted"]
    );
}
