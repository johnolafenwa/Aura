#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::ID;
    use crate::{Mutant, Selection, generate};

    fn comparison_mutants(source: &str) -> Vec<Mutant> {
        generate(
            Path::new("comparisons.au"),
            source,
            &Selection {
                operators: vec![ID.to_owned()],
                ..Selection::default()
            },
        )
        .unwrap()
    }

    #[test]
    fn flips_each_comparison_and_includes_its_logical_negation() {
        for (operator, negation, alternatives) in [
            ("<", ">=", &["<=", ">", ">="][..]),
            ("<=", ">", &["<", ">", ">="][..]),
            (">", "<=", &["<", "<=", ">="][..]),
            (">=", "<", &["<", "<=", ">"][..]),
            ("==", "!=", &["!="][..]),
            ("!=", "==", &["=="][..]),
        ] {
            let source = format!(
                "def ordered(x: int64, y: int64) -> bool:\n    ensures result == (x {operator} y)\n    return x {operator} y\n"
            );
            let mutants = comparison_mutants(&source);
            let mut replacements = mutants
                .iter()
                .map(|mutant| mutant.replacement.as_str())
                .collect::<Vec<_>>();
            replacements.sort_unstable();
            assert_eq!(replacements, alternatives);
            let mutant = mutants
                .iter()
                .find(|mutant| mutant.replacement == negation)
                .unwrap_or_else(|| panic!("missing negation of {operator}"));
            assert_eq!(mutant.original, operator);
            assert_eq!((mutant.line, mutant.column), (3, 14));
            assert_eq!(
                mutant.apply(&source),
                format!(
                    "def ordered(x: int64, y: int64) -> bool:\n    ensures result == (x {operator} y)\n    return x {negation} y\n"
                )
            );
        }
    }

    #[test]
    fn edits_each_chain_link_without_touching_contracts() {
        let source = concat!(
            "@decorate(1 < 2)\r\n",
            "def bounded(x: int64) -> bool:\r\n",
            "    requires x >= 0\r\n",
            "    ensures result == (0 < x <= 9)\r\n",
            "    assert x >= 0\r\n",
            "    while false:\r\n",
            "        invariant x >= 0\r\n",
            "        break\r\n",
            "    return 0 < x <= 9  # chaîne\r\n",
        );
        let mutants = comparison_mutants(source);
        assert!(mutants.iter().all(|mutant| mutant.line == 9));
        for (column, operator, replacement, after) in [
            (14, "<", ">=", "    return 0 >= x <= 9"),
            (18, "<=", ">", "    return 0 < x > 9"),
        ] {
            let mutant = mutants
                .iter()
                .find(|mutant| mutant.column == column && mutant.replacement == replacement)
                .unwrap();
            assert_eq!(mutant.original, operator);
            assert_eq!(
                mutant.apply(source),
                source.replace("    return 0 < x <= 9", after)
            );
        }
    }
}
