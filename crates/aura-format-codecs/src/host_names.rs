//! Runtime type names kept with the data format host entry points.

pub struct XmlTypeNames {
    pub reader_handle: &'static str,
    pub name: &'static str,
    pub attribute: &'static str,
    pub namespace_binding: &'static str,
    pub start_element: &'static str,
    pub element: &'static str,
    pub node: &'static str,
    pub event: &'static str,
    pub error: &'static str,
}

pub static XML: XmlTypeNames = XmlTypeNames {
    reader_handle: "xml.__ReaderHandle",
    name: "xml.Name",
    attribute: "xml.Attribute",
    namespace_binding: "xml.NamespaceBinding",
    start_element: "xml.StartElement",
    element: "xml.Element",
    node: "xml.Node",
    event: "xml.Event",
    error: "xml.Error",
};

pub static TOML_VALUE: &str = "toml.Value";
pub static TOML_PARSE_ARGUMENT: &str = "`toml::parse` expects one string";
