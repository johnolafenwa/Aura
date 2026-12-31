"""The same formats with numpy's float16 and the bfloat16 of torch."""
import sys
import time

import numpy as np
import torch

MODULUS = 2147483647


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


def random_values(count):
    draws = random_numbers(count * 2, 318).reshape(count, 2)
    fraction, draw = draws[:, 0] % 8388608, draws[:, 1]
    fraction = np.where(draw % 8 == 0, fraction // 4096 * 4096, fraction)
    fraction = np.where(draw % 8 == 1, fraction // 32768 * 32768, fraction)
    size = np.ldexp((8388608 + fraction).astype(np.float64), draw // 16 % 44 - 50)
    return np.where(draw // 8 % 2 == 0, size, -size).astype(np.float32)


def checksum(codes):
    """Horner's rule over blocks of codes, with the powers worked out before."""
    prime, block = 1000000007, 4096
    powers = [1]
    for _ in range(block):
        powers.append(powers[-1] * 31 % prime)
    weights = np.array(powers[:block][::-1], dtype=np.int64)
    codes = codes.astype(np.int64)
    total = 0
    for at in range(0, len(codes), block):
        part = codes[at:at + block]
        total = (total * powers[len(part)] + int((part * weights[-len(part):]).sum())) % prime
    return total


def report(name, values, packed, restored):
    exact, zero, infinite = restored == values, restored == 0, np.isinf(restored)
    values, restored = values.astype(np.float64), restored.astype(np.float64)
    error = np.abs((restored - values) / values)[~(zero | infinite)].sum()
    return (f' {name}_exact={exact.sum()} {name}_infinite={infinite.sum()} '
            f'{name}_zeros={zero.sum()} {name}_error={error / len(values) * 1000:.4f} '
            f'{name}_checksum={checksum(packed)}')


def main():
    count = int(sys.argv[1])
    torch.set_num_threads(1)
    values = random_values(count)
    started = time.perf_counter()
    with np.errstate(over='ignore'):
        half = values.astype(np.float16)
    line = report('f16', values, half.view(np.uint16), half.astype(np.float32))
    brain = torch.from_numpy(values).to(torch.bfloat16)
    packed = brain.view(torch.uint16).numpy()
    line += report('bf16', values, packed, brain.float().numpy())
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    print(f'half_floats values={count}{line}')


main()
