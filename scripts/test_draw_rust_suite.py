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


def pools():
    return {name: [f'{name}-{index}' for index in range(100)] for name in RULE['pools']}


def finished():
    """A draw that skips the first crate of every pool and uses the next five."""
    return {'beacon': BEACON, 'pools': {
        name: [{'crate': crates[0], 'skip': 'no_job', 'why': 'only traits'},
               *({'crate': crate, 'program': crate} for crate in crates[1:6])]
        for name, crates in draw.order(RULE, pools(), BEACON).items()}}


def programs(result):
    return {step['program']: {'field': RULE['pools'][name]['field']}
            for name, steps in result['pools'].items() for step in steps if 'program' in step}


class DrawTests(unittest.TestCase):
    def test_the_rule_gives_exactly_the_fresh_programs_that_the_bar_needs(self):
        bar = json.loads((draw.RULE.parent / 'bar.json').read_text())
        fields = [details['field'] for details in RULE['pools'].values()]
        each = RULE['programs_per_pool']
        self.assertEqual(len(fields) * each, bar['minimum_programs']['fresh'])
        self.assertEqual({field: fields.count(field) * each for field in set(fields)},
                         bar['minimum_fresh_field'])

    def test_the_order_depends_only_on_the_random_value_and_the_names(self):
        first = draw.order(RULE, pools(), BEACON)
        shuffled = {name: crates[::-1] for name, crates in pools().items()}
        self.assertEqual(first, draw.order(RULE, shuffled, BEACON))
        self.assertNotEqual(first, draw.order(RULE, pools(), 'cd' * 32))
        with self.assertRaisesRegex(draw.DrawError, 'hexadecimal'):
            draw.order(RULE, pools(), 'my favourite')

    def test_a_draw_that_follows_the_rule_passes(self):
        result = finished()
        draw.check(RULE, pools(), result, programs(result))

    def test_a_steered_draw_is_refused(self):
        first = next(iter(RULE['pools']))

        def edited(change):
            result = copy.deepcopy(finished())
            made = programs(result)
            change(result['pools'][first], made)
            with self.assertRaises(draw.DrawError) as caught:
                draw.check(RULE, pools(), result, made)
            return str(caught.exception)

        self.assertIn('drawn order', edited(lambda steps, _: steps.pop(0)))
        self.assertIn('needs a reason', edited(lambda steps, _: steps[0].update(skip='too slow')))
        self.assertIn('needs a reason', edited(lambda steps, _: steps[0].update(why='')))
        self.assertIn('fills the pool', edited(lambda steps, _: steps.pop()))
        self.assertIn('exactly the ones drawn', edited(lambda _, made: made.popitem()))
        self.assertIn('used twice', edited(
            lambda steps, _: steps[2].update(program=steps[1]['program'])))
        self.assertIn('the field must be general', edited(
            lambda steps, made: made[steps[1]['program']].update(field='ml')))

    def test_the_snapshot_takes_the_same_number_from_every_pool(self):
        urls = []

        def fetch(url):
            urls.append(url)
            return {'crates': [{'id': f'{url}-{index}'} for index in range(100)]}

        self.assertEqual(list(draw.snapshot(RULE, fetch)), list(RULE['pools']))
        self.assertTrue(any('?category=encoding&' in url for url in urls))
        self.assertTrue(any('?keyword=tokenizer&' in url for url in urls))
        with self.assertRaisesRegex(draw.DrawError, 'not 100'):
            draw.snapshot(RULE, lambda url: {'crates': []})


if __name__ == '__main__':
    unittest.main()
