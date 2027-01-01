"""PyTorch running the mixture-of-experts layers that the other versions run."""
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
    torch.set_num_threads(1)
    tokens, width, experts = map(int, sys.argv[1:4])
    layer_size = experts * 4 * width * width + width * experts
    values = numbers(3 * layer_size + tokens * width, 16087) - 0.5
    layers = []
    for part in (values[:3 * layer_size] * (3.0 / width ** 0.5)).reshape(3, layer_size):
        part = torch.from_numpy(part.astype(np.float32))
        pairs = part[:-width * experts].view(experts, 2, 2 * width * width)
        weights = [(widen.view(width, 2 * width), narrow.view(2 * width, width))
                   for widen, narrow in pairs]
        layers.append((weights, part[-width * experts:].view(width, experts)))
    x = torch.from_numpy((values[3 * layer_size:] * 2.0).astype(np.float32)).view(tokens, width)
    loads = []
    started = time.perf_counter()
    with torch.inference_mode():
        for weights, gate in layers:
            scores, chosen = torch.topk(x @ gate, 2)
            shares = torch.softmax(scores, 1)
            result = torch.zeros_like(x)
            for expert, (widen, narrow) in enumerate(weights):
                rows, place = torch.where(chosen == expert)
                outputs = torch.relu(x[rows] @ widen) @ narrow
                result.index_add_(0, rows, outputs * shares[rows, place, None])
                loads.append(len(rows))
            x = x + result * 0.5
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    print(f'moe_routing tokens={tokens} width={width} experts={experts} least={min(loads)} '
          f'most={max(loads)} square={(x * x).double().mean():.4f} '
          f'mean={x.double().mean():.5f} peak={x.abs().max():.3f}')


main()
