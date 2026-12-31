"""Check small runs against an independent model and inspect the disk output."""
from pathlib import Path
import subprocess
import sys
import tempfile


def expected(n, root=None):
    from collections import Counter

    balances = Counter()
    lines = []
    committed = 0
    for i in range(n + 1):
        lines.append(f"BEGIN {i}")
        for j in range(2 + i % 5):
            r = 31 * pow(48271, 1 + 20 * (i // 5) + sum(range(2, 2 + i % 5)) + j,
                         2147483647) % 2147483647
            src, dst, value = r % 2048, (r // 2048) % 2048, 1 + r % 999
            lines.append(f"MOVE {src} {dst} {value}")
            if i < n and i % 7:
                balances[src] -= value
                balances[dst] += value
        if i < n:
            lines.append("COMMIT" if i % 7 else "ABORT")
            committed += bool(i % 7)
    if root:
        assert (root / "ledger").read_text().splitlines() == lines
    debt = sum((-balances).values())
    weight = sum(k * v for k, v in balances.items())
    return (f"journal_replay committed={committed} aborted={n-committed} "
            f"unfinished=1 debt={debt} weight={weight}")


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit("usage: run_tests.py <binary> [<binary> ...]")
    for binary in sys.argv[1:]:
        for size in (1, 13, 400):
            with tempfile.TemporaryDirectory() as scratch:
                line = subprocess.check_output([binary, str(size), scratch], text=True)
                wanted = expected(size, Path(scratch) / "journal_replay")
                assert line == wanted + "\n", (binary, size, line, wanted)
        print(f"pass {binary}")
