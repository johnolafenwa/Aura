# image_resize

Makes smaller copies of a 1600 by 1200 RGB image with a triangle filter.

- **Aura** uses the same method as the `image` crate, in `float32`, and gives
  the same bytes. It has only this filter and only RGB.
- **Ordinary Rust** does the same.
- **Expert Rust** is `fast_image_resize`, which uses SIMD and fixed point.
  Single pixels round differently.

The output is the average brightness. A second argument also prints the exact
total, which is the same for Aura, ordinary Rust and the `image` crate.
