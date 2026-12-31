"""Gzip decompression: many reads of one compressed log (see gunzip.au)."""
import gzip
import sys


class Rng:
    def __init__(self, state):
        self.state = state

    def next(self):
        self.state = self.state * 48271 % 2147483647
        return self.state


def log(n):
    paths = ["/", "/index.html", "/api/orders", "/api/users/profile", "/static/app.js"]
    rng = Rng(17)
    lines = bytearray()
    for i in range(n):
        path = paths[rng.next() % 5]
        status = [200, 200, 200, 304, 404, 500][rng.next() % 6]
        size = rng.next() % 100000
        lines += f"{1700000000 + i} GET {path} {status} {size}\n".encode()
    return bytes(lines)


def main():
    plain = log(int(sys.argv[1]))
    packed = gzip.compress(plain, 6)
    total = 0
    same = True
    for i in range(40):
        data = gzip.decompress(packed)
        total += len(data) + data[i * 7 % len(data)]
        if i == 0:
            same = data == plain
    print(f"gunzip bytes={len(plain)} total={total} same={str(same).lower()}")


main()
