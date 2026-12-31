"""PyTorch training the logistic regression that the other versions train.

scikit-learn learns from one view at a time, not from batches, so it gives other weights.
"""
import sys
import time

import numpy as np
import torch

BATCH = 256
MODULUS = 2147483647


def rng(state):
    while True:
        state = state * 48271 % MODULUS
        yield state


def make_views(count, features):
    draw = rng(19013)
    truth = [next(draw) / MODULUS * 3.0 - 1.5 for _ in range(features)]
    ids, amounts, starts, clicked = [], [], [0], []
    for _ in range(count):
        score = next(draw) / MODULUS - 0.5
        for _ in range(5 + next(draw) % 30):
            limit = 1 + next(draw) % features
            feature = next(draw) % limit
            amount = float(np.float32(0.5 + next(draw) / MODULUS))
            ids.append(feature)
            amounts.append(amount)
            score += truth[feature] * amount
        starts.append(len(ids))
        clicked.append(float(score > 0.0))
    return (torch.tensor(ids), torch.tensor(amounts, dtype=torch.float32), torch.tensor(starts),
            torch.tensor(clicked, dtype=torch.float32))


def main():
    torch.set_num_threads(1)
    count, features, epochs = map(int, sys.argv[1:4])
    ids, amounts, starts, clicked = make_views(count, features)

    def part(first, last):
        """The views from first to last as a sparse matrix."""
        places = slice(starts[first], starts[last])
        lengths = starts[first:last + 1].diff()
        return (ids[places], amounts[places], starts[first:last] - starts[first],
                torch.repeat_interleave(torch.arange(last - first), lengths))

    def scores(ids, amounts, starts):
        rows = torch.nn.functional.embedding_bag(ids, weights[:, None], starts, mode='sum',
                                                 per_sample_weights=amounts)
        return rows[:, 0] + bias

    weights = torch.zeros(features)
    bias = torch.zeros(1)
    started = time.perf_counter()
    with torch.inference_mode():
        for epoch in range(epochs):
            speed = 2.0 / (1.0 + 0.2 * epoch)
            for first in range(0, count, BATCH):
                last = min(first + BATCH, count)
                batch_ids, batch_amounts, batch_starts, rows = part(first, last)
                errors = torch.sigmoid(scores(batch_ids, batch_amounts, batch_starts))
                errors -= clicked[first:last]
                errors *= speed / (last - first)
                bias -= errors.sum()
                weights.index_add_(0, batch_ids, batch_amounts * errors[rows], alpha=-1)
        chances = torch.sigmoid(scores(ids, amounts, starts[:-1])).double()
        yes = clicked > 0.5
        likely = torch.where(yes, chances, 1.0 - chances).clamp(min=1e-7)
        order = yes[chances.argsort(descending=True)]
        clicks = int(yes.sum())
        ordered = int(order.cumsum(0)[~order].sum())
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    print(f'logistic_regression views={count} features={features} epochs={epochs} '
          f'stored={len(ids)} loss={-likely.log().mean().item():.5f} '
          f'right={int(((chances > 0.5) == yes).sum())} '
          f'area={ordered / (clicks * (count - clicks)):.5f} '
          f'size={(weights.double() ** 2).sum().item():.3f}')


main()
