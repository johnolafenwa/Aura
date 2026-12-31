"""Manifest, build commands, and result checks for the cross-language programs."""
import importlib.util
import json
from pathlib import Path
import re
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location('cross_language_bench', Path(__file__).with_name('bench-cross-language.py'))
bench = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bench)

RUST_BIN = re.compile(r'\[\[bin\]\]\nname = "(\w+)"\npath = "\.\./cross_language/(\w+)/(\w+)\.rs"\n'
                      r'required-features = \["cross-language"\]\n')


class CrossLanguageBenchmarkTests(unittest.TestCase):
    def test_every_program_directory_is_in_the_manifest_with_three_versions(self):
        programs = bench.load_programs()
        directories = {path.name for path in bench.BENCH_DIR.iterdir() if path.is_dir()}
        self.assertEqual(directories, set(programs))
        for name in programs:
            for suffix in ('au', 'py', 'rs'):
                source = bench.aura_source(name) if suffix == 'au' else bench.BENCH_DIR / name / f'{name}.{suffix}'
                self.assertTrue(source.is_file(), (name, suffix))

    def test_every_program_is_a_rust_bin_behind_the_cross_language_feature(self):
        manifest = (bench.rust_baselines.PROJECT / 'Cargo.toml').read_text()
        bins = RUST_BIN.findall(manifest)
        self.assertEqual({name for name, _, _ in bins}, set(bench.load_programs()))
        for name, directory, file in bins:
            self.assertEqual((directory, file), (name, name))

    def test_expected_lines_name_the_program_and_both_sizes_take_the_same_arguments(self):
        for name, program in bench.load_programs().items():
            self.assertTrue(program['expected'].startswith(name + ' '), name)
            self.assertNotIn('\n', program['expected'])
            self.assertEqual(len(program['check']), len(program['bench']), name)
            self.assertEqual(program['check'].count(bench.WORKDIR), program['bench'].count(bench.WORKDIR))

    def test_the_payments_ledger_is_the_proved_example(self):
        def ledger(path):
            source = path.read_text()
            return source[source.index('class Payment:'):source.index('        return true\n')]

        self.assertEqual(ledger(bench.BENCH_DIR / 'payments_ledger/payments_ledger.au'),
                         ledger(bench.ROOT / 'examples/proofs/payments_ledger.au'))

    def test_measure_keeps_going_past_a_failed_program_only_when_given_a_failure_list(self):
        def measure_program(_programs, name, *_rest):
            if name == 'broken':
                raise bench.BenchmarkError('broken (aura) exited 1:\nboom')
            return {'name': name}

        original = bench.measure_program
        bench.measure_program = measure_program
        try:
            failures = []
            records = bench.measure({}, ['broken', 'fine'], 'check', 1, 'python', {}, {}, None, None,
                                    failures)
            self.assertEqual(records, {'fine': {'name': 'fine'}})
            self.assertEqual(failures, ['broken: broken (aura) exited 1:\nboom'])
            with self.assertRaises(bench.BenchmarkError):
                bench.measure({}, ['broken', 'fine'], 'check', 1, 'python', {}, {}, None, None)
        finally:
            bench.measure_program = original

    def test_binaries_carry_the_host_executable_suffix(self):
        self.assertEqual(bench.EXE, '.exe' if bench.os.name == 'nt' else '')

    def test_workdir_placeholder_is_replaced(self):
        self.assertEqual(bench.expand_args(['10', '{workdir}'], '/tmp/run'), ['10', '/tmp/run'])
        self.assertEqual(bench.expand_args(['10'], '/tmp/run'), ['10'])

    def test_rust_build_is_locked_pinned_and_feature_gated(self):
        command = bench.rust_build_command('/target', 'cross-language', ['nbody', 'lru_cache'])
        self.assertEqual(command[:3], ['cargo', '+1.95.0', 'build'])
        self.assertIn('--locked', command)
        self.assertEqual(command[command.index('--profile') + 1], 'cross-language')
        self.assertEqual(command[command.index('--features') + 1], 'cross-language')
        self.assertEqual(command[-4:], ['--bin', 'nbody', '--bin', 'lru_cache'])

    def test_summary_requires_matching_output_and_reports_ratios(self):
        record = {'stdout': {'python': 'x 1\n', 'rust': 'x 1\n', 'aura': 'x 1\n'},
                  'samples_s': {'python': [0.2, 0.1, 0.3], 'rust': [0.01], 'aura': [0.4]}}
        row = bench.summarize_record('x', record)
        self.assertAlmostEqual(row['python_ms'], 200.0)
        self.assertAlmostEqual(row['aura_vs_python'], 2.0)
        self.assertAlmostEqual(row['aura_vs_rust'], 40.0)
        self.assertNotIn('aura_instructions', row)
        record['stdout']['aura'] = 'x 2\n'
        with self.assertRaisesRegex(bench.BenchmarkError, 'aura printed'):
            bench.summarize_record('x', record)

    def test_profile_comparison_rotates_and_checks_every_output(self):
        spec = {'check': ['10'], 'bench': ['20'], 'expected': 'ok'}
        runs = {'rust_checked': 'checked', 'rust_release': 'release', 'aura': 'aura'}
        order = []

        def timed(command, args, label, scratch):
            order.append((command[0], args))
            return ('ok' if args == ['10'] else 'ok20') + '\n', '', 0.25

        with patch.object(bench, 'run_once', side_effect=timed):
            record = bench.measure_profiles('p', spec, runs, 'bench', 3, None)
        self.assertEqual(len(order), 12)
        self.assertEqual([cmd for cmd, args in order if args == ['20']],
                         ['checked', 'release', 'aura',
                          'release', 'aura', 'checked',
                          'aura', 'checked', 'release'])
        self.assertEqual(record['samples_s']['aura'], [0.25] * 3)
        self.assertEqual(record['stdout'], 'ok20')
        for bad in [0, 3, 6, 11]:
            results = [('ok' if i < 3 else 'ok20', '', 0.25) for i in range(12)]
            results[bad] = ('wrong', '', 0.25)
            with patch.object(bench, 'run_once', side_effect=results), self.assertRaises(bench.BenchmarkError):
                bench.measure_profiles('p', spec, runs, 'bench', 3, None)

    def test_compare_rust_cli_builds_both_profiles_and_never_summarizes_missing_rows(self):
        profiles = []

        def build(target, profile, names):
            profiles.append(profile)
            return {name: profile for name in names}

        def once(command, args, label, scratch):
            if label.startswith('nbody'):
                raise bench.BenchmarkError('no output')
            return bench.load_programs()['image_filters']['expected'], '', 0.2

        with tempfile.TemporaryDirectory() as scratch:
            output = Path(scratch) / 'raw.json'
            args = ['bench', '--aura', 'aura', '--compare-rust', '--raw-json', str(output),
                    '--repetitions', '3', '--keep-going', 'nbody', 'image_filters']
            with patch.object(bench.sys, 'argv', args), patch.object(bench, 'build_rust', build), \
                    patch.object(bench, 'build_aura', return_value={'image_filters': 'x', 'nbody': 'y'}), \
                    patch.object(bench, 'run_once', once), \
                    patch.object(bench.subprocess, 'check_output', return_value=''), \
                    self.assertRaisesRegex(SystemExit, '1 program'):
                bench.main()
            report = json.loads(output.read_text())
            self.assertEqual(profiles, ['cross-language', 'release'])
            self.assertEqual(report['schema_version'], 2)
            self.assertEqual(report['totals'], {})
            self.assertEqual(report['failures'], ['nbody: no output'])
            self.assertEqual(list(report['summary']), ['image_filters'])

    def test_profile_ratios_use_program_medians_and_count_strict_wins(self):
        records = {'p': {'samples_s': {'rust_checked': [2, 1, 3], 'rust_release': [1, 4, 1],
                                       'aura': [1, 1, 9]}},
                   'q': {'samples_s': {'rust_checked': [1], 'rust_release': [3], 'aura': [2]}}}
        rows = {name: bench.profile_row(row) for name, row in records.items()}
        self.assertEqual(rows['p']['aura_ms'], 1000)
        self.assertEqual(rows['p']['aura_vs_rust_checked'], 0.5)
        self.assertEqual(rows['p']['aura_vs_rust_release'], 1)
        summary = bench.profile_totals(rows)
        self.assertEqual(summary['rust_checked'], {'median': 1.25, 'wins': 1,
                                                   'slowest': 'q', 'maximum': 2})
        self.assertEqual(summary['rust_release']['wins'], 1)
        self.assertAlmostEqual(summary['rust_release']['median'], (1 + 2 / 3) / 2)

    def test_callgrind_totals_are_parsed_and_shown_as_a_ratio(self):
        stderr = '==12== Events    : Ir\n==12== Collected : 123456\n==12==\n==12== I   refs:      123,456\n'
        self.assertEqual(bench.callgrind_instructions(stderr), 123456)
        with self.assertRaises(bench.BenchmarkError):
            bench.callgrind_instructions('')
        record = {'stdout': {'python': 'x\n', 'rust': 'x\n', 'aura': 'x\n'},
                  'samples_s': {'python': [0.1], 'rust': [0.01], 'aura': [0.05]},
                  'instructions': {'rust': 2_000_000, 'aura': 20_000_000}}
        row = bench.summarize_record('x', record)
        self.assertAlmostEqual(row['aura_vs_rust_instructions'], 10.0)
        self.assertIn('(10.0x)', bench.format_row('x', row))


if __name__ == '__main__':
    unittest.main()
