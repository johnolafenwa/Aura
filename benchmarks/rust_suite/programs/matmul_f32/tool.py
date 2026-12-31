"""PyTorch running the feed-forward layers that the other versions run."""
import sys
import time

import numpy as np
import torch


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
    width, depth = int(sys.argv[1]), int(sys.argv[2])
    wide = 4 * width
    values = numbers(depth * (2 * width * wide + wide) + width * width, 307)
    used = 0

    def matrix(rows, columns, scale):
        nonlocal used
        part = values[used:used + rows * columns]
        used += rows * columns
        return torch.from_numpy(((part - 0.5) * scale).astype(np.float32)).view(rows, columns)

    scale = 2.0 / width ** 0.5
    layers = [(matrix(width, wide, scale), matrix(wide, width, scale), matrix(1, wide, 0.1))
              for _ in range(depth)]
    x = matrix(width, width, 2.0)
    started = time.perf_counter()
    with torch.inference_mode():
        for widen, narrow, bias in layers:
            x = x + torch.relu(x @ widen + bias) @ narrow
        alike = x @ x.T / width
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    trace = alike.diagonal().double().sum().item()
    print(f'matmul_f32 width={width} depth={depth} energy={trace / width:.4f} '
          f'alike={alike.double().abs().mean().item():.4f} peak={x.abs().max().item():.3f}')


main()
