# json_points

Decodes map outlines, which are mostly decimal numbers, and measures them.

- **Aura** uses `json.decode_text` with a derived codec.
- **Ordinary Rust** is `serde_json`.
- **Expert Rust** is `simd-json` with reused buffers. It works in place, so its
  time includes copying each document.

Aura's parser accepts at most 262,144 values in a document. The work is many
documents of 60 KB, not one large file.
