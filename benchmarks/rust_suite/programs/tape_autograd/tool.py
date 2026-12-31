"""PyTorch training the classifier that the other versions train."""
import sys
import time

import numpy as np
import torch
from torch.nn import functional

INPUTS = 64
CLASSES = 10
BATCH = 64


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
    count, hidden, epochs = map(int, sys.argv[1:4])
    count = count // BATCH * BATCH
    sizes = [INPUTS, hidden, hidden, CLASSES]
    shapes = [(CLASSES, INPUTS), (count, INPUTS), (count,), *zip(sizes, sizes[1:])]
    values = numbers(sum(int(np.prod(shape)) for shape in shapes), 18013)
    parts = []
    for shape in shapes:
        parts.append(values[:np.prod(shape)].reshape(shape))
        values = values[np.prod(shape):]

    def tensor(part, scale):
        return torch.from_numpy(((part - 0.5) * scale).astype(np.float32))

    labels = torch.from_numpy(np.rint(parts[2] * 2147483647).astype(np.int64) % CLASSES)
    x = tensor(parts[1], 3.0) + tensor(parts[0], 1.6)[labels]
    weights = []
    for part in parts[3:]:
        weights.append(tensor(part, 3.4 / part.shape[0] ** 0.5).requires_grad_())
        weights.append(torch.zeros(1, part.shape[1], requires_grad=True))

    def forward(x):
        for i in range(0, 6, 2):
            x = x @ weights[i] + weights[i + 1]
            if i < 4:
                x = torch.relu(x)
        return x

    optimizer = torch.optim.SGD(weights, lr=0.1)
    losses = []
    started = time.perf_counter()
    for _ in range(epochs):
        total = 0.0
        for start in range(0, count, BATCH):
            loss = functional.cross_entropy(forward(x[start:start + BATCH]),
                                            labels[start:start + BATCH])
            total += loss.item()
            optimizer.zero_grad()
            loss.backward()
            optimizer.step()
        losses.append(total / (count // BATCH))
    with torch.inference_mode():
        right = int((forward(x).argmax(1) == labels).sum())
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    size = sum((weight.detach().double() ** 2).sum().item() for weight in weights)
    print(f'tape_autograd samples={count} hidden={hidden} epochs={epochs} first={losses[0]:.4f} '
          f'last={losses[-1]:.4f} right={right} size={size:.3f}')


main()
