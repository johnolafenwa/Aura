"""Check small runs against an independent model and inspect the disk output."""
from pathlib import Path
import subprocess
import sys
import tempfile


def expected(n, root=None):
    # Compute the whole sort in memory, independently of run boundaries.
    values = sorted(71 * pow(48271, i, 2147483647) % 2147483647 % 1000000
                    for i in range(1, n + 1))
    if root:
        assert [int(x) for x in (root / "sorted").read_text().splitlines()] == values
    checksum = sum(i * x for i, x in enumerate(values, 1)) % 1000000007
    return (f"external_sort rows={n} distinct={len(set(values))} "
            f"first={values[0]} last={values[-1]} checksum={checksum}")


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit("usage: run_tests.py <binary> [<binary> ...]")
    for binary in sys.argv[1:]:
        for size in (1, 13, 18000):
            with tempfile.TemporaryDirectory() as scratch:
                line = subprocess.check_output([binary, str(size), scratch], text=True)
                wanted = expected(size, Path(scratch) / "external_sort")
                assert line == wanted + "\n", (binary, size, line, wanted)
        print(f"pass {binary}")
