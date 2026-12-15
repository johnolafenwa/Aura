# ADR-0252: Measure CSV Round Trips

Status: Accepted.

## Context

The CSV reader handles one byte at a time, including a fallible read on
each step. Its cost grows with the length of ordinary text between quotes
and delimiters.

## Decision

Use native string operations in `csv.parse` to split lines at quotes and
scan for delimiters outside quoted fields. Keep the byte reader for
streaming input, multiline fields, malformed records, bare carriage
returns and inputs over 64 MiB. Preserve the dialect and byte positions.

Measure a whole read, parse, encode and write with `aura bench`. Run
Python's csv module on the same input and require both outputs to match
it byte for byte. Report medians without a machine-dependent CI threshold.
