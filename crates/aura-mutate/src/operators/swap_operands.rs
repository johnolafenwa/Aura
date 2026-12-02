#[cfg(test)]
mod tests {
    use crate::{Selection, generate};
    use std::path::Path;

    fn swapped(source: &str) -> Vec<String> {
        generate(
            Path::new("swap.au"),
            source,
            &Selection {
                operators: vec!["swap-operands".to_owned()],
                ..Selection::default()
            },
        )
        .unwrap()
        .iter()
        .map(|mutant| mutant.apply(source))
        .collect()
    }

    #[test]
    fn swaps_left_associative_operands_without_regrouping_the_expression() {
        let source = concat!(
            "def difference(x: int64, y: int64, z: int64) -> int64:\n",
            "    ensures result == x - y - z\n",
            "    return x - y - z\n",
        );
        let mutants = swapped(source);
        assert_eq!(mutants.len(), 2);
        for replacement in ["return y - x - z", "return z - (x - y)"] {
            assert!(mutants.contains(&source.replace("return x - y - z", replacement)));
        }
    }

    #[test]
    fn swaps_values_in_positional_and_keyword_slots_with_the_same_type() {
        let source = concat!(
            "def helper(x: int64, show: bool, y: int64) -> int64:\r\n",
            "    return x - y\r\n",
            "\r\n",
            "def example() -> int64:\r\n",
            "    ensures result == helper(10, false, 2)\r\n",
            "    assert helper(10, false, 2) >= 0\r\n",
            "    return helper(10, show=false, y=2)  # café\r\n",
        );
        assert_eq!(
            swapped(source),
            [source.replace(
                "return helper(10, show=false, y=2)",
                "return helper(2, show=false, y=10)",
            )]
        );
    }

    #[test]
    fn recognizes_nested_formal_types_across_distinct_spans() {
        let source = concat!(
            "def helper(x: list[int64], y: list[int64], z: list[bool]) -> int64:\n",
            "    return len(x)\n",
            "def example() -> int64:\n",
            "    ensures result >= 0\n",
            "    return helper([0], [1], [false])\n",
        );
        assert_eq!(
            swapped(source),
            [source.replace("helper([0], [1], [false])", "helper([1], [0], [false])")]
        );
    }
}
