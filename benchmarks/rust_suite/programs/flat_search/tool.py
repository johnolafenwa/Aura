"""Faiss searching the vectors that the other versions search, on one thread."""
import sys
import time

import faiss
import numpy as np

TOP = 10
CUSTOMERS = 8


def numbers(state):
    while True:
        state = state * 48271 % 2147483647
        yield state


def steps(rng, count, limit):
    raw = np.fromiter((next(rng) for _ in range(count)), np.int64, count)
    return raw % (2 * limit + 1) - limit


def scale_rows(rows):
    lengths = np.sqrt((rows * rows).sum(axis=1, keepdims=True).astype(np.float64))
    return (rows / lengths).astype(np.float32)


def main():
    faiss.omp_set_num_threads(1)
    count, dim, question_count = map(int, sys.argv[1:])
    rng = numbers(8101)
    passages = steps(rng, count * dim, 1000).reshape(count, dim)
    customers = np.fromiter((next(rng) % CUSTOMERS for _ in range(count)), np.int64, count)
    sources = []
    rows = np.empty((question_count, dim), np.int64)
    for i in range(question_count):
        source = next(rng) % count
        sources.append(source)
        rows[i] = passages[source] + steps(rng, dim, 2500)

    started = time.perf_counter()
    index = faiss.IndexFlatIP(dim)
    index.add(scale_rows(passages))
    questions = scale_rows(rows)
    scores = np.empty((question_count, TOP), np.float32)
    ids = np.empty((question_count, TOP), np.int64)
    scores[::2], ids[::2] = index.search(questions[::2], TOP)
    for i in range(1, question_count, 2):
        seen = np.packbits(customers == customers[sources[i]], bitorder="little")
        params = faiss.SearchParameters(sel=faiss.IDSelectorBitmap(seen))
        scores[i : i + 1], ids[i : i + 1] = index.search(questions[i : i + 1], TOP, params=params)
    found = 0
    total = 0.0
    checksum = 0
    for source, row_scores, row_ids in zip(sources, scores.tolist(), ids.tolist()):
        found += row_ids[0] == source
        total += sum(row_scores)
        for row in row_ids:
            checksum = (checksum * 31 + row) % 1000000007
    print(f"work_s {time.perf_counter() - started:.6f}", file=sys.stderr)
    print(
        f"flat_search vectors={count} dim={dim} questions={question_count} "
        f"found={found} sum={total:.3f} checksum={checksum}"
    )


main()
