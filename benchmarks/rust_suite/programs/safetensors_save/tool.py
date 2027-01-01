"""The safetensors library saving the same tensors."""
import sys
import time

import numpy as np
from safetensors.numpy import save_file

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
    return np.concatenate(blocks)[:count]


def make_model(layers, width):
    shapes = {'model.embed_tokens.weight': [1000, width], 'model.position_ids': [2048]}
    for layer in range(layers):
        start = f'model.layers.{layer}'
        for name in ('q_proj', 'k_proj', 'v_proj', 'o_proj'):
            shapes[f'{start}.self_attn.{name}.weight'] = [width, width]
        shapes[f'{start}.mlp.up_proj.weight'] = [width * 4, width]
        shapes[f'{start}.mlp.up_proj.bias'] = [width * 4]
        shapes[f'{start}.mlp.down_proj.weight'] = [width, width * 4]
        shapes[f'{start}.input_layernorm.weight'] = [width]
    total = sum(int(np.prod(shape)) for shape in shapes.values()) - 2048
    numbers = random_numbers(total, 314).astype(np.int64) % 2000001 - 1000000
    values = (numbers / 4194304).astype(np.float32)
    model, at = {}, 0
    for name, shape in shapes.items():
        if name == 'model.position_ids':
            model[name] = np.arange(2048, dtype=np.int64)
            continue
        count = int(np.prod(shape))
        model[name] = values[at:at + count].reshape(shape)
        at += count
    return model


def main():
    directory, layers, width = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
    path = f'{directory}/model.safetensors'
    model = make_model(layers, width)
    started = time.perf_counter()
    save_file(model, path, metadata={'format': 'pt'})
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    words = np.fromfile(path, dtype='<u4').astype(np.uint64)
    weights = np.arange(len(words), dtype=np.uint64) % np.uint64(1021) + np.uint64(1)
    checksum = int((words * weights % np.uint64(1000000007)).sum()) % 1000000007
    print(f'safetensors_save tensors={len(model)} bytes={len(words) * 4} checksum={checksum}')


main()
