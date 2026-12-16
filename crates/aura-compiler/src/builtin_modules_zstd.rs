//! Host calls used by the Zstandard module.

use super::*;

pub(super) fn namespace() -> ModuleNamespace {
    let int = || type_ref("int64", vec![]);
    let text = || type_ref("str", vec![]);
    let tuple = |items| TypeRef::tuple(items, false, builtin_span());
    let status = || tuple(vec![int(), int(), text(), text()]);
    let handle = || value_param("handle", int());
    let path = || borrow_param("path", text());
    let data = || borrow_param("data", bytes_vec_type_ref());
    let limit = || value_param("max_bytes", int());
    let host = |name, params, result| function_info("zstd", name, params, result);

    function_only_namespace(
        "zstd",
        vec![
            host(
                "compress",
                vec![
                    data(),
                    value_param_with_default("level", int(), int_expr(3)),
                ],
                bytes_vec_type_ref(),
            ),
            host(
                "__aura_decompress",
                vec![data(), limit()],
                tuple(vec![int(), bytes_vec_type_ref(), int(), text()]),
            ),
            host("__aura_open", vec![path(), limit()], status()),
            host(
                "__aura_read_chunk",
                vec![handle(), limit()],
                tuple(vec![
                    int(),
                    type_ref("bool", vec![]),
                    bytes_vec_type_ref(),
                    int(),
                    text(),
                ]),
            ),
            host(
                "__aura_create",
                vec![path(), value_param("level", int())],
                status(),
            ),
            host("__aura_write", vec![handle(), data()], status()),
            host("__aura_finish", vec![handle()], status()),
            host("__aura_close", vec![handle()], type_ref("None", vec![])),
        ],
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn zstd_public_surface_and_callers_check() {
        let public = crate::builtin_sources::importable_builtin_namespace(&["zstd".into()])
            .expect("zstd is importable");
        for name in ["compress", "decompress", "create", "open"] {
            assert!(public.functions.contains_key(name), "{name}");
        }
        assert!(!public.functions.contains_key("__aura_open"));
        assert!(crate::std_source_modules().contains(&"zstd"));
        crate::check_source(include_str!("../../../examples/archives/zstd_streams.au"))
            .expect("file streams and tar constructors check");
        crate::check_source(include_str!("../tests/fixtures/run-pass/zstd_frames.au"))
            .expect("a caller can depend on the frame length");
    }
}
