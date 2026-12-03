use std::collections::BTreeMap;
use std::fmt::Write;
use std::fs;
use std::io;
use std::path::Path;

use aura_compiler::analysis::{ApiDeclaration, ApiMember, ApiModule};
use aura_compiler::ast::Item;
use aura_compiler::{ModuleNamespace, Program};
use pulldown_cmark::{html, Event, Parser, Tag, TagEnd};

const STYLE: &str = include_str!("doc_html.css");
const SEARCH: &str = include_str!("doc_html.js");

pub(super) struct Module {
    api: ApiModule,
    compiler_name: String,
    source: String,
    lines: BTreeMap<String, usize>,
    types: BTreeMap<String, String>,
    namespaces: BTreeMap<String, String>,
}

impl Module {
    pub(super) fn new(api: ApiModule, program: &Program, source: String) -> Self {
        let lines = program
            .module
            .constants
            .iter()
            .map(|constant| (constant.name.clone(), constant.span.line))
            .chain(program.module.items.iter().filter_map(|item| {
                let span = match item {
                    Item::TypeAlias(item) => item.span,
                    Item::Class(item) => item.span,
                    Item::Enum(item) => item.span,
                    Item::Trait(item) => item.span,
                    Item::Function(item) => item.span,
                    Item::ExternFunction(item) => item.span,
                    Item::ExternOpaqueClass(item) => item.span,
                    Item::Impl(_) => return None,
                };
                Some((item.name().to_owned(), span.line))
            }))
            .collect();
        let mut types = program.canonical_type_names.clone();
        types.extend(program.aliases.iter().map(|(name, alias)| {
            (
                name.clone(),
                format!("{}.{}", alias.module_name, alias.decl.name),
            )
        }));
        let mut namespaces = BTreeMap::new();
        for (name, namespace) in &program.imported_modules {
            add_namespace(name, namespace, &mut namespaces);
        }
        Self {
            api,
            compiler_name: program.module_name.clone(),
            source,
            lines,
            types,
            namespaces,
        }
    }

    fn filename(&self) -> String {
        format!("{}.html", self.api.module)
    }

    fn url(&self) -> String {
        encode_url_component(&self.filename())
    }

    fn type_target(&self, name: &str) -> String {
        let local = format!("{}.{name}", self.compiler_name);
        if let Some(canonical) = self.types.get(name) {
            if canonical == name {
                return local;
            }
            return canonical.clone();
        }
        if let Some((prefix, name)) = name.rsplit_once('.') {
            if let Some(namespace) = self.namespaces.get(prefix) {
                return format!("{namespace}.{name}");
            }
            return format!("{prefix}.{name}");
        }
        local
    }
}

fn add_namespace(
    name: &str,
    namespace: &ModuleNamespace,
    namespaces: &mut BTreeMap<String, String>,
) {
    namespaces.insert(name.to_string(), namespace.path.clone());
    for (child, module) in &namespace.modules {
        add_namespace(&format!("{name}.{child}"), module, namespaces);
    }
}

pub(super) fn write_site(directory: &Path, modules: &mut [Module]) -> io::Result<()> {
    modules.sort_by(|left, right| left.api.module.cmp(&right.api.module));
    let links: BTreeMap<_, _> = modules
        .iter()
        .flat_map(|module| {
            let url = module.url();
            module
                .api
                .declarations
                .iter()
                .filter(|entry| {
                    matches!(
                        entry.kind.as_str(),
                        "class" | "enum" | "trait" | "type" | "extern class"
                    )
                })
                .map(move |entry| {
                    (
                        format!("{}.{}", module.compiler_name, entry.name),
                        format!("{url}#{}", encode_url_component(&entry.name)),
                    )
                })
        })
        .collect();
    let module_directory = directory.join("modules");
    let source_directory = directory.join("source");
    fs::create_dir_all(&module_directory)?;
    fs::create_dir_all(&source_directory)?;
    fs::write(directory.join("style.css"), STYLE)?;
    fs::write(directory.join("search.js"), SEARCH)?;
    for module in modules.iter() {
        fs::write(
            module_directory.join(module.filename()),
            module_page(module, &links),
        )?;
        fs::write(
            source_directory.join(module.filename()),
            source_page(module),
        )?;
    }
    fs::write(directory.join("index.html"), index(modules))
}

fn page(title: &str, prefix: &str, body: &str, search: bool) -> String {
    let search_script = if search {
        r#"<script src="search.js" defer></script>"#
    } else {
        ""
    };
    format!(
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>{}</title><link rel=\"stylesheet\" href=\"{prefix}style.css\">{search_script}\n</head><body><main>{body}</main></body></html>\n",
        escape(title)
    )
}

fn index(modules: &[Module]) -> String {
    let mut body = String::from(
        "<h1>API Documentation</h1>\n<label for=\"search\">Search modules and declarations</label>\n<input id=\"search\" type=\"search\">\n<p id=\"search-empty\" hidden aria-live=\"polite\">No matching entries.</p>\n<ul>\n",
    );
    for module in modules {
        let url = module.url();
        let name = escape(&module.api.module);
        writeln!(
            body,
            "<li data-search-entry><a href=\"modules/{url}\">{name}</a></li>"
        )
        .unwrap();
        for entry in &module.api.declarations {
            writeln!(
                body,
                "<li data-search-entry><a href=\"modules/{url}#{}\">{name}.{}</a> <small>{}</small></li>",
                encode_url_component(&entry.name),
                escape(&entry.name),
                escape(&entry.kind)
            )
            .unwrap();
        }
    }
    body.push_str("</ul>\n");
    page("API Documentation", "", &body, true)
}

fn module_page(module: &Module, links: &BTreeMap<String, String>) -> String {
    let mut body = format!(
        "<nav><a href=\"../index.html\">API index</a> · <a href=\"../source/{}\">Source</a></nav>\n<h1>{}</h1>\n",
        module.url(),
        escape(&module.api.module)
    );
    render_doc(&mut body, module.api.doc.as_deref());
    for entry in &module.api.declarations {
        writeln!(
            body,
            "<section id=\"{}\"><h2>{} {}</h2>",
            escape(&entry.name),
            escape(&entry.kind),
            escape(&entry.name)
        )
        .unwrap();
        if let Some(line) = module.lines.get(&entry.name) {
            writeln!(
                body,
                "<a class=\"source-link\" href=\"../source/{}#L{line}\">Source</a>",
                module.url()
            )
            .unwrap();
        }
        render_declaration(&mut body, entry, module, links);
        for method in &entry.methods {
            writeln!(body, "<h3>{}</h3>", escape(&method.name)).unwrap();
            render_declaration(&mut body, method, module, links);
        }
        body.push_str("</section>\n");
    }
    page(&module.api.module, "../", &body, false)
}

fn render_declaration(
    body: &mut String,
    entry: &ApiDeclaration,
    module: &Module,
    links: &BTreeMap<String, String>,
) {
    body.push_str("<pre><code>");
    render_signature(body, &entry.signature, module, links);
    body.push_str("</code></pre>\n");
    render_doc(body, entry.doc.as_deref());
    render_members(body, "Parameters", &entry.parameters, module, links);
    render_members(body, "Fields", &entry.fields, module, links);
    render_members(body, "Variants", &entry.variants, module, links);
}

fn render_members(
    body: &mut String,
    label: &str,
    members: &[ApiMember],
    module: &Module,
    links: &BTreeMap<String, String>,
) {
    if members.is_empty() {
        return;
    }
    writeln!(body, "<h4>{label}</h4><dl>").unwrap();
    for member in members {
        body.push_str("<dt><code>");
        render_signature(body, &member.signature, module, links);
        body.push_str("</code></dt>\n<dd>");
        render_doc(body, member.doc.as_deref());
        body.push_str("</dd>\n");
    }
    body.push_str("</dl>\n");
}

fn render_signature(
    body: &mut String,
    signature: &str,
    module: &Module,
    links: &BTreeMap<String, String>,
) {
    let is_name = |ch: char| ch == '_' || ch == '.' || ch.is_alphanumeric();
    for part in signature.split_inclusive(|ch| !is_name(ch)) {
        let name = part
            .trim_end_matches(|ch| !is_name(ch))
            .trim_end_matches('.');
        let url = if name.is_empty() {
            None
        } else {
            links.get(&module.type_target(name))
        };
        if let Some(url) = url {
            write!(
                body,
                "<a href=\"{url}\">{}</a>{}",
                escape(name),
                escape(&part[name.len()..])
            )
            .unwrap();
        } else {
            body.push_str(&escape(part));
        }
    }
}

fn render_doc(body: &mut String, doc: Option<&str>) {
    let Some(doc) = doc else { return };
    let events = Parser::new(doc).filter_map(|event| match event {
        Event::Html(value) | Event::InlineHtml(value) => Some(Event::Text(value)),
        Event::Start(Tag::Image { .. }) | Event::End(TagEnd::Image) => None,
        other => Some(other),
    });
    let mut allowed_links = Vec::new();
    html::push_html(
        body,
        events.filter_map(|event| match &event {
            Event::Start(Tag::Link { dest_url, .. }) => {
                let allowed = safe_destination(dest_url);
                allowed_links.push(allowed);
                allowed.then_some(event)
            }
            Event::End(TagEnd::Link) => allowed_links.pop().unwrap_or(false).then_some(event),
            _ => Some(event),
        }),
    );
}

fn safe_destination(destination: &str) -> bool {
    let destination = destination.trim();
    if destination.chars().any(char::is_control) {
        return false;
    }
    let scheme = destination.split_once(':').map(|(scheme, _)| scheme);
    match scheme {
        Some(scheme) => ["https", "http", "mailto"]
            .iter()
            .any(|allowed| scheme.eq_ignore_ascii_case(allowed)),
        None => !destination.starts_with(['/', '\\']),
    }
}

fn source_page(module: &Module) -> String {
    let mut body = format!(
        "<nav><a href=\"../index.html\">API index</a> · <a href=\"../modules/{}\">Module</a></nav>\n<h1>Source for {}</h1>\n<pre class=\"source\"><code>",
        module.url(),
        escape(&module.api.module)
    );
    for (index, line) in module.source.lines().enumerate() {
        let number = index + 1;
        writeln!(
            body,
            "<span id=\"L{number}\"><a href=\"#L{number}\">{number}</a> {}</span>",
            escape(line)
        )
        .unwrap();
    }
    body.push_str("</code></pre>\n");
    page(
        &format!("Source for {}", module.api.module),
        "../",
        &body,
        false,
    )
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn encode_url_component(text: &str) -> String {
    let mut url = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.') {
            url.push(char::from(byte));
        } else {
            write!(url, "%{byte:02X}").unwrap();
        }
    }
    url
}
