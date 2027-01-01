#!/usr/bin/env python3
"""Run this application's tests on one or more versions of it.

    python3 run_tests.py <binary>...

The scripts in tests/ must print what stands in their `.out` files, a run that is killed
again and again must end with the files of one that is not, and the benchmark must print
its line for two sizes. tests/reference.py made the expected output, and
tests/check_torch.py compares the model with PyTorch.
"""
import json
import pathlib
import subprocess
import sys
import tempfile

TESTS = pathlib.Path(__file__).resolve().parent / 'tests'
LINES = {
    ('6', '16'): 'training_run steps=6 width=16 parameters=8304 tokens=6144 epoch=0 clipped=0 first=3.77 last=3.66 best=3.66 best_step=6 written=192 checksum=4473986ede0be216',
    ('12', '32'): 'training_run steps=12 width=32 parameters=28896 tokens=12288 epoch=0 clipped=2 first=3.78 last=3.35 best=3.35 best_step=12 written=192 checksum=4cfefd829b321dd4',
}
CONFIG = '''[model]
width = 16
heads = 2
layers = 2
context = 16
dropout = 0.1
[data]
path = "data"
batch = 8
[optimizer]
rate = 0.01
[schedule]
steps = 60
warmup = 5
[evaluation]
every = 10
batches = 2
[checkpoints]
every = 3
keep = 3
[log]
every = 1
'''


def check_script(binary, script):
    with tempfile.TemporaryDirectory() as work:
        result = subprocess.run([binary, 'script', str(script), work], capture_output=True, timeout=120)
    if result.returncode != 0:
        return f'status {result.returncode}: ' + result.stderr.decode(errors='replace')[-2000:]
    got, want = result.stdout.split(b'\n'), script.with_suffix('.out').read_bytes().split(b'\n')
    for number, (left, right) in enumerate(zip(got + [b''], want + [b'']), 1):
        if left != right:
            return f'line {number}: got {left!r}, expected {right!r}'
    return None if got == want else 'the output has another length'


def check_line(binary, size):
    with tempfile.TemporaryDirectory() as work:
        result = subprocess.run([binary, *size, work], capture_output=True, timeout=120)
    got = result.stdout.decode(errors='replace').strip()
    return None if result.returncode == 0 and got == LINES[size] else f'got {got}'


def check_usage(binary):
    with tempfile.TemporaryDirectory() as work:
        for words in [[], ['10', '16'], ['0', '16', work], ['3', '16', work], ['x', '16', work], ['10', '18', work],
                      ['10', '0', work], ['10', 'x', work], ['10', '16', work + '/none'],
                      ['script', work + '/none', work], ['train', work], ['a', 'b', 'c', 'd']]:
            result = subprocess.run([binary, *words], capture_output=True, timeout=60)
            text = result.stdout.decode()
            if result.returncode != 1 or not text.startswith('error: ') or text.count('\n') != 1:
                return f'{words}: status {result.returncode}, {text!r}'


def make_run(binary, work):
    """A directory for `train`, with a dataset and a configuration."""
    script = work / 'x.script'
    script.write_text('corpus c.jsonl documents=60 seed=1\nprepare c.jsonl data shard_tokens=2000 validation=10\n')
    subprocess.run([binary, 'script', script, work], check=True, capture_output=True, timeout=60)
    (work / 'config.toml').write_text(CONFIG)


def check_killed(binary):
    """Kills the program at any place, also in the middle of a checkpoint."""
    with tempfile.TemporaryDirectory() as path:
        whole, parts = pathlib.Path(path, 'whole'), pathlib.Path(path, 'parts')
        for work in (whole, parts):
            work.mkdir()
            make_run(binary, work)
        first = subprocess.run([binary, 'train', whole], capture_output=True, timeout=120)
        if first.returncode != 0 or json.loads(first.stdout.splitlines()[-1])['event'] != 'checkpoint':
            return f'status {first.returncode}: {first.stdout[-300:]!r}'
        kills = 0
        for lines in range(4, 60, 5):
            process = subprocess.Popen([binary, 'train', parts], stdout=subprocess.PIPE)
            seen = sum(1 for _ in zip(range(lines), process.stdout))
            process.kill()
            process.stdout.close()
            process.wait()
            kills += seen == lines
        last = subprocess.run([binary, 'train', parts], capture_output=True, timeout=120)
        if last.returncode != 0 or kills < 3:
            return f'{kills} kills, then status {last.returncode}: {last.stdout[-300:]!r}'
        # A finished run stays as it is, so another start prints nothing.
        again = subprocess.run([binary, 'train', parts], capture_output=True, timeout=120)
        if again.returncode != 0 or again.stdout != b'':
            return f'the finished run went on: {again.stdout[-300:]!r}'
        files = [{str(p.relative_to(work)): p.read_bytes() for p in (work / 'run').rglob('*') if p.is_file()}
                 for work in (whole, parts)]
        if files[0].keys() != files[1].keys():
            return f'other files: {sorted(files[0])} and {sorted(files[1])}'
        for name, data in files[0].items():
            if data != files[1][name]:
                return f'{name} differs after {kills} kills'


def main():
    failed = 0
    for binary in sys.argv[1:]:
        binary = str(pathlib.Path(binary).resolve())
        checks = [(script.name, check_script, script) for script in sorted(TESTS.glob('*.script'))]
        checks += [(f'benchmark {" ".join(size)}', check_line, size) for size in LINES]
        checks += [('usage', check_usage), ('killed', check_killed)]
        for name, check, *arguments in checks:
            problem = check(binary, *arguments)
            print(f'{"FAIL" if problem else "pass"} {binary} {name}')
            if problem:
                failed += 1
                print('  ' + problem)
    sys.exit(1 if failed else 0)


main()
