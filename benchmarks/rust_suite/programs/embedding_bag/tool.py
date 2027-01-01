"""PyTorch gathering the rows that the other versions gather."""
import sys
import time

import numpy as np
import torch
from torch.nn.functional import embedding_bag

MODULUS = 2147483647


def numbers(count, state):
    """`count` numbers from 0 to 1, in the order the other versions make them."""
    modulus, block = 2147483647, 4096
    values = np.empty((count // block + 1) * block, np.int64)
    for i in range(block):
        state = state * 48271 % modulus
        values[i] = state
    jump = pow(48271, block, modulus)
    for start in range(block, len(values), block):
        values[start:start + block] = values[start - block:start] * jump % modulus
    return values[:count] / modulus


def step(state, count=1):
    return state * pow(48271, count, MODULUS) % MODULUS


def make_bags(count, rows, longest, state):
    ids, weights, starts = [], [], []
    for _ in range(count):
        starts.append(len(ids))
        state = step(state)
        for _ in range(state % (longest + 1)):
            limit_state = step(state)
            id_state = step(limit_state)
            state = step(id_state)
            ids.append(id_state % (1 + limit_state % rows))
            weights.append(0.25 + state / MODULUS)
    return torch.tensor(ids), torch.tensor(weights, dtype=torch.float32), torch.tensor(starts), state


def matrix(rows, size, scale, state):
    values = (numbers(rows * size, state) - 0.5) * scale
    return torch.from_numpy(values.astype(np.float32)).view(rows, size)


def main():
    torch.set_num_threads(1)
    rows, size, people = map(int, sys.argv[1:4])
    state = 9241
    tables = []
    for scale in (1.0, 2.0, 1.0):
        tables.append(matrix(rows, size, scale, state))
        state = step(state, rows * size)
    bags = []
    for longest in (60, 25, 8):
        *bag, state = make_bags(people, rows, longest, state)
        bags.append(bag)
    offers = matrix(people, size, 2.0, state)
    started = time.perf_counter()
    with torch.inference_mode():
        ids, weights, starts = bags[0]
        taste = embedding_bag(ids, tables[0], starts, mode='sum', per_sample_weights=weights)
        for (ids, _, starts), table, mode in zip(bags[1:], tables[1:], ('mean', 'max')):
            taste = taste + embedding_bag(ids, table, starts, mode=mode)
        scores = (taste * offers).sum(1)
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    length = (taste * taste).double().mean().sqrt().item()
    print(f'embedding_bag rows={rows} size={size} ids={sum(len(bag[0]) for bag in bags)} '
          f'length={length:.5f} score={scores.double().mean().item():.4f} '
          f'best={scores.max().item():.3f}')


main()
