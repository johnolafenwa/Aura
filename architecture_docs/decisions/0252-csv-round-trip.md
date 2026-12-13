# ADR-0252: Measure CSV Round Trips

Status: Accepted.

## Context

The CSV reader handles one byte at a time, including a fallible read on
each step. Its cost grows with the length of ordinary text between quotes
and delimiters.

## Decision

Scan whole lines in `csv.parse` and split unquoted lines using the native
string operations. Keep the existing state machine for quoted records and
streaming input. Preserve the dialect, record size limit and byte positions.

Measure a whole read, parse, encode and write with `aura bench`. Run
Python's csv module on the same input and require both outputs to match
it byte for byte. Report medians without a machine-dependent CI threshold.
