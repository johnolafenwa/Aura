"""NumPy doing the same ratings: whole rounds of draws at once, and all fits together."""
import math
import sys
import time

import numpy as np

MODELS = 40
ELO_STEP = 4.0
FIT_STEPS = 60
MODULUS = 2147483647
FIRST, SECOND, TIE = range(3)


class Rng:
    def __init__(self, state):
        self.state = state

    def next(self):
        self.state = self.state * 48271 % MODULUS
        return self.state


def make_votes(count, rng):
    votes = []
    while len(votes) < count:
        first = rng.next() % MODELS
        second = rng.next() % (1 + rng.next() % MODELS)
        if first == second:
            continue
        draw = rng.next() % 100
        lead = first - second
        outcome = TIE
        if draw < 40 + lead:
            outcome = FIRST
        elif draw >= 60 + lead // 2:
            outcome = SECOND
        votes.append((first, second, outcome))
    return votes


def elo_ratings(votes):
    ratings = [1000.0] * MODELS
    points = (1.0, 0.0, 0.5)
    for first, second, outcome in votes:
        expected = 1.0 / (1.0 + 10.0 ** ((ratings[second] - ratings[first]) / 400.0))
        change = ELO_STEP * (points[outcome] - expected)
        ratings[first] += change
        ratings[second] -= change
    return ratings


def fit(counts):
    """Ratings for each row of counts, which has one count per first model, second and outcome."""
    counts = counts.reshape(-1, MODELS, MODELS, 3)
    games = counts.sum(3).astype(float)
    games += games.transpose(0, 2, 1) + 0.1 * (1 - np.eye(MODELS))
    ties = 0.5 * counts[..., TIE]
    wins = (counts[..., FIRST] + ties).sum(2) + (counts[..., SECOND] + ties).sum(1)
    wins += 0.05 * (MODELS - 1)
    strength = np.ones_like(wins)
    for _ in range(FIT_STEPS):
        strength = wins / (games / (strength[:, :, None] + strength[:, None, :])).sum(2)
        strength /= strength.mean(1, keepdims=True)
    ratings = 400.0 * np.log10(strength)
    return ratings - ratings.mean(1, keepdims=True) + 1000.0


def intervals(codes, rounds, rng):
    # The next len(codes) numbers are the current one times these powers.
    powers = np.ones(1, dtype=np.int64)
    while len(powers) < len(codes):
        powers = np.concatenate([powers, powers * pow(48271, len(powers), MODULUS) % MODULUS])
    powers = powers[:len(codes)] * 48271 % MODULUS
    size = MODELS * MODELS * 3
    ratings = []
    for start in range(0, rounds, 32):
        counts = []
        for _ in range(min(32, rounds - start)):
            numbers = powers * rng.state % MODULUS
            rng.state = int(numbers[-1])
            counts.append(np.bincount(codes[numbers % len(codes)], minlength=size))
        ratings.append(fit(np.stack(counts)))
    ratings = np.sort(np.concatenate(ratings), axis=0)
    cut = rounds * 25 // 1000
    return ratings[cut], ratings[rounds - 1 - cut]


def main():
    count, rounds = int(sys.argv[1]), int(sys.argv[2])
    rng = Rng(397)
    votes = make_votes(count, rng)
    started = time.perf_counter()
    elo = elo_ratings(votes)
    table = np.array(votes)
    codes = (table[:, 0] * MODELS + table[:, 1]) * 3 + table[:, 2]
    ratings = fit(np.bincount(codes, minlength=MODELS * MODELS * 3))[0]
    low, high = intervals(codes, rounds, rng)
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    places = 1 + (low[None, :] > high[:, None]).sum(1)
    checksum = 0
    for model in range(MODELS):
        for value in (elo[model], ratings[model], low[model], high[model]):
            checksum = (checksum * 31 + math.floor(value * 100.0 + 0.5)) % 1000000007
        checksum = (checksum * 31 + int(places[model])) % 1000000007
    best = int(ratings.argmax())
    print(f'arena_ratings votes={count} rounds={rounds} best={best} rating={ratings[best]:.2f} '
          f'elo={elo[best]:.2f} widest={(high - low).max():.2f} '
          f'first_place={(places == 1).sum()} checksum={checksum}')


main()
