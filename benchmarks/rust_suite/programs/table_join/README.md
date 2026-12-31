# table_join

Joins orders to products on a text key and totals the revenue by category.

- **Aura** and **ordinary Rust** build a hash table of the products.
- **Expert Rust** is Polars with its streaming engine.

The suite holds this program to one CPU, so Polars does not use its threads.
