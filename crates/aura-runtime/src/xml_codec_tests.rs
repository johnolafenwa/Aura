use std::io::{self, BufReader, Read};

use super::{parse, write_tree, Attribute, ErrorKind, Event, Node, XmlReader};

#[test]
fn a_pull_reader_preserves_attributes_namespaces_and_text() {
    let source = "<r xmlns='urn:r' xmlns:p='urn:&amp;' p:id='one&#9;two' id='three'>\r\n<p:x/>α&amp;&#x1F600;<![CDATA[ <z> ]]></r>";
    let buffered = BufReader::with_capacity(3, source.as_bytes());
    let mut reader = XmlReader::new(buffered);
    let Event::Start(start) = reader.next_event().unwrap().unwrap() else {
        panic!("expected a start event");
    };
    assert_eq!(start.name.namespace.as_deref(), Some("urn:r"));
    assert_eq!(start.namespaces[1].prefix.as_deref(), Some("p"));
    assert_eq!(start.namespaces[1].uri, "urn:&");
    assert_eq!(start.attributes[0].name.namespace.as_deref(), Some("urn:&"));
    assert_eq!(start.attributes[0].name.local, "id");
    assert_eq!(start.attributes[0].value, "one\ttwo");
    assert_eq!(start.attributes[1].name.namespace, None);
    assert_eq!(reader.next_event().unwrap(), Some(Event::Text("\n".into())));
    let Event::Start(child) = reader.next_event().unwrap().unwrap() else {
        panic!("expected a child start event");
    };
    assert_eq!(child.name.local, "x");
    assert_eq!(child.name.namespace.as_deref(), Some("urn:&"));
    assert_eq!(reader.next_event().unwrap(), Some(Event::End(child.name)));
    let mut text = String::new();
    while let Some(Event::Text(part)) = reader.next_event().unwrap() {
        text.push_str(&part);
    }
    assert_eq!(text, "α&😀 <z> ");
    assert_eq!(reader.next_event().unwrap(), None);
    assert_eq!(reader.next_event().unwrap(), None);
}

#[test]
fn tree_lookup_and_output_preserve_mixed_content_and_escapes() {
    let mut tree =
        parse("<r xmlns:p='urn:p'>before<p:item id='&quot;&amp;&apos;&lt;'/><p:item/>after</r>")
            .unwrap();
    assert_eq!(tree.find(&[]), Some(&tree));
    assert!(tree.find(&["missing"]).is_none());
    assert_eq!(
        tree.find(&["p:item"]).unwrap().tag.attributes[0].value,
        "\"&'<"
    );
    assert_eq!(tree.children[0], Node::Text("before".into()));
    assert_eq!(tree.children[3], Node::Text("after".into()));

    let Node::Element(child) = &mut tree.children[1] else {
        panic!("expected an element");
    };
    child.tag.attributes[0].value = "a\r\n\t\u{10000}<\"&".into();
    child.children.push(Node::Text("x\r\n<&]]>".into()));

    let mut output = Vec::new();
    write_tree(&mut output, &tree).unwrap();
    let output = String::from_utf8(output).unwrap();
    assert!(output.contains("&amp;") && output.contains("&lt;") && output.contains("&quot;"));
    assert_eq!(parse(&output).unwrap(), tree);
}

#[test]
fn dtds_and_non_predefined_entities_are_rejected() {
    for source in [
        "<!DOCTYPE r><r/>",
        "<!DOCTYPE r SYSTEM 'never-open.dtd'><r/>",
    ] {
        let error = parse(source).unwrap_err();
        assert_eq!(error.kind, ErrorKind::DoctypeForbidden);
        assert_eq!(error.offset, 0);
    }
    for source in ["<r>&other;</r>", "<r id='&other;'/>"] {
        assert_eq!(parse(source).unwrap_err().kind, ErrorKind::Syntax);
    }
}

#[test]
fn malformed_documents_and_unsupported_declarations_are_rejected() {
    for source in [
        "",
        "<r>",
        "<r></other>",
        "<r/><r/>",
        "before<r/>",
        "<r/>after",
        "<p:r/>",
        "<:r/>",
        "<r:/>",
        "<r a:b:c='' xmlns:a='urn:a'/>",
        "<r a='<'/>",
        "<r>]]></r>",
        "<?xml version='1.0' mystery='x'?><r/>",
        "<?xml version='1.0' standalone='yes' encoding='UTF-8'?><r/>",
        "<?xml version='1.0' encoding='UTF-8' encoding='UTF-8'?><r/>",
        "<r>&#1;</r>",
        "<r><!--a--b--></r>",
        "<r xmlns:p='urn:x' xmlns:q='urn:&#120;' p:id='1' q:id='2'/>",
        "<r xmlns:p='http://www.w3.org/XML/1998/nam&#101;space'/>",
    ] {
        assert_eq!(
            parse(source).unwrap_err().kind,
            ErrorKind::Syntax,
            "{source}"
        );
    }
    for source in [
        "<?xml version='1.1'?><r/>",
        "<?xml version='1.0' encoding='ISO-8859-1'?><r/>",
    ] {
        assert_eq!(
            parse(source).unwrap_err().kind,
            ErrorKind::UnsupportedDeclaration
        );
    }
}

#[test]
fn namespace_scopes_resume_after_a_child_ends() {
    let tree =
        parse("<a xmlns='a' xmlns:p='p'><p:b xmlns:p='q'><c xmlns=''/></p:b><p:d/></a>").unwrap();
    assert_eq!(
        tree.find(&["p:b"]).unwrap().tag.name.namespace.as_deref(),
        Some("q")
    );
    assert_eq!(tree.find(&["p:b", "c"]).unwrap().tag.name.namespace, None);
    assert_eq!(
        tree.find(&["p:d"]).unwrap().tag.name.namespace.as_deref(),
        Some("p")
    );
}

#[test]
fn malformed_writer_input_reports_an_error() {
    let mut tree = parse("<r id='a'/>").unwrap();
    let duplicate = tree.tag.attributes[0].clone();
    tree.tag.attributes.push(duplicate);
    assert_eq!(
        write_tree(Vec::new(), &tree).unwrap_err().kind,
        ErrorKind::Syntax
    );
    tree.tag.attributes.pop();
    let Attribute { name, .. } = &mut tree.tag.attributes[0];
    name.qualified = "p:id".into();
    assert_eq!(
        write_tree(Vec::new(), &tree).unwrap_err().kind,
        ErrorKind::Syntax
    );
    tree.tag.attributes.clear();
    tree.children.push(Node::Text("\u{0003}".into()));
    assert_eq!(
        write_tree(Vec::new(), &tree).unwrap_err().kind,
        ErrorKind::Syntax
    );
}

#[test]
fn reader_is_incremental_and_reports_io_errors() {
    struct Broken(bool);

    impl Read for Broken {
        fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
            if self.0 {
                return Err(io::Error::from(io::ErrorKind::BrokenPipe));
            }
            self.0 = true;
            output[..3].copy_from_slice(b"<r>");
            Ok(3)
        }
    }

    let mut reader = XmlReader::new(BufReader::new(Broken(false)));
    assert!(matches!(
        reader.next_event().unwrap(),
        Some(Event::Start(_))
    ));
    let error = reader.next_event().unwrap_err();
    assert_eq!(error.kind, ErrorKind::Io(io::ErrorKind::BrokenPipe));
    assert_eq!(reader.next_event().unwrap(), None);
}

#[test]
fn depth_limit_counts_elements_instead_of_text() {
    let document = |depth| format!("{}x{}", "<a>".repeat(depth), "</a>".repeat(depth));
    assert!(parse(&document(128)).is_ok());
    assert_eq!(parse(&document(129)).unwrap_err().kind, ErrorKind::Limit);
}

#[test]
fn forms_with_or_without_declarations_have_the_same_tree() {
    let source = "<?xml version='1.0' encoding='utf-8' standalone='yes'?>\r\n<!--intro--><?work done?><é:_x-9 xmlns:é='urn:sample' xml:lang='en'/><!--end-->";
    let element = parse(source).unwrap();
    assert_eq!(element.tag.name.qualified, "é:_x-9");
    assert_eq!(element.tag.name.namespace.as_deref(), Some("urn:sample"));
    let language = &element.tag.attributes[0];
    assert_eq!(language.name.local, "lang");
    assert_eq!(
        language.name.namespace.as_deref(),
        Some("http://www.w3.org/XML/1998/namespace")
    );
    for source in [
        "<?xml?><a/>",
        "<?xml encoding='UTF-8' version='1.0'?><a/>",
        "<?xml version='1.0' standalone='x'?><a/>",
        " <?xml version='1.0'?><a/>",
        "<?1invalid?><a/>",
        "&#x20;<a/>",
        "<![CDATA[]]><a/>",
        "<a xmlns:p=''/>",
        "<a xmlns:xml='incorrect'/>",
        "<a xmlns='http://www.w3.org/2000/xmlns/'/>",
    ] {
        let error = parse(source).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Syntax, "{source}");
        assert!(error.to_string().starts_with("XML at byte "));
    }
}

#[test]
fn tree_writer_reports_sink_errors_and_checks_constructed_names() {
    use std::io::Write;

    struct Limited(usize);
    impl Write for Limited {
        fn write(&mut self, input: &[u8]) -> io::Result<usize> {
            if self.0 == 0 {
                return Err(io::Error::from(io::ErrorKind::BrokenPipe));
            }
            let length = self.0.min(input.len());
            self.0 -= length;
            Ok(length)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    for (source, allowance) in [
        ("<a/>", 0),
        ("<a>x</a>", 0),
        ("<a>x</a>", 3),
        ("<a>x</a>", 4),
    ] {
        let error = write_tree(Limited(allowance), &parse(source).unwrap()).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Io(io::ErrorKind::BrokenPipe));
    }

    let mut tree = parse("<a xmlns='urn:a' x='value'/>").unwrap();
    tree.tag.name.namespace = None;
    assert_eq!(
        write_tree(Vec::new(), &tree).unwrap_err().kind,
        ErrorKind::Syntax
    );
    tree.tag.name.namespace = Some("urn:a".into());
    tree.tag.attributes[0].name.qualified = "xmlns".into();
    assert_eq!(
        write_tree(Vec::new(), &tree).unwrap_err().kind,
        ErrorKind::Syntax
    );
    tree.tag.attributes[0].name.qualified = "x".into();
    tree.tag.attributes[0].value = "\u{1}".into();
    assert_eq!(
        write_tree(Vec::new(), &tree).unwrap_err().kind,
        ErrorKind::Syntax
    );
    tree.tag.namespaces.push(tree.tag.namespaces[0].clone());
    assert_eq!(
        write_tree(Vec::new(), &tree).unwrap_err().kind,
        ErrorKind::Syntax
    );
}

#[test]
fn writer_rejects_constructed_trees_beyond_the_depth_limit() {
    let leaf = parse("<leaf/>").unwrap();
    let mut tree = leaf.clone();
    for _ in 0..128 {
        tree = super::Element {
            tag: leaf.tag.clone(),
            children: vec![Node::Element(tree)],
        };
    }
    assert_eq!(
        write_tree(Vec::new(), &tree).unwrap_err().kind,
        ErrorKind::Limit
    );
}

#[test]
fn element_names_allow_non_ascii_letters_and_combining_marks() {
    for name in [
        "Ωμέγα",
        "ᴬ-name",
        "ⁱ.3",
        "文字",
        "ﷰ",
        "𐀀a",
        "a\u{0301}\u{00b7}b",
    ] {
        let element = parse(&format!("<{name}/>")).unwrap();
        assert_eq!(element.tag.name.qualified, name);
        let mut output = Vec::new();
        write_tree(&mut output, &element).unwrap();
        assert_eq!(String::from_utf8(output).unwrap(), format!("<{name}/>"));
    }
}
