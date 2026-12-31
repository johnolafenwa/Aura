#!/usr/bin/env python3
"""Cross-language programs: Aura against Python and Rust on the same work; schema 1.

Each program in benchmarks/cross_language/<name>/ is written three times, as
<name>.au, <name>.py, and <name>.rs, and each version prints one summary line. A
program that uses an Aura package is one itself, with src/main.au as its Aura version.
benchmarks/cross_language/programs.json gives every program a small check size
with the line it must print, and a larger bench size.

--check builds every program and runs all three versions at the check size.
Each must print the expected line. CI runs this mode, and it records no times.

Without --check, each version runs at the bench size (or the check size with
--size check) and the script prints the median wall time of each in
milliseconds, with Aura's ratio to Python and to Rust. All three versions must
print the same line. --callgrind also counts the instructions that the Aura and
Rust versions execute, under valgrind. --raw-json writes every sample.

--compare-rust runs Aura, checked Rust and release Rust in rotation. It checks
the output of every run and records both sets of ratios in schema 2.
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
try:
    from scripts import benchmark_process, rust_baselines
except ImportError:
    import benchmark_process
    import rust_baselines
ROOT = pathlib.Path(__file__).resolve().parent.parent
BENCH_DIR = ROOT / 'benchmarks/cross_language'
MANIFEST = BENCH_DIR / 'programs.json'
LANGUAGES = ('python', 'rust', 'aura')
# Replaced by a fresh, empty directory for each run of a program that writes files.
WORKDIR = '{workdir}'
REPORT_SCHEMA_VERSION = 1
# Timed runs use release Rust with overflow checks, as Aura checks every integer
# operation. --check only compares output, so it builds unoptimized and quickly.
TIMING_PROFILE = 'cross-language'
CHECK_PROFILE = 'dev'
RUN_TIMEOUT_S = 1800
# Windows names its executables with this suffix.
EXE = '.exe' if os.name == 'nt' else ''
CALLGRIND_TOTAL = re.compile(r'^==\d+== Collected : (\d+)$', re.MULTILINE)


class BenchmarkError(RuntimeError):
    pass


def load_programs(path=MANIFEST):
    return json.loads(path.read_text())


def resolve_aura():
    for candidate in (ROOT / f'target/release/aura{EXE}', ROOT / f'target/debug/aura{EXE}'):
        if candidate.is_file():
            return candidate
    sys.exit('no aura binary found; run cargo build --release -p aura first')


def expand_args(args, workdir):
    """The program's arguments, with the {workdir} placeholder filled in."""
    return [str(workdir) if arg == WORKDIR else arg for arg in args]


def run(command, label, **kwargs):
    """Run a command; fail with its stderr when it does not exit 0."""
    result = benchmark_process.run_process_group(command, label, stdout=subprocess.PIPE,
                                                 stderr=subprocess.PIPE, **kwargs)
    if result.returncode:
        raise BenchmarkError(f'{label} exited {result.returncode}:\n'
                             f'{result.stderr.decode(errors="replace")[-4000:]}')
    return result


def rust_build_command(target, profile, names):
    command = ['cargo', '+' + rust_baselines.TOOLCHAIN, 'build', '--locked', '--profile', profile,
               '--features', 'cross-language',
               '--manifest-path', str(rust_baselines.PROJECT / 'Cargo.toml'),
               '--target-dir', str(target)]
    for name in names:
        command += ['--bin', name]
    return command


def build_rust(target, profile, names):
    """Build the Rust versions; return each program's binary."""
    target = pathlib.Path(target).resolve()
    # Inherited profile overrides must not silently change the reference lane.
    env = {k: v for k, v in os.environ.items() if not k.startswith('CARGO_PROFILE_')
           and k not in ('RUSTFLAGS', 'CARGO_ENCODED_RUSTFLAGS', 'RUSTC_WRAPPER',
                         'RUSTC_WORKSPACE_WRAPPER')}
    run(rust_build_command(target, profile, names), 'Rust cross-language build', env=env,
        timeout=RUN_TIMEOUT_S)
    directory = 'debug' if profile == 'dev' else profile
    return {name: target / directory / f'{name}{EXE}' for name in names}


def aura_source(name):
    """The Aura version's file: <name>.au, or src/main.au when it is a package."""
    package = BENCH_DIR / name / 'src/main.au'
    return package if package.is_file() else BENCH_DIR / name / f'{name}.au'


def build_aura(aura, names, output, failures=None):
    """Build the Aura versions with `aura build`; return each program's binary.

    With a `failures` list, a program that does not build is added to it and
    left out of the result.
    """
    binaries = {}
    for name in names:
        binary = output / f'{name}{EXE}'
        try:
            run([str(aura), 'build', '-o', str(binary), str(aura_source(name))],
                f'aura build {name}', cwd=ROOT, timeout=RUN_TIMEOUT_S)
        except BenchmarkError as error:
            if failures is None:
                raise
            failures.append(f'{name}: {error}')
            print(f'{name:<20} FAILED to build: {str(error).splitlines()[-1][:200]}', flush=True)
            continue
        binaries[name] = binary
    return binaries


def commands(name, python, rust, aura):
    """Each language's command for one program, without its arguments."""
    return {'python': [python, str(BENCH_DIR / name / f'{name}.py')],
            'rust': [str(rust[name])], 'aura': [str(aura[name])]}


def run_once(command, args, label, scratch, prefix=()):
    """Run one program in a fresh work directory; return stdout, stderr, and seconds."""
    with tempfile.TemporaryDirectory(dir=scratch) as workdir:
        started = time.perf_counter()
        result = run([*prefix, *command, *expand_args(args, workdir)], label, timeout=RUN_TIMEOUT_S)
        elapsed = time.perf_counter() - started
    return result.stdout.decode(), result.stderr.decode(errors='replace'), elapsed


def callgrind_instructions(stderr):
    match = CALLGRIND_TOTAL.search(stderr)
    if match is None:
        raise BenchmarkError('callgrind printed no instruction total')
    return int(match.group(1))


def check(programs, names, python, rust, aura, scratch):
    """Run every version at its check size; return the failures."""
    failures = []
    for name in names:
        spec = programs[name]
        for language, command in commands(name, python, rust, aura).items():
            stdout, _, elapsed = run_once(command, spec['check'], f'{name} ({language})', scratch)
            line = stdout.strip()
            if line == spec['expected']:
                print(f'PASS {name} ({language}, {elapsed * 1000:.0f} ms)')
            else:
                failures.append(f'{name} ({language}) printed {line!r}, '
                                f'expected {spec["expected"]!r}')
                print(f'FAIL {failures[-1]}')
    return failures


def measure(programs, names, size, repetitions, python, rust, aura, scratch, callgrind,
            failures=None):
    """Time every version of every program; return one record per program.

    With a `failures` list, a program that fails is added to it and the rest
    still run.
    """
    records = {}
    for name in names:
        try:
            records[name] = measure_program(programs, name, size, repetitions, python, rust, aura,
                                            scratch, callgrind)
        except BenchmarkError as error:
            if failures is None:
                raise
            failures.append(f'{name}: {error}')
            print(f'{name:<20} FAILED: {str(error).splitlines()[0][:200]}', flush=True)
    return records


def measure_program(programs, name, size, repetitions, python, rust, aura, scratch, callgrind):
    """Time every version of one program; print and return its record."""
    args = programs[name][size]
    record = {'args': args, 'samples_s': {}, 'stdout': {}}
    for language, command in commands(name, python, rust, aura).items():
        samples = []
        for _ in range(repetitions):
            stdout, _, elapsed = run_once(command, args, f'{name} ({language})', scratch)
            samples.append(elapsed)
            previous = record['stdout'].setdefault(language, stdout)
            if stdout != previous:
                raise BenchmarkError(f'{name} ({language}): output changed between runs')
        record['samples_s'][language] = samples
    if callgrind:
        record['instructions'] = {}
        for language in ('rust', 'aura'):
            with tempfile.TemporaryDirectory(dir=scratch) as profile:
                prefix = [callgrind, '--tool=callgrind',
                          f'--callgrind-out-file={pathlib.Path(profile) / "out"}']
                _, stderr, _ = run_once(commands(name, python, rust, aura)[language], args,
                                        f'{name} ({language}, callgrind)', scratch, prefix)
            record['instructions'][language] = callgrind_instructions(stderr)
    print(format_row(name, summarize_record(name, record)), flush=True)
    return record


def summarize_record(name, record):
    """Median milliseconds per language and Aura's ratios; the outputs must agree."""
    lines = {language: stdout.strip() for language, stdout in record['stdout'].items()}
    for language in ('rust', 'aura'):
        if lines[language] != lines['python']:
            raise BenchmarkError(f'{name}: {language} printed {lines[language]!r}, '
                                 f'Python printed {lines["python"]!r}')
    row = {f'{language}_ms': statistics.median(samples) * 1000
           for language, samples in record['samples_s'].items()}
    row['aura_vs_python'] = row['aura_ms'] / row['python_ms']
    row['aura_vs_rust'] = row['aura_ms'] / row['rust_ms']
    instructions = record.get('instructions')
    if instructions:
        row['rust_instructions'] = instructions['rust']
        row['aura_instructions'] = instructions['aura']
        row['aura_vs_rust_instructions'] = instructions['aura'] / instructions['rust']
    return row


HEADER = (f'{"program":<20} {"python ms":>10} {"rust ms":>9} {"aura ms":>10} '
          f'{"vs python":>9} {"vs rust":>8}')


def format_row(name, row):
    text = (f'{name:<20} {row["python_ms"]:>10.1f} {row["rust_ms"]:>9.1f} {row["aura_ms"]:>10.1f} '
            f'{row["aura_vs_python"]:>8.2f}x {row["aura_vs_rust"]:>7.1f}x')
    if 'aura_instructions' in row:
        text += (f'   instructions: rust {row["rust_instructions"] / 1e6:,.1f}M, '
                 f'aura {row["aura_instructions"] / 1e6:,.1f}M '
                 f'({row["aura_vs_rust_instructions"]:.1f}x)')
    return text


RUST_PROFILES = {'rust_checked': TIMING_PROFILE, 'rust_release': 'release'}


def measure_profiles(name, spec, binaries, size, repetitions, scratch):
    """Check each binary, then rotate which one runs first in each round."""
    def once(lane, key):
        command = [str(binaries[lane])]
        stdout, _, elapsed = run_once(command, spec[key], f'{name} ({lane})', scratch)
        return stdout.strip(), elapsed

    order = list(binaries)
    for lane in order:
        line, _ = once(lane, 'check')
        if line != spec['expected']:
            raise BenchmarkError(f'{lane} printed {line!r}, expected {spec["expected"]!r}')
    samples = {lane: [] for lane in order}
    expected = spec['expected'] if size == 'check' else None
    for _ in range(repetitions):
        for lane in order:
            line, elapsed = once(lane, size)
            if expected is None:
                expected = line
            if line != expected:
                raise BenchmarkError(f'{lane} printed {line!r}, expected {expected!r}')
            samples[lane].append(elapsed)
        order = order[1:] + order[:1]
    return {'stdout': expected, 'samples_s': samples, 'first_round': list(binaries)}


def profile_row(record):
    row = {f'{lane}_ms': statistics.median(times) * 1000
           for lane, times in record['samples_s'].items()}
    for lane in RUST_PROFILES:
        row[f'aura_vs_{lane}'] = row['aura_ms'] / row[f'{lane}_ms']
    return row


def profile_totals(rows):
    totals = {}
    for lane in RUST_PROFILES:
        ratios = {name: row[f'aura_vs_{lane}'] for name, row in rows.items()}
        slowest = max(ratios, key=ratios.get)
        totals[lane] = {'median': statistics.median(ratios.values()),
                        'wins': sum(value < 1 for value in ratios.values()),
                        'slowest': slowest, 'maximum': ratios[slowest]}
    return totals


def compare_rust(args, programs, names, aura, work):
    """Report both Rust profiles separately. Never aggregate an incomplete run."""
    failures = [] if args.keep_going else None
    binaries = {lane: build_rust(args.rust_target_dir or work / 'rust-target', profile, names)
                for lane, profile in RUST_PROFILES.items()}
    binaries['aura'] = build_aura(aura, names, work / 'aura', failures)
    records, rows = {}, {}
    print(f'{"program":<20} {"checked ms":>11} {"release ms":>11} {"aura ms":>11} '
          f'{"vs checked":>11} {"vs release":>11}', flush=True)
    for name in names:
        if name not in binaries['aura']:
            continue
        runs = {lane: paths[name] for lane, paths in binaries.items()}
        try:
            record = measure_profiles(name, programs[name], runs, args.size,
                                      args.repetitions, work / 'runs')
        except BenchmarkError as error:
            if failures is None:
                raise BenchmarkError(f'{name}: {error}') from error
            failures.append(f'{name}: {error}')
            print(f'{name:<20} FAILED: {error}', flush=True)
            continue
        records[name] = record
        row = rows[name] = profile_row(record)
        print(f'{name:<20} {row["rust_checked_ms"]:11.2f} {row["rust_release_ms"]:11.2f} '
              f'{row["aura_ms"]:11.2f} {row["aura_vs_rust_checked"]:10.3f}x '
              f'{row["aura_vs_rust_release"]:10.3f}x', flush=True)
    totals = {} if failures else profile_totals(rows)
    for lane, stats in totals.items():
        print(f'{lane}: median {stats["median"]:.3f}x, {stats["wins"]}/{len(rows)} wins, '
              f'maximum {stats["maximum"]:.3f}x ({stats["slowest"]})')
    if args.raw_json:
        report = {
            'schema_version': 2, 'mode': 'compare-rust', 'profiles': RUST_PROFILES,
            'commit': subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=ROOT, text=True).strip(),
            'dirty': bool(subprocess.check_output(['git', 'status', '--porcelain'], cwd=ROOT)),
            'aura': str(aura), 'rust_toolchain': rust_baselines.TOOLCHAIN,
            'size': args.size, 'repetitions': args.repetitions, 'machine': platform.platform(),
            'records': records, 'summary': rows, 'totals': totals, 'failures': failures or [],
        }
        args.raw_json.write_text(json.dumps(report, indent=2, sort_keys=True) + '\n')
    if failures:
        sys.exit(f'{len(failures)} program(s) failed:\n' + '\n'.join(failures))


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--check', action='store_true',
                        help='compare every version against the expected output')
    parser.add_argument('--compare-rust', action='store_true',
                        help='time Aura against checked and release Rust in rotation')
    parser.add_argument('--aura', type=pathlib.Path)
    parser.add_argument('--python', default=sys.executable)
    parser.add_argument('--size', choices=('bench', 'check'), default='bench')
    parser.add_argument('--repetitions', type=int, default=3)
    parser.add_argument('--callgrind', action='store_true',
                        help='also count Aura and Rust instructions under valgrind')
    parser.add_argument('--raw-json', type=pathlib.Path)
    parser.add_argument('--keep-going', action='store_true',
                        help='time the remaining programs after one fails, then exit 1')
    parser.add_argument('--rust-target-dir', type=pathlib.Path,
                        help='reuse this Cargo target directory (default: a fresh one)')
    parser.add_argument('programs', nargs='*')
    args = parser.parse_args()
    if args.repetitions < 1:
        parser.error('--repetitions must be positive')
    if args.compare_rust and (args.check or args.callgrind):
        parser.error('--compare-rust runs separately from --check and --callgrind')
    if args.compare_rust and len(set(args.programs)) != len(args.programs):
        parser.error('--compare-rust requires distinct program names')
    programs = load_programs()
    names = args.programs or sorted(programs)
    unknown = sorted(set(names) - set(programs))
    if unknown:
        parser.error(f'unknown programs: {", ".join(unknown)}')
    aura = (args.aura or resolve_aura()).resolve()
    callgrind = None
    if args.callgrind:
        callgrind = shutil.which('valgrind')
        if callgrind is None:
            parser.error('--callgrind needs valgrind on PATH')
    with tempfile.TemporaryDirectory(prefix='aura-cross-language-') as directory:
        work = pathlib.Path(directory)
        (work / 'aura').mkdir()
        (work / 'runs').mkdir()
        if args.compare_rust:
            return compare_rust(args, programs, names, aura, work)
        profile = CHECK_PROFILE if args.check else TIMING_PROFILE
        rust = build_rust(args.rust_target_dir or work / 'rust-target', profile, names)
        failures = [] if args.keep_going and not args.check else None
        aura_binaries = build_aura(aura, names, work / 'aura', failures)
        names = [name for name in names if name in aura_binaries]
        if args.check:
            failures = check(programs, names, args.python, rust, aura_binaries, work / 'runs')
            if failures:
                sys.exit(f'{len(failures)} cross-language check(s) failed')
            print(f'{len(names)} programs print the expected line in Python, Rust, and Aura')
            return
        print(HEADER, flush=True)
        records = measure(programs, names, args.size, args.repetitions, args.python, rust,
                          aura_binaries, work / 'runs', callgrind, failures)
    summary = {name: summarize_record(name, record) for name, record in records.items()}
    if args.raw_json:
        commit = subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=ROOT, text=True).strip()
        dirty = bool(subprocess.check_output(['git', 'status', '--porcelain'], cwd=ROOT))
        python_version = subprocess.check_output([args.python, '--version'], text=True).strip()
        report = {'schema_version': REPORT_SCHEMA_VERSION, 'commit': commit, 'dirty': dirty,
                  'aura': str(aura), 'python': python_version, 'size': args.size,
                  'repetitions': args.repetitions, 'machine': platform.platform(),
                  'records': records, 'summary': summary}
        args.raw_json.write_text(json.dumps(report, indent=2, sort_keys=True) + '\n')
    if failures:
        sys.exit(f'{len(failures)} program(s) failed:\n' + '\n'.join(failures))


if __name__ == '__main__':
    main()
