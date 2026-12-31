"""Check binary paths against the sequential model, including an empty workload."""
import subprocess
import sys


def rng(x):
    while True:
        x = (x * 48271 + 11) % 2147483647
        yield x


def fleet_exchange(n):
    waiting = [13 * i for i in range(12)]
    streams = [rng(i + 17) for i in range(12)]
    deliveries = delay = 0
    for _ in range(n):
        sent = []
        stays = []
        for hub in range(12):
            draw = next(streams[hub])
            ready = waiting[hub] + draw % 8
            delivered = min(ready, draw // 8 % 9)
            deliveries += delivered
            moved = min(ready - delivered, 6 + hub % 3)
            sent.append(moved)
            stays.append(ready - delivered - moved)
        delay += sum(stays)
        waiting = [stays[h] + sent[h - 1] for h in range(12)]
    audit = sum(i * v for i, v in enumerate(waiting, 1))
    return dict(ticks=n, delivered=deliveries, delay=delay, in_transit=sum(waiting), audit=audit)


if len(sys.argv) < 2:
    raise SystemExit("usage: run_tests.py binary ...")
for binary in sys.argv[1:]:
    for n in [0, 1, 7, 259, 73]:
        record = fleet_exchange(n)
        expected = "fleet_exchange " + " ".join(f"{k}={v}" for k, v in record.items())
        actual = subprocess.check_output([binary, str(n)], text=True, timeout=60)
        if actual != expected + "\n":
            raise SystemExit(f"{binary} {n}: expected {expected}, got {actual!r}")
    print("pass", binary)
