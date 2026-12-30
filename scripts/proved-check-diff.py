#!/usr/bin/env python3
"""Compare two native builds and MIR, with default verification enabled."""

import argparse
from collections import Counter
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory

if __name__ == "__main__":
    from proved_check_cases import cases
else:
    from scripts.proved_check_cases import cases

ROOT = Path(__file__).resolve().parents[1]
FIXTURES = ROOT / "crates/aura-compiler/tests/fixtures/run-pass"
EXE = ".exe" if os.name == "nt" else ""
# Only these exact diagnostics from the removal build are expected.
# A skipped fixture, a different error and an unexpected pass all fail.
# Record a compiler finding here, by program, until it is fixed:
# program -> (finding, the one error line the removal build prints).
EXPECTED_REMOVAL_ERRORS = {}
# program -> (finding, bytes of the checked output, what removal prints instead).
EXPECTED_STDOUT = {}
SAMPLE = {
    "fixture": ("refinements_signature.au", "owned_list_string_slices.au",
                "for_invariants_at_loop_end.au", "verified_shared_state.au",
                "verified_float_ranges.au", "verified_tensor_metadata.au",
                "shared_contract_recovery.au"),
    "example": ("tooling/contract_examples.au", "collections/slices.au",
                "basics/numbers.au", "concurrency/shared_contracts.au",
                "numbers/tensor_metadata.au", "numbers/float_ranges.au"),
}


def corpus(tmp, sample):
    # Even an offline verify may update Aura.lock. Preserve the relative
    # paths of workspace members and local dependencies in a private copy.
    examples = shutil.copytree(ROOT / "examples", tmp / "examples",
                               ignore=shutil.ignore_patterns(".aura", "target"))
    for kind, folder, pattern in (("fixture", FIXTURES, "*.au"),
                                  ("example", examples, "**/*.au")):
        paths = ([folder / name for name in SAMPLE[kind]] if sample
                 else sorted(folder.glob(pattern)))
        for path in paths:
            yield kind, path
    for name, source in cases():
        path = tmp / f"{name}.au"
        with path.open("x", encoding="utf-8") as file:
            file.write(source)
        yield "generated", path


def run(*args, cwd=ROOT, single_worker=False):
    # Exercise the streaming agent's local mock even on a configured machine.
    env = os.environ.copy()
    if single_worker:
        env["AURA_WORKERS"] = "1"
    env.pop("ANTHROPIC_API_KEY", None)
    env.pop("RAYLIB_DEMO_SHOT", None)
    env["RAYLIB_DEMO_FRAMES"] = "2"
    # The stable sort fixture alone can take nine minutes to compile with
    # check removal. Keep a shorter watchdog for the program itself.
    timeout = 1800 if len(args) > 1 and args[1] in ("build", "verify") else 180
    return subprocess.run(args, cwd=cwd, capture_output=True, stdin=subprocess.DEVNULL,
                          env=env, timeout=timeout)


def execute(*args, single_worker=False):
    # Each run starts with the same files, including the manifest read by
    # the file I/O examples. Keep generated images and databases private.
    with TemporaryDirectory() as tmp:
        shutil.copyfile(ROOT / "Cargo.toml", Path(tmp) / "Cargo.toml")
        return observe(run(*args, cwd=tmp, single_worker=single_worker))


def observe(process):
    trap = re.search(rb"^error\[(AU4\d{3})\]", process.stderr, re.MULTILINE)
    return {"stdout": process.stdout,
            "exit": process.returncode, "trap": trap[1].decode() if trap else None}


def compare(baseline, other):
    differences = {}
    for field, left in baseline.items():
        right = other[field]
        if left != right:
            if field == "stdout":
                offset = next((i for i, (a, b) in enumerate(zip(left, right)) if a != b),
                              min(len(left), len(right)))
                left, right = left[offset:offset+32], right[offset:offset+32]
                differences[field] = f"byte {offset}: {left!r} -> {right!r}"
            else:
                differences[field] = f"{left} -> {right}"
    return differences


def check(aura, kind, path, source_root=ROOT):
    row = {"program": path.name if kind == "generated" else
           os.path.relpath(path, source_root).replace(os.sep, "/"), "kind": kind, "status": "failed"}
    program = row["program"]
    build_failure = EXPECTED_REMOVAL_ERRORS.get(program)
    output_failure = EXPECTED_STDOUT.get(program)
    known = build_failure or output_failure
    if program.startswith("examples/freestanding/"):
        return dict(row, status="skipped", reason="needs a freestanding target")
    if program.startswith("examples/packages/raylib/") and not os.getenv("AURA_DIFF_RAYLIB"):
        return dict(row, status="skipped", reason="needs raylib and a display")
    if os.name == "nt" and program in {
        "examples/io/unix_tls_roundtrip.au", "examples/packages/sqlite_notes/src/main.au"
    }:
        return dict(row, status="skipped", reason="needs a Unix socket or system SQLite")
    stage = "verify"
    try:
        response = run(aura, "verify", "--format", "json", "--offline", path)
        if response.returncode not in (0, 1) or not response.stdout:
            raise ValueError(response.stderr[:512].decode(errors="replace"))
        report = json.loads(response.stdout)
        if report["schema_version"] != 2:
            raise ValueError("expected verification schema 2")
        row["proved"] = report["proved"]
        # Exit 1 includes runtime-checked operations. Only failed functions
        # prevent a build at the default verification level.
        reason = None
        if any(fn["status"] == "failed" for fn in report["function_statuses"]):
            reason = "failed function"
        elif not row["proved"] and kind != "example":
            reason = "no proved checks"
        if reason:
            return dict(row, status="failed" if known or kind == "generated" else "skipped", reason=reason)
        with TemporaryDirectory() as tmp:
            paths = []
            for label, flags in [("checked", ["--keep-proved-checks"]),
                                 ("removed", ["--remove-proved-checks"])]:
                stage = f"build {label}"
                binary = Path(tmp) / (label + EXE)
                paths.append(binary)
                build = run(aura, "build", *flags, "--offline", "-o", binary, path)
                if build.returncode:
                    if build_failure and label == "removed" and build.returncode == 1:
                        finding, diagnostic = build_failure
                        errors = [line for line in build.stderr.splitlines()
                                  if line.startswith(b"error")]
                        if errors == [diagnostic]:
                            return dict(row, status="expected failure", finding=finding,
                                        error=f"{stage}: {diagnostic.decode()}")
                    if (kind == "example" and label == "checked" and
                            b"requires a `main` function or top-level script" in build.stderr):
                        return dict(row, status="skipped", reason="support module")
                    raise ValueError(build.stderr[:512].decode(errors="replace"))
                if label == "removed":
                    count = re.search(rb"(\d+) checks proved and removed", build.stderr)
                    row["removed"] = int(count[1]) if count else 0
            # Only this example prints two tasks' intentionally unspecified
            # interleaving. Use one cooperative worker and compare every byte.
            single = program == "examples/concurrency/yield_now.au"
            stage = "checked"
            baseline = execute(paths[0], single_worker=single)
            stage = "removed"
            removed = execute(paths[1], single_worker=single)
            stage = "mir"
            mir = execute(aura, "run", "--backend", "mir", "--offline", path, single_worker=single)
            delta = {}
            for label, observation in [("removed", removed), ("mir", mir)]:
                differences = compare(baseline, observation)
                if differences:
                    delta[label] = differences
            if delta:
                if output_failure:
                    finding, before, after = output_failure
                    expected = path.with_suffix(".stdout").read_bytes().replace(b"\r\n", b"\n")
                    checked = {"stdout": expected, "exit": 0, "trap": None}
                    if (baseline == mir == checked and expected.count(before) == 1 and
                            removed == dict(checked, stdout=expected.replace(before, after))):
                        return dict(row, status="expected failure", finding=finding, diff=delta)
                return dict(row, diff=delta)
            expected = {"trap_zero.au": "AU4004", "trap_overflow.au": "AU4002",
                        "trap_requires.au": "AU4009"}
            if kind == "generated" and baseline["trap"] != expected.get(path.name):
                raise ValueError(f"expected trap {expected.get(path.name)}, got {baseline['trap']}")
            if baseline["exit"] < 0:
                raise ValueError(f"all three runs crashed with {baseline['exit']}")
            if known:
                raise ValueError(f"unexpected pass for {known[0]}")
            return dict(row, status="passed", trap=baseline["trap"])
    except (ValueError, KeyError, TypeError, OSError, subprocess.TimeoutExpired) as error:
        return dict(row, error=f"{stage}: {error}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sample", action="store_true", help="run the pull request sample")
    parser.add_argument("--aura", type=Path, default=ROOT / "target/debug" / ("aura" + EXE))
    parser.add_argument("--report", type=Path, default=Path("proved-check-diff.jsonl"))
    args = parser.parse_args()
    aura = args.aura.resolve()
    if not aura.is_file():
        parser.error(f"compiler not found: {aura}")
    counts = Counter()
    removed = 0
    with TemporaryDirectory() as tmp, args.report.open("w", encoding="utf-8") as report:
        for kind, path in corpus(Path(tmp), args.sample):
            row = check(aura, kind, path, Path(tmp) if kind == "example" else ROOT)
            if args.sample and row["status"] == "skipped":
                row["status"] = "failed"
            counts[row["status"]] += 1
            if row["status"] == "passed":
                removed += row["removed"]
            if row["status"] == "failed":
                print(json.dumps(row), file=sys.stderr, flush=True)
            print(json.dumps(row), file=report, flush=True)
    summary = f"{dict(counts)}, {removed} checks removed"
    print(summary)
    if os.getenv("GITHUB_ACTIONS"):
        # Shown on the run's page, so the tally outlives the report file.
        print(f"::notice title=Proved check comparison::{summary}")
    if not removed:
        print("No removed checks exercised", file=sys.stderr)
    return int(bool(counts["failed"]) or not removed)


if __name__ == "__main__":
    sys.exit(main())
