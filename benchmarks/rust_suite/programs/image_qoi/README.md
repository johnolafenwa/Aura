# image_qoi

Encodes an 800 by 600 RGBA image in the
[QOI format](https://qoiformat.org/qoi-specification.pdf), decodes it and
compares the pixels.

- **Aura** follows the specification. It leaves out RGB files without alpha.
- **Ordinary Rust** is the `image` crate, which uses `qoi`.
- **Expert Rust** is `rapid-qoi` with reused buffers.

A run of one pixel has two valid codes. The Rust crates pick the other one, so
the files have the same size and different bytes. The output shows the size.
