#!/usr/bin/env python3
"""Time each program with two Aura compilers and Rust, in turns.

usage: measure.py OLD_AURA NEW_AURA RUST_BIN_DIR REPORT
"""
import json
import pathlib
import statistics
import subprocess
import sys
import tempfile
import time

HERE = pathlib.Path(__file__).resolve().parent
RUNS = 7
LIMIT_S = 1800
SLOW_S = 10  # a version slower than this is run once


def run(command):
    started = time.perf_counter()
    try:
        done = subprocess.run(command, capture_output=True, text=True, timeout=LIMIT_S)
    except subprocess.TimeoutExpired:
        return LIMIT_S, 'timeout'
    return time.perf_counter() - started, done.stdout if done.returncode == 0 else f'exit {done.returncode}: {done.stderr[-500:]}'


def main():
    old, new, rust, report = sys.argv[1:]
    results = {}
    with tempfile.TemporaryDirectory() as work:
        for name, size in json.loads((HERE / 'sizes.json').read_text()).items():
            binaries = {'rust': f'{rust}/{name}'}
            row = results[name] = {'size': size}
            for label, compiler in (('old', old), ('new', new)):
                output = f'{work}/{name}-{label}'
                built = subprocess.run([compiler, 'build', '-o', output, str(HERE.parents[1] / f'programs/{name}/{name}.au')],
                                       capture_output=True, text=True)
                if built.returncode:
                    row[label] = {'error': (built.stdout + built.stderr)[-1000:]}
                else:
                    binaries[label] = output
            times = {label: [] for label in binaries}
            outputs = {label: set() for label in binaries}
            for _ in range(RUNS):
                for label, binary in binaries.items():
                    if times[label] and times[label][0] > SLOW_S:
                        continue
                    seconds, output = run([binary, str(size)])
                    times[label].append(seconds)
                    outputs[label].add(output)
            for label in binaries:
                row[label] = {'ms': [round(t * 1000, 1) for t in times[label]],
                              'median_ms': round(statistics.median(times[label]) * 1000, 1),
                              'correct': outputs[label] == outputs['rust'], 'output': sorted(outputs[label])}
            for label in ('old', 'new'):
                if 'median_ms' in row[label]:
                    row[label]['ratio'] = round(row[label]['median_ms'] / row['rust']['median_ms'], 2)
            print(name, *(f"{label}={row[label].get('median_ms')}ms/{row[label].get('ratio')}x/{row[label].get('correct')}"
                          for label in ('rust', 'old', 'new')), flush=True)
            pathlib.Path(report).write_text(json.dumps(results, indent=2) + '\n')


main()
