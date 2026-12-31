#!/usr/bin/env python3
"""A second version of the program, written from SPEC.md. It makes the expected output.

    python3 reference.py <the arguments of training_run>
    python3 reference.py expected      writes the .out file of every script here

It needs numpy. With WIDE=1 it works in float64 where the program has float32, and with
NOISE=1 each gradient is off by about 1 in 100000. What it prints must stay the same then,
or a test depends on the last bits. (With WIDE=1 a resumed run differs, as checkpoints
have float32, and numbers overflow later.)
"""
import json
import math
import os
import pathlib
import re
import shutil
import struct
import sys
import tempfile

for name in ('OMP_NUM_THREADS', 'OPENBLAS_NUM_THREADS'):
    os.environ.setdefault(name, '1')
import numpy as np  # noqa: E402

F = np.float64 if os.environ.get('WIDE') else np.float32
NOISE = int(os.environ.get('NOISE', 0))
MODULUS = 2147483647


class Fault(Exception):
    def __init__(self, code, detail=''):
        self.code, self.detail = code, detail

    def __str__(self):
        return f'error: {self.code}' + (f': {self.detail}' if self.detail else '')


# Common rules.


class Rng:
    def __init__(self, state):
        self.state = state

    def next(self):
        self.state = self.state * 48271 % MODULUS
        return self.state

    def unit(self):
        return self.next() / MODULUS


def stream(seed, kind, index):
    rng = Rng((seed + kind * 1000003 + index * 7919) % (MODULUS - 1) + 1)
    for _ in range(3):
        rng.next()
    return rng


def shuffle(items, rng):
    for i in range(len(items) - 1, 0, -1):
        j = rng.next() % (i + 1)
        items[i], items[j] = items[j], items[i]


def fnv(data, value=14695981039346656037):
    for byte in data:
        value = (value ^ byte) * 1099511628211 & 0xffffffffffffffff
    return value


def hashed(data):
    return f'{fnv(data):016x}'


def dumps(value):
    return json.dumps(value, ensure_ascii=False, separators=(',', ':'), sort_keys=True)


def no_constant(_):
    raise ValueError


def finite(text):
    value = float(text)
    if math.isinf(value):
        raise ValueError
    return value + 0.0


def loads(text):
    if isinstance(text, bytes):
        text = text.decode()
    return json.loads(text, parse_constant=no_constant, parse_float=finite)


def whole(value):
    """An integer of at least 0, or None."""
    if isinstance(value, float) and value.is_integer():
        value = int(value)
    return value if type(value) is int and 0 <= value < 2**63 else None


def number(value):
    return type(value) in (int, float)


def read(path):
    try:
        return pathlib.Path(path).read_bytes()
    except OSError:
        raise Fault('io', str(path).rsplit('/', 1)[-1])


def write(path, data):
    try:
        pathlib.Path(path).write_bytes(data)
    except OSError:
        raise Fault('io', str(path).rsplit('/', 1)[-1])


def remove(path):
    """Removes a file, or a directory with all in it."""
    try:
        shutil.rmtree(path) if os.path.isdir(path) else os.remove(path)
    except OSError:
        raise Fault('io', str(path).rsplit('/', 1)[-1])


def read_text(path):
    try:
        return read(path).decode()
    except UnicodeDecodeError:
        raise Fault('io', str(path).rsplit('/', 1)[-1])


# Configuration.

TABLE = [
    ('model', 'width', 'int', None, lambda v: 1 <= v <= 4096),
    ('model', 'heads', 'int', None, lambda v: 1 <= v <= 64),
    ('model', 'layers', 'int', None, lambda v: 1 <= v <= 64),
    ('model', 'context', 'int', None, lambda v: 1 <= v <= 4096),
    ('model', 'hidden', 'int', 'four', lambda v: 1 <= v <= 16384),
    ('model', 'activation', 'str', '"gelu"', lambda v: v in ('gelu', 'relu', 'silu')),
    ('model', 'tied', 'bool', 'true', lambda v: True),
    ('model', 'dropout', 'float', '0.0', lambda v: 0 <= v < 1),
    ('model', 'scale', 'float', '0.02', lambda v: 0 < v <= 1),
    ('model', 'seed', 'int', '1', lambda v: 0 <= v < MODULUS),
    ('data', 'path', 'str', None, lambda v: v != ''),
    ('data', 'batch', 'int', None, lambda v: 1 <= v <= 4096),
    ('data', 'accumulate', 'int', '1', lambda v: 1 <= v <= 1024),
    ('data', 'seed', 'int', '1', lambda v: 0 <= v < MODULUS),
    ('optimizer', 'rate', 'float', None, lambda v: 0 < v <= 1000),
    ('optimizer', 'beta1', 'float', '0.9', lambda v: 0 <= v < 1),
    ('optimizer', 'beta2', 'float', '0.999', lambda v: 0 <= v < 1),
    ('optimizer', 'epsilon', 'float', '0.00000001', lambda v: 0 < v <= 1),
    ('optimizer', 'decay', 'float', '0.01', lambda v: 0 <= v <= 1),
    ('optimizer', 'clip', 'float', '1.0', lambda v: 0 <= v <= 1e6),
    ('optimizer', 'undecayed', 'list', '["bias", "norm", "positions"]', lambda v: True),
    ('schedule', 'shape', 'str', '"cosine"', lambda v: v in ('constant', 'linear', 'cosine')),
    ('schedule', 'steps', 'int', None, lambda v: 1 <= v <= 10**6),
    ('schedule', 'warmup', 'int', '0', lambda v: 0 <= v <= 10**6),
    ('schedule', 'floor', 'float', '0.1', lambda v: 0 <= v <= 1),
    ('evaluation', 'every', 'int', '0', lambda v: 0 <= v <= 10**6),
    ('evaluation', 'batches', 'int', '0', lambda v: 0 <= v <= 10**6),
    ('evaluation', 'patience', 'int', '0', lambda v: 0 <= v <= 10**6),
    ('evaluation', 'margin', 'float', '0.0', lambda v: 0 <= v <= 1000),
    ('checkpoints', 'every', 'int', '0', lambda v: 0 <= v <= 10**6),
    ('checkpoints', 'keep', 'int', '2', lambda v: 1 <= v <= 1000),
    ('log', 'every', 'int', '10', lambda v: 1 <= v <= 10**6),
]
STRING = r'"(?:[^"\\\x00-\x08\x0a-\x1f]|\\["\\nt])*"'
DIGITS = r'[0-9]+(?:_[0-9]+)*'
B = r'[ \t]*'
KEY_LINE = re.compile(
    rf'{B}([a-z0-9_]+){B}={B}(?:(true|false)|({STRING})|([+-]?{DIGITS}(?:\.{DIGITS})?(?:[eE][+-]?{DIGITS})?)'
    rf'|(\[{B}(?:{STRING}{B}(?:,{B}{STRING}{B})*(?:,{B})?)?\])){B}(?:#.*)?', re.S)
SECTION_LINE = re.compile(rf'{B}\[{B}([a-z0-9_]+){B}\]{B}(?:#.*)?', re.S)
EMPTY_LINE = re.compile(rf'{B}(?:#.*)?', re.S)


def unquote(text):
    return re.sub(r'\\(.)', lambda m: {'n': '\n', 't': '\t'}.get(m[1], m[1]), text[1:-1])


def quote(text):
    text = text.replace('\\', '\\\\').replace('"', '\\"')
    return '"' + text.replace('\n', '\\n').replace('\t', '\\t') + '"'


def read_value(match):
    """The type, the value and the canonical text."""
    _, flag, string, digits, items = match.groups()
    if flag:
        return 'bool', flag == 'true', flag
    if string:
        return 'str', unquote(string), quote(unquote(string))
    if digits:
        text = digits.replace('_', '').removeprefix('+')
        if re.fullmatch(r'-?[0-9]+', text):
            if not -2**63 <= int(text) < 2**63:
                return None
            return 'int', int(text), text
        value = float(text)
        return ('float', value, text) if math.isfinite(value) else None
    values = [unquote(s) for s in re.findall(STRING, items)]
    return 'list', values, '[' + ', '.join(quote(v) for v in values) + ']'


class Config:
    def __init__(self, data):
        try:
            text = data.decode()
        except UnicodeDecodeError:
            raise Fault('syntax', 'line 0')
        sections = {}
        now = None
        for n, line in enumerate(text.split('\n'), 1):
            line = line.removesuffix('\r')
            if EMPTY_LINE.fullmatch(line):
                continue
            if found := SECTION_LINE.fullmatch(line):
                if found[1] in sections:
                    raise Fault('duplicate', f'line {n}')
                now = sections[found[1]] = {}
                continue
            found = KEY_LINE.fullmatch(line)
            value = found and read_value(found)
            if not value or now is None:
                raise Fault('syntax', f'line {n}')
            if found[1] in now:
                raise Fault('duplicate', f'line {n}')
            now[found[1]] = value
        for section, keys in sections.items():
            if section not in {row[0] for row in TABLE}:
                raise Fault('unknown', section)
            for key in keys:
                if (section, key) not in {row[:2] for row in TABLE}:
                    raise Fault('unknown', f'{section}.{key}')
        parts, before = [], None
        self.values = {}
        for section, key, kind, default, is_good in TABLE:
            name = f'{section}.{key}'
            if section in sections and key in sections[section]:
                found, value, text = sections[section][key]
            elif default is None:
                raise Fault('missing', name)
            else:
                if default == 'four':
                    default = str(4 * self.values['model.width'])
                found, value, text = read_value(KEY_LINE.fullmatch('x=' + default))
            if found != kind and not (found == 'int' and kind == 'float'):
                raise Fault('type', name)
            value = float(value) if kind == 'float' else value
            if not is_good(value):
                raise Fault('range', name)
            self.values[name] = value
            if section != before:
                parts.append(('\n' if before else '') + f'[{section}]\n')
                before = section
            parts.append(f'{key} = {text}\n')
        self.text = ''.join(parts)
        if self['model.width'] % self['model.heads']:
            raise Fault('conflict', 'model.heads')
        if self['schedule.warmup'] > self['schedule.steps']:
            raise Fault('conflict', 'schedule.warmup')
        if self['evaluation.patience'] and not self['evaluation.every']:
            raise Fault('conflict', 'evaluation.patience')

    def __getitem__(self, name):
        return self.values[name]


# Corpus and dataset.

STARTS = 'b c d f g h k l m n p r s t v w'.split()
MIDDLES = 'a e i o u é'.split()
ENDS = ['', 'n', 'r', 's', 'l', 'th']


def make_corpus(documents, seed):
    rng = stream(seed, 1, 0)
    words = []
    for _ in range(120):
        word = ''
        for _ in range(rng.next() % 2 + 1):
            r = rng.next()
            word += STARTS[r % 16] + MIDDLES[r // 16 % 6]
        words.append(word + ENDS[rng.next() % 6])
    followers = [[rng.next() % 120 for _ in range(4)] for _ in range(120)]
    lines = []
    for _ in range(documents):
        sentences = []
        for _ in range(rng.next() % 5 + 2):
            size = rng.next() % 6 + 3
            chain = [rng.next() % 120]
            for _ in range(size - 1):
                r = rng.next()
                chain.append(followers[chain[-1]][r // 5 % 4] if r % 5 < 4 else r // 5 % 120)
            text = ' '.join(words[w] for w in chain)
            sentences.append(text[0].upper() + text[1:] + {0: '?', 1: '!'}.get(rng.next() % 8, '.'))
        lines.append(dumps({'text': ' '.join(sentences)}) + '\n')
    return ''.join(lines).encode()


def read_corpus(path):
    try:
        text = read(path).decode()
    except UnicodeDecodeError:
        raise Fault('corpus', 'line 0')
    documents = []
    for n, line in enumerate(text.split('\n'), 1):
        if line:
            try:
                value = loads(line)
                assert isinstance(value, dict) and isinstance(value.get('text'), str)
                value['text'].encode()
            except (ValueError, AssertionError):
                raise Fault('corpus', f'line {n}')
            documents.append(value['text'])
    if not documents:
        raise Fault('corpus', 'empty')
    return documents


def encode(characters, text):
    places = {c: i for i, c in enumerate(characters)}
    for c in text:
        if c not in places:
            raise Fault('character', f'U+{ord(c):04X}')
    return [places[c] for c in text]


def prepare(documents, directory, shard_tokens, validation):
    characters = sorted(set(''.join(documents)))
    size = len(characters) + 1
    if size > 65535:
        raise Fault('corpus', 'vocabulary')
    try:
        os.makedirs(directory, exist_ok=True)
    except OSError:
        raise Fault('io', directory.rsplit('/', 1)[-1])
    write(f'{directory}/vocabulary.json', dumps({'characters': characters}).encode())
    listed = []
    for split in ('train', 'validation'):
        groups = [[]]
        for i, text in enumerate(documents):
            is_kept = validation > 0 and i % validation == validation - 1
            if is_kept == (split == 'validation'):
                if sum(map(len, groups[-1])) >= shard_tokens:
                    groups.append([])
                groups[-1].append(encode(characters, text) + [size - 1])
        for i, group in enumerate(g for g in groups if g):
            tokens = [t for document in group for t in document]
            body = struct.pack(f'<{len(group)}I', *map(len, group)) + struct.pack(f'<{len(tokens)}H', *tokens)
            head = b'TKSH' + struct.pack('<HHIIQQ', 1, 2, size, len(group), len(tokens), fnv(body))
            write(f'{directory}/{split}-{i:05d}.tok', head + body)
            listed.append({'documents': len(group), 'file': f'{split}-{i:05d}.tok', 'split': split,
                           'tokens': len(tokens)})
    write(f'{directory}/index.json', dumps({'shards': listed, 'vocabulary': size}).encode())


class Dataset:
    def __init__(self, directory):
        data = read(f'{directory}/index.json')
        try:
            index = loads(data)
            assert set(index) == {'shards', 'vocabulary'} and isinstance(index, dict)
            self.size = whole(index['vocabulary'])
            assert self.size and self.size <= 65535 and isinstance(index['shards'], list)
            self.items = []
            for item in index['shards']:
                assert isinstance(item, dict) and set(item) == {'documents', 'file', 'split', 'tokens'}
                assert whole(item['documents']) is not None and whole(item['tokens']) is not None
                assert isinstance(item['file'], str) and item['split'] in ('train', 'validation')
                self.items.append((item['file'], item['split'], whole(item['documents']), whole(item['tokens'])))
        except (ValueError, AssertionError, TypeError):
            raise Fault('index')
        data = read(f'{directory}/vocabulary.json')
        try:
            value = loads(data)
            assert isinstance(value, dict) and set(value) == {'characters'}
            self.characters = value['characters']
            assert isinstance(self.characters, list) and len(self.characters) == self.size - 1
            assert all(isinstance(c, str) and len(c) == 1 for c in self.characters)
            assert all(a < b for a, b in zip(self.characters, self.characters[1:]))
        except (ValueError, AssertionError, TypeError):
            raise Fault('vocabulary')
        self.shards, self.hashes = [], []
        for file, _, documents, tokens in self.items:
            self.shards.append(self.read_shard(f'{directory}/{file}', file.rsplit('/', 1)[-1], documents, tokens))

    def read_shard(self, path, file, documents, count):
        data = read(path)

        def test(is_good, reason):
            if not is_good:
                raise Fault('shard', f'{file}: {reason}')
        test(len(data) >= 32, 'short')
        test(data[:4] == b'TKSH', 'magic')
        version, width, size, d, t, hash = struct.unpack('<HHIIQQ', data[4:32])
        test((version, width) == (1, 2), 'version')
        test(len(data) == 32 + 4 * d + 2 * t, 'length')
        test(fnv(data[32:]) == hash, 'hash')
        lengths = struct.unpack(f'<{d}I', data[32:32 + 4 * d])
        test(0 not in lengths and sum(lengths) == t, 'documents')
        test(size == self.size, 'vocabulary')
        tokens = struct.unpack(f'<{t}H', data[32 + 4 * d:])
        test(all(token < size for token in tokens), 'token')
        test((d, t) == (documents, count), 'counts')
        self.hashes.append(f'{hash:016x}')
        return tokens

    def split(self, name):
        return [shard for shard, item in zip(self.shards, self.items) if item[1] == name]

    def lines(self):
        def total(split):
            items = [item for item in self.items if item[1] == split]
            return f'{sum(i[2] for i in items)}/{sum(i[3] for i in items)}'
        lines = [f'vocabulary={self.size} train={total("train")} validation={total("validation")}']
        for item, hash in zip(self.items, self.hashes):
            lines.append(f'{item[0]} documents={item[2]} tokens={item[3]} hash={hash}')
        return lines


# Loader.


class Loader:
    def __init__(self, dataset, config):
        self.shards, self.context, self.seed = dataset.split('train'), config['model.context'], config['data.seed']
        self.size, self.epoch, self.position = config['data.batch'], 0, 0
        self.order = self.epoch_order(0)
        if not self.order:
            raise Fault('data', 'train')
        self.validation_shards = dataset.split('validation')
        self.validation = [(s, w) for s, tokens in enumerate(self.validation_shards)
                           for w in range(max(0, len(tokens) - 1) // self.context)]
        self.most = config['evaluation.batches']
        if config['evaluation.every'] and not self.validation:
            raise Fault('data', 'validation')

    def epoch_order(self, epoch):
        rng = stream(self.seed, 2, epoch)
        shards = list(range(len(self.shards)))
        shuffle(shards, rng)
        order = []
        for s in shards:
            places = list(range(max(0, len(self.shards[s]) - 1) // self.context))
            shuffle(places, rng)
            order += [(s, w) for w in places]
        return order

    def move(self, epoch, position):
        order = self.epoch_order(epoch)
        if position > len(order):
            return False
        self.epoch, self.position, self.order = epoch, position, order
        return True

    def windows(self):
        found = []
        while len(found) < self.size:
            if self.position == len(self.order):
                self.epoch += 1
                self.order, self.position = self.epoch_order(self.epoch), 0
            found.append(self.order[self.position])
            self.position += 1
        return found

    def cut(self, shards, windows):
        c = self.context
        full = np.array([shards[s][w * c:w * c + c + 1] for s, w in windows])
        return full[:, :-1], full[:, 1:]

    def batch(self):
        return self.cut(self.shards, self.windows())

    def validation_batches(self):
        parts = [self.validation[i:i + self.size] for i in range(0, len(self.validation), self.size)]
        return [self.cut(self.validation_shards, part) for part in (parts[:self.most] if self.most else parts)]


# Model. The way back is written by hand here.


def specs(config, size):
    d, h, layers, s = config['model.width'], config['model.hidden'], config['model.layers'], config['model.scale']
    small = s / math.sqrt(2 * layers)
    yield 'embed.tokens.weight', (size, d), s
    yield 'embed.positions.weight', (config['model.context'], d), s
    for i in range(layers):
        for part, shape, scale in [('norm1', (d,), 'one'), ('attention.input', (d, 3 * d), s),
                                   ('attention.output', (d, d), small), ('norm2', (d,), 'one'),
                                   ('feed.input', (d, h), s), ('feed.output', (h, d), small)]:
            yield f'blocks.{i}.{part}.weight', shape, scale
            yield f'blocks.{i}.{part}.bias', shape[-1:], 'zero'
    yield 'norm.weight', (d,), 'one'
    yield 'norm.bias', (d,), 'zero'
    if not config['model.tied']:
        yield 'head.weight', (size, d), s


def first_values(config, size):
    rng = stream(config['model.seed'], 3, 0)
    found = {}
    for name, shape, scale in specs(config, size):
        if scale == 'one' or scale == 'zero':
            found[name] = np.full(shape, scale == 'one', F)
        else:
            values = []
            for _ in range(math.prod(shape)):
                a, b = rng.unit(), rng.unit()
                values.append(math.sqrt(-2 * math.log(a)) * math.cos(2 * math.pi * b) * scale)
            found[name] = np.array(values, F).reshape(shape)
    return found


def softmax(x):
    weights = np.exp(x - x.max(-1, keepdims=True))
    return weights / weights.sum(-1, keepdims=True)


class Model:
    def __init__(self, config, size):
        self.config, self.w = config, first_values(config, size)
        self.dropout = stream(config['model.seed'], 4, 0)

    def mask(self, shape, is_training):
        chance = self.config['model.dropout']
        if not is_training or chance == 0:
            return None
        units = [self.dropout.unit() for _ in range(math.prod(shape))]
        return np.array([0 if u < chance else 1 / (1 - chance) for u in units], F).reshape(shape)

    def normal(self, x, name):
        mean = x.mean(-1, keepdims=True)
        root = np.sqrt(((x - mean) ** 2).mean(-1, keepdims=True) + F(0.00001))
        n = (x - mean) / root
        return n * self.w[name + '.weight'] + self.w[name + '.bias'], (n, root, name)

    def normal_back(self, slope, kept, grads):
        n, root, name = kept
        self.add(grads, name + '.weight', (slope * n).sum((0, 1)))
        self.add(grads, name + '.bias', slope.sum((0, 1)))
        slope = slope * self.w[name + '.weight']
        return (slope - slope.mean(-1, keepdims=True) - n * (slope * n).mean(-1, keepdims=True)) / root

    def linear(self, x, name):
        return x @ self.w[name + '.weight'] + self.w[name + '.bias']

    def linear_back(self, slope, x, name, grads):
        self.add(grads, name + '.weight', np.einsum('bti,bto->io', x, slope))
        self.add(grads, name + '.bias', slope.sum((0, 1)))
        return slope @ self.w[name + '.weight'].T

    @staticmethod
    def add(grads, name, change):
        grads[name] = grads.get(name, 0) + change

    def activate(self, x):
        kind = self.config['model.activation']
        if kind == 'relu':
            return np.maximum(x, 0), (x > 0).astype(F)
        x = x.astype(np.float64)
        if kind == 'silu':
            s = 1 / (1 + np.exp(-x))
            return (x * s).astype(F), (s + x * s * (1 - s)).astype(F)
        c = math.sqrt(2 / math.pi)
        t = np.tanh(c * (x + 0.044715 * x ** 3))
        return (x / 2 * (1 + t)).astype(F), ((1 + t) / 2 + x / 2 * (1 - t * t) * c * (1 + 0.134145 * x * x)).astype(F)

    def head(self):
        return 'embed.tokens.weight' if self.config['model.tied'] else 'head.weight'

    def scores(self, inputs, is_training=False):
        b, t = inputs.shape
        d, h = self.config['model.width'], self.config['model.heads']
        x = self.w['embed.tokens.weight'][inputs] + self.w['embed.positions.weight'][:t]
        first = self.mask(x.shape, is_training)
        x = x if first is None else x * first
        kept = [first]
        for i in range(self.config['model.layers']):
            y, k1 = self.normal(x, f'blocks.{i}.norm1')
            q, k, v = (p.reshape(b, t, h, d // h).transpose(0, 2, 1, 3)
                       for p in np.split(self.linear(y, f'blocks.{i}.attention.input'), 3, -1))
            fits = q @ k.transpose(0, 1, 3, 2) * F(1 / math.sqrt(d // h))
            shares = softmax(np.where(np.tril(np.ones((t, t), bool)), fits, F(-np.inf)))
            mixed = (shares @ v).transpose(0, 2, 1, 3).reshape(b, t, d)
            out = self.linear(mixed, f'blocks.{i}.attention.output')
            m1 = self.mask(x.shape, is_training)
            x = x + (out if m1 is None else out * m1)
            z, k2 = self.normal(x, f'blocks.{i}.norm2')
            active, steep = self.activate(self.linear(z, f'blocks.{i}.feed.input'))
            out = self.linear(active, f'blocks.{i}.feed.output')
            m2 = self.mask(x.shape, is_training)
            x = x + (out if m2 is None else out * m2)
            kept.append((y, k1, q, k, v, shares, mixed, m1, z, k2, active, steep, m2))
        last, k = self.normal(x, 'norm')
        kept.append((last, k))
        return last @ self.w[self.head()].T, kept

    def losses(self, scores, targets):
        shifted = (scores - scores.max(-1, keepdims=True)).astype(np.float64)
        picked = np.take_along_axis(shifted, targets[..., None], -1)[..., 0]
        return np.log(np.exp(shifted).sum(-1)) - picked

    def loss(self, inputs, targets):
        return float(self.losses(self.scores(inputs)[0], targets).mean())

    def slopes(self, inputs, targets, is_training):
        scores, kept = self.scores(inputs, is_training)
        loss = float(self.losses(scores, targets).mean())
        b, t = inputs.shape
        d, h, grads = self.config['model.width'], self.config['model.heads'], {}
        slope = softmax(scores)
        np.put_along_axis(slope, targets[..., None], np.take_along_axis(slope, targets[..., None], -1) - 1, -1)
        slope = (slope / F(b * t)).astype(F)
        last, k = kept.pop()
        self.add(grads, self.head(), np.einsum('btv,btd->vd', slope, last))
        slope = self.normal_back(slope @ self.w[self.head()], k, grads)
        for i in reversed(range(self.config['model.layers'])):
            y, k1, q, k, v, shares, mixed, m1, z, k2, active, steep, m2 = kept.pop()
            s = slope if m2 is None else slope * m2
            s = self.linear_back(s, active, f'blocks.{i}.feed.output', grads) * steep
            slope = slope + self.normal_back(self.linear_back(s, z, f'blocks.{i}.feed.input', grads), k2, grads)
            s = slope if m1 is None else slope * m1
            s = self.linear_back(s, mixed, f'blocks.{i}.attention.output', grads)
            s = s.reshape(b, t, h, d // h).transpose(0, 2, 1, 3)
            sv = shares.transpose(0, 1, 3, 2) @ s
            a = s @ v.transpose(0, 1, 3, 2)
            a = shares * (a - (shares * a).sum(-1, keepdims=True)) * F(1 / math.sqrt(d // h))
            parts = [p.transpose(0, 2, 1, 3).reshape(b, t, d) for p in (a @ k, a.transpose(0, 1, 3, 2) @ q, sv)]
            s = self.linear_back(np.concatenate(parts, -1), y, f'blocks.{i}.attention.input', grads)
            slope = slope + self.normal_back(s, k1, grads)
        slope = slope if kept[0] is None else slope * kept[0]
        table = np.zeros_like(self.w['embed.tokens.weight'])
        np.add.at(table, inputs, slope)
        self.add(grads, 'embed.tokens.weight', table)
        places = np.zeros_like(self.w['embed.positions.weight'])
        places[:t] = slope.sum(0)
        self.add(grads, 'embed.positions.weight', places)
        return loss, {name: grads[name].astype(F) for name in self.w}


def rate_at(config, s):
    rate, warmup, steps = config['optimizer.rate'], config['schedule.warmup'], config['schedule.steps']
    if s <= warmup:
        return rate * s / warmup
    low, t = rate * config['schedule.floor'], (s - warmup) / (steps - warmup)
    return {'constant': rate, 'linear': rate + (low - rate) * t,
            'cosine': low + (rate - low) * (1 + math.cos(math.pi * t)) / 2}[config['schedule.shape']]


def is_decayed(config, name):
    return not any(part in name for part in config['optimizer.undecayed'])


# Files of tensors.


def tensor_bytes(tensors, step):
    header, data = {'__metadata__': {'format': 'pt', 'step': str(step)}}, []
    at = 0
    for name in sorted(tensors):
        raw = tensors[name].astype('<f4').tobytes()
        header[name] = {'data_offsets': [at, at + len(raw)], 'dtype': 'F32', 'shape': list(tensors[name].shape)}
        at += len(raw)
        data.append(raw)
    text = dumps(header).encode()
    text += b' ' * (-len(text) % 8)
    return struct.pack('<Q', len(text)) + text + b''.join(data)


def read_tensors(data, expected):
    """The tensors of a file that has just the names and shapes of `expected`."""
    size = struct.unpack('<Q', data[:8])[0]
    header = loads(data[8:8 + size])
    assert size <= len(data) - 8 and isinstance(header, dict) and len(header) == len(expected) + 1
    assert '__metadata__' in header
    found, at = {}, 0
    for name in sorted(expected):
        shape = list(expected[name].shape)
        end = at + 4 * math.prod(shape)
        assert header[name] == {'data_offsets': [at, end], 'dtype': 'F32', 'shape': shape}
        part = data[8 + size + at:8 + size + end]
        found[name] = np.frombuffer(part, '<f4').reshape(shape).astype(F)
        assert np.isfinite(found[name]).all()
        at = end
    assert at == len(data) - 8 - size
    return found


COUNTS = ['bad', 'best_checkpoint', 'best_step', 'clipped', 'dropout', 'epoch', 'evaluations', 'log_bytes',
          'position', 'step', 'tokens', 'version']
FILES = ['model.safetensors', 'optimizer.safetensors', 'state.json']


# Runs.


class Run:
    def __init__(self, root, config, name):
        self.config, self.lines = config, []
        self.dataset = Dataset(f'{root}/{config["data.path"]}')
        self.loader = Loader(self.dataset, config)
        self.model = Model(config, self.dataset.size)
        self.m = {n: np.zeros_like(w) for n, w in self.model.w.items()}
        self.v = {n: np.zeros_like(w) for n, w in self.model.w.items()}
        self.state = dict(bad=0, best_checkpoint=0, best_loss=None, best_step=0, clipped=0, evaluations=0,
                          finished=False, step=0, tokens=0)
        self.path, self.skipped = f'{root}/{name}', 0
        self.is_new = not os.path.exists(f'{self.path}/config.toml')
        if self.is_new:
            if os.path.exists(f'{self.path}/checkpoints'):
                remove(f'{self.path}/checkpoints')
            os.makedirs(f'{self.path}/checkpoints')
            self.begin()
            write(f'{self.path}/config.toml', config.text.encode())
            return
        if read(f'{self.path}/config.toml') != config.text.encode():
            raise Fault('changed')
        for entry in os.listdir(f'{self.path}/checkpoints'):
            if entry.startswith('tmp-'):
                remove(f'{self.path}/checkpoints/{entry}')
        for step in reversed(self.steps()):
            try:
                state, w, m, v = self.read_checkpoint(step)
                assert self.loader.move(state['epoch'], state['position'])
            except (Fault, AssertionError):
                remove(self.directory(step))
                self.skipped += 1
                continue
            self.model.w, self.m, self.v = w, m, v
            self.model.dropout = Rng(state['dropout'])
            self.log_bytes = state['log_bytes']
            self.state = {name: state[name] for name in self.state}
            log = f'{self.path}/log.jsonl'
            if not os.path.exists(log) or os.path.getsize(log) < self.log_bytes:
                raise Fault('log', 'short')
            os.truncate(log, self.log_bytes)
            return
        self.begin()

    def begin(self):
        write(f'{self.path}/log.jsonl', b'')
        self.log_bytes = 0
        self.log({'event': 'start', 'parameters': sum(w.size for w in self.model.w.values()),
                  'steps': self.config['schedule.steps'], 'train_windows': len(self.loader.order),
                  'validation_windows': len(self.loader.validation)})
        self.lines = []

    def log(self, fields):
        """Texts that start with `=` are numbers that are printed as they are."""
        line = re.sub(r'"=([^"]*)"', r'\1', dumps(fields))
        try:
            with open(f'{self.path}/log.jsonl', 'ab') as file:
                file.write(line.encode() + b'\n')
        except OSError:
            raise Fault('io', 'log.jsonl')
        self.log_bytes += len(line.encode()) + 1
        self.lines.append(line)

    def take_lines(self):
        lines, self.lines = self.lines, []
        return lines

    def directory(self, step):
        return f'{self.path}/checkpoints/step-{step:08d}'

    def steps(self):
        return list_steps(self.path)

    def diverge(self, step):
        self.log({'event': 'diverged', 'step': step})
        raise Fault('diverged', f'step {step}')

    @np.errstate(all='ignore')
    def step(self):
        c, state = self.config, self.state
        if state['finished'] or state['step'] >= c['schedule.steps']:
            raise Fault('finished')
        s, n = state['step'] + 1, c['data.accumulate']
        losses, total = [], None
        noise = np.random.default_rng([NOISE, s])
        for _ in range(n):
            inputs, targets = self.loader.batch()
            state['tokens'] += inputs.size
            loss, grads = self.model.slopes(inputs, targets, True)
            losses.append(loss)
            if NOISE:
                grads = {name: g * noise.normal(1, 1e-5, g.shape).astype(F) for name, g in grads.items()}
            grads = {name: g * F(1 / n) for name, g in grads.items()}
            total = grads if total is None else {name: total[name] + grads[name] for name in total}
        self.loss = sum(losses) / n
        norm = math.sqrt(sum(float((g.astype(np.float64) ** 2).sum()) for g in total.values()))
        if not math.isfinite(self.loss) or not math.isfinite(norm):
            self.diverge(s)
        if c['optimizer.clip'] > 0 and norm > c['optimizer.clip']:
            total = {name: g * F(c['optimizer.clip'] / norm) for name, g in total.items()}
            state['clipped'] += 1
        rate, b1, b2 = rate_at(c, s), c['optimizer.beta1'], c['optimizer.beta2']
        for name, g in total.items():
            w = self.model.w[name]
            self.m[name] = m = F(b1) * self.m[name] + F(1 - b1) * g
            self.v[name] = v = F(b2) * self.v[name] + F(1 - b2) * g * g
            if is_decayed(c, name):
                w = w * F(1 - rate * c['optimizer.decay'])
            root = np.sqrt(v.astype(np.float64) / (1 - b2 ** s))
            step = rate * (m.astype(np.float64) / (1 - b1 ** s)) / (root + c['optimizer.epsilon'])
            self.model.w[name] = w - step.astype(F)
        if not all(np.isfinite(x).all() for x in [*self.model.w.values(), *self.v.values()]):
            self.diverge(s)
        state['step'] = s
        last = c['schedule.steps']
        if s in (1, last) or s % c['log.every'] == 0:
            self.log({'epoch': self.loader.epoch, 'event': 'step', 'loss': f'={self.loss:.3f}',
                      'norm': f'={norm:.2f}', 'rate': f'={rate:.8f}', 'step': s, 'tokens': state['tokens']})
        every = c['evaluation.every']
        if every and (s % every == 0 or s == last):
            loss, accuracy, _ = self.evaluate()
            if not math.isfinite(loss):
                self.diverge(s)
            improved = state['evaluations'] == 0 or loss < state['best_loss'] - c['evaluation.margin']
            state['evaluations'] += 1
            if improved:
                state.update(best_loss=loss, best_step=s, bad=0)
            else:
                state['bad'] += 1
            self.log({'accuracy': f'={accuracy:.2f}', 'event': 'evaluation', 'improved': improved,
                      'loss': f'={loss:.3f}', 'perplexity': f'={math.exp(min(loss, 20)):.1f}', 'step': s})
        is_late = c['evaluation.patience'] > 0 and state['bad'] >= c['evaluation.patience']
        if s == last or is_late:
            state['finished'] = True
            self.log({'event': 'stop', 'reason': 'steps' if s == last else 'patience', 'step': s})
        if state['finished'] or c['checkpoints.every'] and s % c['checkpoints.every'] == 0:
            self.save()

    @np.errstate(all='ignore')
    def evaluate(self):
        total, right, count = 0.0, 0, 0
        for inputs, targets in self.loader.validation_batches():
            scores = self.model.scores(inputs)[0]
            total += float(self.model.losses(scores, targets).sum())
            right += int((scores.argmax(-1) == targets).sum())
            count += targets.size
        return (total / count, right / count, count) if count else (0.0, 0.0, 0)

    def save(self):
        state, step = self.state, self.state['step']
        if state['evaluations'] and state['best_step'] == step:
            state['best_checkpoint'] = step
        steps = sorted(set(self.steps()) | {step})
        kept = [s for s in steps if s in steps[-self.config['checkpoints.keep']:] or s == state['best_checkpoint']]
        self.log({'event': 'checkpoint', 'kept': kept, 'step': step})
        model = tensor_bytes(self.model.w, step)
        both = {f'm.{n}': x for n, x in self.m.items()} | {f'v.{n}': x for n, x in self.v.items()}
        optimizer = tensor_bytes(both, step)
        full = dict(state, dropout=self.model.dropout.state, epoch=self.loader.epoch, position=self.loader.position,
                    log_bytes=self.log_bytes, version=1,
                    hashes={'model.safetensors': hashed(model), 'optimizer.safetensors': hashed(optimizer)})
        target = self.directory(step)
        half = f'{self.path}/checkpoints/tmp-step-{step:08d}'
        if os.path.exists(half):
            remove(half)
        os.mkdir(half)
        for name, data in zip(FILES, [model, optimizer, (dumps(full) + '\n').encode()]):
            write(f'{half}/{name}', data)
        if os.path.exists(target):
            remove(target)
        os.rename(half, target)
        for old in self.steps():
            if old not in kept:
                remove(self.directory(old))

    def read_checkpoint(self, step):
        return read_checkpoint(self.path, step, self.model.w)

    def place(self):
        return f'epoch={self.loader.epoch} position={self.loader.position} dropout={self.model.dropout.state}'

    def state_line(self):
        s = self.state
        best = '-' if s['best_loss'] is None else f'{s["best_loss"]:.3f}'
        return (f'step={s["step"]} {self.place()} tokens={s["tokens"]} clipped={s["clipped"]} '
                f'evaluations={s["evaluations"]} best={best} best_step={s["best_step"]} '
                f'best_checkpoint={s["best_checkpoint"]} bad={s["bad"]} finished={dumps(s["finished"])}')

    def sample(self, prompt, count, temperature, top_k, top_p, seed):
        rng = stream(seed, 5, 0)
        end = self.dataset.size - 1
        tokens = [end] + encode(self.dataset.characters, prompt)
        start, stop = len(tokens), 'length'
        while len(tokens) - start < count:
            window = np.array([tokens[-self.config['model.context']:]])
            scores = self.model.scores(window)[0][0, -1].astype(np.float64)
            if not np.isfinite(scores).all():
                raise Fault('diverged')
            if temperature == 0:
                token = int(scores.argmax())
            else:
                order = np.argsort(-scores, kind='stable')
                order = order[:top_k] if top_k else order
                shares = softmax(scores[order] / temperature)
                sums = np.cumsum(shares)
                kept = min(int((sums < top_p).sum()) + 1, len(order))
                goal = rng.unit() * sums[kept - 1]
                token = int(order[min(int((sums <= goal).sum()), kept - 1)])
            if token == end:
                stop = 'end'
                break
            tokens.append(token)
        text = ''.join(self.dataset.characters[t] for t in tokens[start:])
        return dumps(text), len(tokens) - start, stop


def list_steps(run):
    try:
        names = os.listdir(f'{run}/checkpoints')
    except OSError:
        raise Fault('io', 'checkpoints')
    return sorted(int(n[5:]) for n in names if re.fullmatch(r'step-[0-9]{8}', n))


def read_checkpoint(run, step, weights):
    directory = f'{run}/checkpoints/step-{step:08d}'

    def part(name):
        try:
            return read(f'{directory}/{name}')
        except Fault:
            raise Fault('checkpoint', 'missing')
    data = part('state.json')
    try:
        state = loads(data)
        assert isinstance(state, dict)
        assert set(state) == {*COUNTS, 'best_loss', 'finished', 'hashes'}
        for name in COUNTS:
            state[name] = whole(state[name])
            assert state[name] is not None
        assert state['version'] == 1 and state['step'] == step and 1 <= state['dropout'] < MODULUS
        assert type(state['finished']) is bool and state['bad'] <= state['evaluations']
        assert state['best_step'] <= step
        best = state['best_loss']
        assert number(best) if state['evaluations'] else best is None
        assert isinstance(state['hashes'], dict) and set(state['hashes']) == set(FILES[:2])
        assert all(isinstance(h, str) for h in state['hashes'].values())
    except (ValueError, AssertionError):
        raise Fault('checkpoint', 'state')
    files = []
    for name in FILES[:2]:
        files.append(part(name))
        if hashed(files[-1]) != state['hashes'][name]:
            raise Fault('checkpoint', 'hash')
    try:
        w = read_tensors(files[0], weights)
        both = read_tensors(files[1], {f'{p}.{n}': x for p in 'mv' for n, x in weights.items()})
    except (ValueError, AssertionError, KeyError, struct.error):
        raise Fault('checkpoint', 'tensors')
    return (state, {n: w[n] for n in weights}, {n: both[f'm.{n}'] for n in weights},
            {n: both[f'v.{n}'] for n in weights})


def compare(root, left, right):
    config = Config(read(f'{root}/{left}/config.toml'))
    if read(f'{root}/{left}/config.toml') != read(f'{root}/{right}/config.toml'):
        return 'different: config'
    Dataset(f'{root}/{config["data.path"]}')
    a, b = (read_text(f'{root}/{run}/log.jsonl').split('\n') for run in (left, right))
    for i in range(max(len(a), len(b))):
        if a[i:i + 1] != b[i:i + 1]:
            return f'different: log line {i + 1}'
    first, second = (list_steps(f'{root}/{run}')[-1:] for run in (left, right))
    if first != second:
        return 'different: step'
    for name in FILES if first else []:
        paths = [f'{root}/{run}/checkpoints/step-{first[0]:08d}/{name}' for run in (left, right)]
        if read(paths[0]) != read(paths[1]):
            return f'different: {name}'
    return f'same step={first[0] if first else 0}'


def summary(text):
    lines = text.split('\n')
    partial = 1 if lines.pop() else 0
    counts, curves = {}, {'step': [], 'evaluation': []}
    for n, line in enumerate(lines, 1):
        try:
            value = loads(line)
            assert isinstance(value, dict) and isinstance(value.get('event'), str)
            event, step = value['event'], whole(value.get('step'))
            assert step is not None or event == 'start'
            if event in curves:
                assert number(value.get('loss'))
                curves[event].append((step, value['loss']))
        except (ValueError, AssertionError):
            raise Fault('log', f'line {n}')
        counts[event] = counts.get(event, 0) + 1
    found = [' '.join([f'events={len(lines)} partial={partial}'] + [f'{e}={counts[e]}' for e in sorted(counts)])]
    for name, points in curves.items():
        if points:
            ends = zip(['first', 'last', 'lowest'], [points[0], points[-1], min(points, key=lambda p: p[1])])
            found.append(' '.join([name] + [f'{place}={s}:{loss:.3f}' for place, (s, loss) in ends]))
    return found


# Scripts.


def usage():
    return Fault('usage')


def digits(text, low, high):
    if not re.fullmatch('[0-9]{1,10}', text) or not low <= int(text) <= high:
        raise usage()
    return int(text)


def real(text, high):
    if not re.fullmatch(r'[0-9]{1,10}(\.[0-9]{1,10})?', text) or float(text) > high:
        raise usage()
    return float(text)


# The number of fixed words, the names of the others and whether there is a text.
COMMANDS = {
    'corpus': (1, 'documents seed', 0), 'write': (1, '', 1), 'show': (1, '', 0), 'list': (1, '', 0),
    'patch': (3, '', 0), 'truncate': (2, '', 0), 'remove': (1, '', 0), 'copy': (2, '', 0),
    'prepare': (2, 'shard_tokens validation', 0), 'dataset': (1, '', 0), 'encode': (1, '', 1), 'config': (1, '', 0),
    'parameters': (1, '', 0), 'rates': (2, '', 0), 'batches': (1, 'count epoch position', 0), 'tokens': (1, '', 0),
    'weights': (2, '', 0), 'gradients': (2, '', 0), 'check': (1, '', 0), 'open': (2, '', 0), 'steps': (1, '', 0),
    'run': (0, '', 0), 'save': (0, '', 0), 'state': (0, '', 0), 'evaluate': (0, '', 0),
    'sample': (0, 'tokens temperature top_k top_p seed', 1), 'close': (0, '', 0), 'checkpoints': (1, '', 0),
    'compare': (2, '', 0), 'summary': (1, '', 0),
}


class Script:
    def __init__(self, root, show=print):
        self.root, self.show, self.run = root, show, None

    def execute(self, text):
        for line in text.split('\n'):
            if line and not line.startswith('#'):
                try:
                    lines = self.command(line)
                except Fault as fault:
                    lines = (self.run.take_lines() if self.run else []) + [str(fault)]
                    if fault.code == 'diverged':
                        self.run = None
                for one in lines:
                    self.show(one)

    def command(self, line):
        before, gap, after = line.partition(' "')
        text = None
        if gap:
            try:
                text = loads('"' + after)
                assert isinstance(text, str)
                text.encode()
            except (ValueError, AssertionError):
                raise usage()
        name, *words = before.split(' ')
        if '' in words or name not in COMMANDS:
            raise usage()
        fixed, names, has_text = COMMANDS[name]
        names = names.split()
        if len(words) != fixed + len(names) or (text is not None) != bool(has_text):
            raise usage()
        given = {}
        for word in words[fixed:]:
            key, sign, value = word.partition('=')
            if not sign or key not in names or key in given:
                raise usage()
            given[key] = value
        return getattr(self, 'do_' + name)(*words[:fixed], *([text] if has_text else []), **given)

    def at(self, name):
        return f'{self.root}/{name}'

    def config(self, file):
        return Config(read(self.at(file)))

    def source(self, file):
        config = self.config(file)
        dataset = Dataset(self.at(config['data.path']))
        return config, dataset, Loader(dataset, config)

    def do_corpus(self, file, documents, seed):
        data = make_corpus(digits(documents, 0, 10**6), digits(seed, 0, MODULUS - 1))
        write(self.at(file), data)
        return [f'documents={int(documents)} bytes={len(data)} hash={hashed(data)}']

    def do_write(self, file, text):
        write(self.at(file), text.encode())
        return [f'bytes={len(text.encode())}']

    def do_show(self, file):
        return read_text(self.at(file)).removesuffix('\n').split('\n') if read_text(self.at(file)) else []

    def do_list(self, directory):
        try:
            names = os.listdir(self.at(directory))
        except OSError:
            raise Fault('io', directory.rsplit('/', 1)[-1])
        return [' '.join(sorted(names, key=str.encode)) or '-']

    def do_patch(self, file, at, text):
        at = digits(at, 0, 9999999999)
        if not re.fullmatch('([0-9a-fA-F]{2})+', text):
            raise usage()
        new, data = bytes.fromhex(text), read(self.at(file))
        if at + len(new) > len(data):
            raise usage()
        write(self.at(file), data[:at] + new + data[at + len(new):])
        return ['patched']

    def do_truncate(self, file, size):
        size, data = digits(size, 0, 9999999999), read(self.at(file))
        if size >= len(data):
            raise usage()
        write(self.at(file), data[:size])
        return ['truncated']

    def do_remove(self, name):
        remove(self.at(name))
        return ['removed']

    def do_copy(self, left, right):
        if os.path.exists(self.at(right)):
            raise Fault('io', right.rsplit('/', 1)[-1])
        try:
            shutil.copytree(self.at(left), self.at(right))
        except OSError:
            raise Fault('io', left.rsplit('/', 1)[-1])
        return ['copied']

    def do_prepare(self, corpus, directory, shard_tokens, validation):
        shard_tokens, validation = digits(shard_tokens, 1, 9999999999), digits(validation, 0, 9999999999)
        prepare(read_corpus(self.at(corpus)), self.at(directory), shard_tokens, validation)
        return self.do_dataset(directory)

    def do_dataset(self, directory):
        return Dataset(self.at(directory)).lines()

    def do_encode(self, directory, text):
        return [','.join(map(str, encode(Dataset(self.at(directory)).characters, text))) or '-']

    def do_config(self, file):
        return self.config(file).text[:-1].split('\n')

    def do_parameters(self, file):
        config = self.config(file)
        found = list(specs(config, Dataset(self.at(config['data.path'])).size))
        return [f'{name} {"x".join(map(str, shape))} {"decayed" if is_decayed(config, name) else "undecayed"}'
                for name, shape, _ in found] + [f'parameters={sum(math.prod(s[1]) for s in found)}']

    def do_rates(self, file, steps):
        steps = [digits(s, 1, 10**6) for s in steps.split(',')]
        config = self.config(file)
        if max(steps) > config['schedule.steps']:
            raise usage()
        return [' '.join(f'{rate_at(config, s):.8f}' for s in steps)]

    def do_batches(self, file, count, epoch, position):
        count, epoch = digits(count, 1, 1000), digits(epoch, 0, 10**6)
        position = digits(position, 0, 9999999999)
        loader = self.source(file)[2]
        if not loader.move(epoch, position):
            raise usage()
        lines = []
        for _ in range(count):
            place = f'{loader.epoch}:{loader.position}'
            lines.append(' '.join([place] + [f'{s}:{w}' for s, w in loader.windows()]))
        return lines

    def do_tokens(self, file):
        inputs, targets = self.source(file)[2].batch()
        return [','.join(map(str, [*row, last[-1]])) for row, last in zip(inputs, targets)]

    def do_weights(self, file, out):
        config, dataset, _ = self.source(file)
        weights = first_values(config, dataset.size)
        write(self.at(out), tensor_bytes(weights, 0))
        return [f'tensors={len(weights)} parameters={sum(w.size for w in weights.values())}']

    def do_gradients(self, file, out):
        config, dataset, loader = self.source(file)
        loss, grads = Model(config, dataset.size).slopes(*loader.batch(), False)
        write(self.at(out), tensor_bytes(grads, 0))
        norm = math.sqrt(sum(float((g.astype(np.float64) ** 2).sum()) for g in grads.values()))
        return [f'loss={loss:.3f} norm={norm:.3f}']

    def do_check(self, file):
        config, dataset, loader = self.source(file)
        model, batch, good = Model(config, dataset.size), loader.batch(), 0
        _, grads = model.slopes(*batch, False)
        for name, grad in grads.items():
            at = np.unravel_index(np.abs(grad).argmax(), grad.shape)
            old, ends = model.w[name][at], []
            for new in (old + F(0.01), old - F(0.01)):
                model.w[name][at] = new
                ends.append((model.loss(*batch), float(model.w[name][at])))
            model.w[name][at] = old
            slope = (ends[0][0] - ends[1][0]) / (ends[0][1] - ends[1][1])
            good += abs(slope - grad[at]) <= 0.002 + 0.02 * abs(grad[at])
        return [f'checked={len(grads)} good={good}']

    def opened(self):
        if not self.run:
            raise Fault('closed')
        return self.run

    def do_open(self, file, name):
        self.run = None
        self.run = Run(self.root, self.config(file), name)
        return ['new' if self.run.is_new else f'opened step={self.run.state["step"]} skipped={self.run.skipped}']

    def do_steps(self, count):
        count = digits(count, 1, 10**6)
        run = self.opened()
        run.step()
        for _ in range(count - 1):
            if run.state['finished']:
                break
            run.step()
        return run.take_lines()

    def do_run(self):
        return self.do_steps('1000000')

    def do_save(self):
        self.opened().save()
        return self.run.take_lines()

    def do_state(self):
        return [self.opened().state_line()]

    def do_evaluate(self):
        loss, accuracy, count = self.opened().evaluate()
        if not count:
            raise Fault('data', 'validation')
        if not math.isfinite(loss):
            raise Fault('diverged')
        return [f'loss={loss:.3f} accuracy={accuracy:.2f} tokens={count}']

    def do_sample(self, text, tokens, temperature, top_k, top_p, seed):
        options = (digits(tokens, 1, 10000), real(temperature, 10), digits(top_k, 0, 9999999999), real(top_p, 1),
                   digits(seed, 0, MODULUS - 1))
        found, count, stop = self.opened().sample(text, *options)
        return [f'{found} tokens={count} stop={stop}']

    def do_close(self):
        self.opened()
        self.run = None
        return ['closed']

    def do_checkpoints(self, name):
        config = self.config(f'{name}/config.toml')
        weights = first_values(config, Dataset(self.at(config['data.path'])).size)
        lines = []
        for step in list_steps(self.at(name)):
            try:
                read_checkpoint(self.at(name), step, weights)
                lines.append(f'step={step} good')
            except Fault as fault:
                lines.append(f'step={step} {fault.detail}')
        return lines or ['none']

    def do_compare(self, left, right):
        return [compare(self.root, left, right)]

    def do_summary(self, name):
        return summary(read_text(self.at(f'{name}/log.jsonl')))


# Benchmark.


def benchmark(steps, width, root):
    for name in ('whole', 'parts'):
        shutil.rmtree(f'{root}/{name}', ignore_errors=True)
    corpus = make_corpus(100 + 4 * steps, 4021)
    write(f'{root}/corpus.jsonl', corpus)
    documents = read_corpus(f'{root}/corpus.jsonl')
    prepare(documents, f'{root}/data', 8192, 10)
    text = f'''[model]
width = {width}
heads = 4
layers = 2
context = 64
dropout = 0.1
seed = 11
[data]
path = "data"
batch = 8
accumulate = 2
seed = 12
[optimizer]
rate = 0.003
decay = 0.05
[schedule]
steps = {steps}
warmup = {steps // 10}
[evaluation]
every = {max(1, steps // 4)}
batches = 4
[checkpoints]
every = {steps // 2}
keep = 3
[log]
every = {max(1, steps // 10)}
'''
    write(f'{root}/config.toml', text.encode())
    config = Config(text.encode())
    run, losses = Run(root, config, 'whole'), []
    while not run.state['finished']:
        run.step()
        losses.append(run.loss)
    os.makedirs(f'{root}/parts/checkpoints')
    for name in ('config.toml', 'log.jsonl'):
        shutil.copy(f'{root}/whole/{name}', f'{root}/parts/{name}')
    half = f'checkpoints/step-{steps // 2:08d}'
    shutil.copytree(f'{root}/whole/{half}', f'{root}/parts/{half}')
    run = Run(root, config, 'parts')
    while not run.state['finished']:
        run.step()
    answer = compare(root, 'whole', 'parts')
    if not answer.startswith('same') and F is np.float32:
        raise Fault('compare', answer)
    lines, written = [*run.dataset.lines(), run.place()], 0
    settings = [(0, 0, 1), (0.8, 0, 1), (1, 10, 1), (1, 0, 0.9)]
    for i, document in enumerate(documents[9::10][:4]):
        text, count, _ = run.sample(document.split(' ')[0], 48, *settings[i], 100 + i)
        written += count
        lines.append(text)
    s = run.state
    checksum = fnv(''.join(line + '\n' for line in lines).encode(), fnv(corpus))
    print(f'training_run steps={steps} width={width} parameters={sum(w.size for w in run.model.w.values())} '
          f'tokens={s["tokens"]} epoch={run.loader.epoch} clipped={s["clipped"]} first={losses[0]:.2f} '
          f'last={losses[-1]:.2f} best={s["best_loss"]:.2f} best_step={s["best_step"]} written={written} '
          f'checksum={checksum:016x}')


def main(words):
    if words == ['expected']:
        for script in sorted(pathlib.Path(__file__).parent.glob('*.script')):
            with tempfile.TemporaryDirectory() as root:
                lines = []
                Script(root, lines.append).execute(script.read_text())
            script.with_suffix('.out').write_text(''.join(line + '\n' for line in lines))
    elif len(words) == 3 and words[0] == 'script':
        Script(words[2]).execute(read_text(words[1]))
    elif len(words) == 2 and words[0] == 'train':
        run = Run(words[1], Config(read(f'{words[1]}/config.toml')), 'run')
        while not run.state['finished']:
            try:
                run.step()
            finally:
                for line in run.take_lines():
                    print(line)
    elif len(words) == 3 and all(re.fullmatch('[0-9]{1,18}', w) for w in words[:2]):
        steps, width = int(words[0]), int(words[1])
        if not (2 <= steps <= 100000 and steps % 2 == 0 and 4 <= width <= 1024 and width % 4 == 0):
            raise Fault('the arguments are out of range')
        benchmark(steps, width, words[2])
    else:
        raise Fault('usage')


if __name__ == '__main__':
    try:
        main(sys.argv[1:])
    except Fault as fault:
        print(fault)
        sys.exit(1)
