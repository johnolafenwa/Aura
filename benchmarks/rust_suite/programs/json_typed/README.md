# json_typed

Decodes order messages of about 500 bytes into typed records.

- **Aura** uses `json.decode_text` with derived codecs. It builds a
  `json.Value` first, and the records own their text.
- **Ordinary Rust** is `serde_json` into records that own their text.
- **Expert Rust** is `simd-json` into records that borrow it. Its time includes
  copying each message, because it works in place.
