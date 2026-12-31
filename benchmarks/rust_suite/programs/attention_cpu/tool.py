"""PyTorch running the attention layers that the other versions run."""
import sys
import time

import numpy as np
import torch
from torch.nn import functional

HEADS = 8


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
    batch, length, width, layers = map(int, sys.argv[1:5])
    values = numbers(4 * layers * width * width + batch * length * width, 5519) - 0.5
    split = 4 * layers * width * width
    weights = (values[:split] * (3.0 / width ** 0.5)).astype(np.float32)
    weights = torch.from_numpy(weights).view(layers, 4, width, width)
    x = torch.from_numpy((values[split:] * 4.0).astype(np.float32)).view(batch, length, width)
    started = time.perf_counter()
    with torch.inference_mode():
        for query, key, value, output in weights:
            q, k, v = ((x @ weight).view(batch, length, HEADS, -1).transpose(1, 2)
                       for weight in (query, key, value))
            mixed = functional.scaled_dot_product_attention(q, k, v, is_causal=True)
            x = x + mixed.transpose(1, 2).reshape(batch, length, width) @ output
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    size = (x * x).double().mean().item()
    last = (x[:, -1] ** 2).double().mean().item()
    print(f'attention_cpu tokens={batch * length} width={width} layers={layers} '
          f'size={size:.4f} last={last:.4f} peak={x.abs().max().item():.3f}')


main()
