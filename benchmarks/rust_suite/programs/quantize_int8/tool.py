"""The same rounding to int8 with torch tensors, one matrix at a time."""
import math
import sys
import time

import numpy as np
import torch

MODULUS = 2147483647
COVERS = [1.0, 0.998, 0.996, 0.994, 0.99, 0.985, 0.98, 0.97]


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


def make_model(layers, width):
    shapes = [(width, width), (width * 2, width), (width, width * 2)] * layers
    numbers = random_numbers(sum(rows * (columns + 1) for rows, columns in shapes), 316)
    model, at = [], 0
    for rows, columns in shapes:
        draws = numbers[at:at + rows * (columns + 1)].reshape(rows, columns + 1)
        at += draws.size
        spread = (1 + draws[:, :1] % 15).astype(np.float32) / np.float32(262144)
        draws = draws[:, 1:]
        noise = draws % 1024 + draws // 1024 % 1024 + draws // 1048576 % 1024 - 1534
        noise = np.where(draws % 499 == 0, noise * 3, noise).astype(np.float32)
        model.append(torch.from_numpy(noise * spread))
    return model


def quantize(values, scales):
    return torch.round(values / scales).clamp_(-127, 127)


def squared_errors(values, scales):
    return (values - quantize(values, scales) * scales).double().square_().sum(dim=1)


def quantize_rows(values):
    largest = values.abs().amax(dim=1, keepdim=True)
    scales = torch.stack([largest * cover / 127 for cover in COVERS])
    errors = torch.stack([squared_errors(values, scale) for scale in scales])
    choice = errors.argmin(dim=0)
    scales = scales[choice, torch.arange(len(values))]
    return quantize(values, scales).to(torch.int8), scales, int((choice > 0).sum())


def checksum(codes, start):
    """Horner's rule over blocks of codes, with the powers worked out before."""
    prime, block = 1000000007, 4096
    powers = [1]
    for _ in range(block):
        powers.append(powers[-1] * 31 % prime)
    weights = np.array(powers[:block][::-1], dtype=np.int64)
    codes = codes.numpy().ravel().astype(np.int64) + 128
    for at in range(0, len(codes), block):
        part = codes[at:at + block]
        start = (start * powers[len(part)] + int((part * weights[-len(part):]).sum())) % prime
    return start


def main():
    layers, width = int(sys.argv[1]), int(sys.argv[2])
    torch.set_num_threads(1)
    model = make_model(layers, width)
    started = time.perf_counter()
    signal = row_error = whole_error = largest = 0.0
    cut_rows = total = 0
    for values in model:
        codes, scales, cut = quantize_rows(values)
        error = (values - codes.float() * scales).abs_()
        largest = max(largest, float(error.max()))
        signal += float(values.double().square_().sum())
        row_error += float(error.double().square_().sum())
        whole_error += float(squared_errors(values, values.abs().max() / 127).sum())
        cut_rows += cut
        total = checksum(codes, total)
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    row_db = 10 * math.log10(signal / row_error)
    whole_db = 10 * math.log10(signal / whole_error)
    print(f'quantize_int8 matrices={len(model)} cut_rows={cut_rows} row_db={row_db:.3f} '
          f'whole_db={whole_db:.3f} largest={largest:.6f} checksum={total}')


main()
