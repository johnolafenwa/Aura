//! Parser entry points that keep dependency code local to format users.

// Standalone native runtime archives keep these objects outside their fat
// LTO unit so the linker can discard the parser's constant pools. Rust
// executables that embed the interpreter use whole-program LTO so its
// optimizer preserves the standard-library references between crates.
#![cfg_attr(not(feature = "interpreter-lto"), no_builtins)]

pub mod host_names;
pub mod xml;
pub mod yaml;

pub fn parse_toml(source: &str) -> Result<toml_edit::Table, toml_edit::TomlError> {
    toml_edit::ImDocument::parse(source).map(toml_edit::ImDocument::into_table)
}

pub fn dumps_toml(table: toml_edit::InlineTable) -> String {
    toml_edit::DocumentMut::from(table.into_table()).to_string()
}

pub enum HostOperation {
    YamlLoad,
    YamlLoadAll,
    YamlDump,
    YamlDumpAll,
    XmlReader,
    XmlNext,
    XmlParse,
    XmlDumps,
    XmlFind,
    TomlParse,
    TomlDumps,
}

/// Look up the interpreter entry without putting its names in the runtime's
/// shared native constant pool.
pub fn host_operation(name: &str) -> Option<HostOperation> {
    use HostOperation::*;

    Some(match name {
        "yaml::load" => YamlLoad,
        "yaml::load_all" => YamlLoadAll,
        "yaml::dump" => YamlDump,
        "yaml::dump_all" => YamlDumpAll,
        "xml::__aura_reader" => XmlReader,
        "xml::__aura_next" => XmlNext,
        "xml::__aura_parse" => XmlParse,
        "xml::__aura_dumps" => XmlDumps,
        "xml::__aura_find" => XmlFind,
        "toml::parse" => TomlParse,
        "toml::dumps" => TomlDumps,
        _ => return None,
    })
}
