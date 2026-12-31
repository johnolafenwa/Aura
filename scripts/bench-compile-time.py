#!/usr/bin/env python3
"""Build times of Aura programs, first and after an edit; schema 2.

Each subject is built from a private copy with an installed runtime layout, so
the timings never include a Cargo build of the runtime:

- cold: `aura build` with an empty cache directory, the first build
- warm: `aura build` again, with the source unchanged and the cache filled
- edit: `aura build` after an edit in `main`
- dev_cold: the first `aura build --dev`, with an empty cache directory that
  holds only the shared runtime, which every program on a machine shares
- dev_edit: `aura build --dev` after an edit in `main`
- check: `aura check` alone, which is the front end without native code

Every edit adds a line to `main` that prints, so it changes code and moves
the lines below it. The builds prove the program first, and keep the proofs
in the cache, when an SMT solver is installed.

The subjects are SUBJECTS and each program of
benchmarks/cross_language/programs.json with "build_times": true.

One extra cold build runs with a timing wrapper around the C compiler and
reports how much of the build the final link takes.

--check also fails when a program built after an edit prints something other
than the edit and its expected line, when a rebuild with --dev compiles more
than MAX_EDITED_UNITS units, or when it takes longer than DEV_EDIT_LIMIT_S.
"""
from __future__ import annotations
import argparse
import json
import os
import pathlib
import platform
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
import tomllib
try:
    from scripts import benchmark_process, rust_baselines
except ImportError:
    import benchmark_process
    import rust_baselines
ROOT = pathlib.Path(__file__).resolve().parent.parent
REPORT_SCHEMA_VERSION = 2
# name: (path copied into the work directory, entry file inside the copy)
SUBJECTS = {
    'hello_world': ('examples/basics/hello_world.au', 'hello_world.au'),
    'reference_agent': ('examples/agents/tool_runner', 'src/main.au'),
    'unix_tls_roundtrip': ('examples/io/unix_tls_roundtrip.au', 'unix_tls_roundtrip.au'),
}
PROGRAMS = ROOT / 'benchmarks/cross_language/programs.json'
# The units an edit in one function changes: the function's own, the data,
# and the entry point, plus room for a unit of a new constant's owner.
MAX_EDITED_UNITS = 4
# The goal is 0.5 s on a desktop machine. CI machines are shared and slower,
# so the limit catches a rebuild that does the work of a first build.
DEV_EDIT_LIMIT_S = 2.0
MODES = ('cold', 'warm', 'edit', 'dev_cold', 'dev_edit', 'check')
LINK_WRAPPER = '''#!{python}
import os, subprocess, sys, time
started = time.perf_counter()
status = subprocess.call([{compiler!r}, *sys.argv[1:]])
with open({log!r}, 'a') as log:
    log.write(f'{{time.perf_counter() - started:.6f}}\\n')
sys.exit(status)
'''


def edit_line(revision):
    return f'build time edit {revision}'


def edit_source(text, revision):
    """The source with a line that prints at the start of `main`."""
    statement = f'print("{edit_line(revision)}")\n'
    edited, found = re.subn(r'^(def main\([^\n]*:\n)', lambda main: f'{main[0]}    {statement}',
                            text, count=1, flags=re.MULTILINE)
    # A script without `main` runs its top-level statements.
    return edited if found else f'{text.rstrip()}\n{statement}'


def load_subjects(programs=None):
    """Each subject's source, entry file, arguments, and expected line."""
    subjects = {name: {'source': source, 'entry': entry, 'args': None, 'expected': None}
                for name, (source, entry) in SUBJECTS.items()}
    for name, spec in (programs or json.loads(PROGRAMS.read_text())).items():
        if spec.get('build_times'):
            source, entry = f'benchmarks/cross_language/{name}', f'{name}.au'
            if (ROOT / source / 'src/main.au').is_file():
                entry = 'src/main.au'
            else:
                source = f'{source}/{entry}'
            subjects[name] = {'source': source, 'entry': entry, 'args': spec['check'],
                              'expected': spec['expected']}
    return subjects


def copy_package(source, root):
    """Copy a package and its path dependencies to the same places under `root`."""
    target = root / source.relative_to(ROOT)
    if not target.exists():
        shutil.copytree(source, target)
        manifest = tomllib.loads((source / 'Aura.toml').read_text()) if (source / 'Aura.toml').is_file() else {}
        for dependency in manifest.get('dependencies', {}).values():
            if 'path' in dependency:
                copy_package((source / dependency['path']).resolve(), root)
    return target


def compiled_units(stderr):
    """The units a `--dev` build compiled, and all it has."""
    counts = re.search(r'\(dev, compiled (\d+) of (\d+) units?\)', stderr)
    if not counts:
        raise ValueError(f'no unit count in: {stderr}')
    return int(counts[1]), int(counts[2])


def edited_output(expected, revision):
    """What an edited program prints, whatever line ending the system has."""
    return [edit_line(revision), expected]


def problems(name, row):
    """What --check reports about a measured subject."""
    found = [f'{name}: {text}' for text in row['wrong_output']]
    compiled, units = row['dev_edit_units']
    if compiled > MAX_EDITED_UNITS:
        found.append(f'{name}: an edit in one function compiled {compiled} of {units} units; '
                     f'the most is {MAX_EDITED_UNITS}')
    median = row['modes']['dev_edit']['median_s']
    if median > DEV_EDIT_LIMIT_S:
        found.append(f'{name}: a rebuild with --dev took {median:.2f} s; '
                     f'the limit is {DEV_EDIT_LIMIT_S} s')
    return found


def link_wrapper(python, compiler, log):
    return LINK_WRAPPER.format(python=python, compiler=compiler, log=str(log))


def summarize(samples):
    """Median and spread of each mode's samples, in seconds."""
    return {mode: {'median_s': statistics.median(values), 'min_s': min(values),
                   'max_s': max(values), 'samples': len(values)}
            for mode, values in samples.items()}


def stage_installed_layout(prefix, aura, runtime):
    """Lay out bin/aura and lib/aura the way a release archive does."""
    (prefix / 'bin').mkdir(parents=True)
    (prefix / 'lib/aura').mkdir(parents=True)
    shutil.copy2(aura, prefix / 'bin/aura')
    shutil.copy2(runtime, prefix / 'lib/aura/libaura_runtime.a')
    libs = subprocess.run(['cargo', 'rustc', '-q', '-p', 'aura-runtime', '--lib', '--release',
                           '--locked', '--', '--print', 'native-static-libs'], cwd=ROOT,
                          env={**os.environ, 'CARGO_TERM_COLOR': 'never'},
                          stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True, check=True)
    subprocess.run([sys.executable, str(ROOT / 'scripts/write-native-link-args.py')], cwd=ROOT,
                   env={**os.environ, 'NATIVE_STATIC_LIBS': libs.stderr,
                        'ARCHIVE_ROOT': str(prefix)}, check=True)
    return prefix / 'bin/aura'


def command(aura, mode, entry, output):
    if mode == 'check':
        return [str(aura), 'check', str(entry)]
    flags = ['--dev'] if mode == 'dev' else ['--backend', 'direct']
    return [str(aura), 'build', *flags, '-o', str(output), str(entry)]


def build(aura, entry, output, cache, env=None, mode='build'):
    """Run one `aura` command; return its wall time in seconds and its stderr."""
    started = time.perf_counter()
    result = benchmark_process.run_process_group(
        command(aura, mode, entry, output), f'aura {mode} {entry.name}',
        env={**(env or os.environ), 'AURA_CACHE_DIR': str(cache)},
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=1800)
    elapsed = time.perf_counter() - started
    stderr = result.stderr.decode(errors='replace')
    if result.returncode:
        sys.exit(f'aura {mode} {entry.name} exited {result.returncode}:\n{stderr[-4000:]}')
    return elapsed, stderr


def run_program(binary, args, work):
    """The lines the program prints, with {workdir} filled in as the suite does."""
    scratch = pathlib.Path(tempfile.mkdtemp(prefix='run-', dir=work))
    result = benchmark_process.run_process_group(
        [str(binary), *(str(scratch) if arg == '{workdir}' else arg for arg in args)],
        binary.name, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=600)
    shutil.rmtree(scratch)
    return result.stdout.decode(errors='replace').splitlines()


def measure_subject(aura, name, subject, runtime_cache, work, repetitions):
    source, entry_name = subject['source'], subject['entry']
    copy = work / 'src' / name
    if (ROOT / source).is_dir():
        copy = copy_package(ROOT / source, copy)
    else:
        copy.mkdir(parents=True)
        shutil.copy2(ROOT / source, copy / entry_name)
    entry = copy / entry_name
    original = entry.read_text()
    output = work / f'{name}.bin'
    samples = {mode: [] for mode in MODES}
    wrong_output = []

    def check_output(mode, revision):
        if subject['expected'] is None:
            return
        printed = run_program(output, subject['args'], work)
        if printed != edited_output(subject['expected'], revision):
            wrong_output.append(f'after an edit, the {mode} build printed {printed}')

    for prefix, mode in (('', 'build'), ('dev_', 'dev')):
        for _ in range(repetitions):
            entry.write_text(original)
            cache = pathlib.Path(tempfile.mkdtemp(prefix='cache-', dir=work))
            if mode == 'dev':
                shutil.copytree(runtime_cache, cache, dirs_exist_ok=True)
            samples[f'{prefix}cold'].append(build(aura, entry, output, cache, mode=mode)[0])
            if len(samples[f'{prefix}cold']) < repetitions:
                shutil.rmtree(cache)
        if mode == 'build':
            for _ in range(repetitions):
                samples['warm'].append(build(aura, entry, output, cache)[0])
        for revision in range(1, repetitions + 1):
            entry.write_text(edit_source(original, revision))
            elapsed, stderr = build(aura, entry, output, cache, mode=mode)
            samples[f'{prefix}edit'].append(elapsed)
            check_output(mode, revision)
        if mode == 'dev':
            dev_edit_units = compiled_units(stderr)
        shutil.rmtree(cache)
    entry.write_text(original)
    cache = pathlib.Path(tempfile.mkdtemp(prefix='cache-', dir=work))
    for _ in range(repetitions):
        samples['check'].append(build(aura, entry, output, cache, mode='check')[0])
    log = work / f'{name}.link-times'
    wrapper = work / 'link-wrapper'
    compiler = shutil.which(os.environ.get('CC', 'cc'))
    wrapper.write_text(link_wrapper(sys.executable, compiler, log))
    wrapper.chmod(0o755)
    linked_total, _ = build(aura, entry, output, cache, env={**os.environ, 'CC': str(wrapper)})
    shutil.rmtree(cache)
    link_s = sum(float(line) for line in log.read_text().split())
    return {'source': source, 'binary_bytes': output.stat().st_size,
            'modes': summarize(samples), 'samples': samples, 'wrong_output': wrong_output,
            'dev_edit_units': dev_edit_units,
            'link': {'build_s': linked_total, 'link_s': link_s,
                     'link_share': link_s / linked_total if linked_total else None}}


def shared_runtime_cache(aura, work):
    """A cache that holds the shared runtime `aura build --dev` links."""
    entry = work / 'warm_runtime.au'
    entry.write_text('def main():\n    print("ready")\n')
    cache = work / 'runtime-cache'
    cache.mkdir(mode=0o700)
    build(aura, entry, work / 'warm_runtime.bin', cache, mode='dev')
    return cache


def print_table(subjects):
    print(f"{'program':22}{'first':>9}{'edit':>9}{'dev first':>11}{'dev edit':>10}{'units':>9}"
          f"{'check':>9}{'link':>7}")
    for name, row in subjects.items():
        seconds = {mode: row['modes'][mode]['median_s'] for mode in MODES}
        units = '{} of {}'.format(*row['dev_edit_units'])
        print(f"{name:22}{seconds['cold']:8.2f}s{seconds['edit']:8.2f}s{seconds['dev_cold']:10.2f}s"
              f"{seconds['dev_edit']:9.2f}s{units:>9}{seconds['check']:8.3f}s"
              f"{row['link']['link_share']:7.0%}")


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument('--aura', type=pathlib.Path, default=ROOT / 'target/release/aura')
    parser.add_argument('--runtime', type=pathlib.Path,
                        default=ROOT / 'target/release/libaura_runtime.a')
    parser.add_argument('--repetitions', type=int, default=5)
    parser.add_argument('--raw-json', type=pathlib.Path)
    parser.add_argument('--check', action='store_true',
                        help='fail when a rebuild is wrong, compiles too much, or is too slow')
    parser.add_argument('--allow-dirty', action='store_true')
    parser.add_argument('subjects', nargs='*', default=[])
    args = parser.parse_args()
    known = load_subjects()
    unknown = sorted(set(args.subjects) - set(known))
    if unknown:
        parser.error(f'unknown subject {", ".join(unknown)}; there are {", ".join(known)}')
    if not args.raw_json and not args.check:
        parser.error('--raw-json is required without --check')
    if args.repetitions < 1:
        parser.error('--repetitions must be positive')
    for path in (args.aura, args.runtime):
        if not path.is_file():
            parser.error(f'{path} is missing; run cargo build --release -p aura -p aura-runtime')
    commit = subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=ROOT, text=True).strip()
    if args.raw_json and not args.allow_dirty and subprocess.check_output(['git', 'status', '--porcelain'], cwd=ROOT):
        parser.error('measurement requires a clean checkout (or --allow-dirty)')
    with tempfile.TemporaryDirectory(prefix='aura-compile-time-bench-') as directory:
        work = pathlib.Path(directory)
        aura = stage_installed_layout(work / 'prefix', args.aura, args.runtime)
        runtime_cache = shared_runtime_cache(aura, work)
        subjects = {name: measure_subject(aura, name, known[name], runtime_cache, work,
                                          args.repetitions)
                    for name in args.subjects or known}
    report = {'schema_version': REPORT_SCHEMA_VERSION, 'commit': commit,
              'aura_sha256': rust_baselines.digest(args.aura),
              'host': f'{platform.system()} {platform.machine()} {platform.release()}',
              'cpus': os.cpu_count(), 'subjects': subjects}
    if args.raw_json:
        args.raw_json.parent.mkdir(parents=True, exist_ok=True)
        args.raw_json.write_text(json.dumps(report, indent=2, sort_keys=True) + '\n')
    print_table(subjects)
    if args.check:
        found = [problem for name, row in subjects.items() for problem in problems(name, row)]
        if found:
            sys.exit('\n'.join(found))


if __name__ == '__main__':
    main()
