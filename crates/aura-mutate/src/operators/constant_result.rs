#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::{generate, Mutant, Selection};

    fn mutants(source: &str) -> Vec<Mutant> {
        generate(
            Path::new("constant_result.au"),
            source,
            &Selection {
                operators: vec!["constant-result".to_owned()],
                ..Selection::default()
            },
        )
        .unwrap()
    }

    fn replacements(source: &str) -> Vec<String> {
        mutants(source)
            .into_iter()
            .map(|mutant| mutant.replacement)
            .collect()
    }

    #[test]
    fn edits_only_the_return_value_and_uses_the_first_compatible_parameter() {
        let source = concat!(
            "@decorate(3)\r\n",
            "def output(label: str, first: int64, second: int) -> int:\r\n",
            "    requires first >= 0\r\n",
            "    ensures result == 3\r\n",
            "    assert first >= 0\r\n",
            "    return (3 + 4)  # prêt\r\n",
        );
        let mutants = mutants(source);
        assert_eq!(mutants.len(), 3);
        for replacement in ["0", "-1", "first"] {
            let mutant = mutants
                .iter()
                .find(|mutant| mutant.replacement == replacement)
                .unwrap();
            assert_eq!((mutant.line, mutant.column), (6, 12));
            assert_eq!(mutant.original, "(3 + 4)");
            assert_eq!(
                mutant.apply(source),
                source.replace("return (3 + 4)", &format!("return {replacement}"))
            );
        }
    }

    #[test]
    fn chooses_constants_for_each_result_type() {
        assert_eq!(
            replacements("def text() -> str:\n    ensures len(result) >= 0\n    return 'hello'\n"),
            ["\"\""]
        );
        assert_eq!(
            replacements("def items() -> list[int64]:\n    ensures len(result) >= 0\n    return [1]\n"),
            ["[]"]
        );
        assert_eq!(
            replacements("def flag() -> bool:\n    ensures result or not result\n    return (true)\n"),
            ["false"]
        );
        assert_eq!(
            replacements("def count() -> uint8:\n    ensures result >= 0\n    return (0x00)\n"),
            ["1"]
        );
        assert_eq!(
            replacements("def maybe() -> int64 | None:\n    ensures result is not None\n    return 1\n"),
            ["None"]
        );
    }

    #[test]
    fn omits_trivial_rewrites_and_bare_returns() {
        assert!(replacements("def text() -> str:\n    ensures len(result) == 0\n    return ''\n").is_empty());
        assert!(replacements("def items() -> list[int64]:\n    ensures len(result) == 0\n    return []\n").is_empty());
        assert!(replacements("def stop() -> None:\n    requires true\n    return\n").is_empty());
        assert_eq!(
            replacements("def value(x: int64) -> int64:\n    ensures result == x\n    return (x)\n"),
            ["-1", "0"]
        );
    }
}
