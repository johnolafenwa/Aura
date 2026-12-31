"""The tools and summaries of the proved-tools measurement."""
import importlib.util
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location('proved_tools_bench', Path(__file__).with_name('bench-proved-tools.py'))
bench = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bench)


class ProvedToolsBenchmarkTests(unittest.TestCase):
    def test_every_tool_package_is_measured(self):
        self.assertEqual({path.parent.name for path in bench.TOOLS.glob('*/Aura.toml')}, set(bench.CALLS))

    def test_the_free_slot_arguments_have_one_answer(self):
        arguments, answer = bench.CALLS['free_slot']
        free = [t for t in range(arguments['opens'], arguments['closes'] - arguments['minutes'] + 1)
                if all(t + arguments['minutes'] <= m['start'] or m['end'] <= t for m in arguments['busy'])]
        self.assertEqual(answer, {'ok': free[0]})

    def test_summaries_give_the_median_and_the_range(self):
        self.assertEqual(bench.summarize({'call': [3.0, 1.0, 2.0]}),
                         {'call': {'median_s': 2.0, 'min_s': 1.0, 'max_s': 3.0, 'samples': 3}})


if __name__ == '__main__':
    unittest.main()
