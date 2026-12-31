"""Check signed response digests and server latency output for each binary."""
import re
import subprocess
import sys


def responses(requests):
    # Reference windows keep individual samples, including the first partial window.
    windows = [[] for _ in range(20)]
    for r in requests:
        sensor = r % 20
        sample = r // 20 % 1009
        for _ in range(8):
            windows[sensor].append(sample)
            sample = (sample * 37 + 17) % 1009
        windows[sensor] = windows[sensor][-32:]
        total = sum(windows[sensor])
        yield total + 1 if total > 16000 else -total - 1


def model(size):
    # Compute each generator state directly from the seed.
    requests = (97 * pow(48271, i + 1, 2147483647) % 2147483647 for i in range(size))
    replies = list(responses(requests))
    hits = sum(x > 0 for x in replies)
    total = sum(map(abs, replies))
    checksum = 0
    for reply in replies:
        checksum = (checksum * 131 + reply) % 1000000007
    return f"metric_ingest requests={size} alarms={hits} total={total} checksum={checksum}"


def main():
    full = sys.argv[1:2] == ["--all"]
    binaries = sys.argv[2:] if full else sys.argv[1:]
    if not binaries:
        raise SystemExit("usage: run_tests.py [--all] <binary> ...")
    sizes = [1, 24, 97, 256, 1000]
    if full:
        sizes.extend([20000, 80000])
    cases = {n: model(n) for n in sizes}
    if cases[256] != "metric_ingest requests=256 alarms=84 total=3589073 checksum=87120538":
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
