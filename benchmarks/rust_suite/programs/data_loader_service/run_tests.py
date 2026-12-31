#!/usr/bin/env python3
"""Run this application's tests on one or more versions of it.

    python3 run_tests.py <binary>...

The scripts in tests/ must print what stands in their `.out` files, a real
server must answer over sockets, also to several clients at once and to bad
ones, and the benchmark must print its line for 10 and 60 batches.
tests/reference.py made the expected output.
"""
import json
import pathlib
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import traceback
import zlib

TESTS = pathlib.Path(__file__).resolve().parent / 'tests'
LINES = {
    '10': 'data_loader_service batches=26 rows=184 samples=773 tokens=54779 padding=1674 fill=0.9686 files=5e8eeac354f0c2d0 checksum=84f740ec3e007d58',
    '60': 'data_loader_service batches=150 rows=1080 samples=4286 tokens=300514 padding=9934 fill=0.9677 files=894524eb66a052ce checksum=596e13f6b8846b18',
}
HELLO, NEXT, POSITION, STATS, BYE, ROUTE = 1, 2, 3, 4, 5, 6
WELCOME, BATCH, END, POSITION_IS, STATS_ARE, GOODBYE, ADDRESS, ERROR = range(129, 137)
MAKE = """vocab v.txt 7 700
make books jsonl prose 5 8 30
make chat tar chat 6 8 20
write c.json {"seed":9,"vocab":"v.txt","datasets":[{"manifest":"books.json","weight":3},{"manifest":"chat.json"}],\
"sequence":128,"batch":4,"ranks":2,"workers":2,"buffer":16}
"""


def check_script(binary, script):
    with tempfile.TemporaryDirectory() as work:
        result = subprocess.run([binary, 'script', str(script), work], capture_output=True, timeout=120)
    if result.returncode != 0:
        return f'status {result.returncode}: ' + result.stderr.decode(errors='replace')[-2000:]
    got, want = result.stdout.split(b'\n'), script.with_suffix('.out').read_bytes().split(b'\n')
    for number, (left, right) in enumerate(zip(got + [b''], want + [b'']), 1):
        if left != right:
            return f'line {number}: got {left[:300]!r}, expected {right[:300]!r}'
    return None if got == want else 'the output has another length'


def check_line(binary, size):
    with tempfile.TemporaryDirectory() as work:
        result = subprocess.run([binary, size, work], capture_output=True, timeout=120)
    got, times = result.stdout.decode(errors='replace').strip(), result.stderr.decode(errors='replace')
    if result.returncode != 0 or got != LINES[size]:
        return f'got {got}'
    return None if 'latency_us p50=' in times and 'work_s ' in times else f'standard error is {times!r}'


def check_usage(binary):
    with tempfile.TemporaryDirectory() as work:
        for words in [[], ['0', work], ['x', work], ['1000001', work], ['script', work + '/none', work], ['1', work + '/none'],
                      ['serve', work, 'none.json', '127.0.0.1:0'], ['serve', work], ['a', 'b', 'c']]:
            result = subprocess.run([binary, *words], capture_output=True, timeout=60)
            text = result.stdout.decode()
            if result.returncode != 1 or not text.startswith('error: ') or text.count('\n') != 1:
                return f'{words}: status {result.returncode}, {text!r}'
        make_files(binary, work)
        result = subprocess.run([binary, 'serve', work, 'c.json', 'nowhere'], capture_output=True, timeout=60)
        if result.returncode != 1 or not result.stdout.startswith(b'error: '):
            return f'a bad address: status {result.returncode}, {result.stdout!r}'
    return None


def make_files(binary, work):
    script = pathlib.Path(work) / 'make.script'
    script.write_text(MAKE)
    subprocess.run([binary, 'script', str(script), work], check=True, capture_output=True, timeout=60)


def frame(kind, payload=b'', magic=b'DL', version=1, size=None, check=None):
    size = len(payload) if size is None else size
    check = zlib.crc32(payload) if check is None else check
    return struct.pack('<2sBBII', magic, version, kind, size, check) + payload


class Client:
    def __init__(self, address):
        host, port = address.rsplit(':', 1)
        self.link = socket.create_connection((host, int(port)), timeout=30)

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.link.close()

    def exactly(self, count):
        data = b''
        while len(data) < count:
            more = self.link.recv(count - len(data))
            if not more:
                raise EOFError
            data += more
        return data

    def read(self):
        magic, version, kind, size, check = struct.unpack('<2sBBII', self.exactly(12))
        payload = self.exactly(size)
        assert (magic, version, check) == (b'DL', 1, zlib.crc32(payload)), 'a bad frame'
        return kind, payload

    def send(self, *frames):
        self.link.sendall(b''.join(frames))

    def expect(self, kind):
        got, payload = self.read()
        assert got == kind, f'type {got} in place of {kind}: {payload[:200]!r}'
        return payload

    def hello(self, rank, start):
        self.send(frame(HELLO, json.dumps({'client': 'test', 'rank': rank, 'start': start}).encode()))
        return json.loads(self.expect(WELCOME))['batch']

    def next(self, count, received):
        self.send(ask(count, received))
        return [self.expect(BATCH) for _ in range(count)]

    def error(self, code, detail, fatal):
        value = json.loads(self.expect(ERROR))
        assert value == {'code': code, 'detail': detail, 'fatal': fatal}, value
        if fatal:
            assert self.link.recv(1) == b'', 'more after a fatal error'


def ask(count, received):
    return frame(NEXT, struct.pack('<IQ', count, received))


def number(value, size='Q'):
    return struct.pack('<' + size, value)


def talk(front):
    addresses = []
    with Client(front) as client:
        client.send(frame(ROUTE, number(0, 'I')), frame(ROUTE, number(1, 'I')), frame(ROUTE, number(2, 'I')), frame(BYE, number(0)))
        addresses = [client.expect(ADDRESS).decode() for _ in range(2)]
        client.error('rank', '2', False)
        assert client.expect(GOODBYE) == b'{"received":0}'
    with Client(front) as client:
        client.send(frame(BYE, number(2 ** 64 - 1)))
        assert client.expect(GOODBYE) == b'{"received":18446744073709551615}', 'the front checks a number'
    first = addresses[0]
    with Client(front) as client:
        client.send(frame(STATS))
        client.error('state', 'type', True)

    # All of rank 0 in one go, then the same in other ways.
    with Client(first) as client:
        assert client.hello(0, 'begin') == 0
        whole = client.next(40, 0)
        assert len(set(whole)) == 40
        client.send(frame(POSITION, number(17)))
        position = json.loads(client.expect(POSITION_IS))
        client.send(ask(64, 40), frame(STATS))
        whole += [client.expect(BATCH) for _ in range(64)]
        assert json.loads(client.expect(STATS_ARE))['batches'] == 104
        client.send(frame(BYE, number(50)))
        client.expect(GOODBYE)
    with Client(first) as client:
        assert client.hello(0, 'committed') == 50
        assert client.next(20, 50) == whole[50:70]
    with Client(first) as client:
        assert client.hello(0, position) == 17
        assert client.next(30, 17) == whole[17:47]

    # Frames that come byte by byte.
    with Client(first) as client:
        for byte in frame(HELLO, b'{"client":"slow","rank":0,"start":"begin"}') + ask(2, 0):
            client.send(bytes([byte]))
        client.expect(WELCOME)
        assert [client.expect(BATCH) for _ in range(2)] == whole[:2]

    # Clients that break the rules, and that leave in the middle of something.
    for data, detail in ((frame(HELLO, magic=b'GE'), 'magic'), (frame(HELLO, version=2), 'version'),
                         (frame(HELLO, size=16777217), 'length'), (frame(HELLO, b'{}', check=1), 'checksum')):
        with Client(first) as client:
            client.send(data)
            client.error('frame', detail, True)
    with Client(first) as client:
        client.send(b'DL\1')
    with Client(first) as client:
        client.send(frame(HELLO, b'x' * 100)[:50])
    with Client(first) as client:
        client.hello(0, 'begin')
        client.send(ask(64, 0))
        client.expect(BATCH)

    # A second client waits for the first one.
    with Client(first) as one, Client(first) as two:
        one.hello(0, 'begin')
        two.send(frame(HELLO, b'{"client":"two","rank":0,"start":"committed"}'), ask(1, 6))
        assert one.next(6, 0) == whole[:6]
        two.link.settimeout(0.2)
        try:
            two.link.recv(1)
            raise AssertionError('two clients at once')
        except TimeoutError:
            pass
        one.send(frame(BYE, number(6)))
        one.expect(GOODBYE)
        one.link.close()
        two.link.settimeout(30)
        assert json.loads(two.expect(WELCOME))['batch'] == 6
        assert two.expect(BATCH) == whole[6]

    # Both ranks at the same time, with requests on their way.
    found = {}

    def take(rank):
        with Client(addresses[rank]) as client:
            client.hello(rank, 'begin')
            client.send(ask(8, 0))
            batches = []
            for i in range(100):
                batches.append(client.expect(BATCH))
                if i < 92:
                    client.send(ask(1, i + 1))
            found[rank] = batches

    threads = [threading.Thread(target=take, args=(rank,)) for rank in range(2)]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()
    assert found[0] == whole[:100], 'rank 0 has changed'
    assert len(set(found[1])) == 100 and not set(found[1]) & set(whole), 'rank 1 is wrong'


def check_server(binary):
    with tempfile.TemporaryDirectory() as work:
        make_files(binary, work)
        process = subprocess.Popen([binary, 'serve', work, 'c.json', '127.0.0.1:0'], stdout=subprocess.PIPE)
        try:
            line = process.stdout.readline().decode()
            assert line.startswith('listening on 127.0.0.1:'), line
            talk(line.split()[2])
        except (AssertionError, OSError, ValueError, KeyError, EOFError) as error:
            place = [step.lineno for step in traceback.extract_tb(error.__traceback__)]
            return f'lines {place}: {type(error).__name__}: {error}'
        finally:
            process.kill()
            process.wait()
    return None


def main():
    failed = False
    for binary in sys.argv[1:]:
        binary = str(pathlib.Path(binary).resolve())
        checks = [(script.stem, lambda script=script: check_script(binary, script)) for script in sorted(TESTS.glob('*.script'))]
        checks += [('usage', lambda: check_usage(binary)), ('server', lambda: check_server(binary))]
        checks += [(f'benchmark {size}', lambda size=size: check_line(binary, size)) for size in LINES]
        for name, check in checks:
            problem = check()
            failed |= problem is not None
            print(f'{binary}: {name}: {"ok" if problem is None else "FAILED: " + problem}')
    sys.exit(failed)


if __name__ == '__main__':
    main()
