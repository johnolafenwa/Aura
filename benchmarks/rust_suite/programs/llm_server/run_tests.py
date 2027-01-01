#!/usr/bin/env python3
"""Run this application's tests on one or more versions of it.

    python3 run_tests.py <binary>...

The scripts in tests/ must print what stands in their `.out` files, the real
server must answer over sockets, and the benchmark must print its line for 10
and 60 requests. tests/reference.py made the expected output.
"""
import json
import pathlib
import socket
import subprocess
import sys
import tempfile
import threading

TESTS = pathlib.Path(__file__).resolve().parent / 'tests'
CHAT = '/v1/chat/completions'
LINES = {
    '10': 'llm_server requests=10 answered=9 errors=1 streamed=6 prompt_tokens=1356 completion_tokens=132 files=a3c3b5aafcc6d4ae checksum=8cc1116e168a6c88',
    '60': 'llm_server requests=60 answered=53 errors=2 streamed=29 prompt_tokens=7015 completion_tokens=636 files=a3c3b5aafcc6d4ae checksum=b513e6677dfc5d4b',
}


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
        result = subprocess.run([binary, size, work], capture_output=True, timeout=120)
    got = result.stdout.decode(errors='replace').strip()
    return None if result.returncode == 0 and got == LINES[size] else f'got {got}'


def check_usage(binary):
    with tempfile.TemporaryDirectory() as work:
        for words in [[], ['0', work], ['x', work], ['script', work + '/none', work], ['1', work + '/none'],
                      ['serve', work, 'nowhere'], ['a', 'b', 'c']]:
            result = subprocess.run([binary, *words], capture_output=True, timeout=60)
            text = result.stdout.decode()
            if result.returncode != 1 or not text.startswith('error: ') or text.count('\n') != 1:
                return f'{words}: status {result.returncode}, {text!r}'


class Server:
    """The program with `serve`, on a free port."""

    def __init__(self, binary, work):
        self.process = subprocess.Popen([binary, 'serve', work, '127.0.0.1:0'], stdout=subprocess.PIPE)
        line = self.process.stdout.readline().decode()
        assert line.startswith('listening on 127.0.0.1:'), line
        self.port = int(line.rsplit(':', 1)[1])

    def connect(self):
        return socket.create_connection(('127.0.0.1', self.port), timeout=60)

    def send(self, parts, wait=0.0):
        """Sends the parts of a request with pauses and reads to the end."""
        with self.connect() as link:
            for part in parts:
                link.sendall(part)
                if wait:
                    threading.Event().wait(wait)
            data = b''
            while piece := link.recv(65536):
                data += piece
        head, _, body = data.partition(b'\r\n\r\n')
        lines = head.decode().split('\r\n')
        return lines[0], dict(line.split(': ', 1) for line in lines[1:]), body

    def ask(self, **fields):
        body = {'model': 'tiny-chat', 'messages': [{'role': 'user', 'content': 'soung kaily'}],
                'temperature': 0, 'max_tokens': 12, **fields}
        return self.send([request('POST', CHAT, json.dumps(body).encode())])


def request(method, path, body=b''):
    return (f'{method} {path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {len(body)}\r\n\r\n').encode() + body


def chunks(body):
    """The data of each chunk. The last one must be empty."""
    found = []
    while True:
        size, _, body = body.partition(b'\r\n')
        size = int(size, 16)
        assert body[size:size + 2] == b'\r\n', body[size:]
        if size == 0:
            assert body == b'\r\n', body
            return found
        found.append(body[:size])
        body = body[size + 2:]


def check_server(binary):
    with tempfile.TemporaryDirectory() as work:
        server = Server(binary, work)
        try:
            talk(server)
        except (AssertionError, OSError, ValueError, KeyError) as error:
            return f'{type(error).__name__}: {error}'
        finally:
            server.process.kill()
            server.process.wait()
        # The files are there now, so the second start only reads them.
        before = {p.name: p.stat().st_mtime_ns for p in pathlib.Path(work).iterdir()}
        assert set(before) == {'model.safetensors', 'tokenizer.tiktoken'}, before
        server = Server(binary, work)
        server.process.kill()
        server.process.wait()
        assert before == {p.name: p.stat().st_mtime_ns for p in pathlib.Path(work).iterdir()}


def talk(server):
    health = ('HTTP/1.1 200 OK', {'content-type': 'application/json', 'content-length': '15', 'connection': 'close'},
              b'{"status":"ok"}')
    assert server.send([request('GET', '/health')]) == health
    # A request can arrive in pieces, and more than its length is ignored.
    assert server.send([b'GET /hea', b'lth HTTP/1.1\r', b'\n\r\n'], 0.05) == health
    assert server.send([request('GET', '/health') + b'xyz'])[0] == health[0]

    for data, status in [
            (b'nonsense\r\n\r\n', '400 Bad Request'),
            (request('GET', '/none'), '404 Not Found'),
            (request('GET', CHAT), '405 Method Not Allowed'),
            (b'POST / HTTP/1.1\r\ncontent-length: 524289\r\n\r\n', '413 Content Too Large'),
            (b'GET / HTTP/1.1\r\nx: ' + b'a' * 16380, '431 Request Header Fields Too Large'),
            (b'POST / HTTP/1.1\r\ntransfer-encoding: chunked\r\n\r\n', '501 Not Implemented')]:
        first, headers, body = server.send([data])
        assert first == 'HTTP/1.1 ' + status, first
        assert int(headers['content-length']) == len(body)
        assert set(json.loads(body)['error']) == {'code', 'message', 'param', 'type'}

    # Clients that leave: before a request, in the middle of one, and during an answer.
    server.connect().close()
    with server.connect() as link:
        link.sendall(b'POST ' + CHAT.encode())
    body = json.dumps({'model': 'tiny-chat', 'messages': [{'role': 'user', 'content': 'x'}], 'temperature': 0,
                       'repetition_penalty': 2, 'max_tokens': 400, 'stream': True, 'user': 'leaver'}).encode()
    link = server.connect()
    link.sendall(request('POST', CHAT, body))
    link.recv(100)
    link.close()

    # The same answer plain, streamed, and to many clients at once.
    first, headers, body = server.ask()
    assert first == 'HTTP/1.1 200 OK' and headers['content-type'] == 'application/json'
    answer = json.loads(body)
    text, usage = answer['choices'][0]['message']['content'], answer['usage']
    assert text and answer['created'] > 1.7e9
    first, headers, body = server.ask(stream=True, stream_options={'include_usage': True})
    assert headers == {'content-type': 'text/event-stream', 'cache-control': 'no-cache', 'connection': 'close',
                       'transfer-encoding': 'chunked'}
    pieces = chunks(body)
    assert len(pieces) > 1 and all(p.endswith(b'\n\n') for p in pieces)
    events = b''.join(pieces).decode().split('\n\n')[:-1]
    assert events[-1] == 'data: [DONE]' and all(e.startswith('data: ') for e in events)
    parts = [json.loads(e[6:]) for e in events[:-1]]
    assert ''.join(p['choices'][0]['delta'].get('content', '') for p in parts[:-1]) == text
    assert parts[-1]['usage']['completion_tokens'] == usage['completion_tokens']

    found = [None] * 20
    def run(place):
        found[place] = json.loads(server.ask(user=f'u{place % 3}')[2])['choices'][0]['message']['content']
    threads = [threading.Thread(target=run, args=(i,)) for i in range(20)]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()
    assert found == [text] * 20, found

    page = server.send([request('GET', '/metrics')])
    assert page[1]['content-type'] == 'text/plain; version=0.0.4'
    lines = page[2].decode().split('\n')
    # The 200s are 3 for `/health`, a plain answer, a stream, and the 20 at once.
    for line in ['llm_requests_total{code="200"} 25', 'llm_requests_total{code="404"} 1',
                 'llm_requests_total{code="499"} 1', 'llm_requests_running 0', 'llm_requests_waiting 0',
                 'llm_cache_pages{state="used"} 0']:
        assert line in lines, f'{line} is not in {page[2].decode()}'


def main():
    failed = 0
    for binary in sys.argv[1:]:
        binary = str(pathlib.Path(binary).resolve())
        checks = [(script.name, check_script, script) for script in sorted(TESTS.glob('*.script'))]
        checks += [(f'benchmark {size}', check_line, size) for size in LINES]
        checks += [('usage', check_usage), ('server', check_server)]
        for name, check, *arguments in checks:
            problem = check(binary, *arguments)
            print(f'{"FAIL" if problem else "pass"} {binary} {name}')
            if problem:
                failed += 1
                print('  ' + problem)
    sys.exit(1 if failed else 0)


main()
