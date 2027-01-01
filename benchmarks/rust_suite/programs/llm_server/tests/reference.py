#!/usr/bin/env python3
"""A second implementation of SPEC.md, to check the expected output with.

    python3 reference.py script <file> <dir> [noise]   what a script prints
    python3 reference.py bench <requests> [noise]      the benchmark's result line

It favours plainness over speed and works in 64-bit floats, so agreement with
a float32 version shows that rounding does not decide any answer. With
`noise`, every score is moved at random by up to that much. It needs numpy.
"""
import base64
import codecs
import decimal
import json
import math
import os
import pathlib
import re
import struct
import sys

import numpy as np

NOISE = 0.0
NOISE_SOURCE = np.random.default_rng(int(os.environ.get('NOISE_SEED', 5)))


class Fault(Exception):
    pass


class Rng:
    def __init__(self, state):
        self.state = state

    def next(self):
        self.state = self.state * 48271 % 2147483647
        return self.state


def fnv(data):
    h = 14695981039346656037
    for b in data:
        h = (h ^ b) * 1099511628211 % 2**64
    return f'{h:016x}'


def dumps(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(',', ':'))


# Section 3.

STARTS = 'b br c d f gr h k l m n p qu r s st t tr v w'.split()
MIDDLES = 'a e i o u ai ea é ou ü'.split()
ENDS = [''] + 'n r s ng ck ly tion 日 ment'.split()


def make_word(rng):
    word = ''
    for _ in range(rng.next() % 3 + 1):
        r = rng.next()
        word += STARTS[r % 20] + MIDDLES[r // 20 % 10]
    return word + ENDS[rng.next() % 10]


def make_words(seed):
    rng = Rng(seed)
    found = []
    for _ in range(300):
        word = make_word(rng)
        found.append((word, rng.next() % 50 + 1))
    return found


def make_tokenizer(ranks, seed):
    tokens = [bytes([b]) for b in range(256)]
    known = set(tokens)
    pieces = [([*(' ' + w).encode()], c) for w, c in make_words(seed)]
    while len(tokens) < ranks:
        counts = {}
        for ids, count in pieces:
            for pair in zip(ids, ids[1:]):
                counts[pair] = counts.get(pair, 0) + count
        choices = [(-n, p) for p, n in counts.items() if tokens[p[0]] + tokens[p[1]] not in known]
        if not choices:
            break
        pair = min(choices)[1]
        tokens.append(tokens[pair[0]] + tokens[pair[1]])
        known.add(tokens[-1])
        for ids, _ in pieces:
            i = 0
            while i + 1 < len(ids):
                if (ids[i], ids[i + 1]) == pair:
                    ids[i:i + 2] = [len(tokens) - 1]
                i += 1
    return b''.join(base64.b64encode(t) + b' %d\n' % i for i, t in enumerate(tokens))


class Tokenizer:
    def __init__(self, data):
        self.tokens = []
        if not data.endswith(b'\n'):
            raise Fault('tokenizer')
        for i, line in enumerate(data[:-1].split(b'\n')):
            match = re.fullmatch(rb'([A-Za-z0-9+/=]+) (0|[1-9][0-9]*)', line)
            if not match or int(match[2]) != i:
                raise Fault('tokenizer')
            try:
                token = base64.b64decode(match[1], validate=True)
            except ValueError:
                raise Fault('tokenizer')
            if base64.b64encode(token) != match[1]:
                raise Fault('tokenizer')
            self.tokens.append(token)
        self.ranks = {t: i for i, t in enumerate(self.tokens)}
        if len(self.ranks) != len(self.tokens) or b'' in self.ranks:
            raise Fault('tokenizer')
        if any(bytes([b]) not in self.ranks for b in range(256)):
            raise Fault('tokenizer')
        self.begin = len(self.tokens)
        self.end = self.begin + 1
        self.roles = {'system': self.begin + 2, 'user': self.begin + 3, 'assistant': self.begin + 4}
        self.size = self.begin + 5

    def pieces(self, text):
        # The classes as a pattern over bytes.
        return re.findall(
            rb'\n+| ?[A-Za-z\x80-\xff]+| ?[0-9]{1,3}| ?[^A-Za-z\x80-\xff0-9 \n]+| ', text.encode())

    def encode(self, text):
        out = []
        for piece in self.pieces(text):
            parts = [bytes([b]) for b in piece]
            while True:
                joined = [(self.ranks[a + b], i) for i, (a, b) in enumerate(zip(parts, parts[1:]))
                          if a + b in self.ranks]
                if not joined:
                    break
                _, i = min(joined)
                parts[i:i + 2] = [parts[i] + parts[i + 1]]
            out += [self.ranks[p] for p in parts]
        return out

    def bytes_of(self, token):
        return self.tokens[token] if token < self.begin else b''


# Section 4.

def shift(n):
    s = 0
    while 4**s * 4 < n:
        s += 1
    return s


NUMBERS = ['vocab', 'dim', 'layers', 'heads', 'kv_heads', 'hidden', 'context']


def tensors_of(c):
    d, kv, h = c['dim'], c['kv_heads'] * c['dim'] // c['heads'], c['hidden']
    yield 'model.embed_tokens.weight', [c['vocab'], d], 0
    for i in range(c['layers']):
        start = f'model.layers.{i}.'
        yield start + 'input_layernorm.weight', [d], 'norm'
        yield start + 'self_attn.q_proj.weight', [d, d], shift(d)
        yield start + 'self_attn.k_proj.weight', [kv, d], shift(d)
        yield start + 'self_attn.v_proj.weight', [kv, d], shift(d)
        yield start + 'self_attn.o_proj.weight', [d, d], shift(d)
        yield start + 'post_attention_layernorm.weight', [d], 'norm'
        yield start + 'mlp.gate_proj.weight', [h, d], shift(d)
        yield start + 'mlp.up_proj.weight', [h, d], shift(d)
        yield start + 'mlp.down_proj.weight', [d, h], shift(h)
    yield 'model.norm.weight', [d], 'norm'
    yield 'lm_head.weight', [c['vocab'], d], 'head'


def check_config(c):
    if not c['name'] or any(not 1 <= c[k] <= 1000000 for k in NUMBERS):
        raise Fault('config')
    if c['dim'] % c['heads'] or c['heads'] % c['kv_heads'] or c['dim'] // c['heads'] % 2:
        raise Fault('config')


def make_model(c, seed):
    check_config(c)
    rng = Rng(seed)
    data = {}
    for name, shape, kind in tensors_of(c):
        values = np.array([rng.next() % 16385 - 8192 for _ in range(math.prod(shape))], np.float64)
        if kind == 'norm':
            values = 1 + values * 2.0**-16
        elif kind == 'head':
            values = values.reshape(shape)
            s = shift(c['dim'])
            values *= 2.0**(-13 - (s - 2))
            values[:256] /= 4
            if c['vocab'] >= 260:
                values[c['vocab'] - 4] *= 1.5
        else:
            values *= 2.0**(-13 - kind)
        data[name] = (shape, (values.reshape(-1) + 0.0).astype('<f4').tobytes())
    meta = {k: str(c[k]) for k in ['name'] + NUMBERS}
    meta.update(format='pt', rope_base='10000.0', norm_eps='0.00001')
    header = {'__metadata__': meta}
    at = 0
    for name in sorted(data):
        shape, raw = data[name]
        header[name] = {'dtype': 'F32', 'shape': shape, 'data_offsets': [at, at + len(raw)]}
        at += len(raw)
    text = dumps(header).encode()
    text += b' ' * (-len(text) % 8)
    count = sum(math.prod(s) for s, _ in data.values())
    return struct.pack('<Q', len(text)) + text + b''.join(data[n][1] for n in sorted(data)), len(data), count


def is_whole(x):
    return type(x) is int


def read_header(data):
    if len(data) < 8:
        raise Fault('header')
    size = struct.unpack('<Q', data[:8])[0]
    if size > len(data) - 8:
        raise Fault('header')
    try:
        header = parse_json(data[8:8 + size].decode())
    except (ValueError, Problem):
        raise Fault('header')
    if not isinstance(header, dict):
        raise Fault('header')
    meta = header.pop('__metadata__', None)
    if not isinstance(meta, dict) or not all(isinstance(v, str) for v in meta.values()):
        raise Fault('config')
    spans = []
    for name, e in header.items():
        if not isinstance(e, dict) or set(e) != {'dtype', 'shape', 'data_offsets'}:
            raise Fault('header')
        o, s = e['data_offsets'], e['shape']
        if not isinstance(s, list) or not all(is_whole(x) and x > 0 for x in s):
            raise Fault('header')
        if not isinstance(o, list) or len(o) != 2 or not all(map(is_whole, o)) or not 0 <= o[0] <= o[1]:
            raise Fault('header')
        if e['dtype'] != 'F32':
            raise Fault('dtype')
        if o[1] - o[0] != 4 * math.prod(s):
            raise Fault('layout')
        spans.append(tuple(o))
    at = 0
    for a, b in sorted(spans):
        if a != at:
            raise Fault('layout')
        at = b
    if at != len(data) - 8 - size:
        raise Fault('layout')
    c = {}
    try:
        c['name'] = meta['name']
        for k in NUMBERS:
            if not re.fullmatch('[0-9]+', meta[k]):
                raise Fault('config')
            c[k] = int(meta[k])
        c['rope_base'], c['norm_eps'] = float(meta['rope_base']), float(meta['norm_eps'])
    except (KeyError, ValueError, TypeError):
        raise Fault('config')
    if not (c['rope_base'] > 0 and c['norm_eps'] > 0):
        raise Fault('config')
    check_config(c)
    return c, header, 8 + size


class Model:
    def __init__(self, data):
        self.config, header, start = read_header(data)
        c = self.config
        wanted = {n: s for n, s, _ in tensors_of(c)}
        if set(wanted) != set(header) or any(header[n]['shape'] != s for n, s in wanted.items()):
            raise Fault('tensor')
        self.w = {}
        for n, e in header.items():
            a, b = e['data_offsets']
            self.w[n] = np.frombuffer(data[start + a:start + b], '<f4').astype(np.float64).reshape(e['shape'])
        if not all(np.isfinite(v).all() for v in self.w.values()):
            raise Fault('tensor')
        self.head = c['dim'] // c['heads']
        self.rates = c['rope_base'] ** (-np.arange(0, self.head, 2) / self.head)

    def norm(self, x, w):
        return x / np.sqrt((x * x).mean() + self.config['norm_eps']) * w

    def turn(self, parts, t):
        a = t * self.rates
        out = np.empty_like(parts)
        out[:, 0::2] = parts[:, 0::2] * np.cos(a) - parts[:, 1::2] * np.sin(a)
        out[:, 1::2] = parts[:, 0::2] * np.sin(a) + parts[:, 1::2] * np.cos(a)
        return out

    def forward(self, token, past):
        """Adds one token to `past`, a list of (keys, values) for each layer."""
        c, w = self.config, self.w
        x = w['model.embed_tokens.weight'][token]
        for i in range(c['layers']):
            p = f'model.layers.{i}.'
            h = self.norm(x, w[p + 'input_layernorm.weight'])
            keys, values = past[i]
            t = len(keys)
            q = self.turn((w[p + 'self_attn.q_proj.weight'] @ h).reshape(-1, self.head), t)
            keys.append(self.turn((w[p + 'self_attn.k_proj.weight'] @ h).reshape(-1, self.head), t))
            values.append((w[p + 'self_attn.v_proj.weight'] @ h).reshape(-1, self.head))
            k, v = np.array(keys), np.array(values)
            r = []
            for j in range(c['heads']):
                g = j // (c['heads'] // c['kv_heads'])
                s = k[:, g] @ q[j] / math.sqrt(self.head)
                s = np.exp(s - s.max())
                r.append(s / s.sum() @ v[:, g])
            x = x + w[p + 'self_attn.o_proj.weight'] @ np.concatenate(r)
            h = self.norm(x, w[p + 'post_attention_layernorm.weight'])
            gate = w[p + 'mlp.gate_proj.weight'] @ h
            x = x + w[p + 'mlp.down_proj.weight'] @ (gate / (1 + np.exp(-gate)) * (w[p + 'mlp.up_proj.weight'] @ h))
        return x

    def scores(self, x):
        s = self.w['lm_head.weight'] @ self.norm(x, self.w['model.norm.weight'])
        return s + NOISE_SOURCE.uniform(-NOISE, NOISE, len(s)) if NOISE else s

    def empty(self):
        return [([], []) for _ in range(self.config['layers'])]


# Section 6.

def round_scores(scores):
    return [math.floor(float(x) * 1024 + 0.5) / 1024 for x in scores]


def request_rng(seed):
    rng = Rng(seed % 2147483646 + 1)
    for _ in range(3):
        rng.next()
    return rng


def choose(scores, f, seen, rng):
    s = round_scores(scores)
    r = f['repetition_penalty']
    if r != 1:
        for t in set(seen):
            s[t] = s[t] / r if s[t] > 0 else s[t] * r
    order = sorted(range(len(s)), key=lambda t: (-s[t], t))
    if f['temperature'] == 0:
        return order[0]
    if f['top_k'] > 0:
        order = order[:f['top_k']]
    weights = [math.exp((s[t] - s[order[0]]) / f['temperature']) for t in order]
    if f['top_p'] < 1:
        limit, total = f['top_p'] * sum_up(weights), 0.0
        for i, w in enumerate(weights):
            total += w
            if total >= limit:
                weights = weights[:i + 1]
                break
    target, total = rng.next() / 2147483647 * sum_up(weights), 0.0
    for t, w in zip(order, weights):
        total += w
        if total > target:
            return t
    return order[len(weights) - 1]


def sum_up(values):
    total = 0.0
    for v in values:
        total += v
    return total


# Section 7.

class Text:
    def __init__(self, stops):
        self.decoder = codecs.getincrementaldecoder('utf-8')('replace')
        self.stops, self.all, self.sent, self.stopped = stops, '', 0, False

    def send(self, upto):
        out, self.sent = self.all[self.sent:upto], max(self.sent, upto)
        return out

    def add(self, data):
        self.all += self.decoder.decode(data)
        found = [p for p in (self.all.find(s) for s in self.stops) if p >= 0]
        if found:
            self.stopped, self.all = True, self.all[:min(found)]
            return self.send(len(self.all))
        for n in range(max(map(len, self.stops), default=0), 0, -1):
            tail = self.all[-n:] if n <= len(self.all) else None
            if tail and any(len(s) > n and s.startswith(tail) for s in self.stops):
                return self.send(len(self.all) - n)
        return self.send(len(self.all))

    def close(self):
        if not self.stopped:
            self.all += self.decoder.decode(b'', True)
        return self.send(len(self.all))


# Section 8.

class Problem(Exception):
    def __init__(self, status, code, text, param=None):
        kind = 'rate_limit_error' if status == 429 else 'invalid_request_error'
        self.status = status
        self.body = dumps({'error': {'code': code, 'message': text, 'param': param, 'type': kind}})


def refuse_constant(_):
    raise ValueError


def parse_json(text):
    def number(t):
        value = float(t)
        if math.isinf(value):
            raise ValueError
        exact = decimal.Decimal(t)
        if abs(value) < 2**64 and exact == exact.to_integral_value() and -2**63 <= exact < 2**63:
            return int(exact)
        return value

    def whole(t):
        number(t)
        return int(t)
    try:
        value = json.loads(text, parse_constant=refuse_constant, parse_float=number, parse_int=whole)
        dumps(value).encode()
        return value
    except (ValueError, UnicodeError):
        raise Problem(400, 'invalid_json', 'the body is not valid JSON')


def field(o, path, name, kind, required=False, default=None):
    full = path + name
    if o.get(name) is None:
        if required:
            raise Problem(400, 'missing_field', f'`{full}` is required', full)
        return default
    v = o[name]
    good = {
        'a string': isinstance(v, str),
        'an array': isinstance(v, list),
        'an object': isinstance(v, dict),
        'a boolean': isinstance(v, bool),
        'a number': isinstance(v, (int, float)) and not isinstance(v, bool),
        'an integer': isinstance(v, (int, float)) and not isinstance(v, bool)
        and v == math.floor(v) and -2**63 <= v < 2**63,
        'a string or an array of strings': isinstance(v, (str, list)),
        'a string or an array of parts': isinstance(v, (str, list)),
    }[kind]
    if not good:
        raise Problem(400, 'wrong_type', f'`{full}` must be {kind}', full)
    return int(v) if kind == 'an integer' else v


def need(good, path, text):
    if not good:
        raise Problem(400, 'out_of_range', f'`{path}` must be {text}', path)


def only(o, path, names):
    extra = sorted((n for n in o if n not in names), key=lambda n: n.encode())
    if extra:
        raise Problem(400, 'unknown_field', f'`{path}{extra[0]}` is not a known field', path + extra[0])


def an_object(v, path):
    if not isinstance(v, dict):
        raise Problem(400, 'wrong_type', f'`{path}` must be an object', path)


COMMON = ['model', 'max_tokens', 'temperature', 'top_k', 'top_p', 'repetition_penalty', 'seed', 'stop',
          'stream', 'stream_options', 'user']


def read_messages(o):
    out = []
    items = field(o, '', 'messages', 'an array', True)
    need(items, 'messages', 'at least one message')
    for i, m in enumerate(items):
        path = f'messages[{i}]'
        an_object(m, path)
        only(m, path + '.', ['role', 'content'])
        role = field(m, path + '.', 'role', 'a string', True)
        need(role in ('system', 'user', 'assistant'), path + '.role', 'one of system, user, assistant')
        content = field(m, path + '.', 'content', 'a string or an array of parts', True)
        if isinstance(content, list):
            texts = []
            for j, part in enumerate(content):
                inner = f'{path}.content[{j}]'
                an_object(part, inner)
                only(part, inner + '.', ['type', 'text'])
                need(field(part, inner + '.', 'type', 'a string', True) == 'text', inner + '.type', 'text')
                texts.append(field(part, inner + '.', 'text', 'a string', True))
            content = ''.join(texts)
        out.append((role, content))
    return out


def read_request(body, chat):
    o = parse_json(body)
    if not isinstance(o, dict):
        raise Problem(400, 'wrong_type', 'the body must be an object')
    only(o, '', COMMON + ['messages' if chat else 'prompt'])
    f = {'model': field(o, '', 'model', 'a string', True)}
    f['input'] = read_messages(o) if chat else field(o, '', 'prompt', 'a string', True)
    f['max_tokens'] = field(o, '', 'max_tokens', 'an integer', default=64)
    need(1 <= f['max_tokens'] <= 1000000, 'max_tokens', 'between 1 and 1000000')
    f['temperature'] = field(o, '', 'temperature', 'a number', default=1)
    need(0 <= f['temperature'] <= 2, 'temperature', 'between 0 and 2')
    f['top_k'] = field(o, '', 'top_k', 'an integer', default=0)
    need(0 <= f['top_k'] <= 1000000, 'top_k', 'between 0 and 1000000')
    f['top_p'] = field(o, '', 'top_p', 'a number', default=1)
    need(0 < f['top_p'] <= 1, 'top_p', 'above 0 and at most 1')
    f['repetition_penalty'] = field(o, '', 'repetition_penalty', 'a number', default=1)
    need(0.01 <= f['repetition_penalty'] <= 2, 'repetition_penalty', 'between 0.01 and 2')
    f['seed'] = field(o, '', 'seed', 'an integer', default=0)
    need(f['seed'] >= 0, 'seed', 'at least 0')
    stop = field(o, '', 'stop', 'a string or an array of strings', default=[])
    stop = [stop] if isinstance(stop, str) else stop
    for i, s in enumerate(stop):
        if not isinstance(s, str):
            raise Problem(400, 'wrong_type', f'`stop[{i}]` must be a string', f'stop[{i}]')
    need(len(stop) <= 4 and all(stop), 'stop', 'at most 4 non-empty strings')
    f['stop'] = stop
    f['stream'] = field(o, '', 'stream', 'a boolean', default=False)
    options = field(o, '', 'stream_options', 'an object', default={})
    only(options, 'stream_options.', ['include_usage'])
    f['usage'] = field(options, 'stream_options.', 'include_usage', 'a boolean', default=False)
    f['user'] = field(o, '', 'user', 'a string', default='')
    return f


# Sections 9 and 10. The keys and values themselves are kept for each request,
# so this part only follows which pages exist.

class Page:
    def __init__(self):
        self.holders, self.entry = 0, None


class Request:
    def __init__(self, number, f, chat, prompt):
        self.number, self.f, self.chat, self.prompt = number, f, chat, prompt
        self.tokens, self.done, self.full, self.pages = list(prompt), 0, 0, []
        self.rng, self.text = request_rng(f['seed']), Text(f['stop'])
        self.admitted, self.hit, self.arrived, self.pieces = False, 0, 0, []


class Engine:
    def __init__(self, model, tokenizer, s):
        if any(v < 1 for v in s.values()) or s['tokens'] < s['batch']:
            raise Fault('settings')
        if 16 * s['pages'] < model.config['context']:
            raise Fault('settings')
        self.model, self.tok, self.s = model, tokenizer, s
        self.free = s['pages']
        self.found, self.line = {}, []
        self.waiting, self.running, self.work = [], [], {}
        self.numbers, self.clock, self.states = 0, 0, {}
        self.codes, self.prompt, self.cached, self.generated = {}, 0, 0, 0
        self.users, self.stopped, self.steps, self.sizes, self.firsts = {}, 0, 0, [], []

    # Pages.

    def available(self):
        return self.free + len(self.line)

    def take_page(self):
        if self.free:
            self.free -= 1
        else:
            old = self.line.pop(0)
            del self.found[old.entry]
        page = Page()
        page.holders = 1
        return page

    def let_go(self, r):
        for page in reversed(r.pages):
            page.holders -= 1
            if page.holders == 0:
                if page.entry is None:
                    self.free += 1
                else:
                    self.line.append(page)
        r.pages, r.done, r.full = [], 0, 0

    def enter(self, r):
        while r.full < r.done // 16:
            i, r.full = r.full, r.full + 1
            key = tuple(r.tokens[:16 * (i + 1)])
            if key not in self.found:
                r.pages[i].entry = key
                self.found[key] = r.pages[i]

    # Requests.

    def live(self):
        return self.waiting + self.running

    def submit(self, number, f, chat):
        tok, c = self.tok, self.model.config
        if f['model'] != c['name']:
            raise Problem(404, 'model_not_found', f'there is no model `{f["model"]}`', 'model')
        prompt = [tok.begin]
        if chat:
            for role, content in f['input']:
                prompt += [tok.roles[role], *tok.encode(content), tok.end]
            prompt.append(tok.roles['assistant'])
        else:
            prompt += tok.encode(f['input'])
        if len(prompt) + f['max_tokens'] > c['context']:
            raise Problem(400, 'context_length_exceeded',
                          f'the prompt has {len(prompt)} tokens and max_tokens is {f["max_tokens"]}, '
                          f'but the context holds {c["context"]}', 'messages' if chat else 'prompt')
        if len(self.waiting) >= self.s['waiting']:
            raise Problem(429, 'queue_full', 'the server has too many waiting requests')
        user = f['user']
        if sum(r.f['user'] == user for r in self.waiting) >= self.s['user_waiting']:
            raise Problem(429, 'user_queue_full', 'this user has too many waiting requests')
        r = Request(number, f, chat, prompt)
        r.arrived = self.clock
        users = {x.f['user'] for x in self.live()}
        self.work.setdefault(user, 0)
        if users and user not in users:
            self.work[user] = max(self.work[user], min(self.work[u] for u in users))
        self.waiting.append(r)

    def grow(self):
        stopped, i = False, 0
        while i < len(self.running):
            r = self.running[i]
            if len(r.pages) * 16 < len(r.tokens):
                while not self.available() and r in self.running:
                    last = self.running.pop()
                    self.let_go(last)
                    self.waiting.append(last)
                    self.stopped += 1
                    stopped = True
                if r not in self.running:
                    break
                r.pages.append(self.take_page())
            i += 1
        return stopped

    def admit(self):
        while len(self.running) < self.s['batch'] and self.waiting:
            r = min(self.waiting, key=lambda x: (
                self.work[x.f['user']], min(y.number for y in self.waiting if y.f['user'] == x.f['user']), x.number))
            hits = []
            while len(hits) < (len(r.tokens) - 1) // 16:
                page = self.found.get(tuple(r.tokens[:16 * (len(hits) + 1)]))
                if page is None:
                    break
                hits.append(page)
            wanted = (len(r.tokens) + 15) // 16 - len(hits)
            if wanted > self.available() - sum(p.holders == 0 for p in hits):
                return
            for p in hits:
                if p.holders == 0:
                    self.line.remove(p)
                p.holders += 1
            r.pages = hits + [self.take_page() for _ in range(wanted)]
            r.done, r.full = 16 * len(hits), len(hits)
            self.waiting.remove(r)
            self.running.append(r)
            if not r.admitted:
                r.admitted, r.hit = True, r.done
                self.prompt += len(r.prompt)
                self.cached += r.hit
                self.work[r.f['user']] += len(r.prompt) - r.hit
                self.users[r.f['user']] = self.users.get(r.f['user'], 0) + len(r.prompt)

    def scores_of(self, r):
        # Independent of pages: each request works out all its own tokens.
        past, at, x = self.states.get(r.number, (self.model.empty(), 0, None))
        for t in r.tokens[at:]:
            x = self.model.forward(t, past)
        self.states[r.number] = (past, len(r.tokens), x)
        return self.model.scores(x)

    def step(self):
        """One step, as a list of (number, events or plain body)."""
        if not self.live():
            return None
        self.clock += 10
        self.steps += 1
        if not self.grow():
            self.admit()
        budget, parts = self.s['tokens'], {}
        for r in self.running:
            if len(r.tokens) - r.done == 1:
                parts[r], budget = 1, budget - 1
        for r in self.running:
            left = len(r.tokens) - r.done
            if left > 1 and budget:
                parts[r] = min(left, budget)
                budget -= parts[r]
        self.sizes.append(sum(parts.values()))
        out = []
        for r in list(self.running):
            if r not in parts:
                continue
            r.done += parts[r]
            self.enter(r)
            if r.done == len(r.tokens):
                out += self.add_token(r)
        return out

    def add_token(self, r):
        f = r.f
        token = choose(self.scores_of(r), f, r.tokens, r.rng)
        r.tokens.append(token)
        self.work[f['user']] += 2
        self.users[f['user']] += 1
        self.generated += 1
        made = len(r.tokens) - len(r.prompt)
        out = []
        if made == 1:
            self.firsts.append(self.clock - r.arrived)
            if f['stream'] and r.chat:
                out.append(self.event(r, {'delta': {'content': '', 'role': 'assistant'}, 'finish_reason': None}))
        reason, text = None, ''
        if token == self.tok.end:
            reason, text = 'stop', r.text.close()
        else:
            text = r.text.add(self.tok.bytes_of(token))
            if r.text.stopped:
                reason = 'stop'
            elif made == f['max_tokens']:
                reason = 'length'
                text += r.text.close()
        r.pieces.append(text)
        if f['stream'] and text:
            out.append(self.event(r, {'delta': {'content': text}, 'finish_reason': None} if r.chat
                                  else {'finish_reason': None, 'text': text}))
        if reason:
            r.reason = reason
            self.running.remove(r)
            self.let_go(r)
            self.states.pop(r.number, None)
            self.answered(200)
            if not f['stream']:
                return [(r.number, '200 ' + self.plain(r))]
            out.append(self.event(r, {'delta': {}, 'finish_reason': reason} if r.chat
                                  else {'finish_reason': reason, 'text': ''}))
            if f['usage']:
                out.append(self.event(r, None))
            out.append('data: [DONE]')
        return [(r.number, e) for e in out]

    def frame(self, r, kind):
        return {'created': 0, 'id': f'{"chatcmpl" if r.chat else "cmpl"}-{r.number}',
                'model': self.model.config['name'], 'object': kind}

    def usage(self, r):
        made = len(r.tokens) - len(r.prompt)
        return {'completion_tokens': made, 'prompt_tokens': len(r.prompt), 'total_tokens': made + len(r.prompt),
                'prompt_tokens_details': {'cached_tokens': r.hit}}

    def event(self, r, choice):
        o = self.frame(r, 'chat.completion.chunk' if r.chat else 'text_completion')
        o['choices'] = [dict(choice, index=0)] if choice else []
        if not choice:
            o['usage'] = self.usage(r)
        return 'data: ' + dumps(o)

    def plain(self, r):
        o = self.frame(r, 'chat.completion' if r.chat else 'text_completion')
        text = ''.join(r.pieces)
        choice = {'message': {'content': text, 'role': 'assistant'}} if r.chat else {'text': text}
        o['choices'] = [dict(choice, index=0, finish_reason=r.reason)]
        o['usage'] = self.usage(r)
        return dumps(o)

    def cancel(self, number):
        for r in self.live():
            if r.number == number:
                if r in self.running:
                    self.running.remove(r)
                    self.let_go(r)
                else:
                    self.waiting.remove(r)
                self.answered(499)
                return True
        return False

    def answered(self, status):
        self.codes[status] = self.codes.get(status, 0) + 1

    # Section 8 and 11.

    def handle(self, method, target, body):
        """The number and the answer, None when the request waits."""
        self.numbers += 1
        try:
            answer = self.route(method, target.split('?')[0], body)
        except Problem as p:
            answer = (p.status, p.body)
        if answer:
            self.answered(answer[0])
        return self.numbers, answer

    def route(self, method, path, body):
        methods = {'/health': 'GET', '/v1/models': 'GET', '/metrics': 'GET',
                   '/v1/chat/completions': 'POST', '/v1/completions': 'POST'}
        if path not in methods:
            raise Problem(404, 'not_found', f'there is no `{path}`')
        if methods[path] != method:
            raise Problem(405, 'method_not_allowed', f'`{path}` does not take {method}')
        if path == '/health':
            return 200, '{"status":"ok"}'
        if path == '/v1/models':
            return 200, dumps({'object': 'list', 'data': [
                {'created': 0, 'id': self.model.config['name'], 'object': 'model', 'owned_by': 'local'}]})
        if path == '/metrics':
            return 200, self.metrics()
        chat = path == '/v1/chat/completions'
        self.submit(self.numbers, read_request(body, chat), chat)
        return None

    def metrics(self):
        out = []

        def family(name, kind, text, values):
            out.extend([f'# HELP {name} {text}', f'# TYPE {name} {kind}'])
            out.extend(f'{name}{k} {v}' for k, v in values)

        def histogram(name, text, bounds, values, scale):
            rows = [(f'_bucket{{le="{b}"}}', sum(v <= float(b) * scale for v in values)) for b in bounds.split()]
            rows += [('_bucket{le="+Inf"}', len(values)),
                     ('_sum', sum(values) if scale == 1 else f'{sum(values) / 1000:.3f}'), ('_count', len(values))]
            family(name, 'histogram', text, rows)

        def label(u):
            return u.replace('\\', '\\\\').replace('"', '\\"').replace('\n', '\\n')
        family('llm_requests_total', 'counter', 'Answered requests by status code.',
               [(f'{{code="{c}"}}', n) for c, n in sorted(self.codes.items())])
        family('llm_tokens_total', 'counter', 'Tokens by kind.',
               [('{kind="prompt"}', self.prompt), ('{kind="cached"}', self.cached),
                ('{kind="generated"}', self.generated)])
        family('llm_user_tokens_total', 'counter', 'Prompt and generated tokens by user.',
               [(f'{{user="{label(u)}"}}', n) for u, n in sorted(self.users.items(), key=lambda x: x[0].encode())])
        family('llm_preemptions_total', 'counter', 'Requests stopped to make room.', [('', self.stopped)])
        family('llm_requests_running', 'gauge', 'Requests in the batch.', [('', len(self.running))])
        family('llm_requests_waiting', 'gauge', 'Requests that wait.', [('', len(self.waiting))])
        used = self.s['pages'] - self.available()
        family('llm_cache_pages', 'gauge', 'Pages of the key/value cache by state.',
               [('{state="used"}', used), ('{state="cached"}', len(self.line)), ('{state="free"}', self.free)])
        histogram('llm_step_tokens', 'Tokens in a step.', '1 2 4 8 16 32 64 128', self.sizes, 1)
        histogram('llm_first_token_seconds', 'Time to the first token.',
                  '0.005 0.01 0.025 0.05 0.1 0.25 0.5 1 2.5', self.firsts, 1000)
        return '\n'.join(out) + '\n'

    def state(self):
        def numbers(rs):
            return ','.join(str(r.number) for r in rs) or '-'
        out = [f'running={numbers(self.running)} waiting={numbers(sorted(self.waiting, key=lambda r: r.number))} '
               f'used={self.s["pages"] - self.available()} cached={len(self.line)} free={self.free}']
        out += [f'user {dumps(u)} {n}' for u, n in sorted(self.work.items(), key=lambda x: x[0].encode())]
        return out


# Section 14.

def read_http(raw):
    end = raw.find(b'\r\n\r\n')
    if end < 0:
        return 'error 431 head_too_large' if len(raw) > 16384 else 'incomplete'
    if end + 4 > 16384:
        return 'error 431 head_too_large'
    bad = 'error 400 bad_request'
    head = raw[:end]
    if any(b > 127 for b in head):
        return bad
    lines = head.decode().split('\r\n')
    parts = lines[0].split(' ')
    if len(parts) != 3 or not all(parts) or parts[2] not in ('HTTP/1.1', 'HTTP/1.0'):
        return bad
    headers = {}
    for line in lines[1:]:
        name, colon, value = line.partition(':')
        if not colon or not name or ' ' in name or '\t' in name:
            return bad
        headers[name.lower()] = value.strip(' \t')
    length = headers.get('content-length', '0')
    if not re.fullmatch('[0-9]+', length):
        return bad
    if 'transfer-encoding' in headers:
        return 'error 501 not_implemented'
    if int(length) > 524288:
        return 'error 413 body_too_large'
    body = raw[end + 4:end + 4 + int(length)]
    if len(body) < int(length):
        return 'incomplete'
    return f'{parts[0]} {parts[1]} {dumps(body.decode())}'


# Section 12.

class Script:
    def __init__(self, directory):
        self.dir, self.model, self.engine = pathlib.Path(directory), None, None

    def number(self, text, low=0, high=10**9):
        if not re.fullmatch('[0-9]+', text) or not low <= int(text) <= high:
            raise Fault('usage')
        return int(text)

    def hex(self, text):
        if not re.fullmatch('([0-9a-fA-F]{2})+', text):
            raise Fault('usage')
        return bytes.fromhex(text)

    def args(self, words, **wanted):
        got = dict(w.split('=', 1) if '=' in w else (w, None) for w in words)
        if set(got) != set(wanted) or len(got) != len(words):
            raise Fault('usage')
        try:
            return {k: t(got[k]) for k, t in wanted.items()}
        except (ValueError, TypeError):
            raise Fault('usage')

    def read(self, name):
        try:
            return (self.dir / name).read_bytes()
        except OSError:
            raise Fault('io')

    def json(self, text, kind):
        try:
            value = parse_json(text)
        except Problem:
            raise Fault('usage')
        if not isinstance(value, kind):
            raise Fault('usage')
        return value

    def need(self, thing):
        if not thing:
            raise Fault('state')
        return thing

    def out(self, events):
        lines = []
        for number, text in events:
            lines.append(f'#{number} {text}'.removesuffix('\n'))
        return lines

    def run(self, line):
        name, _, rest = line.partition(' ')
        words = rest.split(' ') if rest else []
        if name.startswith(('make-', 'inspect', 'patch', 'truncate', 'load')) and len(words) < {
                'patch': 3, 'truncate': 2, 'load': 2}.get(name, 1):
            raise Fault('usage')
        method = getattr(self, 'do_' + name.replace('-', '_'), None)
        if not method:
            raise Fault('usage')
        try:
            return method(words, rest)
        except IndexError:  # a word is missing
            raise Fault('usage')

    def do_make_tokenizer(self, words, _):
        a = self.args(words[1:], ranks=lambda t: self.number(t, 256, 10**5),
                      seed=lambda t: self.number(t, 1, 2147483646))
        data = make_tokenizer(a['ranks'], a['seed'])
        (self.dir / words[0]).write_bytes(data)
        return [f'ranks={data.count(10)} bytes={len(data)} hash={fnv(data)}']

    def do_make_model(self, words, _):
        a = self.args(words[1:], name=str, seed=lambda t: self.number(t, 1, 2147483646),
                      **{k: self.number for k in NUMBERS})
        data, tensors, count = make_model(a, a['seed'])
        (self.dir / words[0]).write_bytes(data)
        return [f'tensors={tensors} parameters={count} bytes={len(data)} hash={fnv(data)}']

    def do_inspect(self, words, _):
        c, header, _ = read_header(self.read(words[0]))
        out = [c['name'] + ''.join(f' {k}={c[k]}' for k in NUMBERS)]
        for n in sorted(header):
            e = header[n]
            out.append(f'{n} {"x".join(map(str, e["shape"]))} {e["data_offsets"][0]} {e["data_offsets"][1]}')
        return out

    def do_patch(self, words, _):
        data, at, new = bytearray(self.read(words[0])), self.number(words[1]), self.hex(words[2])
        if at + len(new) > len(data):
            raise Fault('usage')
        data[at:at + len(new)] = new
        (self.dir / words[0]).write_bytes(data)
        return ['patched']

    def do_truncate(self, words, _):
        data = self.read(words[0])
        if self.number(words[1]) >= len(data):
            raise Fault('usage')
        (self.dir / words[0]).write_bytes(data[:self.number(words[1])])
        return ['truncated']

    def do_load(self, words, _):
        model, tok = Model(self.read(words[0])), Tokenizer(self.read(words[1]))
        if tok.size != model.config['vocab']:
            raise Fault('vocab')
        self.model, self.tok, self.engine = model, tok, None
        return [f'loaded {model.config["name"]}']

    def do_pieces(self, _, rest):
        self.need(self.model)
        return [' '.join(dumps(p.decode()) for p in self.tok.pieces(self.json(rest, str)))]

    def do_encode(self, _, rest):
        self.need(self.model)
        return [','.join(map(str, self.tok.encode(self.json(rest, str))))]

    def ids(self, text):
        found = self.json(text, list)
        if not all(is_whole(t) and 0 <= t < self.need(self.model).config['vocab'] for t in found):
            raise Fault('usage')
        return found

    def do_decode(self, _, rest):
        self.need(self.model)
        return [dumps(b''.join(map(self.tok.bytes_of, self.ids(rest))).decode(errors='replace'))]

    def do_top(self, words, rest):
        m = self.need(self.model)
        past = m.empty()
        prompt = [self.tok.begin] + self.tok.encode(self.json(rest.split(' ', 1)[1], str))
        if len(prompt) > m.config['context']:
            raise Fault('usage')
        for t in prompt:
            x = m.forward(t, past)
        s = round_scores(m.scores(x))
        order = sorted(range(len(s)), key=lambda t: (-s[t], t))[:self.number(words[0], 1, 10**6)]
        return [f'{t} {math.floor(s[t] * 10 + 0.5)} {dumps(self.tok.bytes_of(t).decode(errors="replace"))}' for t in order]

    def do_sample(self, words, _):
        if len(words) < 8:
            raise Fault('usage')
        a = self.args(words[1:], temperature=float, top_k=lambda t: self.number(t, 0, 10**6), top_p=float,
                      penalty=float, seed=self.number, count=lambda t: self.number(t, 1, 10**6), seen=json.loads)
        scores, rng = self.json(words[0], list), request_rng(a['seed'])
        if not (all(type(x) in (int, float) for x in scores) and 0 <= a['temperature'] <= 2 and 0 < a['top_p'] <= 1 and 0.01 <= a['penalty'] <= 2 and scores
                and all(is_whole(t) and 0 <= t < len(scores) for t in a['seen'])):
            raise Fault('usage')
        a['repetition_penalty'] = a['penalty']
        return [','.join(str(choose(scores, a, a['seen'], rng)) for _ in range(a['count']))]

    def do_stream(self, words, _):
        self.need(self.model)
        stops = self.json(words[0], list) if len(words) > 1 else ['']
        if not all(isinstance(s, str) and s for s in stops):
            raise Fault('usage')
        text, out = Text(stops), []
        for t in self.ids(words[1]):
            sent = text.add(self.tok.bytes_of(t))
            out += [dumps(sent)] if sent else []
            if text.stopped:
                return [' '.join(out + ['stop'])]
        sent = text.close()
        return [' '.join(out + ([dumps(sent)] if sent else []) + ['length'])]

    def do_http(self, _, rest):
        return [read_http(self.json(rest, str).encode())]

    def do_engine(self, words, _):
        a = self.args(words, **{k: self.number for k in 'pages batch tokens waiting user_waiting'.split()})
        self.engine = Engine(self.need(self.model), self.tok, a)
        return ['engine']

    def do_request(self, words, rest):
        e = self.need(self.engine)
        body = rest.split(' ', 2)[2] if len(words) > 2 else ''
        number, answer = e.handle(words[0], words[1], body)
        return self.out([(number, f'{answer[0]} {answer[1]}' if answer else 'queued')])

    def do_step(self, words, _):
        e, out = self.need(self.engine), []
        for _ in range(self.number(words[0], 1, 10**6) if words else 1):
            events = e.step()
            if events is None:
                break
            out += self.out(events)
        return out

    def do_run(self, _, __):
        e, out, n = self.need(self.engine), [], 0
        while (events := e.step()) is not None:
            out, n = out + self.out(events), n + 1
        return out + [f'steps={n}']

    def do_cancel(self, words, _):
        if not self.need(self.engine).cancel(self.number(words[0])):
            raise Fault('request')
        return ['cancelled']

    def do_state(self, _, __):
        return self.need(self.engine).state()


def run_script(path, directory):
    script = Script(directory)
    for line in pathlib.Path(path).read_text().split('\n'):
        if line and not line.startswith('#'):
            try:
                lines = script.run(line)
            except Fault as fault:
                lines = [f'error: {fault}']
            except OSError:
                lines = ['error: io']
            for text in lines:
                print(text)


# Section 13, without the network: each request runs alone.

def requests_of(count):
    words, rng = [w for w, _ in make_words(101)], Rng(137)

    def text(n):
        return ' '.join(pick() for _ in range(n))

    def pick():
        limit = rng.next() % 300 + 1
        return words[rng.next() % limit]
    systems = [text(40) for _ in range(4)]

    def body(chat):
        o = {'model': 'tiny-chat'}
        if chat:
            messages = [('system', systems[rng.next() % 4])]
            for _ in range(rng.next() % 2):
                messages.append(('user', text(rng.next() % 12 + 4)))
                messages.append(('assistant', text(rng.next() % 12 + 4)))
            messages.append(('user', text(rng.next() % 20 + 5)))
            o['messages'] = [{'role': r, 'content': c} for r, c in messages]
        else:
            o['prompt'] = text(rng.next() % 30 + 5)
        o['max_tokens'] = rng.next() % 32 + 8
        o.update([{'temperature': 0}, {'temperature': 0.7, 'top_p': 0.9}, {'temperature': 1, 'top_k': 40},
                  {'temperature': 0, 'repetition_penalty': 1.3}][rng.next() % 4])
        o['seed'] = rng.next() % 1000
        if rng.next() % 4 == 0:
            o['stop'] = [' ' + words[rng.next() % 300], 'ment', '日']
        o['stream'] = rng.next() % 3 > 0
        if o['stream']:
            o['stream_options'] = {'include_usage': True}
        o['user'] = f'user-{rng.next() % 5}'
        return o
    out = []
    for i in range(count):
        if i >= 400:
            out.append(out[i % 400])
            continue
        if i % 10 == 9:
            method, path, sent = out[i - 5]
            if isinstance(sent, dict):
                sent = dict(sent, stream=not sent['stream'])
            out.append((method, path, sent))
            continue
        k = rng.next() % 16
        chat = '/v1/chat/completions'
        if k == 0:
            out.append(('GET', '/health', ''))
        elif k == 1:
            fault = rng.next() % 5
            if fault == 4:
                out.append(('GET', chat, ''))
                continue
            sent = body(True)
            sent.update([{}, {'temperature': 3}, {'model': 'big-chat'}, {'colour': True}][fault])
            raw = dumps(sent)
            out.append(('POST', chat, raw.encode()[:len(raw.encode()) // 2] if fault == 0 else raw))
        elif k < 4:
            out.append(('POST', '/v1/completions', body(False)))
        else:
            out.append(('POST', chat, body(True)))
    return out


def bench(count):
    files = make_tokenizer(763, 101)
    config = dict(name='tiny-chat', vocab=768, dim=64, layers=3, heads=4, kv_heads=2, hidden=160, context=512)
    model_file = make_model(config, 103)[0]
    engine = Engine(Model(model_file), Tokenizer(files),
                    dict(pages=48, batch=8, tokens=96, waiting=64, user_waiting=64))
    lines, answered, errors, streamed, prompts, made = [], 0, 0, 0, 0, 0
    before = {}
    for i, (method, path, sent) in enumerate(requests_of(count)):
        if not isinstance(sent, dict):
            _, (status, body) = engine.handle(method, path, sent)
            lines.append(f'{i} {status} {body}\n')
            errors += status != 200
            continue
        plain = {k: v for k, v in sent.items() if k != 'stream_options'}
        key = dumps(dict(plain, stream=False))
        if key not in before:
            _, answer = engine.handle(method, path, key)
            assert answer is None, answer
            while (events := engine.step()) is not None:
                last = events
            o = json.loads(last[-1][1][4:])
            c = o['choices'][0]
            before[key] = (c['finish_reason'], o['usage']['prompt_tokens'], o['usage']['completion_tokens'],
                           c['text'] if 'text' in c else c['message']['content'])
        reason, p, a, text = before[key]
        lines.append(f'{i} 200 {reason} {p} {a} {text}\n')
        answered, streamed = answered + 1, streamed + sent['stream']
        prompts, made = prompts + p, made + a
    if '-v' in sys.argv:
        print(''.join(lines), file=sys.stderr)
    print(f'llm_server requests={count} answered={answered} errors={errors} streamed={streamed} '
          f'prompt_tokens={prompts} completion_tokens={made} files={fnv(files + model_file)} '
          f'checksum={fnv("".join(lines).encode())}')


if __name__ == '__main__':
    if sys.argv[1] == 'script':
        NOISE = float(sys.argv[4]) if len(sys.argv) > 4 else 0.0
        run_script(sys.argv[2], sys.argv[3])
    else:
        if len(sys.argv) > 3 and sys.argv[3] != '-v':
            NOISE = float(sys.argv[3])
        bench(int(sys.argv[2]))
