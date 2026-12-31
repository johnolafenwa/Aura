# json_value

Parses events of unknown shape, changes a few fields and writes them back.

- **Aura** uses `json.parse`, edits the `json.Value`, and calls `json.dumps`.
- **Ordinary Rust** does the same with `serde_json::Value`.
- **Expert Rust** is `simd-json`'s borrowed value.

Aura and `serde_json` write keys in sorted order. `simd-json` does not, so the
output shows the size and the sum of the bytes.
