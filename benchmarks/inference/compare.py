#!/usr/bin/env python3
"""Runs the same workloads on vLLM, llama.cpp and Aura, one server at a time.

    compare.py run      measure every server, adding to the results file
    compare.py profile  record how long the GPU is busy in each step
    compare.py report   print the results as Markdown tables
    compare.py plan     print the servers and their commands

A run can stop and start again: a row that is already in the results file is not
measured twice. `setup_pod.sh` makes the folder that `--root` names.
"""
import argparse
import contextlib
import json
import os
from pathlib import Path
import shlex
import signal
import sqlite3
import statistics
import subprocess
import sys
import threading
import time

import load

HOST, PORT = '127.0.0.1', 8100
ADDRESS = (HOST, PORT)
OUTPUT_TOKENS = 256
# Requests at once, and requests in one repeat.
LOADS = {'c1': (1, 4), 'c8': (8, 24), 'c32': (32, 96), 'c128': (128, 256)}
CELLS = [*LOADS, 'first', 'first_c32']
FIRST_PROMPTS = 8
WARM_UP_PROMPTS = 128
START_TIMEOUT = 900
MODELS = {'8b': 'Qwen3-8B', '0.6b': 'Qwen3-0.6B'}


class RunError(RuntimeError):
    """A server that did not start or did not stop."""


# What to run -----------------------------------------------------------------

def vllm(root, model, bits, tuning, guess):
    """vLLM's own server. The prefix cache is off: no prompt repeats usefully."""
    weights = f'{root}/models/{model}-hf' if bits == 16 else f'{root}/models/{model}-vllm-4bit'
    command = [f'{root}/vllm/bin/vllm', 'serve', weights, '--served-model-name', 'bench', '--host', HOST,
               '--port', str(PORT), '--max-model-len', '4096', '--no-enable-prefix-caching',
               '--disable-uvicorn-access-log', '--generation-config', 'vllm', '--performance-mode', tuning]
    if bits == 16:
        command += ['--dtype', 'bfloat16']
    if guess:
        command += ['--speculative-config', json.dumps(
            {'method': 'eagle3', 'model': f'{root}/models/8b-draft-hf', 'num_speculative_tokens': 3})]
    return command


def llama(root, model, bits, tuning, guess, slots):
    """llama.cpp's server with a slot for each request and room for its tokens."""
    room = 1024 if slots > 33 else 4096
    command = [f'{root}/llama.cpp/build/bin/llama-server', '-m', f'{root}/models/{model}-{bits}bit.gguf',
               '-a', 'bench', '--host', HOST, '--port', str(PORT), '-ngl', 'all', '-fa', 'on',
               '-np', str(slots), '-c', str(slots * room), '--no-cache-prompt', '--cache-ram', '0']
    if tuning == 'tuned':
        command += ['-b', '4096', '-ub', '2048', '-t', '8', '--backend-sampling']
    if guess:
        command += ['-md', f'{root}/models/8b-draft.gguf', '--spec-type', 'draft-eagle3',
                    '--spec-draft-n-max', '3', '-ngld', 'all']
    return command


def aura(root, model, bits, slots):
    """Aura's server. AURA_SERVER replaces the program and its first arguments."""
    program = shlex.split(os.environ.get('AURA_SERVER', f'{root}/aura/inference serve'))
    weights = f'{root}/models/{model}-hf' if bits == 16 else f'{root}/models/{model}-{bits}bit.gguf'
    # A page holds 16 tokens. These hold every request at its measured length.
    pages = max(2048, slots * 1024 // 16)
    return [*program, '--model', weights, '--name', 'bench', '--host', HOST, '--port', str(PORT),
            '--max-requests', str(slots), '--context', '4096', '--pages', str(pages), '--no-share']


def plan(root, engines):
    """Every server to start, each with the cells it answers."""
    servers = []

    def add(engine, model, bits, tuning, guess, cells, command, suffix=''):
        if engine in engines:
            name = f'{engine}-{model}-{bits}bit-{tuning}{"-guess" if guess else ""}{suffix}'
            servers.append({'name': name, 'engine': engine, 'model': model, 'bits': bits, 'tuning': tuning,
                            'guess': guess, 'cells': cells, 'command': command})

    for model in MODELS:
        for bits in (16, 4):
            for guess in ((False, True) if model == '8b' else (False,)):
                add('vllm', model, bits, 'balanced', guess, CELLS, vllm(root, model, bits, 'balanced', guess))
                # The docs name one mode for few requests and one for many.
                for tuning, cells in (('interactivity', ['c1', 'c8', 'first']),
                                      ('throughput', ['c32', 'c128', 'first_c32'])):
                    if model == '8b' and not guess:
                        add('vllm', model, bits, tuning, guess, cells, vllm(root, model, bits, tuning, guess))
                for tuning in (('default', 'tuned') if model == '8b' and not guess else ('default',)):
                    # Slots share the context, so the best count is the load's own.
                    for slots, cells in ((1, ['c1', 'first']), (8, ['c8']), (33, ['c32', 'first_c32']),
                                         (128, ['c128'])):
                        add('llama', model, bits, tuning, guess, cells,
                            llama(root, model, bits, tuning, guess, slots), f'-{slots}')
            add('aura', model, bits, 'default', False, CELLS, aura(root, model, bits, 128))
    return servers


def pick_prompts(sets, cell, repeat):
    """The prompts of one repeat. Every engine gets the same ones, and none twice."""
    if cell in LOADS:
        # Each block of 512-token prompts holds one repeat of every load.
        sizes = [count for _, count in LOADS.values()]
        start = repeat * sum(sizes) + sum(sizes[:list(LOADS).index(cell)])
        chosen = sets['512'][start:start + LOADS[cell][1]]
        wanted = LOADS[cell][1]
    else:
        start = (repeat * 2 + (cell == 'first_c32')) * FIRST_PROMPTS
        # The last prompts are for warming up.
        chosen, wanted = sets['2000'][:-WARM_UP_PROMPTS][start:start + FIRST_PROMPTS], FIRST_PROMPTS
    if len(chosen) < wanted:
        raise ValueError(f'the prompt file is too small for repeat {repeat} of {cell}')
    return chosen


# Servers ----------------------------------------------------------------------

def gpu_memory_mib():
    text = subprocess.run(['nvidia-smi', '--query-gpu=memory.used', '--format=csv,noheader,nounits'],
                          capture_output=True, text=True, check=True).stdout
    return int(text.split()[0])


def wait_for_free_gpu(limit=1500, timeout=60):
    """The last server's memory must be back before the next one measures its room."""
    deadline = time.monotonic() + timeout
    while (used := gpu_memory_mib()) > limit:
        if time.monotonic() > deadline:
            raise RunError(f'{used} MiB of GPU memory is in use with no server running')
        time.sleep(0.5)


@contextlib.contextmanager
def server(command, log, gpu=True, prefix=()):
    """Starts a server and yields the seconds until its first answer ended."""
    if gpu:
        wait_for_free_gpu()
    with open(log, 'ab') as output:
        output.write(f'\n$ {shlex.join(command)}\n'.encode())
        output.flush()
        begin = time.perf_counter()
        process = subprocess.Popen([*prefix, *command], stdout=output, stderr=subprocess.STDOUT,
                                   start_new_session=True)
    try:
        while not healthy():
            # A profiler's launcher may end well and leave the server running.
            if process.poll() is not None and not (prefix and process.returncode == 0):
                raise RunError(f'the server exited with {process.returncode}, see {log}')
            if time.perf_counter() - begin > START_TIMEOUT:
                raise RunError(f'the server was not ready after {START_TIMEOUT} s, see {log}')
            time.sleep(0.02)
        load.stream(ADDRESS, [40, 41, 42, 43], 1)
        yield time.perf_counter() - begin
    finally:
        stop(process)


def healthy():
    connection = load.http.client.HTTPConnection(*ADDRESS, timeout=5)
    try:
        connection.request('GET', '/health')
        return connection.getresponse().status == 200
    except OSError:
        return False
    finally:
        connection.close()


def stop(process):
    """Ends the server and every process it started."""
    for number, patience in ((signal.SIGINT, 20), (signal.SIGTERM, 10), (signal.SIGKILL, 10)):
        with contextlib.suppress(ProcessLookupError):
            os.killpg(process.pid, number)
        deadline = time.monotonic() + patience
        while time.monotonic() < deadline:
            process.poll()
            try:
                os.killpg(process.pid, 0)
            except ProcessLookupError:
                return
            time.sleep(0.05)
    raise RunError(f'process group {process.pid} did not end')


class GpuWatch:
    """Samples the GPU while a cell runs. Without nvidia-smi it reports nothing."""
    FIELDS = ('utilization.gpu', 'power.draw', 'clocks.sm', 'clocks.mem')

    def __enter__(self):
        self.rows, self.process = [], None
        with contextlib.suppress(FileNotFoundError):
            self.process = subprocess.Popen(
                ['nvidia-smi', f'--query-gpu={",".join(self.FIELDS)}', '--format=csv,noheader,nounits',
                 '-lms', '200'], stdout=subprocess.PIPE, text=True)
            self.reader = threading.Thread(target=self.read)
            self.reader.start()
        return self

    def read(self):
        for line in self.process.stdout:
            with contextlib.suppress(ValueError):
                self.rows.append([float(part) for part in line.split(',')])

    def __exit__(self, *_):
        if self.process:
            self.process.terminate()
            self.process.wait()
            self.reader.join()

    def summary(self):
        if not self.rows:
            return {}
        names = ('gpu_use_percent', 'power_w', 'core_mhz', 'memory_mhz')
        return {name: round(statistics.mean(column), 1) for name, column in zip(names, zip(*self.rows))}


# Measuring ----------------------------------------------------------------------

def warm_up(sets, concurrency):
    """Unmeasured requests of the measured shape, so nothing runs for the first time."""
    prompts = [prompt[:512] for prompt in sets['2000'][-concurrency:]]
    load.closed_loop(ADDRESS, prompts, concurrency, 32)


def measure(cell, sets, repeat):
    prompts = pick_prompts(sets, cell, repeat)
    if cell in LOADS:
        results = load.closed_loop(ADDRESS, prompts, LOADS[cell][0], OUTPUT_TOKENS)
        row = load.summarise(results)
        if cell == 'c1':
            row['texts'] = [result['text'] for result in results]
        return row
    if cell == 'first':
        return load.first_token(ADDRESS, prompts)
    return load.first_token_under_load(ADDRESS, prompts, pick_prompts(sets, 'c128', repeat), 32, OUTPUT_TOKENS)


def read_rows(path):
    if not Path(path).exists():
        return []
    return [json.loads(line) for line in Path(path).read_text().splitlines() if line.strip()]


def append(path, row):
    with open(path, 'a') as file:
        file.write(json.dumps(row) + '\n')


def select(args):
    servers = [entry for entry in plan(args.root, args.engines.split(',')) if args.only in entry['name']]
    if not servers:
        raise SystemExit(f'no server name contains {args.only!r}')
    return servers


def describe(server_entry):
    return {key: server_entry[key] for key in ('name', 'engine', 'model', 'bits', 'tuning', 'guess')}


def record_machine(args):
    """What the numbers were measured on, once for each start of a run."""
    versions = Path(args.root, 'versions.txt')
    gpu = subprocess.run(['nvidia-smi', '--query-gpu=name,driver_version,power.limit,memory.total',
                          '--format=csv,noheader'], capture_output=True, text=True).stdout.strip()
    append(args.results, {
        'cell': 'machine', 'name': '', 'engine': '', 'model': '', 'bits': 0, 'tuning': '', 'guess': False,
        'repeat': 0, 'gpu': gpu, 'cpus': os.cpu_count(), 'time': time.strftime('%Y-%m-%d %H:%M UTC', time.gmtime()),
        'versions': versions.read_text().splitlines() if versions.exists() else []})


def run(args):
    sets = json.loads(Path(args.root, 'prompts.json').read_text())
    logs = Path(args.root, 'logs')
    logs.mkdir(exist_ok=True)
    record_machine(args)
    failed = 0
    cells = set(args.cells.split(','))
    for round_number in range(args.rounds):
        for entry in select(args):
            done = {(row['name'], row['cell'], row['repeat']) for row in read_rows(args.results)}
            repeats = range(round_number * args.repeats, (round_number + 1) * args.repeats)
            wanted = [(cell, repeat) for cell in entry['cells'] if cell in cells for repeat in repeats
                      if (entry['name'], cell, repeat) not in done]
            if not wanted:
                continue
            print(f'round {round_number + 1}: {entry["name"]}', flush=True)
            try:
                with server(entry['command'], logs / f'{entry["name"]}.log') as seconds:
                    append(args.results, describe(entry) | {'cell': 'start', 'repeat': round_number,
                                                            'start_s': seconds})
                    warmed = set()
                    for cell, repeat in wanted:
                        concurrency = LOADS[cell][0] if cell in LOADS else 1 if cell == 'first' else 32
                        if concurrency not in warmed:
                            warm_up(sets, concurrency)
                            warmed.add(concurrency)
                        with GpuWatch() as watch:
                            row = measure(cell, sets, repeat)
                        append(args.results, describe(entry) | {
                            'cell': cell, 'repeat': repeat, 'load_average': os.getloadavg()[0]}
                            | row | watch.summary())
                        print(f'  {cell} {repeat}: ' + ', '.join(
                            f'{key} {row[key]:.1f}' for key in ('tokens_per_s', 'first_token_ms', 'step_ms')
                            if row.get(key) is not None), flush=True)
            except (load.LoadError, RunError, OSError) as error:
                # One engine that cannot run a cell must not stop the others.
                failed += 1
                print(f'  FAILED: {error}', flush=True)
    print(f'finished, {failed} servers failed')
    return 1 if failed else 0


# GPU time -------------------------------------------------------------------------

def busy_time(database):
    """Nanoseconds with work on the GPU, the span of that work, and its pieces."""
    connection = sqlite3.connect(database)
    try:
        tables = {name for name, in connection.execute("SELECT name FROM sqlite_master WHERE type = 'table'")}
        spans = []
        for table in ('CUPTI_ACTIVITY_KIND_KERNEL', 'CUPTI_ACTIVITY_KIND_GRAPH_TRACE',
                      'CUPTI_ACTIVITY_KIND_MEMCPY', 'CUPTI_ACTIVITY_KIND_MEMSET'):
            if table in tables:
                spans += connection.execute(f'SELECT start, "end" FROM {table}').fetchall()
    finally:
        connection.close()
    if not spans:
        raise RunError(f'{database} holds no GPU work')
    spans.sort()
    busy, reach = 0, spans[0][0]
    for start, end in spans:
        if end > reach:
            busy += end - max(start, reach)
            reach = end
    return busy, reach - spans[0][0], len(spans)


def record_steps(args, sets, cell, session, report):
    """Records while every request is inside its answer, then ends the answers."""
    concurrency = LOADS[cell][0]
    # The longest answers that fit the context, so that none ends too soon.
    length = 500 if concurrency > 32 else 3000
    results, errors, halt = [], [], threading.Event()

    def answer():
        try:
            results.extend(load.closed_loop(ADDRESS, pick_prompts(sets, cell, 0)[:concurrency], concurrency,
                                            length, stop=halt))
        except load.LoadError as error:
            errors.append(error)

    running = threading.Thread(target=answer)
    running.start()
    try:
        time.sleep(args.settle)
        subprocess.run([args.nsys, 'start', f'--session={session}', f'--output={report}.nsys-rep',
                        '--force-overwrite=true'], check=True)
        time.sleep(args.seconds)
        still_running = running.is_alive()
        subprocess.run([args.nsys, 'stop', f'--session={session}'], check=True)
    finally:
        halt.set()
        running.join()
    if errors:
        raise errors[0]
    if not still_running:
        raise RunError('the answers ended before the recording did, use a smaller --settle')
    return results


def profile(args):
    """Records a few seconds of steady steps under Nsight Systems."""
    sets = json.loads(Path(args.root, 'prompts.json').read_text())
    folder = Path(args.root, 'profiles')
    folder.mkdir(exist_ok=True)
    done = {(row['name'], row['cell']) for row in read_rows(args.results) if row['cell'].startswith('gpu_')}
    failed = 0
    for entry in select(args):
        for cell in (cell for cell in entry['cells'] if cell in LOADS and cell in args.cells.split(',')):
            if entry['tuning'] not in ('balanced', 'default') or (entry['name'], f'gpu_{cell}') in done:
                continue
            print(f'profile: {entry["name"]} {cell}', flush=True)
            concurrency = LOADS[cell][0]
            session, report = f'bench{os.getpid()}', folder / f'{entry["name"]}-{cell}'
            launch = [args.nsys, 'launch', f'--session-new={session}', '--trace=cuda', '--sample=none',
                      '--cuda-graph-trace=graph', '--trace-fork-before-exec=true']
            try:
                with server(entry['command'], Path(args.root, 'logs', f'{entry["name"]}-profile.log'),
                            prefix=launch):
                    warm_up(sets, concurrency)
                    results = record_steps(args, sets, cell, session, report)
                subprocess.run([args.nsys, 'export', '--type=sqlite', '--force-overwrite=true',
                                f'--output={report}.sqlite', f'{report}.nsys-rep'], check=True)
                busy, span, pieces = busy_time(f'{report}.sqlite')
                step_ms = load.summarise(results)['step_ms']
                append(args.results, describe(entry) | {
                    'cell': f'gpu_{cell}', 'repeat': 0, 'busy_share': busy / span, 'step_ms': step_ms,
                    'busy_ms': step_ms * busy / span, 'pieces_per_step': pieces / (span / 1e6 / step_ms)})
                print(f'  busy {100 * busy / span:.1f}% of a {step_ms:.2f} ms step', flush=True)
            except (load.LoadError, RunError, OSError, subprocess.CalledProcessError) as error:
                failed += 1
                print(f'  FAILED: {error}', flush=True)
            finally:
                # The profiler's own service can outlive the server.
                subprocess.run([args.nsys, 'shutdown', f'--session={session}', '--kill=sigkill'],
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    return 1 if failed else 0


# Results --------------------------------------------------------------------------

def table(header, rows):
    lines = ['| ' + ' | '.join(header) + ' |', '| --- |' + ' ---: |' * (len(header) - 1)]
    return '\n'.join(lines + ['| ' + ' | '.join(row) + ' |' for row in rows]) + '\n'


def spread(values, digits=1):
    """The median, with the lowest and highest when they differ in print."""
    middle, low, high = (f'{value:.{digits}f}' for value in (statistics.median(values), min(values), max(values)))
    return middle if low == high else f'{middle} ({low} to {high})'


def best(rows, cell, key, highest):
    """An engine's best tuning for a cell: its name and all its values."""
    groups = {}
    for row in rows:
        if row['cell'] == cell and row.get(key) is not None:
            groups.setdefault(row['tuning'], []).append(row[key])
    if not groups:
        return None
    return (max if highest else min)(groups.items(), key=lambda item: statistics.median(item[1]))


def same_share(ours, theirs):
    """How far two answers agree from their start, as a share of the shorter one."""
    size = min(len(ours), len(theirs))
    agree = next((at for at in range(size) if ours[at] != theirs[at]), size)
    return agree / size if size else 0.0


def report(rows):
    """Every measure, each engine at its best tuning for that measure."""
    engines = [name for name in ('vllm', 'llama', 'aura') if any(row['engine'] == name for row in rows)]
    titles = {'vllm': 'vLLM', 'llama': 'llama.cpp', 'aura': 'Aura'}
    measures = [
        ('One request, tokens per second', 'c1', 'stream_tokens_per_s', True),
        ('8 requests, total tokens per second', 'c8', 'tokens_per_s', True),
        ('32 requests, total tokens per second', 'c32', 'tokens_per_s', True),
        ('128 requests, total tokens per second', 'c128', 'tokens_per_s', True),
        ('First token, 2,000-token prompt, ms', 'first', 'first_token_ms', False),
        ('The same with 32 requests running, ms', 'first_c32', 'first_token_ms', False),
        ('Start to first answer, s', 'start', 'start_s', False),
    ]
    parts = []
    machines = [row for row in rows if row['cell'] == 'machine']
    if machines:
        last = machines[-1]
        parts.append(f'{last["gpu"]}, {last["cpus"]} CPUs, {last["time"]}. ' + ', '.join(last['versions']) + '.\n')
    for model, title in MODELS.items():
        for bits in (16, 4):
            for guess in (False, True):
                group = [row for row in rows
                         if (row['model'], row['bits'], row['guess']) == (model, bits, guess)]
                lines = []
                for label, cell, key, highest in measures:
                    found = [best([row for row in group if row['engine'] == engine], cell, key, highest)
                             for engine in engines]
                    if any(found):
                        lines.append([label] + [f'{spread(item[1])}, {item[0]}' if item else 'not run'
                                                for item in found])
                if lines:
                    name = f'{title}, {bits}-bit' + (', guessing ahead' if guess else '')
                    parts.append(f'### {name}\n\n' + table(['Measure'] + [titles[e] for e in engines], lines))
    busy = [[row['name'], row['cell'][5:], f'{row["step_ms"]:.2f}', f'{row["busy_ms"]:.2f}',
             f'{100 * row["busy_share"]:.1f}%', f'{row["pieces_per_step"]:.0f}']
            for row in rows if row['cell'].startswith('gpu_')]
    if busy:
        parts.append('### GPU time in one step\n\n' + table(
            ['Server', 'Requests', 'Step, ms', 'GPU busy, ms', 'Busy', 'Pieces of GPU work'], busy))
    answers = {}
    for row in rows:
        if row['cell'] == 'c1' and 'texts' in row:
            answers.setdefault((row['model'], row['repeat']), {})[row['name']] = row['texts']
    agreement = {}
    for (model, _), texts in answers.items():
        reference = texts.get(f'vllm-{model}-16bit-balanced')
        for name, ours in texts.items() if reference else ():
            agreement.setdefault(name, []).extend(map(same_share, ours, reference))
    if agreement:
        parts.append('### Answers that match vLLM at 16 bits\n\n' + table(
            ['Server', 'Same text from the start'],
            [[name, f'{100 * statistics.mean(shares):.0f}%'] for name, shares in sorted(agreement.items())]))
    return '\n'.join(parts)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument('mode', choices=('run', 'profile', 'report', 'plan'))
    parser.add_argument('--root', default='/root/inference-bench')
    parser.add_argument('--results', help='default: results.jsonl in the root folder')
    parser.add_argument('--engines', default='vllm,llama')
    parser.add_argument('--only', default='', help='only servers whose name contains this')
    parser.add_argument('--cells', default=','.join(CELLS))
    parser.add_argument('--rounds', type=int, default=2, help='times each server is started')
    parser.add_argument('--repeats', type=int, default=2, help='measurements of a cell in one start')
    parser.add_argument('--nsys', default='nsys')
    parser.add_argument('--settle', type=float, default=2.0, help='seconds before a recording')
    parser.add_argument('--seconds', type=float, default=1.0, help='seconds of a recording')
    args = parser.parse_args()
    args.results = args.results or str(Path(args.root, 'results.jsonl'))
    if args.mode == 'plan':
        for entry in select(args):
            print(f'{entry["name"]} [{",".join(entry["cells"])}]\n  {shlex.join(entry["command"])}')
        return 0
    if args.mode == 'report':
        print(report(read_rows(args.results)))
        return 0
    return run(args) if args.mode == 'run' else profile(args)


if __name__ == '__main__':
    sys.exit(main())
