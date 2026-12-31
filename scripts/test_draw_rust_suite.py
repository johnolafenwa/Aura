"""The rule that chooses the fresh programs of the Rust comparison suite."""
import copy
import importlib.util
import json
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location('draw_rust_suite',
                                              Path(__file__).with_name('draw-rust-suite.py'))
draw = importlib.util.module_from_spec(spec)
spec.loader.exec_module(draw)

RULE = json.loads(draw.RULE.read_text())
BEACON = 'ab' * 32


def pool():
    return {category: [f'{category}-{index}' for index in range(50)]
            for category in RULE['categories']}


def finished():
    """A draw that skips the first crate of every category and uses the next three."""
    return {'beacon': BEACON, 'categories': {
        category: [{'crate': names[0], 'skip': 'no_job', 'why': 'only traits'},
                   *({'crate': name, 'program': name} for name in names[1:4])]
        for category, names in draw.order(RULE, pool(), BEACON).items()}}


def programs(result):
    return [step['program'] for steps in result['categories'].values()
            for step in steps if 'program' in step]


class DrawTests(unittest.TestCase):
    def test_the_rule_gives_thirty_programs_enough_for_the_bar(self):
        bar = json.loads((draw.RULE.parent / 'bar.json').read_text())
        count = len(RULE['categories']) * RULE['programs_per_category']
        self.assertGreaterEqual(count, bar['minimum_programs']['fresh'])
        self.assertGreaterEqual(RULE['programs_per_category'], bar['minimum_category_programs'])

    def test_the_order_depends_only_on_the_random_value_and_the_names(self):
        first = draw.order(RULE, pool(), BEACON)
        shuffled = {category: names[::-1] for category, names in pool().items()}
        self.assertEqual(first, draw.order(RULE, shuffled, BEACON))
        self.assertNotEqual(first, draw.order(RULE, pool(), 'cd' * 32))
        with self.assertRaisesRegex(draw.DrawError, 'hexadecimal'):
            draw.order(RULE, pool(), 'my favourite')

    def test_a_draw_that_follows_the_rule_passes(self):
        result = finished()
        draw.check(RULE, pool(), result, programs(result))

    def test_a_steered_draw_is_refused(self):
        category = RULE['categories'][0]

        def edited(change):
            result = copy.deepcopy(finished())
            names = programs(result)
            change(result['categories'][category], result, names)
            with self.assertRaises(draw.DrawError) as caught:
                draw.check(RULE, pool(), result, names)
            return str(caught.exception)

        self.assertIn('drawn order', edited(lambda steps, *_: steps.pop(0)))
        self.assertIn('needs a reason', edited(lambda steps, *_: steps[0].update(skip='too slow')))
        self.assertIn('needs a reason', edited(lambda steps, *_: steps[0].update(why='')))
        self.assertIn('fills the category', edited(lambda steps, *_: steps.pop()))
        self.assertIn('exactly the ones drawn', edited(lambda _, __, names: names.pop()))

    def test_the_snapshot_takes_the_same_number_from_every_category(self):
        def fetch(url):
            return {'crates': [{'id': f'{url}-{index}'} for index in range(50)]}

        self.assertEqual(list(draw.snapshot(RULE, fetch)), RULE['categories'])
        with self.assertRaisesRegex(draw.DrawError, 'not 50'):
            draw.snapshot(RULE, lambda url: {'crates': []})


if __name__ == '__main__':
    unittest.main()
