#!/usr/bin/env python3
"""Turns the lines `compare_mac.sh` keeps into a Markdown table of medians."""
import json
import re
import statistics
import sys

AURA = re.compile(r'^aura (\S+) speed (\d+) texts of (\d+): prompts (\d+) tokens/s, growing (\d+) tokens/s')


def read(lines):
    """The speeds by model and number of texts, then by engine."""
    cells = {}
    for line in lines:
        if found := AURA.match(line):
            model, texts, engine = found[1], int(found[2]), 'aura'
            speeds = float(found[4]), float(found[5])
        elif line.startswith('llama '):
            _, model, row = line.split(' ', 2)
            row = json.loads(row)
            texts, engine, speeds = row['pl'], 'llama', (row['speed_pp'], row['speed_tg'])
        else:
            continue
        cells.setdefault((model, texts), {}).setdefault(engine, []).append(speeds)
    return cells


def report(cells):
    rows = ['| Model | Texts | Prompt, Aura | llama.cpp | Ratio | Growing, Aura | llama.cpp | Ratio |',
            '| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |']
    for (model, texts), engines in cells.items():
        row = [model, str(texts)]
        for part in (0, 1):
            aura, llama = (statistics.median(speeds[part] for speeds in engines[engine]) if engine in engines else None
                           for engine in ('aura', 'llama'))
            row += [f'{value:.0f}' if value is not None else 'none' for value in (aura, llama)]
            row.append(f'{aura / llama:.2f}x' if aura is not None and llama else 'none')
        rows.append(f'| {" | ".join(row)} |')
    return '\n'.join(rows)


if __name__ == '__main__':
    with open(sys.argv[1]) as file:
        print(report(read(file)))
