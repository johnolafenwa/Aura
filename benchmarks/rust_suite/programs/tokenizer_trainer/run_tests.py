#!/usr/bin/env python3
"""Run this application's scripts in tests/ and compare the output.

    python3 run_tests.py <binary>...
    python3 run_tests.py --hf <python with tokenizers> <binary>...

With `--hf`, each binary is also checked against Hugging Face `tokenizers`
by tests/hf_check.py.
"""
import pathlib
import shutil
import subprocess
import sys
import tempfile

TESTS = pathlib.Path(__file__).resolve().parent / 'tests'
SUFFIX = '.script'


def main():
    arguments = sys.argv[1:]
    python = None
    if len(arguments) >= 2 and arguments[0] == '--hf':
        python, arguments = arguments[1], arguments[2:]
    failed = 0
    for binary in arguments:
        for script in sorted(TESTS.glob('*' + SUFFIX)):
            with tempfile.TemporaryDirectory() as work:
                for data in [*TESTS.glob('*.jsonl'), *TESTS.glob('*.json')]:
                    shutil.copy(data, work)
                result = subprocess.run([binary, 'script', str(script), work],
                                        capture_output=True, timeout=120)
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
        if python is not None:
            check = subprocess.run([python, '-I', str(TESTS / 'hf_check.py'), binary], timeout=900)
            print(f'{"pass" if check.returncode == 0 else "FAIL"} {binary} hf_check.py')
            if check.returncode != 0:
                failed += 1
    sys.exit(1 if failed else 0)


main()
