"""PyTorch training the convolutional network that the other versions train."""
import sys
import time

import numpy as np
import torch
from torch import nn
from torch.nn import functional

SIDE = 16
CLASSES = 10
TESTS = 128
MODULUS = 2147483647
# The bars of a seven bar display that light up for each digit. Bit 0 is the top bar, the
# next ones go round clockwise, and bit 6 is the middle bar.
BARS = [63, 6, 91, 79, 102, 109, 125, 7, 127, 111]
PLACES = [np.s_[0, :], np.s_[:5, 4], np.s_[4:, 4], np.s_[8, :], np.s_[4:, 0], np.s_[:5, 0],
          np.s_[4, :]]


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
    batch, batches, epochs = map(int, sys.argv[1:4])
    count = batches * batch + TESTS
    drawn = 3 + SIDE * SIDE
    values = numbers(count * drawn + 72 + 72 * 16 + 2560, 23011)
    rows, weights = values[:count * drawn].reshape(count, drawn), values[count * drawn:]
    starts = np.rint(rows[:, :3] * MODULUS).astype(np.int64) % [CLASSES, 4, 4]
    shapes = np.zeros((CLASSES, 9, 5))
    for digit, bars in enumerate(BARS):
        for bit, place in enumerate(PLACES):
            if bars >> bit & 1:
                shapes[digit][place] = 1.0
    pixels = rows[:, 3:].reshape(count, SIDE, SIDE)
    lit = np.zeros_like(pixels)
    for picture, (digit, top, left) in zip(lit, starts):
        picture[top:top + 9, left:left + 5] = shapes[digit]
    pixels = torch.from_numpy((lit + 0.5 * pixels).astype(np.float32))[:, None]
    labels = torch.from_numpy(starts[:, 0])

    def tensor(first, shape, scale):
        part = weights[first:first + int(np.prod(shape))]
        return torch.from_numpy(((part - 0.5) * scale).astype(np.float32)).view(shape)

    a, b, last = nn.Conv2d(1, 8, 3, padding=1), nn.Conv2d(8, 16, 3, padding=1), nn.Linear(256, 10)
    with torch.no_grad():
        a.weight.copy_(tensor(0, (3, 3, 1, 8), 1.0).permute(3, 2, 0, 1))
        b.weight.copy_(tensor(72, (3, 3, 8, 16), 0.4).permute(3, 2, 0, 1))
        last.weight.copy_(tensor(72 + 72 * 16, (256, 10), 0.2).T)
        for layer in (a, b, last):
            layer.bias.zero_()
    learned = [weight for layer in (a, b, last) for weight in layer.parameters()]
    optimizer = torch.optim.SGD(learned, lr=0.05)

    def scores(x):
        for layer in (a, b):
            x = functional.max_pool2d(torch.relu(layer(x)), 2)
        # The other versions keep the channels of a place side by side.
        return last(x.permute(0, 2, 3, 1).flatten(1))

    training = list(zip(pixels[:-TESTS].split(batch), labels[:-TESTS].split(batch)))
    losses = []
    started = time.perf_counter()
    for _ in range(epochs):
        total = 0.0
        for x, targets in training:
            loss = functional.cross_entropy(scores(x), targets)
            optimizer.zero_grad()
            loss.backward()
            optimizer.step()
            total += loss.item()
        losses.append(total / batches)
    with torch.inference_mode():
        right = (scores(pixels[-TESTS:]).argmax(1) == labels[-TESTS:]).sum().item()
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    size = sum((layer.weight.detach().double() ** 2).sum().item() for layer in (a, b, last))
    print(f'cnn_train pictures={batch} batches={batches} epochs={epochs} first={losses[0]:.4f} '
          f'last={losses[-1]:.3f} right={right} size={size:.2f}')


main()
