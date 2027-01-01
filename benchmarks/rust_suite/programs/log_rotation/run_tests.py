"""Check small runs against an independent model and inspect the disk output."""
from pathlib import Path
import subprocess
import sys
import tempfile


def expected(n, root=None):
    segments = [bytearray()]
    for i in range(n):
        r = 19 * pow(48271, i + 1, 2147483647) % 2147483647
        level = "ERROR" if r % 17 == 0 else "INFO"
        row = f"{i} {level} tenant={r % 113} duration={r % 10000}\n".encode()
        if len(segments[-1]) + len(row) > 65536:
            segments.append(bytearray())
        segments[-1].extend(row)
    if root:
        assert {p.name: p.read_bytes() for p in root.iterdir()} == {
            f"events.{i}": s for i, s in enumerate(segments[-5:][::-1])}
    data = b"".join(segments[-5:])
    lines = data.splitlines()
    errors = data.count(b" ERROR ")
    duration = sum(int(x.rsplit(b"=", 1)[1]) for x in lines)
    return (f"log_rotation rolls={len(segments)-1} kept={len(lines)} "
            f"bytes={len(data)} errors={errors} duration={duration}")


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit("usage: run_tests.py <binary> [<binary> ...]")
    for binary in sys.argv[1:]:
        for size in (1, 13, 11000):
            with tempfile.TemporaryDirectory() as scratch:
                line = subprocess.check_output([binary, str(size), scratch], text=True)
                wanted = expected(size, Path(scratch) / "log_rotation")
                assert line == wanted + "\n", (binary, size, line, wanted)
        print(f"pass {binary}")
