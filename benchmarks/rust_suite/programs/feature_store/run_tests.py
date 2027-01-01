#!/usr/bin/env python3
"""Run this application's scripts in tests/ and compare the output. A script with a
`.journal` beside it starts with that journal in its store.

    python3 run_tests.py <binary>...
"""
import pathlib
import shutil
import subprocess
import sys
import tempfile

TESTS = pathlib.Path(__file__).resolve().parent / 'tests'
SUFFIX = '.script'


def main():
    failed = 0
    for binary in sys.argv[1:]:
        for script in sorted(TESTS.glob('*' + SUFFIX)):
            with tempfile.TemporaryDirectory() as work:
                for data in TESTS.iterdir():
                    if data.suffix in ('.csv', '.features', '.col'):
                        shutil.copy(data, work)
                journal = script.with_suffix('.journal')
                if journal.exists():
                    store = pathlib.Path(work) / 'store'
                    store.mkdir()
                    shutil.copy(journal, store / 'journal')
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
    sys.exit(1 if failed else 0)


main()
