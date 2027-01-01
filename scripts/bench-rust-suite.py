#!/usr/bin/env python3
"""The Rust comparison suite: does Aura beat Rust on programs it was not tuned for?

A suite is a directory with a suite.json and parts/*.json, programs/<name>/<name>.au,
and a Cargo project in rust/ that builds an ordinary and an expert version of each
program. benchmarks/rust_suite is the public suite. Each fresh set has the same
layout under benchmarks/rust_suite/fresh/<version>, chosen after that version's
compiler was frozen by scripts/draw-rust-suite.py.

--group picks the known real programs (the default), the small feature tests in
features/, or all of them. Feature tests are never part of a claim.
--check runs every version at its check size and compares the output.
Without it, each version is timed and the report is written to --report.
--sample runs the few programs in sample.json, for each change to Aura.
--merge joins the reports of a run split with --shard.
--scores prints a score for each area from a report.
--verdict reads finished reports and applies benchmarks/rust_suite/bar.json.

A ratio is Aura's median time divided by Rust's, so less than 1 favors Aura.
"""
from __future__ import annotations
import argparse
import concurrent.futures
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
    from scripts import benchmark_process, rust_baselines, rust_suite_scores
except ImportError:
    import benchmark_process
    import rust_baselines
    import rust_suite_scores
ROOT = pathlib.Path(__file__).resolve().parent.parent
SUITE = ROOT / 'benchmarks/rust_suite'
BAR = SUITE / 'bar.json'
SCHEMA_VERSION = 2
VARIANTS = ('ordinary', 'expert')
TIERS = ('well_known', 'application', 'coverage', 'feature')
FIELDS_OF_WORK = ('general', 'ml')
SIZES = ('check', 'small', 'medium', 'large')
WORKDIR = '{workdir}'
TIMEOUT_S = 1800
FEATURE_TIMEOUT_S = 60
RESAMPLES = 2000
LATENCY = re.compile(r'^latency_us p50=(\d+) p99=(\d+) max=(\d+)$', re.MULTILINE)
WORK = re.compile(r'^work_s (\d+(?:\.\d+)?(?:e-?\d+)?)$', re.MULTILINE)
FIELDS = {'tier', 'category', 'threads', 'hot_code', 'sizes', 'expected', 'rust'}
OPTIONAL = {'field', 'device', 'tool', 'features'}
ratio, rust_samples = rust_suite_scores.ratio, rust_suite_scores.rust_samples


class SuiteError(RuntimeError):
    pass


def load_suite(directory):
    """The suite's manifest, checked."""
    suite = json.loads((directory / 'suite.json').read_text())
    # Each group of authors keeps its own file, so that they don't edit the same one.
    for part in sorted((directory / 'parts').glob('*.json')):
        programs = json.loads(part.read_text())['programs']
        repeated = suite['programs'].keys() & programs.keys()
        if repeated:
            raise SuiteError(f'{part.name} repeats {", ".join(sorted(repeated))}')
        suite['programs'].update(programs)
    if suite['kind'] not in ('public', 'fresh'):
        raise SuiteError('kind must be public or fresh')
    if suite['kind'] == 'fresh' and not suite.get('frozen_compilers'):
        raise SuiteError('a fresh set names the SHA-256 of each frozen compiler')
    for name, program in suite['programs'].items():
        problem = program_problem(directory, name, program)
        if problem:
            raise SuiteError(f'{name}: {problem}')
        program.setdefault('field', 'general')
        program.setdefault('device', 'cpu')
    return suite


def program_problem(directory, name, program):
    gpu = program.get('device') == 'gpu'
    feature = program.get('tier') == 'feature'
    # Rust has no usual way to run on a GPU, so there the tool can stand alone.
    needed = FIELDS - {'rust'} if gpu and 'rust' not in program else FIELDS
    if feature:
        needed = needed | {'features'}
    if not needed <= set(program) <= FIELDS | OPTIONAL:
        return f'fields must be {sorted(needed)}, and may be {sorted(OPTIONAL)}'
    if program['tier'] not in TIERS:
        return f'tier must be one of {TIERS}'
    if program.get('field', 'general') not in FIELDS_OF_WORK:
        return f'field must be one of {FIELDS_OF_WORK}'
    if program.get('device', 'cpu') not in ('cpu', 'gpu'):
        return 'device must be cpu or gpu'
    if program['threads'] not in ('one', 'all'):
        return 'threads must be one or all'
    if program['hot_code'] not in ('aura', 'rust_library'):
        return 'hot_code must be aura or rust_library'
    if set(program['sizes']) != set(SIZES):
        return f'sizes must be {SIZES}'
    if feature and len(program['features']) < 2:
        return 'a feature test combines at least two features'
    variants = ('ordinary',) if feature else VARIANTS
    if 'rust' in program and set(program['rust']) != set(variants):
        return f'rust must have {variants}'
    for variant, details in program.get('rust', {}).items():
        if set(details) != {'bin', 'source', 'licence'} or not all(details.values()):
            return f'the {variant} version needs a bin, a source and a licence'
    if gpu and 'tool' not in program:
        return 'a GPU program is compared with a tool'
    if 'tool' in program:
        tool = program['tool']
        if set(tool) != {'script', 'packages', 'source', 'licence'}:
            return 'the tool needs a script, packages, a source and a licence'
        # A tool from Python's own library needs no packages.
        if not all(tool[key] for key in ('script', 'source', 'licence')):
            return 'the tool needs a script, a source and a licence'
        if not all('==' in package for package in tool['packages']):
            return 'every package of the tool needs an exact version'
        if not (directory / 'programs' / name / tool['script']).is_file():
            return 'the script of the tool is missing'
    if not aura_source(directory, name, program).is_file():
        return 'the Aura source is missing'
    return None


def aura_source(directory, name, program):
    if program['tier'] == 'feature':
        return directory / 'features' / f'{name}.au'
    return directory / 'programs' / name / f'{name}.au'


def tool_packages(programs):
    return sorted({package for program in programs.values()
                   for package in program.get('tool', {}).get('packages', [])})


def select(programs, group, device):
    """The programs of one group. GPU programs always run apart."""
    return {name: program for name, program in sorted(programs.items())
            if program['device'] == device
            and (group == 'all' or (program['tier'] == 'feature') == (group == 'features'))}


def run(command, label, timeout=TIMEOUT_S, **options):
    try:
        result = benchmark_process.run_process_group(
            command, label, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            timeout=timeout, **options)
    except subprocess.TimeoutExpired as error:
        raise SuiteError(f'{label} did not finish in {timeout} s') from error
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


def build(directory, programs, aura, work, target_cpu, rust_target, tools_python=None):
    """Build every version; return {name: {version: command}} and {name: problem}.

    A program that Aura cannot build is a failure of that program only.
    """
    command = ['cargo', '+' + rust_baselines.TOOLCHAIN, 'build', '--release', '--locked',
               '--manifest-path', str(directory / 'rust/Cargo.toml'),
               '--target-dir', str(rust_target)]
    bins = {details['bin'] for program in programs.values()
            for details in program.get('rust', {}).values()}
    for name in sorted(bins):
        command += ['--bin', name]
    if bins:
        run(command, 'Rust build', env=rust_environment(target_cpu))
    flags = ['--target-cpu', target_cpu] if target_cpu else []

    def compile_aura(name):
        source = aura_source(directory, name, programs[name])
        try:
            run([str(aura), 'build', *flags, '-o', str(work / name), str(source)],
                f'aura build {name}', cwd=ROOT)
        except SuiteError as error:
            return str(error)
        return None

    # Building a large application can take 9 GB, so those are built one at a time.
    large = [name for name in programs if programs[name]['tier'] == 'application']
    small = [name for name in programs if name not in large]
    with concurrent.futures.ThreadPoolExecutor(os.cpu_count()) as pool:
        built = dict(zip(small, pool.map(compile_aura, small)))
    built |= {name: compile_aura(name) for name in large}

    commands = {}
    problems = {name: built[name] for name in programs if built[name]}
    for name, program in programs.items():
        if name in problems:
            continue
        commands[name] = {'aura': [str(work / name)]}
        for variant, details in program.get('rust', {}).items():
            binary = str(rust_target / 'release' / details['bin'])
            # One binary holds every feature test, and takes the test's name first.
            commands[name][variant] = [binary, *([name] if program['tier'] == 'feature' else [])]
        if tools_python and 'tool' in program:
            commands[name]['tool'] = [str(tools_python), str(
                directory / 'programs' / name / program['tool']['script'])]
    return commands, problems


def run_once(command, args, label, scratch, prefix=(), timeout=TIMEOUT_S):
    """Run one program in a fresh work directory; return its output and seconds."""
    with tempfile.TemporaryDirectory(dir=scratch) as workdir:
        filled = [workdir if arg == WORKDIR else arg for arg in args]
        started = time.perf_counter()
        result = run([*prefix, *command, *filled], label, timeout)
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


def time_limit(program):
    return FEATURE_TIMEOUT_S if program['tier'] == 'feature' else TIMEOUT_S


def check(programs, commands, scratch):
    """Compare every version's line at the check size; return {name: problem}."""
    problems = {}
    for name, versions in commands.items():
        program = programs[name]
        try:
            for version, command in versions.items():
                line = run_once(command, program['sizes']['check'], f'{name} ({version})',
                                scratch, timeout=time_limit(program))[0].strip()
                if line != program['expected']:
                    raise SuiteError(f'{name} ({version}) printed {line!r}, '
                                     f'expected {program["expected"]!r}')
        except SuiteError as error:
            problems[name] = str(error)
        else:
            print(f'PASS {name}', flush=True)
    return problems


def measure(name, program, commands, size, repetitions, scratch):
    """Time the versions in rotation, so drift on the machine touches all of them."""
    args = program['sizes'][size]
    versions = list(commands)
    samples, latency, work = ({version: [] for version in versions} for _ in range(3))
    outputs = set()
    for turn in range(repetitions + 1):
        shift = turn % len(versions)
        for version in versions[shift:] + versions[:shift]:
            stdout, stderr, elapsed = run_once(
                commands[version], args, f'{name} ({version})', scratch,
                pin_prefix(program['threads']), time_limit(program))
            outputs.add(stdout.strip())
            if turn == 0:
                continue  # The first turn warms the file cache.
            samples[version].append(elapsed)
            match = LATENCY.search(stderr)
            if match:
                latency[version].append([int(value) for value in match.groups()])
            match = WORK.search(stderr)
            if match:
                work[version].append(float(match[1]))
    if len(outputs) != 1:
        raise SuiteError(f'{name}: the versions printed different results')
    if 'tool' in versions and not (work['tool'] and work['aura']):
        raise SuiteError(f'{name}: the tool and Aura must both print work_s')
    record = {
        'latency_us': {version: rows for version, rows in latency.items() if rows},
        'work_s': {version: rows for version, rows in work.items() if rows},
        'binary_bytes': {version: pathlib.Path(command[0]).stat().st_size
                         for version, command in commands.items() if version != 'tool'},
        'peak_bytes': {version: peak_memory(command, args, f'{name} ({version})', scratch)
                       for version, command in commands.items()},
    }
    # Kept apart, so that nothing about Rust can pick it up.
    if 'tool' in samples:
        record['tool_samples_s'] = samples.pop('tool')
    record['samples_s'] = samples
    return record


def measure_feature(name, program, commands, size, repetitions, scratch):
    """A feature test is timed at two sizes, to show time that grows too fast."""
    record = measure(name, program, commands, size, repetitions, scratch)
    if size == 'medium':
        record['small_samples_s'] = measure(name, program, commands, 'small', repetitions,
                                            scratch)['samples_s']
    return record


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


def interval(records, variant, seed=1):
    """A 95% interval of the median ratio, resampling programs and their runs.

    Programs are resampled too, because the claim is about programs that are
    not in the suite.
    """
    rng = random.Random(seed)
    medians = []
    pairs = [(record, rust_samples(record, variant)) for record in records]
    for _ in range(RESAMPLES):
        chosen = rng.choices(pairs, k=len(pairs))
        medians.append(statistics.median(
            statistics.median(rng.choices(record['samples_s']['aura'],
                                          k=len(record['samples_s']['aura'])))
            / statistics.median(rng.choices(rust, k=len(rust)))
            for record, rust in chosen))
    medians.sort()
    return medians[int(RESAMPLES * 0.025)], medians[int(RESAMPLES * 0.975) - 1]


def headline(records):
    """Real programs whose hot code Aura compiled; a shared Rust library says nothing."""
    return [record for record in records
            if record['hot_code'] == 'aura' and record['tier'] != 'feature']


def missing_evidence(bar, public, fresh):
    """Why these reports cannot support any claim yet."""
    problems = []
    for report in (public, fresh):
        kind = report['kind']
        counted = headline(report['programs'].values())
        if len(counted) < bar['minimum_programs'][kind]:
            problems.append(f'{len(counted)} {kind} programs of {bar["minimum_programs"][kind]}')
        if report['size'] != bar['headline_size']:
            problems.append(f'the {kind} report is not at the {bar["headline_size"]} size')
        if report['group'] != 'known':
            problems.append(f'the {kind} report is not of the known real programs')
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
    if public['commit'] != fresh['commit']:
        problems.append('the reports are of different commits')
    if public['compiler_sha256'] != fresh['compiler_sha256']:
        problems.append('the reports are of different compiler builds')
    if fresh['compiler_sha256'] not in fresh['frozen_compilers']:
        problems.append('the compiler is not the one frozen before the draw')
    for field, minimum in bar['minimum_fresh_field'].items():
        count = sum(record['field'] == field for record in headline(fresh['programs'].values()))
        if count < minimum:
            problems.append(f'{count} fresh {field} programs of {minimum}')
    applications = [record for record in headline(public['programs'].values())
                    if record['tier'] == 'application']
    if len(applications) < bar['minimum_applications']:
        problems.append(f'{len(applications)} large applications of {bar["minimum_applications"]}')
    categories = {}
    for report in (public, fresh):
        for record in headline(report['programs'].values()):
            categories[record['category']] = categories.get(record['category'], 0) + 1
    covered = [name for name, count in categories.items()
               if count >= bar['minimum_category_programs']]
    if len(covered) < bar['minimum_categories']:
        problems.append(f'{len(covered)} categories of {bar["minimum_categories"]}')
    return problems


def judge(bar, public, fresh, variant):
    """Apply the bar to one run; return the numbers and the rules it broke."""
    untuned = headline(fresh['programs'].values())
    everything = headline([*public['programs'].values(), *fresh['programs'].values()])
    if not untuned:
        return {'broken': ['there are no fresh programs']}
    median = statistics.median(ratio(record, variant) for record in untuned)
    low, high = interval(untuned, variant)
    by_field = {}
    for record in untuned:
        by_field.setdefault(record['field'], []).append(ratio(record, variant))
    by_field = {field: statistics.median(ratios) for field, ratios in sorted(by_field.items())}
    worst = max(ratio(record, variant) for record in everything)
    by_category = {}
    for record in everything:
        by_category.setdefault(record['category'], []).append(ratio(record, variant))
    won = sum(statistics.median(ratios) < 1 for ratios in by_category.values())
    broken = []
    if median > bar['median_ratio_at_most']:
        broken.append(f'fresh median {median:.3f} is above {bar["median_ratio_at_most"]}')
    if high >= bar['interval_upper_below']:
        broken.append(f'the fresh interval reaches {high:.3f}')
    for field, value in by_field.items():
        if value >= bar['field_median_below']:
            broken.append(f'the fresh {field} median is {value:.3f}')
    if worst > bar['worst_ratio_at_most']:
        broken.append(f'the worst program is {worst:.2f}')
    if won / len(by_category) <= bar['categories_won_above']:
        broken.append(f'Aura wins {won} of {len(by_category)} categories')
    return {'fresh_median': median, 'fresh_interval': [low, high], 'worst': worst,
            'fresh_fields': by_field,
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
            problems.append(f'{name}: a run lacks its public or fresh half')
        if len(complete) < bar['runs_per_platform']:
            problems.append(f'{name}: {len(complete)} of {bar["runs_per_platform"]} runs')
        for day, pair in sorted(complete.items()):
            problems += [f'{name} {day}: {problem}' for problem in
                         missing_evidence(bar, pair['public'], pair['fresh'])]
            for variant in VARIANTS:
                results[variant][f'{name} {day}'] = judge(bar, pair['public'], pair['fresh'],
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
            if 'fresh_median' in details:
                low, high = details['fresh_interval']
                print(f'  {run_name}: fresh median {details["fresh_median"]:.3f} '
                      f'({low:.3f} to {high:.3f}), worst {details["worst"]:.2f}, '
                      f'{details["losses"]} losses')
            for rule in details['broken']:
                print(f'  {run_name}: {rule}')
    for problem in result['missing']:
        print(f'  missing: {problem}')


def print_row(name, record):
    times = {version: statistics.median(samples) * 1000
             for version, samples in record['samples_s'].items()}
    cells = [f'{times[version]:>9.1f}' if version in times else ' ' * 9
             for version in ('aura', 'ordinary', 'expert')]
    cells += [f'{ratio(record, variant):>8.2f}x' if variant in times else ' ' * 9
              for variant in VARIANTS]
    tool = rust_suite_scores.tool_ratio(record)
    if tool is not None:
        cells.append(f'{tool:.2f}x the tool')
    if record.get('small_samples_s'):
        cells.append(f'grows {rust_suite_scores.growth(record):.2f}x')
    print(f'{name:<20} ' + ' '.join(cells), flush=True)


def sample_problems(sample, records):
    """Programs whose ratio to ordinary Rust got much worse than the recorded one."""
    problems = []
    for name, record in records.items():
        before, now = sample['programs'][name], ratio(record, 'ordinary')
        # Without a recorded ratio, times vary too much to judge and only the output counts.
        if before is not None and now > before * sample['fail_above']:
            problems.append(f'{name} takes {now:.2f} times ordinary Rust, was {before:.2f}')
    return problems


def write_report(path, report):
    path.write_text(json.dumps(report, indent=1, sort_keys=True) + '\n')


def shard(value):
    index, _, count = value.partition('/')
    if not (index.isdigit() and count.isdigit() and 1 <= int(index) <= int(count)):
        raise argparse.ArgumentTypeError('a shard is written 1/8 to 8/8')
    return int(index), int(count)


def git(directory, *args):
    return subprocess.run(['git', '-C', str(directory), *args], check=True,
                          capture_output=True, text=True).stdout.strip()


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--suite', type=pathlib.Path, default=SUITE)
    parser.add_argument('--group', choices=('known', 'features', 'all'), default='known')
    parser.add_argument('--device', choices=('cpu', 'gpu'), default='cpu')
    parser.add_argument('--check', action='store_true')
    parser.add_argument('--sample', action='store_true')
    parser.add_argument('--verdict', type=pathlib.Path, nargs='+', metavar='REPORT')
    parser.add_argument('--tool-packages', action='store_true',
                        help='print the packages that the tools need, for pip')
    parser.add_argument('--merge', type=pathlib.Path, nargs='+', metavar='REPORT')
    parser.add_argument('--scores', type=pathlib.Path, metavar='REPORT')
    parser.add_argument('--before', type=pathlib.Path, metavar='REPORT',
                        help='an older report for --scores to compare with')
    parser.add_argument('--aura', type=pathlib.Path, default=ROOT / 'target/release/aura')
    parser.add_argument('--tools-python', type=pathlib.Path,
                        help='a Python with the packages of the tools; without it they are left out')
    parser.add_argument('--size', choices=SIZES[1:], default='medium')
    parser.add_argument('--repetitions', type=int, default=11)
    parser.add_argument('--target-cpu', choices=('x86-64-v2', 'x86-64-v3', 'x86-64-v4'))
    parser.add_argument('--rust-target-dir', type=pathlib.Path)
    parser.add_argument('--shard', type=shard, metavar='I/N')
    parser.add_argument('--report', type=pathlib.Path)
    parser.add_argument('programs', nargs='*')
    args = parser.parse_args()
    if args.verdict:
        result = verdict(json.loads(BAR.read_text()),
                         [json.loads(path.read_text()) for path in args.verdict])
        print_verdict(result)
        sys.exit(any(outcome != 'met' for outcome in result['claims'].values()))
    if args.scores:
        before = json.loads(args.before.read_text()) if args.before else None
        print(rust_suite_scores.markdown(json.loads(args.scores.read_text()), before), end='')
        return
    try:
        suite = load_suite(args.suite)
    except SuiteError as error:
        sys.exit(str(error))
    if args.tool_packages:
        print(*tool_packages(suite['programs']), sep='\n')
        return
    if args.merge:
        if not args.report:
            parser.error('--merge needs --report')
        reports = [json.loads(path.read_text()) for path in args.merge]
        expected = select(suite['programs'], reports[0]['group'], reports[0]['device'])
        try:
            write_report(args.report, rust_suite_scores.merge(reports, expected))
        except ValueError as error:
            sys.exit(str(error))
        return
    sample = json.loads((args.suite / 'sample.json').read_text()) if args.sample else None
    wanted = set(args.programs) | set(sample['programs'] if sample else ())
    unknown = wanted - set(suite['programs'])
    if unknown:
        parser.error(f'unknown programs: {", ".join(sorted(unknown))}')
    # Named programs run whatever their group.
    programs = select(suite['programs'], 'all' if wanted else args.group, args.device)
    if wanted:
        programs = {name: program for name, program in programs.items() if name in wanted}
    if args.shard:
        index, count = args.shard
        programs = dict(list(programs.items())[index - 1::count])
    if not programs:
        parser.error('no program matches')
    aura = args.aura.resolve()
    if not aura.is_file():
        parser.error(f'no Aura compiler at {aura}')
    size = sample['size'] if sample else args.size
    started = datetime.datetime.now(datetime.timezone.utc).isoformat(timespec='seconds')
    # A path, not its target: a virtual environment is found by its own link.
    tools_python = args.tools_python.absolute() if args.tools_python else None
    with tempfile.TemporaryDirectory(prefix='aura-rust-suite-') as directory:
        work = pathlib.Path(directory)
        (work / 'runs').mkdir()
        (work / 'aura').mkdir()
        try:
            commands, problems = build(
                args.suite.resolve(), programs, aura, work / 'aura', args.target_cpu,
                # Cargo cannot tell two suites in one target directory apart.
                (args.rust_target_dir or work / 'rust-target').resolve()
                / args.suite.resolve().name, tools_python)
        except SuiteError as error:
            sys.exit(str(error))
        for problem in problems.values():
            print(problem, flush=True)
        if args.check or sample:
            wrong = check(programs, commands, work / 'runs')
            for problem in wrong.values():
                print(problem, flush=True)
            problems.update(wrong)
        if args.check:
            sys.exit(f'{len(problems)} program(s) failed' if problems else 0)
        print(f'{"program":<20} {"aura ms":>9} {"ordinary":>9} {"expert":>9} '
              f'{"/ordinary":>9} {"/expert":>9}', flush=True)
        records = {}
        for name in commands:
            if name in problems:
                continue
            program = programs[name]
            timer = measure_feature if program['tier'] == 'feature' else measure
            try:
                record = timer(name, program, commands[name], size, args.repetitions,
                               work / 'runs')
            except SuiteError as error:
                problems[name] = str(error)
                print(error, flush=True)
                continue
            records[name] = {**{key: program[key] for key in
                                ('tier', 'category', 'hot_code', 'field')}, **record}
            print_row(name, record)
    report = {
        'schema_version': SCHEMA_VERSION, 'kind': suite['kind'], 'started': started,
        'group': args.group, 'device': args.device,
        'platform': cpu_vendor(), 'machine': platform.platform(), 'cpus': os.cpu_count(),
        'commit': git(ROOT, 'rev-parse', 'HEAD'),
        'dirty': bool(git(ROOT, 'status', '--porcelain')),
        'compiler_sha256': rust_baselines.digest(aura),
        'frozen_compilers': suite.get('frozen_compilers', []), 'target_cpu': args.target_cpu,
        'size': size, 'complete': not wanted and not args.shard,
        'failures': sorted(problems), 'programs': records}
    if args.report:
        write_report(args.report, report)
    slower = sample_problems(sample, records) if sample else []
    for problem in slower:
        print(problem)
    if problems or slower:
        sys.exit(f'{len(problems)} program(s) failed, {len(slower)} got slower')


if __name__ == '__main__':
    main()
