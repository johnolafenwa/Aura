# Differential Tests For Proved Checks

Compare one verified source in three runs. Keep the native checks in one
build and pass `--remove-proved-checks` in the other. Run the same file on
MIR. A change to standard output, exit status or trap code fails the gate.

Pull requests exercise a fixed sample. The weekly run records the full
corpus and any exclusions on each platform. Keep every confirmed discrepancy
under a named regression until the compiler agrees on all three runs.

## Corpus And Comparison

Use the same top-level `run-pass/*.au` entries as the fixture runner.
Keep a fixture when its schema 2 report counts a proof and no function
has failed. A runtime-checked operation can coexist with a removed one.
Examples also run with zero proved checks. List non-entry modules and
freestanding targets separately. The Linux weekly job installs raylib and
a virtual display. Other hosts skip the raylib package without
`AURA_DIFF_RAYLIB=1`. Windows skips the Unix socket and system SQLite
binding examples.

Run generated signed and unsigned arithmetic at widths 8, 16, 32, 64, 128
and the hosted word size. Include the two extrema and their neighbors.
The overflow and division traps must agree on all paths and retain their
expected codes. Each invocation starts in a temporary directory and reads
the repository's Cargo manifest there. Disable live model credentials and
limit graphical demos to two frames.

Keep each comparison as one line of JSON, flushed immediately for a
partial artifact on timeout. Compare the raw output bytes. Print
the first different offset and up to 32 bytes on either side. No new
compiler API is needed.

The three findings below are fixed (PR #416, see
[the work note](../work/2026-12-15-proved-check-removal-fixes.md)), and
their expected-failure entries are removed. The sections keep the
reproductions as regression programs.

## Missing Union Tag Proof

The finding `missing-union-tag-proof` applies to
`class_pattern_generic_union.au`. Save this smaller program as `tag.au`:

```aura
class Box[T]:
    pass

def take(b: own Box[int64] | Box[str] | None):
    match own b:
        case Box():
            pass
        case None:
            pass

take(None)
```

`aura verify tag.au` proves the one check. The checked binary and
`aura run --backend mir tag.au` exit 0. The command
`aura build --remove-proved-checks -o tag tag.au` removes one assertion
and exits 1:

```text
error[AU2999]: invalid MIR union payload take from `%t0` in `take` has no active matching tag proof
```

The full fixture calls the function `owned_label`. Only its exact diagnostic
on the removal build counts as an expected failure. A different error,
a skipped fixture or a clean comparison fails until the entry is updated.

## Wrong Key After Bounds Removal

The finding `wrong-key-after-bounds-removal` applies to
`dict_remove_keeps_order_with_gaps.au`. The smaller program needs no
mutation:

```aura
def main():
    print({"a": 1, "b": 2}.keys()[1])
```

The verifier proves the single bounds check. The checked native binary
and MIR print `b`. Building with `--remove-proved-checks` removes one
bounds check and the binary prints `a`. All three runs exit 0.

In the full fixture the removed build prints `k0` instead of `k15`.
The expected failure requires all three exits to be 0, no traps and the
complete checked and MIR outputs to match the fixture. Only that one
line may differ in the removed build.

## Missing Tuple Union Tag Proof

The finding `missing-tuple-union-tag-proof` applies to
`union_match_owned_tuple_type_arms.au`. This form needs a tuple with just
one union field:

```aura
def main():
    pair: (int64, int64 | str) = (1, "a")
    match own pair:
        case (_, str as right):
            pass
        case _:
            pass
```

The verifier proves one check. The checked binary and MIR exit 0. The
removal build removes one assertion and exits 1 with AU2999. The MIR
union payload take from `%t9` in `main` has no active matching tag proof.
In the full fixture the diagnostic names `%t51` in `main`.
