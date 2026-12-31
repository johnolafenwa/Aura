# grep_regex

Searches the log of `grep_literal` with five regular expressions.

- **Aura** uses its `regex` module, which calls the Rust `regex` crate. That
  crate is a small part of Aura's time here, so the program counts as Aura
  code. This has to be checked again when the rest gets faster.
- **Ordinary Rust** calls the `regex` crate on each line.
- **Expert Rust** is ripgrep's own search crates, on the whole buffer.
