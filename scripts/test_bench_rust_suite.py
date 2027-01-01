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


scores = bench.rust_suite_scores


def record(ratio=0.8, category='text', tier='coverage', hot_code='aura', scale=1.0,
           field='general'):
    return {'tier': tier, 'category': category, 'hot_code': hot_code, 'field': field,
            'peak_bytes': {'aura': 2, 'ordinary': 1}, 'latency_us': {}, 'work_s': {},
            'samples_s': {'aura': [ratio * scale] * 11, 'ordinary': [scale] * 11,
                          'expert': [scale] * 11}}


def report(kind, count, day='2027-01-01', platform='intel', **options):
    programs = {}
    for index in range(count):
        tier = 'application' if index < 20 else 'coverage'
        programs[f'p{index}'] = record(category=f'c{index % 8}', tier=tier,
                                       field=('general', 'ml')[index % 2], **options)
    return {'kind': kind, 'group': 'known', 'device': 'cpu', 'schema_version': 2,
            'machine': platform, 'platform': platform, 'started': f'{day}T00:00:00', 'commit': 'a',
            'compiler_sha256': platform, 'frozen_compilers': BAR['platforms'],
            'target_cpu': None, 'dirty': False, 'complete': True,
            'size': 'medium', 'failures': [], 'programs': programs}


def full_set(**options):
    return [report(kind, count, day, platform, **options)
            for platform in BAR['platforms'] for day in ('2027-01-01', '2027-01-02')
            for kind, count in (('public', 180), ('fresh', 100))]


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
            for details in program.get('rust', {}).values():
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
                (lambda reports: reports[0]['programs'].pop('p179'), '179 public programs'),
                (lambda reports: reports[0].update(group='all'), 'not of the known'),
                (lambda reports: reports[1]['programs']['p1'].update(field='general'),
                 '49 fresh ml programs'),
                (lambda reports: reports[0]['programs'].update(p99=record(scale=0.01)),
                 'too briefly')):
            result = edited(change)
            self.assertEqual(set(result['claims'].values()), {'not enough evidence'}, text)
            self.assertTrue(any(text in problem for problem in result['missing']),
                            (text, result['missing']))

    def test_programs_that_mostly_run_a_rust_library_do_not_count(self):
        reports = full_set()
        reports[0]['programs']['p99'] = record(ratio=0.1, hot_code='rust_library')
        self.assertTrue(any('179 public programs' in problem
                            for problem in bench.verdict(BAR, reports)['missing']))

    def test_the_interval_widens_when_programs_disagree(self):
        low, high = bench.interval([record(0.5), record(0.8), record(1.4)], 'ordinary')
        self.assertLess(low, 0.8)
        self.assertGreater(high, 0.8)
        low, high = bench.interval([record(0.8)] * 5, 'ordinary')
        self.assertAlmostEqual(low, 0.8)
        self.assertAlmostEqual(high, 0.8)

    def test_measure_rotates_versions_and_refuses_different_output(self):
        program = {'tier': 'coverage', 'threads': 'all', 'sizes': {'medium': ['7']}}
        with tempfile.TemporaryDirectory() as directory:
            scratch = Path(directory)
            commands = {}
            for version in ('aura', 'ordinary', 'expert', 'tool'):
                script = scratch / version
                script.write_text(
                    '#!/bin/sh\necho "x $1"\necho "latency_us p50=1 p99=2 max=3" >&2\n'
                    'echo "work_s 0.5" >&2\n')
                script.chmod(0o755)
                commands[version] = [str(script)]
            measured = bench.measure('x', program, commands, 'medium', 2, scratch)
            self.assertEqual(set(measured['samples_s']), {'aura', 'ordinary', 'expert'})
            self.assertEqual(scores.tool_ratio(measured), 1.0)
            self.assertEqual({len(times) for times in measured['samples_s'].values()}, {2})
            self.assertEqual(measured['latency_us']['aura'], [[1, 2, 3], [1, 2, 3]])
            (scratch / 'tool').write_text('#!/bin/sh\necho "x 7"\n')
            with self.assertRaisesRegex(bench.SuiteError, 'must both print work_s'):
                bench.measure('x', program, commands, 'medium', 1, scratch)
            (scratch / 'expert').write_text('#!/bin/sh\necho "x 8"\n')
            with self.assertRaisesRegex(bench.SuiteError, 'different results'):
                bench.measure('x', program, commands, 'medium', 1, scratch)

    def test_a_wrong_or_endless_program_does_not_stop_the_others(self):
        sizes = {'check': []}
        programs = {name: {'tier': 'feature', 'expected': name, 'sizes': sizes}
                    for name in ('right', 'wrong', 'endless')}
        commands = {'right': {'aura': ['echo', 'right']}, 'wrong': {'aura': ['echo', 'x']},
                    'endless': {'aura': ['sleep', '5']}}
        limit, bench.FEATURE_TIMEOUT_S = bench.FEATURE_TIMEOUT_S, 0.2
        try:
            with tempfile.TemporaryDirectory() as directory:
                problems = bench.check(programs, commands, directory)
        finally:
            bench.FEATURE_TIMEOUT_S = limit
        self.assertEqual(set(problems), {'wrong', 'endless'})
        self.assertIn('did not finish', problems['endless'])

    def test_parts_join_the_suite_and_repeated_names_are_refused(self):
        with tempfile.TemporaryDirectory() as name:
            directory = Path(name)
            (directory / 'parts').mkdir()
            (directory / 'features').mkdir()
            (directory / 'features/t.au').write_text('')
            test = {'tier': 'feature', 'category': 'dict', 'features': ['dict', 'tuple'],
                    'threads': 'one', 'hot_code': 'aura', 'expected': 't x=1',
                    'sizes': {size: [] for size in bench.SIZES},
                    'rust': {'ordinary': {'bin': 'features', 'source': 's', 'licence': 'MIT'}}}
            suite = {'kind': 'public', 'programs': {}}
            (directory / 'suite.json').write_text(json.dumps(suite))
            (directory / 'parts/a.json').write_text(json.dumps({'programs': {'t': test}}))
            programs = bench.load_suite(directory)['programs']
            self.assertEqual(list(bench.select(programs, 'features', 'cpu')), ['t'])
            self.assertEqual(bench.select(programs, 'known', 'cpu'), {})
            (directory / 'parts/b.json').write_text(json.dumps({'programs': {'t': test}}))
            with self.assertRaisesRegex(bench.SuiteError, 'b.json repeats t'):
                bench.load_suite(directory)
            single = {**test, 'features': ['dict']}
            self.assertIn('at least two', bench.program_problem(directory, 't', single))
            gpu = {**test, 'tier': 'coverage', 'device': 'gpu'}
            del gpu['rust'], gpu['features']
            self.assertIn('compared with a tool', bench.program_problem(directory, 't', gpu))
            gpu['tool'] = {'script': 'tool.py', 'packages': ['torch'], 'source': 's',
                           'licence': 'BSD'}
            self.assertIn('exact version', bench.program_problem(directory, 't', gpu))
            gpu['tool']['packages'] = []
            self.assertNotIn('package', bench.program_problem(directory, 't', gpu) or '')

    def test_tool_packages_are_listed_once(self):
        tool = {'packages': ['torch==2.0.0', 'numpy==1.0.0']}
        self.assertEqual(bench.tool_packages({'a': {'tool': tool}, 'b': {'tool': tool}, 'c': {}}),
                         ['numpy==1.0.0', 'torch==2.0.0'])

    def test_feature_tests_never_count_towards_the_claim(self):
        reports = full_set()
        for item in reports:
            item['programs']['slow'] = record(ratio=100, tier='feature')
        self.assertEqual(bench.verdict(BAR, reports)['claims'],
                         {'ordinary': 'met', 'expert': 'met'})

    def test_one_field_cannot_carry_the_other(self):
        reports = full_set()
        for item in reports:
            for program in item['programs'].values():
                aura = 0.5 if program['field'] == 'general' else 1.05
                program['samples_s']['aura'] = [aura] * 11
        result = bench.verdict(BAR, reports)
        self.assertIn('the fresh ml median is 1.050',
                      result['runs']['ordinary']['amd 2027-01-01']['broken'])

    def test_scores_show_each_area_and_the_slowest_tenth(self):
        programs = {f'p{index}': record(ratio=index + 1, field='ml' if index < 5 else 'general')
                    for index in range(20)}
        programs['p0']['latency_us'] = {'aura': [[1, 6, 9]], 'ordinary': [[1, 2, 3]]}
        rows = scores.scores(programs)
        self.assertEqual(rows['ml']['ordinary'], 3)
        self.assertEqual(rows['ml: text']['p99'], 3)
        self.assertEqual(rows['all']['slowest_tenth'], 19)
        self.assertEqual(rows['all']['memory'], 2)
        self.assertEqual(scores.slowest_tenth(programs), ['p19', 'p18'])
        self.assertIsNone(rows['general']['tool'])
        programs['p1']['small_samples_s'] = {'aura': [0.2], 'ordinary': [0.25]}
        text = scores.markdown({'programs': programs, 'failures': ['x']})
        self.assertIn('grows faster than Rust\'s: `p1` 2.5x', text)
        self.assertIn('Failed: `x`', text)

    def test_the_parts_of_a_split_run_become_one_report(self):
        whole = report('public', 4)
        parts = [{**whole, 'complete': False,
                  'programs': {name: whole['programs'][name] for name in names}}
                 for names in (('p0', 'p1'), ('p2', 'p3'))]
        names = list(whole['programs'])
        self.assertEqual(scores.merge(parts, names), whole)
        self.assertFalse(scores.merge(parts, [*names, 'p4'])['complete'])
        self.assertEqual(scores.merge([parts[0], {**parts[1], 'platform': 'amd'}],
                                      names)['platform'], 'mixed')
        with self.assertRaisesRegex(ValueError, 'measured twice'):
            scores.merge([parts[0], parts[0]], names)
        with self.assertRaisesRegex(ValueError, 'differ in commit'):
            scores.merge([parts[0], {**parts[1], 'commit': 'b'}], names)

    def test_the_sample_fails_only_on_a_large_slowdown(self):
        sample = {'fail_above': 1.5, 'programs': {'a': 2.0, 'b': 2.0, 'c': None}}
        problems = bench.sample_problems(sample, {'a': record(2.9), 'b': record(3.1),
                                                  'c': record(9.0)})
        self.assertEqual(len(problems), 1)
        self.assertIn('b takes 3.10', problems[0])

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
