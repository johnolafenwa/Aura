"""Check binary paths against the sequential model, including an empty workload."""
import subprocess
import sys


def rng(x):
    while True:
        x = (x * 48271 + 11) % 2147483647
        yield x


def sensor_ingest(n):
    alarms = peaks = energy = 0
    for frame in range(n):
        stream = rng(frame + 17)
        value = 1000
        readings = []
        for _ in range(64):
            value += next(stream) % 31 - 15
            readings.append(value)
        smooth = [sum(readings[i:i + 8]) // 8 for i in range(57)]
        peaks += max(smooth)
        alarms += max(smooth) > 1090
        energy += sum((v - 1000) ** 2 for v in smooth)
    return dict(frames=n, alarms=alarms, peaks=peaks, energy=energy)


if len(sys.argv) < 2:
    raise SystemExit("usage: run_tests.py binary ...")
for binary in sys.argv[1:]:
    for n in [0, 1, 7, 259, 29]:
        record = sensor_ingest(n)
        expected = "sensor_ingest " + " ".join(f"{k}={v}" for k, v in record.items())
        actual = subprocess.check_output([binary, str(n)], text=True, timeout=60)
        if actual != expected + "\n":
            raise SystemExit(f"{binary} {n}: expected {expected}, got {actual!r}")
    print("pass", binary)
