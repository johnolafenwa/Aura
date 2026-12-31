use std::collections::BTreeMap;

use crate::ast::{ExternOpaqueClassDecl, TypeRef};
use crate::sema::{ImportedBinding, ModuleNamespace, OpaqueHandleInfo, SharedNamespace};

use super::{
    builtin_enum_info, builtin_span, class_info, function_info, function_only_namespace,
    optional_type_ref, own_param, serialization_namespace, type_ref, value_param,
};

pub(super) fn namespace(name: &str) -> Option<ModuleNamespace> {
    match name {
        "yaml" => Some(yaml_namespace()),
        "xml" => Some(xml_namespace()),
        "toml" => Some(toml_namespace(serialization_namespace(name))),
        _ => None,
    }
}

fn named(name: &str) -> TypeRef {
    type_ref(name, Vec::new())
}

fn list(value: TypeRef) -> TypeRef {
    type_ref("list", vec![value])
}

fn result(value: TypeRef, error: TypeRef) -> TypeRef {
    type_ref("Result", vec![value, error])
}

fn yaml_namespace() -> ModuleNamespace {
    let document = named("json.Value");
    let stream = list(document.clone());
    function_only_namespace(
        "yaml",
        vec![
            function_info(
                "yaml",
                "load",
                vec![value_param("text", named("str"))],
                result(document.clone(), named("str")),
            ),
            function_info(
                "yaml",
                "load_all",
                vec![value_param("text", named("str"))],
                result(stream.clone(), named("str")),
            ),
            function_info(
                "yaml",
                "dump",
                vec![value_param("value", document)],
                result(named("str"), named("str")),
            ),
            function_info(
                "yaml",
                "dump_all",
                vec![value_param("values", stream)],
                result(named("str"), named("str")),
            ),
        ],
    )
}

fn toml_namespace(mut namespace: ModuleNamespace) -> ModuleNamespace {
    let table = type_ref("dict", vec![named("str"), named("toml.Value")]);
    for function in [
        function_info(
            "toml",
            "parse",
            vec![value_param("text", named("str"))],
            result(table.clone(), named("str")),
        ),
        function_info(
            "toml",
            "dumps",
            vec![value_param("value", table)],
            result(named("str"), named("str")),
        ),
    ] {
        let name = function.decl.name.clone();
        namespace.functions.insert(name.clone(), function.clone());
        namespace.all_functions.insert(name, function);
    }
    namespace
}

fn xml_namespace() -> ModuleNamespace {
    let handle = named("xml.__ReaderHandle");
    let element = named("xml.Element");
    let error = named("xml.Error");
    let mut namespace = function_only_namespace(
        "xml",
        vec![
            function_info(
                "xml",
                "__aura_reader",
                vec![own_param("file", named("fs.File"))],
                handle.clone(),
            ),
            function_info(
                "xml",
                "__aura_next",
                vec![value_param("reader", handle)],
                result(optional_type_ref(named("xml.Event")), error.clone()),
            ),
            function_info(
                "xml",
                "__aura_parse",
                vec![value_param("text", named("str"))],
                result(element.clone(), error.clone()),
            ),
            function_info(
                "xml",
                "__aura_dumps",
                vec![value_param("element", element.clone())],
                result(named("str"), error),
            ),
            function_info(
                "xml",
                "__aura_find",
                vec![
                    value_param("element", element.clone()),
                    value_param("path", list(named("str"))),
                ],
                optional_type_ref(element),
            ),
        ],
    );
    let name = "__ReaderHandle".to_string();
    let info = OpaqueHandleInfo {
        module_name: "xml".into(),
        decl: ExternOpaqueClassDecl {
            public: true,
            abi: "C".into(),
            name: name.clone(),
            name_span: builtin_span(),
            span: builtin_span(),
            drop: None,
        },
        drop_symbol: None,
    };
    namespace.opaque_handles.insert(name.clone(), info.clone());
    namespace.all_opaque_handles.insert(name, info);
    namespace
}

// The raw XML self import needs the names its host signatures reference
// while the source part is checked. The full declarations come from xml.au.
// Only source checking needs these placeholders. The host registry keeps
// the source enum names qualified at runtime.
pub(crate) fn xml_source_imports(
    name: &str,
    mut imports: BTreeMap<String, ImportedBinding>,
    registry: &mut BTreeMap<String, SharedNamespace>,
) -> BTreeMap<String, ImportedBinding> {
    if name == "xml" {
        if let Some(ImportedBinding::Module(namespace)) = imports.get_mut("xml") {
            declare_xml_source_names(namespace);
        }
        if let Some(namespace) = registry.get_mut("xml") {
            declare_xml_source_names(namespace);
        }
    }
    imports
}

fn declare_xml_source_names(namespace: &mut ModuleNamespace) {
    namespace
        .classes
        .insert("Element".into(), class_info("xml", "Element"));
    for name in ["Error", "Event"] {
        namespace
            .enums
            .insert(name.into(), builtin_enum_info("xml", name, Vec::new()));
    }
}

#[cfg(test)]
mod tests {
    use crate::builtin_sources::importable_builtin_namespace;

    #[test]
    fn xml_exports_the_reader_without_its_abi_handle() {
        let xml = importable_builtin_namespace(&["xml".to_owned()]).unwrap();
        assert!(xml.classes.contains_key("Reader"));
        assert!(xml.classes.contains_key("Element"));
        assert!(xml.enums.contains_key("Event"));
        assert!(xml.enums.contains_key("Error"));
        assert!(!xml.opaque_handles.contains_key("__ReaderHandle"));
        assert!(!xml.functions.contains_key("__aura_next"));
    }

    #[test]
    fn toml_exports_typed_values_and_the_string_map_surface() {
        let toml = importable_builtin_namespace(&["toml".to_owned()]).unwrap();
        assert_eq!(toml.enums["Value"].variants.len(), 10);
        for name in [
            "parse",
            "dumps",
            "is_valid",
            "parse_string_map",
            "stringify_map",
        ] {
            assert!(toml.functions.contains_key(name));
        }
    }
}
