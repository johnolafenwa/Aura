"""Golden documents plus an independent pagination and geometry model."""
from pathlib import Path
import subprocess
import sys
import tempfile
from functools import lru_cache


EXAMPLE = """
; A link referring to a heading and an inherited style
PAGE 30 20 2 1 0
STYLE title body align=center after=1
SET note Hi
H 1 a title $note
P body *Big =cat@a
RULE 1
FIGURE 6 3 right
"""
DISPLAY = """PAGE 1 30 20
LINE 1 1 1 13 2 3 4
WORD 1 13 2 3 3 regular - Hi
LINE 2 2 1 2 7 16 4
WORD 2 2 7 8 3 bold - Big
WORD 3 12 7 6 3 mono a cat
BOX 3 1 2 11 26 1 rule
BOX 4 1 22 12 6 3 figure
"""

TABLE = """PAGE 24 24 2 1 0
STYLE narrow body align=right
TABLE narrow 1,1
ROW a b c d | *hi
ROW a | =ii
END
"""
CELLS = """PAGE 1 24 24
BOX 1 1 2 2 10 10 cell
LINE 1 1 1 5 3 6 4
WORD 1 5 3 2 3 regular - a
WORD 2 9 3 2 3 regular - b
LINE 2 1 1 5 7 6 4
WORD 3 5 7 2 3 regular - c
WORD 4 9 7 2 3 regular - d
BOX 1 1 12 2 10 10 cell
LINE 3 1 1 16 3 5 4
WORD 5 16 3 5 3 bold - hi
BOX 1 1 2 12 10 6 cell
LINE 4 1 1 9 13 2 4
WORD 6 9 13 2 3 regular - a
BOX 1 1 12 12 10 6 cell
LINE 5 1 1 17 13 4 4
WORD 7 17 13 4 3 mono - ii
"""
COLUMNS = """PAGE 26 12 2 2 2
P body aa bb cc dd ee ff
NEXT
RULE 2
BREAK
"""
FLOW = """PAGE 1 26 12
LINE 1 1 1 2 2 10 4
WORD 1 2 2 4 3 regular - aa
WORD 2 8 2 4 3 regular - bb
LINE 2 1 1 2 6 10 4
WORD 3 2 6 4 3 regular - cc
WORD 4 8 6 4 3 regular - dd
LINE 3 1 2 14 2 10 4
WORD 5 14 2 4 3 regular - ee
WORD 6 20 2 4 3 regular - ff
PAGE 2 26 12
BOX 2 1 2 2 10 2 rule
PAGE 3 26 12
"""


def summary(display):
    blocks = lines = words = pages = boxes = h = 0
    for byte in display.encode("ascii"):
        h = (h * 131 + byte) % 1000000007
    for line in display.splitlines():
        fields = line.split()
        if fields[0] == "PAGE":
            pages += 1
        elif fields[0] == "BOX":
            boxes += 1
            blocks = int(fields[1])
        elif fields[0] == "LINE":
            lines += 1
            blocks = int(fields[2])
        else:
            words += 1
    return (f"document_layout pages={pages} blocks={blocks} lines={lines} "
            f"words={words} boxes={boxes} checksum={h}\n")


def coverage(display, step):
    """The oracle uses a literal grid of unit cells for these small pages."""
    records = display.splitlines()
    _, _, width, height = map(int, ["0", *records[0].split()[1:]])
    ink = set()
    for line in records[1:]:
        row = line.split()
        if row[0] not in ("WORD", "BOX"):
            continue
        start = 2 if row[0] == "WORD" else 3
        x, y, w, h = map(int, row[start:start+4])
        ink.update((i, j) for i in range(x, x+w) for j in range(y, y+h))
    output = ""
    for y in range(0, height, step):
        for x in range(0, width, step):
            tile = {(i, j) for i in range(x, min(x + step, width))
                    for j in range(y, min(y + step, height))}
            count = len(tile & ink)
            output += ("." if not count else "#" if count == len(tile)
                       else "+" if 2 * count >= len(tile) else "-")
        output += "\n"
    return output


EDITOR = """PAGE 50 22 1 1 0
H 1 first body Chapter
P body Start here. This is short!
H 2 child body Topic
P body jump@first
BREAK
H 1 last body Closing
P body Done.
"""


def editor_cases():
    yield "navigate 3 home end next parent pagedown pageup", EDITOR, (
        "2 1 2 Start\n6 1 2 short!\n7 1 3 Topic\n1 1 1 Chapter\n9 2 5 Closing\n1 1 1 Chapter\n")
    yield "navigate 8 link right left parent prev", EDITOR, (
        "1 1 1 Chapter\n2 1 2 Start\n1 1 1 Chapter\n1 1 1 Chapter\n1 1 1 Chapter\n")
    yield "navigate 1 down up down left", EXAMPLE, (
        "3 1 2 cat\n1 1 1 Hi\n3 1 2 cat\n2 1 2 Big\n")
    yield "navigate 3 left right invalid", TABLE, "error syntax\n"
    yield "navigate 0 right", TABLE, "error range\n"
    for word, unit, bounds in [
            (2, "line", "2 6"), (8, "block", "8 8"), (6, "sentence", "4 6"),
            (2, "sentence", "2 3"), (1, "section", "1 8"), (8, "section", "7 8"),
            (9, "page", "9 10"), (4, "document", "1 10"), (2, "cell", "2 2")]:
        yield f"expand {word} {unit}", EDITOR, bounds + "\n"
    yield "expand 3 cell", TABLE, "1 4\n"
    yield "expand 4 column", COLUMNS, "1 4\n"
    yield "expand 5 block", COLUMNS, "1 6\n"
    yield "expand 1 missing", EXAMPLE, "error syntax\n"
    yield "caret 1 11 7", EXAMPLE, "2 after 10 7 3\n"
    yield "caret 1 16 3", EXAMPLE, "1 after 16 2 3\n"
    yield "caret 1 0 4", EXAMPLE, "2 before 2 7 3\n"
    yield "caret 3 0 0", COLUMNS, "none\n"
    yield "preflight", COLUMNS, "single 1 3\nblank 3\n"
    yield "preflight", EXAMPLE, ""
    yield "preflight", """PAGE 28 14 1 1 0
H 3 x body Hi
P body one One two
H 5 y body Next
RULE 1
BREAK
""", "level 1 x\nlevel 1 y\nstranded 1 y\nrepeat 1 3\nblank 3\n"
    yield "impose 4", COLUMNS, "1 1 front - 1\n1 1 back 2 3\n"
    yield "impose 8", COLUMNS, "1 1 front - 1\n1 1 back 2 -\n1 2 front - 3\n1 2 back - -\n"
    yield "impose 4", COLUMNS+"BREAK\nBREAK", (
        "1 1 front 4 1\n1 1 back 2 3\n2 1 front - 5\n2 1 back - -\n")
    yield "impose 6", EXAMPLE, "error range\n"
    yield "contents 12", EDITOR, "Chapter .. 1\n  Topic .. 1\nClosing .. 2\n"
    yield "contents 8", EDITOR, "Cha~ . 1\n  T~ . 1\nClo~ . 2\n"
    yield "contents 8", "PAGE 20 20 0 1 0\nH 6 y body Long", "error overflow\n"
    yield "svg 1", "PAGE 24 20 1 1 0\nP body =a&b *<>\nRULE 1", """<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 20">
<text x="1" y="4" font-family="monospace" font-weight="normal" font-size="3" textLength="6" lengthAdjust="spacingAndGlyphs">a&amp;b</text>
<text x="9" y="4" font-family="sans-serif" font-weight="bold" font-size="3" textLength="6" lengthAdjust="spacingAndGlyphs">&lt;&gt;</text>
<rect x="1" y="5" width="22" height="1" fill="black"/>
</svg>
"""


def exchange_cases():
    yield "html", EXAMPLE, """<article>
<h1 id="a">Hi</h1>
<p><b>Big</b> <a href="#a"><code>cat</code></a></p>
<hr data-height="1">
<figure data-width="6" data-height="3" data-align="right"></figure>
</article>
"""
    yield "html", TABLE, """<article>
<table>
<tr><td>a b c d</td><td><b>hi</b></td></tr>
<tr><td>a</td><td><code>ii</code></td></tr>
</table>
</article>
"""
    yield "html", """PAGE 40 40 2 1 0
STYLE a body face=bold
ITEM a & +x<> *y
NEXT
BREAK
""", """<article>
<dl><dt><b>&amp;</b></dt><dd>x&lt;&gt; <b>y</b></dd></dl>
<br data-break="column">
<br data-break="page">
</article>
"""
    yield "ps", EXAMPLE, """%!PS-Adobe-3.0
%%Pages: 1
%%BoundingBox: 0 0 30 20
%%EndComments
/F { findfont exch scalefont setfont } bind def
/S { dup stringwidth pop 3 -1 roll exch div 1 scale show } bind def
%%Page: 1 1
gsave 0 setgray 3 /Helvetica F 13 15 translate 0 0 moveto
3 (Hi) S grestore
gsave 0 setgray 3 /Helvetica-Bold F 2 10 translate 0 0 moveto
8 (Big) S grestore
gsave 0 setgray 3 /Courier F 12 10 translate 0 0 moveto
6 (cat) S grestore
0 setgray 2 8 26 1 rectfill
0.75 setgray 22 5 6 3 rectfill
showpage
%%EOF
"""
    yield "ps", r"""PAGE 30 18 1 1 0
P body (a)\b
BREAK""", r"""%!PS-Adobe-3.0
%%Pages: 2
%%BoundingBox: 0 0 30 18
%%EndComments
/F { findfont exch scalefont setfont } bind def
/S { dup stringwidth pop 3 -1 roll exch div 1 scale show } bind def
%%Page: 1 1
gsave 0 setgray 3 /Helvetica F 1 14 translate 0 0 moveto
10 (\(a\)\\b) S grestore
showpage
%%Page: 2 2
showpage
%%EOF
"""


def documents():
    yield from exchange_cases()
    yield from editor_cases()
    yield "render", EXAMPLE, DISPLAY
    yield "check", EXAMPLE, summary(DISPLAY)
    yield "text", EXAMPLE, "Hi\nBig cat\n"
    yield "outline", EXAMPLE, "1 a 1 2 Hi\n"
    yield "links", EXAMPLE, "3 1 a 1 2\n"
    yield "hit 1 13 2", EXAMPLE, "word 1 Hi\n"
    yield "hit 1 16 2", EXAMPLE, "none\n"
    yield "hit 1 25 14", EXAMPLE, "box 4 figure\n"
    yield "hit 1 12 11", EXAMPLE, "box 3 rule\n"
    yield "select 1 3", EXAMPLE, "1 1 13 2 3 3\n1 2 2 7 16 3\n"
    yield "select 3 3", EXAMPLE, "1 2 12 7 6 3\n"
    yield "inspect 1", EXAMPLE, "1 lines=2 words=3 boxes=2 bottom=15 area=95\n"
    yield "render", TABLE, CELLS
    yield "hit 1 7 2", TABLE, "box 1 cell\n"
    yield "hit 1 5 3", TABLE, "word 1 a\n"
    yield "inspect 1", TABLE, "1 lines=5 words=7 boxes=4 bottom=18 area=320\n"
    yield "find B C", TABLE, "2 3 1\n"
    yield "render", COLUMNS, FLOW
    yield "inspect 3", COLUMNS, ("1 lines=0 words=0 boxes=0 bottom=2 area=0\n"
                                  "2 lines=0 words=0 boxes=0 bottom=2 area=0\n")
    for step in (1, 3, 6, 20, 40):
        for source, display in [(EXAMPLE, DISPLAY), (TABLE, CELLS)]:
            yield f"coverage 1 {step}", source, coverage(display, step)
    yield "find a a", "PAGE 20 20 0 1 0\nP body A a A\nP body a", "1 2 1\n2 3 1\n"
    yield "find cat", COLUMNS, ""
    yield "links", "PAGE 20 20 0 1 0\nP body go@next\nBREAK\nH 3 next body Here", "1 1 next 2 0\n"
    yield "text", "PAGE 24 20 0 1 0\nSET x red\nITEM body 1. *$x +blue", "1. red blue\n"
    yield "render", """PAGE 30 28 1 1 0
STYLE a body scale=2 leading=3 face=bold
STYLE b a pad=2 before=2 after=3 indent=1
P b +i *ii
FIGURE 5 6 center""", """PAGE 1 30 28
LINE 1 1 1 4 1 14 9
WORD 1 4 1 2 6 regular - i
WORD 2 10 1 8 6 bold - ii
BOX 2 1 12 13 5 6 figure
"""
    yield "render", """PAGE 14 20 1 1 0
STYLE j body align=justify
P j a b c dddd""", """PAGE 1 14 20
LINE 1 1 1 1 1 12 4
WORD 1 1 1 2 3 regular - a
WORD 2 6 1 2 3 regular - b
WORD 3 11 1 2 3 regular - c
LINE 2 1 1 1 5 8 4
WORD 4 1 5 8 3 regular - dddd
"""
    yield "render", """PAGE 12 14 2 1 0
STYLE a body keep=1
RULE 3
P a aa bb""", """PAGE 1 12 14
BOX 1 1 2 2 8 3 rule
PAGE 2 12 14
LINE 1 2 1 2 2 4 4
WORD 1 2 2 4 3 regular - aa
LINE 2 2 1 2 6 4 4
WORD 2 2 6 4 3 regular - bb
"""
    yield "select 1 4", """PAGE 12 16 2 1 0
STYLE a body minimum=2
P a aa bb cc dd""", "1 1 2 2 4 3\n1 2 2 6 4 3\n2 3 2 2 4 3\n2 4 2 6 4 3\n"
    yield "text", "PAGE 24 28 2 1 0\nH 1 heading body aaaa bb ccc dddd eeee", "aaaa bb\nccc dddd\neeee\n"
    for mode in ("hit 2 1 1", "select 3 2", "select 1 4", "coverage 1 0", "inspect 0"):
        yield mode, EXAMPLE, "error range\n"
    yield "check", "", "error empty\n"
    yield "check", "PAGE 15 20 5 2 0\nRULE 1", "error range\n"
    for error, bodies in {
        "empty": ["", "STYLE t body face=mono", "BREAK"],
        "range": ["RULE 0", "FIGURE 0 1 left", "H 7 x body hi"],
        "syntax": ["P body", "P body hi@", "P body @@x", "JUNK", "P b! text"],
        "order": ["P body ok\nSTYLE x body scale=1", "PAGE 30 25 2 1 0"],
        "style": ["STYLE x body face=serif\nRULE 1", "STYLE x body pad=0 pad=0\nRULE 1"],
        "duplicate": ["STYLE body body scale=1\nRULE 1", "H 1 a body hi\nH 2 a body bye"],
        "unknown": ["P no hello", "P body $absent", "STYLE x y face=bold\nRULE 1"],
        "link": ["P body bad@x"],
        "table": ["TABLE body 1,1\nROW wrong\nEND", "ROW outside", "TABLE body 2\nROW a"],
        "overflow": ["P body wwwwwwwwww", "FIGURE 1 23 center", "RULE 30",
                     "TABLE body 1,1\nROW hi | wwwwww\nEND"],
    }.items():
        for body in bodies:
            yield "check", "PAGE 30 25 2 1 0\n" + body, "error " + error + "\n"


def measure(token, default="regular"):
    face = {"*": "bold", "=": "mono", "+": "regular"}.get(token[0], default)
    if token[0] in "*=+":
        token = token[1:]
    text, _, target = token.partition("@")
    width = sum(1 if c in "ijlI.,:;!'" else 3 if c in "mwMW%#" else 2 for c in text)
    if face == "mono":
        width = 2 * len(text)
    if face == "bold":
        width += len(text)
    return text, face, target or "-", width


def wrap(tokens, width, indent=0):
    # Independent exhaustive choice of each line end with memoized tails.
    @lru_cache(None)
    def plan(start):
        if start == len(tokens):
            return 0, []
        space = width - (indent if start == 0 else 0)
        options = []
        for stop in range(start, len(tokens)):
            if stop != start:
                space -= 2
            space -= tokens[stop][3]
            if space < 0:
                break
            cost, tail = plan(stop + 1)
            options.append((cost + (space ** 2 if tail else 0), -stop, [stop + 1] + tail))
        cost, _, ends = min(options)
        return cost, ends

    first = 0
    result = []
    for end in plan(0)[1]:
        result.append(tokens[first:end])
        first = end
    return result


def generated(count):
    """Direct business model. Does not read or parse a document string."""
    stream = []
    x = y = 6
    page = column = 1
    line = word = block = 0
    stream.append("PAGE 1 184 124")

    def advance():
        nonlocal x, y, page, column
        y = 6
        if column == 1:
            x, column = 96, 2
        else:
            page += 1
            x, column = 6, 1
            stream.append(f"PAGE {page} 184 124")

    def draw(words, left, top, extra=0):
        nonlocal line, word
        line += 1
        length = sum(t[-1] for t in words) + 2 * (len(words)-1) + extra
        stream.append(f"LINE {line} {block} {column} {left} {top} {length} 4")
        for index, (text, face, link, width) in enumerate(words):
            word += 1
            stream.append(f"WORD {word} {left} {top} {width} 3 {face} {link} {text}")
            left += width + 2
            if len(words) > 1:
                left += extra // (len(words)-1) + int(index < extra % (len(words)-1))

    def paragraph(words, item=False):
        nonlocal y, block
        block += 1
        lines = wrap(words, 78 if item else 82, 0 if item else 5)
        for index, row in enumerate(lines):
            fit, remaining = (118 - y) // 4, len(lines) - index
            if fit == 0 or (fit < remaining and (fit < 2 or remaining < 4) and index == 0):
                advance()
                fit = 28
            if item:
                if index == 0:
                    draw([measure("-")] + row, x, y)
                else:
                    draw(row, x+4, y)
            else:
                indent = 5 if index == 0 else 0
                extra = 0
                if remaining > 1 and len(row) > 1:
                    extra = 82 - indent - sum(t[-1] for t in row) - 2 * (len(row)-1)
                draw(row, x+indent, y, extra)
            y += 4
            # Move a spare line to the next column when the last fragment
            # would otherwise be a single orphan.
            if fit == 2 and remaining == 3:
                advance()
        y = min(118, y + 2)

    rng = 97
    vocabulary = "market daily pears apples crates offer local ripe green store fresh sales stock price north supply".split()

    def random_word():
        nonlocal rng
        rng = rng * 48271 % 2147483647
        prefix = "*" if rng % 11 == 0 else "=" if rng % 13 == 0 else ""
        return measure(prefix + vocabulary[rng % 16])

    for i in range(count):
        block += 1
        rows = wrap([measure(t, "bold") for t in f"Weekly market note {i}".split()], 82)
        if y != 6:
            y += 3
        if y + 4*len(rows) > 118:
            advance()
        for row in rows:
            draw(row, x, y)
            y += 4
        y = min(118, y + 2)
        paragraph([random_word() for _ in range(24)] + [measure(f"Details@item{i}")])
        paragraph([random_word() for _ in range(12)], True)
        block += 1
        for row in (("Stock", "Units", "Price"), (f"Batch{i}", str(1+i % 95), str(3+i % 79))):
            if y + 6 > 118:
                advance()
            for text, left, width in zip(row, [0, 35, 58], [35, 23, 24]):
                stream.append(f"BOX {block} {column} {x+left} {y} {width} 6 cell")
                draw([measure(text, "mono")], x + left + width - 1 - 2*len(text), y+1)
            y += 6
        block += 1
        if y == 118:
            advance()
        stream.append(f"BOX {block} {column} {x} {y} 82 1 rule")
        y += 1
    return "\n".join(stream) + "\n"


def expect(command, answer):
    result = subprocess.run(command, text=True, capture_output=True, timeout=120)
    if result.returncode or result.stdout != answer:
        raise AssertionError((command, result.returncode, result.stdout[:1000], answer[:1000], result.stderr[:1000]))


def test(binary):
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory, "main.txt")
        other = Path(directory, "other.txt")
        for mode, source, expected in documents():
            action, *args = mode.split()
            path.write_text(source)
            try:
                expect([binary, action, path, *args], expected)
            except Exception:
                print(source, file=sys.stderr)
                raise
        path.write_text(COLUMNS)
        other.write_text(COLUMNS.replace("RULE 2", "RULE 1").replace("BREAK", ""))
        expect([binary, "compare", path, other], "2 changed\n3 removed\n")
        expect([binary, "compare", other, path], "2 changed\n3 added\n")
        expect([binary, "compare", path, path], "")
    for n in [1, 3, 16, 59]:
        expect([binary, str(n)], summary(generated(n)))
    print(f"{binary}: document, query, comparison and generated cases passed")


if __name__ == "__main__":
    if len(sys.argv) < 2:
        raise SystemExit("usage: run_tests.py <binary> ...")
    for binary in sys.argv[1:]:
        test(binary)
