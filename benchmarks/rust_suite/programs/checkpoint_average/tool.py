"""The same averages with torch tensors."""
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


def tensor_sizes(layers, width):
    sizes = {'embedding.weight': 1000 * width}
    for layer in range(layers):
        for name in ('query', 'key', 'value', 'output'):
            sizes[f'layers.{layer}.attention.{name}.weight'] = width * width
            sizes[f'layers.{layer}.attention.{name}.bias'] = width
        sizes[f'layers.{layer}.mlp.up.weight'] = 4 * width * width
        sizes[f'layers.{layer}.mlp.down.weight'] = 4 * width * width
        sizes[f'layers.{layer}.norm.weight'] = width
    return sizes


def train(sizes, count):
    """Returns the step, loss and weights of each checkpoint."""
    size = sum(sizes.values())
    numbers = random_numbers(size + count * (size + 1), 320)
    values = (numbers[:size] % 200001 - 100000).astype(np.float32) / np.float32(1048576)
    checkpoints = []
    for i in range(count):
        draws = numbers[size + i * (size + 1):][:size + 1]
        values = values + (draws[:-1] % 4001 - 2000).astype(np.float32) / np.float32(1048576)
        loss = 3.0 - i * 0.05 + int(draws[-1] % 1000) / 2000
        parts = torch.from_numpy(values).split(list(sizes.values()))
        checkpoints.append((1000 * (i + 1), loss, dict(zip(sizes, parts))))
    return checkpoints


def average(chosen):
    result = {}
    for name in chosen[0]:
        total = torch.zeros_like(chosen[0][name], dtype=torch.float64)
        for weights in chosen:
            total += weights[name]
        result[name] = (total / len(chosen)).float()
    return result


def moving_average(checkpoints, decay):
    result = {name: values.clone() for name, values in checkpoints[0].items()}
    for i, weights in enumerate(checkpoints[1:], 1):
        part = 1 - min(decay, (1 + i) / (10 + i))
        for name, values in weights.items():
            # In two steps, because lerp_ may round once where the others round twice.
            result[name] += (values - result[name]).mul_(part)
    return result


def distance(a, b):
    return sum(float((a[name] - b[name]).double().square_().sum()) for name in a) ** 0.5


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
    layers, width, count = (int(text) for text in sys.argv[1:4])
    torch.set_num_threads(1)
    checkpoints = train(tensor_sizes(layers, width), count)
    started = time.perf_counter()
    best = sorted(checkpoints, key=lambda checkpoint: checkpoint[1])[:count // 2]
    chosen = [weights for _, _, weights in best]
    mean = average(chosen)
    moving = moving_average([weights for _, _, weights in checkpoints], 0.9)
    spread = sum(distance(weights, mean) for weights in chosen) / len(chosen)
    apart = distance(mean, moving)
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    total = 0
    for weights in (mean, moving):
        for values in weights.values():
            total = checksum((values.numpy() * 16777216).astype(np.int64), total)
    steps = ','.join(str(step) for step, _, _ in best)
    print(f'checkpoint_average tensors={len(mean)} kept={steps} spread={spread:.4f} '
          f'apart={apart:.4f} checksum={total}')


main()
