#!/usr/bin/env python3
"""Times the steps of `examples/agents/proved_tools`; schema 1.

For each tool package, with an installed-style `aura`:

- prove: `aura verify` with an empty proof cache, which is what a new attempt
  from an agent costs when nothing of it was seen before
- prove again: the same with a filled cache
- build: `aura build` after the proof, as the runner does
- call: one sandboxed call of the built tool, from start to answer

`--check` runs each step once, checks the answers and prints no times.
"""
from __future__ import annotations
import argparse
import json
import os
import pathlib
import platform
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent
TOOLS = ROOT / 'examples/agents/proved_tools/tools'
REPORT_SCHEMA_VERSION = 1
# name: (arguments, the answer they must give)
CALLS = {
    'free_slot': ({'busy': [{'start': 540 + 30 * i, 'end': 560 + 30 * i} for i in range(12)],
                   'minutes': 30, 'opens': 540, 'closes': 1020}, {'ok': 890}),
    'refund': ({'paid': 5000, 'refunded': 1500, 'requested': 5000}, {'ok': 3500}),
    'preview': ({'text': 'Your order has shipped', 'limit': 10}, {'ok': 'Your order'}),
}


def timed(command, cwd, env):
    """Run one step; return its wall time in seconds."""
    started = time.perf_counter()
    done = subprocess.run([str(part) for part in command], cwd=cwd, env=env, text=True,
                          capture_output=True, timeout=600, check=False)
    seconds = time.perf_counter() - started
    if done.returncode != 0:
        sys.exit(f'{" ".join(map(str, command))} exited {done.returncode}\n{done.stdout}{done.stderr}')
    return seconds


def call(tool, name, work, env):
    """Call a built tool, check its answer, and return the time it took."""
    arguments, expected = CALLS[name]
    answer = work / 'answer.json'
    answer.unlink(missing_ok=True)
    seconds = timed([tool, json.dumps(arguments), answer], work, env)
    found = json.loads(answer.read_text())
    if found != expected:
        sys.exit(f'{name} answered {found}, not {expected}')
    return seconds


def measure(aura, name, work, repetitions, calls):
    package = work / name
    shutil.copytree(TOOLS / name, package)
    tool = work / f'{name}.bin'
    verify = [aura, 'verify', '--deny', 'all', '--no-lints']
    samples = {'prove': [], 'prove_again': [], 'build': [], 'call': []}
    for repetition in range(repetitions):
        env = {**os.environ, 'AURA_CACHE_DIR': str(work / f'{name}-cache-{repetition}')}
        samples['prove'].append(timed(verify, package, env))
        samples['prove_again'].append(timed(verify, package, env))
        samples['build'].append(timed([aura, 'build', '-o', tool, 'src/main.au'], package, env))
    for _ in range(calls):
        samples['call'].append(call(tool, name, work, os.environ))
    return samples


def summarize(samples):
    """Median and range of each step's samples, in seconds."""
    return {step: {'median_s': statistics.median(values), 'min_s': min(values),
                   'max_s': max(values), 'samples': len(values)}
            for step, values in samples.items()}


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument('--aura', type=pathlib.Path,
                        help='default: target/release/aura; with --check also target/debug/aura')
    parser.add_argument('--check', action='store_true', help='run each step once, without times')
    parser.add_argument('--repetitions', type=int, default=3)
    parser.add_argument('--calls', type=int, default=100)
    parser.add_argument('--raw-json', type=pathlib.Path)
    parser.add_argument('tools', nargs='*', default=list(CALLS))
    args = parser.parse_args()
    if platform.system() not in ('Linux', 'Darwin'):
        print('proved tools need a sandbox, which this system does not have')
        return
    if args.repetitions < 1 or args.calls < 1:
        parser.error('--repetitions and --calls must be positive')
    if unknown := set(args.tools) - set(CALLS):
        parser.error(f'unknown tools: {", ".join(sorted(unknown))}')
    builds = ('release', 'debug') if args.check else ('release',)
    candidates = [args.aura] if args.aura else [ROOT / 'target' / build / 'aura' for build in builds]
    aura = next((path.resolve() for path in candidates if path.is_file()), None)
    if aura is None:
        parser.error(f'{candidates[0]} is missing; run cargo build --release -p aura')
    repetitions, calls = (1, 1) if args.check else (args.repetitions, args.calls)
    with tempfile.TemporaryDirectory(prefix='aura-proved-tools-bench-') as directory:
        work = pathlib.Path(directory).resolve()
        samples = {name: measure(aura, name, work, repetitions, calls) for name in args.tools}
    if args.check:
        print(f'{len(samples)} proved tools gave the expected answers')
        return
    results = {name: summarize(steps) for name, steps in samples.items()}
    print('| Tool | Prove | Prove again | Build | Call |\n| --- | ---: | ---: | ---: | ---: |')
    for name, steps in results.items():
        cells = [f"{steps[step]['median_s']:.2f} s" for step in ('prove', 'prove_again', 'build')]
        print(f"| `{name}` | {' | '.join(cells)} | {steps['call']['median_s'] * 1000:.1f} ms |")
    if args.raw_json:
        commit = subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=ROOT, text=True).strip()
        args.raw_json.parent.mkdir(parents=True, exist_ok=True)
        args.raw_json.write_text(json.dumps({
            'schema_version': REPORT_SCHEMA_VERSION, 'commit': commit,
            'host': f'{platform.system()} {platform.machine()} {platform.release()}',
            'cpus': os.cpu_count(), 'results': results, 'samples': samples,
        }, indent=2, sort_keys=True) + '\n')


if __name__ == '__main__':
    main()
