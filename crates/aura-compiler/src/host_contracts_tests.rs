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
