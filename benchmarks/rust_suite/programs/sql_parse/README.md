# sql_parse

Parses SQL queries into syntax trees and prints them in a standard form.

- **Aura** gives the same text as `sqlparser` for what these queries use:
  `SELECT` with joins, conditions, `CASE`, function calls, subqueries after
  `IN`, grouping, ordering and limits. It leaves out the rest of SQL.
- **Ordinary Rust** is the same parser, with the same tokens and tree.
- **Expert Rust** is `sqlparser` with a reused token list and output string.

`sqlparser` knows far more keywords and records where each token is, and pays
for both. It is slower here than ordinary Rust, so ordinary Rust is the time
to beat.
