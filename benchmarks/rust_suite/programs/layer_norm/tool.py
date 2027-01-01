"""PyTorch normalising the token vectors that the other versions normalise."""
import sys
import time

import numpy as np
import torch
from torch.nn import functional

EPSILON = 0.00001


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
    batch, length, width = map(int, sys.argv[1:4])
    blocks = 4
    values = numbers(blocks * 3 * width + batch * length * (width + 2), 4021)
    weights = values[:blocks * 3 * width].reshape(blocks, 3, width) + [[0.5], [-0.5], [0.5]]
    weights = torch.from_numpy(weights.astype(np.float32))
    tokens = values[blocks * 3 * width:].reshape(batch, length, width + 2)
    levels = tokens[:, :, :1] * 4.0 - 2.0
    sizes = tokens[:, :, 1:2] * 8.0 + 0.5
    x = torch.from_numpy((levels - sizes / 2.0 + tokens[:, :, 2:] * sizes).astype(np.float32))
    started = time.perf_counter()
    with torch.inference_mode():
        for scale, bias, rms_scale in weights:
            x = x + functional.layer_norm(x, [width], scale, bias, EPSILON)
            x = functional.rms_norm(x, [width], rms_scale, EPSILON)
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    size = (x * x).double().mean().item()
    print(f'layer_norm tokens={batch * length} width={width} mean={x.double().mean().item():.5f} '
          f'size={size:.4f} peak={x.abs().max().item():.3f}')


main()
