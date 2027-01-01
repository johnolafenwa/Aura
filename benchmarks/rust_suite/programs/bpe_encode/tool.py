"""Hugging Face tokenizers encoding the text that the other versions encode."""
import sys
import time

from tokenizers import Regex, Tokenizer, models, pre_tokenizers

MERGES = 1000
GPT2_PATTERN = (r"'s|'t|'re|'ve|'m|'ll|'d| ?\p{L}+| ?\p{N}+| ?[^\s\p{L}\p{N}]+"
                r'|\s+(?!\S)|\s+')
STARTS = 'b br c d f gl h k l m n p s st t w'.split()
MIDDLES = 'a e i o u ai ee ou'.split()
ENDS = ['', 'n', 'r', 's', 'ng', 'ck', 'ly', 'tion']


def numbers(state):
    while True:
        state = state * 48271 % 2147483647
        yield state


def make_word(rng):
    word = ''
    for _ in range(1 + next(rng) % 3):
        r = next(rng)
        word += STARTS[r % 16] + MIDDLES[r // 16 % 8]
    return word + ENDS[next(rng) % 8]


def make_text(count, words, rng):
    parts = []
    for i in range(count):
        style = next(rng) % 40
        if i > 0:
            parts.append('\n' if style == 0 else ' ')
        if style == 1:
            parts.append(str(next(rng) % 100000))
        elif style == 2:
            parts.append(make_word(rng))
        else:
            r = next(rng)
            parts.append(words[r % (1 + next(rng) % len(words))])
        parts.append({3: ',', 4: ',', 5: '...'}.get(style, ''))
    return ''.join(parts)


def merged(piece, pair, new):
    result, i = [], 0
    while i < len(piece):
        if tuple(piece[i:i + 2]) == pair:
            result.append(new)
            i += 2
        else:
            result.append(piece[i])
            i += 1
    return result


def learn(words):
    pieces = [list((' ' + word).encode()) for word in words]
    merges = []
    for rank in range(MERGES):
        counts = {}
        for piece in pieces:
            for pair in zip(piece, piece[1:]):
                counts[pair] = counts.get(pair, 0) + 1
        if not counts:
            break
        best = min(counts, key=lambda pair: (-counts[pair], pair))
        merges.append(best)
        pieces = [merged(piece, best, 256 + rank) for piece in pieces]
    return merges


def byte_names():
    """GPT-2's printable character for each byte."""
    kept = [*range(33, 127), *range(161, 173), *range(174, 256)]
    names = {byte: chr(byte) for byte in kept}
    for byte in range(256):
        names.setdefault(byte, chr(256 + len(names) - len(kept)))
    return [names[byte] for byte in range(256)]


def main():
    count = int(sys.argv[1])
    rng = numbers(211)
    words = [make_word(rng) for _ in range(400)]
    tokens = byte_names()
    merges = []
    for left, right in learn(words):
        merges.append((tokens[left], tokens[right]))
        tokens.append(tokens[left] + tokens[right])
    text = make_text(count, words, rng)
    assert len(set(tokens)) == len(tokens)
    tokenizer = Tokenizer(models.BPE({token: i for i, token in enumerate(tokens)}, merges,
                                     byte_level=True))
    tokenizer.pre_tokenizer = pre_tokenizers.Split(Regex(GPT2_PATTERN), 'isolated')
    tokenizer = tokenizer.compile()
    started = time.perf_counter()
    ids = tokenizer.encode(text).ids
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    checksum = 0
    for token in ids:
        checksum = (checksum * 31 + token) % 1000000007
    print(f'bpe_encode words={count} bytes={len(text.encode())} tokens={len(ids)} '
          f'checksum={checksum}')


main()
