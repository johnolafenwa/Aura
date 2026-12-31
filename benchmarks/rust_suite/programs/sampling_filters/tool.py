"""PyTorch picking the tokens that the other versions pick, on one thread."""
import sys
import time

import numpy as np
import torch

ROWS = 16
# Temperature, repetition penalty, top-k, top-p and min-p.
PRESETS = [
    (0.7, 1.1, 40, 0.95, 0.0),
    (1.0, 1.0, 0, 0.9, 0.0),
    (0.8, 1.2, 0, 1.0, 0.05),
    (1.2, 1.05, 100, 0.9, 0.02),
    (0.3, 1.0, 50, 1.0, 0.0),
    (1.5, 1.3, 0, 0.95, 0.1),
]


def numbers(state):
    while True:
        state = state * 48271 % 2147483647
        yield state


def choose(scores, settings, seen, draw):
    temperature, penalty, top_k, top_p, min_p = settings
    if penalty != 1.0 and seen:
        ids = torch.tensor(list(seen))
        old = scores[ids]
        scores = scores.index_copy(0, ids, torch.where(old > 0, old / penalty, old * penalty))
    scores = scores / temperature
    if top_k:
        scores, tokens = torch.topk(scores, min(top_k, len(scores)))
    else:
        scores, tokens = torch.sort(scores, descending=True)
    shares = torch.softmax(scores, 0)
    kept = len(shares)
    if top_p < 1.0:
        before = torch.cumsum(shares, 0) - shares
        kept = int((before < top_p).sum())
    if min_p > 0.0:
        kept = min(kept, int((shares >= shares[0] * min_p).sum()))
    sums = torch.cumsum(shares[:kept], 0)
    total = float(sums[-1])
    at = min(int(torch.searchsorted(sums, draw * total, right=True)), kept - 1)
    return int(tokens[at]), float(shares[at]) / total, kept


def main():
    torch.set_num_threads(1)
    count, vocab, steps = map(int, sys.argv[1:])
    rng = numbers(6201)
    raw = np.fromiter((next(rng) for _ in range(ROWS * vocab)), np.float64, ROWS * vocab)
    x = raw / 2147483647.0 * 2.0 - 1.0
    rows = torch.from_numpy((20.0 * x * x * x).reshape(ROWS, vocab))
    requests = [(PRESETS[i % len(PRESETS)], set()) for i in range(count)]
    checksum, kept, shares = 0, 0, 0.0
    with torch.inference_mode():
        started = time.perf_counter()
        for _ in range(steps):
            for settings, seen in requests:
                row = next(rng) % ROWS
                token, share, held = choose(rows[row], settings, seen,
                                            next(rng) / 2147483647.0)
                seen.add(token)
                checksum = (checksum * 31 + token) % 1000000007
                kept += held
                shares += share
        print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    print(f'sampling_filters requests={count} vocab={vocab} steps={steps} kept={kept} '
          f'shares={shares:.6f} checksum={checksum}')


main()
