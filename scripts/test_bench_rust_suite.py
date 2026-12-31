"""The suite manifest, the measurements and the pass bar of the Rust comparison suite."""
import copy
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

spec = importlib.util.spec_from_file_location('rust_suite_bench',
                                              Path(__file__).with_name('bench-rust-suite.py'))
bench = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bench)

BAR = json.loads(bench.BAR.read_text())


def record(ratio=0.8, category='text', tier='coverage', hot_code='aura', scale=1.0):
    return {'tier': tier, 'category': category, 'hot_code': hot_code,
            'samples_s': {'aura': [ratio * scale] * 11, 'ordinary': [scale] * 11,
                          'expert': [scale] * 11}}


def report(kind, count, day='2027-01-01', platform='intel', **options):
    programs = {}
    for index in range(count):
        tier = 'application' if index < 10 else 'coverage'
        programs[f'p{index}'] = record(category=f'c{index % 8}', tier=tier, **options)
    return {'kind': kind, 'platform': platform, 'started': f'{day}T00:00:00', 'commit': 'a',
            'compiler_sha256': platform, 'frozen_compilers': BAR['platforms'], 'target_cpu': None, 'dirty': False, 'complete': True,
            'size': 'medium', 'failures': [], 'programs': programs}


def full_set(**options):
    return [report(kind, count, day, platform, **options)
            for platform in BAR['platforms'] for day in ('2027-01-01', '2027-01-02')
            for kind, count in (('public', 100), ('fresh', 30))]


class RustSuiteTests(unittest.TestCase):
    def setUp(self):
        self.resamples, bench.RESAMPLES = bench.RESAMPLES, 40

    def tearDown(self):
        bench.RESAMPLES = self.resamples

    def test_the_public_manifest_is_valid_and_its_bins_exist(self):
        suite = bench.load_suite(bench.SUITE)
        self.assertEqual(suite['kind'], 'public')
        cargo = (bench.SUITE / 'rust/Cargo.toml').read_text()
        for name, program in suite['programs'].items():
            self.assertTrue(program['expected'].startswith(name + ' '), name)
            for details in program['rust'].values():
                self.assertIn(f'name = "{details["bin"]}"', cargo)

    def test_a_program_needs_a_source_and_a_licence_for_both_rust_versions(self):
        suite = json.loads((bench.SUITE / 'suite.json').read_text())
        name, program = next(iter(suite['programs'].items()))
        self.assertIsNone(bench.program_problem(bench.SUITE, name, program))
        broken = copy.deepcopy(program)
        broken['rust']['expert']['licence'] = ''
        self.assertIn('licence', bench.program_problem(bench.SUITE, name, broken))
        del broken['rust']['expert']
        self.assertIn('rust must have', bench.program_problem(bench.SUITE, name, broken))

    def test_a_full_set_of_fast_reports_meets_the_bar(self):
        result = bench.verdict(BAR, full_set())
        self.assertEqual(result['missing'], [])
        self.assertEqual(result['claims'], {'ordinary': 'met', 'expert': 'met'})

    def test_each_rule_of_the_bar_can_fail_the_claim(self):
        slow = full_set(ratio=0.95)
        self.assertEqual(bench.verdict(BAR, slow)['claims']['ordinary'], 'not met')
        outlier = full_set()
        outlier[0]['programs']['p50']['samples_s']['aura'] = [1.6] * 11
        broken = bench.verdict(BAR, outlier)
        self.assertEqual(broken['claims']['ordinary'], 'not met')
        self.assertEqual(broken['runs']['ordinary']['amd 2027-01-01']['broken'],
                         ['the worst program is 1.60'])
        one_sided = full_set()
        for item in one_sided:
            for program in item['programs'].values():
                if program['category'] in ('c0', 'c1', 'c2', 'c3'):
                    program['samples_s']['aura'] = [1.1] * 11
        rules = bench.verdict(BAR, one_sided)['runs']['ordinary']['amd 2027-01-01']['broken']
        self.assertIn('Aura wins 4 of 8 categories', rules)

    def test_the_two_claims_are_judged_apart(self):
        reports = full_set()
        for item in reports:
            for program in item['programs'].values():
                program['samples_s']['expert'] = [0.7] * 11
        self.assertEqual(bench.verdict(BAR, reports)['claims'],
                         {'ordinary': 'met', 'expert': 'not met'})

    def test_expert_rust_is_the_faster_of_the_two_versions(self):
        program = record(0.8)
        program['samples_s']['ordinary'] = [0.5] * 11
        self.assertAlmostEqual(bench.ratio(program, 'expert'), 1.6)
        self.assertAlmostEqual(bench.interval([program], 'expert')[0], 1.6)
        program['samples_s'].update(ordinary=[2.0] * 11)
        self.assertAlmostEqual(bench.ratio(program, 'expert'), 0.8)

    def test_public_wins_cannot_make_up_for_fresh_losses(self):
        reports = full_set()
        for item in reports:
            if item['kind'] == 'fresh':
                for program in item['programs'].values():
                    program['samples_s']['aura'] = [1.05] * 11
        self.assertEqual(bench.verdict(BAR, reports)['claims']['ordinary'], 'not met')

    def test_missing_evidence_never_meets_the_bar(self):
        def edited(change):
            reports = full_set()
            change(reports)
            return bench.verdict(BAR, reports)

        for change, text in (
                (lambda reports: reports.pop(), 'lacks its public or fresh half'),
                (lambda reports: reports.__delitem__(slice(0, 2)), '1 of 2 runs'),
                (lambda reports: reports[0].update(dirty=True), 'uncommitted'),
                (lambda reports: reports[0].update(complete=False), 'only some programs'),
                (lambda reports: reports[0].update(failures=['x']), '1 public programs failed'),
                (lambda reports: reports[0].update(size='small'), 'not at the medium size'),
                (lambda reports: reports[0].update(commit='b'), 'different commits'),
                (lambda reports: reports[0].update(compiler_sha256='b'), 'compiler builds'),
                (lambda reports: reports[1].update(frozen_compilers=['b']), 'frozen before'),
                (lambda reports: reports[0]['programs'].pop('p99'), '99 public programs'),
                (lambda reports: reports[0]['programs'].update(p99=record(scale=0.01)),
                 'too briefly')):
            result = edited(change)
            self.assertEqual(set(result['claims'].values()), {'not enough evidence'}, text)
            self.assertTrue(any(text in problem for problem in result['missing']),
                            (text, result['missing']))

    def test_programs_that_mostly_run_a_rust_library_do_not_count(self):
        reports = full_set()
        reports[0]['programs']['p99'] = record(ratio=0.1, hot_code='rust_library')
        self.assertTrue(any('99 public programs' in problem
                            for problem in bench.verdict(BAR, reports)['missing']))

    def test_the_interval_widens_when_programs_disagree(self):
        low, high = bench.interval([record(0.5), record(0.8), record(1.4)], 'ordinary')
        self.assertLess(low, 0.8)
        self.assertGreater(high, 0.8)
        low, high = bench.interval([record(0.8)] * 5, 'ordinary')
        self.assertAlmostEqual(low, 0.8)
        self.assertAlmostEqual(high, 0.8)

    def test_measure_rotates_versions_and_refuses_different_output(self):
        program = {'threads': 'all', 'sizes': {'medium': ['7']}}
        with tempfile.TemporaryDirectory() as directory:
            scratch = Path(directory)
            binaries = {}
            for version in ('aura', 'ordinary', 'expert'):
                binaries[version] = scratch / version
                binaries[version].write_text(
                    '#!/bin/sh\necho "x $1"\necho "latency_us p50=1 p99=2 max=3" >&2\n')
                binaries[version].chmod(0o755)
            measured = bench.measure('x', program, binaries, 'medium', 2, scratch)
            self.assertEqual({len(times) for times in measured['samples_s'].values()}, {2})
            self.assertEqual(measured['latency_us']['aura'], [[1, 2, 3], [1, 2, 3]])
            binaries['expert'].write_text('#!/bin/sh\necho "x 8"\n')
            with self.assertRaisesRegex(bench.SuiteError, 'different results'):
                bench.measure('x', program, binaries, 'medium', 1, scratch)

    def test_inherited_rust_flags_are_dropped(self):
        original = dict(bench.os.environ)
        bench.os.environ.update(RUSTFLAGS='-C opt-level=0', CARGO_PROFILE_RELEASE_LTO='off')
        try:
            self.assertNotIn('RUSTFLAGS', bench.rust_environment(None))
            environment = bench.rust_environment('x86-64-v3')
            self.assertEqual(environment['RUSTFLAGS'], '-C target-cpu=x86-64-v3')
            self.assertNotIn('CARGO_PROFILE_RELEASE_LTO', environment)
        finally:
            bench.os.environ.clear()
            bench.os.environ.update(original)


if __name__ == '__main__':
    unittest.main()
