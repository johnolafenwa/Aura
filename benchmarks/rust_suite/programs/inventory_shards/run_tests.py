"""Check binary paths against the sequential model, including an empty workload."""
import subprocess
import sys


def rng(x):
    while True:
        x = (x * 48271 + 11) % 2147483647
        yield x


def inventory_shards(n):
    stock = [15] * 1024
    draws = rng(17)
    sales = denied = 0
    for _ in range(n):
        sku = next(draws) % 1024
        raw = next(draws)
        quantity = raw % 7 + 1
        if raw % 5 == 0:
            stock[sku] += 15
        elif stock[sku] >= quantity:
            sales += quantity
            stock[sku] -= quantity
        else:
            denied += 1
    audit = sum(i * v for i, v in enumerate(stock, 1))
    return dict(events=n, sold=sales, rejected=denied, stock=sum(stock), audit=audit)


if len(sys.argv) < 2:
    raise SystemExit("usage: run_tests.py binary ...")
for binary in sys.argv[1:]:
    for n in [0, 1, 7, 259, 12347, 32771]:
        record = inventory_shards(n)
        expected = "inventory_shards " + " ".join(f"{k}={v}" for k, v in record.items())
        actual = subprocess.check_output([binary, str(n)], text=True, timeout=60)
        if actual != expected + "\n":
            raise SystemExit(f"{binary} {n}: expected {expected}, got {actual!r}")
    print("pass", binary)
