"""Hugging Face tokenizers encoding the documents that the other versions encode."""
import sys
import time

import tokenizers
from tokenizers import Tokenizer, models, normalizers, pre_tokenizers

STARTS = 'b br c d f gl h k l m n p s st t w'.split()
MIDDLES = 'a e i o u ai ee ou'.split()
ENDS = ['', 'n', 'r', 's', 'ng', 'ck', 'ly', 'tion']
MARKS = ",.!?-()'"
CHINESE = '你好世界中文模型'
DOCUMENT_WORDS = 200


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


def make_document(words, rng):
    parts = []
    for i in range(DOCUMENT_WORDS):
        style = next(rng) % 32
        if i > 0:
            parts.append('\n' if style == 0 else ' ')
        r = next(rng)
        word = words[r % (1 + next(rng) % len(words))]
        if style == 1:
            word = str(next(rng) % 100000)
        elif style == 2:
            word = word.upper()
        elif style == 3:
            word = word.capitalize()
        elif style == 4:
            word = word.replace('e', 'é').replace('u', 'ü')
        elif style == 5:
            word = word.replace('a', 'à').replace('o', 'ö').replace('i', 'î').upper()
        elif style == 6:
            word = ''.join(CHINESE[next(rng) % 8] for _ in range(1 + next(rng) % 6))
        elif style == 7:
            word += 'z'
        parts.append(word)
        if style >= 26:
            parts.append(MARKS[style - 26])
        elif style == 25:
            parts.append("'s")
    return ''.join(parts)


def make_vocabulary(words):
    pieces = [*'abcdefghijklmnopqrstuvwxy0123456789', *map(str, range(10, 100))]
    pieces += [start + middle for start in STARTS for middle in MIDDLES]
    pieces += [end for end in ENDS if len(end) > 1]
    tokens = ['[PAD]', '[UNK]', '[CLS]', '[SEP]', *MARKS, *CHINESE[:6]]
    for piece in pieces:
        tokens += [piece, '##' + piece]
    tokens += words[:len(words) // 3]
    return {token: id for id, token in enumerate(dict.fromkeys(tokens))}


def main():
    count = int(sys.argv[1])
    rng = numbers(313)
    words = [make_word(rng) for _ in range(6000)]
    vocab = make_vocabulary(words)
    documents = [make_document(words, rng) for _ in range(count)]
    tokenizers.set_max_threads(1)
    tokenizer = Tokenizer(models.WordPiece(vocab, unk_token='[UNK]'))
    tokenizer.normalizer = normalizers.BertNormalizer()
    tokenizer.pre_tokenizer = pre_tokenizers.BertPreTokenizer()
    tokenizer = tokenizer.compile()
    started = time.perf_counter()
    encoded = [[2, *encoding.ids, 3] for encoding in tokenizer.encode_batch(documents)]
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    checksum = 0
    for ids in encoded:
        for id in ids:
            checksum = (checksum * 31 + id) % 1000000007
    print(f'wordpiece_encode documents={count} '
          f'bytes={sum(len(document.encode()) for document in documents)} '
          f'vocabulary={len(vocab)} tokens={sum(map(len, encoded))} '
          f'unknown={sum(ids.count(1) for ids in encoded)} checksum={checksum}')


main()
