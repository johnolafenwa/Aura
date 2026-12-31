#!/usr/bin/env python3
"""Turns a published set of instructions into prompts of exact token counts.

Every engine gets the same token ids, so no engine's own tokenizer changes the
work. Each prompt is one chat turn: a passage of the wanted length, then an
instruction that asks for a long answer. No two prompts share a passage start,
so a prefix cache has nothing to reuse past the first few template tokens.
"""
import argparse
import hashlib
import json
from pathlib import Path
import random

# Qwen3's chat form with thinking switched off, as its chat template writes it.
BEFORE = '<|im_start|>user\nRead the text below, then do the task after it.\n\n'
AFTER = ('\n\nTask: {task}\nWrite a detailed answer of at least 600 words.<|im_end|>\n'
         '<|im_start|>assistant\n<think>\n\n</think>\n\n')


def load_passages(path, seed):
    """The passages of a Dolly file and their tasks, in a fixed shuffled order."""
    rows, seen = [], set()
    for line in Path(path).read_text(encoding='utf-8').splitlines():
        row = json.loads(line)
        text = row['context'].strip()
        if len(text) >= 400 and text[:40] not in seen:
            seen.add(text[:40])
            rows.append((text, row['instruction'].strip()))
    random.Random(seed).shuffle(rows)
    return rows


def build(encode, passages, length, first, count):
    """`count` prompts of exactly `length` tokens, from passage `first` on."""
    if first + count > len(passages):
        raise ValueError(f'{first + count} prompts wanted, {len(passages)} passages')
    before = encode(BEFORE)
    prompts = []
    for index in range(first, first + count):
        after = encode(AFTER.format(task=passages[index][1]))
        room = length - len(before) - len(after)
        if room <= 0:
            # A task as long as the prompt leaves no room for a passage.
            after = encode(AFTER.format(task='Summarise the text.'))
            room = length - len(before) - len(after)
        body, at = [], index
        while len(body) < room:
            body += encode(passages[at % len(passages)][0] + '\n\n')
            at += 1
        prompts.append(before + body[:room] + after)
    return prompts


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument('--tokenizer', required=True, help="a model's tokenizer.json")
    parser.add_argument('--text', required=True, help='databricks-dolly-15k.jsonl')
    parser.add_argument('--out', required=True)
    parser.add_argument('--seed', type=int, default=20)
    args = parser.parse_args()
    from tokenizers import Tokenizer
    tokenizer = Tokenizer.from_file(args.tokenizer)

    def encode(text):
        return tokenizer.encode(text, add_special_tokens=False).ids

    passages = load_passages(args.text, args.seed)
    sets = {'512': build(encode, passages, 512, 0, len(passages) - 200),
            '2000': build(encode, passages, 2000, len(passages) - 200, 200)}
    body = json.dumps(sets, separators=(',', ':'))
    Path(args.out).write_text(body)
    print(f'{args.out}: ' + ', '.join(f'{len(rows)} prompts of {size}' for size, rows in sets.items())
          + f', sha256 {hashlib.sha256(body.encode()).hexdigest()}')


if __name__ == '__main__':
    main()
