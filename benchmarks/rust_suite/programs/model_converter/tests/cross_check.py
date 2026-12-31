#!/usr/bin/env python3
"""Check a program against the packages gguf, safetensors, torch and numpy.

    python cross_check.py <binary>...

This goes beyond the scripts: every 16-bit pattern, a million random 32-bit
patterns, many random blocks, and the files of the benchmark, made again here
from SPEC.md and read back with the packages.
"""
import json
import math
import pathlib
import subprocess
import sys
import tempfile

import gguf
import numpy as np
import safetensors
import safetensors.torch
import torch

Q8 = gguf.GGMLQuantizationType.Q8_0
Q4 = gguf.GGMLQuantizationType.Q4_0
BF16 = gguf.GGMLQuantizationType.BF16


def script(binary, work, *lines):
    path = pathlib.Path(work) / 'run.script'
    path.write_text('\n'.join(lines) + '\n')
    result = subprocess.run([binary, 'script', str(path), work], capture_output=True, text=True, timeout=600, check=True)
    assert 'error:' not in result.stdout, result.stdout
    return result.stdout


def load(path):
    return safetensors.torch.load_file(path)


def raw(tensor):
    return tensor.contiguous().view(torch.uint8).numpy().tobytes() if tensor.dim() else tensor.reshape(1).view(torch.uint8).numpy().tobytes()


def read_gguf(path):
    """Every tensor as its type and bytes."""
    return {t.name: (t.tensor_type, t.data.tobytes()) for t in gguf.GGUFReader(path).tensors}


def check_numbers(binary, work):
    every = torch.from_numpy(np.arange(65536, dtype=np.uint16).astype(np.int16))
    rng = np.random.default_rng(1)
    random = np.concatenate([
        rng.integers(0, 2 ** 32, size=1 << 20, dtype=np.uint32),
        # Close to the range of float16, where most rounding happens.
        rng.integers(100 << 23, 144 << 23, size=1 << 20, dtype=np.uint32)]).view(np.float32)
    safetensors.torch.save_file({'half': every.clone().view(torch.float16), 'brain': every.view(torch.bfloat16)}, work + '/every.safetensors')
    safetensors.torch.save_file({'x': torch.from_numpy(random.copy())}, work + '/random.safetensors')
    normal = rng.normal(size=(20000, 64)) * 10.0 ** rng.integers(-6, 6, size=(20000, 1))
    steps = rng.integers(-254, 255, size=(20000, 64)) / 2.0
    blocks = np.concatenate([normal, steps]).astype(np.float32)
    safetensors.torch.save_file({'b': torch.from_numpy(blocks)}, work + '/blocks.safetensors')
    script(binary, work,
           'convert "every.safetensors" to "wide.safetensors" type f32',
           'convert "random.safetensors" to "half.gguf" type f32',
           'convert "blocks.safetensors" to "q8.gguf" type q8_0', 'convert "blocks.safetensors" to "q4.gguf" type q4_0',
           'convert "q8.gguf" to "q8.safetensors"', 'convert "q4.gguf" to "q4.safetensors"')
    pathlib.Path(work, 'half.rules').write_text('type "x" f16\n')
    pathlib.Path(work, 'brain.rules').write_text('type "x" bf16\n')
    script(binary, work, 'convert "random.safetensors" to "half.gguf" rules "half.rules"',
           'convert "random.safetensors" to "brain.gguf" rules "brain.rules"')
    wide = load(work + '/wide.safetensors')
    pattern = np.arange(65536, dtype=np.uint16)
    assert raw(wide['half']) == pattern.view(np.float16).astype(np.float32).tobytes(), 'float16 to float32'
    assert raw(wide['brain']) == (pattern.astype(np.uint32) << 16).tobytes(), 'bfloat16 to float32'
    with np.errstate(over='ignore'):
        assert read_gguf(work + '/half.gguf')['x'][1] == random.astype(np.float16).tobytes(), 'float32 to float16'
    assert read_gguf(work + '/brain.gguf')['x'][1] == gguf.quantize(random, BF16).tobytes(), 'float32 to bfloat16'
    for name, kind in [('q8', Q8), ('q4', Q4)]:
        codes = gguf.quantize(blocks, kind)
        assert read_gguf(f'{work}/{name}.gguf')['b'] == (kind, codes.tobytes()), name
        assert raw(load(f'{work}/{name}.safetensors')['b']) == gguf.dequantize(codes, kind).tobytes(), name + ' back'


# The benchmark's model, SPEC.md section 13.


def weights(seed, stream, count):
    state = (seed * 7919 + stream * 104729) % 2147483646 + 1
    found, spread = [], 1
    for i in range(count):
        if i % 32 == 0:
            state = state * 48271 % 2147483647
            spread = 1 + state % 40
        state = state * 48271 % 2147483647
        noise = state % 1024 + state // 1024 % 1024 + state // 1048576 % 1024 - 1534
        found.append(noise * spread / 262144)
    return np.array(found, dtype=np.float32)


def rotated(array, heads):
    rows = array.shape[0]
    return array.reshape(heads, 2, rows // heads // 2, *array.shape[1:]).swapaxes(1, 2).reshape(array.shape)


def check_benchmark(binary, work, layers, width):
    result = subprocess.run([binary, str(layers), str(width), work], capture_output=True, text=True, timeout=600, check=True)
    print('  ' + result.stdout.strip())
    shapes = {'model.embed_tokens.weight': (4 * width, width)}
    for i in range(layers):
        for name, shape in [('self_attn.q_proj', (width, width)), ('self_attn.k_proj', (width // 2, width)),
                            ('self_attn.v_proj', (width // 2, width)), ('self_attn.o_proj', (width, width)),
                            ('mlp.gate_proj', (3 * width, width)), ('mlp.up_proj', (3 * width, width)),
                            ('mlp.down_proj', (width, 3 * width)), ('input_layernorm', (width,)), ('post_attention_layernorm', (width,))]:
            shapes[f'model.layers.{i}.{name}.weight'] = shape
    shapes['model.norm.weight'] = (width,)
    shapes['lm_head.weight'] = (4 * width, width)
    model = {name: weights(77, i, math.prod(shape)).reshape(shape) for i, (name, shape) in enumerate(shapes.items())}
    index = json.loads(pathlib.Path(work, 'hf/model.safetensors.index.json').read_text())
    made = {}
    for file in set(index['weight_map'].values()):
        for name, tensor in load(f'{work}/hf/{file}').items():
            assert index['weight_map'][name] == file
            made[name] = tensor.numpy()
    assert made.keys() == model.keys()
    assert all(np.array_equal(made[name], model[name]) for name in model)
    assert index['metadata']['total_size'] == sum(a.nbytes for a in model.values())

    def renamed(name):
        for a, b in [('model.embed_tokens', 'token_embd'), ('model.norm', 'output_norm'), ('lm_head', 'output'), ('model.layers', 'blk'),
                     ('self_attn.o_proj', 'attn_output'), ('self_attn.', 'attn_'), ('mlp.', 'ffn_'), ('_proj', ''),
                     ('input_layernorm', 'attn_norm'), ('post_attention_layernorm', 'ffn_norm')]:
            name = name.replace(a, b)
        return name
    expected = {}
    for name, array in model.items():
        if 'q_proj' in name or 'k_proj' in name:
            array = rotated(array, 4 if 'q_proj' in name else 2)
        expected[renamed(name)] = array
    for file, kind in [('half', None), ('q8', Q8), ('q4', Q4)]:
        found = read_gguf(f'{work}/{file}.gguf')
        assert found.keys() == expected.keys()
        for name, array in expected.items():
            if array.ndim == 1:
                data = array.tobytes()
            elif kind is None:
                data = array.astype(np.float16).tobytes()
            else:
                # q8 comes from half.gguf and q4 from the first model.
                data = gguf.quantize(array.astype(np.float16).astype(np.float32) if kind == Q8 else array, kind).tobytes()
            assert found[name][1] == data, (file, name)
    fields = gguf.GGUFReader(work + '/q4.gguf').fields
    assert fields['general.alignment'].contents() == 64
    assert fields['general.architecture'].contents() == 'llama'
    assert len(fields['tokenizer.ggml.tokens'].contents()) == 4 * width
    back = load(work + '/separate.safetensors')
    assert all(np.array_equal(back[name].numpy(), model[name]) for name in model)
    fused = load(work + '/fused.safetensors')
    for i in range(layers):
        parts = [model[f'model.layers.{i}.self_attn.{p}_proj.weight'] for p in 'qkv']
        assert np.array_equal(fused[f'h.{i}.attn.weight'].numpy(), np.concatenate(parts).T)
    # The files that the package would write from the same tensors.
    for file in ['back', 'fused', 'separate']:
        path = pathlib.Path(work, file + '.safetensors')
        with safetensors.safe_open(path, 'pt') as opened:
            metadata = opened.metadata()
        assert safetensors.torch.save(load(path), metadata) == path.read_bytes(), file


for binary in sys.argv[1:]:
    binary = str(pathlib.Path(binary).resolve())
    for check, *sizes in [(check_numbers,), (check_benchmark, 1, 32), (check_benchmark, 3, 64)]:
        with tempfile.TemporaryDirectory() as folder:
            check(binary, folder, *sizes)
        print(f'pass {check.__name__}', *sizes)
