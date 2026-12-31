"""pandas merge_asof joining the same events and updates."""
import sys
import time

import numpy as np
import pandas as pd


def numbers(state):
    while True:
        state = state * 48271 % 2147483647
        yield state


def make_log(name, count, users, gap, rng):
    times, ids, values = [], [], []
    now = 0
    for _ in range(count):
        now += next(rng) % (2 * gap + 1)
        times.append(now)
        user = next(rng)
        ids.append(user % (1 + next(rng) % users))
        values.append(next(rng))
    log = pd.DataFrame({'time': times, 'user': ids, name: values})
    log[name] = log[name] % 2 if name == 'label' else log[name] % 100000 - 20000
    return log


def main():
    count, users = int(sys.argv[1]), int(sys.argv[2])
    rng = numbers(312)
    events = make_log('label', count, users, 10, rng)
    spends = make_log('spend', count * 2, users, 5, rng)
    scores = make_log('score', count // 5, users, 50, rng)
    started = time.perf_counter()
    spends['spend_time'] = spends['time']
    rows = pd.merge_asof(events, spends, on='time', by='user', tolerance=users * 20)
    rows = pd.merge_asof(rows, scores, on='time', by='user', tolerance=users * 200)
    places = np.arange(len(rows))
    spend = rows['spend'].fillna(0).astype('int64')
    score = rows['score'].fillna(0).astype('int64')
    found = int(rows['spend'].notna().sum())
    age = int((rows['time'] - rows['spend_time']).sum())
    positive = rows['label'] == 1
    mean = int(spend[positive].sum()) / (100 * int(positive.sum()))
    weighted = int((spend * (places % 1000 + 1)).sum() + (score * (places % 97)).sum())
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    print(f'feature_join events={len(rows)} spends={found} '
          f'scores={int(rows["score"].notna().sum())} mean_age={age // found} '
          f'positive_mean={mean:.4f} weighted={weighted}')


main()
