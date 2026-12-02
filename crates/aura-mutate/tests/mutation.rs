use aura_mutate::{generate, select, verify, Mutant, Outcome, Selection};
use std::path::{Path, PathBuf};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

fn mutations(name: &str) -> (String, Vec<Mutant>) {
    let path = fixture(name);
    let source = std::fs::read_to_string(&path).unwrap();
    let mutants = generate(&path, &source, &Selection::default()).unwrap();
    assert!(!mutants.is_empty());
    (source, mutants)
}

#[test]
fn strong_contract_kills_every_mutant() {
    let (source, mutants) = mutations("strong.au");
    for mutant in mutants {
        assert_eq!(
            verify(
                &mutant.path,
                &mutant.apply(&source),
                Some(&mutant.function),
                10_000
            )
            .unwrap(),
            Outcome::Killed,
            "{mutant:?}"
        );
    }
}

#[test]
fn weak_contract_accepts_wrong_constant_results() {
    let (source, mutants) = mutations("weak.au");
    let zeroes: Vec<_> = mutants
        .into_iter()
        .filter(|mutant| mutant.operator == "constant-result" && mutant.replacement == "0")
        .collect();
    assert_eq!(zeroes.len(), 2);
    for mutant in zeroes {
        assert_eq!(mutant.ensures, ["result >= 0"]);
        assert_eq!(
            verify(
                &mutant.path,
                &mutant.apply(&source),
                Some(&mutant.function),
                10_000
            )
            .unwrap(),
            Outcome::Survived,
            "{mutant:?}"
        );
    }
}

#[test]
fn reporting_an_absent_ensures() {
    let (source, mutants) = mutations("no_ensures.au");
    let mutant = mutants
        .iter()
        .find(|mutant| mutant.operator == "constant-result" && mutant.replacement == "0")
        .unwrap();
    assert_eq!(mutant.hint, "no ensures at all");
    assert!(mutant.ensures.is_empty());
    assert_eq!(
        verify(
            &mutant.path,
            &mutant.apply(&source),
            Some(&mutant.function),
            10_000
        )
        .unwrap(),
        Outcome::Survived
    );
}

#[test]
fn seed_and_limit_select_a_repeatable_subset() {
    let (_, mutants) = mutations("weak.au");
    let mut first = mutants.clone();
    let mut second = mutants;
    first.reverse();
    select(&mut first, Some(3), 42);
    select(&mut second, Some(3), 42);
    assert_eq!(first, second);
    assert_eq!(first.len(), 3);
}

#[test]
fn crlf_and_utf8_bytes_outside_the_edit_stay_unchanged() {
    let source = concat!(
        "def sample() -> int64:\r\n",
        "    ensures result == 4\r\n",
        "    assert 1 < 2\r\n",
        "    return len(\"é\") + 3  # Keep this.\r\n",
    );
    let mutants = generate(Path::new("case.au"), source, &Selection::default()).unwrap();
    let mutant = mutants
        .iter()
        .find(|mutant| {
            mutant.operator == "off-by-one" && mutant.original == "3" && mutant.replacement == "4"
        })
        .unwrap();
    assert_eq!(
        (mutant.line, mutant.column),
        (4, source.lines().nth(3).unwrap().find("3").unwrap() + 1)
    );
    assert_eq!(mutant.apply(source), source.replace("+ 3 ", "+ 4 "));
    assert!(mutants.iter().all(|mutant| mutant.line == 4));
}
