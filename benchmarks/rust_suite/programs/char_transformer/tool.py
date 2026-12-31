"""PyTorch training the transformer that the other versions train by hand."""
import sys
import time

import numpy as np
import torch
from torch.nn import functional

LETTERS = 27
LENGTH = 32
HEADS = 4
SPEED = 0.2
MODULUS = 2147483647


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


def draws(state):
    while True:
        state = state * 48271 % MODULUS
        yield state


def make_text(count, rng):
    """The text, and how many numbers it took."""
    used = 0

    def draw():
        nonlocal used
        used += 1
        return next(rng)

    words = []
    for _ in range(60):
        size = 2 + draw() % 5
        words.append([1 + draw() % 26 for _ in range(size)])
    text = []
    while len(text) < count:
        number = draw()
        text += words[number % (1 + draw() % 60)] + [0]
    return text, used


def main():
    torch.set_num_threads(1)
    width, batch, steps = map(int, sys.argv[1:4])
    text, used = make_text(20000, draws(21013))
    text = torch.tensor(text)
    scale = 3.4 / width ** 0.5
    square = (width, width)
    shapes = [((LETTERS, width), 2.0), ((LENGTH, width), 1.0), (square, scale), (square, scale),
              (square, scale), (square, scale), ((width, 4 * width), scale),
              ((4 * width, width), 0.5 * scale), ((width, LETTERS), scale)]
    total = sum(int(np.prod(shape)) for shape, _ in shapes)
    values = numbers(used + total + steps * batch, 21013)[used:]
    weights = []
    for shape, spread in shapes:
        part, values = values[:np.prod(shape)], values[np.prod(shape):]
        part = ((part - 0.5) * spread).astype(np.float32)
        weights.append(torch.from_numpy(part).view(shape).requires_grad_())
    bias = torch.zeros(4 * width, requires_grad=True)
    letters, places, query, key, value, output, widen, narrow, scores = weights
    starts = np.rint(values * MODULUS).astype(np.int64).reshape(steps, batch)
    starts = torch.from_numpy(starts % (20000 - LENGTH - 1))
    window = torch.arange(LENGTH + 1)

    def normalise(x):
        return functional.layer_norm(x, [width], eps=1e-5)

    def loss_of(inputs, targets):
        x = letters[inputs] + places
        normal = normalise(x)
        q, k, v = ((normal @ weight).view(batch, LENGTH, HEADS, -1).transpose(1, 2)
                   for weight in (query, key, value))
        mixed = functional.scaled_dot_product_attention(q, k, v, is_causal=True)
        x = x + mixed.transpose(1, 2).reshape(batch, LENGTH, width) @ output
        x = x + torch.relu(normalise(x) @ widen + bias) @ narrow
        return functional.cross_entropy((normalise(x) @ scores).flatten(0, 1), targets.flatten())

    optimizer = torch.optim.SGD([*weights, bias], lr=SPEED)
    losses = []
    started = time.perf_counter()
    for batch_starts in starts:
        letters_seen = text[batch_starts[:, None] + window]
        loss = loss_of(letters_seen[:, :-1], letters_seen[:, 1:])
        losses.append(loss.item())
        optimizer.zero_grad()
        loss.backward()
        optimizer.step()
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    size = sum((weight.detach().double() ** 2).sum().item() for weight in [*weights, bias])
    print(f'char_transformer width={width} batch={batch} steps={steps} first={losses[0]:.4f} '
          f'last={losses[-1]:.3f} mean={sum(losses) / steps:.3f} size={size:.1f}')


main()
