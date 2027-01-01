"""PyTorch passing the messages that the other versions pass."""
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
    nodes, links, size, rounds = map(int, sys.argv[1:5])
    values = numbers(4 * links + nodes * size, 15073)
    whole = np.rint(values[:4 * links] * 2147483647).astype(np.int64).reshape(links, 4)
    sources = torch.from_numpy(whole[:, 1] % nodes)
    targets = torch.from_numpy(whole[:, 2] % (1 + whole[:, 0] % nodes))
    weights = (values[3:4 * links:4] * 2.0 - 0.5).astype(np.float32)
    weights = torch.from_numpy(weights)[:, None]
    x = torch.from_numpy(((values[4 * links:] - 0.5) * 2.0).astype(np.float32)).view(nodes, size)
    started = time.perf_counter()
    with torch.inference_mode():
        for _ in range(rounds):
            sent = x[sources] * weights
            counts = torch.bincount(targets, minlength=nodes)
            sums = torch.zeros(nodes, size).index_add_(0, targets, sent)
            largest = torch.zeros(nodes, size).index_reduce_(0, targets, sent, 'amax',
                                                             include_self=False)
            share = (0.3 / counts.clamp(min=1).double()).float()[:, None]
            x = 0.5 * x + share * sums + 0.3 * largest
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    print(f'scatter_reduce nodes={nodes} links={links} size={size} most={int(counts.max())} '
          f'alone={int((counts == 0).sum())} mean={x.double().mean():.5f} '
          f'square={(x * x).double().mean():.5f} peak={x.max():.4f}')


main()
