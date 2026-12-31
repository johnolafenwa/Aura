"""Writes src/text/unicode_data.au.

    pip install tokenizers==0.23.3
    python3 scripts/unicode_tables.py

The character classes are read out of the reference tokenizer's own regular
expressions, so that both split text at the same places. The composition tables
come from Python's `unicodedata`. Every character is checked against the
reference's NFC, which follows an older Unicode: a character or a mark that it
does not know is left alone here too.
"""

import itertools
import pathlib
import textwrap
import unicodedata

from tokenizers import Regex, normalizers, pre_tokenizers

EVERY = [code for code in range(0x110000) if not 0xD800 <= code < 0xE000]
OUTPUT = pathlib.Path(__file__).parent.parent / "src/text/unicode_data.au"


def matching(pattern):
    """The codes of the characters the reference's regular expression matches."""
    text = "".join(map(chr, EVERY))
    split = pre_tokenizers.Split(Regex(pattern), "removed", invert=True)
    return [ord(letter) for part, _ in split.pre_tokenize_str(text) for letter in part]


def syllable(code):
    return 0xAC00 <= code < 0xD7A4


def combining(code, reference):
    """The class of a combining mark, or 0 for one the reference does not move."""
    order = unicodedata.combining(chr(code))
    if order in (0, 240):
        return order
    # U+0345 has the highest class, so every other mark goes before it.
    text = "x\u0345" + chr(code)
    return order if reference.normalize_str(text) == unicodedata.normalize("NFC", text) else 0


def table(name, comment, numbers):
    lines = textwrap.wrap(" ".join(map(str, numbers)), 116)
    return "\n".join([f"# {comment}", f'public const {name}: str = """', *lines, '"""']) + "\n"


def main():
    reference = normalizers.NFC()
    apart = normalizers.NFD()
    for code in EVERY:
        letter = chr(code)
        assert reference.normalize_str(letter) == unicodedata.normalize("NFC", letter), hex(code)

    marks = []
    orders = {code: combining(code, reference) for code in EVERY}
    for code in EVERY:
        order = orders[code]
        if order and marks and marks[-1][1] == code - 1 and marks[-1][2] == order:
            marks[-1][1] = code
        elif order:
            marks.append([code, code, order])

    decomposed = []
    composed = []
    for code in EVERY:
        letter = chr(code)
        parts = apart.normalize_str(letter)
        if syllable(code) or parts == letter:
            continue
        decomposed += [code, *map(ord, parts), *[0] * (4 - len(parts))]
        step = unicodedata.decomposition(letter).split()
        if len(step) == 2 and unicodedata.normalize("NFC", letter) == letter:
            first, second = (int(part, 16) for part in step)
            assert reference.normalize_str(chr(first) + chr(second)) == letter, hex(code)
            composed.append((first << 21 | second, code))
    composed.sort()

    joining = {pair & 0x1FFFFF for pair, _ in composed} | {*range(0x1161, 0x1176), *range(0x11A8, 0x11C3)}
    unstable = [
        code
        for code in EVERY
        if code in joining or orders[code] or unicodedata.normalize("NFC", chr(code)) != chr(code)
    ]
    classes = [0] * 0x110000
    for bits, codes in (
        (1, matching(r"\p{L}+")), (2, matching(r"\p{N}+")), (3, matching(r"\s+")), (4, [10, 13]), (8, unstable),
    ):
        for code in codes:
            classes[code] |= bits
    runs = [(len(list(same)), bits) for bits, same in itertools.groupby(classes)]
    if runs[-1][1] == 0:
        runs.pop()
    flat = lambda rows: [number for row in rows for number in row]
    parts = [
        '"""Unicode tables, written by scripts/unicode_tables.py.\n\nEach is a text of whole numbers, which `unicode.numbers` reads.\n"""\n',
        table("CLASSES", "How many characters in a row have a class, and the class, from U+0000 on.", flat(runs)),
        table("MARKS", "First, last and combining class of each range of combining marks.", flat(marks)),
        table("DECOMPOSED", "A character and its full decomposition, filled up with zeros to four.", decomposed),
        table("COMPOSED", "Two characters, as first * 2097152 + second, and the one they form. Sorted.", flat(composed)),
    ]
    OUTPUT.write_text("\n".join(parts), encoding="utf-8")


if __name__ == "__main__":
    main()
