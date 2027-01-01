"""PyTorch turning the queries and keys that the other versions turn."""
import sys
import time

import numpy as np
import torch

BASE = 10000.0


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


def make_turns(length, size, stretch):
    speeds = BASE ** (-torch.arange(0, size, 2, dtype=torch.float64) / size) / stretch
    angles = torch.outer(torch.arange(length, dtype=torch.float64), speeds)
    return torch.polar(torch.ones_like(angles), angles).to(torch.complex64)


def rotate(x, turns, first):
    pairs = torch.view_as_complex(x.unflatten(-1, (-1, 2)))
    return torch.view_as_real(pairs * turns[first:first + x.shape[2]]).flatten(-2)


def score_at(q, k, distance):
    length = q.shape[2]
    return (q[:, :, distance:] * k[:, :, :length - distance]).sum(-1).double().mean().item()


def main():
    torch.set_num_threads(1)
    texts, heads, length, size = map(int, sys.argv[1:5])
    steps = 4
    values = ((numbers(2 * texts * heads * length * size, 6151) - 0.5) * 3.0).astype(np.float32)
    q, k = torch.from_numpy(values).view(2, texts, heads, length, size)
    started = time.perf_counter()
    mean = near = far = 0.0
    with torch.inference_mode():
        turns = make_turns(length * steps, size, 2.0)
        for step in range(steps):
            turned_q = rotate(q, turns, step * length)
            turned_k = rotate(k, turns, step * length)
            mean += turned_q.double().mean().item() + turned_k.double().mean().item()
            near += score_at(turned_q, turned_q, 1)
            far += score_at(turned_q, turned_k, 0) + score_at(turned_k, turned_k, length // 2)
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    print(f'rotary_positions tokens={texts * length * steps} heads={heads} size={size} '
          f'mean={mean:.5f} near={near:.4f} far={far:.4f}')


main()
