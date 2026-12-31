"""PyTorch training the LSTM that the other versions train."""
import sys
import time

import numpy as np
import torch

INPUTS = 2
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


def main():
    torch.set_num_threads(1)
    size, length, rows, steps = map(int, sys.argv[1:5])
    scale = 2.0 / size ** 0.5
    shapes = [((INPUTS, 4 * size), 1.0), ((size, 4 * size), scale), ((size, 1), scale)]
    weights = sum(int(np.prod(shape)) for shape, _ in shapes)
    values = numbers(weights + 8 * rows * (length + 2), 22013)
    parts = []
    for shape, spread in shapes:
        part, values = values[:np.prod(shape)], values[np.prod(shape):]
        parts.append(torch.from_numpy(((part - 0.5) * spread).astype(np.float32)).view(shape))
    from_input, from_hidden, answer = parts
    batches = []
    for part in values.reshape(8, rows, length + 2):
        marks = np.rint(part[:, :2] * MODULUS).astype(np.int64) % (length // 2)
        x = np.zeros((rows, length, INPUTS), np.float32)
        x[:, :, 0] = part[:, 2:] - 0.5
        x[np.arange(rows), marks[:, 0], 1] = 1.0
        x[np.arange(rows), length // 2 + marks[:, 1], 1] = 1.0
        batches.append((torch.from_numpy(x), torch.from_numpy((x[:, :, 0] * x[:, :, 1]).sum(1))))

    # PyTorch keeps the same four gates in the same order, one row for each.
    lstm = torch.nn.LSTM(INPUTS, size, batch_first=True)
    linear = torch.nn.Linear(size, 1)
    with torch.no_grad():
        lstm.weight_ih_l0.copy_(from_input.T)
        lstm.weight_hh_l0.copy_(from_hidden.T)
        lstm.bias_ih_l0.zero_()[size:2 * size] = 1.0
        lstm.bias_hh_l0.zero_()
        linear.weight.copy_(answer.T)
        linear.bias.zero_()
    lstm.bias_hh_l0.requires_grad_(False)
    learned = [weight for weight in [*lstm.parameters(), *linear.parameters()]
               if weight.requires_grad]
    optimizer = torch.optim.SGD(learned, lr=0.3)
    losses = []
    started = time.perf_counter()
    for step in range(steps):
        x, answers = batches[step % 8]
        loss = torch.nn.functional.mse_loss(linear(lstm(x)[0][:, -1])[:, 0], answers)
        losses.append(loss.item())
        optimizer.zero_grad()
        loss.backward()
        torch.nn.utils.clip_grad_norm_(learned, 1.0)
        optimizer.step()
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    weight = sum((part.detach().double() ** 2).sum().item()
                 for part in (lstm.weight_ih_l0, lstm.weight_hh_l0, linear.weight))
    print(f'lstm_train size={size} length={length} rows={rows} steps={steps} '
          f'first={losses[0]:.5f} last={losses[-1]:.5f} mean={sum(losses) / steps:.5f} '
          f'weight={weight:.3f}')


main()
