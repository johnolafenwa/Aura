# json_write

Writes typed records as JSON.

- **Aura** calls `json.dumps(json.encode(report))`, which builds a `json.Value`
  first and sorts the keys.
- **Ordinary Rust** is `serde_json::to_string`.
- **Expert Rust** is `serde_json::to_writer` into one reused buffer.

The fields are declared in alphabetical order, so all three write the same
bytes.
