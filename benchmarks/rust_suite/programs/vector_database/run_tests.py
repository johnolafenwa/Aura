#!/usr/bin/env python3
"""Run this application's scripts in tests/ and compare the output.

    python3 run_tests.py <binary>...

Scripts whose names differ only in the number after `-` share a directory and
run in that order, as processes that open one store after the other. The
expected output comes from tests/reference.py, a second program that was
written from SPEC.md. `--write` makes it again.
"""
import itertools
import pathlib
import subprocess
import sys
import tempfile

TESTS = pathlib.Path(__file__).resolve().parent / 'tests'
REFERENCE = [sys.executable, str(TESTS / 'reference.py')]


def groups():
    scripts = sorted(TESTS.glob('*.vql'))
    return itertools.groupby(scripts, lambda path: path.stem.split('-')[0])


def outputs(command):
    """Each script with what it printed and its exit status."""
    for _, scripts in groups():
        with tempfile.TemporaryDirectory() as work:
            for script in scripts:
                yield script, subprocess.run([*command, 'script', str(script), work],
                                             capture_output=True, timeout=120)


def check(binary):
    failed = 0
    for script, result in outputs([binary]):
        expected = script.with_suffix('.out').read_bytes()
        status = 1 if script.stem == 'recovery-5' else 0
        passed = result.returncode == status and result.stdout == expected
        print(f'{"pass" if passed else "FAIL"} {binary} {script.name}')
        if not passed:
            failed += 1
            print(result.stderr.decode(errors='replace')[-2000:])
            got, want = result.stdout.split(b'\n'), expected.split(b'\n')
            for number, (left, right) in enumerate(zip(got + [b''], want + [b'']), 1):
                if left != right:
                    print(f'  line {number}: got {left!r}, expected {right!r}')
                    break
    return failed


def main():
    if sys.argv[1:] == ['--write']:
        for script, result in outputs(REFERENCE):
            script.with_suffix('.out').write_bytes(result.stdout)
        return
    sys.exit(1 if sum(check(binary) for binary in sys.argv[1:]) else 0)


main()
