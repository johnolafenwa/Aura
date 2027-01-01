"""sacreBLEU and RapidFuzz scoring the answers that the other versions score."""
import sys
import time

from rapidfuzz.distance import LCSseq, Levenshtein
from sacrebleu.metrics import BLEU

STARTS = 'b br c d f gl h k l m n p s st t w'.split()
MIDDLES = 'a e i o u ai ee ou'.split()


def numbers(state):
    while True:
        state = state * 48271 % 2147483647
        yield state


def make_word(id):
    word = ''
    while True:
        word += STARTS[id % 16] + MIDDLES[id // 16 % 8]
        id //= 128
        if id == 0:
            return word


def make_pair(words, rng):
    answer, reference = [], []
    changes = next(rng) % 12
    for _ in range(8 + next(rng) % 40):
        r = next(rng)
        word = words[r % (1 + next(rng) % len(words))]
        other = words[next(rng) % 200]
        style = next(rng) % 32 if next(rng) % 12 < changes else 32
        if style < 8:
            answer.append(other)
        elif style < 12:
            answer += [other, word]
        elif style < 18:
            answer.append(word[1:] + 'a')
        elif style < 22:
            answer.append(word.upper())
        elif style >= 26:
            answer.append(word)
        reference.append(word)
    return ' '.join(answer), ' '.join(reference)


def main():
    count = int(sys.argv[1])
    rng = numbers(359)
    words = [make_word(id) for id in range(5000)]
    pairs = [make_pair(words, rng) for _ in range(count)]

    started = time.perf_counter()
    sentence = BLEU(lowercase=True, tokenize='none', effective_order=True)
    corpus = BLEU(lowercase=True, tokenize='none', effective_order=True)
    corpus_score = corpus.corpus_score([answer for answer, _ in pairs],
                                       [[reference for _, reference in pairs]])
    bleu = rouge = edits_sum = 0.0
    checksum = 0
    for answer, reference in pairs:
        bleu += sentence.sentence_score(answer, [reference]).score
        answer, reference = answer.lower(), reference.lower()
        answer_words, reference_words = answer.split(), reference.split()
        common = LCSseq.similarity(answer_words, reference_words)
        rouge += 2 * common / (len(answer_words) + len(reference_words))
        edits = Levenshtein.distance(answer, reference)
        edits_sum += edits / max(len(answer), len(reference))
        checksum = (checksum * 31 + common) % 1000000007
        checksum = (checksum * 31 + edits) % 1000000007
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)

    for shared in corpus_score.counts:
        checksum = (checksum * 31 + shared) % 1000000007
    print(f'text_scores pairs={count} words={corpus_score.ref_len} '
          f'corpus_bleu={corpus_score.score:.4f} mean_bleu={bleu / count:.4f} '
          f'rouge_l={rouge / count:.5f} edits={edits_sum / count:.5f} checksum={checksum}')


main()
