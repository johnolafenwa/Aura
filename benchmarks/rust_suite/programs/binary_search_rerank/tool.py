"""NumPy searching the vectors that the other versions search, on one thread.

Faiss picks among equal distances in its own order, so it cannot give the same line."""
import sys
import time

import numpy as np

TOP = 10
SHORTLIST = 100
TOPICS = 200


def numbers(state):
    while True:
        state = state * 48271 % 2147483647
        yield state


def raw(rng, count):
    return np.fromiter((next(rng) for _ in range(count)), np.int64, count)


def make_vectors(rng, count, dim, topics):
    numbers = raw(rng, count * (dim + 1)).reshape(count, dim + 1)
    return (topics[numbers[:, 0] % TOPICS] + numbers[:, 1:] % 91 - 45).astype(np.float32)


def pack_bits(vectors):
    packed = np.packbits(vectors > 0, axis=1, bitorder="little")
    return np.ascontiguousarray(packed).view(np.uint64)


def smallest(distances, ids, limit):
    """The ids with the smallest distances. The lower id wins when two are equal."""
    keys = (distances.astype(np.int64) << 32) + ids
    if len(keys) > limit:
        keys = np.partition(keys, limit - 1)[:limit]
    keys.sort()
    return keys >> 32, keys & 0xFFFFFFFF


def compare(vectors, ids, question):
    gaps = vectors - question
    return smallest(np.einsum("ij,ij->i", gaps, gaps), ids, TOP)


def main():
    count, dim, question_count = map(int, sys.argv[1:])
    rng = numbers(8601)
    topics = (raw(rng, TOPICS * dim) % 121 - 60).reshape(TOPICS, dim)
    vectors = make_vectors(rng, count, dim, topics)
    questions = make_vectors(rng, question_count, dim, topics)

    started = time.perf_counter()
    bits = pack_bits(vectors)
    all_ids = np.arange(count)
    found = different = total = checksum = 0
    for row, (question, own) in enumerate(zip(questions, pack_bits(questions))):
        counts = np.bitwise_count(bits ^ own).sum(axis=1)
        counts, shortlist = smallest(counts, all_ids, SHORTLIST)
        different += int(counts.sum())
        distances, best = compare(vectors[shortlist], shortlist, question)
        total += int(distances.sum())
        for i in best.tolist():
            checksum = (checksum * 31 + i) % 1000000007
        if row % 10 == 0:
            found += len(np.intersect1d(compare(vectors, all_ids, question)[1], best))
    print(f"work_s {time.perf_counter() - started:.6f}", file=sys.stderr)
    recall = found / ((question_count + 9) // 10 * TOP)
    print(
        f"binary_search_rerank vectors={count} dim={dim} questions={question_count} "
        f"recall={recall:.4f} different={different} sum={total} checksum={checksum}"
    )


main()
