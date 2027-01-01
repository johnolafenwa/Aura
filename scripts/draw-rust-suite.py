#!/usr/bin/env python3
"""Choose the fresh programs of the Rust comparison suite by the published rule.

snapshot  writes the pools: the most downloaded crates of each category or keyword. It is
          committed together with the freeze, before the random value exists.
order     prints the order in which each pool's crates are considered, from the
          pools and the public random value.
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
API = 'https://crates.io/api/v1/crates?{}={}&sort=recent-downloads&per_page={}'


class DrawError(RuntimeError):
    pass


def snapshot(rule, fetch=None):
    """The pools: {name: [crate, ...]}, most recent downloads first."""
    def download(url):
        request = urllib.request.Request(url, headers={'User-Agent': 'rust-suite-draw'})
        with urllib.request.urlopen(request, timeout=60) as response:
            return json.load(response)

    size = rule['pool_size']
    pools = {}
    for name, details in rule['pools'].items():
        url = API.format(details['query'], name, size)
        crates = [crate['id'] for crate in (fetch or download)(url)['crates']]
        if len(crates) != size:
            raise DrawError(f'{name} has {len(crates)} crates, not {size}')
        pools[name] = crates
    return pools


def order(rule, pools, beacon):
    """Each pool's crates, sorted by the hash of the random value and the name."""
    if not re.fullmatch('[0-9a-f]{64}', beacon):
        raise DrawError('the random value must be 64 lowercase hexadecimal digits')
    if list(pools) != list(rule['pools']):
        raise DrawError('the pools must be the rule\'s, in the rule\'s order')
    for name, crates in pools.items():
        if len(set(crates)) != rule['pool_size'] or len(set(crates)) != len(crates):
            raise DrawError(f'the pool of {name} is not {rule["pool_size"]} crates')
    return {name: sorted(crates, key=lambda crate: hashlib.sha256(
        f'{beacon}/{name}/{crate}'.encode()).hexdigest()) for name, crates in pools.items()}


def check(rule, pools, draw, programs):
    """Raise unless the draw took each pool's crates in order and skipped by the rule.

    `draw` is {"beacon": hex, "pools": {name: [{"crate", "program"} or
    {"crate", "skip", "why"}, ...]}}. `programs` are the set's programs by name.
    """
    expected = order(rule, pools, draw['beacon'])
    if list(draw['pools']) != list(rule['pools']):
        raise DrawError('the draw must hold every pool of the rule')
    used, crates = {}, set()
    for name, steps in draw['pools'].items():
        if [step['crate'] for step in steps] != expected[name][:len(steps)]:
            raise DrawError(f'{name}: crates were not taken in the drawn order')
        taken = [step for step in steps if 'program' in step]
        if len(taken) != rule['programs_per_pool'] or 'program' not in steps[-1]:
            raise DrawError(f'{name}: the draw stops at the program that fills the pool')
        for step in steps:
            if 'program' in step:
                if step['crate'] in crates:
                    raise DrawError(f'{step["crate"]} was drawn twice')
                if step['program'] in used:
                    raise DrawError(f'{step["program"]} was used twice')
                crates.add(step['crate'])
                used[step['program']] = rule['pools'][name]['field']
            elif step.get('skip') not in rule['skip_reasons'] or not step.get('why'):
                raise DrawError(f'{step["crate"]}: a skip needs a reason from the rule and a why')
    if used.keys() != programs.keys():
        raise DrawError('the programs must be exactly the ones drawn')
    for program, field in used.items():
        if programs[program].get('field', 'general') != field:
            raise DrawError(f'{program}: the field must be {field}, as its pool says')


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
            pools = json.loads(args.pool.read_text())
            for name, crates in order(rule, pools, args.beacon).items():
                print(f'{name}: {" ".join(crates)}')
        else:
            pool, draw, suite = (json.loads((args.suite / name).read_text())
                                 for name in ('pool.json', 'draw.json', 'suite.json'))
            check(rule, pool, draw, suite['programs'])
            print('the draw follows the rule')
    except DrawError as error:
        sys.exit(str(error))


if __name__ == '__main__':
    main()
