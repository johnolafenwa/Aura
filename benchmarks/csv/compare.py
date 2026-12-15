"""Time the same CSV file round trip with Aura and Python."""

import argparse
import csv
import json
import shutil
import statistics
import subprocess
import tempfile
import time
from pathlib import Path


def generate(source, rows):
    with source.open("w", encoding="utf-8", newline="") as file:
        writer = csv.writer(file)
        for index in range(rows):
            color = 'blue, "green"' if index % 20 == 0 else "green"
            writer.writerow([index, "Zürich", color, "abcd" * 48])


def round_trip(source, output):
    with source.open(encoding="utf-8", newline="") as file:
        rows = list(csv.reader(file))
    with output.open("w", encoding="utf-8", newline="") as file:
        csv.writer(file).writerows(rows)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--aura", default="aura")
    parser.add_argument("--rows", type=int, default=10000)
    args = parser.parse_args()
    executable = shutil.which(args.aura)
    if not executable or args.rows < 1:
        parser.error("provide a working --aura and a positive --rows")
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)
        source = root / "source.csv"
        generate(source, args.rows)
        benchmark = Path(__file__).with_name("round_trip.au").resolve()
        result = subprocess.check_output(
            [str(Path(executable).resolve()), "bench", "--json", str(benchmark)],
            cwd=root, text=True,
        )
        aura_ns = json.loads(result)["benchmarks"][0]["median_ns"]
        timings = []
        for _ in range(18):
            start = time.perf_counter_ns()
            round_trip(source, root / "python.csv")
            timings.append(time.perf_counter_ns() - start)
        expected = source.read_bytes()
        for name in ["python.csv", "aura.csv"]:
            if (root / name).read_bytes() != expected:
                raise ValueError(f"{name} did not reproduce the input")
        print(f"{args.rows} rows, {len(expected)} bytes")
        print(f"Aura median {aura_ns / 1e6:.3f} ms")
        print(f"Python median {statistics.median(timings[3:]) / 1e6:.3f} ms")


if __name__ == "__main__":
    main()
