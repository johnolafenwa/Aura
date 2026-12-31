"""The safetensors library loading the same file into NumPy arrays."""
import json
import math
import sys
import time

import numpy as np
from safetensors.numpy import load_file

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


def model_shapes(layers, width):
    shapes = {'lm_head.weight': [1000, width], 'model.embed_tokens.weight': [1000, width]}
    for layer in range(layers):
        start = f'model.layers.{layer}'
        for name in ('q_proj', 'k_proj', 'v_proj', 'o_proj'):
            shapes[f'{start}.self_attn.{name}.weight'] = [width, width]
        shapes[f'{start}.mlp.gate_proj.weight'] = [width * 3, width]
        shapes[f'{start}.mlp.up_proj.weight'] = [width * 3, width]
        shapes[f'{start}.mlp.down_proj.weight'] = [width, width * 3]
        shapes[f'{start}.input_layernorm.weight'] = [width]
        shapes[f'{start}.post_attention_layernorm.weight'] = [width]
    shapes['model.norm.weight'] = [width]
    return shapes


def write_model(path, layers, width):
    header, size = {'__metadata__': {'format': 'pt'}}, 0
    for name, shape in sorted(model_shapes(layers, width).items()):
        end = size + math.prod(shape) * 4
        header[name] = {'data_offsets': [size, end], 'dtype': 'F32', 'shape': shape}
        size = end
    text = json.dumps(header, separators=(',', ':')).encode()
    text += b' ' * (-len(text) % 8)
    r = random_numbers(size // 4, 313).astype(np.uint32)
    bits = (r & 1) << 31 | (117 + (r >> 1 & 7)) << 23 | (r >> 4 & 8388607)
    with open(path, 'wb') as file:
        file.write(len(text).to_bytes(8, 'little') + text)
        file.write(bits.astype('<u4').tobytes())


def main():
    directory, layers, width = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
    path = f'{directory}/model.safetensors'
    write_model(path, layers, width)
    started = time.perf_counter()
    tensors = load_file(path)
    parameters = checksum = 0
    squares = largest = 0.0
    for name in sorted(tensors):
        values = tensors[name].ravel()
        parameters += values.size
        wide = values.astype(np.float64)
        squares += float(wide.dot(wide))
        largest = max(largest, float(np.abs(values).max()))
        bit_sum = int(values.view(np.uint32).sum(dtype=np.uint64))
        checksum = (checksum * 31 + bit_sum + len(name)) % 1000000007
    print(f'safetensors_load tensors={len(tensors)} parameters={parameters} '
          f'norm={math.sqrt(squares):.4f} largest={largest:.6f} checksum={checksum}')
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)


main()
