use super::*;

#[test]
fn library_names_come_from_the_output_file() {
    use std::path::Path;
    assert_eq!(
        default_library_name(Path::new("out/libgeometry.so")),
        "geometry"
    );
    assert_eq!(default_library_name(Path::new("geometry.dll")), "geometry");
    assert_eq!(default_library_name(Path::new("lib.a")), "lib");
    assert_eq!(
        default_library_name(Path::new("libmy-lib.2.dylib")),
        "my_lib_2"
    );
    assert_eq!(default_library_name(Path::new("3d.lib")), "_3d");
    assert!(is_c_identifier("_x9"));
    assert!(!is_c_identifier("9x"));
    assert!(!is_c_identifier(""));
}

fn lowered(source: &str) -> MirModule {
    crate::lower_source_to_mir(source).expect("the source should lower")
}

fn messages(module: &MirModule, name: &str) -> Vec<String> {
    check_library(module, name)
        .into_iter()
        .map(|problem| problem.message)
        .collect()
}

#[test]
fn a_library_with_exports_passes_its_checks_and_declares_them() {
    let module = lowered(
        "export \"C\" def scale(value: float64, by: mut int32) -> float64:\n    by = by + 1\n    return value\n\nexport \"C\" def greet(name: str) -> str:\n    return f\"{name}!\"\n\nexport \"C\" def tick(char: uint8) -> None:\n    pass\n\nexport \"C\" def ready() -> bool:\n    return true\n",
    );
    assert!(messages(&module, "geometry").is_empty());
    let header = library_header(
        &module,
        "geometry",
        "geometry.au",
        Some("Link it with -lm."),
    );
    assert!(header.contains("#ifndef GEOMETRY_H"));
    assert!(header.contains(" * Link it with -lm.\n"));
    assert!(header.contains("int geometry_init(void);"));
    assert!(header.contains("void geometry_free(char *text);"));
    assert!(header.contains("double scale(double value, int32_t *by);"));
    assert!(header.contains("char *greet(const char *name);"));
    assert!(header.contains("void tick(uint8_t char_);"));
    assert!(header.contains("bool ready(void);"));
    let plain = library_header(&module, "geometry", "geometry.au", None);
    assert!(!plain.contains("Link it"));
}

#[test]
fn a_library_check_names_each_problem() {
    let module = lowered("def helper() -> int64:\n    return 1\n\nprint(helper())\n");
    let problems = messages(&module, "9lives");
    assert!(problems.iter().any(|m| m.contains("is not a C identifier")));
    assert!(problems
        .iter()
        .any(|m| m.contains("at least one `export \"C\" def`")));
    assert!(problems.iter().any(|m| m.contains("top-level statements")));

    let module = lowered(
        "export \"C\" def geo_init() -> int32:\n    return 0\n\nexport \"C\" def aura_value() -> int32:\n    return 0\n",
    );
    let problems = messages(&module, "geo");
    assert!(problems
        .iter()
        .any(|m| m.contains("the library's own `geo_init`")));
    assert!(problems.iter().any(|m| m.contains("begins with `aura_`")));
}

#[test]
fn c_types_cover_every_scalar() {
    use crate::mir::MirReceiverKind::{BorrowMut, Value};
    let named = |name: &str| Type::Named(name.to_string(), Vec::new());
    for (aura, c) in [
        ("int8", "int8_t"),
        ("int16", "int16_t"),
        ("int", "int64_t"),
        ("uint16", "uint16_t"),
        ("uint32", "uint32_t"),
        ("uint64", "uint64_t"),
        ("float32", "float"),
    ] {
        assert_eq!(c_type(&named(aura), Value, false).as_deref(), Some(c));
        assert_eq!(
            c_type(&named(aura), BorrowMut, false),
            Some(format!("{c} *"))
        );
    }
    assert_eq!(c_type(&named("list"), Value, false), None);
    assert_eq!(c_type(&Type::Unit, Value, true).as_deref(), Some("void"));
}
