//! Streaming UTF-8 XML 1.0 reader and tree writer.

use std::collections::HashSet;
use std::fmt;
use std::io::{self, BufRead, Write};

use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event as RawEvent};
use quick_xml::name::{Namespace, NamespaceResolver, PrefixDeclaration, QName, ResolveResult};
use quick_xml::{Reader, Writer, XmlVersion};

const MAX_DEPTH: usize = 128;
const XML_NAMESPACE: &str = "http://www.w3.org/XML/1998/namespace";
const XMLNS_NAMESPACE: &str = "http://www.w3.org/2000/xmlns/";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ErrorKind {
    Io(io::ErrorKind),
    Syntax,
    DoctypeForbidden,
    UnsupportedDeclaration,
    Limit,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Error {
    pub kind: ErrorKind,
    pub offset: u64,
    pub message: String,
}

impl Error {
    fn new(kind: ErrorKind, offset: u64, message: impl Into<String>) -> Self {
        Self {
            kind,
            offset,
            message: message.into(),
        }
    }

    fn syntax(offset: u64, message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Syntax, offset, message)
    }

    fn io(offset: u64, error: &io::Error) -> Self {
        Self::new(ErrorKind::Io(error.kind()), offset, error.to_string())
    }

    fn depth(offset: u64) -> Self {
        Self::new(
            ErrorKind::Limit,
            offset,
            format!("XML nesting exceeds {MAX_DEPTH} elements"),
        )
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "XML at byte {}: {}", self.offset, self.message)
    }
}

impl std::error::Error for Error {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Name {
    pub qualified: String,
    pub local: String,
    pub namespace: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Attribute {
    pub name: Name,
    pub value: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NamespaceBinding {
    pub prefix: Option<String>,
    pub uri: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StartElement {
    pub name: Name,
    pub attributes: Vec<Attribute>,
    pub namespaces: Vec<NamespaceBinding>,
}

/// An element that could not be read from a host value.
pub enum TreeError {
    Invalid,
    Depth,
}

impl StartElement {
    /// Collect validated parts into the same representation as a parsed tag.
    pub fn from_parts(
        name: Name,
        attributes: &mut dyn Iterator<Item = Result<Attribute, TreeError>>,
        namespaces: &mut dyn Iterator<Item = Result<NamespaceBinding, TreeError>>,
    ) -> Result<Self, TreeError> {
        Ok(Self {
            name,
            attributes: attributes.collect::<Result<_, _>>()?,
            namespaces: namespaces.collect::<Result<_, _>>()?,
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Event {
    Start(StartElement),
    End(Name),
    Text(String),
}

/// Pulls events from a buffered stream. An error ends the stream.
pub struct XmlReader<R> {
    source: Reader<R>,
    buffer: Vec<u8>,
    state: ReadState,
    finished: bool,
}

#[derive(Default)]
struct ReadState {
    namespaces: NamespaceResolver,
    depth: usize,
    has_root: bool,
    past_start: bool,
}

impl<R: BufRead> XmlReader<R> {
    pub fn new(source: R) -> Self {
        let mut source = Reader::from_reader(source);
        source.config_mut().expand_empty_elements = true;
        source.config_mut().check_comments = true;
        Self {
            source,
            buffer: Vec::new(),
            state: ReadState::default(),
            finished: false,
        }
    }

    pub fn next_event(&mut self) -> Result<Option<Event>, Error> {
        if self.finished {
            return Ok(None);
        }
        loop {
            self.buffer.clear();
            let offset = self.source.buffer_position();
            let raw = self.source.read_event_into(&mut self.buffer);
            let eof = matches!(raw, Ok(RawEvent::Eof));
            let event = match raw {
                Ok(raw) => self.state.event(raw, offset),
                Err(quick_xml::Error::Io(error)) => Err(Error::io(offset, &error)),
                Err(error) => Err(Error::syntax(
                    self.source.error_position(),
                    error.to_string(),
                )),
            };
            if eof || event.is_err() {
                self.finished = true;
            }
            if self.finished || !matches!(event, Ok(None)) {
                return event;
            }
        }
    }
}

impl ReadState {
    fn event(&mut self, event: RawEvent<'_>, offset: u64) -> Result<Option<Event>, Error> {
        let past_start = std::mem::replace(&mut self.past_start, true);
        match event {
            RawEvent::Start(raw) => self.start(&raw, offset).map(|tag| Some(Event::Start(tag))),
            RawEvent::End(raw) => {
                let name = resolve(&self.namespaces, raw.name().0, true, offset)?;
                self.depth -= 1;
                self.namespaces.pop();
                Ok(Some(Event::End(name)))
            }
            RawEvent::Text(text) => {
                if text.contains("]]>") {
                    return Err(Error::syntax(
                        offset,
                        "character data contains literal ']]>'",
                    ));
                }
                self.text(&text.xml10_content(), offset)
            }
            RawEvent::CData(text) if self.depth > 0 => self.text(&text.xml10_content(), offset),
            RawEvent::GeneralRef(reference) if self.depth > 0 => {
                let scalar = reference
                    .resolve_char_ref()
                    .map_err(|error| Error::syntax(offset, error.to_string()))?;
                if let Some(scalar) = scalar {
                    self.text(scalar.encode_utf8(&mut [0; 4]), offset)
                } else {
                    let text = resolve_predefined_entity(&reference)
                        .ok_or_else(|| Error::syntax(offset, "unknown XML entity reference"))?;
                    self.text(text, offset)
                }
            }
            RawEvent::Decl(declaration) if !past_start => {
                check_declaration(&declaration, offset)?;
                Ok(None)
            }
            RawEvent::DocType(_) => Err(Error::new(
                ErrorKind::DoctypeForbidden,
                offset,
                "document type declarations are forbidden",
            )),
            RawEvent::Comment(text) => {
                valid_characters(&text, offset)?;
                Ok(None)
            }
            RawEvent::PI(instruction) => {
                if instruction.target().eq_ignore_ascii_case("xml")
                    || !xml_name(instruction.target(), true)
                {
                    return Err(Error::syntax(
                        offset,
                        "invalid processing instruction target",
                    ));
                }
                valid_characters(&instruction, offset)?;
                Ok(None)
            }
            RawEvent::Eof if self.has_root && self.depth == 0 => Ok(None),
            RawEvent::Eof => Err(Error::syntax(offset, "missing or incomplete root element")),
            RawEvent::Decl(_) => Err(Error::syntax(offset, "misplaced XML declaration")),
            RawEvent::CData(_) | RawEvent::GeneralRef(_) => Err(Error::syntax(
                offset,
                "expected content inside the root element",
            )),
            RawEvent::Empty(_) => Err(Error::syntax(offset, "unexpected empty element event")),
        }
    }

    fn start(&mut self, raw: &BytesStart<'_>, offset: u64) -> Result<StartElement, Error> {
        if self.depth == MAX_DEPTH {
            return Err(Error::depth(offset));
        }
        if self.depth == 0 && std::mem::replace(&mut self.has_root, true) {
            return Err(Error::syntax(offset, "expected exactly one root element"));
        }
        self.depth += 1;

        let mut namespaces = Vec::new();
        let mut attributes = Vec::new();
        for attribute in raw.attributes() {
            let attribute = attribute.map_err(|error| Error::syntax(offset, error.to_string()))?;
            if attribute.value.contains('<') {
                return Err(Error::syntax(offset, "an attribute contains a literal '<'"));
            }
            let value = attribute
                .normalized_value(XmlVersion::Implicit1_0)
                .map_err(|error| Error::syntax(offset, error.to_string()))?
                .into_owned();
            valid_characters(&value, offset)?;
            match attribute.key.as_namespace_binding() {
                Some(prefix) => namespaces.push(NamespaceBinding {
                    prefix: match prefix {
                        PrefixDeclaration::Default => None,
                        PrefixDeclaration::Named(prefix) => Some(prefix.to_owned()),
                    },
                    uri: value,
                }),
                None => attributes.push((attribute.key.0, value)),
            }
        }
        open_scope(&mut self.namespaces, &namespaces, offset)?;
        let name = resolve(&self.namespaces, raw.name().0, true, offset)?;
        let mut decoded = Vec::with_capacity(attributes.len());
        let mut names = HashSet::new();
        for (key, value) in attributes {
            let name = resolve(&self.namespaces, key, false, offset)?;
            if !names.insert((name.namespace.clone(), name.local.clone())) {
                return Err(Error::syntax(offset, "duplicate expanded attribute name"));
            }
            decoded.push(Attribute { name, value });
        }
        Ok(StartElement {
            name,
            attributes: decoded,
            namespaces,
        })
    }

    fn text(&self, value: &str, offset: u64) -> Result<Option<Event>, Error> {
        valid_characters(value, offset)?;
        if self.depth == 0 {
            if value
                .bytes()
                .all(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
            {
                return Ok(None);
            }
            return Err(Error::syntax(
                offset,
                "unexpected text outside the root element",
            ));
        }
        Ok(Some(Event::Text(value.to_owned())))
    }
}

fn check_declaration(declaration: &BytesDecl<'_>, offset: u64) -> Result<(), Error> {
    let tag = BytesStart::from_content(declaration.as_ref(), "xml".len());
    let mut attributes = tag
        .attributes()
        .map(|attribute| attribute.map_err(|error| Error::syntax(offset, error.to_string())));
    let Some(version) = attributes.next().transpose()? else {
        return Err(Error::syntax(offset, "XML declaration needs a version"));
    };
    if version.key.0 != "version" {
        return Err(Error::syntax(offset, "XML version must be declared first"));
    }
    let unsupported = || {
        Error::new(
            ErrorKind::UnsupportedDeclaration,
            offset,
            "expected a UTF-8 XML 1.0 document",
        )
    };
    if version.value != "1.0" {
        return Err(unsupported());
    }
    let mut seen_encoding = false;
    let mut seen_standalone = false;
    for attribute in attributes {
        let attribute = attribute?;
        match attribute.key.0 {
            "encoding" if !seen_encoding && !seen_standalone => {
                if !attribute.value.eq_ignore_ascii_case("UTF-8") {
                    return Err(unsupported());
                }
                seen_encoding = true;
            }
            "standalone" if !seen_standalone => {
                if attribute.value != "yes" && attribute.value != "no" {
                    return Err(Error::syntax(offset, "invalid standalone value"));
                }
                seen_standalone = true;
            }
            _ => return Err(Error::syntax(offset, "invalid XML declaration attribute")),
        }
    }
    Ok(())
}

fn open_scope(
    resolver: &mut NamespaceResolver,
    bindings: &[NamespaceBinding],
    offset: u64,
) -> Result<(), Error> {
    resolver
        .push(&BytesStart::new("scope"))
        .map_err(|error| Error::syntax(offset, error.to_string()))?;
    let mut prefixes = HashSet::new();
    for binding in bindings {
        let prefix = binding.prefix.as_deref();
        if !prefixes.insert(prefix) {
            return Err(Error::syntax(offset, "duplicate namespace declaration"));
        }
        if prefix.is_some_and(|prefix| !xml_name(prefix, false) || binding.uri.is_empty())
            || binding.uri == XMLNS_NAMESPACE
            || (binding.uri == XML_NAMESPACE && prefix != Some("xml"))
        {
            return Err(Error::syntax(offset, "invalid namespace declaration"));
        }
        valid_characters(&binding.uri, offset)?;
        let prefix = prefix.map_or(PrefixDeclaration::Default, PrefixDeclaration::Named);
        resolver
            .add(prefix, Namespace(&binding.uri))
            .map_err(|error| Error::syntax(offset, error.to_string()))?;
    }
    Ok(())
}

fn resolve(
    resolver: &NamespaceResolver,
    qualified: &str,
    element: bool,
    offset: u64,
) -> Result<Name, Error> {
    let (prefix, local) = qualified
        .split_once(':')
        .map_or((None, qualified), |(prefix, local)| (Some(prefix), local));
    if !xml_name(local, false)
        || prefix.is_some_and(|prefix| !xml_name(prefix, false) || prefix == "xmlns")
    {
        return Err(Error::syntax(
            offset,
            format!("invalid XML name {qualified:?}"),
        ));
    }
    let (namespace, _) = resolver.resolve(QName(qualified), element);
    let namespace = match namespace {
        ResolveResult::Unbound => None,
        ResolveResult::Bound(namespace) => Some(namespace.0.to_owned()),
        ResolveResult::Unknown(prefix) => {
            return Err(Error::syntax(
                offset,
                format!("unbound XML prefix {prefix:?}"),
            ))
        }
    };
    Ok(Name {
        qualified: qualified.to_owned(),
        local: local.to_owned(),
        namespace,
    })
}

fn xml_name(name: &str, allow_colon: bool) -> bool {
    fn start(character: char, allow_colon: bool) -> bool {
        matches!(character, 'A'..='Z' | 'a'..='z' | '_'
            | '\u{C0}'..='\u{D6}' | '\u{D8}'..='\u{F6}' | '\u{F8}'..='\u{2FF}'
            | '\u{370}'..='\u{37D}' | '\u{37F}'..='\u{1FFF}' | '\u{200C}'..='\u{200D}'
            | '\u{2070}'..='\u{218F}' | '\u{2C00}'..='\u{2FEF}' | '\u{3001}'..='\u{D7FF}'
            | '\u{F900}'..='\u{FDCF}' | '\u{FDF0}'..='\u{FFFD}' | '\u{10000}'..='\u{EFFFF}')
            || (allow_colon && character == ':')
    }
    let mut characters = name.chars();
    characters.next().is_some_and(|character| start(character, allow_colon))
        && characters.all(|character| {
            start(character, allow_colon)
                || matches!(character, '-' | '.' | '0'..='9' | '\u{B7}' | '\u{300}'..='\u{36F}' | '\u{203F}'..='\u{2040}')
        })
}

fn valid_characters(value: &str, offset: u64) -> Result<(), Error> {
    if value.chars().all(|character| {
        matches!(character, '\t' | '\n' | '\r'
        | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}')
    }) {
        Ok(())
    } else {
        Err(Error::syntax(offset, "invalid XML 1.0 character"))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Element {
    pub tag: StartElement,
    pub children: Vec<Node>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Node {
    Element(Element),
    Text(String),
}

impl Element {
    /// Collect children while keeping their allocations with the XML codec.
    pub fn collect_children(
        children: &mut dyn Iterator<Item = Result<Node, TreeError>>,
    ) -> Result<Vec<Node>, TreeError> {
        children.collect()
    }

    /// Finds the first element matching a direct-child path relative to this element.
    pub fn find(&self, path: &[&str]) -> Option<&Self> {
        let Some((name, remaining)) = path.split_first() else {
            return Some(self);
        };
        self.children.iter().find_map(|child| match child {
            Node::Element(element) if element.tag.name.qualified == *name => {
                element.find(remaining)
            }
            _ => None,
        })
    }
}

/// Reads a complete XML document into a small mixed-content tree.
pub fn read_tree<R: BufRead>(source: R) -> Result<Element, Error> {
    let mut reader = XmlReader::new(source);
    let mut stack = Vec::<Element>::new();
    let mut root = None;
    while let Some(event) = reader.next_event()? {
        match event {
            Event::Start(tag) => stack.push(Element {
                tag,
                children: Vec::new(),
            }),
            Event::End(_) => {
                let element = stack.pop().expect("validated end follows a start");
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(Node::Element(element));
                } else {
                    root = Some(element);
                }
            }
            Event::Text(text) => {
                let parent = stack
                    .last_mut()
                    .expect("validated text is inside an element");
                if let Some(Node::Text(previous)) = parent.children.last_mut() {
                    previous.push_str(&text);
                } else {
                    parent.children.push(Node::Text(text));
                }
            }
        }
    }
    Ok(root.expect("validated XML has a root"))
}

pub fn parse(text: &str) -> Result<Element, Error> {
    read_tree(text.as_bytes())
}

/// A reader whose parser is instantiated in the codec crate.
pub struct Stream(XmlReader<Box<dyn BufRead + Send>>);

impl Stream {
    pub fn new(input: Box<dyn BufRead + Send>) -> Self {
        Self(XmlReader::new(input))
    }

    pub fn next_event(&mut self) -> Result<Option<Event>, Error> {
        self.0.next_event()
    }
}

/// Encode the tree as UTF-8.
pub fn dumps(root: &Element) -> Result<String, Error> {
    let mut bytes = Vec::new();
    write_tree(&mut bytes, root)?;
    Ok(String::from_utf8(bytes).expect("XML writer emits UTF-8"))
}

/// Writes XML 1.0 from a mixed-content tree to a UTF-8 byte sink.
pub fn write_tree<W: Write>(sink: W, root: &Element) -> Result<(), Error> {
    write_element(
        &mut Writer::new(sink),
        &mut NamespaceResolver::default(),
        root,
        1,
    )
}

fn write_element<W: Write>(
    writer: &mut Writer<W>,
    resolver: &mut NamespaceResolver,
    element: &Element,
    depth: usize,
) -> Result<(), Error> {
    if depth > MAX_DEPTH {
        return Err(Error::depth(0));
    }
    open_scope(resolver, &element.tag.namespaces, 0)?;
    let name = &element.tag.name;
    if resolve(resolver, &name.qualified, true, 0)? != *name {
        return Err(Error::syntax(
            0,
            "element name disagrees with its namespace binding",
        ));
    }
    let mut start = BytesStart::new(&name.qualified);
    for binding in &element.tag.namespaces {
        let attribute = binding
            .prefix
            .as_ref()
            .map_or_else(|| "xmlns".to_owned(), |prefix| format!("xmlns:{prefix}"));
        start.push_attribute((attribute.as_str(), binding.uri.as_str()));
    }
    let mut names = HashSet::new();
    for attribute in &element.tag.attributes {
        let name = &attribute.name;
        if name.qualified == "xmlns"
            || resolve(resolver, &name.qualified, false, 0)? != *name
            || !names.insert((&name.namespace, &name.local))
        {
            return Err(Error::syntax(
                0,
                "invalid, unbound, or duplicate attribute name",
            ));
        }
        valid_characters(&attribute.value, 0)?;
        start.push_attribute((name.qualified.as_str(), attribute.value.as_str()));
    }
    if element.children.is_empty() {
        writer
            .write_event(RawEvent::Empty(start))
            .map_err(|error| Error::io(0, &error))?;
    } else {
        writer
            .write_event(RawEvent::Start(start))
            .map_err(|error| Error::io(0, &error))?;
        for child in &element.children {
            match child {
                Node::Element(child) => write_element(writer, resolver, child, depth + 1)?,
                Node::Text(text) => {
                    valid_characters(text, 0)?;
                    writer
                        .write_event(RawEvent::Text(BytesText::new(text)))
                        .map_err(|error| Error::io(0, &error))?;
                }
            }
        }
        writer
            .write_event(RawEvent::End(BytesEnd::new(&name.qualified)))
            .map_err(|error| Error::io(0, &error))?;
    }
    resolver.pop();
    Ok(())
}

#[cfg(test)]
#[path = "xml_codec_tests.rs"]
mod tests;
