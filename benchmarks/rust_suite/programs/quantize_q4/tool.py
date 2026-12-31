"""The same blocks packed and unpacked by the gguf package."""
import math
import sys
import time

import numpy as np
from gguf import GGMLQuantizationType, quants

MODULUS = 2147483647
BLOCK = 32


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


def make_model(tensors, blocks):
    draws = random_numbers(tensors * blocks * (BLOCK + 1), 317).reshape(-1, BLOCK + 1)
    spread = (1 + draws[:, :1] % 40).astype(np.float32) / np.float32(262144)
    draws = draws[:, 1:]
    noise = draws % 1024 + draws // 1024 % 1024 + draws // 1048576 % 1024 - 1534
    return (noise.astype(np.float32) * spread).reshape(tensors, blocks * BLOCK)


def checksum(codes, start):
    """Horner's rule over blocks of codes, with the powers worked out before."""
    prime, block = 1000000007, 4096
    powers = [1]
    for _ in range(block):
        powers.append(powers[-1] * 263 % prime)
    weights = np.array(powers[:block][::-1], dtype=np.int64)
    codes = codes.ravel().astype(np.int64)
    for at in range(0, len(codes), block):
        part = codes[at:at + block]
        start = (start * powers[len(part)] + int((part * weights[-len(part):]).sum())) % prime
    return start


def main():
    tensors, blocks = int(sys.argv[1]), int(sys.argv[2])
    model = make_model(tensors, blocks)
    started = time.perf_counter()
    signal = total_error = largest = 0.0
    size = total = 0
    for values in model:
        packed = quants.quantize(values, GGMLQuantizationType.Q4_0)
        restored = quants.dequantize(packed, GGMLQuantizationType.Q4_0)
        error = np.abs(values - restored)
        largest = max(largest, float(error.max()))
        signal += float(np.square(values, dtype=np.float64).sum())
        total_error += float(np.square(error, dtype=np.float64).sum())
        size += packed.size
        total = checksum(packed, total)
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    decibels = 10 * math.log10(signal / total_error)
    print(f'quantize_q4 tensors={tensors} bytes={size} db={decibels:.3f} '
          f'largest={largest:.6f} checksum={total}')


main()
