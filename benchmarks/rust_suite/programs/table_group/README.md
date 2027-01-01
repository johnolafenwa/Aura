# table_group

Filters a sales table and totals it by region and product, for six filters.

- **Aura** starts four tasks and copies a part of the rows into each. Tasks
  share nothing, so they cannot read one table.
- **Ordinary Rust** uses four threads and the standard `HashMap`.
- **Expert Rust** is the same with `hashbrown` and its default hash.

Polars 0.55.2 was tried as the expert version. With 5 million rows it took
0.61 s, against 0.28 s for ordinary Rust and 0.17 s for `hashbrown`.
