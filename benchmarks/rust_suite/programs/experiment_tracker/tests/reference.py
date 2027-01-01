#!/usr/bin/env python3
"""A plain version of the experiment tracker, written from SPEC.md to check the
others. It is short and slow, and keeps all points in memory.

    python3 reference.py <runs> <dir>
    python3 reference.py script <file> <dir>
"""
import hashlib
import math
import os
import re
import shutil
import struct
import sys
import zlib

UNIT = 10**9
LIMIT = 10**18
STATES = ['running', 'finished', 'failed', 'killed']
MISSING = None


class Fault(Exception):
    pass


def fail(code):
    raise Fault(code)


# Values. A parameter is ('n', units), ('t', text) or ('b', bool).

def number_text(units):
    whole, part = divmod(abs(units), UNIT)
    text = f'{whole}.{part:09d}'.rstrip('0').rstrip('.')
    return '-' + text if units < 0 else text


def real(units):
    return float(units) / 1e9


def real_text(x, digits=6):
    text = f'{x:.{digits}f}'.rstrip('0').rstrip('.')
    return '0' if text == '-0' else text


def r9(x):
    return round(x * 1e9) / 1e9


def quoted(text):
    for a, b in (('\\', '\\\\'), ('"', '\\"'), ('\n', '\\n'), ('\t', '\\t')):
        text = text.replace(a, b)
    return f'"{text}"'


def param_text(value, quotes=True):
    kind, x = value
    if kind == 'n':
        return number_text(x)
    if kind == 'b':
        return 'true' if x else 'false'
    return quoted(x) if quotes else x


def field(x):
    if x is None:
        return ''
    if x == '' or any(c in x for c in ',"\n\r'):
        return '"' + x.replace('"', '""') + '"'
    return x


def table(names, rows):
    return ''.join(','.join(field(x) for x in row) + '\n' for row in [names, *rows])


def order_bytes(text):
    return text.encode()


# Tokens.

NAME = re.compile(rb'[A-Za-z_](?:[A-Za-z0-9_]|/(?=[A-Za-z]))*')
NUMBER = re.compile(rb'(\d+)(?:\.(\d+))?(?:[eE]([+-]?)(\d+))?')
SYMBOL = re.compile(rb'==|!=|<=|>=|[(),;.=<>+\-*/~]')


def units_of(match):
    """The value of a number token: whole or None, units or None."""
    digits, part, sign, power = match.groups()
    if part is None and power is None:
        whole = int(digits)
        if whole > LIMIT:
            fail('range')
        return whole, (whole * UNIT if whole <= UNIT else None)
    if power is not None and len(power) > 4:
        fail('range')
    power = int(power or 0) * (-1 if sign == b'-' else 1)
    mantissa = int(digits + (part or b''))
    power += 9 - len(part or b'')
    if mantissa == 0:
        return None, 0
    while mantissa % 10 == 0:
        mantissa //= 10
        power += 1
    if power < 0 or power > 18 or mantissa * 10**power > LIMIT:
        fail('range')
    return None, mantissa * 10**power


def statements(data):
    """Yields a list of tokens or a Fault for each statement."""
    at, size = 0, len(data)

    def space(at):
        while at < size:
            if data[at] in b' \t\r\n':
                at += 1
            elif data[at] == 35:
                while at < size and data[at] != 10:
                    at += 1
            else:
                break
        return at

    def text(at):
        """(value or None, position after)."""
        at += 1
        out, good = bytearray(), True
        while at < size and data[at] != 10:
            byte = data[at]
            at += 1
            if byte == 34:
                try:
                    return (out.decode() if good else None), at
                except UnicodeDecodeError:
                    return None, at
            if byte == 92 and at < size and data[at] != 10:
                escape = {34: 34, 92: 92, 110: 10, 116: 9}.get(data[at])
                at += 1
                if escape is None:
                    good = False
                else:
                    out.append(escape)
            elif byte == 92:
                good = False
            else:
                out.append(byte)
        return None, at

    def skip(at):
        while at < size:
            if data[at] == 34:
                at = text(at)[1]
            elif data[at] == 35:
                at = space(at)
            elif data[at] == 59:
                return at + 1
            else:
                at += 1
        return at

    at = space(at)
    while at < size:
        tokens = []
        fault = None
        while True:
            at = space(at)
            if at >= size:
                fault = Fault('syntax')
                break
            if data[at] == 34:
                value, at = text(at)
                if value is None:
                    fault = Fault('syntax')
                    break
                tokens.append(('text', value))
                continue
            match = NAME.match(data, at)
            if match:
                at = match.end()
                if len(match.group()) > 100:
                    fault = Fault('range')
                    break
                tokens.append(('name', match.group().decode()))
                continue
            match = NUMBER.match(data, at)
            if match:
                at = match.end()
                try:
                    tokens.append(('number', units_of(match)))
                except Fault as error:
                    fault = error
                    break
                continue
            match = SYMBOL.match(data, at)
            if not match:
                at += 1
                fault = Fault('syntax')
                break
            at = match.end()
            if match.group() == b';':
                break
            tokens.append((match.group().decode(), None))
        if fault:
            at = skip(at) if not (at >= size) else at
            yield fault
        else:
            yield tokens + [('end', None)]
        at = space(at)


# Grammar. Expressions are tuples whose first part says what they are.

PLAIN = ['id', 'name', 'state', 'parent', 'depth', 'created', 'ended', 'duration', 'artefacts']
FUNCTIONS = {'abs': 1, 'sqrt': 1, 'log10': 1, 'lower': 1, 'length': 1, 'if': 3}
AGGREGATES = ['count', 'sum', 'mean', 'min', 'max', 'median', 'std']
STATISTICS = ['count', 'nans', 'first', 'last', 'min', 'max', 'sum', 'mean', 'first_step',
              'last_step', 'min_step', 'max_step', 'std', 'median', 'area', 'slope']


class Reader:
    def __init__(self, tokens):
        self.tokens, self.at, self.level = tokens, 0, 0

    @property
    def kind(self):
        return self.tokens[self.at][0]

    @property
    def value(self):
        return self.tokens[self.at][1]

    def take(self, kind):
        if self.kind != kind:
            fail('syntax')
        self.at += 1
        return self.tokens[self.at - 1][1]

    def accept(self, kind):
        if self.kind == kind:
            self.at += 1
            return True
        return False

    def is_word(self, word):
        return self.kind == 'name' and self.value == word

    def word(self, word):
        if self.is_word(word):
            self.at += 1
            return True
        return False

    def expect(self, word):
        if not self.word(word):
            fail('syntax')

    def whole(self, low=0, high=LIMIT):
        if self.kind != 'number' or self.value[0] is None:
            fail('syntax')
        n = self.take('number')[0]
        if not low <= n <= high:
            fail('range')
        return n

    def units(self):
        negative = self.accept('-')
        n = self.take('number')[1]
        if n is None:
            fail('range')
        return -n if negative else n

    def literal(self):
        if self.kind == 'text':
            return 't', self.take('text')
        for word in ('true', 'false'):
            if self.word(word):
                return 'b', word == 'true'
        return 'n', self.units()

    def many(self, read):
        found = [read()]
        while self.accept(','):
            found.append(read())
        return found

    # Expressions.

    def deeper(self, read):
        self.level += 1
        if self.level > 100:
            fail('range')
        found = read()
        self.level -= 1
        return found

    def expr(self):
        left = self.conjunction()
        while self.word('or'):
            left = ('or', left, self.conjunction())
        return left

    def conjunction(self):
        left = self.negation()
        while self.word('and'):
            left = ('and', left, self.negation())
        return left

    def negation(self):
        if self.word('not'):
            return 'not', self.deeper(self.negation)
        return self.comparison()

    def comparison(self):
        left = self.sum()
        for op in ('==', '!=', '<', '<=', '>', '>='):
            if self.accept(op):
                return op, left, self.sum()
        if self.accept('~'):
            return '~', left, self.take('text')
        if self.word('in'):
            return 'in', left, self.literals()
        if self.word('is'):
            negated = self.word('not')
            self.expect('missing')
            return ('not', ('missing', left)) if negated else ('missing', left)
        return left

    def literals(self):
        self.take('(')
        found = self.many(self.literal)
        self.take(')')
        return found

    def sum(self):
        left = self.product()
        while self.kind in '+-':
            op = self.kind
            self.at += 1
            left = (op, left, self.product())
        return left

    def product(self):
        left = self.unary()
        while self.kind in '*/':
            op = self.kind
            self.at += 1
            left = (op, left, self.unary())
        return left

    def unary(self):
        if self.accept('-'):
            return 'minus', self.deeper(self.unary)
        return self.primary()

    def primary(self):
        if self.kind == 'number':
            whole, units = self.take('number')
            return 'value', float(whole) if whole is not None else real(units)
        if self.kind == 'text':
            return 'value', self.take('text')
        if self.accept('('):
            found = self.deeper(self.expr)
            self.take(')')
            return found
        name = self.take('name')
        if name in ('true', 'false'):
            return 'value', name == 'true'
        if name == 'not':
            fail('syntax')
        if name in ('param', 'tag'):
            self.take('.')
            return name, self.take('name')
        if name == 'metric':
            self.at -= 1
            return self.metric()
        if self.accept('('):
            def arguments():
                return [] if self.kind == ')' else self.many(self.expr)
            found = self.deeper(arguments)
            self.take(')')
            return 'call', name, found
        return 'plain', name

    def metric(self):
        """('metric', name, statistic, argument, as written)."""
        self.expect('metric')
        self.take('.')
        name = self.take('name')
        if not self.accept('.'):
            return 'metric', name, 'last', 0, ''
        stat = self.take('name')
        if stat in ('at', 'tail'):
            self.take('(')
            n = self.whole(1, UNIT) if stat == 'tail' else self.whole()
            self.take(')')
            return 'metric', name, stat, n, f'{stat}({n})'
        if re.fullmatch(r'p\d{1,3}', stat):
            if int(stat[1:]) > 100:
                fail('range')
            found = 'metric', name, 'p', int(stat[1:]), stat
        elif stat in STATISTICS:
            found = 'metric', name, stat, 0, stat
        else:
            fail('no such field')
        if self.kind == '(':
            fail('syntax')
        return found

    def item(self):
        e = self.expr()
        return e, (self.take('name') if self.word('as') else None)

    def sorting(self):
        return self.expr(), self.word('desc')

    def where(self):
        return self.expr() if self.word('where') else None

    def smooth(self):
        if not self.word('smooth'):
            return None
        if self.word('ema'):
            u = self.take('number')
            u = u[1]
            if u is None or u >= UNIT:
                fail('range')
            return 'ema', real(u)
        for word in ('mean', 'median'):
            if self.word(word):
                return word, self.whole(1, 10000)
        fail('syntax')

    def points(self):
        return self.whole(3, 100000) if self.word('points') else None

    def time(self):
        return self.whole() if self.word('at') else None


def item_name(item, position):
    e, name = item
    if name:
        return name
    if e[0] == 'plain':
        return e[1]
    if e[0] in ('param', 'tag'):
        return f'{e[0]}.{e[1]}'
    if e[0] == 'metric':
        return metric_name(e)
    return f'column{position + 1}'


def metric_name(e):
    return f'metric.{e[1]}' + (f'.{e[4]}' if e[4] else '')


def check(e, aggregates):
    """Names and arguments, a call before its arguments."""
    kind = e[0]
    if kind == 'plain':
        if e[1] not in PLAIN:
            fail('no such field')
    elif kind == 'call':
        name, arguments = e[1], e[2]
        if name in AGGREGATES:
            if not (len(arguments) == 1 or name == 'count' and not arguments):
                fail('type')
            if not aggregates:
                fail('type')
            aggregates = False
        elif name == 'coalesce':
            if len(arguments) < 2:
                fail('type')
        elif name not in FUNCTIONS:
            fail('no such function')
        elif len(arguments) != FUNCTIONS[name]:
            fail('type')
        for x in arguments:
            check(x, aggregates)
    elif kind not in ('value', 'param', 'tag', 'metric'):
        for x in e[1:]:
            if isinstance(x, tuple):
                check(x, aggregates)


def has_aggregate(e):
    if e[0] == 'call':
        return e[1] in AGGREGATES or any(has_aggregate(x) for x in e[2])
    if e[0] in ('value', 'param', 'tag', 'metric', 'plain'):
        return False
    return any(isinstance(x, tuple) and has_aggregate(x) for x in e[1:])


# Statistics.

class Damaged(list):
    """The points of a series that can't be read."""


def median(values):
    n = len(values)
    if n % 2:
        return values[n // 2]
    return (values[n // 2 - 1] + values[n // 2]) / 2


def statistic(run, name, stat, n):
    if name not in run.metrics:
        return MISSING
    points = run.metrics[name]
    good = [(s, v) for s, v in points if v is not None]
    m = len(good)
    if stat == 'count':
        return float(m)
    if stat == 'nans':
        return float(len(points) - m)
    if stat in ('first', 'last', 'min', 'max', 'sum', 'mean', 'first_step', 'last_step'):
        if m == 0:
            return MISSING
        values = [v for _, v in good]
        return {'first': lambda: real(values[0]), 'last': lambda: real(values[-1]),
                'min': lambda: real(min(values)), 'max': lambda: real(max(values)),
                'sum': lambda: real(sum(values)), 'mean': lambda: real(sum(values)) / m,
                'first_step': lambda: float(good[0][0]),
                'last_step': lambda: float(good[-1][0])}[stat]()
    if name in run.damaged:
        fail('corrupt')
    if m == 0:
        return MISSING
    values = [v for _, v in good]
    if stat == 'min_step':
        return float(good[values.index(min(values))][0])
    if stat == 'max_step':
        return float(good[values.index(max(values))][0])
    mean = real(sum(values)) / m
    if stat == 'std':
        return deviation([real(v) for v in values], mean)
    if stat == 'median':
        return median([real(v) for v in sorted(values)])
    if stat == 'p':
        return real(sorted(values)[max((n * m + 99) // 100, 1) - 1])
    if stat == 'at':
        found = [v for s, v in good if s <= n]
        return real(found[-1]) if found else MISSING
    if stat == 'tail':
        k = min(n, m)
        return real(sum(values[m - k:])) / k
    if stat == 'area':
        area = 0.0
        for (s, v), (t, w) in zip(good, good[1:]):
            area += float(t - s) * (real(v) + real(w)) / 2
        return area
    middle = float(sum(s for s, _ in good)) / m
    a = b = 0.0
    for s, v in good:
        a += (float(s) - middle) * (real(v) - mean)
        b += (float(s) - middle) * (float(s) - middle)
    return MISSING if b == 0 else a / b


def deviation(values, mean):
    total = 0.0
    for x in values:
        total += (x - mean) * (x - mean)
    return math.sqrt(total / len(values))


# Evaluation.

def is_real(x):
    return isinstance(x, float)


def finite(x):
    return x if math.isfinite(x) else MISSING


def fits(pattern, text):
    return re.fullmatch(''.join('.*' if c == '*' else '.' if c == '?' else re.escape(c)
                                for c in pattern), text, re.S) is not None


def compare(op, a, b):
    if type(a) is not type(b) or a is MISSING:
        return False
    if isinstance(a, str):
        a, b = a.encode(), b.encode()
    if op == '==':
        return a == b
    if op == '!=':
        return a != b
    if isinstance(a, bool):
        return False
    return {'<': a < b, '<=': a <= b, '>': a > b, '>=': a >= b}[op]


def literal_value(literal):
    return real(literal[1]) if literal[0] == 'n' else literal[1]


def evaluate(store, e, run, group=None):
    def value(x):
        return evaluate(store, x, run, group)

    kind = e[0]
    if kind == 'value':
        return e[1]
    if kind == 'or':
        return value(e[1]) is True or value(e[2]) is True
    if kind == 'and':
        return value(e[1]) is True and value(e[2]) is True
    if kind == 'not':
        return value(e[1]) is not True
    if kind == 'missing':
        return value(e[1]) is MISSING
    if kind == '~':
        x = value(e[1])
        return isinstance(x, str) and fits(e[2], x)
    if kind == 'in':
        x = value(e[1])
        return any(compare('==', x, literal_value(y)) for y in e[2])
    if kind in ('==', '!=', '<', '<=', '>', '>='):
        return compare(kind, value(e[1]), value(e[2]))
    if kind == 'minus':
        x = value(e[1])
        return -x if is_real(x) else MISSING
    if kind in '+-*/':
        a, b = value(e[1]), value(e[2])
        if not (is_real(a) and is_real(b)) or kind == '/' and b == 0:
            return MISSING
        return finite(a + b if kind == '+' else a - b if kind == '-' else a * b if kind == '*' else a / b)
    if kind == 'call':
        name, arguments = e[1], e[2]
        if name in AGGREGATES:
            return aggregate(store, name, arguments, group)
        if name == 'if':
            return value(arguments[1] if value(arguments[0]) is True else arguments[2])
        if name == 'coalesce':
            for x in arguments:
                found = value(x)
                if found is not MISSING:
                    return found
            return MISSING
        x = value(arguments[0])
        if name in ('lower', 'length'):
            if not isinstance(x, str):
                return MISSING
            if name == 'length':
                return float(len(x))
            return ''.join(c.lower() if 'A' <= c <= 'Z' else c for c in x)
        if not is_real(x):
            return MISSING
        if name == 'abs':
            return abs(x)
        if name == 'sqrt':
            return math.sqrt(x) if x >= 0 else MISSING
        return r9(math.log10(x)) if x > 0 else MISSING
    if run is None:
        return MISSING
    if kind == 'param':
        x = run.params.get(e[1])
        return MISSING if x is None else literal_value(x)
    if kind == 'tag':
        return run.tags.get(e[1])
    if kind == 'metric':
        return statistic(run, e[1], e[2], e[3])
    name = e[1]
    if name in ('name', 'state'):
        return getattr(run, name)
    x = {'id': run.id, 'parent': run.parent or None, 'depth': store.depth(run),
         'created': run.created, 'ended': run.ended,
         'duration': None if run.ended is None else run.ended - run.created,
         'artefacts': len(run.artefacts)}[name]
    return MISSING if x is None else float(x)


def aggregate(store, name, arguments, group):
    if not arguments:
        return float(len(group))
    values = [evaluate(store, arguments[0], run) for run in group]
    if name == 'count':
        return float(sum(x is not MISSING for x in values))
    values = [x for x in values if is_real(x)]
    if not values:
        return MISSING
    total = 0.0
    for x in values:
        total += x
    if name == 'sum':
        return finite(total)
    if name == 'mean':
        return finite(total / len(values))
    if name == 'min':
        return min(values)
    if name == 'max':
        return max(values)
    if name == 'median':
        return finite(median(sorted(values)))
    if not math.isfinite(total / len(values)):
        return MISSING
    return finite(deviation(values, total / len(values)))


def key_of(x):
    """Equal for equal values, and in their order. Missing comes last."""
    if x is MISSING:
        return 3, 0
    if isinstance(x, bool):
        return 2, x
    if isinstance(x, str):
        return 1, x.encode()
    return 0, x + 0.0


def cell(x):
    if x is MISSING:
        return None
    if isinstance(x, bool):
        return 'true' if x else 'false'
    return x if isinstance(x, str) else real_text(x)


def grouped(store, runs, keys):
    groups = {}
    for run in runs:
        groups.setdefault(tuple(key_of(evaluate(store, e, run)) for e in keys), []).append(run)
    return list(groups.values())


# Bytes.

def varint(n):
    out = bytearray()
    while n >= 128:
        out.append(n & 127 | 128)
        n >>= 7
    out.append(n)
    return bytes(out)


def zigzag(v):
    return varint(v * 2 if v >= 0 else -v * 2 - 1)


def string(text):
    data = text.encode()
    return varint(len(data)) + data


def packed(numbers):
    out = bytearray()
    for i in range(0, len(numbers), 64):
        block = numbers[i:i + 64]
        width = max(block).bit_length()
        bits = 0
        for k, x in enumerate(block):
            bits |= x << k * width
        out.append(width)
        out += bits.to_bytes((len(block) * width + 7) // 8, 'little')
    return bytes(out)


def zz(v):
    return v * 2 if v >= 0 else -v * 2 - 1


def chunk_body(points):
    out = varint(len(points)) + varint(points[0][0])
    gaps = [b[0] - a[0] for a, b in zip(points, points[1:])]
    if len(set(gaps)) <= 1:
        out += b'\0' + varint(gaps[0] if gaps else 0)
    else:
        out += b'\1' + packed(gaps)
    nans = [i for i, (_, v) in enumerate(points) if v is None]
    out += varint(len(nans))
    before = -1
    for i in nans:
        out += varint(i - before - 1)
        before = i
    values = [v for _, v in points if v is not None]
    if not values:
        return out
    e = 9
    while any(v % 10**e for v in values):
        e -= 1
    values = [v // 10**e for v in values]
    differences = [b - a for a, b in zip(values, values[1:])]
    seconds = [b - a for a, b in zip([0] + differences, differences)]
    runs = []
    for v in values:
        if runs and runs[-1][1] == v:
            runs[-1][0] += 1
        else:
            runs.append([1, v])
    low = min(values)
    forms = [zigzag(values[0]) + packed([zz(d) for d in differences]),
             zigzag(values[0]) + packed([zz(d) for d in seconds]),
             b''.join(varint(n) + zigzag(v) for n, v in runs),
             zigzag(low) + packed([v - low for v in values])]
    code = min(range(4), key=lambda i: len(forms[i]))
    return out + bytes([e, code]) + forms[code]


class Bytes:
    def __init__(self, data):
        self.data, self.at = data, 0

    def take(self, n):
        if n < 0 or self.at + n > len(self.data):
            fail('corrupt')
        self.at += n
        return self.data[self.at - n:self.at]

    def varint(self):
        n = shift = 0
        while True:
            byte = self.take(1)[0]
            n |= (byte & 127) << shift
            if byte < 128:
                return n if n < 2**64 else fail('corrupt')
            shift += 7
            if shift > 63:
                fail('corrupt')

    def zigzag(self):
        n = self.varint()
        return n >> 1 if n % 2 == 0 else -(n >> 1) - 1

    def string(self):
        try:
            return self.take(self.varint()).decode()
        except UnicodeDecodeError:
            fail('corrupt')

    def packed(self, n):
        out = []
        while len(out) < n:
            size = min(64, n - len(out))
            width = self.take(1)[0]
            if width > 64:
                fail('corrupt')
            bits = int.from_bytes(self.take((size * width + 7) // 8), 'little')
            out += [bits >> i * width & (1 << width) - 1 for i in range(size)]
        return out

    def chunk(self):
        n = self.varint()
        if not 1 <= n <= 4096:
            fail('corrupt')
        steps = [self.varint()]
        kind = self.take(1)[0]
        if kind == 0:
            gap = self.varint()
            gaps = [gap] * (n - 1)
        elif kind == 1:
            gaps = self.packed(n - 1)
        else:
            fail('corrupt')
        for gap in gaps:
            if gap == 0:
                fail('corrupt')
            steps.append(steps[-1] + gap)
        nans = set()
        at = -1
        for _ in range(self.varint()):
            at += self.varint() + 1
            nans.add(at)
        if at >= n or steps[-1] > LIMIT:
            fail('corrupt')
        m = n - len(nans)
        values = []
        if m:
            e, code = self.take(2)
            if e > 9 or code > 3:
                fail('corrupt')
            if code == 2:
                while len(values) < m:
                    k = self.varint()
                    if k == 0 or k > m - len(values):
                        fail('corrupt')
                    values += [self.zigzag()] * k
            else:
                values = [self.zigzag()]
                rest = self.packed(m - 1 if code < 3 else m)
                if code == 3:
                    values = [values[0] + x for x in rest]
                else:
                    step = 0
                    for x in rest:
                        x = x >> 1 if x % 2 == 0 else -(x >> 1) - 1
                        step = step + x if code == 1 else x
                        values.append(values[-1] + step)
            values = [v * 10**e for v in values]
            if any(abs(v) > LIMIT for v in values):
                fail('corrupt')
        values = iter(values)
        return [(s, None if i in nans else next(values)) for i, s in enumerate(steps)]


# The store.

class Run:
    def __init__(self, number, project, parent, name, created):
        self.id, self.project, self.parent = number, project, parent
        self.name, self.created, self.state, self.ended = name, created, 'running', None
        self.params, self.tags, self.metrics, self.artefacts = {}, {}, {}, {}
        # How many points of a metric are in segments, and metrics that can't be read.
        self.stored, self.damaged = {}, set()


class Sweep:
    pass


def write(path, data):
    try:
        with open(path, 'wb') as file:
            file.write(data)
    except OSError:
        fail('io')


def read(path):
    try:
        with open(path, 'rb') as file:
            return file.read()
    except OSError:
        fail('io')


class Store:
    def __init__(self, directory):
        self.top = directory
        self.directory = f'{directory}/store'
        os.makedirs(self.directory, exist_ok=True)
        self.epoch, self.clock, self.next_run, self.next_segment = 0, 0, 1, 1
        self.projects, self.runs, self.sweeps, self.segments = [], {}, [], []
        self.records = self.dropped = 0
        path = f'{self.directory}/catalog.bin'
        if os.path.exists(path):
            self.load(read(path))
        self.open_log()

    def file(self, name):
        return f'{self.directory}/{name}'

    def segment(self, n):
        return self.file(f'segment-{n:06d}.col')

    def load(self, data):
        if len(data) < 20 or data[:8] != b'XTCAT001':
            fail('corrupt')
        self.epoch, size, crc = struct.unpack('<III', data[8:20])
        body = data[20:]
        if len(body) != size or zlib.crc32(body) != crc:
            fail('corrupt')
        cursor = Bytes(body)
        self.next_run, self.next_segment = cursor.varint(), cursor.varint()
        self.segments = [cursor.varint() for _ in range(cursor.varint())]
        limit = self.next_run
        self.next_run = 1
        while cursor.at < len(body):
            self.do(cursor)
        self.next_run = limit
        for n in self.segments:
            self.load_segment(read(self.segment(n)))

    def load_segment(self, data):
        if len(data) < 24 or data[:8] != b'XTSEG001' or data[-8:] != b'XTSEGEND':
            fail('corrupt')
        size, crc = struct.unpack('<II', data[-16:-8])
        start = len(data) - 16 - size
        if start < 8 or zlib.crc32(data[start:-16]) != crc:
            fail('corrupt')
        cursor = Bytes(data[start:-16])
        at = 8
        for _ in range(cursor.varint()):
            number, metric, size = cursor.varint(), cursor.string(), cursor.varint()
            crc = struct.unpack('<I', cursor.take(4))[0]
            count, nans = cursor.varint(), cursor.varint()
            first, last = cursor.varint(), cursor.varint()
            facts = None
            if nans < count:
                facts = [cursor.varint(), cursor.varint()] + [cursor.zigzag() for _ in range(4)]
                facts.append(int.from_bytes(cursor.take(16), 'little', signed=True))
            body = data[at:at + size]
            at += size
            if number not in self.runs:
                continue
            run = self.runs[number]
            if zlib.crc32(body) != crc:
                # Points with the same facts, so that the other statistics work.
                run.damaged.add(metric)
                points = self.stand_in(count, nans, first, last, facts)
            else:
                points = Bytes(body).chunk()
            run.metrics.setdefault(metric, []).extend(points)
            run.stored[metric] = len(run.metrics[metric])

    def stand_in(self, count, nans, first, last, facts):
        """Points for which `first` to `sum` are as the footer says."""
        points = [(first, None)] * nans
        if facts is None:
            return points[1:] + [(last, None)]
        size = count - nans
        start, end, low, high, total = facts[2:]
        if size == 1:
            return points + [(facts[0], start)]
        middle = [v for v in (low, high) if v not in (start, end)]
        left = size - 2 - len(middle)
        rest = total - start - end - sum(middle)
        middle += [rest // left + (i < rest % left) for i in range(left)]
        good = [start, *middle, end]
        steps = [facts[0]] * (size - 1) + [facts[1]]
        return points + list(zip(steps, good))

    def open_log(self):
        path = self.file('log.bin')
        data = read(path) if os.path.exists(path) else b''
        if len(data) >= 12:
            if data[:8] != b'XTLOG001' or struct.unpack('<I', data[8:12])[0] > self.epoch:
                fail('corrupt')
        if len(data) < 12 or struct.unpack('<I', data[8:12])[0] < self.epoch:
            write(path, b'XTLOG001' + struct.pack('<I', self.epoch))
            return
        at = 12
        while at + 8 <= len(data):
            size, crc = struct.unpack('<II', data[at:at + 8])
            body = data[at + 8:at + 8 + size]
            if size == 0 or len(body) < size or zlib.crc32(body) != crc:
                break
            cursor = Bytes(body)
            while cursor.at < size:
                self.do(cursor)
            at += 8 + size
            self.records += 1
        self.dropped = len(data) - at
        if self.dropped:
            with open(path, 'r+b') as file:
                file.truncate(at)

    def commit(self, body):
        if not body:
            return
        with open(self.file('log.bin'), 'ab') as file:
            file.write(struct.pack('<II', len(body), zlib.crc32(body)) + body)
        cursor = Bytes(body)
        while cursor.at < len(body):
            self.do(cursor)

    def known(self, number):
        return self.runs[number] if number in self.runs else fail('corrupt')

    def value(self, cursor):
        kind = cursor.take(1)[0]
        if kind == 1:
            return 'n', cursor.zigzag()
        if kind in (2, 3):
            return 'b', kind == 3
        return ('t', cursor.string()) if kind == 4 else fail('corrupt')

    def do(self, cursor):
        code = cursor.take(1)[0]
        if code == 1:
            self.projects.append(cursor.string())
        elif code == 2:
            number, project, parent, time = (cursor.varint() for _ in range(4))
            if project >= len(self.projects) or number < self.next_run or parent and parent not in self.runs:
                fail('corrupt')
            self.runs[number] = Run(number, project, parent, cursor.string(), time)
            self.next_run = number + 1
            self.clock = max(self.clock, time)
        elif code in (3, 4):
            run = self.known(cursor.varint())
            for _ in range(cursor.varint()):
                name = cursor.string()
                if code == 3:
                    run.params[name] = self.value(cursor)
                else:
                    run.tags[name] = cursor.string()
        elif code == 5:
            run = self.known(cursor.varint())
            name = cursor.string()
            points = cursor.chunk()
            series = run.metrics.setdefault(name, [])
            if series and series[-1][0] >= points[0][0]:
                fail('corrupt')
            series += points
        elif code == 6:
            run = self.known(cursor.varint())
            state = cursor.varint()
            if not 1 <= state <= 3:
                fail('corrupt')
            run.state, run.ended = STATES[state], cursor.varint()
            self.clock = max(self.clock, run.ended)
        elif code == 7:
            run = self.known(cursor.varint())
            name = cursor.string()
            digest = cursor.take(32).hex()
            run.artefacts.setdefault(name, []).append((digest, cursor.varint()))
        elif code == 8:
            for number in self.below(self.known(cursor.varint())):
                del self.runs[number]
        elif code == 9:
            sweep = Sweep()
            sweep.name, sweep.project, sweep.method = cursor.string(), cursor.varint(), cursor.varint()
            sweep.rounds, sweep.keep, sweep.highest = (cursor.varint() for _ in range(3))
            sweep.metric, sweep.stat = cursor.string(), cursor.string()
            sweep.axes = [cursor.string() for _ in range(cursor.varint())]
            sweep.trials = []
            for _ in range(cursor.varint()):
                rung = cursor.varint()
                sweep.trials.append([rung, [self.value(cursor) for _ in sweep.axes], None])
            self.sweeps.append(sweep)
        elif code == 10:
            sweep = self.sweeps[cursor.varint()]
            trial = sweep.trials[cursor.varint()]
            trial[2] = cursor.varint()
        elif code == 11:
            sweep = self.sweeps[cursor.varint()]
            kept = [cursor.varint() for _ in range(cursor.varint())]
            sweep.trials += [[sweep.trials[k][0] + 1, sweep.trials[k][1], None] for k in kept]
        elif code == 12:
            self.clock = cursor.varint()
        else:
            fail('corrupt')

    def below(self, run):
        """The numbers of a run and all below it, each before its children."""
        found = [run.id]
        for number in found:
            found += [r.id for r in self.runs.values() if r.parent == number]
        return found

    def depth(self, run):
        n = 0
        while run.parent:
            run, n = self.runs[run.parent], n + 1
        return n

    def checkpoint(self, whole):
        """The points and the size of the new segment."""
        body, footer, count, total = bytearray(b'XTSEG001'), bytearray(), 0, 0
        for number in sorted(self.runs):
            run = self.runs[number]
            for name in sorted(run.metrics, key=order_bytes):
                points = run.metrics[name]
                start = 0 if whole else run.stored.get(name, 0)
                if whole and name in run.damaged:
                    fail('corrupt')
                for at in range(start, len(points), 4096):
                    part = points[at:at + 4096]
                    chunk = chunk_body(part)
                    body += chunk
                    good = [(s, v) for s, v in part if v is not None]
                    footer += varint(number) + string(name) + varint(len(chunk)) + struct.pack('<I', zlib.crc32(chunk))
                    footer += varint(len(part)) + varint(len(part) - len(good)) + varint(part[0][0]) + varint(part[-1][0])
                    if good:
                        values = [v for _, v in good]
                        footer += varint(good[0][0]) + varint(good[-1][0])
                        for v in (values[0], values[-1], min(values), max(values)):
                            footer += zigzag(v)
                        footer += sum(values).to_bytes(16, 'little', signed=True)
                    count += 1
                    total += len(part)
        old = self.segments if whole else []
        kept = [] if whole else self.segments
        size = 0
        if count:
            footer = varint(count) + footer
            data = bytes(body) + footer + struct.pack('<II', len(footer), zlib.crc32(footer)) + b'XTSEGEND'
            size = len(data)
            write(self.segment(self.next_segment), data)
            kept = kept + [self.next_segment]
            self.next_segment += 1
        self.segments = kept
        self.epoch += 1
        for run in self.runs.values():
            run.stored = {name: len(points) for name, points in run.metrics.items()}
        body = self.catalog()
        write(self.file('catalog.tmp'), b'XTCAT001' + struct.pack('<III', self.epoch, len(body), zlib.crc32(body)) + body)
        os.replace(self.file('catalog.tmp'), self.file('catalog.bin'))
        write(self.file('log.bin'), b'XTLOG001' + struct.pack('<I', self.epoch))
        for n in old:
            os.remove(self.segment(n))
        return total, size

    def catalog(self):
        out = varint(self.next_run) + varint(self.next_segment) + varint(len(self.segments))
        out += b''.join(varint(n) for n in self.segments)
        for name in self.projects:
            out += b'\1' + string(name)
        for number in sorted(self.runs):
            run = self.runs[number]
            out += op_start(number, run.project, run.parent, run.created, run.name)
            out += op_params(number, run.params) + op_tags(number, run.tags)
            for name in sorted(run.artefacts, key=order_bytes):
                for digest, size in run.artefacts[name]:
                    out += op_artefact(number, name, digest, size)
            if run.ended is not None:
                out += op_end(number, run.state, run.ended)
        for i, sweep in enumerate(self.sweeps):
            out += op_sweep(sweep)
            for k, trial in enumerate(sweep.trials):
                if trial[2]:
                    out += b'\x0a' + varint(i) + varint(k) + varint(trial[2])
        return out + b'\x0c' + varint(self.clock)

    def object(self, digest):
        return self.file(f'objects/{digest[:2]}/{digest[2:]}')


def op_start(number, project, parent, time, name):
    return b'\2' + varint(number) + varint(project) + varint(parent) + varint(time) + string(name)


def op_value(value):
    kind, x = value
    if kind == 'n':
        return b'\1' + zigzag(x)
    return (b'\3' if x else b'\2') if kind == 'b' else b'\4' + string(x)


def op_params(number, params):
    if not params:
        return b''
    return b'\3' + varint(number) + varint(len(params)) + b''.join(
        string(name) + op_value(params[name]) for name in sorted(params, key=order_bytes))


def op_tags(number, tags):
    if not tags:
        return b''
    return b'\4' + varint(number) + varint(len(tags)) + b''.join(
        string(name) + string(tags[name]) for name in sorted(tags, key=order_bytes))


def op_points(number, name, points):
    return b'\5' + varint(number) + string(name) + chunk_body(points)


def op_end(number, state, time):
    return b'\6' + varint(number) + varint(STATES.index(state)) + varint(time)


def op_artefact(number, name, digest, size):
    return b'\7' + varint(number) + string(name) + bytes.fromhex(digest) + varint(size)


def op_sweep(sweep):
    out = b'\x09' + string(sweep.name) + varint(sweep.project) + varint(sweep.method)
    out += varint(sweep.rounds) + varint(sweep.keep) + varint(sweep.highest)
    out += string(sweep.metric) + string(sweep.stat) + varint(len(sweep.axes))
    out += b''.join(string(name) for name in sweep.axes) + varint(len(sweep.trials))
    return out + b''.join(varint(t[0]) + b''.join(op_value(v) for v in t[1]) for t in sweep.trials)


# Series.

def smoothed(units, how):
    """Reals from units."""
    if how is None:
        return [real(v) for v in units]
    kind, n = how
    out = []
    if kind == 'ema':
        a, z = 0.0, 1.0
        for v in units:
            a = a * n + (1.0 - n) * real(v)
            z = z * n
            out.append(a / (1.0 - z))
        return out
    for i in range(len(units)):
        window = units[max(0, i + 1 - n):i + 1]
        if kind == 'mean':
            out.append(real(sum(window)) / len(window))
        else:
            out.append(median([real(v) for v in sorted(window)]))
    return out


def thinned(xs, ys, limit):
    """The positions to keep."""
    n = len(xs)
    if n <= limit:
        return list(range(n))
    w = float(n - 2) / float(limit - 2)

    def edge(i):
        return min(math.floor(float(i) * w) + 1, n - 1)

    kept = [0]
    for i in range(limit - 2):
        a, b = edge(i + 1), max(edge(i + 2), edge(i + 1) + 1)
        cx = cy = 0.0
        for k in range(a, b):
            cx += xs[k]
            cy += ys[k]
        cx, cy = cx / float(b - a), cy / float(b - a)
        px, py = xs[kept[-1]], ys[kept[-1]]
        best, chosen = -1.0, edge(i)
        for k in range(edge(i), edge(i + 1)):
            size = abs((px - cx) * (ys[k] - py) - (px - xs[k]) * (cy - py))
            if size > best:
                best, chosen = size, k
        kept.append(chosen)
    return kept + [n - 1]


def good_points(run, name):
    if name in run.damaged:
        fail('corrupt')
    return [(s, v) for s, v in run.metrics.get(name, []) if v is not None]


# Charts.

COLOURS = '#4477aa #ee6677 #228833 #ccbb44 #66ccee #aa3377 #bbbbbb #222255 #225522 #663333'.split()


def escaped(text):
    return text.replace('&', '&amp;').replace('<', '&lt;').replace('>', '&gt;').replace('"', '&quot;')


def ticks(a, b):
    q = (b - a) / 5.0
    s = 1.0
    while s * 10.0 <= q:
        s = s * 10.0
    while s > q:
        s = s / 10.0
    d = next(x for x in (s, s * 2.0, s * 5.0, s * 10.0) if x >= q or x == s * 10.0)
    return [float(k) * d for k in range(math.ceil(a / d), math.floor(b / d) + 1)]


def chart(store, runs, metric, band=None, how=None, limit=None, log=False, size=(640, 400), title=None):
    """(svg, lines, points)."""
    lines = []
    if band is None:
        groups = [[run] for run in runs]
    else:
        groups = grouped(store, runs, [band])
    for group in groups:
        columns = []
        for run in group:
            points = good_points(run, metric)
            if points:
                columns.append(dict(zip([s for s, _ in points], smoothed([v for _, v in points], how))))
        steps = sorted(set().union(*columns)) if columns else []
        line = []
        for s in steps:
            found = [column[s] for column in columns if s in column]
            total = 0.0
            for x in found:
                total += x
            mean = found[0] if band is None else total / float(len(found))
            line.append([float(s), mean, min(found), max(found)])
        if log:
            line = [[p[0], *(r9(math.log10(v)) for v in p[1:])] for p in line if p[2] > 0]
        if not line:
            continue
        kept = thinned([p[0] for p in line], [p[1] for p in line], limit or 200)
        if band is None:
            label = f'{group[0].id} {group[0].name}'
        else:
            label = cell(evaluate(store, band, group[0]))
            label = 'missing' if label is None else label
        lines.append((label, [line[k] for k in kept]))
    if not lines:
        fail('empty')
    W, H = size
    L, R, T, B = 60.0, float(W - 160), 40.0, float(H - 40)
    everything = [p for _, line in lines for p in line]
    x0, x1 = min(p[0] for p in everything), max(p[0] for p in everything)
    y0, y1 = min(p[2] for p in everything), max(p[3] for p in everything)
    if x0 == x1:
        x1 = x1 + (1.0 if x0 < 2.0**53 else 1024.0)
    if y0 == y1:
        y0, y1 = y0 - 0.5, y1 + 0.5
    else:
        p = (y1 - y0) * 0.05
        y0, y1 = y0 - p, y1 + p

    def at(v):
        return real_text(v, 2)

    def px(x):
        return at(L + (x - x0) / (x1 - x0) * (R - L))

    def py(y):
        return at(B - (y - y0) / (y1 - y0) * (B - T))

    title = escaped(metric if title is None else title)
    out = [f'<svg xmlns="http://www.w3.org/2000/svg" width="{W}" height="{H}" viewBox="0 0 {W} {H}" font-family="sans-serif" font-size="11">',
           f'<rect width="{W}" height="{H}" fill="#ffffff"/>',
           f'<text x="60" y="24" font-size="15">{title}</text>']
    if log:
        marks = [(float(k), f'1e{k}') for k in range(math.ceil(y0), math.floor(y1) + 1)]
    else:
        marks = [(y, real_text(y)) for y in ticks(y0, y1)]
    for y, label in marks:
        out.append(f'<line x1="60" y1="{py(y)}" x2="{at(R)}" y2="{py(y)}" stroke="#dddddd"/>')
        out.append(f'<text x="54" y="{py(y)}" text-anchor="end" dominant-baseline="middle">{label}</text>')
    for x in ticks(x0, x1):
        out.append(f'<line x1="{px(x)}" y1="{at(B)}" x2="{px(x)}" y2="{at(B + 4)}" stroke="#888888"/>')
        out.append(f'<text x="{px(x)}" y="{at(B + 18)}" text-anchor="middle">{real_text(x)}</text>')
    out.append(f'<path d="M60,40V{at(B)}H{at(R)}" fill="none" stroke="#888888"/>')
    for i, (_, line) in enumerate(lines):
        colour = COLOURS[i % 10]
        if band is not None:
            edge = [f'{px(p[0])},{py(p[3])}' for p in line] + [f'{px(p[0])},{py(p[2])}' for p in reversed(line)]
            out.append(f'<polygon points="{" ".join(edge)}" fill="{colour}" fill-opacity="0.15"/>')
        path = ' '.join(f'{px(p[0])},{py(p[1])}' for p in line)
        out.append(f'<polyline points="{path}" fill="none" stroke="{colour}" stroke-width="1.5"/>')
    for i, (label, _) in enumerate(lines[:12]):
        y = 48 + 16 * i
        out.append(f'<line x1="{at(R + 12)}" y1="{y}" x2="{at(R + 28)}" y2="{y}" stroke="{COLOURS[i % 10]}" stroke-width="3"/>')
        out.append(f'<text x="{at(R + 34)}" y="{y}" dominant-baseline="middle">{escaped(label)}</text>')
    if len(lines) > 12:
        out.append(f'<text x="{at(R + 12)}" y="240">+{len(lines) - 12} more</text>')
    out.append('</svg>')
    return '\n'.join(out) + '\n', len(lines), sum(len(line) for _, line in lines)


# Importance.

def millionths(x):
    return float(round(x * 1e6))


def ranks(values):
    """Twice the rank minus n + 1."""
    n = len(values)
    order = sorted(values)
    first, last = {}, {}
    for i, v in enumerate(order):
        first.setdefault(v, i)
        last[v] = i
    return [first[v] + last[v] + 2 - (n + 1) for v in values]


def importance(store, runs, metric):
    found = []
    for run in runs:
        t = statistic(run, *metric[1:4])
        if t is not MISSING:
            found.append((run, millionths(t)))
    rows = []
    for name in names_of([run for run, _ in found], 'params'):
        some = [(run.params[name], t) for run, t in found if name in run.params]
        values = {v for v, _ in some}
        if len(some) < 2 or len(values) < 2:
            continue
        y = ranks([t for _, t in some])
        syy = sum(b * b for b in y)
        if all(v[0] == 'n' for v in values):
            x = ranks([v[1] for v, _ in some])
            sxy, sxx = sum(a * b for a, b in zip(x, y)), sum(a * a for a in x)
            score = 0.0 if syy == 0 else float(sxy) / math.sqrt(float(sxx) * float(syy))
            rows.append((abs(score), name, 'rank', some, values, score))
        else:
            total = 0.0
            for value in sorted(values, key=lambda v: ('ntb'.index(v[0]), v[1].encode() if v[0] == 't' else v[1])):
                part = [b for (v, _), b in zip(some, y) if v == value]
                total += float(sum(part) ** 2) / float(len(part))
            score = 0.0 if syy == 0 else math.sqrt(total / float(syy))
            rows.append((score, name, 'groups', some, values, None))
    rows.sort(key=lambda row: (-millionths(row[0]), row[1].encode()))
    return ['param', 'kind', 'runs', 'values', 'score', 'correlation'], [
        [name, kind, str(len(some)), str(len(values)), real_text(score), cell(correlation)]
        for score, name, kind, some, values, correlation in rows]


def names_of(runs, what):
    return sorted({name for run in runs for name in getattr(run, what)}, key=order_bytes)


# Export and import.

def export_table(runs, shown):
    params, tags, metrics = (names_of(runs, what) for what in ('params', 'tags', 'metrics'))
    names = ['id', 'name', 'state', 'parent', 'created', 'ended', *(f'param.{x}' for x in params),
             *(f'tag.{x}' for x in tags), *(f'metric.{x}' for x in metrics)]
    rows = []
    for run in runs[:shown]:
        row = [str(run.id), run.name, run.state, str(run.parent) if run.parent else None, str(run.created),
               None if run.ended is None else str(run.ended)]
        row += [param_text(run.params[x], False) if x in run.params else None for x in params]
        row += [run.tags.get(x) for x in tags]
        for x in metrics:
            values = [v for _, v in run.metrics.get(x, []) if v is not None]
            row.append(number_text(values[-1]) if values else None)
        rows.append(row)
    return names, rows


def json_text(text):
    out = []
    for c in text:
        if c in '"\\':
            out.append('\\' + c)
        elif c in '\n\r\t':
            out.append({'\n': '\\n', '\r': '\\r', '\t': '\\t'}[c])
        else:
            out.append(f'\\u{ord(c):04x}' if ord(c) < 32 else c)
    return '"' + ''.join(out) + '"'


def export_json(project, runs):
    places = {run.id: i for i, run in enumerate(runs)}
    parts = []
    for run in runs:
        if run.damaged:
            fail('corrupt')
        params = ','.join(f'{json_text(k)}:{json_text(v[1]) if v[0] == "t" else param_text(v)}'
                          for k, v in sorted(run.params.items(), key=lambda p: p[0].encode()))
        tags = ','.join(f'{json_text(k)}:{json_text(v)}' for k, v in sorted(run.tags.items(), key=lambda p: p[0].encode()))
        metrics = ','.join(
            json_text(name) + ':[' + ','.join(f'[{s},{"null" if v is None else number_text(v)}]' for s, v in run.metrics[name]) + ']'
            for name in names_of([run], 'metrics'))
        parent = places.get(run.parent, 'null')
        ended = 'null' if run.ended is None else run.ended
        parts.append(f'{{"name":{json_text(run.name)},"state":"{run.state}","parent":{parent},"created":{run.created},'
                     f'"ended":{ended},"params":{{{params}}},"tags":{{{tags}}},"metrics":{{{metrics}}}}}')
    return f'{{"project":{json_text(project)},"runs":[\n' + ',\n'.join(parts) + ('\n' if parts else '') + ']}\n'


class Json:
    """Objects as dicts, arrays as lists, numbers as ('number', text)."""

    def __init__(self, text):
        self.text, self.at = text, 0
        self.space()
        self.value = self.read(0)
        if self.at != len(text):
            fail('syntax')

    def space(self):
        while self.at < len(self.text) and self.text[self.at] in ' \t\r\n':
            self.at += 1

    def accept(self, c):
        if self.text[self.at:self.at + len(c)] == c:
            self.at += len(c)
            self.space()
            return True
        return False

    def expect(self, c):
        if not self.accept(c):
            fail('syntax')

    def read(self, depth):
        if self.text[self.at:self.at + 1] in ('{', '[') and depth == 64:
            fail('syntax')
        if self.accept('{'):
            found = {}
            if self.accept('}'):
                return found
            while True:
                key = self.string()
                if key in found:
                    fail('syntax')
                self.expect(':')
                found[key] = self.read(depth + 1)
                if not self.accept(','):
                    self.expect('}')
                    return found
        if self.accept('['):
            found = []
            if self.accept(']'):
                return found
            while True:
                found.append(self.read(depth + 1))
                if not self.accept(','):
                    self.expect(']')
                    return found
        if self.text[self.at:self.at + 1] == '"':
            return self.string()
        for word, value in (('true', True), ('false', False), ('null', None)):
            if self.accept(word):
                return value
        match = re.compile(r'-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?').match(self.text, self.at)
        if not match:
            fail('syntax')
        self.at = match.end()
        self.space()
        return 'number', match.group()

    def string(self):
        match = re.compile(r'"((?:[^"\\\x00-\x1f]|\\(?:["\\/bfnrt]|u[0-9a-fA-F]{4}))*)"').match(self.text, self.at)
        if not match:
            fail('syntax')
        self.at = match.end()
        self.space()

        def letter(m):
            if m.group()[1] != 'u':
                return dict(zip('"\\/bfnrt', '"\\/\b\f\n\r\t'))[m.group()[1]]
            codes = [int(x, 16) for x in m.group()[2:].split('\\u')]
            if len(codes) == 2:
                return chr(0x10000 + (codes[0] - 0xD800) * 1024 + codes[1] - 0xDC00)
            return fail('syntax') if 0xD800 <= codes[0] < 0xE000 else chr(codes[0])
        pair = r'\\u[dD][89abAB][0-9a-fA-F]{2}\\u[dD][c-fC-F][0-9a-fA-F]{2}'
        return re.sub(pair + r'|\\u[0-9a-fA-F]{4}|\\.', letter, match.group(1))


def number_units(text):
    negative = text.startswith('-')
    match = NUMBER.fullmatch(text.lstrip('-').encode())
    units = units_of(match)[1]
    if units is None:
        fail('range')
    return -units if negative else units


def is_name(text):
    return len(text.encode()) <= 100 and NAME.fullmatch(text.encode()) is not None


def import_json(data, clock):
    """Runs as (name, state, parent, created, ended, params, tags, metrics)."""
    try:
        value = Json(data.decode()).value
    except UnicodeDecodeError:
        fail('syntax')
    if not isinstance(value, dict) or not isinstance(value.get('runs'), list):
        fail('type')
    found = []

    def whole(x):
        if not isinstance(x, tuple) or not re.fullmatch(r'\d+', x[1]):
            fail('type')
        return int(x[1]) if int(x[1]) <= LIMIT else fail('range')

    def named(item, key, read):
        part = item.get(key, {})
        if not isinstance(part, dict):
            fail('type')
        out = {}
        for name, x in part.items():
            if not is_name(name):
                fail('type')
            out[name] = read(x)
        return out

    def param(x):
        if isinstance(x, bool):
            return 'b', x
        if isinstance(x, str):
            return 't', x
        return ('n', number_units(x[1])) if isinstance(x, tuple) else fail('type')

    def tag(x):
        return x if isinstance(x, str) else fail('type')

    def series(x):
        if not isinstance(x, list):
            fail('type')
        points = []
        for p in x:
            if not isinstance(p, list) or len(p) != 2:
                fail('type')
            step = whole(p[0])
            if p[1] is not None and not isinstance(p[1], tuple):
                fail('type')
            value = None if p[1] is None else number_units(p[1][1])
            if points and points[-1][0] >= step:
                fail('order')
            points.append((step, value))
        return points

    for item in value['runs']:
        if not isinstance(item, dict) or not isinstance(item.get('name'), str):
            fail('type')
        if len(item['name'].encode()) > 200:
            fail('range')
        state = item.get('state', 'finished')
        if state not in STATES or not isinstance(state, str):
            fail('type')
        parent = item.get('parent')
        if parent is not None:
            parent = whole(parent)
            if parent >= len(found):
                fail('type')
            if state == 'running' and found[parent][1] != 'running':
                fail('state')
        created = whole(item['created']) if 'created' in item else clock
        ended = item.get('ended')
        if state == 'running':
            if ended is not None:
                fail('type')
        else:
            ended = created if ended is None else whole(ended)
            if ended < created:
                fail('order')
        found.append((item['name'], state, parent, created, ended, named(item, 'params', param),
                      named(item, 'tags', tag), {k: v for k, v in named(item, 'metrics', series).items() if v}))
    return found


def csv_records(text):
    """Lists of (text, quoted)."""
    at, size = 0, len(text)
    while at < size:
        if text[at] == '\n':
            at += 1
            continue
        if text.startswith('\r\n', at):
            at += 2
            continue
        record = []
        while True:
            if text[at:at + 1] == '"':
                at += 1
                out = []
                while True:
                    end = text.find('"', at)
                    if end < 0:
                        fail('syntax')
                    out.append(text[at:end])
                    at = end + 1
                    if text[at:at + 1] != '"':
                        break
                    out.append('"')
                    at += 1
                record.append((''.join(out), True))
            else:
                start = at
                while at < size and text[at] not in ',\n' and not text.startswith('\r\n', at):
                    at += 1
                record.append((text[start:at], False))
            if text[at:at + 1] == ',':
                at += 1
                continue
            if at < size and not text.startswith(('\n', '\r\n'), at):
                fail('syntax')
            at += 2 if text.startswith('\r\n', at) else 1
            break
        yield record


def import_csv(data, clock):
    try:
        records = list(csv_records(data.decode()))
    except UnicodeDecodeError:
        fail('syntax')
    if not records or any(len(r) != len(records[0]) for r in records):
        fail('syntax')
    names = [x for x, _ in records[0]]
    if len(set(names)) < len(names):
        fail('duplicate')
    if 'name' not in names:
        fail('type')
    kinds = []
    for name in names:
        kind, point, rest = name.partition('.')
        if point and kind in ('param', 'tag', 'metric'):
            if not is_name(rest):
                fail('type')
            kinds.append((kind, rest))
        else:
            kinds.append(None)
    found = []
    for record in records[1:]:
        cells = [None if x == ('', False) else x for x in record]
        name = cells[names.index('name')]
        if name is None:
            fail('type')
        if len(name[0].encode()) > 200:
            fail('range')
        state = cells[names.index('state')] if 'state' in names else None
        state = 'finished' if state is None else state[0]
        if state not in STATES[1:]:
            fail('type')
        params, tags, metrics = {}, {}, {}
        for kind, x in zip(kinds, cells):
            if kind is None or x is None:
                continue
            text, is_quoted = x
            is_number = NUMBER.fullmatch(text[1:].encode() if text[:1] == '-' else text.encode())
            if kind[0] == 'param':
                if is_quoted:
                    params[kind[1]] = 't', text
                elif text in ('true', 'false'):
                    params[kind[1]] = 'b', text == 'true'
                else:
                    params[kind[1]] = ('n', number_units(text)) if is_number else ('t', text)
            elif kind[0] == 'tag':
                tags[kind[1]] = text
            elif text == 'nan':
                metrics[kind[1]] = [(0, None)]
            else:
                metrics[kind[1]] = [(0, number_units(text))] if is_number else fail('type')
        found.append((name[0], state, None, clock, clock, params, tags, metrics))
    return found


# Statements.

class Session:
    def __init__(self, directory):
        self.directory = directory
        self.store = Store(directory)

    def script(self, data):
        out = []
        for tokens in statements(data):
            try:
                if isinstance(tokens, Fault):
                    raise tokens
                out.append(self.statement(Reader(tokens)))
            except Fault as fault:
                out.append(f'error: {fault}\n')
        return ''.join(out)

    def statement(self, r):
        word = r.take('name')
        method = getattr(self, 'do_' + word, None)
        if method is None:
            fail('syntax')
        # Each method reads its statement, and gives the rest of the work.
        work = method(r)
        r.take('end')
        if word in ('reopen', 'tear', 'damage'):
            return work()
        if self.store is None:
            fail('closed')
        return work()

    # What statements name.

    def project(self, name):
        return self.store.projects.index(name) if name in self.store.projects else fail('no such project')

    def run(self, number):
        return self.store.runs[number] if number in self.store.runs else fail('no such run')

    def sweep(self, name):
        for i, sweep in enumerate(self.store.sweeps):
            if sweep.name == name:
                return i
        fail('no such sweep')

    def path(self, name):
        return f'{self.directory}/{name}'

    def project_runs(self, project, where):
        return [run for number, run in sorted(self.store.runs.items()) if run.project == project
                and (where is None or evaluate(self.store, where, run) is True)]

    def later(self, time):
        if time is None:
            return self.store.clock + 1
        return time if time >= self.store.clock else fail('order')

    # Changes.

    def do_project(self, r):
        name = r.take('name')

        def work():
            if name in self.store.projects:
                fail('duplicate')
            self.store.commit(b'\1' + string(name))
            return 'ok\n'
        return work

    def do_start(self, r):
        name, title = r.take('name'), r.take('text')
        parent = r.whole() if r.word('in') else None
        time = r.time()

        def work():
            project = self.project(name)
            above = None if parent is None else self.run(parent)
            if len(title.encode()) > 200:
                fail('range')
            if above and above.project != project:
                fail('conflict')
            if above and above.state != 'running':
                fail('state')
            number = self.store.next_run
            self.store.commit(op_start(number, project, parent or 0, self.later(time), title))
            return f'run={number}\n'
        return work

    def do_set(self, r):
        number = r.whole()
        is_param = r.word('param')
        if not is_param:
            r.expect('tag')

        def pair():
            name = r.take('name')
            r.take('=')
            return name, r.literal() if is_param else r.take('text')
        pairs = r.many(pair)

        def work():
            run = self.run(number)
            if run.state != 'running':
                fail('state')
            if len(dict(pairs)) < len(pairs):
                fail('duplicate')
            if not is_param:
                self.store.commit(op_tags(number, dict(pairs)))
                return 'ok\n'
            if any(run.params.get(name, value) != value for name, value in pairs):
                fail('conflict')
            self.store.commit(op_params(number, {k: v for k, v in pairs if k not in run.params}))
            return 'ok\n'
        return work

    def do_log(self, r):
        number = r.whole()
        r.expect('step')
        step = r.whole()

        def pair():
            name = r.take('name')
            r.take('=')
            return name, None if r.word('nan') else r.units()
        pairs = r.many(pair)

        def work():
            run = self.run(number)
            if run.state != 'running':
                fail('state')
            if len(dict(pairs)) < len(pairs):
                fail('duplicate')
            if any(name in run.metrics and run.metrics[name][-1][0] >= step for name, _ in pairs):
                fail('order')
            self.store.commit(b''.join(op_points(number, name, [(step, v)])
                                       for name, v in sorted(pairs, key=lambda p: p[0].encode())))
            return 'ok\n'
        return work

    def do_finish(self, r):
        number = r.whole()
        state = 'failed' if r.word('failed') else 'killed' if r.word('killed') else 'finished'
        time = r.time()

        def work():
            run = self.run(number)
            if run.state != 'running' or any(x.parent == number and x.state == 'running'
                                             for x in self.store.runs.values()):
                fail('state')
            self.store.commit(op_end(number, state, self.later(time)))
            return 'ok\n'
        return work

    def do_delete(self, r):
        number = r.whole()

        def work():
            below = self.store.below(self.run(number))
            if any(self.store.runs[x].state == 'running' for x in below):
                fail('state')
            self.store.commit(b'\x08' + varint(number))
            return f'runs={len(below)}\n'
        return work

    def do_artefact(self, r):
        number, name = r.whole(), r.take('text')
        from_file = r.word('from')
        if not from_file:
            r.expect('text')
        text = r.take('text')

        def work():
            run = self.run(number)
            if not 1 <= len(name.encode()) <= 200:
                fail('range')
            data = read(self.path(text)) if from_file else text.encode()
            digest = hashlib.sha256(data).hexdigest()
            versions = run.artefacts.get(name, [])
            if not versions or versions[-1][0] != digest:
                path = self.store.object(digest)
                if not os.path.exists(path):
                    os.makedirs(os.path.dirname(path), exist_ok=True)
                    write(path, data)
                self.store.commit(op_artefact(number, name, digest, len(data)))
            return f'version={len(run.artefacts[name])} size={len(data)} hash={digest[:12]}\n'
        return work

    def do_fetch(self, r):
        number, name = r.whole(), r.take('text')
        version = r.whole(1) if r.word('version') else None
        r.expect('to')
        target = r.take('text')

        def work():
            versions = self.run(number).artefacts.get(name, [])
            if not versions or version is not None and version > len(versions):
                fail('no such artefact')
            digest = versions[-1 if version is None else version - 1][0]
            data = read(self.store.object(digest))
            if hashlib.sha256(data).hexdigest() != digest:
                fail('corrupt')
            write(self.path(target), data)
            return f'size={len(data)}\n'
        return work

    def do_artefacts(self, r):
        number = r.whole()

        def work():
            run = self.run(number)
            return table(['name', 'version', 'size', 'hash'],
                         [[name, str(i + 1), str(size), digest] for name in names_of([run], 'artefacts')
                          for i, (digest, size) in enumerate(run.artefacts[name])])
        return work

    def do_show(self, r):
        number = r.whole()

        def work():
            run = self.run(number)
            out = [f'run {number}', f'project {self.store.projects[run.project]}', f'name {quoted(run.name)}',
                   f'state {run.state}']
            if run.parent:
                out.append(f'parent {run.parent}')
            out.append(f'created {run.created}')
            if run.ended is not None:
                out.append(f'ended {run.ended}')
            out += [f'param {k} {param_text(run.params[k])}' for k in names_of([run], 'params')]
            out += [f'tag {k} {quoted(run.tags[k])}' for k in names_of([run], 'tags')]
            for k in names_of([run], 'metrics'):
                points = run.metrics[k]
                out.append(f'metric {k} points={len(points)} nans={sum(v is None for _, v in points)} last={points[-1][0]}')
            out += [f'artefact {quoted(k)} versions={len(run.artefacts[k])}' for k in names_of([run], 'artefacts')]
            return '\n'.join(out) + '\n'
        return work

    def do_tree(self, r):
        name = r.take('name')

        def work():
            runs = self.project_runs(self.project(name), None)
            out = []

            def walk(parent, depth):
                for run in runs:
                    if run.parent == parent:
                        out.append('  ' * depth + f'{run.id} {quoted(run.name)} {run.state}\n')
                        walk(run.id, depth + 1)
            walk(0, 0)
            return ''.join(out)
        return work

    def do_status(self, r):
        def work():
            s = self.store
            points = sum(len(p) for run in s.runs.values() for p in run.metrics.values())
            stored = sum(os.path.getsize(s.segment(n)) for n in s.segments)
            return (f'projects={len(s.projects)} runs={len(s.runs)} sweeps={len(s.sweeps)} points={points} '
                    f'segments={len(s.segments)} stored={stored} logged={os.path.getsize(s.file("log.bin"))}\n')
        return work

    # Queries.

    def do_runs(self, r):
        name = r.take('name')
        where = r.where()
        keys = r.many(r.item) if r.word('group') else []
        select = r.many(r.item) if r.word('select') else None
        order = r.many(r.sorting) if r.word('order') else []
        limit, offset = None, 0
        if r.word('limit'):
            limit = r.whole()
            if r.word('offset'):
                offset = r.whole()

        def work():
            project = self.project(name)
            if where:
                check(where, False)
            for e, _ in keys:
                check(e, False)
            for e, _ in select or []:
                check(e, True)
            items = select
            single = any(has_aggregate(e) for e, _ in [*(select or []), *order])
            if items is None:
                counted = (('call', 'count', []), 'count')
                items = [*keys, counted] if keys else [counted] if single else [
                    (('plain', x), None) for x in ('id', 'name', 'state')]
            names = [item_name(item, i) for i, item in enumerate(items)]
            sorts = []
            for e, desc in order:
                if e[0] == 'plain' and e[1] in names:
                    sorts.append((names.index(e[1]), desc))
                else:
                    check(e, True)
                    sorts.append((e, desc))
            if len(set(names)) < len(names):
                fail('duplicate')
            runs = self.project_runs(project, where)
            if keys:
                groups = grouped(self.store, runs, [e for e, _ in keys])
            else:
                groups = [runs] if single else [[run] for run in runs]
            rows = []
            for group in groups:
                run = group[0] if group else None
                wanted = [items[e][0] if isinstance(e, int) else e for e, _ in sorts]
                rows.append((group, [evaluate(self.store, e, run, group) for e in wanted]))
            for i in reversed(range(len(sorts))):
                some = [row for row in rows if row[1][i] is not MISSING]
                rest = [row for row in rows if row[1][i] is MISSING]
                some.sort(key=lambda row: key_of(row[1][i]), reverse=sorts[i][1])
                rows = some + rest
            rows = rows[offset:] if limit is None else rows[offset:offset + limit]
            return table(names, [[cell(evaluate(self.store, e, group[0] if group else None, group)) for e, _ in items]
                                 for group, _ in rows])
        return work

    def do_count(self, r):
        name, where = r.take('name'), r.where()

        def work():
            project = self.project(name)
            if where:
                check(where, False)
            return f'runs={len(self.project_runs(project, where))}\n'
        return work

    def do_compare(self, r):
        numbers = r.many(r.whole)
        metrics = r.many(lambda: r.take('name')) if r.word('metrics') else None

        def work():
            runs = [self.run(n) for n in numbers]
            all_metrics = names_of(runs, 'metrics')
            for name in metrics or []:
                if name not in all_metrics:
                    fail('no such metric')
            if len(set(numbers)) < len(numbers) or len(set(metrics or [])) < len(metrics or []):
                fail('duplicate')
            rows = [('name', [('t', run.name) for run in runs]), ('state', [('t', run.state) for run in runs]),
                    ('duration', [None if run.ended is None else ('w', run.ended - run.created) for run in runs])]
            rows += [(f'param.{x}', [run.params.get(x) for run in runs]) for x in names_of(runs, 'params')]
            rows += [(f'tag.{x}', [('t', run.tags[x]) if x in run.tags else None for run in runs])
                     for x in names_of(runs, 'tags')]
            out = [[name] + [None if v is None else str(v[1]) if v[0] == 'w' else param_text(v, False) for v in row]
                   for name, row in rows if any(v != row[0] for v in row)]
            for x in all_metrics if metrics is None else metrics:
                for stat, end in (('last', ''), ('min', '.min'), ('max', '.max')):
                    out.append([f'metric.{x}{end}'] + [cell(statistic(run, x, stat, 0)) for run in runs])
            return table(['field'] + [f'run {n}' for n in numbers], out)
        return work

    def do_importance(self, r):
        name = r.take('name')
        r.expect('of')
        metric, where = r.metric(), r.where()

        def work():
            project = self.project(name)
            if where:
                check(where, False)
            return table(*importance(self.store, self.project_runs(project, where), metric))
        return work

    def do_series(self, r):
        number, name, how, limit = r.whole(), r.take('name'), r.smooth(), r.points()

        def work():
            run = self.run(number)
            if name not in run.metrics:
                fail('no such metric')
            points = good_points(run, name)
            xs, ys = [float(s) for s, _ in points], smoothed([v for _, v in points], how)
            kept = thinned(xs, ys, limit) if limit else range(len(xs))
            return table(['step', 'value'], [[str(points[k][0]), real_text(ys[k])] for k in kept])
        return work

    def do_chart(self, r):
        name = r.take('name')
        r.expect('metric')
        metric = r.take('name')
        r.expect('to')
        target, where = r.take('text'), r.where()
        band = r.expr() if r.word('band') else None
        how, limit, log = r.smooth(), r.points(), r.word('log')
        size = (r.whole(300, 10000), r.whole(300, 10000)) if r.word('size') else (640, 400)
        title = r.take('text') if r.word('title') else None

        def work():
            project = self.project(name)
            if not any(run.project == project and metric in run.metrics for run in self.store.runs.values()):
                fail('no such metric')
            for e in (where, band):
                if e:
                    check(e, False)
            runs = self.project_runs(project, where)
            svg, lines, points = chart(self.store, runs, metric, band, how, limit, log, size, title)
            write(self.path(target), svg.encode())
            return f'lines={lines} points={points} bytes={len(svg.encode())}\n'
        return work

    def do_report(self, r):
        name = r.take('name')
        r.expect('to')
        target = r.take('text')
        title = r.take('text') if r.word('title') else name
        metric = r.metric() if r.word('by') else None

        def work():
            runs = self.project_runs(self.project(name), None)

            def html(names, rows):
                out = ['<table>', '<tr>' + ''.join(f'<th>{escaped(x)}</th>' for x in names) + '</tr>']
                out += ['<tr>' + ''.join(f'<td>{escaped(x or "")}</td>' for x in row) + '</tr>' for row in rows]
                return '\n'.join(out) + '\n</table>\n'
            counts = ', '.join(f'{sum(run.state == state for run in runs)} {state}' for state in STATES)
            out = ('<!DOCTYPE html>\n<html lang="en">\n<head>\n<meta charset="utf-8">\n'
                   f'<title>{escaped(title)}</title>\n'
                   '<style>body{font-family:sans-serif;margin:2em}table{border-collapse:collapse}'
                   'td,th{border:1px solid #ccc;padding:2px 6px;text-align:left}</style>\n</head>\n<body>\n'
                   f'<h1>{escaped(title)}</h1>\n<p>{len(runs)} runs: {counts}</p>\n<h2>Runs</h2>\n')
            out += html(*export_table(runs, 100))
            if metric:
                out += f'<h2>What matters for {metric_name(metric)}</h2>\n' + html(*importance(self.store, runs, metric))
            for x in names_of(runs, 'metrics'):
                try:
                    svg = chart(self.store, runs[:20], x)[0]
                except Fault as fault:
                    if str(fault) != 'empty':
                        raise
                    continue
                out += f'<h2>{x}</h2>\n{svg}'
            out += '</body>\n</html>\n'
            write(self.path(target), out.encode())
            return f'bytes={len(out.encode())}\n'
        return work

    def do_export(self, r):
        name = r.take('name')
        r.expect('to')
        target, where = r.take('text'), r.where()

        def work():
            project = self.project(name)
            if where:
                check(where, False)
            if not target.endswith(('.csv', '.json')):
                fail('type')
            runs = self.project_runs(project, where)
            text = table(*export_table(runs, None)) if target.endswith('.csv') else export_json(name, runs)
            write(self.path(target), text.encode())
            return f'runs={len(runs)} bytes={len(text.encode())}\n'
        return work

    def do_import(self, r):
        source = r.take('text')
        r.expect('into')
        name = r.take('name')

        def work():
            project = self.project(name)
            if not source.endswith(('.csv', '.json')):
                fail('type')
            data = read(self.path(source))
            found = (import_csv if source.endswith('.csv') else import_json)(data, self.store.clock)
            first, out, points = self.store.next_run, b'', 0
            for i, (title, state, parent, created, ended, params, tags, metrics) in enumerate(found):
                number = first + i
                out += op_start(number, project, 0 if parent is None else first + parent, created, title)
                out += op_params(number, params) + op_tags(number, tags)
                for metric in sorted(metrics, key=order_bytes):
                    for at in range(0, len(metrics[metric]), 4096):
                        out += op_points(number, metric, metrics[metric][at:at + 4096])
                    points += len(metrics[metric])
                if state != 'running':
                    out += op_end(number, state, ended)
            self.store.commit(out)
            return f'runs={len(found)} points={points}\n'
        return work

    # Sweeps.

    def do_sweep(self, r):
        s = Sweep()
        s.name = r.take('name')
        r.expect('on')
        project = r.take('name')
        s.rounds = s.keep = s.highest = 0
        s.metric = s.stat = ''
        count = seed = 0
        if r.word('grid'):
            s.method = 1
        else:
            s.method = 2 if r.word('random') else 3
            if s.method == 3:
                r.expect('halving')
            count = r.whole(1, 100000)
            r.expect('seed')
            seed = r.whole(1, 2147483646)
            if s.method == 3:
                r.expect('rounds')
                s.rounds = r.whole(1, 20)
                r.expect('keep')
                s.keep = r.whole(2, 100)
                r.expect('by')
                metric = r.metric()
                s.metric, s.stat = metric[1], metric[4] or 'last'
                s.highest = int(r.word('highest'))
        r.expect('over')

        def axis():
            name = r.take('name')
            if r.word('in'):
                return name, 'in', r.literals()
            r.expect('from')
            low = r.units()
            r.expect('to')
            high = r.units()
            return name, 'log' if r.word('log') else 'whole' if r.word('whole') else 'plain', low, high
        axes = r.many(axis)

        def work():
            s.project = self.project(project)
            if any(x.name == s.name for x in self.store.sweeps):
                fail('duplicate')
            s.axes = [a[0] for a in axes]
            if len(set(s.axes)) < len(axes) or 'budget' in s.axes:
                fail('duplicate')
            for a in axes:
                if a[1] == 'in':
                    continue
                if s.method == 1:
                    fail('type')
                if a[2] >= a[3] or a[1] == 'log' and a[2] <= 0:
                    fail('range')
                if a[1] == 'whole' and (a[2] % UNIT or a[3] % UNIT):
                    fail('type')
            if s.method == 1:
                size = 1
                for a in axes:
                    size *= len(a[2])
                if size > 100000:
                    fail('range')
                rows = [[]]
                for a in axes:
                    rows = [row + [x] for row in rows for x in a[2]]
            else:
                g = seed
                rows = []
                for _ in range(count):
                    row = []
                    for a in axes:
                        g = g * 48271 % 2147483647
                        row.append(self.draw(a, g))
                    rows.append(row)
            s.trials = [[0, row, None] for row in rows]
            self.store.commit(op_sweep(s))
            return f'trials={len(rows)}\n'
        return work

    def draw(self, axis, g):
        if axis[1] == 'in':
            return axis[2][g % len(axis[2])]
        low, high = axis[2:]
        if axis[1] == 'whole':
            low, high = low // UNIT, high // UNIT
            return 'n', (low + g % (high - low + 1)) * UNIT
        u = float(g) / 2147483647.0
        a, b = real(low), real(high)
        if axis[1] == 'log':
            v = math.exp(math.log(a) + u * (math.log(b) - math.log(a)))
        else:
            v = a + u * (b - a)
        units = round(v * 1e9)
        if axis[1] == 'log':
            scale = 10**max(len(str(units)) - 9, 0)
            units = (units + scale // 2) // scale * scale
        return 'n', min(max(units, low), high)

    def do_trial(self, r):
        name, time = r.take('name'), r.time()

        def work():
            i = self.sweep(name)
            s = self.store.sweeps[i]
            k = next((k for k, t in enumerate(s.trials) if t[2] is None), None)
            if k is None:
                fail('done')
            number = self.store.next_run
            params = dict(zip(s.axes, s.trials[k][1]))
            if s.method == 3:
                params['budget'] = 'n', min(s.keep ** s.trials[k][0], UNIT) * UNIT
            self.store.commit(op_start(number, s.project, 0, self.later(time), f'{name}-{k + 1}')
                              + op_params(number, params) + op_tags(number, {'sweep': name})
                              + b'\x0a' + varint(i) + varint(k) + varint(number))
            text = ''.join(f' {x}={param_text(params[x])}' for x in sorted(params, key=order_bytes))
            return f'run={number} trial={k + 1}{text}\n'
        return work

    def do_advance(self, r):
        name = r.take('name')

        def work():
            i = self.sweep(name)
            s = self.store.sweeps[i]
            if s.method != 3:
                fail('type')
            rung = s.trials[-1][0]
            if rung == s.rounds - 1:
                fail('done')
            some = [k for k, t in enumerate(s.trials) if t[0] == rung]
            runs = [self.store.runs.get(s.trials[k][2]) for k in some]
            if any(s.trials[k][2] is None or run and run.state == 'running' for k, run in zip(some, runs)):
                fail('state')
            stat, argument = s.stat, 0
            match = re.fullmatch(r'(at|tail)\((\d+)\)|(p)(\d+)', stat)
            if match:
                stat, argument = match.group(1) or match.group(3), int(match.group(2) or match.group(4))
            keys = []
            for k, run in zip(some, runs):
                x = statistic(run, s.metric, stat, argument) if run else MISSING
                keys.append((x is MISSING, 0 if x is MISSING else millionths(x) * (-1 if s.highest else 1), k))
            kept = [k for _, _, k in sorted(keys)][:max(len(some) // s.keep, 1)]
            self.store.commit(b'\x0b' + varint(i) + varint(len(kept)) + b''.join(varint(k) for k in kept))
            return f'rung={rung + 1} kept={len(kept)} best={kept[0] + 1}\n'
        return work

    def do_trials(self, r):
        name = r.take('name')

        def work():
            s = self.store.sweeps[self.sweep(name)]
            rows = []
            for k, (rung, values, number) in enumerate(s.trials):
                run = self.store.runs.get(number)
                state = 'waiting' if number is None else run.state if run else 'deleted'
                rows.append([str(k + 1), str(rung), None if number is None else str(number), state,
                             *(param_text(v, False) for v in values)])
            return table(['trial', 'rung', 'run', 'state', *s.axes], rows)
        return work

    # Upkeep.

    def do_checkpoint(self, r):
        def work():
            points, size = self.store.checkpoint(False)
            return f'epoch={self.store.epoch} points={points} bytes={size}\n'
        return work

    def do_compact(self, r):
        def work():
            points, size = self.store.checkpoint(True)
            return f'epoch={self.store.epoch} points={points} bytes={size}\n'
        return work

    def do_gc(self, r):
        def work():
            s = self.store
            used = {s.object(d) for run in s.runs.values() for v in run.artefacts.values() for d, _ in v}
            objects = segments = size = 0
            for top, _, names in os.walk(s.file('objects')):
                for name in names:
                    path = f'{top}/{name}'
                    if path not in used:
                        objects, size = objects + 1, size + os.path.getsize(path)
                        os.remove(path)
            for name in os.listdir(s.directory):
                path = s.file(name)
                if re.fullmatch(r'segment-\d{6,}\.col', name) and path not in map(s.segment, s.segments):
                    segments, size = segments + 1, size + os.path.getsize(path)
                    os.remove(path)
            return f'objects={objects} segments={segments} bytes={size}\n'
        return work

    def do_reopen(self, r):
        def work():
            self.store = None
            self.store = Store(self.directory)
            return f'records={self.store.records} dropped={self.store.dropped}\n'
        return work

    def do_tear(self, r):
        n = r.whole()

        def work():
            path = self.path('store/log.bin')
            try:
                os.truncate(path, max(os.path.getsize(path) - n, 0))
            except OSError:
                fail('io')
            return 'ok\n'
        return work

    def do_damage(self, r):
        name, at = r.take('text'), r.whole()

        def work():
            data = bytearray(read(self.path(name)))
            if at >= len(data):
                fail('io')
            data[at] ^= 255
            write(self.path(name), data)
            return 'ok\n'
        return work


# The benchmark.

def benchmark(n, directory):
    shutil.rmtree(f'{directory}/store', ignore_errors=True)
    session = Session(directory)
    out = []
    g = 2718

    def rng():
        nonlocal g
        g = g * 48271 % 2147483647
        return g

    def run(text):
        out.append(session.script(text.encode()))
        return out[-1]

    def number(text):
        return int(re.search(r'run=(\d+)', text).group(1))

    run('project vision; project language;')
    run(f'sweep tune on vision random {n} seed 4242 over lr from 1e-5 to 1e-1 log, layers from 2 to 12 whole, '
        'dropout from 0 to 0.5, optimizer in ("adam", "sgd", "lion"), warmup in (true, false);')
    trials = []
    for i in range(n):
        r = rng()
        start = 1700000000 + 100 * i
        me = number(run(f'trial tune at {start};'))
        trials.append(me)
        team = ['red', 'blue', 'green', 'gold'][r % 4]
        run(f'set {me} tag team = "{team}", host = "node {r // 4 % 16}";')
        if i % 10 == 9:
            child = number(run(f'start vision "eval {i}" in {me};'))
            split = 'test' if r % 3 == 0 else 'dev'
            run(f'set {child} param split = "{split}"; log {child} step 0 accuracy = 0.{r // 64 % 900 + 100}; finish {child};')
        params = session.store.runs[me].params
        rate, layers, dropout = params['lr'][1], params['layers'][1] // UNIT, params['dropout'][1]
        steps = 400 + r // 64 % 1200
        speed = 1 + rate // 1000000 + 2 * layers
        floor = 800 + 40 * (12 - layers) + dropout // 1000000
        batch, failed = {}, False
        for k in range(steps):
            s = rng()
            base = 20000 * 200 // (200 + k * speed)
            loss = (floor + base + s % 201) * 100000
            if rate > 30000000 and k > steps - 20:
                loss, failed = None, True
            batch.setdefault('loss', []).append((k, loss))
            batch.setdefault('accuracy', []).append((k, (9900 - (floor + base) * 9000 // 26000 - s // 201 % 91) * 100000))
            batch.setdefault('grad_norm', []).append((k, (s // 1000 % 100000 + base) * 1000))
            if k % 5 == 0:
                batch.setdefault('epoch', []).append((k, k // 100 * UNIT))
                now = rate * (k + 1) // 100 if k < 100 else rate if k < steps // 2 else rate // 2
                batch.setdefault('learning_rate', []).append((k, now))
            if k % 50 == 49 or k == steps - 1:
                session.store.commit(b''.join(op_points(me, x, batch[x]) for x in sorted(batch)))
                batch = {}
        run(f'finish {me} {"failed " if failed else ""}at {start + 60};')
        if i == n // 2:
            run('checkpoint;')
    for i in range(0, n, 4):
        write(f'{directory}/model.txt', f'model {i % 24}\n'.encode() * (2000 + i % 24))
        run(f'artefact {trials[i]} "model" from "model.txt"; artefact {trials[i]} "notes" text "seen {i}";')
    run('checkpoint;')
    run('reopen;')
    m = max(7 * n // 10, 1)
    run(QUERIES.replace('<m>', str(m)))
    run('sweep halve on language halving 27 seed 99 rounds 3 keep 3 by metric.score.max highest over '
        'width in (64, 128, 256), scale from 0.1 to 2;')
    sweep = session.store.sweeps[1]
    for rung in range(3):
        for trial in [t for t in sweep.trials if t[0] == rung]:
            me = number(run('trial halve;'))
            width = trial[1][0][1] // UNIT
            for k in range(9 * 3**rung):
                units = (width * 1000 + rng() % 50000) * (k + 1) // (k + 3) * 1000
                run(f'log {me} step {k} score = {number_text(units)};')
            run(f'finish {me};')
        run('advance halve;')
    run('trials halve;')
    run(f'export vision to "vision.json" where id <= {n // 10 + 5}; import "vision.json" into language; '
        'export language to "language.csv"; import "language.csv" into language;')
    run(f'delete {m};')
    run('delete 1;')
    status = run('tear 5; reopen; compact; gc; checkpoint; status;').split('\n')[-2]
    counts = dict(x.split('=') for x in status.split())
    run('report vision to "report.html" title "Vision" by metric.loss.min;')
    run('runs language group state select state, count() as runs, mean(metric.accuracy.mean) as accuracy, '
        'sum(metric.epoch.count) as epochs order state;')
    crc = 0
    names = ['loss.svg', 'accuracy.svg', 'vision.json', 'language.csv', 'report.html']
    for path in [f'{directory}/{x}' for x in names] + [session.store.segment(x) for x in session.store.segments]:
        crc = zlib.crc32(read(path), crc)
    checksum = 14695981039346656037
    for byte in ''.join(out).encode():
        checksum = (checksum ^ byte) * 1099511628211 % 2**64
    if os.environ.get('SHOW'):
        print(''.join(out))
    print(f'experiment_tracker runs={counts["runs"]} points={counts["points"]} stored={counts["stored"]} '
          f'files={crc} checksum={checksum}')


QUERIES = """
runs vision where metric.loss.min < 0.2 and tag.team != "gold" select id, name, param.lr, metric.loss.min, metric.loss.std, metric.loss.tail(50) order metric.loss.tail(50), id limit 20;
runs vision where depth == 0 group param.optimizer, param.warmup select param.optimizer, param.warmup, count() as runs, mean(metric.accuracy.max) as top, median(metric.loss.median) as middle, std(metric.loss.last) as spread order top desc;
runs vision where name ~ "tune-*7" and not (state == "failed" or param.dropout > 0.4) select id, name, metric.grad_norm.p95 as heavy, metric.loss.slope * 1000 as slope, metric.accuracy.area / metric.accuracy.last_step as level order heavy desc limit 15;
runs vision group tag.host select tag.host as host, count(metric.loss) as runs, min(metric.loss.min) as best, max(metric.accuracy.at(300)) as early order best, host;
runs vision where parent is not missing group param.split select param.split, count() as runs, mean(metric.accuracy) as score order param.split;
count vision where state == "failed" and log10(param.lr) > -1.6;
importance vision of metric.loss.min;
importance vision of metric.accuracy.tail(20) where depth == 0 and state == "finished";
compare 1, 2, 3, <m>;
series 1 loss smooth ema 0.95 points 60;
series 2 grad_norm smooth median 9 points 40;
series <m> accuracy smooth mean 25 points 50;
chart vision metric loss to "loss.svg" where tag.host == "node 5" smooth ema 0.9 points 150 log;
chart vision metric accuracy to "accuracy.svg" band param.optimizer smooth mean 20 size 900 500 title "Accuracy by optimizer";
"""


def main():
    arguments = sys.argv[1:]
    try:
        if len(arguments) == 2:
            benchmark(int(arguments[0]), arguments[1])
            return 0
        data = read(arguments[1])
        sys.stdout.buffer.write(Session(arguments[2]).script(data).encode())
        return 0
    except Fault as fault:
        print(f'error: {fault}')
        return 1


if __name__ == '__main__':
    sys.exit(main())
