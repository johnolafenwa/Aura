use crate::{check_source, run_source};

macro_rules! check_fail {
    ($name:literal) => {{
        let path = concat!(
            "crates/aura-compiler/tests/fixtures/check-fail/",
            $name,
            ".au"
        );
        let source = include_str!(concat!("../../tests/fixtures/check-fail/", $name, ".au"));
        let expected = include_str!(concat!("../../tests/fixtures/check-fail/", $name, ".diag"));
        let rendered = check_source(source)
            .unwrap_err()
            .render_with_source(path, source);
        assert_eq!(rendered.trim_end(), expected.trim_end(), "{}", $name);
    }};
}

#[test]
fn derive_errors_match_their_fixtures() {
    check_fail!("derive_display_builtin_target");
    check_fail!("derive_eq_override");
    check_fail!("derive_hash_float_field");
    check_fail!("derive_ord_dict_field");
    check_fail!("derive_ord_field_without_order");
    check_fail!("derive_ord_specialized_target");
    check_fail!("derive_ord_trait_args");
    check_fail!("json_derive_generic_class");
    check_fail!("json_derive_generic_enum");
    check_fail!("json_derive_requires_body");
}

#[test]
fn derived_programs_print_their_fixture_output() {
    let cases = [
        (
            include_str!("../../tests/fixtures/run-pass/derive_eq_hash_ord_display.au"),
            include_str!("../../tests/fixtures/run-pass/derive_eq_hash_ord_display.stdout"),
        ),
        (
            include_str!("../../tests/fixtures/run-pass/derive_generic_json_codec.au"),
            include_str!("../../tests/fixtures/run-pass/derive_generic_json_codec.stdout"),
        ),
    ];
    for (source, expected) in cases {
        let output = run_source(source).unwrap();
        assert_eq!(output.stdout, expected);
    }
}
