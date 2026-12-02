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

#[test]
fn a_local_implementation_inherits_its_trait_postcondition() {
    let source = concat!(
        "trait Fixed:\n",
        "    def value(self) -> int64:\n",
        "        ensures result == 42\n",
        "\n",
        "class Answer:\n",
        "    pass\n",
        "\n",
        "impl Fixed for Answer:\n",
        "    def value(self) -> int64:\n",
        "        return 42\n",
    );
    let mutants = generate(
        Path::new("trait_postcondition.au"),
        source,
        &Selection {
            operators: vec!["constant-result".to_owned()],
            ..Selection::default()
        },
    )
    .unwrap();
    assert_eq!(mutants.len(), 2);
    for mutant in mutants {
        assert_eq!(mutant.function, "Fixed for Answer.value");
        assert_eq!(mutant.ensures, ["result == 42"]);
        assert_eq!(
            verify(
                &mutant.path,
                &mutant.apply(source),
                Some(&mutant.function),
                10_000,
            )
            .unwrap(),
            Outcome::Killed
        );
    }
}

#[test]
fn drops_an_assignment_that_contains_a_complete_array_cast() {
    let source = concat!(
        "def converted(xs: Array[int64]) -> Array[float64]:\n",
        "    ensures true\n",
        "    ys = xs as Array[float64]  # keep this\n",
        "    return ys.clone()\n",
    );
    let mutants = generate(
        Path::new("array_cast.au"),
        source,
        &Selection {
            operators: vec!["drop-stmt".to_owned()],
            ..Selection::default()
        },
    )
    .unwrap();
    assert_eq!(mutants.len(), 1);
    assert_eq!(mutants[0].original, "ys = xs as Array[float64]");
    assert_eq!(
        mutants[0].apply(source),
        source.replace("ys = xs as Array[float64]", "pass"),
    );
}

#[test]
fn a_class_invariant_selects_boundaries_and_skips_private_helpers() {
    let source = concat!(
        "class Wallet:\n",
        "    balance: int64\n",
        "    invariant self.balance >= 0\n",
        "\n",
        "    def __init__(self, balance: int64):\n",
        "        self.balance = balance\n",
        "\n",
        "    public def replace(mut self, balance: int64):\n",
        "        self.balance = balance\n",
        "\n",
        "    def replace_raw(mut self, balance: int64):\n",
        "        self.balance = balance\n",
    );
    let path = Path::new("wallet.au");
    let mut selection = Selection {
        operators: vec!["drop-stmt".to_owned()],
        ..Selection::default()
    };
    let names = |selection: &Selection| {
        generate(path, source, selection)
            .unwrap()
            .into_iter()
            .map(|mutant| mutant.function)
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&selection), ["Wallet.__init__", "Wallet.replace"]);
    selection.all_functions = true;
    assert_eq!(
        names(&selection),
        ["Wallet.__init__", "Wallet.replace", "Wallet.replace_raw"]
    );
}

#[test]
fn exact_function_status_handles_empty_trusted_and_unwritten_bodies() {
    let source = concat!(
        "def selected() -> int64:\n",
        "    return 2\n",
        "\n",
        "def selected_failure() -> int64:\n",
        "    ensures result == 2\n",
        "    return 3\n",
        "\n",
        "@trusted(\"the body has not been proved\")\n",
        "def trusted_result() -> int64:\n",
        "    ensures result == 2\n",
        "    return 3\n",
        "\n",
        "def pending_result() -> int64:\n",
        "    ensures result == 2\n",
        "    todo\n",
    );
    let path = Path::new("function_statuses.au");
    for (name, expected) in [
        ("selected", Outcome::Survived),
        ("selected_failure", Outcome::Killed),
        ("select", Outcome::Undecided),
        ("trusted_result", Outcome::Undecided),
        ("pending_result", Outcome::Undecided),
    ] {
        assert_eq!(
            verify(path, source, Some(name), 10_000).unwrap(),
            expected,
            "{name}"
        );
    }
}
