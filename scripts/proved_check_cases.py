"""Small deterministic Aura programs for proved-check-diff.py."""


def integer_program(kind, low, high):
    # The refinement proves the index even on widths whose arithmetic
    # stays runtime-checked. Exercise both branches at the extrema.
    inputs = sorted({low, low + 1, 0, 1, high - 1, high})
    calls = "\n".join(f"    print(step(values, {i}))" for i in range(len(inputs)))
    return f"""def step(values: list[{kind}], i: int64 where 0 <= i and i < len(values)) -> {kind}:
    x = values[i]
    one: {kind} = 1
    if x > 0:
        return x - one
    return x + one


def main():
    values: list[{kind}] = {inputs}
{calls}
"""


def cases():
    for width in (8, 16, 32, 64, 128, "size"):
        # All three hosted platforms have 64-bit native words.
        bits = 64 if width == "size" else width
        half = 1 << (bits - 1)
        yield f"edge_int{width}", integer_program(f"int{width}", -half, half - 1)
        yield f"edge_uint{width}", integer_program(f"uint{width}", 0, 2 * half - 1)

    yield "prefix_loop", """def count(n: int64) -> int64:
    requires 0 <= n and n <= 8
    ensures result == n
    mut i = 0
    while i < n:
        invariant 0 <= i and i <= n
        i += 1
    return i


def main():
    values: list[int64] = [0, 1, 2, 3, 4, 5, 6, 7]
    print(values[:count(0)])
    print(values[:count(1)])
    print(values[:count(8)])
    print(values[count(7):])
    print(values[count(8):])
"""

    yield "division", """def split(x: int64, divisor: int64 where divisor > 0):
    print(x // divisor)
    print(x % divisor)


def main():
    split(-9223372036854775808, 1)
    split(-1, 2)
    split(0, 1)
    split(9223372036854775807, 2)
"""

    # Retain an open check beside one that may be removed. The last call
    # must still trap. No output precedes the trap, even on buffered hosts.
    for name, expression, value in [
        ("overflow", "x + 1", 9223372036854775807),
        ("zero", "1 // x", 0),
    ]:
        yield f"trap_{name}", f"""def probe(x: int64) -> int64:
    requires x >= 0
    assert x >= 0
    return {expression}


def main():
    print(probe({value}))
"""

    # Every check of `set` is proved, so its conditions, the copy of the
    # list and the class invariant are left out, and the results stay.
    yield "whole_conditions", """spec def total(xs: list[int64], n: int64) -> int64:
    requires 0 <= n and n <= len(xs)
    decreases n
    return 0 if n == 0 else total(xs, n - 1) + xs[n - 1]


class Ledger:
    cents: list[int64]
    invariant len(self.cents) <= 1000
    invariant forall(c in self.cents, 0 <= c and c <= 1000)

    spec def money(self) -> int64:
        return total(self.cents, len(self.cents))

    public def set(mut self, i: int64, c: int64):
        requires 0 <= i and i < len(self.cents)
        requires 0 <= c and c <= 1000
        ensures len(self.cents) == len(old(self.cents))
        ensures forall(j in range(len(self.cents)), j == i or self.cents[j] == old(self.cents)[j])
        self.cents[i] = c


def main():
    mut ledger = Ledger(cents=[1, 2, 3])
    ledger.set(0, 10)
    ledger.set(2, 30)
    print(ledger.cents)
    print(ledger.money())
"""

    # `largest` is also called from a function that proves nothing about
    # its argument, so the check on entry must stay and stop that call.
    yield "trap_requires", """def largest(xs: list[int64], at: int64) -> int64:
    requires 0 <= at and at < len(xs)
    requires forall(x in xs, x <= xs[at])
    ensures forall(x in xs, x <= result)
    return xs[at]


@trusted("the caller picks the place")
def guess(xs: list[int64], at: int64) -> int64:
    return largest(xs, at)


def main():
    xs = [1, 2, 3]
    assert largest(xs, 2) >= 1
    print(guess(xs, 1))
"""
