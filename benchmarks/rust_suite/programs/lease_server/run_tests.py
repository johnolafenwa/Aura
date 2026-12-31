"""Check signed response digests and server latency output for each binary."""
import re
import subprocess
import sys


def responses(requests):
    # Sweep expired entries instead of checking the requested resource on access.
    leases = {}
    serial = 0
    for tick, r in enumerate(requests):
        leases = {key: record for key, record in leases.items() if record[1] > tick}
        key, user, op = r % 8, r // 8 % 4, r // 32 % 4
        if op <= 1 and key not in leases:
            serial += 1
            leases[key] = (user, tick + 24, serial)
            yield serial
        elif op >= 2 and key in leases and leases[key][0] == user:
            _, _, token = leases.pop(key)
            if op == 2:
                leases[key] = (user, tick + 24, token)
            yield token
        elif key in leases:
            yield -leases[key][0] - 1
        else:
            yield -5


def model(size):
    # Compute each generator state directly from the seed.
    requests = (97 * pow(48271, i + 1, 2147483647) % 2147483647 for i in range(size))
    replies = list(responses(requests))
    hits = sum(x > 0 for x in replies)
    total = sum(map(abs, replies))
    checksum = 0
    for reply in replies:
        checksum = (checksum * 131 + reply) % 1000000007
    return f"lease_server requests={size} grants={hits} total={total} checksum={checksum}"


def main():
    full = sys.argv[1:2] == ["--all"]
    binaries = sys.argv[2:] if full else sys.argv[1:]
    if not binaries:
        raise SystemExit("usage: run_tests.py [--all] <binary> ...")
    sizes = [1, 24, 97, 256, 1000]
    if full:
        sizes.extend([20000, 80000])
    cases = {n: model(n) for n in sizes}
    if cases[256] != "lease_server requests=256 grants=65 total=2312 checksum=880325995":
        raise SystemExit("the model disagrees with the known check answer")
    for binary in binaries:
        for size, expected in cases.items():
            run = subprocess.run([binary, str(size)], capture_output=True, text=True, check=True)
            if run.stdout != expected + "\n":
                raise SystemExit(f"{binary}: expected {expected!r}, got {run.stdout!r}")
            latency = re.fullmatch(r"latency_us p50=(\d+) p99=(\d+) max=(\d+)\n", run.stderr)
            if not latency:
                raise SystemExit(f"{binary}: incorrect latency output {run.stderr!r}")
            p50, p99, worst = map(int, latency.groups())
            if not p50 <= p99 <= worst:
                raise SystemExit(f"{binary}: response percentiles out of order")
        print(f"{binary} passed {len(cases)} cases")


if __name__ == "__main__":
    main()
