use super::*;

#[test]
fn every_contract_file_checks() {
    for module in contract_modules() {
        let source = contract_source(module).expect("listed");
        let checked = check(module, source).unwrap_or_else(|message| panic!("{message}"));
        assert!(
            !checked.is_empty(),
            "contracts of `{module}` declare nothing"
        );
    }
}

#[test]
fn a_contract_file_that_breaks_a_rule_is_refused_with_the_rule() {
    let refused = |source: &str, expected: &str| {
        let message = check("time", source).expect_err("the file breaks a rule");
        assert!(
            message.contains(expected),
            "`{message}` should mention `{expected}`"
        );
    };
    refused(
        "import time\n\ndef __aura_parsed_nanos() -> int64:\n    ensures result >= 0\n",
        "needs `@trusted(\"reason\")`",
    );
    refused(
        "import time\n\n@trusted(\"r\")\ndef __aura_parsed_nanos() -> int64:\n    ensures result >= 0\n    return 0\n",
        "has a body",
    );
    // A declaration with no clause has nothing before its body either.
    refused(
        "import time\n\n@trusted(\"r\")\ndef __aura_parsed_nanos() -> int64:\n    pass\n",
        "has a body",
    );
    refused(
        "import time\n\n@trusted(\"r\")\ndef __aura_no_such_function() -> int64:\n    ensures result >= 0\n",
        "names no host function",
    );
    refused(
        "import time\n\n@trusted(\"r\")\ndef __aura_local_offset_minutes(secs: int64) -> int64:\n    ensures result >= -1439\n",
        "must repeat the host function's signature exactly",
    );
    refused(
        "import math\n\n@trusted(\"r\")\ndef __aura_parsed_nanos() -> int64:\n    ensures result >= 0\n",
        "must `import time`",
    );
    refused(
        "import time\n\n@trusted(\"r\")\ndef __aura_parsed_nanos() -> int64:\n    ensures result >= undefined_name\n",
        "should check",
    );
    assert!(check("no_such_module", "").is_err());
}

#[test]
fn checked_contracts_are_parsed_once_and_shared() {
    let first = checked_contracts("time");
    assert!(first.contains_key("__aura_parsed_nanos"));
    assert_eq!(first.len(), checked_contracts("time").len());
    assert!(checked_contracts("no_such_module").is_empty());
}
