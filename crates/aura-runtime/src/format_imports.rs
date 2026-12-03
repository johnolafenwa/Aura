use crate::runtime_value::host_builtins::HostBuiltinFn;

#[cfg(any(test, feature = "data-formats-preview"))]
pub(crate) use crate::toml_values::{host_dumps as toml_dumps, host_parse as toml_parse};
#[cfg(any(test, feature = "data-formats-preview"))]
pub(crate) use crate::xml_host::{xml_dumps, xml_find, xml_next, xml_parse, xml_reader};
#[cfg(any(test, feature = "data-formats-preview"))]
pub(crate) use crate::yaml_host::{
    host_dump as yaml_dump, host_dump_all as yaml_dump_all, host_load as yaml_load,
    host_load_all as yaml_load_all,
};

#[cfg(not(any(test, feature = "data-formats-preview")))]
pub(crate) use disabled::*;

pub(crate) fn host_function(name: &str) -> Option<HostBuiltinFn> {
    use aura_format_codecs::HostOperation::*;

    Some(match aura_format_codecs::host_operation(name)? {
        YamlLoad => yaml_load,
        YamlLoadAll => yaml_load_all,
        YamlDump => yaml_dump,
        YamlDumpAll => yaml_dump_all,
        XmlReader => xml_reader,
        XmlNext => xml_next,
        XmlParse => xml_parse,
        XmlDumps => xml_dumps,
        XmlFind => xml_find,
        TomlParse => toml_parse,
        TomlDumps => toml_dumps,
    })
}

#[cfg(not(any(test, feature = "data-formats-preview")))]
mod disabled {
    use crate::diag::{Diagnostic, Result};
    use crate::runtime_value::Value;

    pub(crate) fn unavailable(
        _args: Vec<Value>,
        _program_args: Option<&[String]>,
    ) -> Result<Value> {
        Err(Diagnostic::new(
            "the runtime was built without data format codecs",
        ))
    }

    pub(crate) use unavailable as toml_dumps;
    pub(crate) use unavailable as toml_parse;
    pub(crate) use unavailable as xml_dumps;
    pub(crate) use unavailable as xml_find;
    pub(crate) use unavailable as xml_next;
    pub(crate) use unavailable as xml_parse;
    pub(crate) use unavailable as xml_reader;
    pub(crate) use unavailable as yaml_dump;
    pub(crate) use unavailable as yaml_dump_all;
    pub(crate) use unavailable as yaml_load;
    pub(crate) use unavailable as yaml_load_all;
}
