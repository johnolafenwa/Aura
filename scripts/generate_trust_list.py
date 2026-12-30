#!/usr/bin/env python3
"""Write the list of trusted standard library functions into the trust page.

Every `@trusted("reason")` marker under the standard library is something a
proof relies on without checking it. The list in `docs/manual/trust.md` comes
from those markers, so the page cannot leave one out.
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path
from typing import List, Optional, Tuple

STD = Path("crates/aura-compiler/std")
PAGE = Path("docs/manual/trust.md")
BEGIN = "<!-- trusted-functions:begin (python3 scripts/generate_trust_list.py) -->"
END = "<!-- trusted-functions:end -->"

MARKER = re.compile(r'^@trusted\("((?:[^"\\]|\\.)*)"\)$')
DEF = re.compile(r"^(?:public )?def (\w+)")
CLASS = re.compile(r"^(?:public )?class (\w+)")
IMPL = re.compile(r"^impl\b.*\bfor (\w+)")

Rows = List[Tuple[str, str]]
Group = List[Tuple[str, Rows]]


def trusted_functions(source: str) -> Rows:
    """Each trusted function of `source` with its reason, in source order."""
    rows: Rows = []
    owner = ""
    reason: Optional[str] = None
    for number, raw in enumerate(source.splitlines(), 1):
        line = raw.strip()
        if raw and not raw[0].isspace() and not line.startswith(("#", "@")):
            named = CLASS.match(line) or IMPL.match(line)
            owner = f"{named.group(1)}." if named else ""
        if line.startswith("@trusted"):
            marker = MARKER.match(line)
            if marker is None or reason is not None:
                raise ValueError(f"line {number}: cannot read this `@trusted` marker")
            reason = re.sub(r"\\(.)", r"\1", marker.group(1))
        elif reason is not None and (function := DEF.match(line)):
            rows.append((owner + function.group(1), reason))
            reason = None
    if reason is not None:
        raise ValueError("a `@trusted` marker has no function")
    return rows


def _group(paths: List[Path]) -> Group:
    modules = []
    for path in sorted(paths):
        try:
            rows = trusted_functions(path.read_text(encoding="utf-8"))
        except ValueError as error:
            raise ValueError(f"{path}: {error}") from error
        if rows:
            modules.append((path.stem, rows))
    return modules


def read_library(root: Path) -> Tuple[Group, Group]:
    """The trusted host functions, then the trusted library functions."""
    std = root / STD
    return _group(list((std / "contracts").glob("*.au"))), _group(list(std.glob("*.au")))


def cell(text: str) -> str:
    """`text` for a table cell. Code spans keep everything but `|`."""
    parts = re.split(r"(`[^`]*`)", text)
    for index in range(0, len(parts), 2):
        for char, entity in (("&", "&amp;"), ("<", "&lt;"), (">", "&gt;"),
                             ("{", "&#123;"), ("}", "&#125;")):
            parts[index] = parts[index].replace(char, entity)
    return "".join(parts).replace("|", r"\|")


def _count(number: int, noun: str) -> str:
    return f"{number} {noun}" + ("" if number == 1 else "s")


def _render_group(heading: str, noun: str, modules: Group) -> List[str]:
    total = sum(len(rows) for _, rows in modules)
    lines = [
        f"### {heading}",
        "",
        f"{_count(total, noun)} in {_count(len(modules), 'module')}.",
        "",
    ]
    for module, rows in modules:
        lines += [f"::: details {module}: {len(rows)}", "", "| Function | Why it is trusted |", "| --- | --- |"]
        lines += [f"| `{name}` | {cell(reason)} |" for name, reason in rows]
        lines += ["", ":::", ""]
    return lines


def render(root: Path) -> str:
    host, library = read_library(root)
    lines = _render_group("Host Functions", "host function", host)
    lines += _render_group("Library Functions Written in Aura", "library function", library)
    return "\n".join(lines).rstrip() + "\n"


def updated_page(root: Path) -> str:
    page = (root / PAGE).read_text(encoding="utf-8")
    before, begin, rest = page.partition(BEGIN)
    _, end, after = rest.partition(END)
    if not begin or not end:
        raise ValueError(f"{PAGE} has no trusted-functions markers")
    return f"{before}{BEGIN}\n\n{render(root)}\n{END}{after}"


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parent.parent)
    args = parser.parse_args(argv)
    expected = updated_page(args.root)
    path = args.root / PAGE
    if args.check:
        if path.read_text(encoding="utf-8") != expected:
            print(f"stale trusted function list in {PAGE}: run python3 scripts/generate_trust_list.py",
                  file=sys.stderr)
            return 1
        print("The trusted function list is current.")
        return 0
    path.write_text(expected, encoding="utf-8")
    print(f"Wrote the trusted function list to {PAGE}.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
