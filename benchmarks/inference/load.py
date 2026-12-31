#!/usr/bin/env python3
"""Sends the same completion requests to any engine and times the answers.

The engine must serve `POST /v1/completions` with token ids as the prompt,
`ignore_eos`, and a server-sent event stream that ends with token counts. vLLM,
llama.cpp's server and Aura's engine all do.
"""
import argparse
import http.client
import itertools
import json
import statistics
import threading
import time

# Tokens that one step accepts together arrive within this time of each other.
SAME_STEP_SECONDS = 0.001


class LoadError(RuntimeError):
    """An answer that cannot be counted: refused, cut short, or the wrong length."""


def percentile(values, share):
    """The value with `share` of the sorted values at or below it."""
    ordered = sorted(values)
    return ordered[min(len(ordered) - 1, max(0, round(share * (len(ordered) - 1))))]


def stream(address, prompt, max_tokens, timeout=600, stop=None):
    """One request. Setting `stop` ends it early, with the tokens it has so far."""
    body = json.dumps({'model': 'bench', 'prompt': prompt, 'max_tokens': max_tokens, 'temperature': 0,
                       'ignore_eos': True, 'stream': True, 'stream_options': {'include_usage': True}}).encode()
    connection = http.client.HTTPConnection(*address, timeout=timeout)
    arrivals, text, usage, done = [], [], None, False
    try:
        start = time.perf_counter()
        connection.request('POST', '/v1/completions', body, {'Content-Type': 'application/json'})
        response = connection.getresponse()
        if response.status != 200:
            raise LoadError(f'HTTP {response.status}: {response.read(500).decode(errors="replace")}')
        while line := response.readline():
            if stop is not None and stop.is_set():
                break
            if not line.startswith(b'data:'):
                continue
            now = time.perf_counter()
            data = line[5:].strip()
            if data == b'[DONE]':
                done = True
                break
            event = json.loads(data)
            if 'error' in event:
                raise LoadError(f'the engine reported {event["error"]}')
            if event.get('usage'):
                usage = event['usage']
            # The last event may carry only a finish reason or the counts. It is
            # not a token, so it must not move the time of the last token.
            choices = event.get('choices') or []
            if choices and (choices[0].get('text') or not choices[0].get('finish_reason')):
                arrivals.append(now)
                text.append(choices[0].get('text') or '')
    finally:
        connection.close()
    if stop is None or not stop.is_set():
        if not done or usage is None or not arrivals:
            raise LoadError(f'the stream ended early: {len(arrivals)} events, done {done}, usage {usage}')
        if usage['prompt_tokens'] != len(prompt) or usage['completion_tokens'] != max_tokens:
            raise LoadError(f'wanted {len(prompt)} + {max_tokens} tokens, the engine counted {usage}')
    if not arrivals:
        return None
    gaps = [b - a for a, b in itertools.pairwise(arrivals)]
    return {'start': start, 'first': arrivals[0], 'last': arrivals[-1], 'tokens': max_tokens,
            'steps': [gap for gap in gaps if gap >= SAME_STEP_SECONDS], 'text': ''.join(text)}


def closed_loop(address, prompts, concurrency, max_tokens, stop=None):
    """Answers every prompt with `concurrency` requests open at all times."""
    waiting, lock = iter(prompts), threading.Lock()
    results, errors = [], []

    def client():
        while not errors:
            with lock:
                prompt = next(waiting, None)
            if prompt is None:
                return
            try:
                result = stream(address, prompt, max_tokens, stop=stop)
                if result is not None:
                    results.append(result)
            except (LoadError, OSError, ValueError, http.client.HTTPException) as error:
                errors.append(error)

    clients = [threading.Thread(target=client) for _ in range(concurrency)]
    for thread in clients:
        thread.start()
    for thread in clients:
        thread.join()
    if errors:
        raise LoadError(f'{len(errors)} requests failed, the first with: {errors[0]!r}')
    return results


def summarise(results):
    """The numbers of one closed loop."""
    wall = max(r['last'] for r in results) - min(r['start'] for r in results)
    first = [r['first'] - r['start'] for r in results]
    steps = [gap for r in results for gap in r['steps']]
    return {
        'requests': len(results),
        'wall_s': wall,
        # All tokens of the run over all of its time, prompts included.
        'tokens_per_s': sum(r['tokens'] for r in results) / wall,
        # The speed one reader sees once the answer has begun.
        'stream_tokens_per_s': statistics.median(
            (r['tokens'] - 1) / (r['last'] - r['first']) if r['last'] > r['first'] else 0.0 for r in results),
        'first_token_ms': statistics.median(first) * 1000,
        'first_token_p90_ms': percentile(first, 0.9) * 1000,
        'step_ms': statistics.median(steps) * 1000 if steps else None,
        'longest_gap_ms': max(steps) * 1000 if steps else None,
    }


def first_token(address, prompts):
    """The time to the first token for one prompt at a time."""
    times = [r['first'] - r['start'] for r in (stream(address, prompt, 8) for prompt in prompts)]
    return {'requests': len(times), 'first_token_ms': statistics.median(times) * 1000,
            'first_token_p90_ms': percentile(times, 0.9) * 1000}


def first_token_under_load(address, prompts, background, concurrency, max_tokens):
    """The time to the first token while `concurrency` other requests run."""
    stop, errors, lock = threading.Event(), [], threading.Lock()
    waiting = itertools.cycle(background)
    finished = threading.Semaphore(0)

    def client():
        while not stop.is_set():
            with lock:
                prompt = next(waiting)
            try:
                stream(address, prompt, max_tokens, stop=stop)
                finished.release()
            except (LoadError, OSError, ValueError, http.client.HTTPException) as error:
                errors.append(error)
                finished.release()
                return

    clients = [threading.Thread(target=client) for _ in range(concurrency)]
    for index, thread in enumerate(clients):
        thread.start()
        # Requests that start together also end together. Spread them out.
        if index % 4 == 3:
            time.sleep(0.05)
    try:
        # One finished answer means the running requests are past their prompts.
        finished.acquire()
        times = []
        for prompt in prompts:
            result = stream(address, prompt, 8)
            times.append(result['first'] - result['start'])
            time.sleep(0.2)
    finally:
        stop.set()
        for thread in clients:
            thread.join()
    if errors:
        raise LoadError(f'a background request failed: {errors[0]!r}')
    return {'requests': len(times), 'first_token_ms': statistics.median(times) * 1000,
            'first_token_p90_ms': percentile(times, 0.9) * 1000}


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument('--host', default='127.0.0.1')
    parser.add_argument('--port', type=int, required=True)
    parser.add_argument('--prompts', required=True, help='the file prompts.py wrote')
    parser.add_argument('--length', default='512', help='which prompt length to use')
    parser.add_argument('--concurrency', type=int, default=1)
    parser.add_argument('--requests', type=int, default=4)
    parser.add_argument('--max-tokens', type=int, default=256)
    args = parser.parse_args()
    with open(args.prompts) as file:
        prompts = json.load(file)[args.length][:args.requests]
    print(json.dumps(summarise(closed_loop((args.host, args.port), prompts, args.concurrency, args.max_tokens)),
                     indent=2))


if __name__ == '__main__':
    main()
