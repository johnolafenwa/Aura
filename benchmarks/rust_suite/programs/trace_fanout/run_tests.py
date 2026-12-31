"""Check binary paths against the sequential model, including an empty workload."""
import subprocess
import sys


def rng(x):
    while True:
        x = (x * 48271 + 11) % 2147483647
        yield x


def trace_fanout(n):
    streams = []
    events = rng(17)
    for _ in range(n):
        x = next(events)
        streams.append((x % 8, x // 8 % 1000))
    alerts = worst = audit = 0
    for level in range(6):
        run = peak = hits = 0
        for severity, ms in streams:
            if severity >= level + 1 and ms >= 100 * (level + 1):
                run += 1
                hits += 1
            else:
                run = 0
            peak = max(run, peak)
        alerts += hits
        worst = max(worst, peak)
        audit += (level + 1) * (hits + peak * 100000000)
    return dict(events=n, alerts=alerts, longest=worst, audit=audit)


if len(sys.argv) < 2:
    raise SystemExit("usage: run_tests.py binary ...")
for binary in sys.argv[1:]:
    for n in [0, 1, 7, 259, 997, 8211]:
        record = trace_fanout(n)
        expected = "trace_fanout " + " ".join(f"{k}={v}" for k, v in record.items())
        actual = subprocess.check_output([binary, str(n)], text=True, timeout=60)
        if actual != expected + "\n":
            raise SystemExit(f"{binary} {n}: expected {expected}, got {actual!r}")
    print("pass", binary)
