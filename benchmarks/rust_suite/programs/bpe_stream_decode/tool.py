"""Hugging Face tokenizers decoding the ids that the other versions decode, with DecodeStream."""
import sys
import time

from tokenizers import Tokenizer, decoders, models

STARTS = 'b br c d f gl h k l m n p s st t w'.split()
MIDDLES = 'a e i o u ai ee ou'.split()
LETTERS = 'éüñßджяλπ你好世界語のん한국€…🎉🚀😀🌍👍🔥'
WORDS = 4000


def numbers(state):
    while True:
        state = state * 48271 % 2147483647
        yield state


def make_word(rng):
    word = ''
    for _ in range(1 + next(rng) % 3):
        r = next(rng)
        word += STARTS[r % 16] + MIDDLES[r // 16 % 8]
    return word


def spellings(add, letter):
    whole = letter.encode()
    ways = [[add(whole)], list(whole)]
    for cut in range(1, len(whole)):
        rest = add(whole[cut:])
        ways.append([add(whole[:cut]), rest])
        ways.append([add(b' ' + whole[:cut]), rest])
    return ways


def make_reply(count, words, letters, rng):
    ids = []
    while len(ids) < count:
        style = next(rng) % 8
        if style < 5:
            r = next(rng)
            ids.append(words[r % (1 + next(rng) % len(words))])
        elif style == 5:
            ids.append([44, 46, 33, 10][next(rng) % 4])
        else:
            for _ in range(1 + next(rng) % 4):
                ways = letters[next(rng) % len(letters)]
                ids.extend(ways[next(rng) % len(ways)])
    return ids


def byte_names():
    """GPT-2's printable character for each byte."""
    kept = [*range(33, 127), *range(161, 173), *range(174, 256)]
    names = {byte: chr(byte) for byte in kept}
    for byte in range(256):
        names.setdefault(byte, chr(256 + len(names) - len(kept)))
    return names


def main():
    count, length = int(sys.argv[1]), int(sys.argv[2])
    rng = numbers(311)
    ids = {}

    def add(token):
        return ids.setdefault(token, len(ids))

    for byte in range(256):
        add(bytes([byte]))
    letters = [spellings(add, letter) for letter in LETTERS]
    words = [add((' ' + make_word(rng)).encode()) for _ in range(WORDS)]
    replies = [make_reply(length, words, letters, rng) for _ in range(count)]
    names = byte_names()
    vocab = {''.join(names[byte] for byte in token): id for token, id in ids.items()}
    tokenizer = Tokenizer(models.BPE(vocab, [], byte_level=True))
    tokenizer.decoder = decoders.ByteLevel()
    tokenizer = tokenizer.compile()

    started = time.perf_counter()
    streams = [(tokenizer.decode_stream(), []) for _ in range(count)]
    held = 0
    for at in range(max(map(len, replies))):
        for reply, (stream, pieces) in zip(replies, streams):
            if at < len(reply):
                piece = stream.step(reply[at])
                if piece is None:
                    held += 1
                else:
                    pieces.append(piece)
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)

    pieces = [piece.encode() for _, pieces in streams for piece in pieces]
    checksum = 0
    for piece in pieces:
        for byte in piece:
            checksum = (checksum * 31 + byte) % 1000000007
        checksum = (checksum * 31 + 256) % 1000000007
    print(f'bpe_stream_decode streams={count} tokens={sum(map(len, replies))} '
          f'vocabulary={len(ids)} pieces={len(pieces)} held={held} '
          f'bytes={sum(map(len, pieces))} checksum={checksum}')


main()
