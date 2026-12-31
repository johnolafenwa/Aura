"""PyTorch's AdamW updating the parameter lists that the other versions update."""
import math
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


def speed_at(step, steps):
    warm_up = max(steps // 10, 1)
    if step <= warm_up:
        return 0.02 * step / warm_up
    done = (step - warm_up) / (steps - warm_up)
    return 0.01 * (1.0 + math.cos(math.pi * done)) + 0.0002


def main():
    torch.set_num_threads(1)
    width, layers, steps = map(int, sys.argv[1:4])
    sizes = [200 * width]
    for _ in range(layers):
        sizes += 4 * [width * width, width] + [4 * width ** 2, 4 * width, 4 * width ** 2, width]
    draws = numbers(sum(2 * size + 1 for size in sizes), 20011)
    values, targets, steepness = [], [], []
    for size in sizes:
        part, draws = draws[:2 * size + 1], draws[2 * size + 1:]
        values.append(torch.from_numpy((part[:size] - 0.5).astype(np.float32)))
        targets.append(torch.from_numpy((part[size:-1] * 2.0 - 1.0).astype(np.float32)))
        steepness.append(float(np.float32(0.01 + part[-1] * 0.2)))
    # The first list and every second one after it are matrices.
    matrices = [values[0], *values[1::2]]
    optimizer = torch.optim.AdamW([{'params': matrices, 'weight_decay': 0.01},
                                   {'params': values[2::2], 'weight_decay': 0.0}],
                                  lr=0.02, betas=(0.9, 0.999), eps=1e-8)
    losses, clipped = [], 0
    started = time.perf_counter()
    with torch.no_grad():
        for step in range(1, steps + 1):
            distances = torch._foreach_sub(values, targets)
            slopes = torch._foreach_mul(distances, steepness)
            loss = sum(torch.dot(slope, distance)
                       for slope, distance in zip(slopes, distances)).item()
            losses.append(0.5 * loss)
            for value, slope in zip(values, slopes):
                value.grad = slope
            clipped += int(torch.nn.utils.clip_grad_norm_(values, 1.0) > 1.0)
            for group in optimizer.param_groups:
                group['lr'] = speed_at(step, steps)
            optimizer.step()
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    size = sum((value.double() ** 2).sum().item() for value in values)
    print(f'adamw_steps lists={len(sizes)} numbers={sum(sizes)} steps={steps} clipped={clipped} '
          f'first={losses[0]:.3f} last={losses[-1]:.4f} size={size / sum(sizes):.6f}')


main()
