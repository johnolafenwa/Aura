"""NumPy memmap batches, as nanoGPT's get_batch makes them."""
import sys
import time

import numpy as np

ROWS = 16
WINDOW = 256
VOCABULARY = 50257
END_OF_TEXT = 50256
IGNORE = -100


def write_tokens(path, count, state):
    tokens = np.empty(count, dtype=np.uint16)
    for i in range(count):
        state = state * 48271 % 2147483647
        tokens[i] = END_OF_TEXT if state % 307 == 0 else state % (VOCABULARY - 1)
    tokens.tofile(path)
    return state


def main():
    directory, count, batches = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
    path = f'{directory}/train.bin'
    state = write_tokens(path, count, 302)
    ignored = input_sum = checksum = 0
    weights = np.arange(1, ROWS * WINDOW + 1).reshape(ROWS, WINDOW)
    started = time.perf_counter()
    data = np.memmap(path, dtype=np.uint16, mode='r')
    for _ in range(batches):
        starts = []
        for _ in range(ROWS):
            state = state * 48271 % 2147483647
            starts.append(state % (len(data) - WINDOW))
        inputs = np.stack([data[i:i + WINDOW].astype(np.int64) for i in starts])
        targets = np.stack([data[i + 1:i + 1 + WINDOW].astype(np.int64) for i in starts])
        ends = inputs == END_OF_TEXT
        targets[ends] = IGNORE
        ends = targets == IGNORE
        ignored += int(np.count_nonzero(ends))
        input_sum += int(inputs.sum())
        weighted = int(np.where(ends, 0, targets * weights).sum())
        checksum = (checksum * 31 + weighted) % 1000000007
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    print(f'token_windows tokens={count} batches={batches} ignored={ignored} '
          f'input_sum={input_sum} checksum={checksum}')


main()
