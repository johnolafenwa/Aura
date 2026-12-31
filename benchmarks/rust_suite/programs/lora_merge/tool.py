"""The same merge with torch tensors."""
import math
import sys
import time

import numpy as np
import torch

MODULUS = 2147483647
ALL = ('query', 'key', 'value', 'output', 'widen', 'narrow')
# Targets, rank and alpha of each adapter.
ADAPTERS = [(('query', 'value'), 8, 16.0), (ALL, 16, 8.0), (('widen', 'narrow'), 32, 32.0)]


def random_numbers(count, state):
    """The numbers that the other versions draw one at a time."""
    block = 4096
    first = np.empty(block, dtype=np.uint64)
    for i in range(block):
        state = state * 48271 % MODULUS
        first[i] = state
    jump = np.uint64(pow(48271, block, MODULUS))
    blocks = [first]
    while len(blocks) * block < count:
        blocks.append(blocks[-1] * jump % np.uint64(MODULUS))
    return np.concatenate(blocks)[:count].astype(np.int64)


class Source:
    """Hands out the random numbers in order."""

    def __init__(self, count):
        self.numbers = random_numbers(count, 319)
        self.at = 0

    def matrix(self, rows, columns, limit, unit):
        numbers = self.numbers[self.at:self.at + rows * columns]
        self.at += rows * columns
        values = (numbers % (2 * limit + 1) - limit).astype(np.float32) / np.float32(unit)
        return torch.from_numpy(values.reshape(rows, columns))


def make_model(layers, width, source):
    model = {}
    for layer in range(layers):
        for name in ALL[:4]:
            model[f'layers.{layer}.attention.{name}'] = source.matrix(width, width, 200000, 1048576)
        model[f'layers.{layer}.mlp.widen'] = source.matrix(4 * width, width, 200000, 1048576)
        model[f'layers.{layer}.mlp.narrow'] = source.matrix(width, 4 * width, 200000, 1048576)
    return model


def make_adapter(model, targets, rank, alpha, source):
    factors = {}
    for name, weight in model.items():
        if name.endswith(targets):
            # Attention weights are stored turned around, and they are square.
            outputs, inputs = weight.shape
            down = source.matrix(rank, inputs, 24, 256)
            factors[name] = down, source.matrix(outputs, rank, 24, 256)
    return factors, alpha / rank


def merge(model, factors, scale):
    total = 0.0
    for name, (down, up) in factors.items():
        change = (up @ down).mul_(scale)
        if '.attention.' in name:
            change = change.T
        model[name] += change
        total += float(change.double().square_().sum())
    return total


def checksum(codes, total):
    """Horner's rule over blocks of codes, with the powers worked out before."""
    prime, block = 1000000007, 4096
    powers = [1]
    for _ in range(block):
        powers.append(powers[-1] * 31 % prime)
    weights = np.array(powers[:block][::-1], dtype=np.int64)
    codes = codes.astype(np.int64) % prime
    for at in range(0, len(codes), block):
        part = codes[at:at + block]
        total = (total * powers[len(part)] + int((part * weights[-len(part):] % prime).sum())) % prime
    return total


def main():
    layers, width = int(sys.argv[1]), int(sys.argv[2])
    torch.set_num_threads(1)
    source = Source(layers * (12 * width * width + 1000 * width))
    model = make_model(layers, width, source)
    adapters = [make_adapter(model, *settings, source) for settings in ADAPTERS]
    started = time.perf_counter()
    changes = [f'{math.sqrt(merge(model, *adapter)):.3f}' for adapter in adapters]
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    total = 0
    for weight in model.values():
        total = checksum((weight.numpy().ravel() * 1048576).astype(np.int64), total)
    parameters = sum(weight.numel() for weight in model.values())
    print(f'lora_merge weights={len(model)} parameters={parameters} '
          f'changes={",".join(changes)} checksum={total}')


main()
