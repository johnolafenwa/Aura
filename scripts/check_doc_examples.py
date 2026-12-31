#!/usr/bin/env python3
"""Compile every Aura code block in the documentation with the current CLI.

A fenced block opened with ```aura must pass `aura check`. Two markers in the
fence itself change that:

- ```aura fragment: a partial snippet that is not meant to compile alone.
  The check fails if the snippet starts compiling, so the marker never goes
  stale.
- ```aura check-fail:AU3004: an example of an error. It must fail with exactly
  that diagnostic code.

The book is written proof first (ADR-0293). Each compiling block in
`docs/book` must also pass `aura verify --strict`: every check proved or
trusted with a reason, and no spec lint. One more marker covers a block that
shows a proof failing on purpose:

- ```aura verify-fail:AU5101: the block compiles, and `aura verify --strict`
  reports exactly that code.

`--verify` (on in CI) runs the verifier on those blocks and on every program
under `examples/`, which must pass at `strict` too, and runs the tests of each
example package that has them; it needs an SMT solver
(`scripts/install-z3.sh`).

There is no manifest, no hash, and no expected output. Prose is never read.
"""

from __future__ import annotations

import argparse
import concurrent.futures
import json
import os
import re
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

# Documentation that may contain Aura code blocks.
SOURCES = (
    "README.md",
    "CONTRIBUTING.md",
    "docs",
    "examples",
    "crates/aura/README.md",
    "crates/aura-compiler/README.md",
    "tools/aura-language-server/README.md",
    "tools/vscode-aura/README.md",
    "tools/vscode-aura/INSTALL.md",
)
EXCLUDED_PARTS = {"node_modules", ".vitepress", "public"}
# Historical design documents keep their original, pre-implementation syntax.
EXCLUDED_FILES = {
    "docs/" + "auro" + "ra_language_proposal.md",
    "docs/ml_systems_support_plan.md",
}

OPENING = re.compile(r"^(?P<indent>[ \t]*)(?P<fence>`{3,})aura(?:[ \t]+(?P<marker>\S+))?[ \t]*$")
EXPECTED_FAILURE = re.compile(r"check-fail:(AU\d{4})")
EXPECTED_PROOF_FAILURE = re.compile(r"verify-fail:(AU\d{4})")
# Documentation whose compiling blocks are verified at `strict`.
PROVED_SOURCES = ("docs/book",)
# Example programs that cannot be verified, with the reason.
UNVERIFIED_EXAMPLES = {
    "examples/freestanding/kernel": "a freestanding kernel with inline assembly; `aura verify --freestanding` covers it",
}
DIAGNOSTIC = re.compile(r"^error\[(AU\d{4})\]:", re.MULTILINE)


@dataclass(frozen=True)
class Example:
    path: Path
    line: int
    marker: str
    source: str

    @property
    def label(self) -> str:
        return f"{self.path.relative_to(ROOT)}:{self.line}"


def markdown_files() -> list[Path]:
    files: list[Path] = []
    for entry in SOURCES:
        path = ROOT / entry
        candidates = [path] if path.is_file() else sorted(path.rglob("*.md"))
        for candidate in candidates:
            relative = candidate.relative_to(ROOT)
            if EXCLUDED_PARTS.intersection(relative.parts):
                continue
            if relative.as_posix() in EXCLUDED_FILES:
                continue
            files.append(candidate)
    return files


def examples(path: Path) -> list[Example]:
    lines = path.read_text(encoding="utf-8").splitlines()
    found: list[Example] = []
    index = 0
    while index < len(lines):
        opening = OPENING.match(lines[index])
        if not opening:
            index += 1
            continue
        indent = opening.group("indent")
        fence = opening.group("fence")
        marker = opening.group("marker") or "check-pass"
        start = index + 1
        end = start
        while end < len(lines) and lines[end].strip() != fence:
            end += 1
        if end == len(lines):
            raise ValueError(f"{path.relative_to(ROOT)}:{index + 1}: unclosed aura fence")
        body = [line[len(indent):] if line.startswith(indent) else line for line in lines[start:end]]
        found.append(Example(path, index + 1, marker, "\n".join(body) + "\n"))
        index = end + 1
    return found


def proved_source(path: Path) -> bool:
    relative = path.relative_to(ROOT).as_posix()
    return any(relative == source or relative.startswith(source + "/") for source in PROVED_SOURCES)


def verify(aura: Path, arguments: list[str], cwd: Path, source: str | None = None) -> tuple[str | None, str]:
    """Run `aura verify --strict` and return the first code that keeps the
    program from passing at `strict` (None when it passes), and its output."""
    try:
        result = subprocess.run(
            [str(aura), "verify", "--strict", "--format", "json", *arguments],
            cwd=cwd,
            input=source,
            text=True,
            capture_output=True,
            timeout=600,
            check=False,
        )
    except subprocess.TimeoutExpired:
        return "timeout", "`aura verify` timed out"
    try:
        report = json.loads(result.stdout)
    except json.JSONDecodeError:
        return "crash", f"`aura verify` exited {result.returncode}\n{result.stderr}"
    files = report.get("files", [report])
    diagnostics = [d for file in files for d in file.get("diagnostics", [])]
    codes = [d["code"] for d in diagnostics if d.get("severity") == "error"]
    counts = report.get("totals", report).get("status_counts", {})
    stopped = counts.get("failed", 0) + counts.get("runtime_checked", 0)
    text = "\n".join(
        f"  {d['code']} line {d['primary_span']['start']['line'] if d.get('primary_span') else '?'}: "
        f"{d['message']} ({'; '.join(d.get('notes', [])[:1])})"
        for d in diagnostics
    )
    if result.returncode == 0 and not stopped and not codes:
        return None, text
    return (codes[0] if codes else "AU5151"), text or result.stderr


def check(aura: Path, example: Example, prove: bool = False) -> str | None:
    if (
        example.marker not in {"check-pass", "fragment"}
        and not EXPECTED_FAILURE.fullmatch(example.marker)
        and not EXPECTED_PROOF_FAILURE.fullmatch(example.marker)
    ):
        return f"{example.label}: unknown marker `{example.marker}`; use `fragment`, `check-fail:AUxxxx` or `verify-fail:AUxxxx`"
    virtual_path = f"{example.path}#line-{example.line}.au"
    try:
        result = subprocess.run(
            [str(aura), "check", "--stdin", virtual_path],
            cwd=example.path.parent,
            input=example.source,
            text=True,
            capture_output=True,
            timeout=30,
            check=False,
        )
    except subprocess.TimeoutExpired:
        return f"{example.label}: `aura check` timed out"
    if result.returncode not in (0, 1):
        return f"{example.label}: `aura check` exited {result.returncode}\n{result.stderr}"
    actual = DIAGNOSTIC.search(result.stderr)
    proof_failure = EXPECTED_PROOF_FAILURE.fullmatch(example.marker)
    if example.marker == "check-pass" or proof_failure:
        if result.returncode != 0:
            return f"{example.label}: example does not compile\n{result.stderr}"
        if not prove or not proved_source(example.path):
            return None
        code, text = verify(aura, ["--stdin", virtual_path], example.path.parent, example.source)
        if proof_failure is None:
            if code is None:
                return None
            return f"{example.label}: example is not proved at `strict` ({code})\n{text}"
        if code == proof_failure.group(1):
            return None
        found = code or "a proof"
        return f"{example.label}: expected `aura verify --strict` to report {proof_failure.group(1)}, found {found}\n{text}"
    if example.marker == "fragment":
        if result.returncode == 1:
            return None
        return f"{example.label}: fragment now compiles; drop the `fragment` marker"
    expected = EXPECTED_FAILURE.fullmatch(example.marker).group(1)
    if result.returncode == 1 and actual and actual.group(1) == expected:
        return None
    found = actual.group(1) if actual else "no error"
    return f"{example.label}: expected error[{expected}], found {found}\n{result.stderr}"


def example_programs() -> list[Path]:
    """Every program under `examples/`: a package directory (one with
    `Aura.toml`, outermost wins) or a loose `.au` file outside any package."""
    root = ROOT / "examples"
    packages = sorted({path.parent for path in root.rglob("Aura.toml")})
    outermost = [p for p in packages if not any(q != p and q in p.parents for q in packages)]
    programs: list[Path] = list(outermost)
    for path in sorted(root.rglob("*.au")):
        if not any(package in path.parents for package in outermost):
            programs.append(path)
    return programs


def check_program(aura: Path, program: Path) -> str | None:
    relative = program.relative_to(ROOT).as_posix()
    if relative in UNVERIFIED_EXAMPLES:
        return None
    code, text = verify(aura, [relative], ROOT)
    if code is not None:
        return f"{relative}: example is not proved at `strict` ({code})\n{text}"
    if (program / "tests").is_dir():
        result = subprocess.run(
            [str(aura), "test", "--timeout-ms", "600000"], cwd=program, capture_output=True, text=True
        )
        if result.returncode:
            return f"{relative}: the package's tests failed\n{result.stdout}{result.stderr}"
    return None


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--aura", help="aura executable (default: $AURA_BIN or target/debug/aura)")
    parser.add_argument("--jobs", type=int, default=min(8, os.cpu_count() or 1))
    parser.add_argument(
        "--verify",
        action="store_true",
        help="also verify book blocks and example programs at `strict` (needs an SMT solver)",
    )
    parser.add_argument("paths", nargs="*", help="limit the check to these Markdown files")
    args = parser.parse_args()

    aura = Path(args.aura or os.environ.get("AURA_BIN") or ROOT / "target" / "debug" / "aura")
    if not aura.is_absolute():
        aura = Path.cwd() / aura
    if not aura.is_file():
        print(f"aura executable not found at {aura}; run `cargo build -p aura`", file=sys.stderr)
        return 2

    files = [Path(p).resolve() for p in args.paths] if args.paths else markdown_files()
    try:
        work = [example for path in files for example in examples(path)]
    except ValueError as error:
        print(error, file=sys.stderr)
        return 1

    with concurrent.futures.ThreadPoolExecutor(max_workers=max(1, args.jobs)) as pool:
        failures = [failure for failure in pool.map(lambda e: check(aura, e, args.verify), work) if failure]
        programs = example_programs() if args.verify and not args.paths else []
        failures += [failure for failure in pool.map(lambda p: check_program(aura, p), programs) if failure]

    for failure in sorted(failures):
        print(failure, file=sys.stderr)
    counts: dict[str, int] = {}
    for example in work:
        kind = example.marker.split(":")[0]
        counts[kind] = counts.get(kind, 0) + 1
    summary = ", ".join(f"{count} {kind}" for kind, count in sorted(counts.items()))
    if programs:
        summary += f"; {len(programs)} example programs verified"
    if failures:
        print(f"{len(failures)} of {len(work)} documentation examples failed ({summary})", file=sys.stderr)
        return 1
    print(f"all {len(work)} documentation examples pass ({summary})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
