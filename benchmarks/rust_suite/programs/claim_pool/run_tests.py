"""Check binary paths against the sequential model, including an empty workload."""
import subprocess
import sys


def rng(x):
    while True:
        x = (x * 48271 + 11) % 2147483647
        yield x


def claim_pool(n):
    total = severe = covered = 0
    for contract in range(n):
        losses = 0
        draws = rng(contract + 17)
        for _ in range(365):
            hazard = next(draws)
            if hazard % 997 < 6:
                losses += hazard // 997 % 25000 + 100
        total += losses
        severe += losses > 50000
        covered += min(50000, max(0, losses - 2500))
    return dict(policies=n, losses=total, severe=severe, paid=covered)


if len(sys.argv) < 2:
    raise SystemExit("usage: run_tests.py binary ...")
for binary in sys.argv[1:]:
    for n in [0, 1, 7, 259, 41, 1025]:
        record = claim_pool(n)
        expected = "claim_pool " + " ".join(f"{k}={v}" for k, v in record.items())
        actual = subprocess.check_output([binary, str(n)], text=True, timeout=60)
        if actual != expected + "\n":
            raise SystemExit(f"{binary} {n}: expected {expected}, got {actual!r}")
    print("pass", binary)
