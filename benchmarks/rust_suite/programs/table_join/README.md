# table_join

Joins orders to products on a text key and totals the revenue by category.

- **Aura** and **ordinary Rust** build a hash table of the products. Ordinary
  Rust uses the standard `HashMap`.
- **Expert Rust** is the same with `hashbrown` and its default hash.

Polars 0.55.2 was tried as the expert version. On one CPU, with 1 million
orders, the median of seven runs was 0.24 s with its streaming engine and
0.27 s with its in-memory engine, against 0.20 s for `hashbrown`. The machine
was noisy, but `hashbrown` was ahead in six rounds of seven. Polars 0.55.2 with
the streaming engine also depends on `quick-xml` 0.39, which has two open
security advisories (RUSTSEC-2026-0194 and RUSTSEC-2026-0195).
