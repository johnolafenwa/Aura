"""The load generator, the comparison plan, and the report of benchmarks/inference."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import signal
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / 'benchmarks' / 'inference'))
import compare  # noqa: E402
import load  # noqa: E402
import prompts  # noqa: E402

STEP = 0.004


class Engine(BaseHTTPRequestHandler):
    """A stand-in engine: one token for each step, at a fixed speed."""
    fault = None
    seen = []

    def log_message(self, *_):
        pass

    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        self.seen.append(request)
        if self.fault == 'refuse':
            self.send_error(400, 'no')
            return
        self.send_response(200)
        self.end_headers()
        count = request['max_tokens'] - (self.fault == 'short')
        try:
            for number in range(count):
                time.sleep(STEP)
                # A token in the middle of a character has no text of its own yet.
                self.event({'choices': [{'text': '' if number == 0 else 'x', 'finish_reason': None}]})
            if self.fault == 'cut':
                return
            time.sleep(STEP)
            self.event({'choices': [{'text': '', 'finish_reason': 'length'}]})
            self.event({'choices': [], 'usage': {'prompt_tokens': len(request['prompt']),
                                                 'completion_tokens': count}})
            self.wfile.write(b'data: [DONE]\n\n')
        except (BrokenPipeError, ConnectionResetError):
            pass

    def event(self, body):
        self.wfile.write(b'data: ' + json.dumps(body).encode() + b'\n\n')
        self.wfile.flush()


class LoadTests(unittest.TestCase):
    def setUp(self):
        Engine.fault, Engine.seen = None, []
        self.server = ThreadingHTTPServer(('127.0.0.1', 0), Engine)
        self.server.daemon_threads = True
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.address = self.server.server_address

    def tearDown(self):
        self.server.shutdown()
        self.server.server_close()

    def test_a_request_asks_for_a_fixed_greedy_answer_and_times_each_token(self):
        result = load.stream(self.address, [1, 2, 3], 6)
        request = Engine.seen[0]
        self.assertEqual((request['prompt'], request['max_tokens'], request['temperature'], request['ignore_eos']),
                         ([1, 2, 3], 6, 0, True))
        self.assertEqual(result['text'], 'xxxxx')
        self.assertEqual(len(result['steps']), 5)
        # The event with the finish reason is not a sixth step.
        self.assertGreaterEqual(result['last'] - result['first'], 5 * STEP)
        self.assertGreaterEqual(result['first'] - result['start'], STEP)

    def test_an_answer_of_the_wrong_length_or_a_failed_one_is_an_error(self):
        for fault in ('short', 'cut', 'refuse'):
            Engine.fault = fault
            with self.assertRaises(load.LoadError, msg=fault):
                load.closed_loop(self.address, [[1]] * 3, 2, 4)

    def test_a_closed_loop_answers_every_prompt_once_and_side_by_side(self):
        results = load.closed_loop(self.address, [[n] for n in range(8)], 4, 10)
        self.assertEqual(sorted(request['prompt'][0] for request in Engine.seen), list(range(8)))
        row = load.summarise(results)
        self.assertEqual(row['requests'], 8)
        self.assertAlmostEqual(row['tokens_per_s'], 80 / row['wall_s'])
        # One after another, 80 tokens take 80 steps.
        self.assertLess(row['wall_s'], 60 * STEP)

    def test_stopping_ends_an_answer_early_with_what_it_has(self):
        halt = threading.Event()
        threading.Timer(10 * STEP, halt.set).start()
        results = load.closed_loop(self.address, [[1]], 1, 10_000, stop=halt)
        self.assertLess(results[0]['last'] - results[0]['start'], 2)

    def test_first_token_under_load_runs_the_other_requests_meanwhile(self):
        row = load.first_token_under_load(self.address, [[7], [8]], [[1], [2]], 4, 20)
        self.assertEqual(row['requests'], 2)
        self.assertGreaterEqual(row['first_token_ms'], STEP * 1000)
        self.assertGreaterEqual(sum(request['prompt'][0] < 3 for request in Engine.seen), 4)


class PromptTests(unittest.TestCase):
    def test_prompts_have_the_exact_length_and_different_passages(self):
        passages = [(f'{number} ' * 300, 'Explain it.') for number in range(10)]
        built = prompts.build(lambda text: [ord(c) for c in text], passages, 700, 2, 5)
        self.assertEqual({len(row) for row in built}, {700})
        self.assertEqual(len({tuple(row[:80]) for row in built}), 5)
        self.assertTrue(''.join(map(chr, built[0])).endswith('</think>\n\n'))
        with self.assertRaises(ValueError):
            prompts.build(list, passages, 700, 8, 3)

    def test_no_prompt_is_used_twice_in_one_server(self):
        sets = {'512': list(range(1600)), '2000': list(range(200))}
        used = {'512': [], '2000': []}
        for repeat in range(4):
            for cell in compare.CELLS:
                used['512' if cell in compare.LOADS else '2000'] += compare.pick_prompts(sets, cell, repeat)
        for name, chosen in used.items():
            self.assertEqual(len(chosen), len(set(chosen)), name)
        with self.assertRaises(ValueError):
            compare.pick_prompts(sets, 'c128', 4)
        with self.assertRaises(ValueError):
            compare.pick_prompts(sets, 'first', 5)


class PlanTests(unittest.TestCase):
    def test_every_engine_answers_every_cell_for_each_model_and_format(self):
        servers = compare.plan('/r', ['vllm', 'llama', 'aura'])
        self.assertEqual(len({entry['name'] for entry in servers}), len(servers))
        for engine in ('vllm', 'llama', 'aura'):
            for model in compare.MODELS:
                for bits in (16, 4):
                    cells = {cell for entry in servers for cell in entry['cells']
                             if (entry['engine'], entry['model'], entry['bits']) == (engine, model, bits)}
                    self.assertEqual(cells, set(compare.CELLS), (engine, model, bits))

    def test_llama_slots_have_room_for_the_requests_they_serve(self):
        for entry in compare.plan('/r', ['llama']):
            command = entry['command']
            slots = int(command[command.index('-np') + 1])
            room = int(command[command.index('-c') + 1]) // slots
            for cell in entry['cells']:
                self.assertGreaterEqual(slots, compare.LOADS[cell][0] if cell in compare.LOADS
                                        else 33 if cell == 'first_c32' else 1)
                self.assertGreaterEqual(room, 512 + 500 if cell in compare.LOADS else 2008)


class RunTests(unittest.TestCase):
    def test_a_run_skips_finished_rows_and_goes_on_past_a_broken_engine(self):
        with tempfile.TemporaryDirectory() as root:
            Path(root, 'prompts.json').write_text(json.dumps({'512': [], '2000': []}))
            results = str(Path(root, 'results.jsonl'))
            started = []

            def server(command, log, **_):
                started.append(log.stem)
                if 'balanced' in log.stem:
                    raise compare.RunError('did not start')
                return mock.MagicMock(__enter__=lambda _: 1.5)

            command = ['compare.py', 'run', '--root', root, '--only', '8b-16bit', '--rounds', '1', '--repeats', '1']
            with mock.patch.multiple(compare, server=server, warm_up=mock.DEFAULT, GpuWatch=mock.MagicMock,
                                     record_machine=mock.DEFAULT,
                                     measure=lambda *_: {'first_token_ms': 1.0}), \
                    mock.patch.object(compare.GpuWatch, 'summary', lambda _: {}, create=True), \
                    mock.patch('builtins.print'), mock.patch.object(sys, 'argv', command):
                self.assertEqual(compare.main(), 1)
                first = list(started)
                self.assertIn('llama-8b-16bit-default-1', first)
                started.clear()
                self.assertEqual(compare.main(), 1)
            self.assertTrue(started and all('balanced' in name for name in started), started)
            self.assertTrue(all('error' not in row for row in compare.read_rows(results)))

    def test_stop_ends_a_server_that_ignores_polite_signals(self):
        script = ('import signal, subprocess, sys, time\n'
                  'signal.signal(signal.SIGINT, signal.SIG_IGN)\n'
                  'print("up", flush=True)\ntime.sleep(60)')
        process = subprocess.Popen([sys.executable, '-c', script], stdout=subprocess.PIPE, start_new_session=True)
        process.stdout.readline()
        with mock.patch.object(compare.time, 'monotonic', side_effect=(n * 5.0 for n in range(10_000))):
            compare.stop(process)
        self.assertEqual(process.wait(), -signal.SIGTERM)
        process.stdout.close()


class ReportTests(unittest.TestCase):
    def test_overlapping_gpu_work_counts_once(self):
        with tempfile.TemporaryDirectory() as folder:
            path = str(Path(folder, 'a.sqlite'))
            connection = sqlite3.connect(path)
            for table, spans in (('CUPTI_ACTIVITY_KIND_KERNEL', [(100, 200), (150, 260), (160, 170)]),
                                 ('CUPTI_ACTIVITY_KIND_MEMCPY', [(300, 340)])):
                connection.execute(f'CREATE TABLE {table} (start INTEGER, "end" INTEGER)')
                connection.executemany(f'INSERT INTO {table} VALUES (?, ?)', spans)
            connection.commit()
            connection.close()
            self.assertEqual(compare.busy_time(path), (200, 240, 4))

    def test_the_report_shows_each_engine_at_its_best_tuning(self):
        def row(engine, tuning, cell, repeat=0, guess=False, **values):
            return {'name': f'{engine}-8b-16bit-{tuning}', 'engine': engine, 'model': '8b', 'bits': 16,
                    'tuning': tuning, 'guess': guess, 'cell': cell, 'repeat': repeat} | values
        text = compare.report([
            row('vllm', 'balanced', 'c32', tokens_per_s=900.0), row('vllm', 'throughput', 'c32', tokens_per_s=1000.0),
            row('vllm', 'throughput', 'c32', 1, tokens_per_s=1100.0), row('llama', 'default', 'first', first_token_ms=80.0),
            row('llama', 'tuned', 'first', first_token_ms=70.0),
            row('vllm', 'balanced', 'c1', stream_tokens_per_s=35.0, texts=['abcd']),
            row('llama', 'default', 'c1', stream_tokens_per_s=30.0, texts=['abxx']),
            row('vllm', 'balanced', 'gpu_c32', busy_share=0.9, step_ms=30.0, busy_ms=27.0, pieces_per_step=3.0)])
        self.assertIn('| 32 requests, total tokens per second | 1050.0 (1000.0 to 1100.0), throughput | not run |', text)
        self.assertIn('| First token, 2,000-token prompt, ms | not run | 70.0, tuned |', text)
        self.assertIn('| llama-8b-16bit-default | 50% |', text)
        self.assertIn('| 30.00 | 27.00 | 90.0% | 3 |', text)


if __name__ == '__main__':
    unittest.main()
