"""pandas making the same features from the same table."""
import sys
import time

import pandas as pd

NUMBERS = ['age', 'income', 'balance', 'visits']
CATEGORIES = ['city', 'plan']
CITIES = ['Lagos', 'Paris', '"St. John\'s, NL"', 'Osaka', 'São Paulo', 'Leeds',
          '"Portland, OR"', 'Accra', 'Pune', '']
PLANS = ['free', 'basic', 'team', 'company']
LIMIT = 3.0


def numbers(state):
    while True:
        state = state * 48271 % 2147483647
        yield state


def write_table(path, rows, rng):
    with open(path, 'w', encoding='utf-8') as file:
        file.write('customer,age,income,balance,visits,city,plan,label\n')
        for row in range(rows):
            age = '' if next(rng) % 10 == 0 else 18 + next(rng) % 70
            income = ('' if next(rng) % 10 == 0 else
                      f'{next(rng) % 1000 * (next(rng) % 1000)}.{next(rng) % 100:02d}')
            balance = ('' if next(rng) % 10 == 0 else
                       f'{next(rng) % 20000 - 5000}.{next(rng) % 10}')
            visits = next(rng) % 40
            city = next(rng)
            city = CITIES[city % (1 + next(rng) % 10)]
            plan = PLANS[next(rng) % 4]
            file.write(f'{row},{age},{income},{balance},{visits},{city},{plan},'
                       f'{next(rng) % 2}\n')


def main():
    directory, rows = sys.argv[1], int(sys.argv[2])
    path = f'{directory}/customers.csv'
    write_table(path, rows, numbers(308))
    started = time.perf_counter()
    table = pd.read_csv(path)
    columns = {}
    gaps = clipped = 0
    for name in NUMBERS:
        column = table[name]
        missing = column.isna()
        filled = column.fillna(column.median())
        scaled = (filled - filled.mean()) / filled.std()
        clipped += int((scaled.abs() > LIMIT).sum())
        columns[name] = scaled.clip(-LIMIT, LIMIT).astype('float32')
        if missing.any():
            gaps += int(missing.sum())
            columns[f'{name}_missing'] = missing.astype('float32')
    categories = pd.get_dummies(table[CATEGORIES].fillna('unknown'), dtype='float32')
    features = pd.concat([pd.DataFrame(columns), categories], axis=1)
    values = features.to_numpy('float64')
    positive = (table['label'] == 1).to_numpy()
    square = float((values * values).sum()) / rows
    means = values[positive].mean(axis=0)
    link = sum(float(mean) * (place + 1) for place, mean in enumerate(means))
    name_bytes = sum(len(name.encode()) for name in features.columns)
    print(f'csv_features rows={rows} features={len(features.columns)} name_bytes={name_bytes} '
          f'gaps={gaps} clipped={clipped} positive={int(positive.sum())} square={square:.3f} '
          f'link={link:.4f}')
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)


main()
