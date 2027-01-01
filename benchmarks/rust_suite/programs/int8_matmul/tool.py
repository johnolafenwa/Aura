"""PyTorch running the quantized layers that the other versions run.

It multiplies in float32, which its fast library handles and which is exact here: up to
1024 products of int8 numbers stay below 2^24.
"""
import sys
import time

import numpy as np
import torch

SHIFT = 24


def numbers(count, state):
    """`count` numbers in the order the other versions make them, and the last one."""
    modulus, block = 2147483647, 4096
    values = np.empty((count // block + 1) * block, np.int64)
    for i in range(block):
        state = state * 48271 % modulus
        values[i] = state
    jump = pow(48271, block, modulus)
    for start in range(block, len(values), block):
        values[start:start + block] = values[start - block:start] * jump % modulus
    return values[:count]


def make_layer(inputs, outputs, values):
    weights = values[:inputs * outputs] % 255 - 127
    pairs = values[inputs * outputs:].reshape(outputs, 2)
    usual = (1 << SHIFT) // (50 * (int(inputs ** 0.5) + 1))
    return (torch.from_numpy(weights.astype(np.float32)).view(outputs, inputs).T.contiguous(),
            torch.from_numpy(pairs[:, 0] % 20001 - 10000),
            torch.from_numpy(usual // 2 + pairs[:, 1] % usual))


def main():
    torch.set_num_threads(1)
    rows, width, depth = map(int, sys.argv[1:4])
    assert width <= 1024
    sizes = [(width, width // 2) if i % 2 == 0 else (width // 2, width) for i in range(depth)]
    counts = [inputs * outputs + 2 * outputs for inputs, outputs in sizes]
    values = numbers(sum(counts) + rows * width, 11117)
    layers = []
    for (inputs, outputs), count in zip(sizes, counts):
        layers.append(make_layer(inputs, outputs, values[:count]))
        values = values[count:]
    x = torch.from_numpy((values % 128).astype(np.int8)).view(rows, width)
    started = time.perf_counter()
    with torch.inference_mode():
        for weights, bias, multipliers in layers:
            totals = (x.float() @ weights).long() + bias
            x = ((totals * multipliers + (1 << (SHIFT - 1))) >> SHIFT).clamp(0, 127).to(torch.int8)
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    checksum = 0
    for value in x.flatten().tolist():
        checksum = (checksum * 31 + value) % 1000000007
    print(f'int8_matmul rows={rows} width={width} depth={depth} sum={int(x.long().sum())} '
          f'zeros={int((x == 0).sum())} full={int((x == 127).sum())} checksum={checksum}')


main()
