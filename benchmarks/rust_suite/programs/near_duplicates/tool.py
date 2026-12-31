"""datasketch finding the near duplicates that the other versions find, with the same hash."""
import sys
import time
import zlib

from datasketch import MinHash, MinHashLSH

NUMBERS = 128
BAND = 4
SIMILAR = 0.7


def numbers(state):
    while True:
        state = state * 48271 % 2147483647
        yield state


def make_documents(count, rng):
    documents = []
    for i in range(count):
        if i > 0 and next(rng) % 10 < 4:
            words = documents[next(rng) % i][:]
            for _ in range(next(rng) % 12):
                place = next(rng) % len(words)
                words[place] = f'w{next(rng) % 5000}'
        else:
            words = []
            for _ in range(80 + next(rng) % 120):
                r = next(rng)
                words.append(f'w{r % (1 + next(rng) % 5000)}')
        documents.append(words)
    return [' '.join(words) for words in documents]


def main():
    count = int(sys.argv[1])
    rng = numbers(337)
    documents = make_documents(count, rng)
    factors, offsets = [], []
    for _ in range(NUMBERS):
        factors.append((next(rng) * 2 + 1) & 0xFFFFFFFF)
        offsets.append(next(rng))

    started = time.perf_counter()
    permutations = MinHash(NUMBERS, hashfunc=zlib.crc32, scheme='affine32',
                           permutations=(factors, offsets)).permutations
    hashes = []
    for document in documents:
        words = document.split(' ')
        runs = {' '.join(words[i:i + 3]).encode() for i in range(len(words) - 2)}
        minhash = MinHash(NUMBERS, hashfunc=zlib.crc32, scheme='affine32',
                          permutations=permutations)
        minhash.update_batch(runs)
        hashes.append(minhash)
    index = MinHashLSH(num_perm=NUMBERS, params=(NUMBERS // BAND, BAND))
    parents = list(range(count))

    def root(at):
        while parents[at] != at:
            parents[at] = parents[parents[at]]
            at = parents[at]
        return at

    compared = similar = 0
    for i, minhash in enumerate(hashes):
        for earlier in index.query(minhash):
            compared += 1
            if minhash.jaccard(hashes[earlier]) >= SIMILAR:
                similar += 1
                a, b = root(i), root(earlier)
                parents[max(a, b)] = min(a, b)
        index.insert(i, minhash)
    roots = [root(i) for i in range(count)]
    kept = sum(root == i for i, root in enumerate(roots))
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)

    checksum = 0
    for value in roots + [int(value) for minhash in hashes for value in minhash.hashvalues]:
        checksum = (checksum * 31 + value) % 1000000007
    print(f'near_duplicates documents={count} compared={compared} similar={similar} '
          f'kept={kept} checksum={checksum}')


main()
