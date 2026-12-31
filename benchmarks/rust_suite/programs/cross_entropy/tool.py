"""PyTorch finding the losses and slopes that the other versions find."""
import sys
import time

import numpy as np
import torch
from torch.nn import functional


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


def make_batch(rows, classes):
    values = numbers(rows * (classes + 2), 10007).reshape(rows, classes + 2)
    logits = (values[:, :classes] * 10.0 - 5.0).astype(np.float32)
    whole = np.rint(values[:, classes:] * 2147483647).astype(np.int64)
    targets = np.where(whole[:, 1] % 8 == 0, -1, whole[:, 0] % classes)
    used = np.flatnonzero(targets >= 0)
    logits[used, targets[used]] += np.float32(4.0)
    return torch.from_numpy(logits), torch.from_numpy(targets)


def main():
    torch.set_num_threads(1)
    rows, classes, rounds = map(int, sys.argv[1:4])
    logits, targets = make_batch(rows, classes)
    logits.requires_grad_()
    losses, right = [], 0
    started = time.perf_counter()
    for _ in range(rounds):
        loss = functional.cross_entropy(logits, targets, ignore_index=-1, label_smoothing=0.1)
        gradient, = torch.autograd.grad(loss, logits)
        with torch.no_grad():
            losses.append(loss.item())
            right += int((logits.argmax(1) == targets).sum())
            size = gradient.norm().item()
            logits -= gradient * (2.0 * rows)
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    square = (logits * logits).double().mean().item()
    print(f'cross_entropy rows={rows} classes={classes} rounds={rounds} first={losses[0]:.4f} '
          f'last={losses[-1]:.4f} right={right} slope={size:.5f} square={square:.4f}')


main()
