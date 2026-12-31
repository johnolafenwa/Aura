#!/usr/bin/env python3
"""Draw the ten trial programs from pool.json. The rule is in README.md."""
import hashlib
import json
import pathlib

HERE = pathlib.Path(__file__).resolve().parent
AREAS_PER_HALF = 5


def order(seed, names):
    return sorted(names, key=lambda name: hashlib.sha256(f'{seed}/{name}'.encode()).hexdigest())


pool = json.loads((HERE / 'pool.json').read_text())
seed = pool['seed']
drawn = [{'half': half, 'area': area, 'program': order(seed, pool[half][area])[0]}
         for half in ('machine_learning', 'general')
         for area in order(seed, pool[half])[:AREAS_PER_HALF]]
(HERE / 'draw.json').write_text(json.dumps(drawn, indent=2) + '\n')
for row in drawn:
    print(row['half'], row['area'], row['program'])
