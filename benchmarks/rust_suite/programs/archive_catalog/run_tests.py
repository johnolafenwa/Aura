"""Check small runs against an independent model and inspect the disk output."""
from pathlib import Path
import subprocess
import sys
import tempfile


def expected(n, root=None):
    from collections import Counter
    from io import BytesIO

    counts = Counter()
    total = selected = 0
    if root:
        stream = BytesIO((root / "lib.a").read_bytes())
        assert stream.read(8) == b"!<arch>\n"
    for i in range(n):
        r = 47 * pow(48271, i + 1, 2147483647) % 2147483647
        suffix = ("o", "txt", "dat")[r % 3]
        name = f"m{i}.{suffix}/"
        data = bytes([65 + r % 26]) * (1 + r % 511)
        if root:
            hdr = stream.read(60)
            assert hdr[:16].decode().strip() == name and hdr[58:] == b"`\n"
            assert int(hdr[48:58]) == len(data)
            assert stream.read(len(data)) == data
            if len(data) % 2:
                assert stream.read(1) == b"\n"
        total += len(data)
        counts[suffix] += 1
        if suffix == "o":
            selected += sum(data)
    if root:
        assert not stream.read()
    return (f"archive_catalog members={n} bytes={total} objects={counts['o']} "
            f"text={counts['txt']} object_sum={selected}")


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit("usage: run_tests.py <binary> [<binary> ...]")
    for binary in sys.argv[1:]:
        for size in (1, 13, 500):
            with tempfile.TemporaryDirectory() as scratch:
                line = subprocess.check_output([binary, str(size), scratch], text=True)
                wanted = expected(size, Path(scratch) / "archive_catalog")
                assert line == wanted + "\n", (binary, size, line, wanted)
        print(f"pass {binary}")
