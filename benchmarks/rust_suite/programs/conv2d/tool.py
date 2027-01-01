"""PyTorch running the convolution layers that the other versions run."""
import sys
import time

import numpy as np
import torch
from torch.nn import functional

# Inputs, outputs, window, stride and padding.
LAYERS = [(3, 16, 3, 1, 1), (16, 32, 5, 2, 2), (32, 32, 3, 2, 0)]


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
    count, size = map(int, sys.argv[1:3])
    needed = sum(outputs * (inputs * window ** 2 + 1) for inputs, outputs, window, _, _ in LAYERS)
    values = numbers(needed + count * 3 * size * size, 7541) - 0.5
    used = 0

    def tensor(shape, scale):
        nonlocal used
        part = values[used:used + int(np.prod(shape))] * scale
        used += len(part)
        return torch.from_numpy(part.astype(np.float32)).view(shape)

    layers = []
    for inputs, outputs, window, stride, padding in LAYERS:
        weights = tensor((outputs, inputs, window, window), 4.0 / (inputs * window ** 2) ** 0.5)
        layers.append((weights, tensor((outputs,), 0.2), stride, padding))
    x = tensor((count, 3, size, size), 2.0)
    started = time.perf_counter()
    with torch.inference_mode():
        for weights, bias, stride, padding in layers:
            x = torch.relu(functional.conv2d(x, weights, bias, stride, padding))
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    print(f'conv2d pictures={count} size={size} side={x.shape[2]} mean={x.double().mean():.5f} '
          f'first={x[0].double().mean():.5f} square={(x * x).double().mean():.5f} peak={x.max():.3f}')


main()
