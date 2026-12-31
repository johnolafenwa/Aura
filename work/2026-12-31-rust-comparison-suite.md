# Rust Comparison Suite

Started `benchmarks/rust_suite`: the pass bar, `scripts/bench-rust-suite.py`,
and two programs. The bar was committed before anything was timed.

## Defects Found

`match mut totals.lookup(row[1])`, where `row` is a list inside a list,
passes `aura check` in 0.19.0 and then fails:

```aura
def main():
    rows = [["h", "x"], ["a", "bc"]]
    mut t: dict[str, int64] = {}
    for r in rows:
        match mut t.lookup(r[1]):
            case Lookup.Found(v):
                v += 1
            case Lookup.Missing:
                t[r[1].clone()] = 1
    print(f"{t.len()}")
```

`aura run` says ``cannot move nested MIR place `%t2.1` from a non-instance
value`` (AU4001), and `aura build` says ``direct backend does not know field
`1` on `list[str]` `` (AU2999). Naming the key first with `view key = r[1]`
works, and `csv_report` does that. Not fixed here.
