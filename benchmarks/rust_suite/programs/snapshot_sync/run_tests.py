"""Check small runs against an independent model and inspect the disk output."""
from pathlib import Path
import subprocess
import sys
import tempfile


def expected(n, root=None):
    previous = {}
    writes = removed = size = 0
    for version in range(4):
        current = {}
        for i in range(n):
            if (i + version) % 11:
                rev = (i % 5 + version) // 5
                current[f"doc{i}"] = f"page:{i}:{rev}\n" * (1 + i % 19)
        removed += len(previous.keys() - current.keys())
        for key, text in current.items():
            if text != previous.get(key):
                writes += 1
                size += len(text)
        previous = current
    if root:
        for directory in ("live", "backup"):
            assert {f.name: f.read_text() for f in (root / directory).iterdir()} == current
    return (f"snapshot_sync files={len(current)} writes={writes} "
            f"removed={removed} bytes={size}")


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit("usage: run_tests.py <binary> [<binary> ...]")
    for binary in sys.argv[1:]:
        for size in (1, 13, 53):
            with tempfile.TemporaryDirectory() as scratch:
                line = subprocess.check_output([binary, str(size), scratch], text=True)
                wanted = expected(size, Path(scratch) / "snapshot_sync")
                assert line == wanted + "\n", (binary, size, line, wanted)
        print(f"pass {binary}")
