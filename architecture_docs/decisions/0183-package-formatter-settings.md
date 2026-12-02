# ADR-0183: Read formatter settings from the package manifest

- Status: Accepted
- Date: 2026-12-02
- Design checkpoint: [HTML API Docs And Package Formatting](../52-html-docs-and-formatting-design-checkpoint.md)

`aura fmt` and the language server use the same formatter settings. They
read the nearest enclosing package manifest for a source path, or the
working directory for standard input. Untitled editor buffers use defaults.

The optional `[fmt]` table has these keys:

| Key | Accepted Values | Default |
| --- | --- | --- |
| `line_width` | Integer from 20 to 240 | 88 |
| `indent_width` | Integer from 1 to 16 | 4 |
| `quote_style` | `"preserve"`, `"single"`, `"double"` | `"preserve"` |
| `trailing_commas` | `"multiline"`, `"preserve"`, `"never"` | `"multiline"` |
| `sort_imports` | Boolean | `false` |

Reject unknown keys, wrong types, and out-of-range values with `AU2116`.
The formatter still checks the output against the input token stream. The
import option deliberately reorders adjacent bare imports by module path.
Comments, blank lines and conditional suites break a sortable group.
