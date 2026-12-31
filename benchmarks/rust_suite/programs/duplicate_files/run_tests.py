"""Check small runs against an independent model and inspect the disk output."""
from pathlib import Path
import subprocess
import sys
import tempfile


def expected(n, root=None):
    from collections import Counter

    frequencies = Counter()
    for i in range(n):
        key = 83 * pow(48271, i+1, 2147483647) % 2147483647 % (1 + n // 2)
        payload = f"object:{key}:".encode() + b"abcd" * (32 + key % 97)
        if root:
            assert (root / f"blob{i}").read_bytes() == payload
        frequencies[payload] += 1
    groups = sum(count > 1 for count in frequencies.values())
    saved = sum(len(p) * (c-1) for p, c in frequencies.items())
    return (f"duplicate_files files={n} groups={groups} "
            f"copies={n-len(frequencies)} saved={saved}")


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit("usage: run_tests.py <binary> [<binary> ...]")
    for binary in sys.argv[1:]:
        for size in (1, 13, 101):
            with tempfile.TemporaryDirectory() as scratch:
                line = subprocess.check_output([binary, str(size), scratch], text=True)
                wanted = expected(size, Path(scratch) / "duplicate_files")
                assert line == wanted + "\n", (binary, size, line, wanted)
        print(f"pass {binary}")
