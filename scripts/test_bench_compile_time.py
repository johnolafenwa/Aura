"""Subjects, source edits, and summaries for the compile-time measurement."""
import importlib.util
from pathlib import Path
import tempfile
import unittest

spec = importlib.util.spec_from_file_location('compile_time_bench', Path(__file__).with_name('bench-compile-time.py'))
bench = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bench)


class CompileTimeBenchmarkTests(unittest.TestCase):
    def test_every_subject_has_its_entry_file(self):
        for name, (source, entry) in bench.SUBJECTS.items():
            path = bench.ROOT / source
            self.assertTrue((path / entry if path.is_dir() else path).is_file(), name)
            if not path.is_dir():
                self.assertEqual(path.name, entry)

    def test_subjects_include_the_size_gate_programs(self):
        self.assertEqual(bench.SUBJECTS['hello_world'][0], 'examples/basics/hello_world.au')
        self.assertEqual(bench.SUBJECTS['reference_agent'], ('examples/agents/tool_runner', 'src/main.au'))

    def test_marked_programs_of_the_suite_are_subjects(self):
        subjects = bench.load_subjects()
        self.assertLessEqual({*bench.SUBJECTS, 'sql_engine'}, set(subjects))
        for name, subject in subjects.items():
            path = bench.ROOT / subject['source']
            self.assertTrue((path / subject['entry'] if path.is_dir() else path).is_file(), name)
        programs = {'one': {'check': ['1'], 'expected': 'one x', 'build_times': True},
                    'two': {'check': ['1'], 'expected': 'two x'}}
        added = bench.load_subjects(programs)
        self.assertEqual(added['one'], {'source': 'benchmarks/cross_language/one/one.au',
                                        'entry': 'one.au', 'args': ['1'], 'expected': 'one x'})
        self.assertNotIn('two', added)

    def test_a_program_that_is_a_package_is_copied_with_its_dependencies(self):
        subject = bench.load_subjects()['gunzip']
        self.assertEqual((subject['source'], subject['entry']), ('benchmarks/cross_language/gunzip', 'src/main.au'))
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            copy = bench.copy_package(bench.ROOT / subject['source'], root)
            self.assertTrue((copy / 'src/main.au').is_file())
            self.assertTrue((root / 'examples/packages/inflate/src/gunzip.au').is_file())

    def test_every_marked_program_has_a_main_to_edit(self):
        for name, subject in bench.load_subjects().items():
            if subject['expected'] is not None:
                path = bench.ROOT / subject['source']
                source = (path / subject['entry'] if path.is_dir() else path).read_text()
                self.assertIn('build time edit 1")\n', bench.edit_source(source, 1), name)
                self.assertFalse(bench.edit_source(source, 1).endswith('build time edit 1")\n'), name)

    def test_each_edit_prints_first_in_main(self):
        source = 'def main() -> int32:\n    return 0\n'
        self.assertEqual(bench.edit_source(source, 1),
                         'def main() -> int32:\n    print("build time edit 1")\n    return 0\n')
        self.assertNotEqual(bench.edit_source(source, 1), bench.edit_source(source, 2))
        self.assertEqual(bench.edit_source('print("hi")\n', 3),
                         'print("hi")\nprint("build time edit 3")\n')

    def test_the_unit_count_is_read_from_the_build_line(self):
        self.assertEqual(bench.compiled_units('aura: built `a` with direct backend '
                                              '(dev, compiled 2 of 17 units)\n'), (2, 17))
        with self.assertRaises(ValueError):
            bench.compiled_units('aura: built `a` with direct backend\n')

    def test_check_reports_wrong_output_extra_units_and_slow_rebuilds(self):
        row = {'wrong_output': [], 'dev_edit_units': (3, 40),
               'modes': {'dev_edit': {'median_s': 0.4}}}
        self.assertEqual(bench.problems('demo', row), [])
        row = {'wrong_output': ['after an edit, the dev build printed []'],
               'dev_edit_units': (40, 40), 'modes': {'dev_edit': {'median_s': 9.0}}}
        found = bench.problems('demo', row)
        self.assertEqual(len(found), 3)
        self.assertTrue(all(problem.startswith('demo: ') for problem in found))

    def test_link_wrapper_calls_the_real_compiler_and_logs_its_time(self):
        wrapper = bench.link_wrapper('/usr/bin/python3', '/usr/bin/cc', Path('/tmp/link.log'))
        self.assertTrue(wrapper.startswith('#!/usr/bin/python3\n'))
        self.assertIn("subprocess.call(['/usr/bin/cc', *sys.argv[1:]])", wrapper)
        self.assertIn("open('/tmp/link.log', 'a')", wrapper)
        compile(wrapper, 'link-wrapper', 'exec')

    def test_commands_build_with_the_direct_backend_and_check_the_front_end(self):
        entry = Path('/w/main.au')
        self.assertEqual(bench.command(Path('/p/aura'), 'build', entry, Path('/w/out')),
                         ['/p/aura', 'build', '--backend', 'direct', '-o', '/w/out', '/w/main.au'])
        self.assertEqual(bench.command(Path('/p/aura'), 'dev', entry, Path('/w/out')),
                         ['/p/aura', 'build', '--dev', '-o', '/w/out', '/w/main.au'])
        self.assertEqual(bench.command(Path('/p/aura'), 'check', entry, None),
                         ['/p/aura', 'check', '/w/main.au'])

    def test_summary_reports_median_and_spread_per_mode(self):
        summary = bench.summarize({'cold': [3.0, 1.0, 2.0], 'warm': [0.5]})
        self.assertEqual(summary['cold'], {'median_s': 2.0, 'min_s': 1.0, 'max_s': 3.0, 'samples': 3})
        self.assertEqual(summary['warm']['median_s'], 0.5)


if __name__ == '__main__':
    unittest.main()
