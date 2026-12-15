# Checkpoint 43: Data Module Contracts

## Interface

Use Aura clauses on permission constructors, SQLite row access, zip and
tar read limits, image dimensions and sample counts, and time zone offsets.
Check the corresponding internal host calls at the boundary. No new public
functions or diagnostics are needed.

## Error Cases

A broken clause stops with AU4009. Keep recoverable errors such as an
invalid truncate size or a missing column in their existing return types.

## Scope

Contracts cannot match the payload of a `Result`. A caller cannot infer
a decoded image's dimensions or a copied file's size from an `Ok` yet.
Archive metadata casts unsigned sizes to signed integers. Leave these
fields unconstrained. Avoid wrappers on the hot paths for individual
pixels and streaming chunks.

## Cost

A Linux x86-64 debug MIR run of 1,000 reads of sample `(0, 0, 0)` of a
one-pixel gray image took 8.13 seconds at the median. A forwarding
function with the same two bounds checks as `Image.get` took 14.15
seconds. Each of three trials timed the direct loop and then the wrapped
loop with `time.monotonic`. Concurrent builds affected the times. These
measurements compare interpreter costs, not native throughput. Keep the
existing bounds checks on individual samples and state shape contracts
on whole images.
