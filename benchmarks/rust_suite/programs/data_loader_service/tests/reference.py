#!/usr/bin/env python3
"""A plain version of SPEC.md that makes the expected output of the tests.

    python3 reference.py script <file> <dir>
    python3 reference.py <batches> <dir>

It has no sockets and no threads: a server is an object that takes frames and
gives frames. It favours being easy to check over being fast.
"""
import base64
import json
import pathlib
import re
import struct
import sys
import zlib

DAMAGE = {'missing', 'size', 'checksum', 'truncated', 'header', 'format', 'samples'}
NAMES = {129: 'welcome', 130: 'batch', 131: 'end', 132: 'position', 133: 'stats', 134: 'bye', 135: 'address', 136: 'error'}
CODES = {name: code for code, name in NAMES.items()}


class Fault(Exception):
    def __init__(self, code, detail):
        super().__init__(f'{code} {detail}')
        self.code, self.detail = code, detail


class Damage(Exception):
    pass


# Common rules.

def fnv(data, state=14695981039346656037):
    for byte in data:
        state = ((state ^ byte) * 1099511628211) & 0xFFFFFFFFFFFFFFFF
    return state


def hexhash(data):
    return f'{fnv(data):016x}'


def crc(data):
    return f'{zlib.crc32(data):08x}'


def seed_of(*numbers):
    return fnv(b''.join(struct.pack('<Q', n) for n in numbers)) % 2147483646 + 1


class Rng:
    def __init__(self, state):
        self.state = state

    def next(self):
        self.state = self.state * 48271 % 2147483647
        return self.state


def dumps(value):
    return json.dumps(value, sort_keys=True, ensure_ascii=False, separators=(',', ':'))


def whole(value):
    if isinstance(value, bool):
        return None
    if isinstance(value, float) and value.is_integer():
        value = int(value)
    return value if isinstance(value, int) and -2**63 <= value < 2**63 else None


def refuse(_):
    raise ValueError


def parse(data):
    if sum(data.count(c) for c in b',[{') > 200000:
        raise ValueError
    value = json.loads(data.decode('utf-8'), parse_constant=refuse)
    json.dumps(value, ensure_ascii=False).encode('utf-8')
    return value


def is_path(value):
    return isinstance(value, str) and value != '' and value[0] != '/' and '..' not in value.split('/')


def read(folder, name):
    try:
        return (folder / name).read_bytes()
    except OSError:
        raise Fault('io', name) from None


def write(folder, name, data):
    try:
        (folder / name).write_bytes(data)
    except OSError:
        raise Fault('io', name) from None


def read_object(folder, name):
    data = read(folder, name)
    try:
        value = parse(data)
    except ValueError:
        raise Fault('json', name) from None
    if not isinstance(value, dict):
        raise Fault('json', name)
    return value


# Vocabulary.

class Vocab:
    def __init__(self, tokens):
        self.tokens = tokens
        self.ids = {token: i for i, token in enumerate(tokens)}
        self.longest = max(map(len, tokens))
        self.n = len(tokens)

    def encode(self, text):
        found, at = [], 0
        while at < len(text):
            for size in range(min(self.longest, len(text) - at), 0, -1):
                token = self.ids.get(text[at:at + size])
                if token is not None:
                    found.append(token)
                    at += size
                    break
        return found

    def decode(self, ids):
        data = b''.join(self.tokens[i] for i in ids if 0 <= i < self.n)
        out = []
        while data:
            for size in (1, 2, 3, 4):
                try:
                    out.append(data[:size].decode())
                    data = data[size:]
                    break
                except UnicodeDecodeError:
                    pass
            else:
                out.append('\ufffd')
                data = data[1:]
        return ''.join(out)


def load_vocab(folder, name):
    lines = read(folder, name).split(b'\n')
    fault = Fault('vocab', name)
    if lines.pop() != b'':
        raise fault
    try:
        tokens = [base64.b64decode(line, validate=True) for line in lines]
    except ValueError:
        raise fault from None
    if [base64.b64encode(token) for token in tokens] != lines:
        raise fault
    if tokens[:256] != [bytes([i]) for i in range(256)] or len(tokens) > 65000 or len(set(tokens)) != len(tokens):
        raise fault
    if any(not 1 <= len(token) <= 64 for token in tokens):
        raise fault
    return Vocab(tokens)


# Shards. A sample is (key, prompt count, tokens).

def octal(field):
    text = field.lstrip(b' ')
    digits = 0
    while digits < len(text) and text[digits] in b'01234567':
        digits += 1
    if digits == 0 or (digits < len(text) and text[digits] not in b' \0'):
        raise Damage('header')
    return int(text[:digits], 8)


def pax_name(data):
    name = None
    while data:
        head, space, _ = data.partition(b' ')
        if not space or not head.isdigit() or len(head) > 9:
            raise Damage('header')
        size = int(head)
        if size > len(data) or size < len(head) + 3 or data[size - 1:size] != b'\n':
            raise Damage('header')
        key, equals, value = data[len(head) + 1:size - 1].partition(b'=')
        if not equals:
            raise Damage('header')
        if key == b'path':
            name = value
        data = data[size:]
    return name


def tar_files(data):
    files, at, long_name, path_name = [], 0, None, None
    while True:
        head = data[at:at + 512]
        if len(head) < 512:
            raise Damage('truncated')
        if head == bytes(512):
            return files
        size, total = octal(head[124:136]), octal(head[148:156])
        if total != sum(head[:148]) + 8 * 32 + sum(head[156:]):
            raise Damage('header')
        end = at + 512 + (size + 511) // 512 * 512
        if end > len(data):
            raise Damage('truncated')
        body, kind = data[at + 512:at + 512 + size], head[156:157]
        at = end
        if kind == b'L':
            long_name = body.split(b'\0')[0]
            continue
        if kind == b'x':
            found = pax_name(body)
            path_name = found if found is not None else path_name
            continue
        name = head[:100].split(b'\0')[0]
        prefix = head[345:500].split(b'\0')[0]
        if head[257:263] == b'ustar\0' and prefix:
            name = prefix + b'/' + name
        name = path_name if path_name is not None else long_name if long_name is not None else name
        long_name = path_name = None
        try:
            text = name.decode()
        except UnicodeDecodeError:
            raise Damage('header') from None
        if kind in (b'0', b'\0'):
            files.append((text, body))


def token_file(data, n):
    if len(data) < 12 or data[:4] != b'TOK1':
        raise Damage('format')
    count, prompt = struct.unpack('<II', data[4:12])
    if prompt > count:
        raise Damage('format')
    tokens, at = [], 12
    while len(tokens) < count:
        value = shift = 0
        while True:
            if at >= len(data) or shift > 14:
                raise Damage('format')
            byte = data[at]
            at += 1
            value |= (byte & 127) << shift
            shift += 7
            if byte < 128:
                break
        if value >= n:
            raise Damage('format')
        tokens.append(value)
    if at != len(data):
        raise Damage('format')
    return prompt, tokens


def object_of(data):
    try:
        value = parse(data)
    except ValueError:
        raise Damage('format') from None
    if not isinstance(value, dict):
        raise Damage('format')
    return value


def tar_samples(data, vocab):
    groups = []
    for name, body in tar_files(data):
        folder, slash, last = name.rpartition('/')
        stem, dot, extension = last.partition('.')
        if not dot or not extension:
            continue
        key = folder + slash + stem
        if not groups or groups[-1][0] != key:
            groups.append((key, []))
        groups[-1][1].append((extension, body))
    found = []
    for key, files in groups:
        parts = dict(files)
        prompt, text, tokens = '', None, None
        for i, (extension, body) in enumerate(files):
            if extension in [other for other, _ in files[:i]]:
                raise Damage('format')
            if extension == 'txt':
                try:
                    text = body.decode()
                except UnicodeDecodeError:
                    raise Damage('format') from None
            elif extension == 'tok':
                tokens = token_file(body, vocab.n)
            elif extension == 'json':
                value = object_of(body)
                if 'txt' in parts and 'prompt' in value:
                    prompt = value['prompt']
                    if not isinstance(prompt, str):
                        raise Damage('format')
        if (text is None) == (tokens is None):
            raise Damage('format')
        found.append((key, *(tokens if text is None else text_tokens(prompt, text, vocab))))
    return found


def text_tokens(prompt, text, vocab):
    head = vocab.encode(prompt.encode())
    return len(head), head + vocab.encode(text.encode())


def json_lines(data):
    found = []
    lines = data.split(b'\n')
    if lines[-1] == b'':
        lines.pop()
    for i, line in enumerate(lines):
        value = object_of(line)
        key, prompt, text = value.get('id', str(i)), value.get('prompt', ''), value.get('text')
        if not all(isinstance(part, str) for part in (key, prompt, text)):
            raise Damage('format')
        found.append((key, prompt, text, 'prompt' in value))
    return found


def read_samples(kind, data, vocab):
    if kind == 'tar':
        return tar_samples(data, vocab)
    return [(key, *text_tokens(prompt, text, vocab)) for key, prompt, text, _ in json_lines(data)]


# Manifests and configurations.

class Manifest:
    def __init__(self, folder, name):
        value = read_object(folder, name)

        def need(good, place):
            if not good:
                raise Fault('manifest', f'{name}: {place}')

        need(value.get('format') == 'shards-1', 'format')
        self.name, self.kind = value.get('name'), value.get('kind')
        need(isinstance(self.name, str) and self.name != '', 'name')
        need(self.kind in ('jsonl', 'tar'), 'kind')
        shards = value.get('shards')
        need(isinstance(shards, list) and shards, 'shards')
        self.shards, names, total = [], set(), 0
        for i, shard in enumerate(shards):
            place = f'shards[{i}]'
            need(isinstance(shard, dict), place)
            file, size, check, count = shard.get('file'), whole(shard.get('bytes')), shard.get('crc32'), whole(shard.get('samples'))
            need(is_path(file) and file not in names, place + '.file')
            names.add(file)
            need(size is not None and 0 <= size <= 2**40, place + '.bytes')
            need(isinstance(check, str) and len(check) == 8 and all(c in '0123456789abcdef' for c in check), place + '.crc32')
            need(count is not None and 0 <= count <= 2**40, place + '.samples')
            total += count
            self.shards.append((file, size, check, count))
        need(whole(value.get('samples')) == total, 'samples')
        self.folder = (folder / name).parent

    def open(self, index, vocab):
        file, size, check, count = self.shards[index]
        try:
            data = (self.folder / file).read_bytes()
        except OSError:
            raise Damage('missing') from None
        if len(data) != size:
            raise Damage('size')
        if crc(data) != check:
            raise Damage('checksum')
        found = read_samples(self.kind, data, vocab)
        if len(found) != count:
            raise Damage('samples')
        return found


def path_field(value):
    return is_path(value)


def number_field(low, high):
    return lambda value: whole(value) is not None and low <= whole(value) <= high


def word_field(*words):
    return lambda value: isinstance(value, str) and value in words


def flag_field(value):
    return isinstance(value, bool)


NEEDED = object()
DATASET = [('manifest', path_field, NEEDED), ('weight', number_field(1, 1000000), 1), ('epochs', number_field(0, 1000000), 0),
           ('min_tokens', number_field(1, 1000000), 1), ('max_tokens', number_field(0, 1000000), 0)]
FIELDS = [('seed', number_field(1, 2147483646), NEEDED), ('vocab', path_field, NEEDED), ('datasets', None, NEEDED),
          ('mixing', word_field('random', 'even'), 'random'), ('shuffle_shards', flag_field, True),
          ('buffer', number_field(1, 65536), 256), ('packing', word_field('split', 'fit'), 'split'),
          ('open_rows', number_field(1, 64), 1), ('sequence', number_field(2, 32768), NEEDED), ('batch', number_field(1, 4096), NEEDED),
          ('partial', flag_field, True), ('ranks', number_field(1, 64), 1), ('workers', number_field(1, 16), 1),
          ('prefetch', number_field(1, 1024), 4), ('damaged', word_field('fail', 'skip'), 'fail')]


def read_fields(value, table, place):
    for name in sorted(value, key=lambda name: name.encode()):
        if name not in [row[0] for row in table]:
            raise Fault('config', place + name)
    found = {}
    for name, good, default in table:
        if name not in value:
            if default is NEEDED:
                raise Fault('config', place + name)
            found[name] = default
        elif name == 'datasets':
            sets = value[name]
            if not isinstance(sets, list) or not 1 <= len(sets) <= 16:
                raise Fault('config', name)
            found[name] = []
            for i, item in enumerate(sets):
                if not isinstance(item, dict):
                    raise Fault('config', f'datasets[{i}]')
                found[name].append(read_fields(item, DATASET, f'datasets[{i}].'))
        else:
            if not good(value[name]):
                raise Fault('config', place + name)
            found[name] = whole(value[name]) if whole(value[name]) is not None else value[name]
            if name == 'batch' and found['batch'] * found['sequence'] > 4194304:
                raise Fault('config', name)
    return found


class Config:
    def __init__(self, folder, name):
        self.fields = read_fields(read_object(folder, name), FIELDS, '')
        self.__dict__.update(self.fields)
        self.lanes = self.ranks * self.workers
        self.vocabulary = load_vocab(folder, self.vocab)
        self.manifests = []
        for i, item in enumerate(self.datasets):
            manifest = Manifest(folder, item['manifest'])
            if manifest.name in [other.name for other in self.manifests]:
                raise Fault('config', f'datasets[{i}].name')
            if len(manifest.shards) < self.lanes:
                raise Fault('config', f'datasets[{i}].shards')
            self.manifests.append(manifest)
        lines = [dumps({k: v for k, v in self.fields.items() if k != 'prefetch'}), hexhash(read(folder, self.vocab))]
        lines += [hexhash(read(folder, item['manifest'])) for item in self.datasets]
        self.fingerprint = hexhash(''.join(line + '\n' for line in lines).encode())

    def order(self, dataset, epoch):
        places = list(range(len(self.manifests[dataset].shards)))
        if self.shuffle_shards:
            rng = Rng(seed_of(self.seed, 1, dataset, epoch))
            for i in range(len(places) - 1, 0, -1):
                j = rng.next() % (i + 1)
                places[i], places[j] = places[j], places[i]
        return places


# Lanes. A sample in a buffer is (shard, sample, prompt, tokens). A piece is
# (dataset, that sample, start, length).

class Source:
    def __init__(self, config, dataset, lane):
        self.config, self.dataset, self.lane = config, dataset, lane
        self.manifest = config.manifests[dataset]
        self.options = config.datasets[dataset]
        self.bad, self.buffer, self.ended = [], [], False
        self.long = self.short = self.samples = self.tokens = self.shards = 0
        self.epoch = -1
        self.start_epoch()

    def start_epoch(self):
        self.epoch += 1
        self.given = self.opened = 0
        self.sample, self.current = -1, None
        self.rng = Rng(seed_of(self.config.seed, 2, self.dataset, self.epoch, self.lane))
        self.mine = self.config.order(self.dataset, self.epoch)[self.lane::self.config.lanes]

    def open(self, index):
        try:
            return self.manifest.open(index, self.config.vocabulary)
        except Damage as damage:
            raise Fault('shard', f'{self.manifest.shards[index][0]}: {damage}') from None

    def read(self):
        """The next sample of the epoch that is not dropped, or None."""
        while True:
            while self.sample < 0:
                if self.opened == len(self.mine):
                    return None
                index = self.mine[self.opened]
                try:
                    self.current = self.open(index)
                    self.sample = 0 if self.current else -1
                except Fault as fault:
                    if self.config.damaged == 'fail':
                        raise
                    if index not in [other for other, _ in self.bad]:
                        self.bad.append((index, fault.detail.rpartition(': ')[2]))
                self.opened += 1
                self.shards += 1
            _, prompt, tokens = self.current[self.sample]
            found = (self.mine[self.opened - 1], self.sample, prompt, tokens)
            self.sample = self.sample + 1 if self.sample + 1 < len(self.current) else -1
            if len(tokens) < self.options['min_tokens']:
                self.short += 1
            elif 0 < self.options['max_tokens'] < len(tokens):
                self.long += 1
            else:
                return found

    def draw(self):
        while True:
            while len(self.buffer) < self.config.buffer:
                found = self.read()
                if found is None:
                    break
                self.buffer.append(found)
            if self.buffer:
                break
            if self.given == 0 or self.epoch + 1 == self.options['epochs']:
                self.ended = True
                return None
            self.start_epoch()
        i = self.rng.next() % len(self.buffer)
        found = self.buffer[i]
        self.buffer[i] = self.buffer[-1]
        self.buffer.pop()
        self.given += 1
        self.samples += 1
        self.tokens += len(found[3]) + 1
        return found

    def save(self):
        return {'bad': [f'{i}.{code}' for i, code in self.bad], 'buffer': ' '.join(f'{s[0]}.{s[1]}' for s in self.buffer),
                'ended': self.ended, 'epoch': self.epoch, 'given': self.given, 'generator': self.rng.state, 'long': self.long,
                'short': self.short, 'opened': self.opened, 'sample': self.sample, 'samples': self.samples, 'tokens': self.tokens,
                'shards': self.shards}

    def restore(self, saved, cache):
        self.epoch = saved['epoch'] - 1
        self.start_epoch()
        self.rng.state = saved['generator']
        for name in ('ended', 'given', 'long', 'short', 'opened', 'sample', 'samples', 'tokens', 'shards'):
            setattr(self, name, saved[name])
        self.bad = [(int(i), code) for i, code in (item.split('.') for item in saved['bad'])]
        if self.sample >= 0:
            self.current = self.load(self.mine[self.opened - 1], cache)
            if self.sample >= len(self.current):
                raise Fault('position', 'state')
        self.buffer = [self.find(*map(int, item.split('.')), cache) for item in saved['buffer'].split(' ') if item]

    def load(self, index, cache):
        if (self.dataset, index) not in cache:
            cache[self.dataset, index] = self.open(index)
        return cache[self.dataset, index]

    def find(self, shard, sample, cache):
        samples = self.load(shard, cache)
        if sample >= len(samples):
            raise Fault('position', 'state')
        return (shard, sample, *samples[sample][1:])


class Lane:
    def __init__(self, config, number):
        self.config, self.number = config, number
        self.sources = [Source(config, d, number) for d in range(len(config.datasets))]
        self.mixer = Rng(seed_of(config.seed, 3, number) if config.mixing == 'random' else 1)
        self.credits = [0] * len(self.sources)
        self.done, self.open, self.finished = [], [], False
        self.padding = self.rows = self.truncated = 0

    def choose(self):
        live = [d for d, source in enumerate(self.sources) if not source.ended]
        weights = [self.config.datasets[d]['weight'] for d in live]
        if self.config.mixing == 'random':
            x = self.mixer.next() % sum(weights)
            for d, weight in zip(live, weights):
                if x < weight:
                    return d
                x -= weight
        for d, weight in zip(live, weights):
            self.credits[d] += weight
        best = max(live, key=lambda d: (self.credits[d], -d))
        self.credits[best] -= sum(weights)
        return best

    def add(self, d, sample):
        size, length = len(sample[3]) + 1, self.config.sequence

        def used(row):
            return sum(piece[3] for piece in row)

        if self.config.packing == 'split':
            start = 0
            while start < size:
                if not self.open:
                    self.open.append([])
                part = min(length - used(self.open[0]), size - start)
                self.open[0].append((d, sample, start, part))
                start += part
                if used(self.open[0]) == length:
                    self.done.append(self.open.pop())
            return
        if size > length:
            self.truncated += 1
            size = length
        fitting = [row for row in self.open if used(row) + size <= length]
        if fitting:
            row = fitting[0]
        else:
            if len(self.open) == self.config.open_rows:
                fullest = max(range(len(self.open)), key=lambda i: (used(self.open[i]), -i))
                self.done.append(self.open.pop(fullest))
            row = []
            self.open.append(row)
        row.append((d, sample, 0, size))
        if used(row) == length:
            self.done.append(row)
            self.open = [other for other in self.open if other is not row]

    def batch(self):
        """The rows of the next batch, or None at the end."""
        count = self.config.batch
        while len(self.done) < count and not self.finished:
            if all(source.ended for source in self.sources):
                self.done += self.open
                self.open, self.finished = [], True
                break
            d = self.choose()
            sample = self.sources[d].draw()
            if sample is None:
                self.credits[d] = 0
            else:
                self.add(d, sample)
        if not self.done or (len(self.done) < count and not self.config.partial):
            return None
        rows, self.done = self.done[:count], self.done[count:]
        self.rows += len(rows)
        self.padding += sum(self.config.sequence - sum(piece[3] for piece in row) for row in rows)
        return rows

    def save(self):
        def text(rows):
            return [' '.join(f'{d}.{s[0]}.{s[1]}.{start}.{length}' for d, s, start, length in row) for row in rows]
        return {'credits': list(self.credits), 'done': text(self.done), 'open': text(self.open), 'finished': self.finished,
                'mixer': self.mixer.state, 'padding': self.padding, 'rows': self.rows, 'truncated': self.truncated,
                'sources': [source.save() for source in self.sources]}

    def restore(self, saved):
        cache = {}
        for source, state in zip(self.sources, saved['sources']):
            source.restore(state, cache)

        def rows(texts):
            found = []
            for text in texts:
                row = []
                for piece in text.split(' '):
                    d, shard, sample, start, length = map(int, piece.split('.'))
                    entry = self.sources[d].find(shard, sample, cache)
                    if start + length > len(entry[3]) + 1:
                        raise Fault('position', 'state')
                    row.append((d, entry, start, length))
                found.append(row)
            return found

        self.done, self.open = rows(saved['done']), rows(saved['open'])
        self.credits, self.mixer.state = list(saved['credits']), saved['mixer']
        for name in ('finished', 'padding', 'rows', 'truncated'):
            setattr(self, name, saved[name])


# Positions.

def check_position(config, rank, value):
    def form(good):
        if not good:
            raise Fault('position', 'form')

    def state(good):
        if not good:
            raise Fault('position', 'state')

    def ints(holder, *names):
        for name in names:
            form(whole(holder.get(name)) is not None)
            holder[name] = whole(holder[name])

    def numbers(text, parts):
        words = text.split('.')
        form(len(words) == parts and all(w.isascii() and w.isdigit() and len(w) <= 12 for w in words))
        return list(map(int, words))

    def texts(holder, name):
        form(isinstance(holder.get(name), list) and all(isinstance(item, str) for item in holder[name]))
        return holder[name]

    value = json.loads(json.dumps(value))
    form(isinstance(value, dict))
    ints(value, 'batch', 'rank', 'turn')
    form(isinstance(value.get('fingerprint'), str) and isinstance(value.get('lanes'), list))
    later = []
    for lane in value['lanes']:
        form(isinstance(lane, dict))
        ints(lane, 'mixer', 'padding', 'rows', 'truncated')
        form(isinstance(lane.get('credits'), list) and isinstance(lane.get('finished'), bool) and isinstance(lane.get('sources'), list))
        form(all(whole(credit) is not None for credit in lane['credits']))
        rows = {name: [[numbers(piece, 5) for piece in row.split(' ')] for row in texts(lane, name)] for name in ('done', 'open')}
        for source in lane['sources']:
            form(isinstance(source, dict))
            ints(source, 'epoch', 'given', 'generator', 'long', 'opened', 'sample', 'samples', 'shards', 'short', 'tokens')
            form(isinstance(source.get('buffer'), str) and isinstance(source.get('ended'), bool))
            for item in texts(source, 'bad'):
                index, dot, code = item.partition('.')
                form(dot and code in DAMAGE)
                numbers(index, 1)
        buffers = [[numbers(item, 2) for item in source['buffer'].split(' ')] if source['buffer'] else [] for source in lane['sources']]
        later.append((rows, buffers))
    if value['fingerprint'] != config.fingerprint:
        raise Fault('position', 'fingerprint')
    if value['rank'] != rank:
        raise Fault('position', 'rank')
    state(value['batch'] >= 0 and 0 <= value['turn'] < config.workers and len(value['lanes']) == config.workers)
    for lane, (rows, buffers) in zip(value['lanes'], later):
        sizes = [len(manifest.shards) for manifest in config.manifests]
        state(len(lane['credits']) == len(sizes) and len(lane['sources']) == len(sizes))
        state(1 <= lane['mixer'] <= 2147483646 and min(lane['padding'], lane['rows'], lane['truncated']) >= 0)
        state(len(rows['open']) <= (1 if config.packing == 'split' else config.open_rows))
        for row in rows['done'] + rows['open']:
            state(all(d < len(sizes) and shard < sizes[d] and length >= 1 for d, shard, _, _, length in row))
            state(sum(piece[4] for piece in row) <= config.sequence)
        number = value['rank'] * config.workers + value['lanes'].index(lane)
        for source, buffer, size in zip(lane['sources'], buffers, sizes):
            names = ('epoch', 'given', 'long', 'opened', 'samples', 'shards', 'short', 'tokens')
            state(min(source[name] for name in names) >= 0 and 1 <= source['generator'] <= 2147483646 and source['sample'] >= -1)
            state(source['opened'] <= len(range(number, size, config.lanes)) and (source['opened'] > 0 or source['sample'] == -1))
            state(len(buffer) <= config.buffer and all(shard < size for shard, _ in buffer))
            state(all(int(item.partition('.')[0]) < size for item in source['bad']))
    return value


# A rank and its server.

class Feed:
    """The batches of one rank, one after the other."""

    def __init__(self, config, rank, position=None):
        self.config, self.rank = config, rank
        self.lanes = [Lane(config, rank * config.workers + w) for w in range(config.workers)]
        self.faults = [None] * config.workers
        self.ended = [False] * config.workers
        self.number = self.turn = 0
        if position is not None:
            self.number, self.turn = position['batch'], position['turn']
            for w, lane in enumerate(self.lanes):
                try:
                    lane.restore(position['lanes'][w])
                except Fault as fault:
                    self.faults[w] = fault
        self.saved = [None if fault else lane.save() for lane, fault in zip(self.lanes, self.faults)]
        if position is not None:
            self.saved = [lane for lane in position['lanes']]

    def next(self):
        """The next batch as (number, worker, rows, payload), or None."""
        for step in range(self.config.workers):
            w = (self.turn + step) % self.config.workers
            if self.ended[w]:
                continue
            if self.faults[w]:
                raise self.faults[w]
            try:
                rows = self.lanes[w].batch()
            except Fault as fault:
                self.faults[w] = fault
                raise
            if rows is None:
                self.ended[w] = True
                continue
            number = self.number
            self.number += 1
            self.turn = (w + 1) % self.config.workers
            self.saved[w] = self.lanes[w].save()
            return number, w, len(rows), self.payload(number, w, rows)
        return None

    def payload(self, number, w, rows):
        length, n = self.config.sequence, self.config.vocabulary.n
        tokens, segments, mask = [], [], []
        for row in rows:
            for i, (_, (_, _, prompt, body), start, size) in enumerate(row):
                tokens += (body + [n + 1])[start:start + size]
                segments += [i + 1] * size
                mask += [at >= prompt for at in range(start, start + size)]
            rest = -len(tokens) % length
            tokens += [n] * rest
            segments += [0] * rest
            mask += [False] * rest
        bits = bytes(sum(bit << k for k, bit in enumerate(mask[i:i + 8])) for i in range(0, len(mask), 8))
        return struct.pack('<QIIHH', number, len(rows), length, w, 0) + struct.pack(f'<{len(tokens)}H', *tokens) + \
            struct.pack(f'<{len(tokens)}H', *segments) + bits

    def position(self):
        return {'batch': self.number, 'fingerprint': self.config.fingerprint, 'lanes': list(self.saved), 'rank': self.rank, 'turn': self.turn}


def fill_of(used, places):
    units = (10000 * used + places // 2) // places if places else 0
    return f'{units // 10000}.{units % 10000:04}'


def stats_of(config, position):
    lanes = position['lanes']

    def total(name):
        return sum(lane[name] for lane in lanes)

    sets = []
    for d, manifest in enumerate(config.manifests):
        parts = [lane['sources'][d] for lane in lanes]
        sets.append({'name': manifest.name, 'epoch': max(part['epoch'] for part in parts),
                     'damaged': [f"{manifest.shards[int(i)][0]} {code}" for part in parts for i, code in (x.split('.') for x in part['bad'])],
                     **{name: sum(part[name] for part in parts) for name in ('long', 'samples', 'shards', 'short', 'tokens')}})
    places = total('rows') * config.sequence
    return {'batches': position['batch'], 'datasets': sets, 'fill': fill_of(places - total('padding'), places),
            'padding': total('padding'), 'rows': total('rows'), 'truncated': total('truncated')}


def frame(kind, payload):
    return struct.pack('<2sBBII', b'DL', 1, kind, len(payload), zlib.crc32(payload)) + payload


class Session:
    """A connection to a rank's address. `answers` are the frames sent back."""

    def __init__(self, server, rank):
        self.server, self.rank, self.config = server, rank, server.config
        self.data, self.answers, self.closed, self.feed = b'', [], False, None

    def say(self, name, value):
        payload = value if isinstance(value, bytes) else dumps(value).encode()
        self.answers.append((CODES[name], payload))

    def fault(self, fault, fatal=False):
        self.say('error', {'code': fault.code, 'detail': fault.detail, 'fatal': fatal})
        self.closed = self.closed or fatal

    def send(self, data):
        if self.closed:
            return
        self.data += data
        while len(self.data) >= 12 and not self.closed:
            magic, version, kind, size, check = struct.unpack('<2sBBII', self.data[:12])
            for good, detail in ((magic == b'DL', 'magic'), (version == 1, 'version'), (size <= 16777216, 'length')):
                if not good:
                    return self.fault(Fault('frame', detail), True)
            if len(self.data) < 12 + size:
                return
            payload, self.data = self.data[12:12 + size], self.data[12 + size:]
            if zlib.crc32(payload) != check:
                return self.fault(Fault('frame', 'checksum'), True)
            try:
                self.handle(kind, payload)
            except Fault as fault:
                self.fault(fault, True)

    def handle(self, kind, payload):
        if self.feed is None:
            if kind != 1:
                raise Fault('state', 'hello')
            return self.hello(payload)
        if kind == 1:
            raise Fault('state', 'hello')
        if kind not in (2, 3, 4, 5):
            raise Fault('state', 'type')
        if len(payload) != {2: 12, 3: 8, 4: 0, 5: 8}[kind]:
            raise Fault('request', 'length')
        if kind == 2:
            self.next(*struct.unpack('<IQ', payload))
        elif kind == 3:
            batch = struct.unpack('<Q', payload)[0]
            if batch not in self.history:
                return self.fault(Fault('flow', 'batch'))
            self.say('position', self.history[batch])
        elif kind == 4:
            self.say('stats', stats_of(self.config, self.feed.position()))
        else:
            received = struct.unpack('<Q', payload)[0]
            if self.commit(received):
                self.say('bye', {'received': received})
                self.closed = True

    def hello(self, payload):
        try:
            value = parse(payload)
        except ValueError:
            raise Fault('request', 'hello') from None
        if not isinstance(value, dict) or not isinstance(value.get('client'), str) or whole(value.get('rank')) is None:
            raise Fault('request', 'hello')
        start = value.get('start')
        if not isinstance(start, dict) and start not in ('begin', 'committed'):
            raise Fault('request', 'hello')
        if whole(value['rank']) != self.rank:
            raise Fault('rank', str(whole(value['rank'])))
        if start == 'begin':
            position = None
        elif start == 'committed':
            position = self.server.committed.get(self.rank)
        else:
            position = check_position(self.config, self.rank, start)
        self.feed = Feed(self.config, self.rank, position)
        self.history = {self.feed.number: self.feed.position()}
        self.server.committed[self.rank] = self.feed.position()
        config = self.config
        self.say('welcome', {'batch': self.feed.number, 'end': config.vocabulary.n + 1, 'fingerprint': config.fingerprint,
                             'padding': config.vocabulary.n, 'rank': self.rank, 'ranks': config.ranks, 'rows': config.batch,
                             'sequence': config.sequence, 'vocabulary': config.vocabulary.n + 2, 'workers': config.workers})

    def commit(self, received):
        if received not in self.history:
            self.fault(Fault('flow', 'received'))
            return False
        self.server.committed[self.rank] = self.history[received]
        self.history = {n: position for n, position in self.history.items() if n >= received}
        return True

    def next(self, count, received):
        if received in self.history and (count == 0 or self.feed.number + count - received > 64):
            return self.fault(Fault('flow', 'window'))
        if not self.commit(received):
            return
        for _ in range(count):
            try:
                batch = self.feed.next()
            except Fault as fault:
                return self.fault(fault)
            if batch is None:
                return self.say('end', {'batches': self.feed.number})
            self.history[self.feed.number] = self.feed.position()
            self.say('batch', batch[3])


class Server:
    def __init__(self, config):
        self.config, self.committed = config, {}


# Making data.

ONSETS = 'b c d f g l m n p r s t v w st tr'.split()
VOWELS = 'a e i o u ai é ou'.split()
CODAS = ['', 'n', 'r', 's', 'l', 'ng', 't', 'm']
MARKS = ['.', '?', '!', '...']


class Writer:
    def __init__(self, seed):
        self.rng = Rng(seed)
        self.lexicon = lexicon(4242)

    def word(self):
        first = self.rng.next() % 600
        return self.lexicon[min(first, self.rng.next() % 600)]

    def sentence(self):
        text = ' '.join([self.word() for _ in range(self.rng.next() % 8 + 3)])
        return text[0].upper() + text[1:] + MARKS[self.rng.next() % 4]

    def paragraph(self):
        return ' '.join([self.sentence() for _ in range(self.rng.next() % 5 + 1)])

    def line(self):
        indent = '    ' * (self.rng.next() % 3)
        return indent + self.word() + '(' + self.word() + ', "' + self.word() + '")\n'

    def sample(self, style):
        if style == 'prose':
            return {'text': '\n'.join([self.paragraph() for _ in range(self.rng.next() % 3 + 1)])}
        if style == 'chat':
            return {'prompt': self.sentence(), 'text': self.paragraph()}
        return {'text': ''.join([self.line() for _ in range(self.rng.next() % 6 + 2)])}


def lexicon(seed):
    rng, words = Rng(seed), []
    for _ in range(600):
        word = ''
        for _ in range(rng.next() % 3 + 1):
            r = rng.next()
            word += ONSETS[r % 16] + VOWELS[r // 16 % 8]
        words.append(word + CODAS[rng.next() % 8])
    return words


def make_vocab(seed, count):
    tokens = {bytes([i]): None for i in range(256)}
    texts = [onset + vowel for onset in ONSETS for vowel in VOWELS]
    for word in lexicon(seed):
        texts += [' ' + word, word]
    for text in texts:
        if len(tokens) < count:
            tokens.setdefault(text.encode())
    return b''.join(base64.b64encode(token) + b'\n' for token in tokens)


def tar_header(name, size, kind):
    head = bytearray(512)
    head[:len(name)] = name
    head[100:124] = b'0000644\0' + b'0000000\0' * 2
    head[124:148] = b'%011o\0' % size + b'0' * 11 + b'\0'
    head[148:156] = b' ' * 8
    head[156:157] = kind
    head[257:265] = b'ustar\0' + b'00'
    head[148:156] = b'%06o\0 ' % sum(head)
    return bytes(head)


def tar_entry(name, data):
    out = b''
    if len(name) > 100:
        full = name + b'\0'
        out = tar_header(b'././@LongLink', len(full), b'L') + full + bytes(-len(full) % 512)
    return out + tar_header(name[:100], len(data), b'0') + data + bytes(-len(data) % 512)


def make_tokens(prompt, text, vocab):
    count, tokens = text_tokens(prompt, text, vocab)
    out = bytearray(b'TOK1' + struct.pack('<II', len(tokens), count))
    for token in tokens:
        while token >= 128:
            out.append(token & 127 | 128)
            token >>= 7
        out.append(token)
    return bytes(out)


def make_shards(folder, name, layout, per_shard, source, data, vocab):
    try:
        samples = json_lines(data)
    except Damage:
        raise Fault('shard', f'{source}: format') from None
    if not samples:
        raise Fault('shard', f'{source}: samples')
    lines, shards = data.split(b'\n'), []
    for i, start in enumerate(range(0, len(samples), per_shard)):
        group = samples[start:start + per_shard]
        if layout == 'jsonl':
            file, body = f'{name}-{i:05}.jsonl', b''.join(line + b'\n' for line in lines[start:start + per_shard][:len(group)])
        else:
            file, body = f'{name}-{i:05}.tar', b''
            for key, prompt, text, has_prompt in group:
                key = bytes(c if chr(c).isalnum() and c < 128 or c in b'-_' else 95 for c in key.encode())
                if layout == 'tok':
                    body += tar_entry(key + b'.tok', make_tokens(prompt, text, vocab))
                    continue
                body += tar_entry(key + b'.txt', text.encode())
                if has_prompt:
                    body += tar_entry(key + b'.json', dumps({'prompt': prompt}).encode())
            body += bytes(1024)
        write(folder, file, body)
        shards.append({'file': file, 'bytes': len(body), 'crc32': crc(body), 'samples': len(group)})
    manifest = {'format': 'shards-1', 'name': name, 'kind': 'jsonl' if layout == 'jsonl' else 'tar', 'samples': len(samples), 'shards': shards}
    text = dumps(manifest).encode() + b'\n'
    write(folder, f'{name}.json', text)
    return f'{len(shards)} {len(samples)} {crc(text)}'


def make_dataset(folder, name, layout, style, seed, shards, samples, vocab):
    writer = Writer(seed)
    lines = [dumps({'id': f'{name}-{i:06}', **writer.sample(style)}) + '\n' for i in range(shards * samples)]
    return make_shards(folder, name, layout, samples, '', ''.join(lines).encode(), vocab)


# Scripts.

class Usage(Exception):
    pass


def unescape(text):
    data, out, at = text.encode(), bytearray(), 0
    while at < len(data):
        if data[at] != 92:
            out.append(data[at])
            at += 1
            continue
        mark = data[at + 1:at + 2]
        at += 2
        if mark in (b'n', b't', b'\\') and mark:
            out += {b'n': b'\n', b't': b'\t', b'\\': b'\\'}[mark]
        elif mark == b'x' and len(data) >= at + 2 and all(c in b'0123456789abcdefABCDEF' for c in data[at:at + 2]):
            out.append(int(data[at:at + 2], 16))
            at += 2
        elif mark == b'z' and re.match(rb'[0-9]{1,6};', data[at:at + 7]):
            count = data[at:data.index(b';', at)]
            out += bytes(int(count))
            at += len(count) + 1
        else:
            raise Usage
    return bytes(out)


def number(word, low=0, high=2**40):
    if not (word.isascii() and word.isdigit()) or len(word) > 15 or not low <= int(word) <= high:
        raise Usage
    return int(word)


def choice(word, words):
    if word not in words:
        raise Usage
    return word


def batch_line(payload):
    number_, rows, _, worker, _ = struct.unpack('<QIIHH', payload[:20])
    return f'batch {number_} worker {worker} rows {rows} {crc(payload)}'


class Script:
    def __init__(self, folder):
        self.folder, self.config, self.server, self.clients = folder, None, None, {}

    def run(self, text):
        for line in text.split('\n'):
            if line == '' or line.startswith('#'):
                continue
            print('> ' + line)
            name, _, rest = line.partition(' ')
            words = rest.split(' ') if ' ' in line else []
            method = getattr(self, 'do_' + name, None)
            try:
                if method is None:
                    raise Usage
                method(rest, words)
            except Usage:
                print('error: usage ' + name)
            except Fault as fault:
                print(f'error: {fault}')

    @staticmethod
    def take(words, *counts):
        if len(words) not in counts:
            raise Usage
        return words

    @staticmethod
    def split_rest(rest, count):
        parts = rest.split(' ', count)
        if len(parts) != count + 1:
            raise Usage
        return parts

    def put(self, name, data):
        write(self.folder, name, data)
        print(len(data), crc(data))

    def do_write(self, rest, _):
        name, text = self.split_rest(rest, 1)
        self.put(name, unescape(text))

    def do_crc(self, _, words):
        data = read(self.folder, *self.take(words, 1))
        print(len(data), crc(data))

    def do_flip(self, _, words):
        name, offset, mask = self.take(words, 3)
        offset, mask = number(offset), number(mask, 0, 255)
        data = bytearray(read(self.folder, name))
        if offset >= len(data):
            raise Usage
        data[offset] ^= mask
        self.put(name, bytes(data))

    def do_cut(self, _, words):
        name, size = self.take(words, 2)
        size = number(size)
        self.put(name, read(self.folder, name)[:size])

    def do_remove(self, _, words):
        name, = self.take(words, 1)
        try:
            (self.folder / name).unlink()
        except OSError:
            raise Fault('io', name) from None

    def do_vocab(self, _, words):
        name, seed, count = self.take(words, 3)
        data = make_vocab(number(seed, 1, 2147483646), number(count, 256, 65000))
        write(self.folder, name, data)
        print(data.count(b'\n'), crc(data))

    def layout(self, name, layout, words):
        if not name or not all(c.isascii() and (c.isalnum() or c in '-_') for c in name):
            raise Usage
        choice(layout, ('jsonl', 'tar', 'tok'))
        if (layout == 'tok') != (len(words) == 1):
            raise Usage
        return lambda: load_vocab(self.folder, words[0]) if words else None

    def do_make(self, _, words):
        name, layout, style, seed, shards, samples = self.take(words, 6, 7)[:6]
        load = self.layout(name, layout, words[6:])
        choice(style, ('prose', 'chat', 'code'))
        seed, shards, samples = number(seed, 1, 2147483646), number(shards, 1, 100000), number(samples, 1, 1000000)
        print(make_dataset(self.folder, name, layout, style, seed, shards, samples, load()))

    def do_shard(self, _, words):
        name, layout, samples, source = self.take(words, 4, 5)[:4]
        load = self.layout(name, layout, words[4:])
        samples = number(samples, 1)
        vocab = load()
        print(make_shards(self.folder, name, layout, samples, source, read(self.folder, source), vocab))

    def do_encode(self, rest, _):
        name, text = self.split_rest(rest, 1)
        data = unescape(text)
        try:
            data.decode()
        except UnicodeDecodeError:
            raise Usage from None
        print(' '.join(map(str, load_vocab(self.folder, name).encode(data))))

    def do_decode(self, _, words):
        if not words:
            raise Usage
        ids = [number(word) for word in words[1:]]
        print(dumps(load_vocab(self.folder, words[0]).decode(ids)))

    def do_entries(self, _, words):
        name, = self.take(words, 1)
        try:
            for entry, body in tar_files(read(self.folder, name)):
                print(len(body), crc(body), entry)
        except Damage as damage:
            raise Fault('shard', f'{name}: {damage}') from None

    def do_samples(self, _, words):
        kind, name, vocab = self.take(words, 3)
        choice(kind, ('jsonl', 'tar'))
        vocab = load_vocab(self.folder, vocab)
        try:
            for key, prompt, tokens in read_samples(kind, read(self.folder, name), vocab):
                print(key, prompt, len(tokens))
        except Damage as damage:
            raise Fault('shard', f'{name}: {damage}') from None

    def do_manifest(self, _, words):
        manifest = Manifest(self.folder, *self.take(words, 1))
        print(manifest.name, manifest.kind, len(manifest.shards), sum(shard[3] for shard in manifest.shards))
        for shard in manifest.shards:
            print(*shard)

    def do_verify(self, _, words):
        name, vocab = self.take(words, 2)
        manifest, vocab, bad = Manifest(self.folder, name), load_vocab(self.folder, vocab), 0
        for i, shard in enumerate(manifest.shards):
            try:
                manifest.open(i, vocab)
                print(shard[0], 'ok')
            except Damage as damage:
                bad += 1
                print(shard[0], damage)
        print(f'{len(manifest.shards) - bad} good, {bad} bad')

    def do_config(self, _, words):
        name, = self.take(words, 1)
        if self.server:
            raise Usage
        config = Config(self.folder, name)
        self.config = config
        print(config.fingerprint, len(config.datasets), config.lanes, config.vocabulary.n + 2)

    def do_order(self, _, words):
        dataset, epoch = map(number, self.take(words, 2))
        if self.config is None or dataset >= len(self.config.datasets):
            raise Usage
        order = self.config.order(dataset, epoch)
        for lane in range(self.config.lanes):
            print(f'{lane}:' + ''.join(f' {shard}' for shard in order[lane::self.config.lanes]))

    def do_show(self, _, words):
        rank, first, count = map(number, self.take(words, 3))
        if self.config is None or rank >= self.config.ranks:
            raise Usage
        feed, length = Feed(self.config, rank), self.config.sequence
        while feed.number < first + count:
            batch = feed.next()
            if batch is None:
                print('end', feed.number)
                return
            at, _, rows, payload = batch
            if at < first:
                continue
            print(batch_line(payload))
            values = struct.unpack(f'<{2 * rows * length}H', payload[20:20 + 4 * rows * length])
            bits = payload[20 + 4 * rows * length:]
            for row in range(rows):
                here = range(row * length, (row + 1) * length)
                print(' '.join(str(values[i]) for i in here), '|', ' '.join(str(values[rows * length + i]) for i in here), '|',
                      ''.join(str(bits[i // 8] >> i % 8 & 1) for i in here))

    def do_serve(self, _, words):
        self.take(words, 0)
        if self.config is None or self.server:
            raise Usage
        self.server = Server(self.config)

    def running(self):
        if not self.server:
            raise Usage

    def do_stop(self, _, words):
        self.take(words, 0)
        self.running()
        self.server, self.clients = None, {}

    def do_route(self, _, words):
        rank = number(*self.take(words, 1), 0, 2**32 - 1)
        self.running()
        if rank < self.config.ranks:
            print('address 127.0.0.1:<port>')
        else:
            print(f'error: rank {rank}')
        print('bye {"received":0}')

    def client(self, name):
        self.running()
        if name not in self.clients:
            raise Usage
        return self.clients[name]

    def answer(self, client, name=None):
        """Prints the next frame and gives its type."""
        if not client.answers:
            assert client.closed, 'nothing to read'
            print('closed')
            return 0
        kind, payload = client.answers.pop(0)
        if kind == 130:
            print(batch_line(payload))
        elif kind == 136:
            value = json.loads(payload)
            print(f"error: {value['code']} {value['detail']}" + (' (fatal)' if value['fatal'] else ''))
        elif kind == 132:
            print('position', crc(payload))
            if name is not None:
                write(self.folder, name, payload)
        else:
            print(NAMES[kind], payload.decode())
        return kind

    def join(self, name, rank):
        self.running()
        rank = number(rank)
        if rank >= self.config.ranks or name in self.clients or name == '':
            raise Usage
        self.clients[name] = Session(self.server, rank)
        return self.clients[name], rank

    def do_open(self, _, words):
        name, rank = self.take(words, 2)
        self.join(name, rank)

    def do_join(self, _, words):
        name, rank, start = self.take(words, 3)
        self.running()
        rank_ = number(rank)
        if rank_ >= self.config.ranks or name in self.clients or name == '':
            raise Usage
        start = f'"{start}"' if start in ('begin', 'committed') else read(self.folder, start).decode()
        client, _ = self.join(name, rank)
        client.send(frame(1, f'{{"client":{dumps(name)},"rank":{rank_},"start":{start}}}'.encode()))
        self.answer(client)

    def do_next(self, _, words):
        name, count, received = self.take(words, 3)
        client, count, received = self.client(name), number(count, 0, 2**32 - 1), number(received)
        client.send(frame(2, struct.pack('<IQ', count, received)))
        for _ in range(max(count, 1)):
            if self.answer(client) != 130:
                break

    def do_position(self, _, words):
        name, batch, file = self.take(words, 3)
        client, batch = self.client(name), number(batch)
        client.send(frame(3, struct.pack('<Q', batch)))
        self.answer(client, file)

    def do_stats(self, _, words):
        client = self.client(*self.take(words, 1))
        client.send(frame(4, b''))
        self.answer(client)

    def do_bye(self, _, words):
        name, received = self.take(words, 2)
        client, received = self.client(name), number(received)
        client.send(frame(5, struct.pack('<Q', received)))
        if self.answer(client) == 134:
            del self.clients[name]

    def do_leave(self, _, words):
        name, = self.take(words, 1)
        self.client(name)
        del self.clients[name]

    def do_raw(self, rest, _):
        name, text = self.split_rest(rest, 1)
        self.client(name).send(unescape(text))

    def do_frame(self, rest, _):
        name, kind, text = self.split_rest(rest, 2)
        self.client(name).send(frame(number(kind, 0, 255), unescape(text)))

    def do_read(self, _, words):
        self.answer(self.client(*self.take(words, 1)))


# The benchmark.

def run_benchmark(count, folder):
    data = make_vocab(4242, 1200)
    write(folder, 'vocab.txt', data)
    vocab = load_vocab(folder, 'vocab.txt')
    size = 10 + count // 2
    make_dataset(folder, 'books', 'jsonl', 'prose', 11, 12, size, vocab)
    make_dataset(folder, 'chat', 'jsonl', 'chat', 12, 8, 2 * size, vocab)
    make_dataset(folder, 'code', 'tok', 'code', 13, 8, size, vocab)
    make_dataset(folder, 'wiki', 'tar', 'prose', 14, 6, size, vocab)
    damaged = bytearray(read(folder, 'code-00003.tar'))
    damaged[600] ^= 16
    write(folder, 'code-00003.tar', bytes(damaged))
    packed = {'seed': 2024, 'vocab': 'vocab.txt', 'sequence': 256, 'batch': 8, 'buffer': 128, 'packing': 'fit', 'open_rows': 4,
              'ranks': 2, 'workers': 2, 'damaged': 'skip',
              'datasets': [{'manifest': 'books.json', 'weight': 4}, {'manifest': 'chat.json', 'weight': 3, 'epochs': 2},
                           {'manifest': 'code.json', 'weight': 2, 'max_tokens': 200}, {'manifest': 'wiki.json', 'weight': 1, 'min_tokens': 20}]}
    split = {**packed, 'mixing': 'even', 'packing': 'split', 'batch': 4, 'sequence': 512, 'seed': 2025}
    del split['open_rows']
    write(folder, 'packed.json', dumps(packed).encode())
    write(folder, 'split.json', dumps(split).encode())
    files = b''.join(read(folder, name) for name in ('vocab.txt', 'books.json', 'chat.json', 'code.json', 'wiki.json', 'packed.json', 'split.json'))
    state, totals, places = fnv(b''), dict(batches=0, rows=0, samples=0, tokens=0, padding=0), 0
    for name, take in (('packed.json', count), ('split.json', (count + 3) // 4)):
        config = Config(folder, name)
        for rank in range(config.ranks):
            feed = Feed(config, rank)
            for i in range(take):
                if i == take // 2:
                    kept = dumps(feed.position()).encode()
                state = fnv(feed.next()[3], state)
            stats = stats_of(config, feed.position())
            state = fnv(dumps(stats).encode(), fnv(kept, state))
            for key in ('batches', 'rows', 'padding'):
                totals[key] += stats[key]
            for key in ('samples', 'tokens'):
                totals[key] += sum(part[key] for part in stats['datasets'])
            places += stats['rows'] * config.sequence
    fill = fill_of(places - totals['padding'], places)
    print('data_loader_service', *(f'{key}={value}' for key, value in totals.items()), f'fill={fill} files={hexhash(files)} checksum={state:016x}')


if __name__ == '__main__':
    if sys.argv[1] == 'script':
        Script(pathlib.Path(sys.argv[3])).run(pathlib.Path(sys.argv[2]).read_text())
    else:
        run_benchmark(int(sys.argv[1]), pathlib.Path(sys.argv[2]))
