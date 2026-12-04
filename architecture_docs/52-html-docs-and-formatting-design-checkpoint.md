# HTML API Docs And Package Formatting

## HTML API Docs

`aura doc --html DIR [path ...]` writes an index, one public API page per
module, and local source views. Without a path it uses the package's `src`
directory when run at the package root. Explicit paths retain the Markdown
and JSON discovery rules. Search filters a generated list of modules and
public declarations without a server. Signatures link to documented types
visible in the module. Source links open the corresponding source line.

Use the existing checked API model and render docstrings with CommonMark.
Escape raw HTML and show image descriptions and discard active URLs. Ship the stylesheet and
search script with the output. HTML mode is exclusive with `--json` and
`--out`. Duplicate module names, checker errors and write failures are
reported. The site does not generate pages for dependencies outside the
input or run code in docstrings.

[ADR 0182](decisions/0182-static-api-documentation.md)

## Package Formatting

`[fmt]` in the nearest package's `Aura.toml` may set `line_width`,
`indent_width`, `quote_style`, `trailing_commas`, and `sort_imports`.
The default is today's output. Command-line file formatting, standard
input from the working directory and language-server requests all use
the same loader and formatter. `--check` keeps its existing behavior.

Invalid settings report `AU2116` and leave source text untouched. Quote
changes apply to ordinary strings. Import sorting is opt-in and applies to
consecutive, uncommented top-level import statements. Users should leave
it off where module constant initialization depends on import order. The
formatter preserves commas in single-element parenthesized groups, comments, raw and
triple-quoted strings, and the layout of syntax it keeps verbatim. Width is
a target for bracketed expressions. It does not split bare expressions.

[ADR 0183](decisions/0183-package-formatter-settings.md)
