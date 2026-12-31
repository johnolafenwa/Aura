# markdown_html

Renders Markdown documents of about 40 KB to HTML.

- **Aura** gives the same bytes as `pulldown-cmark` for what these documents
  use: headings, paragraphs, tight and loose lists, nested lists, tables,
  fenced code, quotes, rules, emphasis, code spans, links and backslash
  escapes. It leaves out reference links, images, HTML, entities, indented
  code, setext headings, lazy continuation and the full emphasis rules.
- **Ordinary Rust** works the same way, on borrowed lines.
- **Expert Rust** is `pulldown-cmark` into one reused string. It knows all of
  Markdown, and is slower here than ordinary Rust, so ordinary Rust is the
  time to beat.
