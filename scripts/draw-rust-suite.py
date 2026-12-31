#!/usr/bin/env python3
"""Choose the fresh programs of the Rust comparison suite by the published rule.

snapshot  writes the pool: the most downloaded crates of each category. It is
          committed together with the freeze, before the random value exists.
order     prints the order in which each category's crates are considered,
          from the pool and the public random value.
check     verifies a finished draw against the rule.

benchmarks/rust_suite/draw-rule.json holds the rule.
"""
from __future__ import annotations
import argparse
import hashlib
import json
import pathlib
import re
import sys
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parent.parent
RULE = ROOT / 'benchmarks/rust_suite/draw-rule.json'
API = 'https://crates.io/api/v1/crates?category={}&sort=recent-downloads&per_page={}'


class DrawError(RuntimeError):
    pass


def snapshot(rule, fetch=None):
    """The pool: {category: [crate, ...]}, most recent downloads first."""
    def download(url):
        request = urllib.request.Request(url, headers={'User-Agent': 'rust-suite-draw'})
        with urllib.request.urlopen(request, timeout=60) as response:
            return json.load(response)

    size = rule['pool_size_per_category']
    pool = {}
    for category in rule['categories']:
        names = [crate['id'] for crate in (fetch or download)(API.format(category, size))['crates']]
        if len(names) != size:
            raise DrawError(f'{category} has {len(names)} crates, not {size}')
        pool[category] = names
    return pool


def order(rule, pool, beacon):
    """Each category's crates, sorted by the hash of the random value and the name."""
    if not re.fullmatch('[0-9a-f]{64}', beacon):
        raise DrawError('the random value must be 64 lowercase hexadecimal digits')
    if list(pool) != rule['categories']:
        raise DrawError('the pool must hold the rule\'s categories in the rule\'s order')
    for category, names in pool.items():
        if len(set(names)) != rule['pool_size_per_category'] or len(set(names)) != len(names):
            raise DrawError(f'the pool of {category} is not {rule["pool_size_per_category"]} crates')
    return {category: sorted(names, key=lambda name: hashlib.sha256(
        f'{beacon}/{category}/{name}'.encode()).hexdigest()) for category, names in pool.items()}


def check(rule, pool, draw, programs):
    """Raise unless the draw took each category's crates in order and skipped by the rule.

    `draw` is {"beacon": hex, "categories": {category: [{"crate", "program"} or
    {"crate", "skip", "why"}, ...]}}.
    """
    expected = order(rule, pool, draw['beacon'])
    if list(draw['categories']) != rule['categories']:
        raise DrawError('the draw must hold every category of the rule')
    used, crates = [], set()
    for category, steps in draw['categories'].items():
        names = [step['crate'] for step in steps]
        if names != expected[category][:len(names)]:
            raise DrawError(f'{category}: crates were not taken in the drawn order')
        taken = [step for step in steps if 'program' in step]
        if len(taken) != rule['programs_per_category'] or 'program' not in steps[-1]:
            raise DrawError(f'{category}: the draw stops at the program that fills the category')
        for step in steps:
            if 'program' in step:
                if step['crate'] in crates:
                    raise DrawError(f'{step["crate"]} was drawn twice')
                crates.add(step['crate'])
                used.append(step['program'])
            elif step.get('skip') not in rule['skip_reasons'] or not step.get('why'):
                raise DrawError(f'{step["crate"]}: a skip needs a reason from the rule and a why')
    if len(set(used)) != len(used) or set(used) != set(programs):
        raise DrawError('the programs must be exactly the ones drawn')


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest='command', required=True)
    commands.add_parser('snapshot').add_argument('output', type=pathlib.Path)
    ordering = commands.add_parser('order')
    ordering.add_argument('pool', type=pathlib.Path)
    ordering.add_argument('beacon')
    commands.add_parser('check').add_argument('suite', type=pathlib.Path)
    args = parser.parse_args()
    rule = json.loads(RULE.read_text())
    try:
        if args.command == 'snapshot':
            args.output.write_text(json.dumps(snapshot(rule), indent=1) + '\n')
        elif args.command == 'order':
            for category, names in order(rule, json.loads(args.pool.read_text()),
                                         args.beacon).items():
                print(f'{category}: {" ".join(names)}')
        else:
            pool, draw, suite = (json.loads((args.suite / name).read_text())
                                 for name in ('pool.json', 'draw.json', 'suite.json'))
            check(rule, pool, draw, suite['programs'])
            print('the draw follows the rule')
    except DrawError as error:
        sys.exit(str(error))


if __name__ == '__main__':
    main()
