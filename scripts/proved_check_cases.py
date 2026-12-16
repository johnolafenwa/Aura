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
