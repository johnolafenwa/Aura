"""PyTorch fitting the Gaussian processes that the other versions fit."""
import sys
import time

import numpy as np
import torch

TARGETS = 3
NOISE = 0.05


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


def main():
    torch.set_num_threads(1)
    systems, size = map(int, sys.argv[1:3])
    split = systems * size * (size + 4)
    values = torch.from_numpy(numbers(split + systems * size * TARGETS, 14057) * 2.0 - 1.0)
    samples = values[:split].view(systems, size, size + 4)
    targets = values[split:].view(systems, size, TARGETS)
    started = time.perf_counter()
    with torch.inference_mode():
        matrices = samples @ samples.mT / (size + 4) + NOISE * torch.eye(size, dtype=torch.float64)
        lower = torch.linalg.cholesky(matrices)
        weights = torch.cholesky_solve(targets, lower)
        log_sizes = 2.0 * lower.diagonal(dim1=1, dim2=2).log().sum().item()
        fit = (weights * targets).sum().item()
        largest = weights.abs().max().item()
        error = (matrices @ weights - targets).abs().max().item()
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    print(f'cholesky_solve systems={systems} size={size} log_size={log_sizes / systems:.6f} '
          f'fit={fit / systems:.5f} weight={largest:.5f} exact={str(error < 1e-8).lower()}')


main()
