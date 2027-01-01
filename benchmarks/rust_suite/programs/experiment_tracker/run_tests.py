#!/usr/bin/env python3
"""Run this application's scripts in tests/ and compare the output.

    python3 run_tests.py <binary>...

Scripts whose names differ only in the number after `-` share a directory and
run in that order, as processes that open one store after the other. After the
scripts of a group, every file that they left behind is compared too. What is
expected comes from tests/reference.py, a second program that was written from
SPEC.md. `--write` makes it again.
"""
import hashlib
import itertools
import pathlib
import subprocess
import sys
import tempfile

TESTS = pathlib.Path(__file__).resolve().parent / 'tests'
REFERENCE = [sys.executable, str(TESTS / 'reference.py')]


def groups():
    scripts = sorted(TESTS.glob('*.xt'))
    return itertools.groupby(scripts, lambda path: path.stem.split('-')[0])


def files(work):
    """A line for each file: its hash, size and name."""
    lines = []
    for path in sorted(pathlib.Path(work).rglob('*')):
        if path.is_file():
            data = path.read_bytes()
            name = path.relative_to(work).as_posix()
            lines.append(f'{hashlib.sha256(data).hexdigest()[:16]} {len(data)} {name}\n')
    return ''.join(lines).encode()


def outputs(command):
    """Each expected file with what the program gave."""
    for name, scripts in groups():
        with tempfile.TemporaryDirectory() as work:
            for script in scripts:
                result = subprocess.run([*command, 'script', str(script), work],
                                        capture_output=True, timeout=120)
                status = f'status {result.returncode}\n'.encode()
                yield script.with_suffix('.out'), result.stdout + status, result.stderr
            yield TESTS / f'{name}.files', files(work), b''


def check(binary):
    failed = 0
    for path, got, errors in outputs([binary]):
        expected = path.read_bytes()
        print(f'{"pass" if got == expected else "FAIL"} {binary} {path.name}')
        if got == expected:
            continue
        failed += 1
        print(errors.decode(errors='replace')[-2000:])
        left, right = got.split(b'\n'), expected.split(b'\n')
        for number, (a, b) in enumerate(itertools.zip_longest(left, right), 1):
            if a != b:
                print(f'  line {number}: got {a!r}, expected {b!r}')
                break
    return failed


def main():
    if sys.argv[1:] == ['--write']:
        for path, got, errors in outputs(REFERENCE):
            path.write_bytes(got)
            sys.stderr.buffer.write(errors)
        return
    sys.exit(1 if sum(check(binary) for binary in sys.argv[1:]) else 0)


main()
