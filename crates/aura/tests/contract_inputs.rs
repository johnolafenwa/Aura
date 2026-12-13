#[path = "../src/test_contracts_cmd/inputs.rs"]
mod inputs;

use aura_compiler::ast::FunctionDecl;
use inputs::candidates;
use std::process::Command;

use aura_compiler::{ast::Item, parse_source};

fn function(signature: &str) -> FunctionDecl {
    let source = format!("def check({signature}\n    pass\n");
    let Item::Function(f) = parse_source(&source).unwrap().items.remove(0) else {
        panic!("expected a function")
    };
    f
}

#[test]
fn seeds_and_boundaries_cover_integer_widths() {
    for width in [8, 16, 32, 64, 128] {
        for prefix in ["int", "uint"] {
            let f = function(&format!("x: {prefix}{width}):"));
            let values = candidates(&f, 0, 10, 200).unwrap();
            assert_eq!(values.len(), 40);
            assert_eq!(values, candidates(&f, 0, 10, 200).unwrap());
            assert_ne!(values, candidates(&f, 1, 10, 200).unwrap());
            assert!(values.iter().any(|v| v[0] == "0"));
            let high = u128::MAX >> (128 - width + i32::from(prefix == "int"));
            assert!(values.iter().any(|v| v[0] == high.to_string()));
            if prefix == "int" {
                assert!(values.iter().any(|v| v[0] == format!("-{}", high + 1)));
            }
        }
    }
}

#[test]
fn model_uses_negative_and_boolean_parameters_in_order() {
    if Command::new("z3").arg("--version").output().is_err() {
        assert!(std::env::var_os("CI").is_none());
        return;
    }
    let f = function("x: int32, y: bool):\n    requires -124 < x < -122 and not y");
    let values = candidates(&f, 15, 4, 2000).unwrap();
    assert_eq!(values[0], ["-123", "false"]);
}

#[test]
fn search_handles_non_integer_types_and_reports_unknown_types() {
    let f = function("xs: list[int64], s: str, n: float64):\n    requires len(xs) > 0");
    let values = candidates(&f, 1, 5, 1000).unwrap();
    assert_eq!(values[0], ["[]", "\"\"", "0.0"]);
    assert!(values.iter().any(|v| v[0].len() > 2));
    assert!(candidates(&function("x: Account):"), 1, 2, 20).is_err());
}
