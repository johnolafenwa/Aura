#!/usr/bin/env python3
"""A second reading of SPEC.md, as short as possible and slow. The expected
output of the scripts and of the benchmark comes from here.

    python3 reference.py script <file> <dir>
    python3 reference.py <points> <dims> <queries> <dir>
"""
import heapq
import math
import os
import re
import struct
import sys
import zlib

INT_MIN, INT_MAX = -2**63, 2**63 - 1
RESERVED = {'and', 'or', 'not', 'in', 'between', 'is', 'has', 'null', 'true', 'false'}
METRICS = ['l2', 'dot', 'cosine']
TYPES = ['int', 'bool', 'text', 'tags']
OPENING, CLOSING, LOG = b'VDBSNAP1', b'VDBDONE1', b'VDBWAL01'


class Fault(Exception):
    pass


def need(condition, code):
    if not condition:
        raise Fault(code)


# Numbers and vectors, section 3.

def rdiv(a, b):
    size = (2 * abs(a) + b) // (2 * b)
    return size if a >= 0 else -size


def fixed(value, places):
    unit = 10**places
    return f'{"-" if value < 0 else ""}{abs(value) // unit}.{abs(value) % unit:0{places}d}'


def stored_form(metric, counts):
    if metric != 'cosine':
        return list(counts)
    squares = sum(x * x for x in counts)
    need(squares, 'zero vector')
    r = math.isqrt(4096 * squares)
    return [rdiv(x * 64000000, r) for x in counts]


def squared(a, b):
    return sum((x - y)**2 for x, y in zip(a, b))


def key_of(metric, a, b):
    return squared(a, b) if metric == 'l2' else -sum(x * y for x, y in zip(a, b))


def score(metric, key):
    if metric == 'l2':
        return fixed(math.isqrt(key), 3)
    return fixed(-key if metric == 'dot' else rdiv(-key, 1000000), 6)


# Bytes, section 9.

def varint(value):
    value &= 2**64 - 1
    out = bytearray()
    while value >= 128:
        out.append(value & 127 | 128)
        value >>= 7
    out.append(value)
    return bytes(out)


def zigzag(value):
    return varint(value << 1 if value >= 0 else -value * 2 - 1)


def string(text):
    return varint(len(text)) + text


def bits(flags):
    out = bytearray((len(flags) + 7) // 8)
    for i, flag in enumerate(flags):
        out[i // 8] |= bool(flag) << (i % 8)
    return bytes(out)


def vector_bytes(vector):
    return struct.pack(f'<{len(vector)}i', *vector)


def value_bytes(value):
    if value is None:
        return b'\0'
    if isinstance(value, bool):
        return b'\3' if value else b'\2'
    if isinstance(value, int):
        return b'\1' + zigzag(value)
    if isinstance(value, bytes):
        return b'\4' + string(value)
    return b'\5' + varint(len(value)) + b''.join(map(string, value))


def ascending(numbers):
    out, before = varint(len(numbers)), 0
    for number in numbers:
        out += varint(number - before)
        before = number
    return out


class Reader:
    def __init__(self, data):
        self.data, self.at = data, 0

    def take(self, size):
        need(0 <= size <= len(self.data) - self.at, 'corrupt')
        self.at += size
        return self.data[self.at - size:self.at]

    def byte(self):
        return self.take(1)[0]

    def u32(self):
        return struct.unpack('<I', self.take(4))[0]

    def varint(self):
        value = shift = 0
        while True:
            byte = self.byte()
            value |= (byte & 127) << shift
            need(value < 2**64, 'corrupt')
            if byte < 128:
                return value
            shift += 7

    def zigzag(self):
        value = self.varint()
        return value >> 1 if value % 2 == 0 else -(value + 1 >> 1)

    def string(self):
        return self.take(self.varint())

    def bits(self, count):
        data = self.take((count + 7) // 8)
        return [data[i // 8] >> i % 8 & 1 == 1 for i in range(count)]

    def vector(self, dim):
        return list(struct.unpack(f'<{dim}i', self.take(4 * dim)))

    def value(self):
        tag = self.byte()
        need(tag <= 5, 'corrupt')
        if tag == 1:
            return self.zigzag()
        if tag == 4:
            return self.string()
        if tag == 5:
            return [self.string() for _ in range(self.varint())]
        return [None, None, False, True][tag]

    def ascending(self):
        out, before = [], 0
        for _ in range(self.varint()):
            before += self.varint()
            out.append(before)
        return out


# Collections, sections 4, 5 and 8.

class Collection:
    def __init__(self, dim, metric, fields):
        self.dim, self.metric, self.fields = dim, metric, fields
        self.vectors, self.ids, self.live, self.rows = [], [], [], []
        self.places = {}
        self.indexed = [False] * len(fields)
        self.scale = self.ivf = self.hnsw = None

    def slots(self):
        return [s for s in range(len(self.ids)) if self.live[s]]

    def near(self, slot, vector):
        return key_of(self.metric, self.vectors[slot], vector), self.ids[slot], slot

    def put(self, id, vector, row):
        if id in self.places:
            self.kill(id)
        slot = len(self.ids)
        self.places[id] = slot
        self.ids.append(id)
        self.vectors.append(vector)
        self.rows.append(list(row))
        self.live.append(True)
        if self.ivf:
            if not self.ivf['centers']:
                self.ivf['centers'].append(vector)
                self.ivf['lists'].append([slot])
            else:
                self.ivf['lists'][self.closest_center(vector)].append(slot)
        if self.hnsw:
            self.link(slot)

    def kill(self, id):
        slot = self.places.pop(id)
        self.live[slot] = False
        self.rows[slot] = [None] * len(self.fields)
        if self.ivf:
            for slots in self.ivf['lists']:
                if slot in slots:
                    slots.remove(slot)

    def compact(self):
        kept = [(id, self.vectors[s], self.rows[s]) for id, s in sorted(self.places.items())]
        ivf, hnsw, quantized = self.ivf, self.hnsw, self.scale is not None
        self.vectors, self.ids, self.live, self.rows, self.places = [], [], [], [], {}
        self.scale = self.ivf = self.hnsw = None
        for point in kept:
            self.put(*point)
        if quantized:
            self.quantize()
        if ivf:
            self.build_ivf(ivf['options'])
        if hnsw:
            self.build_hnsw(hnsw['options'])

    def quantize(self):
        self.scale = max([1] + [abs(x) for s in self.slots() for x in self.vectors[s]])

    def codes(self, vector):
        return [max(-127, min(127, rdiv(x * 127, self.scale))) for x in vector]

    # IVF.

    def closest_center(self, vector):
        distances = [squared(center, vector) for center in self.ivf['centers']]
        return distances.index(min(distances))

    def build_ivf(self, options):
        live = self.slots()
        n = len(live)
        k = min(options[0], n)
        self.ivf = {'options': options, 'lists': [[] for _ in range(k)],
                    'centers': [self.vectors[live[i * n // k]] for i in range(k)]}
        s = min(n, 64 * k)
        sample = [self.vectors[live[j * n // s]] for j in range(s)]
        for _ in range(options[1]):
            around = [[] for _ in range(k)]
            for vector in sample:
                around[self.closest_center(vector)].append(vector)
            for i, group in enumerate(around):
                if group:
                    self.ivf['centers'][i] = [rdiv(sum(xs), len(group)) for xs in zip(*group)]
        for slot in live:
            self.ivf['lists'][self.closest_center(self.vectors[slot])].append(slot)

    # HNSW.

    def build_hnsw(self, options):
        self.hnsw = {'options': options, 'state': options[2], 'entry': None, 'top': 0, 'links': {}}
        for slot in self.slots():
            self.link(slot)

    def link(self, slot):
        h = self.hnsw
        m, ef, _ = h['options']
        height = 0
        while height < 15:
            h['state'] = h['state'] * 48271 % 2147483647
            if h['state'] % m:
                break
            height += 1
        links = h['links']
        links[slot] = [[] for _ in range(height + 1)]
        if h['entry'] is None:
            h['entry'], h['top'] = slot, height
            return
        vector = self.vectors[slot]
        at = self.near(h['entry'], vector)
        for layer in range(h['top'], height, -1):
            at = self.greedy(vector, at, layer)
        for layer in range(min(height, h['top']), -1, -1):
            found = self.walk(vector, at, ef, layer, lambda _: True)
            for _, _, c in self.choose(found, m):
                links[slot][layer].append(c)
                links[c][layer].append(slot)
                limit = 2 * m if layer == 0 else m
                if len(links[c][layer]) > limit:
                    linked = sorted(self.near(x, self.vectors[c]) for x in links[c][layer])
                    links[c][layer] = [x for _, _, x in self.choose(linked, limit)]
            at = found[0]
        if height > h['top']:
            h['entry'], h['top'] = slot, height

    def greedy(self, vector, at, layer):
        while True:
            links = self.hnsw['links'][at[2]][layer]
            best = min([at] + [self.near(x, vector) for x in links])
            if best == at:
                return at
            at = best

    def walk(self, vector, at, width, layer, wanted):
        waiting, seen = [at], {at[2]}
        best = [at] if wanted(at[2]) else []
        while waiting:
            next = heapq.heappop(waiting)
            if len(best) == width and next > best[-1]:
                break
            for slot in self.hnsw['links'][next[2]][layer]:
                if slot in seen:
                    continue
                seen.add(slot)
                near = self.near(slot, vector)
                if len(best) < width or near < best[-1]:
                    heapq.heappush(waiting, near)
                    if wanted(slot):
                        best = sorted(best + [near])[:width]
        return best

    def choose(self, found, count):
        chosen = []
        for near in found:
            if len(chosen) == count:
                break
            if all(self.near(near[2], self.vectors[c[2]])[0] >= near[0] for c in chosen):
                chosen.append(near)
        return chosen

    # Searches.

    def search(self, method, vector, passes, limit, ef, probe, oversample):
        matching = [s for s in self.slots() if passes(s)]
        if method == 'hnsw':
            h = self.hnsw
            if h['entry'] is None:
                return []
            at = self.near(h['entry'], vector)
            for layer in range(h['top'], 0, -1):
                at = self.greedy(vector, at, layer)
            wanted = set(matching)
            return self.walk(vector, at, max(ef, limit), 0, lambda s: s in wanted)[:limit]
        if method == 'ivf':
            centers = self.ivf['centers']
            order = sorted((key_of(self.metric, c, vector), i) for i, c in enumerate(centers))
            wanted, matching = set(matching), []
            for read, (_, i) in enumerate(order):
                if read >= probe and len(matching) >= limit:
                    break
                matching += [s for s in self.ivf['lists'][i] if s in wanted]
        if method == 'quantized' or method == 'ivf' and self.scale is not None:
            codes = self.codes(vector)
            rough = sorted((key_of(self.metric, self.codes(self.vectors[s]), codes),
                            self.ids[s], s) for s in matching)
            matching = [s for _, _, s in rough[:limit * oversample]]
        return sorted(self.near(s, vector) for s in matching)[:limit]

    # Bytes.

    def schema_bytes(self):
        out = struct.pack('<HB', self.dim, METRICS.index(self.metric) + 1)
        out += varint(len(self.fields))
        for name, type in self.fields:
            out += string(name.encode()) + bytes([TYPES.index(type) + 1])
        return out

    def column_bytes(self, column, type):
        out = bits([v is not None for v in column])
        column = [v for v in column if v is not None]
        if type == 'int':
            return out + b''.join(map(zigzag, column))
        if type == 'bool':
            return out + bits(column)
        texts = column if type == 'text' else [t for v in column for t in v]
        places = {text: i for i, text in enumerate(dict.fromkeys(texts))}
        out += varint(len(places)) + b''.join(map(string, places))
        for value in column:
            if type == 'text':
                out += varint(places[value])
            else:
                out += varint(len(value)) + b''.join(varint(places[t]) for t in value)
        return out

    def section(self, name):
        out = string(name.encode()) + self.schema_bytes() + varint(len(self.ids)) + bits(self.live)
        before = 0
        for id in self.ids:
            out += zigzag(id - before)
            before = id
        out += b''.join(map(vector_bytes, self.vectors))
        for i, (_, type) in enumerate(self.fields):
            out += self.column_bytes([row[i] for row in self.rows], type)
        out += bytes(self.indexed)
        out += b'\0' if self.scale is None else b'\1' + struct.pack('<I', self.scale)
        if self.ivf:
            centers = self.ivf['centers']
            out += b'\1' + b''.join(map(varint, [*self.ivf['options'], len(centers)]))
            out += b''.join(map(vector_bytes, centers)) + b''.join(map(ascending, self.ivf['lists']))
        else:
            out += b'\0'
        if self.hnsw:
            h = self.hnsw
            entry = 0 if h['entry'] is None else h['entry'] + 1
            out += b'\1' + b''.join(map(varint, [*h['options'], h['state'], entry, h['top']]))
            for slot in range(len(self.ids)):
                layers = h['links'].get(slot, [])
                out += varint(len(layers))
                for links in layers:
                    out += varint(len(links)) + b''.join(map(varint, links))
        else:
            out += b'\0'
        return out


def read_schema(r):
    dim, metric = struct.unpack('<HB', r.take(3))
    fields = [(r.string().decode(), TYPES[r.byte() - 1]) for _ in range(r.varint())]
    return Collection(dim, METRICS[metric - 1], fields)


def read_section(r):
    name = r.string().decode()
    c = read_schema(r)
    n = r.varint()
    c.live = r.bits(n)
    before = 0
    for slot in range(n):
        before += r.zigzag()
        c.ids.append(before)
        if c.live[slot]:
            c.places[before] = slot
    c.vectors = [r.vector(c.dim) for _ in range(n)]
    columns = []
    for _, type in c.fields:
        present = r.bits(n)
        if type in ('text', 'tags'):
            texts = [r.string() for _ in range(r.varint())]
        if type == 'bool':
            flags = iter(r.bits(sum(present)))
        read = {'int': r.zigzag, 'bool': lambda: next(flags), 'text': lambda: texts[r.varint()],
                'tags': lambda: [texts[r.varint()] for _ in range(r.varint())]}[type]
        columns.append([read() if p else None for p in present])
    c.rows = [[column[s] for column in columns] for s in range(n)]
    c.indexed = [r.byte() == 1 for _ in c.fields]
    if r.byte():
        c.scale = r.u32()
    if r.byte():
        lists, rounds, k = r.varint(), r.varint(), r.varint()
        c.ivf = {'options': (lists, rounds), 'centers': [r.vector(c.dim) for _ in range(k)]}
        c.ivf['lists'] = [r.ascending() for _ in range(k)]
    if r.byte():
        options = (r.varint(), r.varint(), r.varint())
        c.hnsw = {'options': options, 'state': r.varint(), 'entry': r.varint() - 1, 'top': r.varint()}
        if c.hnsw['entry'] < 0:
            c.hnsw['entry'] = None
        links = [[[r.varint() for _ in range(r.varint())] for _ in range(r.varint())]
                 for _ in range(n)]
        c.hnsw['links'] = {s: layers for s, layers in enumerate(links) if layers}
    need(r.at == len(r.data), 'corrupt')
    return name, c


# Tokens and statements, section 6.

TOKEN = re.compile(rb'''(?P<space>[ \t\r\n]+|\#[^\n]*)|(?P<name>[A-Za-z_][A-Za-z_0-9]*)
    |(?P<number>[0-9]+(?:\.[0-9]*)?)|(?P<text>"(?:[^"\\\n]|\\[^\n])*")
    |(?P<symbol>==|!=|<=|>=|[()\[\]{},:;*=<>-])''', re.X)
ESCAPES = {b'"': b'"', b'\\': b'\\', b'n': b'\n', b't': b'\t'}


def token(match):
    kind, text = match.lastgroup, match.group()
    if kind == 'name':
        need(len(text) <= 100, 'range')
        text = text.decode()
        return (text if text in RESERVED else 'name', text)
    if kind == 'number':
        whole, point, places = text.partition(b'.')
        if not point:
            need(int(whole) <= 2**63, 'range')
            return ('int', int(whole))
        need(1 <= len(places) <= 3, 'syntax')
        return ('decimal', int(whole + places.ljust(3, b'0')))
    if kind == 'text':
        need(not re.search(rb'^(?:[^\\]|\\.)*\\[^"\\nt]', text[1:-1]), 'syntax')
        text = re.sub(rb'\\(.)', lambda m: ESCAPES[m[1]], text[1:-1])
        try:
            text.decode()
        except UnicodeDecodeError:
            raise Fault('syntax')
        return ('text', text)
    return (text.decode(), None)


def statements(script):
    """Lists of tokens, or the fault of a statement."""
    at, tokens, fault, empty = 0, [], None, True
    while at < len(script):
        match = TOKEN.match(script, at)
        if match and match.lastgroup == 'space':
            at = match.end()
            continue
        empty = False
        if match and match.group() == b';':
            yield fault or tokens
            at, tokens, fault, empty = match.end(), [], None, True
            continue
        if match:
            try:
                tokens.append(token(match))
            except Fault as problem:
                fault = fault or problem
            at = match.end()
        else:
            fault = fault or Fault('syntax')
            # An unclosed text ends with its line.
            at = (script + b'\n').index(b'\n', at) if script[at:at + 1] == b'"' else at + 1
    if not empty:
        yield fault if fault and str(fault) != 'syntax' else Fault('syntax')


class Parser:
    def __init__(self, tokens):
        self.tokens, self.at = tokens + [('end', None)], 0

    def peek(self):
        return self.tokens[self.at][0]

    def take(self, kind):
        need(self.peek() == kind, 'syntax')
        self.at += 1
        return self.tokens[self.at - 1][1]

    def accept(self, kind, text=None):
        if self.peek() == kind and text in (None, self.tokens[self.at][1]):
            self.at += 1
            return True
        return False

    def word(self, text):
        need(self.accept('name', text), 'syntax')

    def one_of(self, *words):
        name = self.take('name')
        need(name in words, 'syntax')
        return name

    def many(self, read):
        found = [read()]
        while self.accept(','):
            found.append(read())
        return found

    def between(self, opening, read, closing):
        self.take(opening)
        found = self.many(read)
        self.take(closing)
        return found

    def whole(self):
        number = self.take('int')
        need(number <= INT_MAX, 'range')
        return number

    def component(self):
        sign = -1 if self.accept('-') else 1
        number = self.take('int') * 1000 if self.peek() == 'int' else self.take('decimal')
        need(number <= 1000000, 'range')
        return sign * number

    def vector(self):
        return self.between('[', self.component, ']')

    def value(self):
        if self.accept('-'):
            return -self.take('int')
        if self.peek() == 'int':
            return self.whole()
        if self.peek() == 'text':
            return self.take('text')
        for word, value in (('null', None), ('true', True), ('false', False)):
            if self.accept(word):
                return value
        self.take('[')
        if self.accept(']'):
            return []
        texts = self.many(lambda: self.take('text'))
        self.take(']')
        return sorted(set(texts))

    def choice(self):
        need(self.peek() != 'null', 'syntax')
        return self.value()

    def named(self, sign):
        name = self.take('name')
        self.take(sign)
        return name, self.value()

    def point(self):
        id, vector, values = self.whole(), self.vector(), []
        if self.accept('{') and not self.accept('}'):
            values = self.many(lambda: self.named(':'))
            self.take('}')
        return id, vector, values

    def filter(self):
        return self.either() if self.accept('name', 'where') else None

    def either(self):
        left = self.both()
        while self.accept('or'):
            left = ('or', left, self.both())
        return left

    def both(self):
        left = self.negated()
        while self.accept('and'):
            left = ('and', left, self.negated())
        return left

    def negated(self):
        if self.accept('not'):
            return ('not', self.negated())
        if self.accept('('):
            inner = self.either()
            self.take(')')
            return inner
        name = self.take('name')
        for sign in ('==', '!=', '<', '<=', '>', '>='):
            if self.accept(sign):
                return (sign, name, self.choice())
        if self.accept('has'):
            return ('has', name, self.take('text'))
        if self.accept('is'):
            negated = self.accept('not')
            self.take('null')
            test = ('is null', name)
        else:
            negated = self.accept('not')
            if self.accept('in'):
                test = ('in', name, self.between('(', self.choice, ')'))
            else:
                self.take('between')
                low = self.choice()
                self.take('and')
                test = ('between', name, low, self.choice())
        return ('not', test) if negated else test

    def options(self, defaults):
        given = {}
        if self.accept('('):
            while True:
                name = self.one_of(*defaults)
                self.take('=')
                number = self.whole()
                need(name not in given, 'duplicate')
                given[name] = number
                if not self.accept(','):
                    break
            self.take(')')
        return tuple(given.get(name, default) for name, default in defaults.items())

    def on(self, options):
        """What comes after `index`."""
        self.word('on')
        name = self.take('name')
        if self.accept('name', 'using'):
            kind = self.one_of('hnsw', 'ivf', 'quantized')
            defaults = {'hnsw': {'m': 8, 'ef': 40, 'seed': 1}, 'ivf': {'lists': 16, 'rounds': 4}}
            if options and kind in defaults:
                return name, kind, self.options(defaults[kind])
            return name, kind, None
        self.take('(')
        field = self.take('name')
        self.take(')')
        return name, 'field', field

    def target(self):
        return self.whole() if self.accept('name', 'id') else self.vector()

    def search(self):
        s = {'name': self.take('name'), 'method': None, 'select': []}
        self.word('near')
        s['targets'] = self.many(self.target)
        self.word('limit')
        s['limit'] = self.whole()
        s['filter'] = self.filter()
        if self.accept('name', 'using'):
            s['method'] = self.one_of('exact', 'quantized', 'ivf', 'hnsw', 'filter')
        options = {}
        while self.peek() == 'name' and self.tokens[self.at][1] != 'select':
            name = self.one_of('ef', 'probe', 'oversample')
            number = self.whole()
            need(name not in options, 'duplicate')
            options[name] = number
        s['options'] = {'ef': 64, 'probe': 4, 'oversample': 4, **options}
        if self.accept('name', 'select'):
            s['select'] = '*' if self.accept('*') else self.many(lambda: self.take('name'))
        return s

    def statement(self):
        verb = self.take('name')
        if verb == 'create' or verb == 'drop':
            if self.accept('name', 'index'):
                return (verb + ' index', *self.on(verb == 'create'))
            self.word('collection')
            name = self.take('name')
            if verb == 'drop':
                return 'drop', name
            self.word('dim')
            dim = self.whole()
            self.word('metric')
            metric, fields = self.take('name'), []
            if self.accept('name', 'fields'):
                field = lambda: (self.take('name'), self.take('name'))
                fields = self.between('(', field, ')')
            return 'create', name, dim, metric, fields
        if verb == 'insert' or verb == 'upsert':
            self.word('into')
            return verb, self.take('name'), self.many(self.point)
        if verb == 'update':
            name = self.take('name')
            self.word('set')
            return verb, name, self.many(lambda: self.named('=')), self.filter()
        if verb == 'delete':
            self.word('from')
        if verb == 'delete' or verb == 'count':
            return verb, self.take('name'), self.filter()
        if verb == 'get':
            return verb, self.take('name'), self.whole()
        if verb == 'explain':
            self.word('search')
        if verb == 'explain' or verb == 'search':
            return verb, self.search()
        if verb == 'stats' or verb == 'compact':
            return verb, self.take('name')
        if verb == 'tear':
            return verb, self.whole()
        if verb == 'damage':
            return verb, self.take('text').decode(), self.whole()
        need(verb in ('collections', 'checkpoint', 'reopen'), 'syntax')
        return (verb,)


# Filters and plans, sections 6 and 7.

def fits(value, type):
    kinds = {'int': int, 'bool': bool, 'text': bytes, 'tags': list}
    return value is None or __builtins__.type(value) is kinds[type]


def field_of(c, name):
    for i, (field, _) in enumerate(c.fields):
        if field == name:
            return i
    raise Fault('no such field')


def bind(c, f):
    """Checks a filter and gives a function from a slot to whether it passes,
    and the estimate, a function too."""
    kind = f[0]
    if kind == 'not':
        test, _ = bind(c, f[1])
        return lambda s: not test(s), lambda: None
    if kind in ('and', 'or'):
        (a, few_a), (b, few_b) = bind(c, f[1]), bind(c, f[2])
        if kind == 'or':
            def few():
                both = few_a(), few_b()
                return None if None in both else sum(both)
            return lambda s: a(s) or b(s), few
        return (lambda s: a(s) and b(s),
                lambda: min((x for x in (few_a(), few_b()) if x is not None), default=None))
    is_id = f[1] == 'id'
    i = None if is_id else field_of(c, f[1])
    type = 'int' if is_id else c.fields[i][1]
    get = (lambda s: c.ids[s]) if is_id else (lambda s: c.rows[s][i])
    if kind == 'is null':
        return lambda s: get(s) is None, lambda: None
    if kind == 'has':
        need(type == 'tags', 'type')
    else:
        need(type != 'tags', 'type')
        for value in f[2] if kind == 'in' else f[2:]:
            need(fits(value, type), 'type')
        need(type != 'bool' or kind in ('==', '!=', 'in'), 'type')
    tests = {'==': lambda v: v == f[2], '!=': lambda v: v != f[2], '<': lambda v: v < f[2],
             '<=': lambda v: v <= f[2], '>': lambda v: v > f[2], '>=': lambda v: v >= f[2],
             'in': lambda v: v in f[2], 'between': lambda v: f[2] <= v <= f[3],
             'has': lambda v: f[2] in v}
    test = lambda s: get(s) is not None and tests[kind](get(s))
    known = kind in ('==', 'in') if is_id else kind != '!='
    count = lambda: sum(map(test, c.slots()))
    return test, lambda: count() if known and (is_id or c.indexed[i]) else None


def bind_filter(c, f):
    return bind(c, f) if f else (lambda s: True, lambda: None)


# The store and its statements, sections 6 and 9.

def quoted(text):
    text = text.decode()
    for a, b in ('\\', '\\\\'), ('"', '\\"'), ('\n', '\\n'), ('\t', '\\t'):
        text = text.replace(a, b)
    return f'"{text}"'


def value_text(value):
    if value is None or isinstance(value, bool):
        return {None: 'null', True: 'true', False: 'false'}[value]
    if isinstance(value, bytes):
        return quoted(value)
    return f'[{", ".join(map(quoted, value))}]' if isinstance(value, list) else str(value)


class Database:
    def __init__(self, directory):
        self.directory = directory
        self.open()

    def path(self, name):
        return os.path.join(self.directory, name)

    def read(self, name):
        try:
            with open(self.path(name), 'rb') as file:
                return file.read()
        except OSError:
            raise Fault('io')

    def write(self, name, data, mode='wb'):
        with open(self.path(name), mode) as file:
            file.write(data)

    def open(self):
        self.collections = None
        if os.path.exists(self.path('snapshot.tmp')):
            os.remove(self.path('snapshot.tmp'))
        collections, self.epoch = {}, 0
        if os.path.exists(self.path('snapshot.vdb')):
            r = Reader(self.read('snapshot.vdb'))
            need(r.take(8) == OPENING, 'corrupt')
            self.epoch = r.u32()
            for _ in range(r.u32()):
                size, crc = r.u32(), r.u32()
                body = r.take(size)
                need(zlib.crc32(body) == crc, 'corrupt')
                name, c = read_section(Reader(body))
                collections[name] = c
            need(r.take(8) == CLOSING and r.at == len(r.data), 'corrupt')
        log = self.read('wal.log') if os.path.exists(self.path('wal.log')) else b''
        if len(log) >= 12:
            epoch = struct.unpack('<I', log[8:12])[0]
            need(log[:8] == LOG and epoch <= self.epoch, 'corrupt')
        if len(log) < 12 or epoch < self.epoch:
            self.write('wal.log', LOG + struct.pack('<I', self.epoch))
            self.collections = collections
            return 'records=0 dropped=0\n'
        at, records = 12, 0
        while len(log) - at >= 8:
            size, crc = struct.unpack('<II', log[at:at + 8])
            body = log[at + 8:at + 8 + size]
            if size == 0 or len(body) < size or zlib.crc32(body) != crc:
                break
            self.replay(collections, Reader(body))
            at += 8 + size
            records += 1
        self.write('wal.log', log[:at])
        self.collections = collections
        return f'records={records} dropped={len(log) - at}\n'

    def replay(self, collections, r):
        code, name = r.byte(), r.string().decode()
        if code == 1:
            collections[name] = read_schema(r)
            return
        c = collections[name]
        if code == 2:
            del collections[name]
        elif code == 3:
            c.indexed[r.varint()] = True
        elif code == 4:
            c.build_hnsw((r.varint(), r.varint(), r.varint()))
        elif code == 5:
            c.build_ivf((r.varint(), r.varint()))
        elif code == 6:
            c.quantize()
        elif code == 7:
            kind = r.byte()
            if kind == 0:
                c.indexed[r.varint()] = False
            else:
                setattr(c, ['hnsw', 'ivf', 'scale'][kind - 1], None)
        elif code == 8:
            for _ in range(r.varint()):
                c.put(r.varint(), r.vector(c.dim), [r.value() for _ in c.fields])
        elif code == 9:
            values = [(r.varint(), r.value()) for _ in range(r.varint())]
            for id in r.ascending():
                for i, value in values:
                    c.rows[c.places[id]][i] = value
        elif code == 10:
            for id in r.ascending():
                c.kill(id)
        elif code == 11:
            c.compact()
        need(r.at == len(r.data), 'corrupt')

    def commit(self, code, name, contents=b''):
        """Changes are made by the code that replays them."""
        body = bytes([code]) + string(name.encode()) + contents
        self.write('wal.log', struct.pack('<II', len(body), zlib.crc32(body)) + body, 'ab')
        self.replay(self.collections, Reader(body))
        return 'ok\n'

    def checkpoint(self):
        for c in self.collections.values():
            if 4 * (len(c.ids) - len(c.places)) > len(c.ids):
                c.compact()
        self.epoch += 1
        out = OPENING + struct.pack('<II', self.epoch, len(self.collections))
        for name, c in sorted(self.collections.items()):
            body = c.section(name)
            out += struct.pack('<II', len(body), zlib.crc32(body)) + body
        self.write('snapshot.vdb', out + CLOSING)
        self.write('wal.log', LOG + struct.pack('<I', self.epoch))
        return f'bytes={len(out) + 8}\n'

    def run(self, script):
        out = []
        for tokens in statements(script):
            try:
                if isinstance(tokens, Fault):
                    raise tokens
                parser = Parser(tokens)
                statement = parser.statement()
                parser.take('end')
                out.append(self.execute(*statement))
            except Fault as fault:
                out.append(f'error: {fault}\n')
        return ''.join(out)

    def execute(self, verb, *rest):
        if verb == 'reopen':
            return self.open()
        if verb == 'tear':
            log = self.read('wal.log')
            self.write('wal.log', log[:max(0, len(log) - rest[0])])
            return 'ok\n'
        if verb == 'damage':
            data = bytearray(self.read(rest[0]))
            need(rest[1] < len(data), 'io')
            data[rest[1]] ^= 255
            self.write(rest[0], data)
            return 'ok\n'
        need(self.collections is not None, 'closed')
        if verb == 'checkpoint':
            return self.checkpoint()
        if verb == 'collections':
            lines = [f'{n} points={len(c.places)}\n' for n, c in sorted(self.collections.items())]
            return ''.join(lines) or 'no collections\n'
        if verb == 'create':
            return self.create(*rest)
        if verb == 'search' or verb == 'explain':
            name = rest[0]['name']
            need(name in self.collections, 'no such collection')
            return self.search(self.collections[name], rest[0], verb == 'explain')
        name, *rest = rest
        need(name in self.collections, 'no such collection')
        c = self.collections[name]
        return getattr(self, verb.replace(' ', '_'))(name, c, *rest)

    def create(self, name, dim, metric, fields):
        need(name not in self.collections, 'exists')
        need(metric in METRICS and all(t in TYPES for _, t in fields), 'type')
        need(1 <= dim <= 2048 and len(fields) <= 64, 'range')
        names = [n for n, _ in fields]
        need('id' not in names and len(set(names)) == len(names), 'duplicate')
        return self.commit(1, name, Collection(dim, metric, fields).schema_bytes())

    def drop(self, name, c):
        return self.commit(2, name)

    def create_index(self, name, c, kind, options):
        if kind == 'field':
            i = field_of(c, options)
            need(not c.indexed[i], 'exists')
            return self.commit(3, name, varint(i))
        need(getattr(c, 'scale' if kind == 'quantized' else kind) is None, 'exists')
        if kind == 'hnsw':
            m, ef, seed = options
            need(2 <= m <= 64 and 1 <= ef <= 1000 and 1 <= seed <= 2147483646, 'range')
        elif kind == 'ivf':
            need(1 <= options[0] <= 65536 and options[1] <= 50, 'range')
        code = {'hnsw': 4, 'ivf': 5, 'quantized': 6}[kind]
        return self.commit(code, name, b''.join(map(varint, options or [])))

    def drop_index(self, name, c, kind, field):
        if kind == 'field':
            i = field_of(c, field)
            need(c.indexed[i], 'no such index')
            return self.commit(7, name, b'\0' + varint(i))
        need(getattr(c, 'scale' if kind == 'quantized' else kind) is not None, 'no such index')
        return self.commit(7, name, bytes([{'hnsw': 1, 'ivf': 2, 'quantized': 3}[kind]]))

    def named(self, c, values):
        found = {}
        for name, value in values:
            i = field_of(c, name)
            need(fits(value, c.fields[i][1]), 'type')
            need(i not in found, 'duplicate')
            found[i] = value
        return found

    def vector(self, c, counts):
        need(len(counts) == c.dim, 'dimension')
        return stored_form(c.metric, counts)

    def insert(self, name, c, points, replaces=False):
        ids = [id for id, _, _ in points]
        old = sum(id in c.places for id in ids)
        need(len(set(ids)) == len(ids) and (replaces or not old), 'duplicate id')
        out = varint(len(points))
        for id, vector, values in points:
            found = self.named(c, values)
            out += varint(id) + vector_bytes(self.vector(c, vector))
            out += b''.join(value_bytes(found.get(i)) for i in range(len(c.fields)))
        self.commit(8, name, out)
        return f'inserted={len(ids) - old}' + (f' updated={old}\n' if replaces else '\n')

    def upsert(self, name, c, points):
        return self.insert(name, c, points, True)

    def matching(self, c, filter):
        test, _ = bind_filter(c, filter)
        return sorted(c.ids[s] for s in c.slots() if test(s))

    def update(self, name, c, values, filter):
        ids = self.matching(c, filter)
        found = self.named(c, values)
        if ids:
            out = varint(len(found))
            for i, value in found.items():
                out += varint(i) + value_bytes(value)
            self.commit(9, name, out + ascending(ids))
        return f'updated={len(ids)}\n'

    def delete(self, name, c, filter):
        ids = self.matching(c, filter)
        if ids:
            self.commit(10, name, ascending(ids))
        return f'deleted={len(ids)}\n'

    def count(self, name, c, filter):
        return f'count={len(self.matching(c, filter))}\n'

    def compact(self, name, c):
        self.commit(11, name)
        return f'slots={len(c.ids)}\n'

    def fields_text(self, c, slot, fields):
        return ''.join(f' {c.fields[i][0]}={value_text(c.rows[slot][i])}' for i in fields)

    def get(self, name, c, id):
        need(id in c.places, 'no such point')
        slot = c.places[id]
        places = 6 if c.metric == 'cosine' else 3
        vector = ', '.join(fixed(x, places) for x in c.vectors[slot])
        return f'{id} vector=[{vector}]{self.fields_text(c, slot, range(len(c.fields)))}\n'

    def search(self, c, s, explain):
        limit, options = s['limit'], s['options']
        need(1 <= limit <= 10000 and 1 <= options['ef'] <= 10000, 'range')
        need(1 <= options['probe'] <= 65536 and 1 <= options['oversample'] <= 100, 'range')
        test, few = bind_filter(c, s['filter'])
        fields = range(len(c.fields)) if s['select'] == '*' else [field_of(c, n) for n in s['select']]
        need(len(set(fields)) == len(fields), 'duplicate')
        vectors = []
        for target in s['targets']:
            if isinstance(target, int):
                need(target in c.places, 'no such point')
                vectors.append(c.vectors[c.places[target]])
            else:
                vectors.append(self.vector(c, target))
        estimate, method = few(), s['method']
        has = {'hnsw': c.hnsw is not None, 'ivf': c.ivf is not None,
               'quantized': c.scale is not None, 'exact': True}
        if method:
            need({**has, 'filter': estimate is not None}[method], 'no such index')
        elif estimate is not None and estimate <= max(10 * limit, len(c.places) // 20):
            method = 'filter'
        else:
            method = next(m for m in has if has[m])
        if explain:
            known = '-' if estimate is None else estimate
            return f'plan={method} estimate={known} points={len(c.places)}\n'
        out = ''
        for i, vector in enumerate(vectors):
            if len(vectors) > 1:
                out += f'query {i}\n'
            found = c.search(method, vector, test, limit, **options)
            for key, id, slot in found:
                out += f'{id} score={score(c.metric, key)}{self.fields_text(c, slot, fields)}\n'
            out += '' if found else 'no results\n'
        return out

    def stats(self, name, c):
        live = c.slots()
        out = f'collection={name} dim={c.dim} metric={c.metric} points={len(live)}'
        out += f' dead={len(c.ids) - len(live)}\n'
        for i, (field, type) in enumerate(c.fields):
            values = [c.rows[s][i] for s in live if c.rows[s][i] is not None]
            out += f'field={field} type={type} nulls={len(live) - len(values)}'
            if c.indexed[i]:
                flat = [t for v in values for t in v] if type == 'tags' else values
                out += f' values={len(set(flat))}'
            out += '\n'
        if c.hnsw:
            links = c.hnsw['links']
            out += 'hnsw m={} ef={} '.format(*c.hnsw['options'])
            out += f'nodes={len(links)} top={c.hnsw["top"]} '
            out += f'links={sum(len(layers[0]) for layers in links.values())}\n'
        if c.ivf:
            sizes = [len(slots) for slots in c.ivf['lists']]
            out += f'ivf lists={len(sizes)} rounds={c.ivf["options"][1]} largest={max(sizes, default=0)}\n'
        if c.scale is not None:
            out += f'quantized scale={c.scale}\n'
        return out


# The benchmark, section 11.

CATEGORIES = 'lamp desk chair shelf clock mirror carpet stool vase frame rug bench'.split()
TAGS = 'new sale gift bulk rare heavy green local'.split()


class Benchmark:
    def __init__(self, n, d, q, directory):
        self.n, self.d, self.q, self.state = n, d, q, 4099
        for name in 'snapshot.vdb', 'snapshot.tmp', 'wal.log':
            if os.path.exists(os.path.join(directory, name)):
                os.remove(os.path.join(directory, name))
        self.topics = [[self.step(600) for _ in range(d)] for _ in range(64)]
        self.database = Database(directory)
        self.printed = []

    def rng(self):
        self.state = self.state * 48271 % 2147483647
        return self.state

    def step(self, l):
        return self.rng() % (2 * l + 1) - l

    def run(self, text):
        out = self.database.run(text.encode())
        self.printed.append(out)
        return out

    def vector(self):
        topic = self.topics[self.rng() % 64]
        return f'[{", ".join(fixed(x + self.step(450), 3) for x in topic)}]'

    def point(self, id):
        v, r = self.vector(), self.rng()
        tags = [f'"{TAGS[r // 1000 % 8]}"', f'"{TAGS[r // 8000 % 8]}"'][:1 + r % 2]
        price = 'null' if r % 17 == 0 else r // 12 % 10000
        stock = str(r // 7 % 3 != 0).lower()
        return (f'{id} {v} {{category: "{CATEGORIES[r % 12]}", price: {price}, '
                f'stock: {stock}, tags: [{", ".join(tags)}]}}')

    def points(self, name, verb, first, count):
        for start in range(first, first + count, 50):
            ids = range(start, min(start + 50, first + count))
            self.run(f'{verb} into {name} {", ".join(map(self.point, ids))};')

    def filter(self, j):
        r = self.rng()
        category = f'"{CATEGORIES[r % 12]}"'
        return ['', f' where category == {category}',
                f' where price < {r % 3000 + 200} and stock == true',
                f' where tags has "{TAGS[r % 8]}" or category in '
                f'({category}, "{CATEGORIES[r // 12 % 12]}")',
                f' where price between {r % 9000} and {r % 9000 + 60} and not stock == false'][j % 5]

    def searches(self, name, count, options):
        for j, start in enumerate(range(0, count, 8)):
            near = ', '.join([self.vector() for _ in range(min(8, count - start))])
            self.run(f'search {name} near {near} limit 10{self.filter(j)}{options} '
                     'select category, price;')

    def recall(self, name, options, v, totals):
        start = f'search {name} near {v} limit 10 using'
        some = {line.split()[0] for line in self.run(f'{start} {options};').splitlines()}
        for line in self.run(f'{start} exact;').splitlines():
            totals[0] += line.split()[0] in some
            totals[1] += 1

    def main(self):
        n, q = self.n, self.q
        for name, metric in ('items', 'cosine'), ('docs', 'l2'), ('ads', 'dot'):
            self.run(f'create collection {name} dim {self.d} metric {metric} '
                     'fields (category text, price int, stock bool, tags tags);')
        self.run('create index on items (category); create index on items (price);')
        self.points('items', 'insert', 0, n // 2)
        self.run('create index on items using hnsw (m = 12, ef = 60, seed = 77);')
        self.points('items', 'insert', n // 2, n - n // 2)
        self.points('docs', 'insert', 0, n)
        self.run(f'create index on docs using ivf (lists = {max(4, n // 100)}, rounds = 5);'
                 'create index on docs using quantized; create index on docs (tags);')
        self.points('ads', 'insert', 0, n // 4)
        self.run('create index on ads using quantized;')
        self.searches('items', q, '')
        self.searches('docs', q, ' probe 6')
        self.searches('ads', q // 4, '')
        self.run('checkpoint;')
        self.points('items', 'upsert', n - n // 20, n // 10)
        self.run('delete from items where price between 1000 and 1500;'
                 'update items set price = 77, tags = ["moved"] '
                 'where category == "vase" and stock == true;'
                 'delete from docs where tags has "rare" and not price > 5000;'
                 'update docs set category = "none" where price is null;')
        self.points('docs', 'insert', n, n // 20)
        self.run('drop index on items (category); tear 3; reopen;')
        self.searches('items', q, ' ef 100')
        self.searches('docs', q, ' probe 6 oversample 6')
        self.run(f'''compact docs; checkpoint; reopen; stats items; stats docs; stats ads;
            explain search items near id 1 limit 10 where price < 50 and stock == true;
            explain search docs near id {n} limit 10 where price < 50;
            count items where category == "vase" and tags has "moved";''')
        hnsw, ivf = [0, 0], [0, 0]
        for _ in range(max(1, q // 8)):
            v = self.vector()
            self.recall('items', 'hnsw ef 100', v, hnsw)
            self.recall('docs', 'ivf probe 6', v, ivf)
        points = sum(len(c.places) for c in self.database.collections.values())
        snapshot, log = self.database.read('snapshot.vdb'), self.database.read('wal.log')
        checksum = 14695981039346656037
        for byte in ''.join(self.printed).encode():
            checksum = (checksum ^ byte) * 1099511628211 % 2**64
        shares = [fixed(found * 10000 // wanted if wanted else 0, 4) for found, wanted in (hnsw, ivf)]
        print(f'vector_database points={points} hnsw_recall={shares[0]} ivf_recall={shares[1]} '
              f'stored={len(snapshot)} files={zlib.crc32(snapshot + log)} checksum={checksum}')


def main():
    if sys.argv[1] == 'script':
        with open(sys.argv[2], 'rb') as file:
            script = file.read()
        try:
            database = Database(sys.argv[3])
        except Fault as fault:
            print(f'error: {fault}')
            sys.exit(1)
        sys.stdout.buffer.write(database.run(script).encode())
        return
    n, d, q = map(int, sys.argv[1:4])
    benchmark = Benchmark(n, d, q, sys.argv[4])
    benchmark.main()
    if os.environ.get('PRINTED'):
        with open(os.environ['PRINTED'], 'w') as file:
            file.write(''.join(benchmark.printed))


main()
