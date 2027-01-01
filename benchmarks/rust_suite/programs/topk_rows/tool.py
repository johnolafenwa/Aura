"""PyTorch picking the best items that the other versions pick."""
import sys
import time

import numpy as np
import torch

STEPS = 32768


def numbers(count, state):
    """`count` numbers, in the order the other versions make them."""
    modulus, block = 2147483647, 4096
    values = np.empty((count // block + 1) * block, np.int64)
    for i in range(block):
        state = state * 48271 % modulus
        values[i] = state
    jump = pow(48271, block, modulus)
    for start in range(block, len(values), block):
        values[start:start + block] = values[start - block:start] * jump % modulus
    return values[:count]


def main():
    torch.set_num_threads(1)
    rows, columns, k = map(int, sys.argv[1:4])
    values = numbers(rows * (columns + 1), 12713).reshape(rows, columns + 1)
    factors = 2 * (values[:, :1] % (STEPS // 2)) + 1
    scores = values[:, 1:] % 512 * STEPS + np.arange(columns) * factors % STEPS
    scores = torch.from_numpy(scores.astype(np.float32))
    started = time.perf_counter()
    with torch.inference_mode():
        values, places = torch.topk(scores, k)
        chosen = torch.bincount(places.flatten(), minlength=columns)
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    checksum = 0
    for value in (places + values.long()).flatten().tolist():
        checksum = (checksum * 31 + value) % 1000000007
    means = values.double().mean(0) / 16777216.0
    print(f'topk_rows rows={rows} columns={columns} k={k} items={int((chosen > 0).sum())} '
          f'most={int(chosen.max())} first={means[0]:.6f} last={means[-1]:.6f} '
          f'checksum={checksum}')


main()
