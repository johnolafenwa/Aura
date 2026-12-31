#!/usr/bin/env python3
"""A slow second implementation of SPEC.md, in Python with numpy.

It shares no code with the other versions and made the .out files:

    python3 reference.py <script> > <script without .tc>.out

    python3 reference.py benchmark <programs> <steps>

prints the line of the benchmark. check_values.py compares what it computes with PyTorch.
"""
import pathlib
import re
import sys

import numpy as np

F = np.float32
WORDS = {'dim', 'const', 'fn', 'let', 'var', 'for', 'in', 'return'}
UNARY = ['neg', 'exp', 'log', 'sqrt', 'tanh', 'relu', 'abs']
BINARY = ['add', 'sub', 'mul', 'div', 'max', 'min', 'greater', 'equal']
SIMPLE = set(UNARY + BINARY)
ONE = ['exp', 'log', 'sqrt', 'tanh', 'relu', 'abs', 'sigmoid', 'silu', 'square']
TWO = ['max', 'min', 'greater', 'less', 'equal']
REDUCE = ['sum', 'mean', 'max_over']
SOFT = ['softmax', 'log_softmax']
BUILTIN = {**{n: 1 for n in ONE}, **{n: 2 for n in TWO + SOFT}, **{n: None for n in REDUCE + ['permute']},
           'reshape': 2, 'rename': 2, 'expand': 2, 'index': 1, 'one_hot': 2, 'gather': 2, 'conv': 6}
LIMIT = 1000000000


class Bad(Exception):
    def __init__(self, at, message):
        self.at, self.message = at, message


class Stop(Exception):
    pass


# Text of numbers.

def fixed(x, digits=4):
    x = float(x)
    if x != x:
        return 'nan'
    if x in (float('inf'), float('-inf')):
        return 'inf' if x > 0 else '-inf'
    text = f'{x:.{digits}f}'
    return text[1:] if text.startswith('-') and float(text) == 0 else text


def constant(x):
    x = F(x)
    if np.isnan(x):
        return 'NaN'
    if np.isinf(x):
        return 'inf' if x > 0 else '-inf'
    size = abs(x)
    if x != 0 and (size < F(0.0001) or size >= F(1e16)):
        digits, power = np.format_float_scientific(x, unique=True, trim='-').split('e')
        return f'{digits}e{int(power)}'
    return np.format_float_positional(x, unique=True, trim='0')


# Tokens: (kind, text, position), where a position is (line, column).

NUMBER = re.compile(rb'[0-9]+(\.[0-9]+)?([eE][+-]?[0-9]+)?')


def tokenize(source):
    found, i, line, start = [], 0, 1, 0
    while i < len(source):
        at, c = (line, i - start + 1), source[i:i + 1]
        if c == b'\n':
            i, line, start = i + 1, line + 1, i + 1
        elif c in (b' ', b'\t', b'\r'):
            i += 1
        elif c == b'#':
            while i < len(source) and source[i:i + 1] != b'\n':
                i += 1
        elif m := re.compile(rb'[A-Za-z_][A-Za-z0-9_]*').match(source, i):
            text = m.group().decode()
            found.append(('keyword' if text in WORDS else 'name', text, at))
            i = m.end()
        elif m := NUMBER.match(source, i):
            text = m.group().decode()
            if text.isdigit():
                if int(text) > LIMIT:
                    raise Bad(at, 'number is too large')
            else:
                with np.errstate(over='ignore'):
                    if np.isinf(F(float(text))):
                        raise Bad(at, 'number is too large')
            found.append(('number', text, at))
            i = m.end()
        elif source[i:i + 2] in (b'->', b'..'):
            found.append(('symbol', source[i:i + 2].decode(), at))
            i += 2
        elif c in b'()[]{},;:=+-*/@':
            found.append(('symbol', c.decode(), at))
            i += 1
        else:
            raise Bad(at, 'unexpected character' + (f' `{c.decode()}`' if 33 <= c[0] <= 126 else ''))
    return found


# Parsing. Expressions are tuples whose second element is the position.

class Parser:
    def __init__(self, tokens):
        self.tokens, self.i = tokens, 0
        end = (1, 1)
        if tokens:
            _, text, (line, column) = tokens[-1]
            end = (line, column + len(text))
        self.end = ('end', '', end)

    @property
    def now(self):
        return self.tokens[self.i] if self.i < len(self.tokens) else self.end

    def fail(self, what):
        kind, text, at = self.now
        found = 'end of program' if kind == 'end' else f'`{text}`'
        raise Bad(at, f'expected {what}, found {found}')

    def is_(self, text):
        return self.now[0] in ('symbol', 'keyword') and self.now[1] == text

    def take(self):
        token = self.now
        self.i += 1
        return token

    def accept(self, text):
        if self.is_(text):
            return self.take()

    def expect(self, text):
        return self.accept(text) or self.fail(f'`{text}`')

    def name(self):
        if self.now[0] != 'name':
            self.fail('a name')
        _, text, at = self.take()
        return text, at

    def program(self):
        items = []
        while self.now[0] != 'end':
            if self.accept('dim'):
                while True:
                    name = self.name()
                    self.expect('=')
                    items.append(('dim', name, self.whole()))
                    if not self.accept(','):
                        break
                self.expect(';')
            elif self.accept('const'):
                name = self.name()
                self.expect('=')
                sign = -1.0 if self.accept('-') else 1.0
                if self.now[0] != 'number':
                    self.fail('a number')
                items.append(('const', name, F(sign * float(self.take()[1]))))
                self.expect(';')
            elif self.accept('fn'):
                name, params = self.name(), []
                self.expect('(')
                if not self.is_(')'):
                    while True:
                        param = self.name()
                        self.expect(':')
                        params.append((param, self.dims()[2]))
                        if not self.accept(','):
                            break
                self.expect(')')
                self.expect('->')
                result = self.dims()[2]
                items.append(('fn', name, params, result, self.block()))
            else:
                self.fail('`dim`, `const` or `fn`')
        return items

    def dims(self):
        at, names = self.expect('[')[2], []
        if not self.is_(']'):
            names.append(self.name())
            while self.accept(','):
                names.append(self.name())
        self.expect(']')
        return ('dims', at, names)

    def block(self):
        self.expect('{')
        body = []
        while not self.accept('}'):
            kind, text, at = self.now
            if text in ('let', 'var') and kind == 'keyword':
                self.take()
                name = self.name()
                self.expect('=')
                body.append((text, at, name, self.expr()))
                self.expect(';')
            elif kind == 'name':
                name = self.name()
                self.expect('=')
                body.append(('set', at, name, self.expr()))
                self.expect(';')
            elif self.accept('for'):
                name = self.name()
                self.expect('in')
                low = self.whole()
                self.expect('..')
                high = self.whole()
                body.append(('for', at, name, low, high, self.block()))
            elif self.accept('return'):
                body.append(('return', at, self.expr()))
                self.expect(';')
            else:
                self.fail('a statement')
        return body

    def left(self, part, symbols):
        value = part()
        while self.now[0] == 'symbol' and self.now[1] in symbols:
            _, sign, at = self.take()
            value = ('op', at, sign, value, part())
        return value

    def expr(self):
        return self.left(self.term, '+-')

    def term(self):
        return self.left(self.unary, '*/@')

    def unary(self):
        if sign := self.accept('-'):
            return ('minus', sign[2], self.unary())
        kind, text, at = self.now
        if kind == 'number':
            self.take()
            value = ('number', at, text)
        elif kind == 'name':
            self.take()
            value = ('name', at, text)
            if self.accept('('):
                args = []
                if not self.is_(')'):
                    while True:
                        args.append(self.dims() if self.is_('[') else self.expr())
                        if not self.accept(','):
                            break
                self.expect(')')
                value = ('call', at, text, args)
        elif self.accept('('):
            value = self.expr()
            self.expect(')')
        else:
            self.fail('an expression')
        while bracket := self.accept('['):
            name = self.name()
            self.expect('=')
            value = ('at', bracket[2], value, name, self.whole())
            self.expect(']')
        return value

    def whole(self):
        return self.left(self.wterm, '+-')

    def wterm(self):
        return self.left(self.wfactor, '*/')

    def wfactor(self):
        kind, text, at = self.now
        if kind == 'number' and text.isdigit():
            self.take()
            return ('number', at, text)
        if kind == 'name':
            self.take()
            return ('name', at, text)
        if self.accept('('):
            value = self.whole()
            self.expect(')')
            return value
        self.fail('a whole number')


def whole_value(e, names):
    if e[0] == 'number':
        return int(e[2])
    if e[0] == 'name':
        return names[e[2]]
    a, b = whole_value(e[3], names), whole_value(e[4], names)
    if e[2] == '/' and b == 0:
        raise Bad(e[1], 'division by zero')
    value = {'+': lambda: a + b, '-': lambda: a - b, '*': lambda: a * b, '/': lambda: a // b}[e[2]]()
    if abs(value) > LIMIT:
        raise Bad(e[1], 'whole number is out of range')
    return value


def show(e):
    if e[0] in ('number', 'name'):
        return e[2]
    if e[0] == 'op':
        return f'({show(e[3])} {e[2]} {show(e[4])})'
    if e[0] == 'minus':
        return '-' + show(e[2])
    if e[0] == 'call':
        return f'{e[2]}({", ".join(map(show, e[3]))})'
    if e[0] == 'at':
        return f'{show(e[2])}[{e[3][0]} = {show(e[4])}]'
    return '[' + ', '.join(n for n, _ in e[2]) + ']'


def tree(fn):
    _, (name, _), params, result, body = fn
    typed = ', '.join(f'{n}: [{", ".join(d for d, _ in t)}]' for (n, _), t in params)
    lines = [f'fn {name}({typed}) -> [{", ".join(d for d, _ in result)}]']

    def walk(body, pad):
        for s in body:
            if s[0] == 'for':
                lines.append(f'{pad}for {s[2][0]} in {show(s[3])}..{show(s[4])}')
                walk(s[5], pad + '  ')
            elif s[0] == 'return':
                lines.append(f'{pad}return {show(s[2])}')
            else:
                lines.append(f'{pad}{"" if s[0] == "set" else s[0] + " "}{s[2][0]} = {show(s[3])}')
    walk(body, '  ')
    return '\n'.join(lines) + '\n'


def brackets(names):
    return '[' + ', '.join(map(str, names)) + ']'


def plural(n, word):
    return f'{n} {word}{"" if n == 1 else "s"}'


# Checking. It notes the type of every expression by its identity.

class Program:
    def __init__(self, source):
        self.dims, self.consts, self.fns, self.types, self.tables = {}, {}, {}, {}, {}
        for item in Parser(tokenize(source)).program():
            name, at = item[1]
            if item[0] == 'dim':
                self.names(item[2], {})
                size = whole_value(item[2], self.dims)
                self.fresh(item[1], {})
                if not 1 <= size <= 1000000:
                    raise Bad(at, f'dimension `{name}` must be from 1 to 1000000, not {size}')
                self.dims[name] = size
            elif item[0] == 'const':
                self.fresh(item[1], {})
                self.consts[name] = item[2]
            else:
                self.fresh(item[1], {})
                self.function(item)
                self.fns[name] = item

    def fresh(self, name, scope):
        text, at = name
        if text in BUILTIN:
            raise Bad(at, f'`{text}` is a built-in function')
        if text in self.dims or text in self.consts or text in self.fns or text in scope:
            raise Bad(at, f'`{text}` is already defined')

    def count(self, dims):
        return int(np.prod([self.dims[d] for d in dims], dtype=object)) if dims else 1

    def written(self, dims):
        found = []
        for name, at in dims:
            if name not in self.dims:
                raise Bad(at, f'unknown dimension `{name}`')
            if name in found:
                raise Bad(at, f'dimension `{name}` is repeated')
            found.append(name)
        if self.count(found) > 16777216:
            raise Bad(dims[0][1], 'a tensor has more than 16777216 elements')
        return found

    def names(self, e, scope):
        if e[0] == 'op':
            self.names(e[3], scope)
            self.names(e[4], scope)
        elif e[0] == 'name' and e[2] not in self.dims and scope.get(e[2], ('',))[0] != 'for':
            known = e[2] in scope or e[2] in self.consts or e[2] in self.fns
            raise Bad(e[1], f'`{e[2]}` is not a whole number' if known else f'unknown name `{e[2]}`')

    def function(self, item):
        _, (name, at), params, result, body = item
        scope, lines = {}, []
        for param, dims in params:
            self.fresh(param, scope | {name: 0})
            scope[param[0]] = ('let', self.written(dims))
            lines.append(f'{param[0]}: {brackets(scope[param[0]][1])}')
        result = self.written(result)

        def walk(body, scope, inside):
            done = False
            for s in body:
                if done:
                    raise Bad(s[1], 'statement after `return`')
                if s[0] == 'return':
                    if inside:
                        raise Bad(s[1], '`return` inside a loop')
                    kind = self.check(s[2], scope)
                    if kind != result:
                        raise Bad(s[2][1], f'`{name}` returns {brackets(kind)} but its type is {brackets(result)}')
                    done = True
                elif s[0] == 'for':
                    self.names(s[3], scope)
                    self.names(s[4], scope)
                    self.fresh(s[2], scope | {name: 0})
                    walk(s[5], scope | {s[2][0]: ('for',)}, True)
                elif s[0] == 'set':
                    target, at = s[2]
                    if scope.get(target, ('',))[0] != 'var':
                        known = target in scope or target in self.dims or target in self.consts or target in self.fns
                        raise Bad(at, f'`{target}` is not a variable' if known else f'unknown name `{target}`')
                    kind = self.check(s[3], scope)
                    if kind != scope[target][1]:
                        raise Bad(s[3][1], f'`{target}` has type {brackets(scope[target][1])} and cannot hold {brackets(kind)}')
                else:
                    kind = self.check(s[3], scope)
                    self.fresh(s[2], scope | {name: 0})
                    scope[s[2][0]] = (s[0], kind)
                    lines.append(f'{s[2][0]}: {brackets(kind)}')
            return done
        if not walk(body, dict(scope), False):
            raise Bad(at, f'`{name}` does not return a value')
        lines.append(f'returns {brackets(result)}')
        self.tables[name] = '\n'.join(lines) + '\n'

    def check(self, e, scope):
        kind = self.kind(e, scope)
        if self.count(kind) > 16777216:
            raise Bad(e[1], 'a tensor has more than 16777216 elements')
        self.types[id(e)] = kind
        return kind

    def match(self, at, a, b):
        if set(b) <= set(a):
            return a
        if set(a) <= set(b):
            return b
        raise Bad(at, f'{brackets(a)} and {brackets(b)} do not match')

    def distinct(self, at, dims):
        for i, d in enumerate(dims):
            if d in dims[:i]:
                raise Bad(at, f'dimension `{d}` would be repeated')
        return dims

    def kind(self, e, scope):
        what, at = e[:2]
        if what == 'dims':
            raise Bad(at, 'expected a value')
        if what == 'number':
            return []
        if what == 'name':
            if e[2] in scope:
                return [] if scope[e[2]][0] == 'for' else scope[e[2]][1]
            if e[2] in self.consts or e[2] in self.dims:
                return []
            raise Bad(at, f'unknown name `{e[2]}`')
        if what == 'minus':
            return self.check(e[2], scope)
        if what == 'at':
            kind, (dim, dim_at) = self.check(e[2], scope), e[3]
            self.member(kind, dim, dim_at)
            self.names(e[4], scope)
            return [d for d in kind if d != dim]
        if what == 'op':
            a, b = self.check(e[3], scope), self.check(e[4], scope)
            if e[2] != '@':
                return self.match(at, a, b)
            if len(a) < 2 or len(b) < 2:
                raise Bad(at, f'`@` needs two dimensions on each side, not {brackets(a)} and {brackets(b)}')
            if a[-1] != b[-2]:
                raise Bad(at, f'`@` needs the last of {brackets(a)} to be the second to last of {brackets(b)}')
            if len(b) > 2 and a[:-2] != b[:-2]:
                raise Bad(at, f'`@` needs the same leading dimensions in {brackets(a)} and {brackets(b)}')
            return self.distinct(at, a[:-1] + b[-1:])
        return self.call(e, scope)

    def member(self, kind, dim, at):
        if dim not in self.dims:
            raise Bad(at, f'unknown dimension `{dim}`')
        if dim not in kind:
            raise Bad(at, f'{brackets(kind)} has no dimension `{dim}`')

    def dimension(self, arg):
        if arg[0] != 'name':
            raise Bad(arg[1], 'expected a dimension')
        if arg[2] not in self.dims:
            raise Bad(arg[1], f'unknown dimension `{arg[2]}`')
        return arg[2]

    def call(self, e, scope):
        _, at, name, args = e
        if name in self.fns:
            _, _, params, result, _ = self.fns[name]
            if len(args) != len(params):
                raise Bad(at, f'`{name}` takes {plural(len(params), "argument")}, not {len(args)}')
            kinds = [self.check(a, scope) for a in args]
            for i, (a, kind, (_, dims)) in enumerate(zip(args, kinds, params), 1):
                if kind != [d for d, _ in dims]:
                    raise Bad(a[1], f'argument {i} of `{name}` must be {brackets(d for d, _ in dims)}, not {brackets(kind)}')
            return [d for d, _ in result]
        if name not in BUILTIN:
            raise Bad(at, f'unknown function `{name}`')
        need = BUILTIN[name]
        if need is None and not args:
            raise Bad(at, f'`{name}` takes at least 1 argument')
        if need is not None and len(args) != need:
            raise Bad(at, f'`{name}` takes {plural(need, "argument")}, not {len(args)}')
        if name == 'index':
            return [self.dimension(args[0])]
        x = self.check(args[0], scope)
        if name in ONE:
            return x
        if name in TWO:
            return self.match(at, x, self.check(args[1], scope))
        if name in REDUCE + SOFT + ['permute']:
            dims = []
            for arg in args[1:]:
                dim = self.dimension(arg)
                self.member(x, dim, arg[1])
                if dim in dims:
                    raise Bad(arg[1], f'dimension `{dim}` is repeated')
                dims.append(dim)
            if name == 'permute':
                if len(dims) != len(x):
                    raise Bad(at, f'`permute` must name every dimension of {brackets(x)}')
                return dims
            return x if name in SOFT else [d for d in x if dims and d not in dims]
        if name in ('reshape', 'rename', 'expand'):
            if args[1][0] != 'dims':
                raise Bad(args[1][1], 'expected a list of dimensions')
            dims = self.written(args[1][2])
            if name == 'reshape' and self.count(x) != self.count(dims):
                raise Bad(at, f'{brackets(x)} has {self.count(x)} elements and {brackets(dims)} has {self.count(dims)}')
            if name == 'rename':
                if len(x) != len(dims):
                    raise Bad(at, f'`rename` needs {plural(len(x), "dimension")}, not {len(dims)}')
                for a, b in zip(x, dims):
                    if self.dims[a] != self.dims[b]:
                        raise Bad(at, f'`{a}` has size {self.dims[a]} and `{b}` has size {self.dims[b]}')
            if name == 'expand' and not set(x) <= set(dims):
                raise Bad(at, f'{brackets(x)} does not expand to {brackets(dims)}')
            return dims
        if name == 'one_hot':
            return self.distinct(at, x + [self.dimension(args[1])])
        y = self.check(args[1], scope)
        if name == 'gather':
            if not x:
                raise Bad(at, '`gather` needs a table with a dimension')
            return self.distinct(at, y + x[1:])
        dims = [self.dimension(a) for a in args[2:4]]
        for a in args[4:]:
            if a[0] != 'number' or not a[2].isdigit():
                raise Bad(a[1], 'expected a whole number')
        stride, pad = int(args[4][2]), int(args[5][2])
        if len(x) != 4 or len(y) != 4:
            raise Bad(at, f'`conv` needs four dimensions on each side, not {brackets(x)} and {brackets(y)}')
        if x[1] != y[1]:
            raise Bad(at, f'`conv` needs the same second dimension in {brackets(x)} and {brackets(y)}')
        if stride < 1:
            raise Bad(args[4][1], 'the stride must be at least 1')
        sizes = []
        for a, b in zip(x[2:], y[2:]):
            room = self.dims[a] + 2 * pad - self.dims[b]
            sizes.append(room // stride + 1 if room >= 0 else 0)
        wanted = [self.dims[d] for d in dims]
        if sizes != wanted:
            raise Bad(at, f'`conv` gives {sizes[0]} by {sizes[1]}, not {wanted[0]} by {wanted[1]}')
        return self.distinct(at, [x[0], y[0]] + dims)


# The graph. A node is (operation, inputs, attributes, shape).

class Graph:
    def __init__(self, name):
        self.name, self.nodes, self.outputs = name, [], []

    def add(self, op, inputs, shape, **attributes):
        self.nodes.append((op, list(inputs), attributes, list(shape)))
        return len(self.nodes) - 1

    def shape(self, i):
        return self.nodes[i][3]

    def const(self, value, shape):
        return self.add('const', [], shape, value=F(value))

    def like(self, op, *inputs):
        """An operation on each element."""
        return self.add(op, inputs, self.shape(inputs[0]))

    def permute(self, i, order):
        return self.add('permute', [i], [self.shape(i)[a] for a in order], order=list(order))

    def reduce(self, op, i, axes):
        return self.add(op, [i], [n for a, n in enumerate(self.shape(i)) if a not in axes], axes=sorted(axes))

    def broadcast(self, i, shape, keep):
        return self.add('broadcast', [i], shape, keep=list(keep))

    def matmul(self, a, b, flips=(False, False)):
        s, t = self.shape(a), self.shape(b)
        return self.add('matmul', [a, b], s[:-2] + [s[-1 if flips[0] else -2], t[-2 if flips[1] else -1]],
                        flips=tuple(flips))

    def body(self, node):
        op, inputs, attributes, shape = node
        text = op
        flips = attributes.get('flips', (False, False))
        if op == 'input':
            text += ' ' + attributes['name']
        for k, i in enumerate(inputs):
            text += f' %{i}' + ("'" if flips[k:k + 1] == (True,) else '')
        for key, value in attributes.items():
            if key == 'value':
                text += ' ' + constant(value)
            elif key == 'steps':
                parts = [f't{k} = {o} ' + ' '.join(a if isinstance(a, str) else constant(a) for a in args)
                         for k, (o, args) in enumerate(value)]
                text += ' { ' + '; '.join(parts) + ' }'
            elif key not in ('name', 'flips'):
                text += f' {key}={brackets(value) if isinstance(value, list) else value}'
        return f'{text} : {brackets(shape)}'

    def text(self):
        lines = [f'graph {self.name} nodes={len(self.nodes)}']
        lines += [f'%{i} = {self.body(n)}' for i, n in enumerate(self.nodes)]
        lines += [f'output {label} %{i}' for label, i in self.outputs]
        return '\n'.join(lines) + '\n'


def lower(program, name):
    graph = Graph(name)
    size = program.dims

    def match(i, have, want):
        there = [d for d in want if d in have]
        if there != have:
            i = graph.permute(i, [have.index(d) for d in there])
        if len(want) > len(have):
            i = graph.broadcast(i, [size[d] for d in want], [want.index(d) for d in there])
        return i

    def number(value, i):
        return graph.const(value, graph.shape(i))

    def run(fn, values):
        scope = {p[0]: v for (p, _), v in zip(fn[2], values)}

        def typed(e):
            return program.types[id(e)]

        def both(e, a, b):
            i, j = ev(a), ev(b)
            return match(i, typed(a), typed(e)), match(j, typed(b), typed(e))

        def ev(e):
            what = e[0]
            if what == 'number':
                return graph.const(float(e[2]), [])
            if what == 'name':
                if e[2] in scope:
                    value = scope[e[2]]
                    return graph.const(value[1], []) if isinstance(value, tuple) else value
                return graph.const(program.consts.get(e[2], size.get(e[2])), [])
            if what == 'minus':
                return graph.like('neg', ev(e[2]))
            if what == 'at':
                x, kind = ev(e[2]), typed(e[2])
                loops = {k: v[1] for k, v in scope.items() if isinstance(v, tuple)}
                at, axis = whole_value(e[4], size | loops), kind.index(e[3][0])
                if not 0 <= at < size[e[3][0]]:
                    raise Bad(e[1], f'position {at} is outside dimension `{e[3][0]}` of size {size[e[3][0]]}')
                return graph.add('pick', [x], [size[d] for d in typed(e)], axis=axis, at=at)
            if what == 'op':
                if e[2] != '@':
                    return graph.like({'+': 'add', '-': 'sub', '*': 'mul', '/': 'div'}[e[2]], *both(e, e[3], e[4]))
                a, b = ev(e[3]), ev(e[4])
                if len(graph.shape(b)) == 2 and len(graph.shape(a)) > 2:
                    whole = graph.shape(a)
                    a = graph.add('reshape', [a], [int(np.prod(whole[:-1])), whole[-1]])
                    return graph.add('reshape', [graph.matmul(a, b)], [size[d] for d in typed(e)])
                return graph.matmul(a, b)
            _, _, name, args = e
            if name in program.fns:
                return run(program.fns[name], [ev(a) for a in args])
            if name == 'less':
                a, b = both(e, args[0], args[1])
                return graph.like('greater', b, a)
            if name in TWO:
                return graph.like(name, *both(e, args[0], args[1]))
            if name == 'index':
                return graph.add('index', [], [size[args[0][2]]])
            x, kind = ev(args[0]), typed(args[0])
            if name in ('sigmoid', 'silu'):
                one, two = number(1, x), number(1, x)
                y = graph.like('div', one, graph.like('add', two, graph.like('exp', graph.like('neg', x))))
                return y if name == 'sigmoid' else graph.like('mul', x, y)
            if name == 'square':
                return graph.like('mul', x, x)
            if name in ONE:
                return graph.like(name, x)
            if name in REDUCE:
                axes = [kind.index(a[2]) for a in args[1:]] or list(range(len(kind)))
                y = graph.reduce('sum' if name == 'mean' else name, x, axes) if axes else x
                if name != 'mean':
                    return y
                return graph.like('mul', y, number(1 / float(np.prod([graph.shape(x)[a] for a in axes])), y))
            if name in SOFT:
                axis = kind.index(args[1][2])
                order = [a for a in range(len(kind)) if a != axis] + [axis]
                if axis == len(kind) - 1:
                    return graph.like(name, x)
                return graph.permute(graph.like(name, graph.permute(x, order)), [order.index(a) for a in range(len(order))])
            if name == 'permute':
                return graph.permute(x, [kind.index(a[2]) for a in args[1:]])
            if name == 'reshape':
                return graph.add('reshape', [x], [size[d] for d in typed(e)])
            if name == 'rename':
                return x
            if name == 'expand':
                return match(x, kind, typed(e))
            if name == 'one_hot':
                shape = [size[d] for d in typed(e)]
                a = graph.broadcast(x, shape, range(len(kind)))
                return graph.like('equal', a, graph.broadcast(graph.add('index', [], shape[-1:]), shape, [len(kind)]))
            y = ev(args[1])
            shape = [size[d] for d in typed(e)]
            if name == 'gather':
                return graph.add('gather', [x, y], shape)
            return graph.add('conv', [x, y], shape, stride=int(args[4][2]), pad=int(args[5][2]))

        def walk(body):
            for s in body:
                if s[0] == 'return':
                    return ev(s[2])
                if s[0] == 'for':
                    loops = size | {k: v[1] for k, v in scope.items() if isinstance(v, tuple)}
                    low, high = whole_value(s[3], loops), whole_value(s[4], loops)
                    if high - low > 1000:
                        raise Bad(s[1], 'a loop has more than 1000 steps')
                    for i in range(low, high):
                        scope[s[2][0]] = ('for', i)
                        walk(s[5])
                    scope.pop(s[2][0], None)
                else:
                    scope[s[2][0]] = ev(s[3])
        return walk(fn[4])

    fn = program.fns[name]
    values = [graph.add('input', [], [size[d] for d, _ in dims], name=p[0]) for p, dims in fn[2]]
    graph.outputs = [('value', run(fn, values))]
    return graph


# Differentiation.

def differentiate(graph, names):
    nodes, count, output = graph.nodes, len(graph.nodes), graph.outputs[0][1]
    inputs = {n[2]['name']: i for i, n in enumerate(nodes) if n[0] == 'input'}
    needs = [False] * count
    for i, (op, args, extra, _) in enumerate(nodes):
        needs[i] = i in [inputs[n] for n in names] or op not in ('greater', 'equal') and any(
            needs[a] for a in (args[:1] if op == 'gather' else args))
    grads = {}
    if needs[output]:
        grads[output] = graph.const(1, [])
    like = graph.like

    def number(value, i):
        return graph.const(value, graph.shape(i))

    for i in range(count - 1, -1, -1):
        if not needs[i] or i not in grads:
            continue
        op, args, extra, shape = nodes[i]
        g, a, b = grads[i], args[0] if args else None, args[1] if len(args) > 1 else None

        def swap(k):
            axes = list(range(len(graph.shape(k))))
            return graph.permute(k, axes[:-2] + [axes[-1], axes[-2]])

        def side(greater):
            def second():
                one = number(1, a)
                return like('mul', g, like('sub', one, greater()))
            return [lambda: like('mul', g, greater()), second]

        def last(k):
            axis = len(shape) - 1
            return graph.broadcast(graph.reduce('sum', k, [axis]), shape, range(axis))

        def magnitude():
            left = like('greater', a, number(0, a))
            zero = number(0, a)
            return like('mul', g, like('sub', left, like('greater', zero, a)))

        def rooted():
            t = like('div', g, i)
            return like('mul', t, number(0.5, i))

        def curved():
            one = number(1, i)
            return like('mul', g, like('sub', one, like('mul', i, i)))

        def biggest():
            keep = [k for k in range(len(graph.shape(a))) if k not in extra['axes']]
            left = graph.broadcast(g, graph.shape(a), keep)
            return like('mul', left, like('equal', a, graph.broadcast(i, graph.shape(a), keep)))

        rules = {
            'neg': [lambda: like('neg', g)],
            'exp': [lambda: like('mul', g, i)],
            'log': [lambda: like('div', g, a)],
            'sqrt': [rooted],
            'tanh': [curved],
            'relu': [lambda: like('mul', g, like('greater', a, number(0, a)))],
            'abs': [magnitude],
            'add': [lambda: g, lambda: g],
            'sub': [lambda: g, lambda: like('neg', g)],
            'mul': [lambda: like('mul', g, b), lambda: like('mul', g, a)],
            'div': [lambda: like('div', g, b), lambda: like('neg', like('div', like('mul', g, i), b))],
            'max': side(lambda: like('greater', a, b)),
            'min': side(lambda: like('greater', b, a)),
            'sum': [lambda: graph.broadcast(g, graph.shape(a), [k for k in range(len(graph.shape(a))) if k not in extra['axes']])],
            'max_over': [biggest],
            'permute': [lambda: graph.permute(g, [extra['order'].index(k) for k in range(len(shape))])],
            'reshape': [lambda: graph.add('reshape', [g], graph.shape(a))],
            'broadcast': [lambda: graph.reduce('sum', g, [k for k in range(len(shape)) if k not in extra['keep']])],
            'pick': [lambda: graph.add('place', [g], graph.shape(a), **extra)],
            'matmul': [lambda: graph.matmul(g, swap(b)), lambda: graph.matmul(swap(a), g)],
            'gather': [lambda: graph.add('scatter', [b, g], graph.shape(a))],
            'softmax': [lambda: like('mul', i, like('sub', g, last(like('mul', g, i))))],
            'log_softmax': [lambda: like('sub', g, like('mul', like('exp', i), last(g)))],
            'conv': [lambda: graph.add('conv_images', [g, b], graph.shape(a), **extra),
                     lambda: graph.add('conv_filters', [a, g], graph.shape(b), **extra)],
        }.get(op, [])
        for k, rule in zip(args, rules):
            if needs[k]:
                new = rule()
                grads[k] = like('add', grads[k], new) if k in grads else new
    for name in names:
        k = inputs[name]
        if k not in grads:
            grads[k] = number(0, k)
        graph.outputs.append((f'grad {name}', grads[k]))


# Values.

def simple(op, *v):
    with np.errstate(all='ignore'):
        if op in ('exp', 'log', 'sqrt', 'tanh'):
            return getattr(np, op)(v[0].astype(np.float64)).astype(F)
        return {
            'neg': lambda a: -a, 'relu': lambda a: np.where(a > 0, a, F(0)), 'abs': np.abs,
            'add': np.add, 'sub': np.subtract, 'mul': np.multiply, 'div': np.divide,
            'max': lambda a, b: np.where(a > b, a, b), 'min': lambda a, b: np.where(a < b, a, b),
            'greater': lambda a, b: (a > b).astype(F), 'equal': lambda a, b: (a == b).astype(F),
        }[op](*v)


# How sums are added: 'double' adds in float64. With `--sums forward` or
# `--sums backward` they are added in float32, in that order. The tests must give the
# same text in all three ways.
SUMS = 'double'


def total(terms, axis=-1):
    """The sum of terms, which are products in float64, over the axes."""
    axes = (axis,) if isinstance(axis, int) else axis
    if SUMS == 'double' or not axes:
        return terms.astype(np.float64).sum(axis=axes).astype(F)
    rest = [a for a in range(terms.ndim) if a not in {x % terms.ndim for x in axes}]
    flat = terms.astype(F).transpose(rest + [x % terms.ndim for x in axes]).reshape([terms.shape[a] for a in rest] + [-1])
    if SUMS == 'backward':
        flat = flat[..., ::-1]
    return np.add.accumulate(flat, axis=-1, dtype=F)[..., -1]


def windows(images, filters, stride, pad, rows, cols):
    """(row, column, the part of the images, the part of the padded images) for each place of the filter."""
    for r in range(rows):
        for c in range(cols):
            yield r, c, slice(r * stride, r * stride + filters[2]), slice(c * stride, c * stride + filters[3])


def positions(values, rows):
    for v in values.ravel():
        if not (v == np.floor(v) and 0 <= v < rows):
            raise Stop(f'error: position {fixed(v)} is outside a table of {rows} rows')
    return values.astype(np.int64)


def run(graph, inputs):
    out = []
    for op, args, extra, shape in graph.nodes:
        v = [out[a] for a in args]
        with np.errstate(all='ignore'):
            if op == 'input':
                y = inputs[extra['name']].copy()
            elif op == 'const':
                y = np.full(shape, extra['value'], F)
            elif op == 'index':
                y = np.arange(shape[0], dtype=F)
            elif op in SIMPLE:
                y = simple(op, *v)
            elif op == 'sum':
                y = total(v[0], tuple(extra['axes']))
            elif op == 'max_over':
                y = v[0].max(axis=tuple(extra['axes']))
            elif op == 'permute':
                y = v[0].transpose(extra['order'])
            elif op == 'reshape':
                y = v[0].reshape(shape)
            elif op == 'broadcast':
                y = np.broadcast_to(v[0].reshape([n if a in extra['keep'] else 1 for a, n in enumerate(shape)]), shape)
            elif op == 'pick':
                y = v[0].take(extra['at'], axis=extra['axis'])
            elif op == 'place':
                y = np.zeros(shape, F)
                np.moveaxis(y, extra['axis'], 0)[extra['at']] = v[0]
            elif op == 'matmul':
                a, b = (np.swapaxes(m, -1, -2) if flip else m for m, flip in zip(v, extra['flips']))
                y = total(a.astype(np.float64)[..., :, None, :] * np.swapaxes(b, -1, -2).astype(np.float64)[..., None, :, :])
            elif op == 'gather':
                y = v[0][positions(v[1], v[0].shape[0])]
            elif op == 'scatter':
                y = np.zeros(shape, F)
                np.add.at(y, positions(v[0], shape[0]), v[1])
            elif op in SOFT:
                x = v[0] - v[0].max(axis=-1, keepdims=True)
                e = simple('exp', x)
                y = e / total(e)[..., None] if op == 'softmax' else x - simple('log', total(e))[..., None]
            elif op == 'fused':
                t = []
                for o, operands in extra['steps']:
                    t.append(simple(o, *(np.full(shape, a, F) if not isinstance(a, str) else (v if a[0] == 'a' else t)[int(a[1:])] for a in operands)))
                y = t[-1]
            else:
                s, p = extra['stride'], extra['pad']
                images = shape if op == 'conv_images' else v[0].shape
                filters = shape if op == 'conv_filters' else v[1].shape
                rows, cols = (shape if op == 'conv' else v[0 if op == 'conv_images' else 1].shape)[2:]
                padded = np.zeros([*images[:2], images[2] + 2 * p, images[3] + 2 * p])
                y = np.zeros(shape)
                if op != 'conv_images':
                    padded[:, :, p:p + images[2], p:p + images[3]] = v[0]
                for r, c, h, w in windows(images, filters, s, p, rows, cols):
                    if op == 'conv':
                        y[:, :, r, c] = np.einsum('bchw,ochw->bo', padded[:, :, h, w], v[1].astype(np.float64))
                    elif op == 'conv_images':
                        padded[:, :, h, w] += np.einsum('bo,ochw->bchw', v[0][:, :, r, c].astype(np.float64), v[1])
                    else:
                        y += np.einsum('bchw,bo->ochw', padded[:, :, h, w], v[1][:, :, r, c].astype(np.float64))
                if op == 'conv_images':
                    y = padded[:, :, p:p + images[2], p:p + images[3]]
                y = y.astype(F)
        out.append(np.asarray(y, F).reshape(shape))
    return {label: out[i] for label, i in graph.outputs}


# Passes.

def rebuild(graph, rule):
    new, place, changed = Graph(graph.name), [], 0
    for op, args, extra, shape in graph.nodes:
        node = (op, [place[a] for a in args], extra, shape)
        found = rule(new, *node)
        if found is None:
            new.nodes.append(node)
            found = len(new.nodes) - 1
        else:
            changed += 1
        place.append(found)
    new.outputs = [(label, place[i]) for label, i in graph.outputs]
    return new, changed


def value_of(g, i):
    return g.nodes[i][2]['value'] if g.nodes[i][0] == 'const' else None


def summed(shape, axes):
    return float(np.prod([shape[a] for a in axes])) if axes else 1.0


def fold(g, op, args, extra, shape):
    values = [value_of(g, a) for a in args]
    if not args or any(v is None for v in values):
        return None
    if op in SIMPLE:
        return g.const(simple(op, *(np.asarray(v, F) for v in values))[()], shape)
    if op in ('permute', 'reshape', 'broadcast', 'pick', 'max_over'):
        return g.const(values[0], shape)
    if op == 'sum':
        with np.errstate(all='ignore'):
            return g.const(values[0] * F(summed(g.shape(args[0]), extra['axes'])), shape)


def simplify(g, op, args, extra, shape):
    a, b = (args + [None, None])[:2]
    v, w = (value_of(g, k) if k is not None else None for k in (a, b))

    def part(k, kind):
        return g.nodes[k][1] if g.nodes[k][0] == kind else None

    def last_const(k, kind):
        inner = part(k, kind)
        return inner and value_of(g, inner[1]) is not None and inner

    with np.errstate(all='ignore'):
        if op == 'add':
            if w == 0:
                return a
            if v == 0:
                return b
            if v is not None and w is None:
                return g.like('add', b, a)
            if a == b:
                return g.like('mul', a, g.const(2, shape))
            if z := part(b, 'neg'):
                return g.like('sub', a, z[0])
            if z := part(a, 'neg'):
                return g.like('sub', b, z[0])
            if w is not None and (z := last_const(a, 'add')):
                return g.like('add', z[0], g.const(value_of(g, z[1]) + w, shape))
        elif op == 'sub':
            if w == 0:
                return a
            if v == 0:
                return g.like('neg', b)
            if a == b:
                return g.const(0, shape)
            if z := part(b, 'neg'):
                return g.like('add', a, z[0])
        elif op == 'mul':
            if w == 1:
                return a
            if v == 1:
                return b
            if v == 0 or w == 0:
                return g.const(0, shape)
            if v is not None and w is None:
                return g.like('mul', b, a)
            if w == -1:
                return g.like('neg', a)
            if (y := part(a, 'neg')) and (z := part(b, 'neg')):
                return g.like('mul', y[0], z[0])
            if w is not None and (z := last_const(a, 'mul')):
                return g.like('mul', z[0], g.const(value_of(g, z[1]) * w, shape))
        elif op == 'div':
            if w == 1:
                return a
            if v == 0:
                return g.const(0, shape)
            if w is not None and w != 0 and np.isfinite(F(1) / w):
                return g.like('mul', a, g.const(F(1) / w, shape))
        elif op == 'neg':
            if z := part(a, 'neg'):
                return z[0]
            if z := part(a, 'sub'):
                return g.like('sub', z[1], z[0])
        elif op == 'log' and (z := part(a, 'exp')):
            return z[0]
        elif op == 'relu' and part(a, 'relu'):
            return a
        elif op == 'abs':
            if part(a, 'abs'):
                return a
            if z := part(a, 'neg'):
                return g.like('abs', z[0])
        elif op in ('max', 'min') and a == b:
            return a
        elif op == 'sum' and (z := part(a, 'broadcast')):
            whole = g.shape(a)
            if set(extra['axes']) | set(g.nodes[a][2]['keep']) == set(range(len(whole))) and not set(extra['axes']) & set(g.nodes[a][2]['keep']):
                return g.like('mul', z[0], g.const(summed(whole, extra['axes']), shape))


def layout(g, op, args, extra, shape):
    if not args:
        return None
    a = args[0]
    kind, inner, attributes, before = g.nodes[a]
    if op == 'permute':
        order = extra['order']
        if order == sorted(order):
            return a
        if kind == 'permute':
            return g.permute(inner[0], [attributes['order'][k] for k in order])
        large = [k for k in order if before[k] != 1]
        if large == sorted(large):
            return g.add('reshape', [a], shape)
    elif op == 'reshape':
        if before == shape:
            return a
        if kind == 'reshape':
            return g.add('reshape', inner, shape)
    elif op == 'broadcast':
        if before == shape:
            return a
        if kind == 'broadcast':
            return g.broadcast(inner[0], shape, [extra['keep'][k] for k in attributes['keep']])
    elif op in ('sum', 'max_over'):
        if all(before[k] == 1 for k in extra['axes']):
            return g.add('reshape', [a], shape)
        if kind == op:
            left = [k for k in range(len(g.shape(inner[0]))) if k not in attributes['axes']]
            return g.reduce(op, inner[0], attributes['axes'] + [left[k] for k in extra['axes']])
    elif op == 'matmul':
        axes = list(range(len(before)))
        swap = axes[:-2] + [axes[-1], axes[-2]]
        for side in (0, 1):
            other = g.nodes[args[side]]
            if other[0] == 'permute' and other[2]['order'] == swap:
                new, flips = list(args), list(extra['flips'])
                new[side], flips[side] = other[1][0], not flips[side]
                return g.matmul(*new, flips)


def cse():
    seen = {}

    def rule(g, op, args, extra, shape):
        inputs = sorted(args) if op in ('add', 'mul', 'max', 'min', 'equal') else args
        key = g.body((op, inputs, extra, shape))
        if key in seen:
            return seen[key]
        seen[key] = len(g.nodes)
    return rule


def dead(graph):
    needed, todo = {i for i, n in enumerate(graph.nodes) if n[0] == 'input'}, [i for _, i in graph.outputs]
    while todo:
        i = todo.pop()
        if i not in needed:
            needed.add(i)
            todo += graph.nodes[i][1]
    new, place = Graph(graph.name), {}
    for i, (op, args, extra, shape) in enumerate(graph.nodes):
        if i in needed:
            place[i] = new.add(op, [place[a] for a in args], shape, **extra)
    new.outputs = [(label, place[i]) for label, i in graph.outputs]
    return new, len(graph.nodes) - len(new.nodes)


def fuse(graph):
    nodes, outputs = graph.nodes, {i for _, i in graph.outputs}
    readers = [{j for j, n in enumerate(nodes) if i in n[1]} for i in range(len(nodes))]
    root, groups = list(range(len(nodes))), {}
    for i in range(len(nodes) - 1, -1, -1):
        if nodes[i][0] in SIMPLE:
            if i not in outputs and len(readers[i]) == 1 and nodes[min(readers[i])][0] in SIMPLE:
                root[i] = root[min(readers[i])]
            groups.setdefault(root[i], []).insert(0, i)
    new, place, changed = Graph(graph.name), {}, 0
    for i, (op, args, extra, shape) in enumerate(nodes):
        group = groups.get(root[i], [])
        if len(group) > 1 or group and any(nodes[a][0] == 'const' for a in args):
            if root[i] != i:
                continue
            inputs, steps = [], []
            for k in group:
                operands = []
                for a in nodes[k][1]:
                    if nodes[a][0] == 'const':
                        operands.append(nodes[a][2]['value'])
                    elif a in group:
                        operands.append(f't{group.index(a)}')
                    else:
                        if a not in inputs:
                            inputs.append(a)
                        operands.append(f'a{inputs.index(a)}')
                steps.append((nodes[k][0], operands))
            place[i] = new.add('fused', [place[a] for a in inputs], shape, steps=steps)
            changed += 1
        else:
            place[i] = new.add(op, [place[a] for a in args], shape, **extra)
    new.outputs = [(label, place[i]) for label, i in graph.outputs]
    return new, changed


def apply(name, graph):
    if name == 'dead':
        return dead(graph)
    if name == 'fuse':
        return fuse(graph)
    return rebuild(graph, {'fold': fold, 'simplify': simplify, 'layout': layout, 'cse': cse()}[name])


def optimize(graph):
    text = ''
    for i in range(1, 11):
        line, total = f'round {i}', 0
        for name in ('fold', 'simplify', 'layout', 'cse', 'dead'):
            graph, changed = apply(name, graph)
            line, total = f'{line} {name}={changed}', total + changed
        text += f'{line} nodes={len(graph.nodes)}\n'
        if total == 0:
            break
    graph, changed = fuse(graph)
    graph, _ = dead(graph)
    return graph, text + f'fuse={changed} nodes={len(graph.nodes)}\n'


# The memory plan.

def plan(graph):
    nodes, never = graph.nodes, 10 ** 9
    count = [int(np.prod(n[3])) if n[3] else 1 for n in nodes]
    room = [(c + 15) // 16 * 16 for c in count]
    last = [max([j for j, n in enumerate(nodes) if i in n[1]], default=i) for i in range(len(nodes))]
    for _, i in graph.outputs:
        last[i] = never
    for i in range(len(nodes) - 1, -1, -1):
        if nodes[i][0] == 'reshape':
            a = nodes[i][1][0]
            last[a] = max(last[a], last[i])
    # A place is a list: offset, size, last use, whether an input owns it.
    places, lines, top = [None] * len(nodes), [], 0
    for i, n in enumerate(nodes):
        if n[0] == 'input':
            places[i], top = [top, room[i], never, True], top + room[i]
    free, live = [], []
    for i, (op, args, _, _) in enumerate(nodes):
        head = f'%{i} {op}'
        if op == 'input':
            lines.append(f'{head} at {places[i][0]} size {count[i]}')
            continue
        old = next((a for a in args if (op in SIMPLE or op == 'fused') and not places[a][3] and places[a][2] == i), None)
        if op == 'reshape':
            places[i] = places[args[0]]
            lines.append(f'{head} shares %{args[0]}')
        elif old is not None:
            places[i] = places[old]
            places[i][2] = last[i]
            lines.append(f'{head} reuses %{old}')
        else:
            fits = [b for b in free if b[1] >= room[i]]
            if fits:
                block = min(fits, key=lambda b: (b[1], b[0]))
                at = block[0]
                free.remove(block)
                if block[1] > room[i]:
                    free.append((at + room[i], block[1] - room[i]))
            else:
                end = [b for b in free if b[0] + b[1] == top]
                at = end[0][0] if end else top
                free = [b for b in free if b not in end]
                top = at + room[i]
            places[i] = [at, room[i], last[i], False]
            live.append(places[i])
            lines.append(f'{head} at {at} size {count[i]}')
        for p in [p for p in live if p[2] == i]:
            free.append((p[0], p[1]))
            live = [q for q in live if q is not p]
        merged = []
        for at, size in sorted(free):
            if merged and merged[-1][0] + merged[-1][1] == at:
                merged[-1] = (merged[-1][0], merged[-1][1] + size)
            else:
                merged.append((at, size))
        free = merged
    return f'plan arena={top} unshared={sum(room)}\n' + '\n'.join(lines) + '\n'


# Scripts.

def printed(label, value):
    rows = value.reshape(-1, value.shape[-1]) if value.ndim else value.reshape(1, 1)
    return f'{label} {brackets(value.shape)}\n' + ''.join('  ' + ' '.join(map(fixed, row)) + '\n' for row in rows)


def fill(shape, seed, low, high):
    values = []
    for _ in range(int(np.prod(shape))):
        seed = seed * 48271 % 2147483647
        values.append(F(low + (high - low) * (seed % 257) / 256))
    return np.array(values, F).reshape(shape)


class Session:
    def __init__(self):
        self.source = self.program = self.graph = None

    def report(self, bad):
        line, column = bad.at
        return f'error at {line}:{column}: {bad.message}\n'.encode() + self.source.split(b'\n')[line - 1] + b'\n' + b' ' * (column - 1) + b'^\n'

    def whole(self, text, low, high):
        if not re.fullmatch('[0-9]+', text) or not low <= int(text) <= high:
            raise Stop('error: bad arguments')
        return int(text)

    def number(self, text):
        m = re.fullmatch(r'-?[0-9]+(\.[0-9]+)?([eE][+-]?[0-9]+)?', text)
        if not m or m.group(1) is None and m.group(2) is None and abs(int(text)) > LIMIT:
            raise Stop('error: bad arguments')
        with np.errstate(over='ignore'):
            if np.isinf(F(float(text))):
                raise Stop('error: bad arguments')
        return float(text)

    def need(self, name):
        if name not in self.values:
            raise Stop(f'error: unknown input `{name}`')

    def command(self, words):
        name, args = words[0], words[1:]
        shape = {'tokens': 1, 'tree': 1, 'types': 1, 'lower': 1, 'pass': 1, 'show': 1, 'check': 1, 'fill': 4, 'train': 2,
                 'optimize': 0, 'graph': 0, 'plan': 0, 'run': 0, 'set': None, 'differentiate': None}
        if name not in shape:
            raise Stop('error: unknown command')
        wrong = shape[name] is not None and len(args) != shape[name] or name == 'set' and not args
        if wrong or name == 'pass' and args[0] not in ('fold', 'simplify', 'layout', 'cse', 'dead', 'fuse') or \
                name == 'differentiate' and len(set(args)) != len(args):
            raise Stop('error: bad arguments')
        if name == 'tokens':
            line = self.whole(args[0], 0, LIMIT)
        elif name == 'set':
            numbers = [self.number(a) for a in args[1:]]
        elif name == 'fill':
            seed, low, high = self.whole(args[1], 1, 2147483646), self.number(args[2]), self.number(args[3])
        elif name == 'train':
            steps, rate = self.whole(args[0], 1, 1000000), F(self.number(args[1]))
        if name == 'tokens':
            if self.source is None:
                raise Stop('error: no program')
            try:
                return ''.join(f'{a}:{b} {kind} {text}\n' for kind, text, (a, b) in tokenize(self.source) if a == line)
            except Bad:
                return ''
        if name in ('tree', 'types', 'lower'):
            if self.program is None:
                raise Stop('error: no program')
            if args[0] not in self.program.fns:
                raise Stop(f'error: unknown function `{args[0]}`')
            if name == 'tree':
                return tree(self.program.fns[args[0]])
            if name == 'types':
                return self.program.tables[args[0]]
            self.graph = None
            self.graph, self.touched, self.grads = lower(self.program, args[0]), False, None
            self.values = {n[2]['name']: np.zeros(n[3], F) for n in self.graph.nodes if n[0] == 'input'}
            return f'lowered {args[0]} nodes={len(self.graph.nodes)}\n'
        graph = self.graph
        if graph is None:
            raise Stop('error: no graph')
        if name == 'differentiate':
            if self.touched:
                raise Stop('error: the graph is already optimized')
            if self.grads is not None:
                raise Stop('error: the graph is already differentiated')
            if graph.shape(graph.outputs[0][1]) != []:
                raise Stop('error: the value must have type []')
            for a in args:
                self.need(a)
            self.grads = args or list(self.values)
            differentiate(graph, self.grads)
            return f'differentiated nodes={len(graph.nodes)}\n'
        if name == 'pass':
            self.graph, changed = apply(args[0], graph)
            self.touched = True
            return f'pass {args[0]} changed={changed} nodes={len(self.graph.nodes)}\n'
        if name == 'optimize':
            self.graph, text = optimize(graph)
            self.touched = True
            return text
        if name == 'graph':
            return graph.text()
        if name == 'plan':
            return plan(graph)
        if name in ('set', 'fill', 'show', 'check'):
            self.need(args[0])
            old = self.values[args[0]]
        if name == 'set':
            if len(numbers) != old.size:
                raise Stop(f'error: `{args[0]}` needs {plural(old.size, "value")}, not {len(numbers)}')
            self.values[args[0]] = np.array(numbers, F).reshape(old.shape)
            return ''
        if name == 'fill':
            self.values[args[0]] = fill(old.shape, seed, low, high)
            return ''
        if name == 'show':
            return printed(args[0], old)
        if name == 'run':
            return ''.join(printed(label, v) for label, v in run(graph, self.values).items())
        if self.grads is None or name == 'check' and args[0] not in self.grads:
            raise Stop('error: the graph is not differentiated')
        if name == 'train':
            text = ''
            for i in range(1, steps + 1):
                out = run(graph, self.values)
                if i in (1, steps) or i % 10 == 0:
                    text += f'step {i} loss={fixed(out["value"])}\n'
                for k in self.grads:
                    self.values[k] = self.values[k] - rate * out[f'grad {k}']
            return text
        flat, bad = old.reshape(-1), 0
        slopes = run(graph, self.values)[f'grad {args[0]}'].reshape(-1)
        for k in range(flat.size):
            kept, ends, values = flat[k], [], []
            try:
                for step in (0.01, -0.01):
                    flat[k] = F(float(kept) + step)
                    ends.append(float(flat[k]))
                    values.append(float(run(graph, self.values)['value']))
            finally:
                flat[k] = kept
            a, n = float(slopes[k]), (values[0] - values[1]) / (ends[0] - ends[1])
            bad += not abs(a - n) <= 0.01 * max(1, abs(a), abs(n))
        return f'check {args[0]} elements={flat.size} bad={bad}\n'

    def script(self, data, out):
        lines = data.split(b'\n')
        i = 0
        while i < len(lines):
            line = lines[i].strip(b' \t\r')
            i += 1
            if not line or line.startswith(b'#'):
                continue
            out.write(b'> ' + line + b'\n')
            try:
                if line == b'program':
                    start = i
                    while i < len(lines) and lines[i].strip(b' \t\r') != b'end':
                        i += 1
                    taken = lines[start:i]
                    if i == len(lines) and taken and taken[-1] == b'':
                        taken.pop()
                    self.source = b''.join(x + b'\n' for x in taken)
                    i += 1
                    self.program = self.graph = None
                    self.program = p = Program(self.source)
                    out.write(f'ok dims={len(p.dims)} constants={len(p.consts)} functions={len(p.fns)}\n'.encode())
                else:
                    out.write(self.command([w for w in line.decode().split(' ') if w]).encode())
            except Bad as bad:
                out.write(self.report(bad))
            except Stop as stop:
                out.write(f'{stop}\n'.encode())


# The benchmark.

class Random:
    def __init__(self, state):
        self.state = state

    def next(self):
        self.state = self.state * 48271 % 2147483647
        return self.state

    def pick(self, n):
        return self.next() % n


LINES = [
    'h = tanh(h @ w) @ u + b;', 'h = h * 1.0 + 0.0 * x;', 'h = permute(permute(h, width, batch) * 2.0, batch, width) / 2.0;',
    'for i in 0..steps { h = h + s[steps = i] * 0.1; }', 'h = h + relu(h + b) * 0.5 - relu(b + h) * 0.25;',
    'let p<j> = softmax(h, width); h = h + p<j> * mean(h, width);',
    'h = tanh(exp(log(abs(h) + 1.0)) * (3.0 - 2.0) - (1.0 + 1.0));',
    'h = reshape(reshape(h, [width, batch]), [batch, width]) - max(h, -h) * 0.125;']


def generated(random):
    batch = 2 + random.pick(4)
    width = 4 * (1 + random.pick(4))
    other = 4 + random.pick(8)
    steps = 2 + random.pick(3)
    lines = [LINES[random.pick(8)].replace('<j>', str(j)) for j in range(4 + random.pick(5))]
    return '\n'.join([
        f'dim batch = {batch}, width = {width}, other = {other}, steps = {steps};',
        'fn loss(x: [batch, width], y: [batch, width], w: [width, other], u: [other, width], s: [steps, width], b: [width]) -> [] {',
        *('    ' + x for x in ['var h = x;', *lines, 'return mean(square(h - y));']), '}', ''])


def batch_of(name, random, shapes):
    first, second = np.zeros(shapes[0], F), np.zeros(shapes[1], F)
    for row in range(shapes[0][0]):
        if name == 'mlp':
            for i in range(shapes[0][1]):
                first[row, i] = F((random.next() % 2001 - 1000) / 1000)
            second[row] = int(np.argmax(first[row, :4]))
        elif name == 'transformer':
            t = random.next() % 48
            for i in range(shapes[0][1]):
                first[row, i], t = t, (t * 3 + 7) % 48
                second[row, i] = t
        else:
            second[row] = q = random.next() % 4
            for r in range(16):
                for c in range(16):
                    v = random.next() % 1001 / 2000
                    first[row, 0, r, c] = F(v + 0.5 if q == (r >= 8) * 2 + (c >= 8) else v)
    return first, second


def benchmark(programs, steps, spec):
    """The line that the benchmark prints. The models' sources come from SPEC.md."""
    random, text, sizes = Random(9001), [], dict.fromkeys(('nodes', 'optimized', 'arena', 'unshared', 'agree', 'bad'), 0)

    def prepare(source, skip):
        program = Program(source.encode())
        graph = lower(program, 'loss')
        names = [n[2]['name'] for n in graph.nodes if n[0] == 'input']
        plain = Graph('loss')
        plain.nodes, plain.outputs = list(graph.nodes), list(graph.outputs)
        differentiate(graph, names[skip:])
        sizes['nodes'] += len(graph.nodes)
        best, _ = optimize(graph)
        stages = plan(best)
        found = re.match('plan arena=([0-9]+) unshared=([0-9]+)', stages)
        sizes['optimized'] += len(best.nodes)
        sizes['arena'] += int(found[1])
        sizes['unshared'] += int(found[2])
        return program, plain, best, best.text() + stages, {n[2]['name']: n[3] for n in graph.nodes if n[0] == 'input'}

    def step(graph, values, names, rate):
        out = run(graph, values)
        for name in names:
            values[name] = values[name] - F(rate) * out[f'grad {name}']
        return out['value']

    total = 0.0
    for k in range(programs):
        program, plain, best, stages, shapes = prepare(generated(random), 0)
        text += [tree(program.fns['loss']), stages]
        values = {}
        for name, shape in shapes.items():
            limit = 1 if name in 'xy' else 0.5
            values[name] = fill(shape, random.next(), -limit, limit)
        before, after = float(run(plain, values)['value']), float(run(best, values)['value'])
        sizes['agree'] += abs(before - after) <= 0.001 * max(1, abs(before))
        if k % 8 == 0:
            session = Session()
            session.graph, session.values, session.grads = best, values, list(shapes)
            sizes['bad'] += int(session.command(['check', 'b']).split('bad=')[1])
        for _ in range(3):
            loss = step(best, values, shapes, 0.05)
        total += float(loss)
    losses = []
    for name, limit, rate in (('mlp', 0.3, 0.1), ('transformer', 0.2, 0.1), ('convnet', 0.3, 0.05)):
        source = spec[spec.index(f'**{name}**, `r`'):].split('```text\n')[1].split('```')[0]
        _, _, best, stages, shapes = prepare(source, 2)
        text.append(stages)
        names = list(shapes)
        values = {n: fill(shapes[n], random.next(), -limit, limit) for n in names[2:]}
        for _ in range(steps):
            values[names[0]], values[names[1]] = batch_of(name, random, [shapes[n] for n in names[:2]])
            loss = step(best, values, names[2:], rate)
        losses.append(f'{name}={fixed(loss, 3)}')
    data = ''.join(text).encode()
    checksum = 14695981039346656037
    for byte in data:
        checksum = (checksum ^ byte) * 1099511628211 % 2 ** 64
    counts = ' '.join(f'{k}={v}' for k, v in sizes.items())
    return f'autograd_compiler programs={programs} steps={steps} {counts} generated={total:.2f} {" ".join(losses)} stages={len(data)} checksum={checksum}'


if __name__ == '__main__':
    if '--sums' in sys.argv:
        at = sys.argv.index('--sums')
        SUMS = sys.argv[at + 1]
        del sys.argv[at:at + 2]
    if sys.argv[1] == 'benchmark':
        print(benchmark(int(sys.argv[2]), int(sys.argv[3]), (pathlib.Path(__file__).parent.parent / 'SPEC.md').read_text()))
        sys.exit()
    Session().script(open(sys.argv[1], 'rb').read(), sys.stdout.buffer)
