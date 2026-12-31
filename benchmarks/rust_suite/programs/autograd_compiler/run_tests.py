#!/usr/bin/env python3
"""Run this application's scripts in tests/ and compare the output.

    python3 run_tests.py <binary>...

tests/reference.py wrote the expected output, and tests/check_values.py compares its
numbers with PyTorch.
"""
import pathlib
import subprocess
import sys

TESTS = pathlib.Path(__file__).resolve().parent / 'tests'
SUFFIX = '.tc'


def main():
    failed = 0
    for binary in sys.argv[1:]:
        for script in sorted(TESTS.glob('*' + SUFFIX)):
            result = subprocess.run([binary, 'script', str(script)], capture_output=True, timeout=300)
            expected = script.with_suffix('.out').read_bytes()
            passed = result.returncode == 0 and result.stdout == expected
            print(f'{"pass" if passed else "FAIL"} {binary} {script.name}')
            if not passed:
                failed += 1
                print(result.stderr.decode(errors='replace')[-2000:])
                got, want = result.stdout.split(b'\n'), expected.split(b'\n')
                for number, (left, right) in enumerate(zip(got + [b''], want + [b'']), 1):
                    if left != right:
                        print(f'  line {number}: got {left!r}, expected {right!r}')
                        break
    sys.exit(1 if failed else 0)


main()
