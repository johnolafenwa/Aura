#!/usr/bin/env python3
"""Run this application's scripts in tests/ and compare the output.

    python3 run_tests.py <binary>...

The scripts work in a copy of tests/files. The files in tests/files/expected
must come out of tests/files.script with the same bytes.
"""
import pathlib
import shutil
import subprocess
import sys
import tempfile

TESTS = pathlib.Path(__file__).resolve().parent / 'tests'
EXPECTED = TESTS / 'files' / 'expected'


def run(binary, script):
    """The problems of one script."""
    problems = []
    with tempfile.TemporaryDirectory() as folder:
        work = pathlib.Path(folder) / 'work'
        shutil.copytree(TESTS / 'files', work, ignore=shutil.ignore_patterns('expected'))
        result = subprocess.run([binary, 'script', str(script), str(work)], capture_output=True, timeout=120)
        if result.returncode != 0:
            problems.append(f'exit status {result.returncode}: {result.stderr.decode(errors="replace")[-2000:]}')
        got = result.stdout.split(b'\n')
        want = script.with_suffix('.out').read_bytes().split(b'\n')
        for number, (left, right) in enumerate(zip(got + [b''] * len(want), want + [b''] * len(got)), 1):
            if left != right:
                problems.append(f'line {number}: got {left!r}, expected {right!r}')
        if script.stem == 'files':
            for path in sorted(EXPECTED.rglob('*')):
                name = path.relative_to(EXPECTED)
                if path.is_file() and (not (work / name).exists() or (work / name).read_bytes() != path.read_bytes()):
                    problems.append(f'{name} has other bytes')
        problems += [f'{path.name} was left behind' for path in work.rglob('*.part')]
    return problems


def main():
    failed = 0
    for binary in sys.argv[1:]:
        for script in sorted(TESTS.glob('*.script')):
            problems = run(str(pathlib.Path(binary).resolve()), script)
            print(f'{"FAIL" if problems else "pass"} {binary} {script.name}')
            for problem in problems[:5]:
                print('  ' + problem)
            failed += bool(problems)
    sys.exit(1 if failed else 0)


main()
