#!/usr/bin/env python3
"""Generates Aura programs and checks that each one the checker accepts builds.

The checker, the lowering to MIR, and the MIR validators each hold their own
rules about loans. Where they disagree, `aura check` accepts a program that
`aura build` then refuses, which no hand-written test finds until someone
writes that program. This script writes random functions that lend, match, loop
and leave early over one small set of classes, drops the ones `aura check`
refuses, and builds and runs the rest. It fails when a build is refused, or
when the binary and `aura run` print different lines.

    python3 scripts/generated_programs.py 1 2 3 --aura target/debug/aura

Each seed names one program of `--functions` functions, so a failure repeats
from its seed. A function that fails is written to `--out` on its own.
"""

from __future__ import annotations

import argparse
import random
import re
import subprocess
import sys
import tempfile
from dataclasses import dataclass, field
from pathlib import Path

PRELUDE = """\
LEAST = 3


class Leaf:
    n: int64
    name: str
    opt: int64 | None
    xs: list[int64]
    more: list[int64] | None

    def size(self) -> int64:
        return len(self.xs)

    def bump(mut self, by: int64):
        self.n = (self.n + by) % 1000

    def forget(mut self) -> int64:
        self.opt = None
        self.more = None
        return self.n

    def twin(self) -> Leaf:
        return make_leaf(self.n % 10)


class Kept:
    leaf: Leaf
    leaves: list[Leaf]


enum Kind:
    Whole(values: list[int64])
    Text(text: str)
    Held(leaf: Leaf)
    Empty


class Node:
    leaf: Leaf
    kind: Kind
    leaves: list[Leaf]
    by: dict[str, Leaf]
    maybe: Leaf | None
    pair: (int64, str)


def give(leaf: Leaf, n: int64) -> Result[int64, str]:
    if (leaf.n + n) % 5 == 0:
        return Result.Err(leaf.name.clone())
    return Result.Ok(leaf.n)


def touch(leaf: mut Leaf, n: int64) -> int64:
    leaf.n = (leaf.n + n) % 1000
    return leaf.n


def mix(leaf: mut Leaf, other: Leaf) -> int64:
    leaf.n = (leaf.n + other.n) % 1000
    return leaf.n


def push(xs: mut list[int64], n: int64) -> int64:
    if len(xs) < 6:
        xs.append(n % 100)
    return len(xs)


def grow(leaves: mut list[Leaf], n: int64) -> int64:
    if len(leaves) < 4:
        leaves.append(make_leaf(n % 10))
    return len(leaves)


def total(xs: list[int64]) -> int64:
    return sum(xs) % 1000


def make_leaf(i: int64) -> Leaf:
    return Leaf(n=i, name=f"l{i}", opt=None if i % 2 == 0 else i, xs=[i, i + 1], more=None if i % 3 == 0 else [i, 7])


def make_kind(i: int64) -> Kind:
    if i % 4 == 0:
        return Kind.Whole([i, 2])
    if i % 4 == 1:
        return Kind.Text(f"t{i}")
    if i % 4 == 2:
        return Kind.Held(make_leaf(i))
    return Kind.Empty


def make_node(i: int64) -> Node:
    return Node(leaf=make_leaf(i), kind=make_kind(i), leaves=[make_leaf(i + 1), make_leaf(i + 2)], by={"a": make_leaf(i + 3), "b": make_leaf(i + 4)}, maybe=None if i % 3 == 0 else make_leaf(i + 5), pair=(i, "p"))


def show(result: Result[int64, str]):
    match result:
        case Result.Ok(n):
            print(n)
        case Result.Err(text):
            print(text)
"""

# The fields a place expression can go through, by the type it has so far.
FIELDS = {
    "Node": [
        ("leaf", "Leaf"),
        ("kind", "Kind"),
        ("leaves", "list[Leaf]"),
        ("by", "dict[Leaf]"),
        ("maybe", "Leaf?"),
        ("leaf", "Leaf"),
    ],
    "Leaf": [("n", "int"), ("name", "str"), ("opt", "int?"), ("xs", "list[int]"), ("more", "list[int]?")],
}
MAX_STEPS = 3
MAX_DEPTH = 4


@dataclass(frozen=True)
class Name:
    text: str
    type: str
    mutable: bool


class Function:
    """One random function, and the function that calls it."""

    def __init__(self, number: int, random_source: random.Random) -> None:
        self.number = number
        self.random = random_source
        self.lines: list[str] = []
        self.names = 0
        self.loops = 0
        self.budget = self.random.randint(4, 14)
        self.fails = self.random.random() < 0.5
        self.mutable = self.random.random() < 0.6
        self.body()

    # Expressions.

    def places(self, scope: list[Name], wanted: str, mutable: bool) -> list[str]:
        found = []
        work = [(name.text, name.type, name.mutable, 0) for name in scope]
        while work:
            text, kind, can_change, steps = work.pop()
            if kind == wanted and (can_change or not mutable):
                found.append(text)
            if steps == MAX_STEPS:
                continue
            for name, held in FIELDS.get(kind, []):
                work.append((f"{text}.{name}", held, can_change, steps + 1))
            if kind in ("list[Leaf]", "list[Node]"):
                item = f"{text}[{self.index(scope)}]"
                work.append((item, kind[5:-1], can_change, steps + 1))
            elif kind == "dict[Leaf]":
                key = self.random.choice("ab")
                work.append((f'{text}["{key}"]', "Leaf", can_change, steps + 1))
        return found

    def index(self, scope: list[Name]) -> str:
        integers = [name.text for name in scope if name.type == "int"]
        computed = f"{self.random.choice(integers)} % 2"
        return self.random.choice(["0", "1", "0", "1", computed])

    def place(self, scope: list[Name], wanted: str, mutable: bool = False) -> str | None:
        found = self.places(scope, wanted, mutable)
        return self.random.choice(found) if found else None

    def number_value(self, scope: list[Name]) -> str:
        def place(kind: str) -> str | None:
            return self.place(scope, kind)

        choice = self.random.random()
        if choice < 0.15:
            return str(self.random.randint(0, 9))
        if choice < 0.30:
            return f"len({place('list[int]')})"
        if choice < 0.40:
            return f"total({place('list[int]')})"
        if choice < 0.50:
            return f"{place('Leaf')}.size()"
        if choice < 0.60 and self.fails:
            return f"(try give({place('Leaf')}, {self.number_value(scope[:3])}))"
        if choice < 0.66:
            other = self.random.randint(0, 9)
            return f"({place('int')} if {self.condition(scope)} else {other})"
        if choice < 0.70:
            return f"len({place('str')})"
        if choice < 0.74:
            return f"sum([v % 7 for v in {place('list[int]')}])"
        if choice < 0.77:
            return f"len({place('list[int]')}.filter(lambda v: v > LEAST))"
        changed = self.place(scope, "list[int]", mutable=True)
        if choice < 0.82 and changed:
            # An element read, then a call that changes a list.
            first = self.random.choice([f"{place('Leaf')}.size()", f"{changed}[0]"])
            change = f"push({changed}, {self.random.randint(0, 9)})"
            if self.random.random() < 0.4:
                change = f"({change} if {self.condition(scope)} else 0)"
            return f"({first} + {change})"
        return place("int") or "0"

    def condition(self, scope: list[Name]) -> str:
        choice = self.random.random()
        if choice < 0.25:
            return self.random.choice(["flag", "not flag"])
        if choice < 0.40:
            return f'{self.place(scope, "str")} == "l{self.random.randint(0, 5)}"'
        if choice < 0.50:
            return f"{self.place(scope, 'Leaf?')} is None"
        if choice < 0.60:
            # The right operand uses what the left one proved.
            kind, use = self.random.choice([("Leaf?", ".size() > 2"), ("int?", " > 2")])
            place = self.place(scope, kind)
            forgotten = self.place(scope, "Leaf", mutable=True)
            if place and forgotten and self.random.random() < 0.3:
                # A call that may end the proof.
                return f"({place} is not None and {forgotten}.forget() > 2)"
            if place and "[" not in place:
                return self.random.choice(
                    [
                        f"({place} is not None and {place}{use})",
                        f"({place} is None or {place}{use})",
                    ]
                )
        divisor, rest = self.random.randint(2, 4), self.random.randint(0, 1)
        return f"{self.place(scope, 'int')} % {divisor} == {rest}"

    # Statements.

    def emit(self, indent: int, text: str) -> None:
        self.lines.append("    " * indent + text)

    def new_name(self) -> str:
        self.names += 1
        first = self.random.choice("abcdefghkmpqrsuvwxyz")
        return first + self.random.choice(["", "a", "z", "q"]) + str(self.names)

    def body(self) -> None:
        scope = [
            Name("node", "Node", self.mutable),
            Name("nodes", "list[Node]", self.mutable),
            Name("n", "int", False),
            Name("t", "int", False),
        ]
        for _ in range(self.random.randint(3, 7)):
            self.statement(scope, 1, 0)
        self.emit(1, self.leave())

    def leave(self) -> str:
        return "return Result.Ok(t)" if self.fails else "return t"

    def block(self, scope: list[Name], indent: int, depth: int) -> None:
        scope = list(scope)
        before = len(self.lines)
        for _ in range(self.random.randint(1, 3)):
            if self.statement(scope, indent, depth):
                break
        if len(self.lines) == before:
            self.emit(indent, "pass")

    def statement(self, scope: list[Name], indent: int, depth: int) -> bool:
        """Writes one statement. True when nothing may follow it."""
        self.budget -= 1
        choice = self.random.random()
        if self.budget < 0 or depth > MAX_DEPTH:
            choice *= 0.36
        if choice < 0.04:
            self.give_away(scope, indent)
        elif choice < 0.16:
            self.emit(indent, f"t = (t + {self.number_value(scope)}) % 1000")
        elif choice < 0.20:
            self.emit(indent, f"print({self.place(scope, 'str')})")
        elif choice < 0.36:
            self.change(scope, indent)
        elif choice < 0.39:
            if depth > 0:
                self.emit(indent, self.leave())
                return True
        elif choice < 0.42:
            if self.loops:
                self.emit(indent, self.random.choice(["break", "continue"]))
                return True
        elif choice < 0.47:
            self.bind(scope, indent)
        elif choice < 0.58:
            self.view(scope, indent)
        elif choice < 0.70:
            self.conditional(scope, indent, depth)
        elif choice < 0.83:
            self.match(scope, indent, depth)
        else:
            self.loop(scope, indent, depth)
        return False

    def change(self, scope: list[Name], indent: int) -> None:
        kind, *writes = self.random.choice(
            [
                ("int", "{place} = {value}"),
                ("int", "{place} += {value} % 9"),
                ("list[int]", "t += push({place}, {value})"),
                ("list[int]", "{place}[0] = {value}", "{place}[1] += {value} % 9"),
                ("list[int]", "{place}[0] = {changed}.forget()"),
                ("Leaf", "t += touch({place}, {value})", "{place}.bump({value})"),
                ("Leaf", "t += mix({place}, {leaf})"),
                (
                    "Leaf",
                    "t += mix({place}, {place}.twin())",
                    "t += touch({place}, {place}.size())",
                ),
                ("Leaf", "{place} = make_leaf(t)"),
                ("Leaf", "t += {place}.forget()", "{place}.n = {place}.forget() % 5"),
                ("list[Leaf]", "t += grow({place}, {value})"),
                ("Kind", "{place} = make_kind(t % 5)"),
                ("int?", "{place} = None", "{place} = {value}"),
            ]
        )
        place = self.place(scope, kind, mutable=True)
        if place:
            write = self.random.choice(writes)
            values = {
                "value": self.number_value(scope),
                "leaf": self.place(scope, "Leaf"),
                "changed": self.place(scope, "Leaf", mutable=True),
            }
            self.emit(indent, write.format(place=place, **values))

    def give_away(self, scope: list[Name], indent: int) -> None:
        """Moves a list into a value beside one made from its element."""
        owned, made, kept = self.new_name(), self.new_name(), self.new_name()
        value = self.number_value(scope)
        self.emit(indent, f"mut {owned} = [make_leaf({value}), make_leaf(2)]")
        leaf = self.random.choice(
            ["{0}[0].twin()", "make_leaf({0}[1].n)", "make_leaf({0}[0].size())"]
        )
        number = self.random.choice(
            ["{0}[0].size()", "touch({0}[1], 3)", "push({0}[0].xs, {0}[1].n)"]
        )
        leaf, number = leaf.format(owned), number.format(owned)
        write, used = self.random.choice(
            [
                (f"{made}, {kept} = ({leaf}, {owned})", f"{made}.n + len({kept})"),
                (f"{made}, {kept} = ({number}, {owned})", f"{made} + {kept}[0].n"),
                (
                    f"{kept} = Kept({leaf}, {owned})",
                    f"{kept}.leaf.n + len({kept}.leaves)",
                ),
                (f"{kept} = Kept(leaf={leaf}, leaves={owned})", f"{kept}.leaves[1].n"),
                (f"{kept} = [[{leaf}], {owned}]", f"{kept}[0][0].n + len({kept}[1])"),
            ]
        )
        self.emit(indent, write)
        self.emit(indent, f"t = (t + {used}) % 1000")

    def view(self, scope: list[Name], indent: int) -> None:
        kind = self.random.choice(
            ["Leaf", "Leaf", "Node", "Kind", "list[int]", "list[Leaf]", "Leaf?", "int?"]
        )
        mutable = self.random.random() < 0.3
        place = self.place(scope, kind, mutable)
        if place:
            name = self.new_name()
            self.emit(indent, f"view {'mut ' if mutable else ''}{name} = {place}")
            scope.append(Name(name, kind, mutable))

    def bind(self, scope: list[Name], indent: int) -> None:
        """A local that shares a field of a place the function only reads."""
        kind = self.random.choice(["Leaf", "Leaf?", "list[int]", "list[int]?", "str", "Node"])
        shared = [name for name in scope if not name.mutable]
        place = self.place(shared, kind)
        if not place:
            return
        name = self.new_name()
        self.emit(indent, f"{name} = {place}")
        scope.append(Name(name, kind, False))
        if kind.endswith("?") and self.loops and self.random.random() < 0.5:
            self.emit(indent, f"if {name} is None:")
            self.emit(indent + 1, "continue")
            scope.append(Name(name, kind[:-1], False))

    def conditional(self, scope: list[Name], indent: int, depth: int) -> None:
        inner = scope
        test = self.condition(scope)
        kind = self.random.choice(["Leaf?", "int?", "list[int]?"])
        mutable = self.random.random() < 0.5
        place = self.place(scope, kind, mutable)
        # A test proves a named place, not a selected element.
        if place and "[" not in place and self.random.random() < 0.35:
            test = f"{place} is not None"
            inner = [*scope, Name(place, kind[:-1], mutable)]
        self.emit(indent, f"if {test}:")
        self.block(inner, indent + 1, depth + 1)
        if self.random.random() < 0.2:
            self.emit(indent, f"elif {self.condition(scope)}:")
            self.block(scope, indent + 1, depth + 1)
        if self.random.random() < 0.5:
            self.emit(indent, "else:")
            self.block(scope, indent + 1, depth + 1)

    def match(self, scope: list[Name], indent: int, depth: int) -> None:
        kind = self.random.choice(["Kind", "Kind", "Leaf?", "int?"])
        mutable = self.random.random() < 0.3
        place = self.place(scope, kind, mutable)
        if not place:
            return
        self.emit(indent, f"match {'mut ' if mutable else ''}{place}:")
        if kind == "Kind":
            arms = [("Whole", "list[int]"), ("Text", "str"), ("Held", "Leaf")]
            self.random.shuffle(arms)
            arms = arms[: self.random.randint(1, 3)]
            for variant, held in arms:
                name = self.new_name()
                self.emit(indent + 1, f"case Kind.{variant}({name}):")
                bound = Name(name, held, mutable and held != "str")
                self.block([*scope, bound], indent + 2, depth + 1)
            # Three arms cover the enum and need no other.
            if len(arms) == 3 and self.random.random() < 0.7:
                return
            self.emit(indent + 1, "case _:")
        else:
            name = self.new_name()
            member = "Leaf" if kind == "Leaf?" else "int64"
            self.emit(indent + 1, f"case {member} as {name}:")
            self.block([*scope, Name(name, kind[:-1], mutable)], indent + 2, depth + 1)
            self.emit(indent + 1, "case None:")
        self.block(scope, indent + 2, depth + 1)

    def nested_loops(self, scope: list[Name], indent: int, depth: int) -> None:
        """`mut` loops in each other, and a use of a field beside the one held."""
        place = self.place(scope, "list[Node]", mutable=True)
        if not place:
            return
        node, leaf, number = self.new_name(), self.new_name(), self.new_name()
        self.emit(indent, f"for {node} in mut {place}:")
        self.emit(indent + 1, f"for {leaf} in mut {node}.leaves:")
        inner = [*scope, Name(node, "Node", True), Name(leaf, "Leaf", True)]
        uses = [
            f"{leaf}.n += {node}.leaf.xs.len()",
            f"{leaf}.n += len({node}.leaf.xs)",
            f"{node}.leaf.n = ({node}.leaf.n + {leaf}.n) % 1000",
            f"t += push({node}.leaf.xs, {leaf}.n)",
            f"t += mix({leaf}, {node}.leaf)",
            f"{node}.kind = make_kind({leaf}.n % 5)",
        ]
        numbers = [
            f"{number} += {node}.leaf.xs.len() + {leaf}.n",
            f"{leaf}.n = ({leaf}.n + {number}) % 1000",
            f"{node}.leaf.n = ({number} + t) % 1000",
        ]
        self.loops += 1
        self.emit(indent + 2, self.random.choice(uses))
        if self.random.random() < 0.5:
            self.emit(indent + 2, f"for {number} in mut {leaf}.xs:")
            self.emit(indent + 3, self.random.choice(numbers))
        # Most random statements name what the loops hold, which the checker
        # refuses.
        if self.random.random() < 0.4:
            self.block(inner, indent + 2, depth + 2)
        self.loops -= 1

    def loop(self, scope: list[Name], indent: int, depth: int) -> None:
        if self.random.random() < 0.25:
            self.nested_loops(scope, indent, depth)
            return
        name = self.new_name()
        choice = self.random.random()
        bound = [Name(name, "int", False)]
        if choice < 0.30:
            header = f"for {name} in range({self.random.randint(1, 3)}):"
        elif choice < 0.45:
            header = f"for {name} in range({self.place(scope, 'Leaf')}.size()):"
        elif choice < 0.80:
            kind = self.random.choice(["list[Leaf]", "list[Leaf]", "list[int]", "list[Node]"])
            mutable = kind != "list[int]" and self.random.random() < 0.3
            place = self.place(scope, kind, mutable)
            if not place:
                return
            header = f"for {name} in {'mut ' if mutable else ''}{place}:"
            bound = [Name(name, kind[5:-1], mutable)]
        else:
            place = self.place(scope, "dict[Leaf]")
            header = f"for {name}, {name}v in {place}.items():"
            bound = [Name(name, "str", False), Name(f"{name}v", "Leaf", False)]
        self.emit(indent, header)
        self.loops += 1
        self.block([*scope, *bound], indent + 1, depth + 1)
        self.loops -= 1

    # The text of the function.

    def source(self) -> str:
        mode = "mut " if self.mutable else ""
        result = "Result[int64, str]" if self.fails else "int64"
        lines = [
            f"def f{self.number}(node: {mode}Node, nodes: {mode}list[Node], "
            f"n: int64, flag: bool) -> {result}:",
            "    mut t = n",
            *self.lines,
            "",
            "",
            f"def run{self.number}():",
            f'    print("f{self.number}")',
            "    mut nodes = [make_node(3), make_node(4)]",
            "    mut node = make_node(2)",
        ]
        for n, flag in enumerate(["true", "false", "true"]):
            call = f"f{self.number}(node, nodes, {n}, {flag})"
            lines.append(f"    show({call})" if self.fails else f"    print({call})")
        lines.append(
            "    print((node.leaf.n, node.leaves[0].n, nodes[1].leaf.n, len(node.leaf.xs)))"
        )
        return "\n".join(lines) + "\n"


@dataclass
class Program:
    """Functions in one file, and the lines each of them takes."""

    functions: list[Function]
    text: str = ""
    owners: dict[int, Function] = field(default_factory=dict)

    def __post_init__(self) -> None:
        self.text = PRELUDE
        for function in self.functions:
            first = self.text.count("\n") + 1
            self.text += "\n\n" + function.source()
            for line in range(first, self.text.count("\n") + 1):
                self.owners[line] = function
        calls = "".join(f"    run{function.number}()\n" for function in self.functions)
        self.text += "\n\ndef main():\n" + (calls or "    pass\n")


def generate(seed: int, count: int) -> list[Function]:
    source = random.Random(seed)
    return [Function(number, source) for number in range(count)]


def refused_functions(output: str, program: Program) -> dict[int, str]:
    """The functions `aura check` reports errors in, with the first error."""
    refused: dict[int, str] = {}
    for found in re.finditer(r"^(error\[\w+\]: .*)\n +--> .*?:(\d+):\d+$", output, re.MULTILINE):
        owner = program.owners.get(int(found[2]))
        if owner is not None:
            refused.setdefault(owner.number, found[1])
    return refused


def printed(output: str) -> dict[int, str]:
    """What each function printed, by its number."""
    parts = re.split(r"^f(\d+)\n", output, flags=re.MULTILINE)
    return {int(number): text for number, text in zip(parts[1::2], parts[2::2])}


class Checker:
    def __init__(self, aura: str, out: Path, build_arguments: list[str], timeout: float) -> None:
        self.aura = aura
        self.out = out
        self.build_arguments = build_arguments
        self.timeout = timeout
        self.failures: list[str] = []

    def run(self, *command: str) -> tuple[int, str, str]:
        try:
            done = subprocess.run(
                command,
                capture_output=True,
                text=True,
                timeout=self.timeout,
                check=False,
            )
        except subprocess.TimeoutExpired:
            return -1, "", f"error: no answer in {self.timeout:g} s"
        return done.returncode, done.stdout, done.stderr

    def fail(self, seed: int, function: Function | None, reason: str) -> None:
        where = f"seed {seed}"
        if function is not None:
            path = self.out / f"seed_{seed}_f{function.number}.au"
            path.write_text(Program([function]).text, encoding="utf-8")
            where = str(path)
        self.failures.append(f"{where}: {reason}")
        print(f"  {where}: {reason}", flush=True)

    def build(self, functions: list[Function], path: Path, binary: Path) -> str | None:
        """Builds `functions`, and gives the error when that fails."""
        path.write_text(Program(functions).text, encoding="utf-8")
        command = [
            "build",
            "--no-verify",
            *self.build_arguments,
            str(path),
            "-o",
            str(binary),
        ]
        code, output, errors = self.run(self.aura, *command)
        if code == 0:
            return None
        found = re.search(r"^error.*", output + errors, re.MULTILINE)
        return found[0] if found else f"exit code {code}"

    def check(self, seed: int, count: int) -> None:
        kept = generate(seed, count)
        path = self.out / f"seed_{seed}.au"
        binary = self.out / f"seed_{seed}.bin"
        while True:
            program = Program(kept)
            path.write_text(program.text, encoding="utf-8")
            code, output, errors = self.run(self.aura, "check", str(path))
            if code == 0:
                break
            refused = refused_functions(output + errors, program)
            if not refused:
                self.fail(seed, None, f"`aura check` failed: {(output + errors)[-300:]}")
                return
            kept = [function for function in kept if function.number not in refused]
        print(
            f"seed {seed}: {len(kept)} of {count} functions pass `aura check`",
            flush=True,
        )

        if self.build(kept, path, binary) is not None:
            # An error need not name a function, so each is built alone.
            sound = []
            for function in kept:
                error = self.build([function], path, binary)
                if error is None:
                    sound.append(function)
                else:
                    self.fail(seed, function, f"`aura build` refused it: {error}")
            if len(sound) == len(kept):
                self.fail(seed, None, "the functions build alone, but not in one program")
                return
            kept = sound
            if self.build(kept, path, binary) is not None:
                self.fail(seed, None, "the functions left do not build in one program")
                return
        _, interpreted, _ = self.run(self.aura, "run", str(path))
        code, native, errors = self.run(str(binary))
        expected, actual = printed(interpreted), printed(native)
        for function in kept:
            if expected.get(function.number) != actual.get(function.number):
                self.fail(seed, function, "the binary and `aura run` print different lines")
                break
        if code != 0:
            started = [function for function in kept if function.number in actual]
            last = started[-1] if started else None
            self.fail(seed, last, f"the binary ended with code {code}: {errors[-300:]}")


def main(arguments: list[str]) -> int:
    parser = argparse.ArgumentParser(description=(__doc__ or "").split("\n\n", maxsplit=1)[0])
    parser.add_argument("seeds", nargs="+", type=int)
    parser.add_argument("--aura", default="target/debug/aura", help="the compiler to test")
    parser.add_argument("--functions", type=int, default=30, help="functions in each program")
    parser.add_argument("--out", type=Path, help="where programs are written")
    parser.add_argument("--optimized", action="store_true", help="build without `--dev`")
    parser.add_argument("--timeout", type=float, default=120, help="seconds one command may take")
    options = parser.parse_args(arguments)

    with tempfile.TemporaryDirectory(prefix="aura-generated-") as scratch:
        out = options.out or Path(scratch)
        out.mkdir(parents=True, exist_ok=True)
        checker = Checker(
            options.aura, out, [] if options.optimized else ["--dev"], options.timeout
        )
        for seed in options.seeds:
            checker.check(seed, options.functions)
    if checker.failures:
        print(
            f"{len(checker.failures)} failures; pass `--out` to keep the programs",
            file=sys.stderr,
        )
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
