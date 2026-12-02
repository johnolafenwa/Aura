# ADR-0182: Generate an offline HTML API site

- Status: Accepted
- Date: 2026-12-02
- Design checkpoint: [HTML API Docs And Package Formatting](../52-html-docs-and-formatting-design-checkpoint.md)

Markdown and JSON share Aura's checked public API model. HTML uses that model
and collects source locations and type names from the same checked programs.

`aura doc --html DIR` writes a static site with a local search index.
Public types have stable declaration anchors. Signatures link to documented
types visible to their module. The site includes line-numbered copies of the
input sources so links work after moving the output. Those copies include
private declarations, so source files must be suitable for the audience
before publishing the site.

CommonMark docstrings can include code, lists, and links. Raw HTML is shown
as text. Image syntax renders as text links where the URL is allowed.
Remote resources are never loaded by the viewer. The site works from a
filesystem URL and does not need a web server.
