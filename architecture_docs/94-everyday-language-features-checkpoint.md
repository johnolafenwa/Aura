# Everyday Language Features

This checkpoint covers five language changes that remove common Python
porting friction. Each has its own decision record.

| Change | Design record |
| --- | --- |
| Tuple ordering for orderable elements | [ADR-0296](decisions/0296-tuple-ordering.md) |
| `compare=` for `list.sort` and `sorted` | [ADR-0297](decisions/0297-comparator-sort.md) |
| Lazy iterator adapters and generator expressions | [ADR-0298](decisions/0298-lazy-iterators-and-generator-expressions.md) |
| Run-time format specs and IEEE float division | [ADR-0299](decisions/0299-runtime-format-specs-and-ieee-float-division.md) |

## Rewrites Over New Forms

Generator expressions and run-time format specs reuse existing machinery.
A generator expression becomes closures and adapter calls through the
check-rewrite-recheck loop that iterator `for` loops already use. A
run-time spec is one new MIR format part; the runtime's spec formatter
already took the spec as text. Ownership analysis, both backends, and the
verifier see only forms they know, apart from that one part.

## Trait Arguments For Bounded Receivers

Adding adapters exposed a gap in MIR call validation. A call through a
type parameter bounded by `Iterator[int64]` considered every `Iterator`
implementation, including ones whose items are tuples, and rejected the
call when their callable contracts differed. Such a call now records the
bound's trait arguments, and validation and dispatch keep only
implementations whose trait arguments can match. The interpreter treats a
receiver type argument it reads as `Unknown` from a run-time value as
unbound, so the recorded arguments bind it.

## Known Limits

- A generator expression has one `for` clause.
- A list, set, or span source of a generator expression is copied when the
  expression is created.
- `min` and `max` of an iterator collect it first. The verifier then cannot
  prove the collection non-empty, so the call is an open check that stops a
  build at the default verification level unless the function is trusted
  or the build passes `--no-verify`.
- Verifying a function that holds several sorts through `Ord` or `compare`
  can take minutes. This predates this work and is listed as a follow-up.
- Elementwise `Array` float division by zero still stops the program.
