"""PyTorch shrinking the feature maps that the other versions shrink."""
import sys
import time

import numpy as np
import torch
from torch.nn.functional import avg_pool2d, max_pool2d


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
    count, channels, size = map(int, sys.argv[1:4])
    values = (numbers(count * channels * size * size, 8317) - 0.5) * 2.0
    x = torch.from_numpy(values.astype(np.float32)).view(count, channels, size, size)
    means = []
    started = time.perf_counter()
    with torch.inference_mode():
        for pool in (lambda x: max_pool2d(x, 3, 2, 1),
                     lambda x: avg_pool2d(x, 3, 1, 1, count_include_pad=False),
                     lambda x: max_pool2d(x, 2, 2),
                     lambda x: avg_pool2d(x, 5, 1, 2, count_include_pad=False)):
            x = pool(x)
            means.append(f'{x.double().mean().item():.4f}')
        whole = x.mean((2, 3))
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    print(f'pooling pictures={count} channels={channels} side={x.shape[2]} '
          f'means={",".join(means)} least={whole.min().item():.4f} most={whole.max().item():.4f}')


main()
