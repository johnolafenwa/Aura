"""Hugging Face tokenizers splitting the sentences that the other versions split."""
import sys
import time

import tokenizers
from tokenizers import Tokenizer, models, normalizers

STARTS = 'b br c d f gl h k l m n p s st t w'.split()
MIDDLES = 'a e i o u ai ee é'.split()
ENDS = ['', 'n', 'r', 's', 'ng', 'ck', 'ly', 'tion']
SPACE = '▁'


def numbers(state):
    while True:
        state = state * 48271 % 2147483647
        yield state


def make_word(rng):
    word = ''
    for _ in range(1 + next(rng) % 4):
        r = next(rng)
        word += STARTS[r % 16] + MIDDLES[r // 16 % 8]
    return word + ENDS[next(rng) % 8]


def make_sentence(words, rng):
    parts = []
    for _ in range(10 + next(rng) % 40):
        style = next(rng) % 24
        r = next(rng)
        word = words[r % (1 + next(rng) % len(words))]
        if style == 0:
            word = str(next(rng) % 5000)
        elif style == 1:
            word += ','
        elif style == 2:
            word = make_word(rng) + make_word(rng)
        elif style == 3:
            word += '世界'
        parts.append(word)
    return ' '.join(parts)


def make_pieces(words, rng):
    texts = ['<unk>', SPACE, ',', '.', '世', *'abcdefghijklmnopqrstuvwxyé']
    singles = len(texts)
    for start in STARTS:
        for middle in MIDDLES:
            texts += [start + middle, SPACE + start + middle]
    texts += ENDS
    for i, word in enumerate(words[:len(words) // 3]):
        texts.append(SPACE + word)
        if i % 4 == 0:
            texts.append(word)
    seen, pieces = {''}, []
    for i, text in enumerate(texts):
        if text not in seen:
            seen.add(text)
            lowest = 2400 if i < singles else 1000
            pieces.append((text, -(lowest + next(rng) % 1200) / 256))
    return pieces


def main():
    count = int(sys.argv[1])
    rng = numbers(317)
    words = [make_word(rng) for _ in range(6000)]
    pieces = make_pieces(words, rng)
    sentences = [make_sentence(words, rng) for _ in range(count)]
    tokenizers.set_max_threads(1)
    tokenizer = Tokenizer(models.Unigram(pieces, unk_id=0))
    tokenizer.normalizer = normalizers.Sequence(
        [normalizers.Prepend(SPACE), normalizers.Replace(' ', SPACE)])
    tokenizer = tokenizer.compile()
    started = time.perf_counter()
    encoded = [encoding.ids for encoding in tokenizer.encode_batch(sentences)]
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    checksum = 0
    for ids in encoded:
        for id in ids:
            checksum = (checksum * 31 + id) % 1000000007
    print(f'unigram_encode sentences={count} '
          f'bytes={sum(len(sentence.encode()) for sentence in sentences)} '
          f'vocabulary={len(pieces)} tokens={sum(map(len, encoded))} '
          f'unknown={sum(ids.count(0) for ids in encoded)} checksum={checksum}')


main()
