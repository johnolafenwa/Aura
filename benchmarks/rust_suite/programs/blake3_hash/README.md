# blake3_hash

Hashes one long buffer and many messages of up to 200 bytes with BLAKE3.

- **Aura** follows the [BLAKE3 specification](https://github.com/BLAKE3-team/BLAKE3-specs)
  with scalar code on one CPU. It leaves out keyed hashing, key derivation and
  long output. Aura's `crypto` module also has BLAKE3, but it calls the same
  Rust crate, so it would compare nothing.
- **Ordinary Rust** is the same scalar code.
- **Expert Rust** is the `blake3` crate, which uses SIMD, and every CPU for the
  long buffer.

All three print the digest of the long buffer.
