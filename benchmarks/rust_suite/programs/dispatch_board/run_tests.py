"""Check binary paths against the sequential model, including an empty workload."""
import subprocess
import sys


def rng(x):
    while True:
        x = (x * 48271 + 11) % 2147483647
        yield x


def dispatch_board(n):
    late = tardy = span = 0
    for day in range(n):
        stream = rng(day + 17)
        jobs = sorted((next(stream) % 480 + 15, next(stream) % 25 + 1) for _ in range(192))
        workers = [0] * 5
        for due, duration in jobs:
            finish = min(workers) + duration
            workers[workers.index(min(workers))] = finish
            late += finish > due
            tardy += max(0, finish - due)
        span += max(workers)
    return dict(days=n, late=late, delay=tardy, span=span)


if len(sys.argv) < 2:
    raise SystemExit("usage: run_tests.py binary ...")
for binary in sys.argv[1:]:
    for n in [0, 1, 7, 259, 13]:
        record = dispatch_board(n)
        expected = "dispatch_board " + " ".join(f"{k}={v}" for k, v in record.items())
        actual = subprocess.check_output([binary, str(n)], text=True, timeout=60)
        if actual != expected + "\n":
            raise SystemExit(f"{binary} {n}: expected {expected}, got {actual!r}")
    print("pass", binary)
