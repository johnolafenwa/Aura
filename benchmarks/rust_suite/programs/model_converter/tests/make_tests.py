#!/usr/bin/env python3
"""Make the scripts, the input files and the expected output of the tests.

    python make_tests.py

The expected files are made with the packages gguf 0.19.0, safetensors 0.8.0,
torch 2.16.0 and numpy 2.6.0, and the expected lines from their numbers, not
with this application. The made files are kept, so that run_tests.py needs none
of these packages.
"""
import json
import math
import pathlib
import shutil
import struct
import zlib

import gguf
import numpy as np
import safetensors.torch
import torch

HERE = pathlib.Path(__file__).resolve().parent
FILES = HERE / 'files'
Q8 = gguf.GGMLQuantizationType.Q8_0
Q4 = gguf.GGMLQuantizationType.Q4_0
TYPES = {'f32': gguf.GGMLQuantizationType.F32, 'f16': gguf.GGMLQuantizationType.F16,
         'bf16': gguf.GGMLQuantizationType.BF16, 'i8': gguf.GGMLQuantizationType.I8,
         'q8_0': Q8, 'q4_0': Q4}


class Test:
    """A script and what it must print."""

    def __init__(self, name):
        self.name, self.lines, self.out = name, [], []

    def run(self, command, *expected):
        self.lines.append(command)
        self.out.append('> ' + command)
        self.out += expected

    def note(self, text):
        self.lines += ['', '# ' + text]

    def save(self):
        (HERE / (self.name + '.script')).write_text('\n'.join(self.lines).strip() + '\n')
        (HERE / (self.name + '.out')).write_text('\n'.join(self.out) + '\n')


# Tensors as (type, float32 array). The packages make the bytes.


def f32(values):
    return np.asarray(values, dtype=np.float32)


def bits(values):
    return np.asarray(values, dtype=np.uint32).view(np.float32)


def half_bits(array):
    """The 16-bit patterns of numbers as bfloat16."""
    return np.frombuffer(gguf.quantize(array, TYPES['bf16']).tobytes(), dtype=np.int16).copy()


def as_torch(kind, array):
    if kind == 'f32':
        return torch.from_numpy(array.copy())
    if kind == 'f16':
        with np.errstate(over='ignore'):
            return torch.from_numpy(array.astype(np.float16))
    if kind == 'bf16':
        return torch.from_numpy(half_bits(array.reshape(-1))).view(torch.bfloat16).reshape(array.shape)
    return torch.from_numpy(array.astype(np.int8))


def safetensors_bytes(tensors, metadata=None):
    return safetensors.torch.save({name: as_torch(*t) for name, t in tensors.items()},
                                  {'format': 'pt'} if metadata is None else metadata)


def stored(kind, array):
    """The numbers after they were stored in a type and read back."""
    if kind == 'f32':
        return array
    if kind == 'i8':
        return array.astype(np.int8).astype(np.float32)
    if kind == 'f16':
        with np.errstate(over='ignore'):
            return array.astype(np.float16).astype(np.float32)
    if kind == 'bf16':
        return (half_bits(array.reshape(-1)).view(np.uint16).astype(np.uint32) << 16).view(np.float32).reshape(array.shape)
    return gguf.dequantize(gguf.quantize(array, TYPES[kind]), TYPES[kind])


def write_gguf(path, arch, tensors, keys=lambda writer: None, alignment=None, **more):
    writer = gguf.GGUFWriter(path, arch, **more)
    keys(writer)
    if alignment is not None:
        # The writer keeps the key's place, and pads with the new alignment.
        writer.add_custom_alignment(alignment)
    for name, (kind, array) in tensors.items():
        if kind in ('f32', 'f16'):
            with np.errstate(over='ignore'):
                writer.add_tensor(name, array.astype(np.float32 if kind == 'f32' else np.float16))
        elif kind == 'i8':
            writer.add_tensor(name, array.astype(np.int8))
        else:
            data = gguf.quantize(array, TYPES[kind])
            writer.add_tensor(name, data, raw_dtype=TYPES[kind])
    writer.write_header_to_file()
    writer.write_kv_data_to_file()
    writer.write_tensors_to_file()
    writer.close()


def gguf_bytes(arch, tensors, keys=lambda writer: None, alignment=None):
    path = HERE / 'made.tmp'
    write_gguf(path, arch, tensors, keys, alignment)
    data = path.read_bytes()
    path.unlink()
    return data


# Expected lines.


def size_of(kind, shape):
    count = math.prod(shape)
    return {'f32': count * 4, 'f16': count * 2, 'bf16': count * 2, 'i8': count,
            'q8_0': count // 32 * 34, 'q4_0': count // 32 * 18}[kind]


def shape_text(shape):
    return 'x'.join(map(str, shape)) or 'scalar'


def in_file_order(tensors):
    """The order of a safetensors file that the package writes."""
    rank = {'f32': 0, 'bf16': 1, 'f16': 2, 'i8': 3}
    return dict(sorted(tensors.items(), key=lambda item: (rank[item[1][0]], item[0].encode())))


def listed(form, tensors, files=1):
    count = sum(array.size for _, array in tensors.values())
    size = sum(size_of(kind, array.shape) for kind, array in tensors.values())
    return [f'format={form} files={files} tensors={len(tensors)} elements={count} bytes={size}'] + [
        f'{name} {kind} {shape_text(array.shape)} {size_of(kind, array.shape)}'
        for name, (kind, array) in tensors.items()]


def crc(data):
    return f'{zlib.crc32(data):08x}'


def checked(files, count, sealed='no'):
    return [f'{name} bytes={len(data)} crc32={crc(data)}' for name, data in files.items()] + [
        f'ok tensors={count} files={len(files)} sealed={sealed}']


def number(value):
    return f'{value + 0.0:.5e}' if value else '0.00000e+00'


def in_order(values):
    total = 0.0
    for value in values:
        total += value
    return total


def errors_text(pairs):
    if not pairs:
        return 'rmse=- worst=- snr=-'
    squares = in_order([(a - b) ** 2 for a, b in pairs])
    signal = in_order([b * b for _, b in pairs])
    ratio = 'exact' if squares == 0 else f'{10 * math.log10(signal / squares):.2f}' if signal else '-'
    worst = max(abs(a - b) for a, b in pairs)
    return f'rmse={number(math.sqrt(squares / len(pairs)))} worst={number(worst)} snr={ratio}'


def described(tensors, reference=None):
    lines, elements, zeros = [], 0, 0
    total_squares = total_signal = worst = 0.0
    total_pairs = 0
    for name, (kind, array) in tensors.items():
        values = [float(v) for v in stored(kind, array).reshape(-1)]
        finite = [v for v in values if math.isfinite(v)]
        zero = values.count(0.0)
        span = 'min=- max=- mean=-'
        if finite:
            mean = in_order(finite) / len(finite)
            span = f'min={number(min(finite))} max={number(max(finite))} mean={number(mean)}'
        share = zero / len(values) if values else 0
        line = f'{name} {kind} {shape_text(array.shape)} {span} zeros={share:.4f} nonfinite={len(values) - len(finite)}'
        if reference:
            wanted = [float(v) for v in stored(*reference[name]).reshape(-1)]
            pairs = [(a, b) for a, b in zip(values, wanted) if math.isfinite(a) and math.isfinite(b)]
            line += ' ' + errors_text(pairs)
            total_pairs += len(pairs)
            total_squares += in_order([(a - b) ** 2 for a, b in pairs])
            total_signal += in_order([b * b for _, b in pairs])
            worst = max([worst] + [abs(a - b) for a, b in pairs])
        lines.append(line)
        elements += len(values)
        zeros += zero
    last = f'total tensors={len(tensors)} elements={elements} zeros={zeros}'
    if reference:
        ratio = 'exact' if total_squares == 0 else f'{10 * math.log10(total_signal / total_squares):.2f}'
        last += f' rmse={number(math.sqrt(total_squares / total_pairs))} worst={number(worst)} snr={ratio}'
    return lines + [last]


def converted(tensors, files, clipped=0, fallback=0):
    size = sum(len(data) for data in files.values())
    return f'tensors={len(tensors)} files={len(files)} bytes={size} clipped={clipped} fallback={fallback}'


def put(name, data):
    path = FILES / name
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data if isinstance(data, bytes) else data.encode())


# The tests.


def formats():
    """Files that the packages wrote, read and written again."""
    test = Test('formats')
    rng = np.random.default_rng(5)
    tensors = {
        'weight': ('f32', f32(rng.normal(size=(3, 5)))),
        'half': ('f16', f32(rng.normal(size=(4, 32)))),
        'brain': ('bf16', f32(rng.normal(size=(2, 2, 3)))),
        'codes': ('i8', f32(rng.integers(-128, 128, size=(6,)))),
        'one': ('f32', f32(2.5)),
        'none': ('f32', f32(np.zeros((0, 4)))),
        'größe "x"\t\x7f/\\': ('f16', f32([1, 2])),
    }
    source = safetensors_bytes(tensors, {'title': 'a "b"\n\u00fc'})
    put('mixed.safetensors', source)
    ordered = in_file_order(tensors)
    test.note('A safetensors file with every type, a scalar, an empty tensor and odd names.')
    test.run('list "mixed.safetensors"', *listed('safetensors', ordered))
    test.run('keys "mixed.safetensors"', 'keys=1', 'title str "a \\"b\\"\\nü"')
    test.run('check "mixed.safetensors"', *checked({'mixed.safetensors': source}, 7))
    test.run('stats "mixed.safetensors"', *described(ordered))
    test.run('list "mixed.safetensors" like "?o*", "{x}"', *listed('safetensors', ordered))
    test.run('list "mixed.safetensors" like "?o*"',
             *listed('safetensors', {k: v for k, v in ordered.items() if k[1:2] == 'o'}))

    test.note('A copy has the same bytes, but for the format key that is added.')
    test.run('convert "mixed.safetensors" to "copy.safetensors" rules "unformat.rules"',
             converted(tensors, {'': source}))
    put('unformat.rules', 'unset "format"\n')
    test.run('check "copy.safetensors"', *checked({'copy.safetensors': source}, 7))

    def keys(writer):
        writer.add_type('model')
        writer.add_name('Tiny')
        writer.add_uint8('a.u8', 255)
        writer.add_int8('a.i8', -128)
        writer.add_uint16('a.u16', 65535)
        writer.add_int16('a.i16', -3)
        writer.add_uint32('a.u32', 4294967295)
        writer.add_int32('a.i32', -2147483648)
        writer.add_float32('a.f32', 0.1)
        writer.add_uint64('a.u64', 2 ** 64 - 1)
        writer.add_int64('a.i64', -2 ** 63)
        writer.add_float64('a.f64', -1.5e-300)
        writer.add_bool('a.yes', True)
        writer.add_bool('a.no', False)
        writer.add_array('a.texts', ['x', 'ä b', '', 'y', 'z'])
        writer.add_array('a.numbers', [1, -2, 3])
        writer.add_array('a.reals', [0.5, 2.0])
        writer.add_string('a.long', 'é' * 61)

    blocks = {
        'full': ('f32', f32(rng.normal(size=(2, 3, 32)))),
        'eight': ('q8_0', f32(rng.normal(size=(3, 64)))),
        'four': ('q4_0', f32(rng.normal(size=(3, 32)))),
        'half': tensors['half'],
        'brain': ('bf16', f32(rng.normal(size=(5, 1)))),
        'codes': tensors['codes'],
    }
    model = gguf_bytes('test', blocks, keys)
    put('mixed.gguf', model)
    test.note('A GGUF file with every type of tensor and of value.')
    test.run('list "mixed.gguf"', *listed('gguf', blocks))
    test.run('keys "mixed.gguf"', 'keys=19',
             'general.architecture str "test"', 'general.type str "model"', 'general.name str "Tiny"',
             'a.u8 u8 255', 'a.i8 i8 -128', 'a.u16 u16 65535', 'a.i16 i16 -3', 'a.u32 u32 4294967295',
             'a.i32 i32 -2147483648', f'a.f32 f32 {float(np.float32(0.1)):.6e}',
             'a.u64 u64 18446744073709551615', 'a.i64 i64 -9223372036854775808', 'a.f64 f64 -1.500000e-300',
             'a.yes bool true', 'a.no bool false', 'a.texts str[5] "x", "ä b", "", "y", ...',
             'a.numbers i32[3] 1, -2, 3', 'a.reals f32[2] 5.000000e-01, 2.000000e+00',
             'a.long str "' + 'é' * 60 + '"...')
    test.run('check "mixed.gguf"', *checked({'mixed.gguf': model}, 6))
    test.run('stats "mixed.gguf"', *described(blocks))

    test.note('GGUF to GGUF keeps the bytes. The type of most numbers is added.')
    def more(writer):
        keys(writer)
        writer.add_file_type(0)
        writer.add_quantization_version(2)
    again = gguf_bytes('test', blocks, more)
    test.run('convert "mixed.gguf" to "copy.gguf"', converted(blocks, {'': again}))
    test.run('check "copy.gguf"', *checked({'copy.gguf': again}, 6))
    test.note('To safetensors: blocks become f32.')
    plain = {name: ('f32' if kind[0] == 'q' else kind, stored(kind, array)) for name, (kind, array) in blocks.items()}
    data = safetensors_bytes(plain)
    test.run('convert "mixed.gguf" to "plain.safetensors"', converted(plain, {'': data}))
    test.run('check "plain.safetensors"', *checked({'plain.safetensors': data}, 6))
    test.run('keys "plain.safetensors"', 'keys=1', 'format str "pt"')
    test.note('An alignment of 256 and a new name.')
    def aligned(writer):
        keys(writer)
        writer.add_file_type(0)
        writer.add_quantization_version(2)
    wide = gguf_bytes('test', blocks, aligned, 256)
    wide = wide.replace(struct.pack('<Q', 4) + b'Tiny', struct.pack('<Q', 4) + b'Wide')
    test.run('convert "mixed.gguf" to "wide.gguf" align 256 name "Wide"', converted(blocks, {'': wide}))
    test.run('check "wide.gguf"', *checked({'wide.gguf': wide}, 6))
    test.run('convert "wide.gguf" to "narrow.gguf" name "Tiny"', converted(blocks, {'': again}))
    test.run('check "narrow.gguf"', *checked({'narrow.gguf': again}, 6))
    test.save()


def numbers():
    """The rounding of every conversion."""
    test = Test('numbers')
    rng = np.random.default_rng(11)
    # Around every border of float16 and bfloat16, and special numbers.
    edges = []
    for exponent in list(range(98, 120)) + [126, 127, 141, 142, 143, 254]:
        for fraction in [0, 1, 0xFFF, 0x1000, 0x1001, 0x7FFF, 0x8000, 0x8001, 0x17FFF, 0x18000,
                         0x3000, 0x5000, 0x7FE000, 0x7FEFFF, 0x7FF000, 0x7FFFFF]:
            edges += [exponent << 23 | fraction, 1 << 31 | exponent << 23 | fraction]
    edges += [0, 1 << 31, 1, 0x7FFFFF, 0x80000001, 0x7F800000, 0xFF800000, 0x7FC00000, 0xFFC00001,
              0x7F800001, 0x7FBFFFFF, 0xFFFFFFFF]
    edges += [0] * (-len(edges) % 32)
    special = bits(edges).reshape(-1, 32)
    put('edges.safetensors', safetensors_bytes({'edges': ('f32', special)}))
    test.note('Numbers next to every border, infinities and NaN.')
    for kind, clipped in [('f16', None), ('bf16', None)]:
        made = {'edges': (kind, special)}
        back = stored(kind, special)
        finite = np.isfinite(special)
        clipped = int((finite & ~np.isfinite(back)).sum())
        data = safetensors_bytes(made)
        test.run(f'convert "edges.safetensors" to "{kind}.safetensors" type {kind}', converted(made, {'': data}, clipped))
        test.run(f'check "{kind}.safetensors"', *checked({f'{kind}.safetensors': data}, 1))
        wide = safetensors_bytes({'edges': ('f32', back)})
        test.run(f'convert "{kind}.safetensors" to "{kind}_back.safetensors" type f32', converted(made, {'': wide}))
        test.run(f'check "{kind}_back.safetensors"', *checked({f'{kind}_back.safetensors': wide}, 1))
        test.run(f'stats "{kind}.safetensors"', *described(made))
    test.run('stats "edges.safetensors"', *described({'edges': ('f32', special)}))
    put('nan_block.safetensors', safetensors_bytes({'x': ('f32', f32([[1] * 64, [1] * 63 + [np.nan]]))}))
    test.run('convert "nan_block.safetensors" to "bad.gguf" type q8_0',
             'error: range: x: has a number that is not finite')
    test.run('list "bad.gguf"', 'error: io: bad.gguf')

    test.note('To int8: the nearest, ties to even, clamped. NaN gives 0.')
    # Reasoned: 0.5 -> 0, 1.5 -> 2, 2.5 -> 2, 127.5 -> 128 -> 127, -128.5 -> -128.
    whole = f32([0.5, 1.5, 2.5, -0.5, -1.5, -2.5, 126.5, 127.4, 127.5, 300, -128, -128.5, -128.51, -1e30,
                 np.inf, -np.inf, np.nan, 0.49999997, 0.50000006, 7]).reshape(4, 5)
    codes = f32([0, 2, 2, 0, -2, -2, 126, 127, 127, 127, -128, -128, -128, -128, 127, -128, 0, 0, 1, 7]).reshape(4, 5)
    put('codes.safetensors', safetensors_bytes({'w': ('f32', whole)}))
    data = safetensors_bytes({'w': ('i8', codes)})
    test.run('convert "codes.safetensors" to "whole8.safetensors" type i8', converted({'w': 0}, {'': data}, 7))
    test.run('check "whole8.safetensors"', *checked({'whole8.safetensors': data}, 1))

    test.note('Blocks: random numbers, equal furthest numbers, zeros and tiny numbers.')
    rows = [rng.normal(size=32) * 10.0 ** rng.integers(-6, 6) for _ in range(40)]
    rows += [np.zeros(32), -np.zeros(32), np.ones(32), -np.ones(32), np.tile([1.0, -1.0], 16), np.tile([-1.0, 1.0], 16)]
    rows += [np.arange(32) - 16, np.arange(32) * 0.5, np.full(32, 1e-7), np.eye(32)[7] * -3]
    rows += [(rng.integers(-254, 255, size=32) / 2) for _ in range(12)]
    rows += [np.append(rng.integers(-15, 16, size=31) / 2, -8) for _ in range(12)]
    rows += [np.append(rng.integers(-253, 254, size=31) / 2, 127) for _ in range(12)]
    blocks = f32(rows)
    source = {'b.weight': ('f32', blocks), 'b.bias': ('f32', blocks[0]), 'odd.weight': ('f32', f32(rng.normal(size=(2, 33))))}
    put('blocks.safetensors', safetensors_bytes(source))
    for kind, code in [('q8_0', 7), ('q4_0', 2)]:
        made = {'b.bias': source['b.bias'], 'b.weight': (kind, blocks), 'odd.weight': ('f16', source['odd.weight'][1])}
        def keys(writer):
            writer.add_type('model')
            writer.add_file_type(code)
            writer.add_quantization_version(2)
        data = gguf_bytes('custom', made, keys)
        test.run(f'convert "blocks.safetensors" to "{kind}.gguf" type {kind}', converted(made, {'': data}, 0, 1))
        test.run(f'check "{kind}.gguf"', *checked({f'{kind}.gguf': data}, 3))
        reference = {name: ('f32', array) for name, (_, array) in made.items()}
        test.run(f'stats "{kind}.gguf" against "blocks.safetensors"', *described(made, reference))
        back = {name: ('f32', stored(*pair)) for name, pair in made.items()}
        data = safetensors_bytes(back)
        test.run(f'convert "{kind}.gguf" to "{kind}.safetensors" type f32', converted(made, {'': data}))
        test.run(f'check "{kind}.safetensors"', *checked({f'{kind}.safetensors': data}, 3))
    test.note('A scale without a finite inverse: the package leaves these codes open, SPEC.md says 0.')
    put('small.safetensors', safetensors_bytes({'x': ('f32', f32([[1e-40] * 32]))}))
    for kind, code, block in [('q8_0', 7, bytes(34)), ('q4_0', 2, b'\0\x80' + b'\x88' * 16)]:
        def small(writer):
            writer.add_type('model')
            writer.add_file_type(code)
            writer.add_quantization_version(2)
        data = gguf_bytes('custom', {'x': (kind, f32(np.zeros((1, 32))))}, small)
        at = -64 if kind == 'q8_0' else -32
        data = data[:at] + block + bytes(-at - len(block))
        test.run(f'convert "small.safetensors" to "small.gguf" type {kind}', converted({'x': 0}, {'': data}))
        test.run('check "small.gguf"', *checked({'small.gguf': data}, 1))
    put('large.safetensors', safetensors_bytes({'x': ('f32', f32([[1e9] * 32]))}))
    test.run('convert "large.safetensors" to "large.gguf" type q4_0',
             'error: range: x: is too large for a float16 scale')
    test.save()


def rules():
    """Every rule, with results from numpy, and every error of a rule."""
    test = Test('rules')
    # Whole numbers, each once, so that a wrong place shows.
    def block(start, *shape):
        return ('f32', f32(np.arange(start, start + math.prod(shape))).reshape(shape))
    source = {
        'layers.0.q': block(0, 8, 6), 'layers.0.k': block(100, 4, 6), 'layers.0.v': block(200, 4, 6),
        'layers.1.q': block(300, 8, 6), 'layers.1.k': block(400, 4, 6), 'layers.1.v': block(500, 4, 6),
        'cube': block(1000, 2, 3, 4), 'norm.0': block(2000, 5), 'norm.1': block(2100, 5), 'extra': block(3000, 2),
    }
    put('layers.safetensors', safetensors_bytes(source))
    put('sizes.json', '{"kv": 4, "heads": 2, "list": [1], "nested": {"kv": 9}}\n')
    x = {name: array for name, (_, array) in source.items()}

    def rotated(array, heads):
        # From convert_hf_to_gguf.py of llama.cpp.
        rows = array.shape[0]
        return array.reshape(heads, 2, rows // heads // 2, *array.shape[1:]).swapaxes(1, 2).reshape(array.shape)

    def check(name, text, expected, report=None):
        put(name + '.rules', text)
        made = {key: ('f32', np.ascontiguousarray(array)) for key, array in expected.items()}
        data = safetensors_bytes(made)
        options = f'rules "{name}.rules" config "sizes.json"'
        if report:
            total = f'tensors={len(made)} files=1 bytes={len(data)} fallback=0'
            lines = [f'  {key} f32 {shape_text(made[key][1].shape)} <- {origin}' for key, origin in report.items()]
            test.run(f'plan "layers.safetensors" to "{name}.safetensors" {options}',
                     f'file {name}.safetensors {len(data)}', *lines, total)
        test.run(f'convert "layers.safetensors" to "{name}.safetensors" {options}', converted(made, {'': data}))
        test.run(f'check "{name}.safetensors"', *checked({f'{name}.safetensors': data}, len(made)))

    fused = {f'h.{i + 1}.qkv': np.concatenate([x[f'layers.{i}.{p}'] for p in 'qkv']).T for i in range(2)}
    order = ['cube', 'extra', 'layers.0.k', 'layers.0.q', 'layers.0.v', 'layers.1.k', 'layers.1.q', 'layers.1.v', 'norm.0', 'norm.1']
    test.note('Join, transpose, stack, slice, split, unstack and rotary in one file.')
    check('fuse', '''# Fused weights, with numbers that start at 1.
join "layers.{n:d}.q", "layers.{n}.k", "layers.{n}.v" axis 0 into "h.{n+1}.qkv"
transpose "h.*"   # all axes
stack "norm.{i:d}" by i into "norms"
transpose "cube" order 2, 0, 1
drop "extra"
maybe drop "nothing.*"
''', {**fused, 'norms': np.stack([x['norm.0'], x['norm.1']]), 'cube': x['cube'].transpose(2, 0, 1)}, {
        'cube': 'transpose(cube)',
        'h.1.qkv': 'transpose(join(0, layers.0.q, layers.0.k, layers.0.v))',
        'h.2.qkv': 'transpose(join(0, layers.1.q, layers.1.k, layers.1.v))',
        'norms': 'stack(norm.0, norm.1)'})
    test.note('Back from the fused file.')
    put('apart.rules', '''transpose "h.{n:d}.qkv"
split "h.{n:d}.qkv" axis 0 into "layers.{n-1}.q" size 8, "layers.{n-1}.k" size config "kv", "layers.{n-1}.v" size config "kv"
unstack "norms" into "norm.{index}"
transpose "cube" order 1, 2, 0
''')
    back = {k: v for k, v in source.items() if k != 'extra'}
    data = safetensors_bytes(back)
    test.run('convert "fuse.safetensors" to "apart.safetensors" rules "apart.rules" config "sizes.json"',
             converted(back, {'': data}))
    test.run('check "apart.safetensors"', *checked({'apart.safetensors': data}, 9))
    test.run('diff "apart.safetensors" "layers.safetensors"',
             'only in second: extra', 'same=9 different=0 only_first=0 only_second=1 keys=0')

    test.note('Layouts on top of layouts.')
    turned = rotated(x['layers.0.q'], 2)
    joined = np.concatenate([x['layers.0.k'], x['layers.0.v']])
    mixed = rotated(joined, 2)[1:7].T
    check('deep', '''keep "layers.0.?", "cube"
rotary "layers.0.q" heads config "heads"
join "layers.0.k", "layers.0.v" axis 0 into "kv"
rotary "kv" heads 2
slice "kv" axis 0 from 1 to 7
transpose "kv"
split "kv" axis 1 into "left", "right"
unstack "cube" into "cube.{index}"
slice "cube.1" axis 1 from 1 to 3
''', {'layers.0.q': turned, 'left': mixed[:, :3], 'right': mixed[:, 3:], 'cube.0': x['cube'][0], 'cube.1': x['cube'][1][:, 1:3]}, {
        'cube.0': 'pick(cube, 0)',
        'cube.1': 'slice(pick(cube, 1), 1, 1:3)',
        'left': 'slice(transpose(slice(rotary(join(0, layers.0.k, layers.0.v), 2), 0, 1:7)), 1, 0:3)',
        'right': 'slice(transpose(slice(rotary(join(0, layers.0.k, layers.0.v), 2), 0, 1:7)), 1, 3:6)',
        'layers.0.q': 'rotary(layers.0.q, 2)'})
    check('undo', 'keep "layers.0.q"\nrotary "*" heads 2\nrotary "*" heads 2 undo\n', {'layers.0.q': x['layers.0.q']})
    check('names', r'''keep "layers.*"
rename "layers.{n:d}.{part}" to "{part}/{n+10}.{n}"
rename "k/{a}.0" to "a\\*{a}"
drop "a\\**"
drop "v/*"
rename "q/1?.{n:d}" to "\"{n}\""
''', {'"0"': x['layers.0.q'], '"1"': x['layers.1.q'], 'k/11.1': x['layers.1.k']})
    test.note('The first rule that is wrong stops the conversion.')
    bad = [
        ('rename "x*" to "y"', 'matches nothing'),
        ('rename "norm.*" to "norm"', 'repeated tensor norm'),
        ('rename "layers.{n:d}.q" to "l.{n-1}"', 'bad name for layers.0.q'),
        ('rename "{x}" to "{x+1}"', 'bad name for cube'),
        ('slice "norm.0" axis 1 from 0 to 1', 'no axis 1 in norm.0'),
        ('slice "norm.0" axis 0 from 3 to 2', 'bad range for norm.0'),
        ('slice "norm.0" axis 0 from 3 to 6', 'bad range for norm.0'),
        ('transpose "cube" order 1, 0', 'bad order for cube'),
        ('split "norm.0" axis 0 into "a", "b"', 'norm.0 cannot be split'),
        ('split "norm.0" axis 0 into "a" size 3, "b" size 1', 'norm.0 cannot be split'),
        ('split "norm.0" axis 0 into "a" size 3, "b" size 3', 'norm.0 cannot be split'),
        ('rotary "norm.0" heads 1', 'norm.0 cannot be rotated'),
        ('rotary "extra" heads 0', 'extra cannot be rotated'),
        ('join "layers.{n:d}.q", "layers.{n}.w" axis 0 into "l.{n}"', 'no tensor layers.0.w'),
        ('join "layers.{n:d}.q", "layers.{n}.q" axis 0 into "l.{n}"', 'no tensor layers.0.q'),
        ('join "layers.{n:d}.q", "layers.{n}.k" axis 1 into "l.{n}"', 'layers.0.k does not fit layers.0.q'),
        ('stack "layers.{n:d}.{p}" by n into "l"', 'bad numbers for l'),
        ('stack "layers.1.{p}" by p into "l"', 'bad numbers for l'),
    ]
    for i, (line, reason) in enumerate(bad):
        put(f'bad{i:02}.rules', f'maybe drop "nothing"\n{line}\n')
        test.run(f'plan "layers.safetensors" to "x.safetensors" rules "bad{i:02}.rules"',
                 f'error: rule: bad{i:02}.rules line 2: {reason}')
    test.note('Lines that break the grammar, all in the place of line 1.')
    wrong = ['rename "a"', 'rename "a" to "{b}"', 'rename "a{" to "b"', 'rename "a}" to "b"', 'rename "{1}" to "b"', 'drop a',
             'drop "a" "b"', 'keep "a",', 'transpose "a" order 0, 2', 'transpose "a" order 0, 0', 'slice "a" axis 8 from 0 to 1',
             'slice "a" axis 0 from -1 to 1', 'split "a" axis 0 into "b" size 1, "c"', 'join "a" axis 0 into "b"',
             'stack "a.{n}" by m into "b"', 'stack "a.{n}" by n into "b.{n}"', 'unstack "{index}" into "b"', 'type "a" f64',
             'set "k" u8 256', 'set "k" i8 -129', 'set "k" u32 -1', 'set "k" f64 1.0', 'set "k" str 5', 'set "k" bool 1',
             'move "a"', 'maybe', 'drop "a', r'drop "\x"', 'drop "a" ; "b"', 'set "k" f32 1.', 'set "k" u32 1.5']
    for i, line in enumerate(wrong):
        put(f'wrong{i:02}.rules', line + '\n')
        test.run(f'plan "layers.safetensors" to "x.safetensors" rules "wrong{i:02}.rules"',
                 f'error: syntax: wrong{i:02}.rules line 1')
    test.note('Values of the config that a rule cannot use.')
    for key in ['none', 'list', 'nested']:
        put(f'config_{key}.rules', f'slice "cube" axis 0 from 0 to config "{key}"\n')
        test.run(f'plan "layers.safetensors" to "x.safetensors" rules "config_{key}.rules" config "sizes.json"',
                 f'error: config: {key}')
    test.run('plan "layers.safetensors" to "x.safetensors" rules "config_none.rules"', 'error: config: none')
    test.run('plan "layers.safetensors" to "x.safetensors" rules "missing.rules"', 'error: io: missing.rules')
    test.note('What a format cannot hold.')
    put('blocks.rules', 'type "cube" q8_0\n')
    test.run('plan "layers.safetensors" to "x.safetensors" rules "blocks.rules"',
             'error: plan: cube: safetensors cannot hold q8_0')
    test.run('plan "layers.safetensors" to "x.gguf" rules "blocks.rules"', 'error: plan: cube: shape 2x3x4 does not fit q8_0')
    put('long.rules', 'rename "cube" to "' + 'c' * 64 + '"\n')
    test.run('plan "layers.safetensors" to "x.gguf" rules "long.rules"', f'error: plan: {"c" * 64}: name is too long')
    put('reserved.rules', 'rename "cube" to "__metadata__"\n')
    test.run('plan "layers.safetensors" to "x.safetensors" rules "reserved.rules"',
             'error: plan: __metadata__: name is reserved')
    put('five.rules', 'keep "cube"\nrename "cube" to "c.0"\nstack "c.{n:d}" by n into "c.0"\nstack "c.{n:d}" by n into "c.0"\n')
    test.run('plan "layers.safetensors" to "x.gguf" rules "five.rules"', 'error: plan: c.0: has too many dimensions')
    put('number.rules', 'set "a" u32 5\n')
    test.run('plan "layers.safetensors" to "x.safetensors" rules "number.rules"', 'error: plan: a: safetensors holds only text')
    put('split.rules', 'unset "split.count"\n')
    test.run('plan "layers.safetensors" to "x.gguf" rules "split.rules"', 'error: plan: split.count: key is reserved')
    test.run('plan "layers.safetensors" to "x.safetensors" name "y"', 'error: plan: x.safetensors: name needs gguf')
    test.run('plan "layers.safetensors" to "x.bin"', 'error: unsupported: x.bin: unknown format')
    test.save()


def metadata():
    """Configs and tokenizers in the layout of Hugging Face."""
    test = Test('metadata')
    source = {'t': ('f32', f32(np.arange(64).reshape(2, 32)))}
    put('t.safetensors', safetensors_bytes(source))

    def check(name, options, arch, keys, tensors=source):
        data = gguf_bytes(arch, tensors, keys)
        test.run(f'convert "t.safetensors" to "{name}.gguf" {options}', converted(tensors, {'': data}))
        test.run(f'check "{name}.gguf"', *checked({f'{name}.gguf': data}, 1))

    put('llama/config.json', json.dumps({
        'architectures': ['LlamaForCausalLM'], 'model_type': 'llama', '_name_or_path': 'org/Tiny "7"', 'hidden_size': 32,
        'intermediate_size': 88, 'max_position_embeddings': 512, 'num_attention_heads': 4, 'num_hidden_layers': 3,
        'num_key_value_heads': 2, 'rms_norm_eps': 1e-6, 'rope_theta': 500000.0, 'vocab_size': 12, 'bos_token_id': 0,
        'eos_token_id': [7, 1], 'pad_token_id': None, 'rope_scaling': {'type': 'linear', 'factor': 2.5}}, indent=2))
    put('llama/tokenizer.json', json.dumps({
        'version': '1.0', 'added_tokens': [
            {'id': 0, 'content': '<s>', 'special': True}, {'id': 1, 'content': '</s>', 'special': True},
            {'id': 9, 'content': '<extra>', 'special': False}],
        'model': {'type': 'BPE', 'vocab': {'<s>': 0, '</s>': 1, 'a': 2, 'b': 3, 'Ġa': 4, 'ab': 5, 'é😀': 7},
                  'merges': ['a b', 'Ġ a']}}, ensure_ascii=True))
    put('llama/tokenizer_config.json', json.dumps({
        'add_bos_token': True, 'add_eos_token': False, 'bos_token': '<s>', 'unk_token': None,
        'eos_token': {'content': '</s>', 'lstrip': False}, 'chat_template': '{% if x %}\n{{ "é" }}{% endif %}'}))

    def llama(writer):
        writer.add_type('model')
        writer.add_name('org/Tiny "7"')
        writer.add_block_count(3)
        writer.add_context_length(512)
        writer.add_embedding_length(32)
        writer.add_feed_forward_length(88)
        writer.add_head_count(4)
        writer.add_head_count_kv(2)
        writer.add_rope_freq_base(500000.0)
        writer.add_layer_norm_rms_eps(1e-6)
        writer.add_vocab_size(12)
        writer.add_rope_dimension_count(8)
        writer.add_rope_scaling_type(gguf.RopeScalingType.LINEAR)
        writer.add_rope_scaling_factor(2.5)

    def words(writer):
        writer.add_tokenizer_model('gpt2')
        writer.add_tokenizer_pre('smaug')
        writer.add_token_list(['<s>', '</s>', 'a', 'b', 'Ġa', 'ab', '[PAD6]', 'é😀', '[PAD8]', '<extra>', '[PAD10]', '[PAD11]'])
        writer.add_token_types([3, 3, 1, 1, 1, 1, 5, 1, 5, 4, 5, 5])
        writer.add_token_merges(['a b', 'Ġ a'])
        writer.add_bos_token_id(0)
        writer.add_eos_token_id(1)
        writer.add_add_bos_token(True)
        writer.add_add_eos_token(False)
        writer.add_chat_template('{% if x %}\n{{ "é" }}{% endif %}')

    def both(writer):
        llama(writer)
        words(writer)
        writer.add_file_type(7)
        writer.add_quantization_version(2)
        writer.add_float32('extra.x', -0.25)
        writer.add_int16('extra.y', -300)
        writer.add_bool('extra.z', True)

    put('extra.rules', '''type "t" q8_0
set "extra.x" f32 -2.5e-1
set "extra.y" i16 -300
set "extra.z" bool true
set "extra.gone" str "x"
unset "extra.gone"
''')
    test.note('A Llama config, a tokenizer with gaps and keys from rules.')
    check('llama', 'config "llama/config.json" tokenizer "llama/tokenizer.json" pre "smaug" rules "extra.rules"', 'llama',
          both, {'t': ('q8_0', source['t'][1])})

    def scaled(writer):
        llama(writer)
        writer.add_file_type(0)
    check('plain', 'config "llama/config.json"', 'llama', scaled)

    put('mixtral.json', json.dumps({
        'model_type': 'mixtral', 'hidden_size': 64, 'intermediate_size': 100, 'max_position_embeddings': 32768,
        'num_attention_heads': 8, 'num_hidden_layers': 2, 'rms_norm_eps': 1e-05, 'vocab_size': 1000, 'head_dim': 16,
        'num_local_experts': 8, 'num_experts_per_tok': 2, 'rope_scaling': None}))

    def mixtral(writer):
        writer.add_type('model')
        writer.add_name('mix')
        writer.add_block_count(2)
        writer.add_context_length(32768)
        writer.add_embedding_length(64)
        writer.add_feed_forward_length(100)
        writer.add_head_count(8)
        writer.add_head_count_kv(8)
        writer.add_layer_norm_rms_eps(1e-05)
        writer.add_expert_count(8)
        writer.add_expert_used_count(2)
        writer.add_vocab_size(1000)
        writer.add_rope_dimension_count(16)
        writer.add_file_type(1)
    check('mixtral', 'config "mixtral.json" name "mix" type f16', 'llama', mixtral, {'t': ('f16', source['t'][1])})

    put('qwen.json', json.dumps({
        'model_type': 'qwen2', 'hidden_size': 64, 'intermediate_size': 100, 'max_position_embeddings': 128,
        'num_attention_heads': 4, 'num_key_value_heads': 1, 'num_hidden_layers': 2, 'rms_norm_eps': 1e-06, 'rope_theta': 1000000,
        'vocab_size': 1000}))

    def qwen(writer):
        writer.add_type('model')
        writer.add_block_count(2)
        writer.add_context_length(128)
        writer.add_embedding_length(64)
        writer.add_feed_forward_length(100)
        writer.add_head_count(4)
        writer.add_head_count_kv(1)
        writer.add_rope_freq_base(1000000)
        writer.add_layer_norm_rms_eps(1e-06)
        writer.add_vocab_size(1000)
        writer.add_file_type(32)
    check('qwen', 'config "qwen.json" type bf16', 'qwen2', qwen, {'t': ('bf16', source['t'][1])})

    put('gpt2/config.json', json.dumps({
        'model_type': 'gpt2', 'n_layer': 2, 'n_positions': 1024, 'n_embd': 48, 'n_head': 3, 'n_inner': None,
        'layer_norm_epsilon': 1e-05, 'vocab_size': 4, 'bos_token_id': 3, 'eos_token_id': 3}))
    put('gpt2/tokenizer.json', json.dumps({'model': {'type': 'BPE', 'vocab': {'x': 1, 'y': 0, 'z': 2, '<|end|>': 3},
                                                     'merges': [['a b', 'c']]}}))

    def gpt2(writer):
        writer.add_type('model')
        writer.add_block_count(2)
        writer.add_context_length(1024)
        writer.add_embedding_length(48)
        writer.add_feed_forward_length(192)
        writer.add_head_count(3)
        writer.add_layer_norm_eps(1e-05)
        writer.add_tokenizer_model('gpt2')
        writer.add_tokenizer_pre('default')
        writer.add_token_list(['y', 'x', 'z', '<|end|>'])
        writer.add_token_types([1, 1, 1, 1])
        writer.add_token_merges(['aĠb c'])
        writer.add_bos_token_id(3)
        writer.add_eos_token_id(3)
        writer.add_file_type(0)
    check('gpt2', 'config "gpt2/config.json" tokenizer "gpt2/tokenizer.json"', 'gpt2', gpt2)

    def named(writer):
        writer.add_type('model')
        writer.add_name('n')
    check('int8', 'type i8 arch "own" name "n"', 'own', named, {'t': ('i8', source['t'][1])})

    test.note('Configs that cannot be used.')
    good = json.loads((FILES / 'llama/config.json').read_text())
    cases = [
        ({'model_type': 'bert'}, 'unsupported: model type bert'),
        ({'model_type': 5}, 'config: model_type'),
        ({'hidden_size': None}, 'config: hidden_size'),
        ({'hidden_size': -5}, 'config: hidden_size'),
        ({'hidden_size': 2.5}, 'config: hidden_size'),
        ({'num_attention_heads': 0}, 'config: num_attention_heads'),
        ({'rms_norm_eps': 'x'}, 'config: rms_norm_eps'),
        ({'rope_scaling': {'type': 'yarn', 'factor': 2}}, 'unsupported: rope scaling yarn'),
        ({'rope_scaling': {'rope_type': 'linear'}}, 'config: rope_scaling'),
    ]
    for i, (change, reason) in enumerate(cases):
        put(f'cfg{i}.json', json.dumps({**good, **change}))
        test.run(f'plan "t.safetensors" to "x.gguf" config "cfg{i}.json"', f'error: {reason}')
    put('broken.json', '{"a": 1,}')
    put('list.json', '[1]')
    test.run('plan "t.safetensors" to "x.gguf" config "broken.json"', 'error: corrupt: broken.json: bad json')
    test.run('plan "t.safetensors" to "x.gguf" config "list.json"', 'error: corrupt: list.json: bad json')
    test.note('Tokenizers that cannot be used.')
    vocab = {'type': 'BPE', 'vocab': {'a': 0}, 'merges': []}
    cases = [
        ({}, 'corrupt: {}: bad model'),
        ({'model': {**vocab, 'type': 'Unigram'}}, 'unsupported: {}: tokenizer Unigram'),
        ({'model': {**vocab, 'vocab': {'a': 0, 'b': 0}}}, 'corrupt: {}: bad vocab'),
        ({'model': {**vocab, 'vocab': {'a': -1}}}, 'corrupt: {}: bad vocab'),
        ({'model': {**vocab, 'merges': [['a']]}}, 'corrupt: {}: bad merges'),
        ({'model': vocab, 'added_tokens': [{'id': 1}]}, 'corrupt: {}: bad added tokens'),
        ({'model': vocab, 'added_tokens': [{'id': 1, 'content': 'a'}]}, 'corrupt: {}: bad vocab'),
    ]
    for i, (value, reason) in enumerate(cases):
        name = f'words{i}/tokenizer.json'
        put(name, json.dumps(value))
        test.run(f'plan "t.safetensors" to "x.gguf" tokenizer "{name}"', 'error: ' + reason.format(name))
    put('small.json', json.dumps({**good, 'vocab_size': 9}))
    test.run('plan "t.safetensors" to "x.gguf" config "small.json" tokenizer "llama/tokenizer.json"', 'error: config: vocab_size')
    test.save()


def files():
    """Models in several files, made with the packages, and checksums."""
    test = Test('files')
    rng = np.random.default_rng(3)
    tensors = {f't{i}': ('f32', f32(rng.normal(size=(2, 32)))) for i in range(5)}
    tensors['tiny'] = ('f32', f32([1, 2, 3]))
    whole = safetensors_bytes(tensors)
    put('whole.safetensors', whole)

    # 256 bytes each and 12, so 512 holds two.
    groups = [['t0', 't1'], ['t2', 't3'], ['t4', 'tiny']]
    names = [f'out/m-{i + 1:05}-of-00003.safetensors' for i in range(3)]
    parts = {name: safetensors_bytes({t: tensors[t] for t in group}) for name, group in zip(names, groups)}
    index = json.dumps({'metadata': {'total_size': 1292}, 'weight_map': {
        t: name[4:] for name, group in zip(names, groups) for t in group}}, indent=2, sort_keys=True) + '\n'
    test.note('Safetensors in three files, with an index.')
    put('out/keep.txt', 'the folder is there\n')
    test.run('plan "whole.safetensors" to "out/m.safetensors" shard 512',
             *[line for name, group in zip(names, groups) for line in
               [f'file {name} {len(parts[name])}'] + [f'  {t} f32 {shape_text(tensors[t][1].shape)} <- {t}' for t in group]],
             f'tensors=6 files=3 bytes={sum(map(len, parts.values()))} fallback=0')
    test.run('convert "whole.safetensors" to "out/m.safetensors" shard 512', converted(tensors, parts))
    test.run('list "out/m.safetensors.index.json"', *listed('safetensors', tensors, 3))
    test.run('check "out/m.safetensors.index.json"', *checked(parts, 6))
    test.run('diff "out/m.safetensors.index.json" "whole.safetensors"',
             'same=6 different=0 only_first=0 only_second=0 keys=0')
    test.run('convert "out/m.safetensors.index.json" to "again.safetensors"', converted(tensors, {'': whole}))
    test.run('check "again.safetensors"', *checked({'again.safetensors': whole}, 6))
    put('expected/out/m.safetensors.index.json', index)

    test.note('GGUF in several files, as GGUFWriter divides them.')
    folder = HERE / 'made'
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir()

    def keys(writer):
        writer.add_type('model')
        writer.add_file_type(0)
    write_gguf(folder / 'g.gguf', 'custom', tensors, keys, split_max_size=512)
    made = {path.name: path.read_bytes() for path in sorted(folder.glob('*.gguf'))}
    shutil.rmtree(folder)
    assert len(made) == 3
    single = gguf_bytes('custom', tensors, keys)
    test.run('convert "whole.safetensors" to "g.gguf" shard 512', converted(tensors, made))
    test.run('check "g-00001-of-00003.gguf"', *checked(made, 6))
    test.run('list "g-00001-of-00003.gguf"', *listed('gguf', tensors, 3))
    test.run('convert "g-00001-of-00003.gguf" to "joined.gguf"', converted(tensors, {'': single}))
    test.run('check "joined.gguf"', *checked({'joined.gguf': single}, 6))
    test.run('list "g-00002-of-00003.gguf"', 'error: corrupt: g-00002-of-00003.gguf: bad split')
    put('part/p-00001-of-00003.gguf', made['g-00001-of-00003.gguf'])
    test.run('list "part/p-00001-of-00003.gguf"', 'error: io: part/p-00002-of-00003.gguf')
    put('part/p.gguf', made['g-00001-of-00003.gguf'])
    test.run('list "part/p.gguf"', 'error: corrupt: part/p.gguf: bad split')

    test.note('A shard of one byte puts every tensor in its own file.')
    alone = [safetensors_bytes({t: tensors[t]}) for t in tensors]
    test.run('convert "whole.safetensors" to "alone.safetensors" shard 1', converted(tensors, dict(enumerate(alone))))

    test.note('Indexes that do not agree with the files.')
    put('ix/a.safetensors', safetensors_bytes({'a': tensors['tiny']}))
    put('ix/b.safetensors', safetensors_bytes({'b': tensors['tiny']}))
    put('ix/twice.safetensors', safetensors_bytes({'a': tensors['tiny']}))
    cases = [
        ({'weight_map': {'a': 'a.safetensors', 'b': 'a.safetensors'}}, 'corrupt: {}: no tensor b'),
        ({'weight_map': {'a': 'b.safetensors'}}, 'corrupt: {}: tensor b is not listed in b.safetensors'),
        ({'weight_map': {'a': 'a.safetensors', 'b': 'missing.safetensors'}}, 'io: ix/missing.safetensors'),
        ({'weight_map': {'a': '../whole.safetensors'}}, 'corrupt: {}: bad index'),
        ({'weights': {}}, 'corrupt: {}: bad index'),
        ({'weight_map': {'a': 'a.safetensors', 'c': 'twice.safetensors'}}, 'corrupt: {}: tensor a is not listed in twice.safetensors'),
    ]
    for i, (value, reason) in enumerate(cases):
        name = f'ix/i{i}.safetensors.index.json'
        put(name, json.dumps(value))
        test.run(f'list "{name}"', 'error: ' + reason.format(name))

    test.note('Recorded checksums.')
    test.run('seal "out/m.safetensors.index.json"', 'sealed files=3')
    test.run('check "out/m.safetensors.index.json"', *checked(parts, 6, 'yes'))
    put('expected/out/m.safetensors.index.json.sums', ''.join(f'{crc(d)} {len(d)} {n}\n' for n, d in parts.items()))
    put('expected/out/m-00002-of-00003.safetensors', parts[names[1]])
    put('expected/g-00003-of-00003.gguf', made['g-00003-of-00003.gguf'])
    put('changed.safetensors', whole)
    put('changed.safetensors.sums', f'00000000 {len(whole)} changed.safetensors\n')
    test.run('check "changed.safetensors"', 'error: checksum: changed.safetensors')
    put('longer.safetensors', whole)
    put('longer.safetensors.sums', f'{crc(whole)} {len(whole)} longer.safetensors\n{crc(whole)} 5 other.safetensors\n')
    test.run('check "longer.safetensors"', 'error: checksum: other.safetensors')
    put('unread.safetensors', whole)
    put('unread.safetensors.sums', 'abc\n')
    test.run('check "unread.safetensors"', 'error: corrupt: unread.safetensors.sums: bad line')
    test.save()


def compare():
    """Differences and statistics between two models."""
    test = Test('compare')
    a = f32(np.arange(64).reshape(2, 32) / 8)
    b = a.copy()
    b[0, 3] += 0.5
    b[1, 7] -= 0.25
    odd = f32([1, np.nan, np.inf, -0.0])
    left = {'a': ('f32', a), 'n': ('f32', odd), 'only': ('f32', f32([1])), 'shape': ('f32', f32([[1, 2]])), 'kind': ('f32', a)}
    right = {'a': ('f32', b), 'n': ('f32', f32([1, np.nan, np.inf, 0.0])), 'new': ('f32', f32([1])),
             'shape': ('f32', f32([[1], [2]])), 'kind': ('f16', a)}
    put('left.safetensors', safetensors_bytes(left, {'x': '1'}))
    put('right.safetensors', safetensors_bytes(right, {'x': '2'}))
    put('keyed.safetensors', safetensors_bytes(left, {'y': '1'}))
    test.run('diff "left.safetensors" "right.safetensors"',
             'a differ=2 worst=5.00000e-01', 'kind type=f32/f16', 'only in first: only', 'shape shape=1x2/2x1',
             'only in second: new', 'key differs: x', 'same=1 different=3 only_first=1 only_second=1 keys=1')
    test.run('diff "left.safetensors" "right.safetensors" within 0.25',
             'a differ=1 worst=5.00000e-01', 'only in first: only', 'shape shape=1x2/2x1',
             'only in second: new', 'key differs: x', 'same=2 different=2 only_first=1 only_second=1 keys=1')
    test.run('diff "left.safetensors" "keyed.safetensors"', 'key only in first: x', 'key only in second: y',
             'same=5 different=0 only_first=0 only_second=0 keys=2')
    put('worse.safetensors', safetensors_bytes({'n': ('f32', f32([1, 2, np.inf, 0]))}))
    put('better.safetensors', safetensors_bytes({'n': ('f32', f32([1, np.nan, -np.inf, 0]))}))
    test.run('diff "worse.safetensors" "better.safetensors" within 100', 'n differ=2 worst=0.00000e+00',
             'same=0 different=1 only_first=0 only_second=0 keys=0')
    test.run('stats "right.safetensors" like "a", "n" against "left.safetensors"',
             *described({k: right[k] for k in ['a', 'n']}, left))
    test.run('stats "right.safetensors" against "left.safetensors"', 'error: plan: left.safetensors: no tensor new of this shape')
    test.run('stats "left.safetensors" like "nothing"', 'total tensors=0 elements=0 zeros=0')
    put('nan.safetensors', safetensors_bytes({'n': ('f32', f32([np.nan, np.inf])), 'z': ('f32', f32([0, -0.0]))}))
    test.run('stats "nan.safetensors" against "nan.safetensors"',
             'n f32 2 min=- max=- mean=- zeros=0.0000 nonfinite=2 rmse=- worst=- snr=-',
             'z f32 2 min=0.00000e+00 max=0.00000e+00 mean=0.00000e+00 zeros=1.0000 nonfinite=0 '
             'rmse=0.00000e+00 worst=0.00000e+00 snr=exact',
             'total tensors=2 elements=4 zeros=2 rmse=0.00000e+00 worst=0.00000e+00 snr=exact')
    test.note('Lines of a script that break the grammar. The others still run.')
    wrong = ['list', 'list left.safetensors', 'list "a" like', 'list "a" like "{"', 'keys "a" "b"', 'diff "a"', 'diff "a" "b" within -1',
             'diff "a" "b" within "1"', 'convert "a" "b"', 'convert "a" to "b" type f64', 'convert "a" to "b" shard 0',
             'convert "a" to "b" align 3', 'convert "a" to "b" align 131072', 'convert "a" to "b" shard 5 shard 6', 'convert "a" to "b" size 5',
             'make "a" layers 0 width 32 seed 1', 'make "a" layers 1 width 48 seed 1', 'make "a" layers 1 width 32 seed 1 type q8_0',
             'make "a" width 32 layers 1 seed 1', 'show "a"', 'list "a', 'stats "a" against']
    for line in wrong:
        test.run(line, f'error: syntax: line {len("\n".join(test.lines).strip().split("\n")) + 1}')
    test.run('make "m.gguf" layers 1 width 32 seed 1', 'error: unsupported: m.gguf: unknown format')
    test.run('list "none.safetensors" # with a comment', 'error: io: none.safetensors')
    test.run('list "none.bin"', 'error: unsupported: none.bin: unknown format')
    test.save()


def damaged():
    """Files that break the rules of their format in one place each."""
    test = Test('damaged')

    def tensors_file(name, header, data=b'', length=None):
        text = header if isinstance(header, bytes) else (header if isinstance(header, str) else json.dumps(header)).encode()
        put(name, struct.pack('<Q', len(text) if length is None else length) + text + data)

    one = {'dtype': 'F32', 'shape': [2], 'data_offsets': [0, 8]}
    good = {'a': one}
    eight = bytes(8)
    cases = [
        (good, eight[:7], None, 'ends too early'),
        (good, eight + b'x', None, 'has bytes after the data'),
        (good, b'', 1000, 'ends too early'),
        (good, eight, 2 ** 63, 'header is too large'),
        (good, eight, 100000001, 'header is too large'),
        ('{"a":', b'', None, 'bad header'),
        ('[]', b'', None, 'bad header'),
        (b'{"\xff": 1}', b'', None, 'text is not utf-8'),
        ('{"a": %s, "a": %s}' % ((json.dumps(one),) * 2), eight, None, 'bad header'),
        ({'a': 5}, b'', None, 'bad entry a'),
        ({'a': {'dtype': 'F32', 'shape': [2]}}, eight, None, 'bad entry a'),
        ({'a': {**one, 'dtype': 3}}, eight, None, 'bad entry a'),
        ({'a': {**one, 'shape': [2.5]}}, eight, None, 'bad entry a'),
        ({'a': {**one, 'shape': [-2]}}, eight, None, 'bad shape of a'),
        ({'a': {**one, 'shape': [2 ** 40, 2 ** 40]}}, eight, None, 'bad shape of a'),
        ({'a': {**one, 'shape': [3]}}, eight, None, 'bad offset of a'),
        ({'a': {**one, 'data_offsets': [4, 12]}}, bytes(12), None, 'bad offset of a'),
        ({'a': one, 'b': {**one, 'data_offsets': [4, 12]}}, bytes(12), None, 'bad offset of b'),
        ({'a': one, 'b': {**one, 'data_offsets': [16, 24]}}, bytes(24), None, 'bad offset of b'),
        ({'__metadata__': {'x': 1}, 'a': one}, eight, None, 'bad metadata'),
        ({'__metadata__': 'x', 'a': one}, eight, None, 'bad metadata'),
    ]
    for i, (header, data, length, reason) in enumerate(cases):
        name = f'd{i:02}.safetensors'
        tensors_file(name, header, data, length)
        test.run(f'list "{name}"', f'error: corrupt: {name}: {reason}')
    put('short.safetensors', b'1234')
    test.run('list "short.safetensors"', 'error: corrupt: short.safetensors: ends too early')
    put('empty.safetensors', b'')
    test.run('list "empty.safetensors"', 'error: corrupt: empty.safetensors: ends too early')
    tensors_file('f64.safetensors', {'a': {**one, 'dtype': 'F64', 'shape': [1]}}, eight)
    test.run('list "f64.safetensors"', 'error: unsupported: f64.safetensors: type F64 of a')
    tensors_file('spaced.safetensors', json.dumps({'b': {**one, 'data_offsets': [8, 16]}, 'a': one}, indent=1) + '   ', eight * 2)
    test.note('A header with spaces, whose entries are in another order than the data. The data counts.')
    test.run('list "spaced.safetensors"', 'format=safetensors files=1 tensors=2 elements=4 bytes=16', 'a f32 2 8', 'b f32 2 8')

    # GGUF by hand: little endian.
    u32, u64 = lambda n: struct.pack('<I', n), lambda n: struct.pack('<Q', n)
    text = lambda s: u64(len(s)) + s

    def model(magic=b'GGUF', version=3, keys=(), tensors=(), data=bytes(32), counts=None):
        n, k = counts or (len(tensors), len(keys))
        head = magic + u32(version) + u64(n) + u64(k) + b''.join(keys) + b''.join(tensors)
        return head + bytes(-len(head) % 32) + data

    def tensor(name=b'a', shape=(2,), kind=0, offset=0, rank=None):
        return text(name) + u32(len(shape) if rank is None else rank) + b''.join(map(u64, shape)) + u32(kind) + u64(offset)

    key = lambda name, kind, data: text(name) + u32(kind) + data
    a = tensor()
    cases = [
        (model(magic=b'GGML'), 'corrupt', 'bad magic'),
        (model(version=1, tensors=[a]), 'unsupported', 'version 1'),
        (model(version=50331648, tensors=[a]), 'unsupported', 'version 50331648'),
        (model(tensors=[a])[:20], 'corrupt', 'ends too early'),
        (model(tensors=[a])[:50], 'corrupt', 'ends too early'),
        (model(tensors=[a], data=bytes(7)), 'corrupt', 'ends too early'),
        (model(tensors=[a], data=bytes(64)), 'corrupt', 'has bytes after the data'),
        (model(tensors=[a], counts=(2 ** 62, 0)), 'corrupt', 'ends too early'),
        (model(tensors=[a], counts=(1, 2 ** 63)), 'corrupt', 'ends too early'),
        (model(keys=[key(b'k', 4, u32(1))] * 2, tensors=[a]), 'corrupt', 'repeated key k'),
        (model(tensors=[a, a]), 'corrupt', 'repeated tensor a'),
        (model(keys=[key(b'k', 13, u32(1))], tensors=[a]), 'corrupt', 'bad type 13 of k'),
        (model(keys=[key(b'k', 7, b'\2')], tensors=[a]), 'corrupt', 'bad bool in k'),
        (model(keys=[key(b'k', 9, u32(9) + u64(1))], tensors=[a]), 'unsupported', 'nested array in k'),
        (model(keys=[key(b'k', 9, u32(4) + u64(2 ** 61))], tensors=[a]), 'corrupt', 'ends too early'),
        (model(keys=[key(b'k', 8, text(b'\xff'))], tensors=[a]), 'corrupt', 'text is not utf-8'),
        (model(keys=[key(b'general.alignment', 4, u32(24))], tensors=[a]), 'corrupt', 'bad alignment'),
        (model(keys=[key(b'general.alignment', 4, u32(0))], tensors=[a]), 'corrupt', 'bad alignment'),
        (model(tensors=[tensor(kind=26)]), 'unsupported', 'type 26 of a'),
        (model(tensors=[tensor(rank=5, shape=(1,) * 5)]), 'corrupt', 'bad shape of a'),
        (model(tensors=[tensor(shape=(2 ** 40, 2 ** 40))]), 'corrupt', 'bad shape of a'),
        (model(tensors=[tensor(shape=(2 ** 63,))]), 'corrupt', 'bad shape of a'),
        (model(tensors=[tensor(shape=(33,), kind=8)]), 'corrupt', 'bad shape of a'),
        (model(tensors=[tensor(offset=8)]), 'corrupt', 'bad offset of a'),
        (model(tensors=[a, tensor(b'b', offset=8)], data=bytes(64)), 'corrupt', 'bad offset of b'),
        (model(tensors=[a, tensor(b'b', offset=64)], data=bytes(96)), 'corrupt', 'bad offset of b'),
        (model(keys=[key(b'split.count', 2, b'\2\0'), key(b'split.no', 2, b'\0\0')], tensors=[a]), 'corrupt', 'bad split'),
    ]
    test.note('GGUF files.')
    for i, (data, code, reason) in enumerate(cases):
        name = f'd{i:02}.gguf'
        put(name, data)
        test.run(f'list "{name}"', f'error: {code}: {name}: {reason}')
    test.note('A scale that is not a number is found when the numbers are read.')
    put('scale.gguf', model(tensors=[tensor(shape=(32,), kind=8)], data=b'\0\x7e' + bytes(62)))
    test.run('list "scale.gguf"', 'format=gguf files=1 tensors=1 elements=32 bytes=34', 'a q8_0 32 34')
    for command in ['check "scale.gguf"', 'stats "scale.gguf"', 'convert "scale.gguf" to "x.safetensors"',
                    'convert "scale.gguf" to "x.gguf"', 'diff "scale.gguf" "scale.gguf"']:
        test.run(command, 'error: corrupt: scale.gguf: bad scale in a')
    test.run('list "x.gguf"', 'error: io: x.gguf')
    put('two.gguf', model(version=2, tensors=[a]))
    test.run('list "two.gguf"', 'error: unsupported: two.gguf: version 2')
    test.save()


shutil.rmtree(FILES, ignore_errors=True)
for make in [formats, numbers, rules, metadata, files, compare, damaged]:
    make()
