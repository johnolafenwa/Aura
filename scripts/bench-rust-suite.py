#!/usr/bin/env python3
"""The Rust comparison suite: does Aura beat Rust on programs it was not tuned for?

A suite is a directory with a suite.json, programs/<name>/<name>.au, and a
Cargo project in rust/ that builds an ordinary and an expert version of each
program. benchmarks/rust_suite is the public suite. The hidden suite has the
same layout in a private repository, and --suite points here at a checkout.

--check runs every version at its check size and compares the output.
Without it, each version is timed and the report is written to --report.
--verdict reads finished reports and applies benchmarks/rust_suite/bar.json.
--redact leaves program names out of the output and the report.

A ratio is Aura's median time divided by Rust's, so less than 1 favors Aura.
"""
from __future__ import annotations
import argparse
import datetime
import json
import os
import pathlib
import platform
import random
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
SUITE = ROOT / 'benchmarks/rust_suite'
BAR = SUITE / 'bar.json'
SCHEMA_VERSION = 1
VARIANTS = ('ordinary', 'expert')
TIERS = ('well_known', 'application', 'coverage')
SIZES = ('check', 'small', 'medium', 'large')
WORKDIR = '{workdir}'
TIMEOUT_S = 1800
RESAMPLES = 2000
LATENCY = re.compile(r'^latency_us p50=(\d+) p99=(\d+) max=(\d+)$', re.MULTILINE)
FIELDS = {'tier', 'category', 'threads', 'hot_code', 'sizes', 'expected', 'rust'}


class SuiteError(RuntimeError):
    pass


def load_suite(directory):
    """The suite's manifest, checked."""
    suite = json.loads((directory / 'suite.json').read_text())
    if suite['kind'] not in ('public', 'hidden'):
        raise SuiteError('kind must be public or hidden')
    for name, program in suite['programs'].items():
        problem = program_problem(directory, name, program)
        if problem:
            raise SuiteError(f'{name}: {problem}')
    return suite


def program_problem(directory, name, program):
    if set(program) != FIELDS:
        return f'fields must be {sorted(FIELDS)}'
    if program['tier'] not in TIERS:
        return f'tier must be one of {TIERS}'
    if program['threads'] not in ('one', 'all'):
        return 'threads must be one or all'
    if program['hot_code'] not in ('aura', 'rust_library'):
        return 'hot_code must be aura or rust_library'
    if set(program['sizes']) != set(SIZES):
        return f'sizes must be {SIZES}'
    if set(program['rust']) != set(VARIANTS):
        return f'rust must have {VARIANTS}'
    for variant, details in program['rust'].items():
        if set(details) != {'bin', 'source', 'licence'} or not all(details.values()):
            return f'the {variant} version needs a bin, a source and a licence'
    if not (directory / 'programs' / name / f'{name}.au').is_file():
        return 'the Aura source is missing'
    return None


def run(command, label, **options):
    result = benchmark_process.run_process_group(
        command, label, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        timeout=TIMEOUT_S, **options)
    if result.returncode:
        raise SuiteError(f'{label} exited {result.returncode}:\n'
                         f'{result.stderr.decode(errors="replace")[-4000:]}')
    return result


def rust_environment(target_cpu):
    """Inherited flags must not change the reference; both languages get one CPU level."""
    env = {key: value for key, value in os.environ.items()
           if not key.startswith('CARGO_PROFILE_') and key not in (
               'RUSTFLAGS', 'CARGO_ENCODED_RUSTFLAGS', 'RUSTC_WRAPPER',
               'RUSTC_WORKSPACE_WRAPPER')}
    if target_cpu:
        env['RUSTFLAGS'] = f'-C target-cpu={target_cpu}'
    return env


def build(directory, programs, aura, work, target_cpu, rust_target):
    """Build every version; return {name: {version: binary}}."""
    command = ['cargo', '+' + rust_baselines.TOOLCHAIN, 'build', '--release', '--locked',
               '--manifest-path', str(directory / 'rust/Cargo.toml'),
               '--target-dir', str(rust_target)]
    for program in programs.values():
        for details in program['rust'].values():
            command += ['--bin', details['bin']]
    run(command, 'Rust build', env=rust_environment(target_cpu))
    binaries = {}
    for name, program in programs.items():
        output = work / name
        flags = ['--target-cpu', target_cpu] if target_cpu else []
        run([str(aura), 'build', *flags, '-o', str(output),
             str(directory / 'programs' / name / f'{name}.au')], f'aura build {name}', cwd=ROOT)
        binaries[name] = {'aura': output, **{
            variant: rust_target / 'release' / details['bin']
            for variant, details in program['rust'].items()}}
    return binaries


def run_once(command, args, label, scratch, prefix=()):
    """Run one program in a fresh work directory; return its output and seconds."""
    with tempfile.TemporaryDirectory(dir=scratch) as workdir:
        filled = [workdir if arg == WORKDIR else arg for arg in args]
        started = time.perf_counter()
        result = run([*prefix, str(command), *filled], label)
        elapsed = time.perf_counter() - started
    return result.stdout.decode(), result.stderr.decode(errors='replace'), elapsed


def pin_prefix(threads):
    """One-thread programs stay on one CPU where the system can pin them."""
    if threads == 'one' and hasattr(os, 'sched_getaffinity') and shutil.which('taskset'):
        return ['taskset', '-c', str(max(os.sched_getaffinity(0)))]
    return []


def peak_memory(command, args, label, scratch):
    """Peak resident bytes from the system's time command, or None without one."""
    if not pathlib.Path('/usr/bin/time').exists():
        return None
    darwin = platform.system() == 'Darwin'
    prefix = ['/usr/bin/time', '-l'] if darwin else ['/usr/bin/time', '-f', 'peak_kb %M']
    _, stderr, _ = run_once(command, args, label, scratch, prefix)
    pattern = r'(\d+)\s+maximum resident set size' if darwin else r'peak_kb (\d+)'
    found = re.findall(pattern, stderr)
    if not found:
        raise SuiteError(f'{label}: the time command printed no peak memory')
    return int(found[-1]) * (1 if darwin else 1024)


def check(programs, binaries, scratch):
    for name, program in programs.items():
        for version, command in binaries[name].items():
            line = run_once(command, program['sizes']['check'], f'{name} ({version})',
                            scratch)[0].strip()
            if line != program['expected']:
                raise SuiteError(f'{name} ({version}) printed {line!r}, '
                                 f'expected {program["expected"]!r}')
        print(f'PASS {name}')


def measure(name, program, binaries, size, repetitions, scratch):
    """Time the versions in rotation, so drift on the machine touches all of them."""
    args = program['sizes'][size]
    versions = list(binaries)
    samples = {version: [] for version in versions}
    latency = {version: [] for version in versions}
    outputs = set()
    for turn in range(repetitions + 1):
        shift = turn % len(versions)
        for version in versions[shift:] + versions[:shift]:
            stdout, stderr, elapsed = run_once(binaries[version], args, f'{name} ({version})',
                                               scratch, pin_prefix(program['threads']))
            outputs.add(stdout.strip())
            if turn == 0:
                continue  # The first turn warms the file cache.
            samples[version].append(elapsed)
            match = LATENCY.search(stderr)
            if match:
                latency[version].append([int(value) for value in match.groups()])
    if len(outputs) != 1:
        raise SuiteError(f'{name}: the versions printed different results')
    return {
        'samples_s': samples,
        'latency_us': {version: rows for version, rows in latency.items() if rows},
        'binary_bytes': {version: path.stat().st_size for version, path in binaries.items()},
        'peak_bytes': {version: peak_memory(path, args, f'{name} ({version})', scratch)
                       for version, path in binaries.items()},
    }


def cpu_vendor():
    """intel, amd, apple, or the machine name."""
    if platform.system() == 'Darwin':
        return 'apple' if platform.machine() == 'arm64' else 'intel'
    try:
        text = pathlib.Path('/proc/cpuinfo').read_text()
    except OSError:
        return platform.machine()
    for marker, vendor in (('GenuineIntel', 'intel'), ('AuthenticAMD', 'amd')):
        if marker in text:
            return vendor
    return platform.machine()


def redact(records):
    return {f'program-{index:02}': record
            for index, record in enumerate(sorted(records.values(),
                                                  key=lambda item: json.dumps(item)), 1)}


def ratio(record, variant):
    samples = record['samples_s']
    return statistics.median(samples['aura']) / statistics.median(samples[variant])


def interval(records, variant, seed=1):
    """A 95% interval of the median ratio, resampling programs and their runs.

    Programs are resampled too, because the claim is about programs that are
    not in the suite.
    """
    rng = random.Random(seed)
    medians = []
    for _ in range(RESAMPLES):
        chosen = rng.choices(records, k=len(records))
        medians.append(statistics.median(
            statistics.median(rng.choices(record['samples_s']['aura'],
                                          k=len(record['samples_s']['aura'])))
            / statistics.median(rng.choices(record['samples_s'][variant],
                                            k=len(record['samples_s'][variant])))
            for record in chosen))
    medians.sort()
    return medians[int(RESAMPLES * 0.025)], medians[int(RESAMPLES * 0.975) - 1]


def headline(records):
    """Programs whose hot code Aura compiled; a shared Rust library says nothing."""
    return [record for record in records if record['hot_code'] == 'aura']


def missing_evidence(bar, public, hidden):
    """Why these reports cannot support any claim yet."""
    problems = []
    for report in (public, hidden):
        kind = report['kind']
        counted = headline(report['programs'].values())
        if len(counted) < bar['minimum_programs'][kind]:
            problems.append(f'{len(counted)} {kind} programs of {bar["minimum_programs"][kind]}')
        if report['size'] != bar['headline_size']:
            problems.append(f'the {kind} report is not at the {bar["headline_size"]} size')
        if not report['complete']:
            problems.append(f'the {kind} report covers only some programs')
        if report['dirty']:
            problems.append(f'the {kind} report comes from uncommitted code')
        if report['failures']:
            problems.append(f'{len(report["failures"])} {kind} programs failed')
        short = [record for record in counted
                 if min(statistics.median(times) for times in record['samples_s'].values())
                 < bar['minimum_sample_s']]
        if short:
            problems.append(f'{len(short)} {kind} programs run too briefly to time')
        few = [record for record in counted
               if min(map(len, record['samples_s'].values())) < bar['minimum_repetitions']]
        if few:
            problems.append(f'{len(few)} {kind} programs have too few runs')
    if public['commit'] != hidden['commit']:
        problems.append('the reports are of different commits')
    if public['compiler_sha256'] != hidden['compiler_sha256']:
        problems.append('the reports are of different compiler builds')
    applications = [record for record in headline(public['programs'].values())
                    if record['tier'] == 'application']
    if len(applications) < bar['minimum_applications']:
        problems.append(f'{len(applications)} large applications of {bar["minimum_applications"]}')
    categories = {}
    for report in (public, hidden):
        for record in headline(report['programs'].values()):
            categories[record['category']] = categories.get(record['category'], 0) + 1
    covered = [name for name, count in categories.items()
               if count >= bar['minimum_category_programs']]
    if len(covered) < bar['minimum_categories']:
        problems.append(f'{len(covered)} categories of {bar["minimum_categories"]}')
    return problems


def judge(bar, public, hidden, variant):
    """Apply the bar to one run; return the numbers and the rules it broke."""
    unseen = headline(hidden['programs'].values())
    everything = headline([*public['programs'].values(), *hidden['programs'].values()])
    if not unseen:
        return {'broken': ['there are no hidden programs']}
    median = statistics.median(ratio(record, variant) for record in unseen)
    low, high = interval(unseen, variant)
    worst = max(ratio(record, variant) for record in everything)
    by_category = {}
    for record in everything:
        by_category.setdefault(record['category'], []).append(ratio(record, variant))
    won = sum(statistics.median(ratios) < 1 for ratios in by_category.values())
    broken = []
    if median > bar['median_ratio_at_most']:
        broken.append(f'hidden median {median:.3f} is above {bar["median_ratio_at_most"]}')
    if high >= bar['interval_upper_below']:
        broken.append(f'the hidden interval reaches {high:.3f}')
    if worst > bar['worst_ratio_at_most']:
        broken.append(f'the worst program is {worst:.2f}')
    if won / len(by_category) <= bar['categories_won_above']:
        broken.append(f'Aura wins {won} of {len(by_category)} categories')
    return {'hidden_median': median, 'hidden_interval': [low, high], 'worst': worst,
            'categories_won': won, 'categories': len(by_category),
            'losses': sum(ratio(record, variant) >= 1 for record in everything),
            'broken': broken}


def verdict(bar, reports):
    """The bar over a set of reports: every platform, on separate days."""
    problems = []
    if len({(report['commit'], report['target_cpu']) for report in reports}) > 1:
        problems.append('the reports are of different commits or CPU levels')
    results = {variant: {} for variant in VARIANTS}
    for name in bar['platforms']:
        days = {}
        for report in reports:
            if report['platform'] == name:
                pair = days.setdefault(report['started'][:10], {})
                if report['kind'] in pair:
                    problems.append(f'{name}: two {report["kind"]} reports on one day')
                pair[report['kind']] = report
        complete = {day: pair for day, pair in days.items() if len(pair) == 2}
        if len(complete) != len(days):
            problems.append(f'{name}: a run lacks its public or hidden half')
        if len(complete) < bar['runs_per_platform']:
            problems.append(f'{name}: {len(complete)} of {bar["runs_per_platform"]} runs')
        for day, pair in sorted(complete.items()):
            problems += [f'{name} {day}: {problem}' for problem in
                         missing_evidence(bar, pair['public'], pair['hidden'])]
            for variant in VARIANTS:
                results[variant][f'{name} {day}'] = judge(bar, pair['public'], pair['hidden'],
                                                          variant)
    claims = {}
    for variant, runs in results.items():
        if problems:
            claims[variant] = 'not enough evidence'
        elif any(result['broken'] for result in runs.values()):
            claims[variant] = 'not met'
        else:
            claims[variant] = 'met'
    return {'claims': claims, 'missing': problems, 'runs': results}


def print_verdict(result):
    for variant, outcome in result['claims'].items():
        print(f'faster than {variant} Rust: {outcome}')
        for run_name, details in result['runs'][variant].items():
            if 'hidden_median' in details:
                low, high = details['hidden_interval']
                print(f'  {run_name}: hidden median {details["hidden_median"]:.3f} '
                      f'({low:.3f} to {high:.3f}), worst {details["worst"]:.2f}, '
                      f'{details["losses"]} losses')
            for rule in details['broken']:
                print(f'  {run_name}: {rule}')
    for problem in result['missing']:
        print(f'  missing: {problem}')


def print_row(name, record):
    times = {version: statistics.median(samples) * 1000
             for version, samples in record['samples_s'].items()}
    print(f'{name:<20} {times["aura"]:>9.1f} {times["ordinary"]:>9.1f} {times["expert"]:>9.1f} '
          f'{ratio(record, "ordinary"):>8.2f}x {ratio(record, "expert"):>8.2f}x', flush=True)


def git(directory, *args):
    return subprocess.run(['git', '-C', str(directory), *args], check=True,
                          capture_output=True, text=True).stdout.strip()


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--suite', type=pathlib.Path, default=SUITE)
    parser.add_argument('--check', action='store_true')
    parser.add_argument('--verdict', type=pathlib.Path, nargs='+', metavar='REPORT')
    parser.add_argument('--aura', type=pathlib.Path, default=ROOT / 'target/release/aura')
    parser.add_argument('--size', choices=SIZES[1:], default='medium')
    parser.add_argument('--repetitions', type=int, default=11)
    parser.add_argument('--target-cpu', choices=('x86-64-v2', 'x86-64-v3', 'x86-64-v4'))
    parser.add_argument('--rust-target-dir', type=pathlib.Path)
    parser.add_argument('--report', type=pathlib.Path)
    parser.add_argument('--redact', action='store_true',
                        help='leave program names out of everything this prints and writes')
    parser.add_argument('programs', nargs='*')
    args = parser.parse_args()
    if args.verdict:
        result = verdict(json.loads(BAR.read_text()),
                         [json.loads(path.read_text()) for path in args.verdict])
        print_verdict(result)
        sys.exit(any(outcome != 'met' for outcome in result['claims'].values()))
    if args.redact and args.check:
        parser.error('--redact is for timed runs')
    suite = load_suite(args.suite)
    unknown = set(args.programs) - set(suite['programs'])
    if unknown:
        parser.error(f'unknown programs: {", ".join(sorted(unknown))}')
    programs = {name: program for name, program in sorted(suite['programs'].items())
                if not args.programs or name in args.programs}
    aura = args.aura.resolve()
    if not aura.is_file():
        parser.error(f'no Aura compiler at {aura}')
    started = datetime.datetime.now(datetime.timezone.utc).isoformat(timespec='seconds')
    with tempfile.TemporaryDirectory(prefix='aura-rust-suite-') as directory:
        work = pathlib.Path(directory)
        (work / 'runs').mkdir()
        try:
            binaries = build(args.suite.resolve(), programs, aura, work, args.target_cpu,
                             (args.rust_target_dir or work / 'rust-target').resolve())
            if args.check:
                check(programs, binaries, work / 'runs')
                return
        except SuiteError as error:
            sys.exit('a build failed' if args.redact else str(error))
        print(f'{"program":<20} {"aura ms":>9} {"ordinary":>9} {"expert":>9} '
              f'{"/ordinary":>9} {"/expert":>9}', flush=True)
        records, failures = {}, []
        for name, program in programs.items():
            try:
                record = measure(name, program, binaries[name], args.size, args.repetitions,
                                 work / 'runs')
            except SuiteError as error:
                failures.append(name)
                print('a program failed' if args.redact else error, flush=True)
                continue
            records[name] = {**{key: program[key] for key in ('tier', 'category', 'hot_code')},
                             **record}
            if not args.redact:
                print_row(name, record)
    if args.redact:
        records = redact(records)
        failures = ['hidden'] * len(failures)
        for name, record in records.items():
            print_row(name, record)
    report = {
        'schema_version': SCHEMA_VERSION, 'kind': suite['kind'], 'started': started,
        'platform': cpu_vendor(), 'machine': platform.platform(), 'cpus': os.cpu_count(),
        'commit': git(ROOT, 'rev-parse', 'HEAD'),
        'dirty': bool(git(ROOT, 'status', '--porcelain')),
        'compiler_sha256': rust_baselines.digest(aura), 'target_cpu': args.target_cpu,
        'size': args.size, 'complete': not args.programs, 'failures': failures,
        'programs': records}
    if args.report:
        args.report.write_text(json.dumps(report, indent=1, sort_keys=True) + '\n')
    if failures:
        sys.exit(f'{len(failures)} program(s) failed')


if __name__ == '__main__':
    main()
