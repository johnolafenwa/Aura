"""The gguf package reading the same files with GGUFReader."""
import sys
import time
from pathlib import Path

from gguf import GGUFReader, GGUFValueType

ALIGNMENT = 32
NAMES = ['attn_q', 'attn_k', 'attn_v', 'attn_output', 'ffn_up', 'ffn_down', 'attn_norm',
         'ffn_norm']


def numbers(state):
    while True:
        state = state * 48271 % 2147483647
        yield state


def make_word(rng):
    word = '\u2581' if next(rng) % 3 == 0 else ''
    return word + ''.join(chr(97 + next(rng) % 26) for _ in range(1 + next(rng) % 9))


def write_file(path, vocabulary, blocks, rng):
    out = bytearray(b'GGUF')

    def number(value, size):
        out.extend(value.to_bytes(size, 'little'))

    def text(value):
        value = value.encode()
        number(len(value), 8)
        out.extend(value)

    def key(name, kind):
        text(name)
        number(kind, 4)

    def array(name, kind):
        key(name, GGUFValueType.ARRAY)
        number(kind, 4)
        number(vocabulary, 8)

    number(3, 4)
    number(blocks * len(NAMES), 8)
    number(11, 8)
    key('general.architecture', GGUFValueType.STRING)
    text('llama')
    key('general.name', GGUFValueType.STRING)
    text(make_word(rng))
    key('general.alignment', GGUFValueType.UINT32)
    number(ALIGNMENT, 4)
    key('general.parameter_count', GGUFValueType.UINT64)
    number(next(rng) * 8, 8)
    key('llama.block_count', GGUFValueType.UINT32)
    number(blocks, 4)
    key('tokenizer.ggml.model', GGUFValueType.STRING)
    text('llama')
    array('tokenizer.ggml.tokens', GGUFValueType.STRING)
    for _ in range(vocabulary):
        text(make_word(rng))
    array('tokenizer.ggml.scores', GGUFValueType.FLOAT32)
    for _ in range(vocabulary):
        number(1 << 31 | (125 + next(rng) % 7) << 23 | (next(rng) & 8388607), 4)
    array('tokenizer.ggml.token_type', GGUFValueType.INT32)
    for _ in range(vocabulary):
        number(1 + next(rng) % 6, 4)
    array('tokenizer.ggml.merges', GGUFValueType.STRING)
    for _ in range(vocabulary):
        text(make_word(rng) + ' ' + make_word(rng))
    key('tokenizer.ggml.add_bos_token', GGUFValueType.BOOL)
    number(1, 1)
    offset = 0
    for block in range(blocks):
        for name in NAMES:
            rows = 1 if name.endswith('norm') else 1 + next(rng) % 4
            kind = 0 if rows == 1 else 1
            text(f'blk.{block}.{name}.weight')
            number(2, 4)
            number(16, 8)
            number(rows, 8)
            number(kind, 4)
            number(offset, 8)
            size = 16 * rows * (4 if kind == 0 else 2)
            offset += (size + ALIGNMENT - 1) // ALIGNMENT * ALIGNMENT
    out.extend(bytes(-len(out) % ALIGNMENT + offset))
    Path(path).write_bytes(out)


def main():
    directory = Path(sys.argv[1])
    files, vocabulary, blocks = map(int, sys.argv[2:5])
    rng = numbers(315)
    for number in range(files):
        write_file(directory / f'model-{number:03d}.gguf', vocabulary, blocks, rng)
    read = keys = tokens = distinct = merges = parameters = checksum = 0
    score = 0.0
    started = time.perf_counter()
    for path in sorted(directory.glob('*.gguf')):
        reader = GGUFReader(path)
        read += 1
        for name, field in reader.fields.items():
            if name.startswith('GGUF.'):
                continue
            keys += 1
            value = field.contents()
            if name.endswith('tokens'):
                tokens += len(value)
                distinct += len(set(value))
            elif name.endswith('merges'):
                merges += len(value)
            if name.endswith('scores'):
                score += sum(value)
                continue
            for item in value if isinstance(value, list) else [value]:
                mixed = len(item.encode()) if isinstance(item, str) else int(item)
                checksum = (checksum * 31 + mixed) % 1000000007
        for tensor in reader.tensors:
            parameters += int(tensor.n_elements)
            offset = int(tensor.field.parts[-1][0])
            checksum = (checksum * 31 + offset + len(tensor.name)) % 1000000007
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    print(f'gguf_index files={read} keys={keys} tokens={tokens} distinct={distinct} '
          f'merges={merges} score={score:.2f} parameters={parameters} checksum={checksum}')


main()
