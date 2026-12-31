"""PyTorch finding the temperature that the other versions find."""
import sys
import time

import numpy as np
import torch

TEMPERATURES = [0.5, 0.8, 1.0, 1.3, 1.7, 2.2]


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


def make_batch(rows, columns):
    values = numbers(rows * (columns + 3), 1009).reshape(rows, columns + 3)
    scores = values[:, 1:-2] * 9.0
    logits = ((values[:, :1] * 400.0 - 200.0) + scores).astype(np.float32)
    whole = np.rint(values[:, -2:] * 2147483647).astype(np.int64)
    targets = whole[:, 0] % columns
    raised = np.flatnonzero(whole[:, 1] % 4)
    logits[raised, targets[raised]] += np.float32(8.0)
    return torch.from_numpy(logits), torch.from_numpy(targets)


def measure(logits, targets, temperature):
    scaled = logits * (1.0 / temperature)
    chances = torch.softmax(scaled, 1)
    logs = torch.log_softmax(scaled, 1)
    loss = -logs.gather(1, targets[:, None]).double().mean().item()
    entropy = -(chances * logs).sum(1).double().mean().item()
    return loss, entropy, int((chances.amax(1) > 0.5).sum())


def main():
    torch.set_num_threads(1)
    rows, columns = int(sys.argv[1]), int(sys.argv[2])
    logits, targets = make_batch(rows, columns)
    started = time.perf_counter()
    with torch.inference_mode():
        fits = [measure(logits, targets, temperature) for temperature in TEMPERATURES]
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    losses, entropies, sure = zip(*fits)
    best = losses.index(min(losses))
    print(f'softmax_rows rows={rows} columns={columns} best={TEMPERATURES[best]:.1f} '
          f'loss={losses[best]:.4f} losses={sum(losses):.3f} entropy={sum(entropies):.3f} '
          f'sure={sum(sure)}')


main()
