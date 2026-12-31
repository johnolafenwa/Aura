# template_page

Renders a shop page of 9 KB from a Jinja template.

- **Aura** gives the same bytes as `minijinja` for what the template uses:
  variables with dotted paths, the filters `upper`, `length`, `default` and
  `safe`, `if` with `elif` and `else`, `for` with `loop.index` and `loop.last`,
  and HTML escaping. It leaves out the rest of Jinja.
- **Ordinary Rust** renders the same way, with the same tree and values.
- **Expert Rust** is `minijinja` with the page data converted once and one
  reused buffer.

Rust template crates that compile templates at build time are faster still.
They do a different job.
