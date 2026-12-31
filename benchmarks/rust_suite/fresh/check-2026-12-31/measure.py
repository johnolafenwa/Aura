#!/usr/bin/env python3
"""Build each program with several Aura compilers, then time them and Rust in turns.

usage: measure.py RUST_BIN_DIR WORK_DIR REPORT LABEL=AURA ...

Building is separate from timing, and up to three programs build at once.
Nothing else may run while the programs are timed.
"""
import concurrent.futures
import json
import os
import pathlib
import statistics
import subprocess
import sys
import time

HERE = pathlib.Path(__file__).resolve().parent
RUNS = 7
LIMIT_S = 1800
SLOW_S = 10  # a version slower than this is run once


def build(name, label, compiler, work):
    output = work / f'{name}-{label}'
    started = time.perf_counter()
    if not output.exists():
        built = subprocess.run([compiler, 'build', '-o', str(output), str(HERE / f'programs/{name}/{name}.au')],
                               capture_output=True, text=True, env=os.environ | {'AURA_CACHE_DIR': str(work / f'cache-{label}')})
        if built.returncode:
            return name, label, {'error': (built.stdout + built.stderr)[-1000:]}
        print(f'built {name} with {label} in {time.perf_counter() - started:.0f} s', flush=True)
    return name, label, {'binary': str(output)}


def run(command):
    started = time.perf_counter()
    try:
        done = subprocess.run(command, capture_output=True, text=True, timeout=LIMIT_S)
    except subprocess.TimeoutExpired:
        return LIMIT_S, 'timeout'
    return time.perf_counter() - started, done.stdout if done.returncode == 0 else f'exit {done.returncode}: {done.stderr[-500:]}'


def main():
    rust, work, report = sys.argv[1:4]
    compilers = dict(argument.split('=', 1) for argument in sys.argv[4:])
    work = pathlib.Path(work)
    sizes = json.loads((HERE / 'sizes.json').read_text())
    with concurrent.futures.ThreadPoolExecutor(3) as pool:
        jobs = [pool.submit(build, name, label, compiler, work) for label, compiler in compilers.items() for name in sizes]
        built = {(name, label): found for name, label, found in (job.result() for job in jobs)}
    results = {}
    for name, size in sizes.items():
        row = results[name] = {'size': size}
        binaries = {'rust': f'{rust}/{name}'}
        for label in compilers:
            found = built[name, label]
            if 'binary' in found:
                binaries[label] = found['binary']
            else:
                row[label] = found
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
        for label in compilers:
            if 'median_ms' in row[label]:
                row[label]['ratio'] = round(row[label]['median_ms'] / row['rust']['median_ms'], 2)
        print(name, *(f"{label}={row[label].get('median_ms')}ms/{row[label].get('ratio')}x/{row[label].get('correct')}"
                      for label in ('rust', *compilers)), flush=True)
        pathlib.Path(report).write_text(json.dumps(results, indent=2) + '\n')


main()
