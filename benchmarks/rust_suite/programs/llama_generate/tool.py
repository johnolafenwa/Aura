"""PyTorch running the model that the other versions run, on one thread."""
import sys
import time

import numpy as np
import torch
import torch.nn.functional as F

VOCAB = 1024
HEAD_SIZE = 32


def numbers(state):
    while True:
        state = state * 48271 % 2147483647
        yield state


def matrix(rng, rows, columns, scale):
    raw = np.fromiter((next(rng) for _ in range(rows * columns)), np.int64, rows * columns)
    values = (raw % 20001 - 10000) / 10000.0 * scale
    return torch.from_numpy(values.astype(np.float32).reshape(rows, columns))


class Layer:
    def __init__(self, rng, dim, hidden, spread, length):
        self.query = matrix(rng, dim, dim, spread)
        self.key = matrix(rng, dim, dim, spread)
        self.value = matrix(rng, dim, dim, spread)
        self.output = matrix(rng, dim, dim, spread)
        self.gate = matrix(rng, hidden, dim, spread)
        self.up = matrix(rng, hidden, dim, spread)
        self.down = matrix(rng, dim, hidden, spread)
        self.attention_norm = matrix(rng, 1, dim, 0.1)[0] + 1.0
        self.feed_norm = matrix(rng, 1, dim, 0.1)[0] + 1.0
        heads = dim // HEAD_SIZE
        self.keys = torch.zeros(heads, length, HEAD_SIZE)
        self.values = torch.zeros(heads, length, HEAD_SIZE)


class Model:
    def __init__(self, dim, layers, length):
        rng = numbers(6101)
        hidden = dim * 8 // 3 // 32 * 32
        spread = 1.7 / dim ** 0.5
        self.embedding = matrix(rng, VOCAB, dim, 1.0)
        self.layers = [Layer(rng, dim, hidden, spread, length) for _ in range(layers)]
        self.final_norm = matrix(rng, 1, dim, 0.1)[0] + 1.0
        self.head = matrix(rng, VOCAB, dim, spread)
        half = HEAD_SIZE // 2
        rates = 10000.0 ** (-torch.arange(half, dtype=torch.float64) / half)
        angles = torch.outer(torch.arange(length, dtype=torch.float64), rates)
        self.turns = torch.polar(torch.ones_like(angles), angles).to(torch.complex64)

    def rotate(self, x, position):
        pairs = torch.view_as_complex(x.view(-1, HEAD_SIZE // 2, 2))
        return torch.view_as_real(pairs * self.turns[position]).view(-1, 1, HEAD_SIZE)

    def forward(self, token, position):
        x = self.embedding[token]
        for layer in self.layers:
            normed = rms_norm(x, layer.attention_norm)
            query = self.rotate(F.linear(normed, layer.query), position)
            layer.keys[:, position] = self.rotate(F.linear(normed, layer.key), position)[:, 0]
            layer.values[:, position] = F.linear(normed, layer.value).view(-1, HEAD_SIZE)
            mixed = F.scaled_dot_product_attention(
                query, layer.keys[:, :position + 1], layer.values[:, :position + 1])
            x = x + F.linear(mixed.reshape(-1), layer.output)
            normed = rms_norm(x, layer.feed_norm)
            gate = F.silu(F.linear(normed, layer.gate))
            x = x + F.linear(gate * F.linear(normed, layer.up), layer.down)
        return F.linear(rms_norm(x, self.final_norm), self.head)


def rms_norm(x, weights):
    return F.rms_norm(x, x.shape, weights, 0.00001)


def main():
    torch.set_num_threads(1)
    dim, layers, prompt, count = map(int, sys.argv[1:])
    model = Model(dim, layers, prompt + count)
    rng = numbers(6102)
    tokens = [next(rng) % VOCAB for _ in range(prompt)]
    checksum, total = 0, 0.0
    with torch.inference_mode():
        started = time.perf_counter()
        for i, token in enumerate(tokens):
            scores = model.forward(token, i)
        for i in range(count):
            token = int(scores.argmax())
            checksum = (checksum * 31 + token) % 1000000007
            total += float(scores[token])
            scores = model.forward(token, prompt + i)
        print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    print(f'llama_generate dim={dim} layers={layers} prompt={prompt} new={count} '
          f'checksum={checksum} scores={total:.1f}')


main()
