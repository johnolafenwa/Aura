# Document Layout Engine

Typeset a text document into pages and columns. Compile styles, measure
words, choose line breaks, paginate, build a display list and export text
and geometry. The same display list drives hit testing, search, selection
and print coverage. All input, metrics and tests are original MIT work.
Use only the standard library. No system fonts, external files or network.

## Commands

```text
document_layout N
document_layout render FILE
document_layout check FILE
document_layout text FILE
document_layout outline FILE
document_layout links FILE
document_layout find FILE WORD ...
document_layout hit FILE PAGE X Y
document_layout select FILE FIRST LAST
document_layout inspect FILE PAGE
document_layout coverage FILE PAGE STEP
document_layout compare FILE OTHER
```

N is a positive article count at most 10000. It generates source in
memory and prints one summary line. File commands read ASCII source.
Every output line ends in LF. Integer output is decimal. A document
error prints only `error KIND` on stdout with exit status zero. Tests
have one independent defect each. Usage and file failures exit nonzero.

## Source

```text
PAGE 100 60 4 2 4
STYLE title body face=bold align=center after=2
SET season autumn
H 1 sale title The $season sale
P body Compare apples and pears. More@sale
RULE 1
```

Split on whitespace. Ignore blank lines and lines with first token
starting with a semicolon. Names use ASCII letters, digits, underscore
and hyphen, 1 to 48 characters, case sensitive. Integers in documents
are unsigned decimal digits, including leading zeros. Numeric parameters
outside the ranges here give `error range`. Invalid syntax, invalid names,
wrong argument counts, missing text or unknown instructions give
`error syntax`. Documents have at most 200000 instructions and each
paragraph or cell has at most 256 source words.

First command must be one PAGE. Exactly one page configuration applies.
Styles and variables are declared before the first content or break.
A later declaration or page setting gives `error order`. A document
needs at least one content block. Missing PAGE or no content gives
`error empty`. Duplicate style, variable or anchor names within their
separate namespaces give `error duplicate`. Missing styles, parents
or variables give `error unknown`. Unresolved links give `error link`.

- `PAGE width height margin columns gutter` uses width and height 10..2000,
  margin and gutter 0..500 and columns 1..4. A column has width
  floor((width - 2*margin - (columns-1)*gutter) / columns), height
  height - 2*margin. Both must be at least 4 or give `error range`.
  Ignore any remainder on the right. Start at the top left margin.
- `SET name token` defines a single plain text token, 1..128 printable
  non-space ASCII characters, excluding @ and $. A bare $name or
  a styled or linked $name substitutes that token once as literal text.
- `STYLE name parent key=value ...` copies an existing style, then
  overrides one or more properties. Unknown keys, invalid enum values
  and repeated keys give `error style`. The built-in style body uses
  these defaults.

| Property | Values | Default |
| --- | --- | --- |
| face | regular, bold, mono | regular |
| scale | 1..4 | 1 |
| leading | 0..16 | 1 |
| align | left, right, center, justify | left |
| indent | 0..128 | 0 |
| pad | 0..128 | 0 |
| before | 0..64 | 0 |
| after | 0..64 | 0 |
| keep | 0 or 1 | 0 |
| minimum | 1..8 | 1 |

The content instructions below each create one block in source order.
Number blocks from 1. Breaks consume no block number.

- `P style words...` is a paragraph.
- `H level anchor style words...` is a heading of level 1..6. The
  anchor targets its first line. It can receive forward links.
- `ITEM style marker words...` is a list item. The marker is one plain
  token. Place it before the first word and reserve its width plus
  one space on every line. Render it as an ordinary unlinked word on
  the first line only. Items use left alignment and zero indent.
- `RULE height` fills the column width with a bar, height 1..500.
- `FIGURE width height alignment` places a rectangular figure, width
  and height 1..2000, alignment left, center or right within the column.
- `TABLE style weights` opens a table. Weights are 1..8 positive
  decimal integers, each 1..100, separated by commas without spaces.
  Follow with one or more `ROW words... | words... | words...` and
  finish with `END`. The | separator must stand alone. Each row has
  as many nonempty cells as weights. Wrong shape, misplaced ROW or
  END, unexpected directives inside a table, and unterminated tables
  give `error table`. The table is one block, including all rows.
- `NEXT` advances one column. `BREAK` advances to a new page even
  within a multicolumn page. Apply these literally, including leading,
  repeated and trailing breaks, so blank pages can occur.

## Text And Geometry

Coordinates start at zero from the page's top left. X increases to the
right, Y down. Widths and heights cover the half-open rectangle
[x, x+w) by [y, y+h). Centering uses floor of half the spare width.

A source word is `[prefix]token[@anchor]`. A single leading * selects
bold, = selects mono and + selects regular. Otherwise use the style face.
The remaining token is plain text as defined for SET or a variable
reference. A second prefix character is literal. More than one @ or a
missing or invalid link name gives `error syntax`. A standalone | is
reserved as a cell separator in rows. Stored text drops markup.

Regular face advances 1 for characters in `ijlI.,:;!'`, 3 for
`mwMW%#`, and 2 otherwise. Bold adds 1 to each regular advance.
Mono uses 2 for every character. Multiply summed advances by scale.
Use 2*scale for every interword space. Word boxes have height 3*scale.
A line has height 3*scale + leading. Place words at its top edge.
Leading applies after the final line too.

For paragraphs and headings, inset both edges by pad. Add indent at
the left of the first line only. For items inset both edges by pad
and reserve the marker as above. For each table cell inset by 1 on
all four edges, ignoring style pad, indent, keep, minimum, before and
after. Use the style's ordinary alignment. A nonpositive available
width or no feasible line breaking gives `error overflow`.

Choose breaks by a backward dynamic program on word positions.
Each line has one or more whole words separated by one normal space.
Minimize the sum of squared unused widths before alignment, except
the final line contributes zero. On ties choose the longest first
line, then the longest second line and so on. The first line width
may differ as specified above. Right and center align within each
line's available span. Justify non-final lines with two or more words
by dividing extra width among spaces evenly. Give remaining units
to the leftmost gaps. Leave other justified lines left aligned.
A line rectangle starts at its first word, including an item marker
when present. Its right edge is the last word's right edge.

## Pagination

Fill columns left to right before adding a new page. New columns start
at the top margin. Consume before space once for a paragraph, heading
or item unless it starts at the top of a column. After it finishes
consume after space once, clamped to the bottom. No spaces collapse.
A block that moves before placing its first line loses the before space.

For paragraphs, items and headings, compute how many whole lines still
fit. If all remaining lines fit, place them. Otherwise apply these rules
in order.

1. When keep is 1 and the entire block fits an empty column, advance
   before placing any lines.
2. If no line fits advance. A line taller than a column gives
   `error overflow`.
3. If splitting, try to leave at least minimum lines on both sides.
   Take min(fitting, remaining - minimum) when this is at least minimum.
   Otherwise advance without taking lines if not at the top. At the top
   relax the minimum and take all fitting lines to ensure progress.
4. Continue at the top of the next column. Do not repeat before space.

Place rules, figures and table rows as indivisible units. Advance if
necessary. Too large for an empty column gives `error overflow`.
Rules, figures and tables have no additional spacing. For a table's
column boundaries use floor(column width * cumulative weight / sum),
relative to its left edge. Row height is the tallest wrapped cell in
the row, including its two padding units. Place all cells at the same
Y. Align each cell's lines at its top inset.

## Display List

`render` prints records in paint order. All number sequences here
are one-based. Each page starts with a PAGE record, even when blank.
For each table row emit one BOX per cell, each followed immediately
by its own lines. Each LINE precedes its words. Line number L and word
number W run globally through all pages, columns, blocks and cells.
B denotes the block number. C denotes the column on the page.
F is regular, bold or mono. A is the link target name or - for none.
Restrict anchor names to names other than the single hyphen.

```text
PAGE P width height
BOX B C X Y width height kind
LINE L B C X Y width height
WORD W X Y width height F A text
```

Box kinds are rule, figure and cell. For check and the generated run,
hash all render bytes, including LFs. Start at zero, updating
`h = (h * 131 + byte) % 1000000007` for each byte. Print exactly
`document_layout pages=P blocks=B lines=L words=W boxes=R checksum=H`
with counts for the whole document.

## Reader Tools

No matching records means empty stdout unless stated. Page and ordinal
arguments are positive decimal. A page or word ordinal outside the
document or reversed range gives `error range`.

- `text` emits each line of text with one space between its words.
- `outline` emits `level anchor page Y title` per heading in source order.
  Use the first line's Y and join all its words across lines with spaces.
- `links` emits `W source_page anchor target_page target_Y` per linked word.
- `find` searches consecutive whole words ignoring ASCII case, without
  crossing block boundaries. Search rendered text including markers.
  Include overlaps. Print `first_W last_W first_page` per occurrence.
- `hit` uses nonnegative coordinates. Return the word under that point
  as `word W text`, otherwise the last painted containing box as
  `box B kind`, otherwise `none`. Points outside the page give none.
- `select` returns a rectangle per intersected line for the inclusive
  range of word ordinals. Print `page L X Y width height` covering the
  selected words and intervening gaps, excluding leading.
- `inspect` emits a line per column on the requested page.
  `C lines=L words=W boxes=R bottom=Y area=A`. Bottom is the largest
  bottom coordinate of any line or box, or the top margin if empty.
  Area is the exact union area of word and box rectangles, excluding
  lines and avoiding double counting words over table cells.
- `coverage` divides the page from the origin into STEP by STEP tiles
  clipped at edges. STEP is 1..2000. Emit one ASCII row per tile row.
  Measure union area as above. Use . for empty, # for full, + for
  at least half and - otherwise.
- `compare` renders both documents. Compare page contents including
  dimensions. Emit `P changed`, `P added` or `P removed` for each
  different page, in ascending order. Compare exact records.

## Benchmark

Start with these lines.

```text
PAGE 184 124 6 2 8
STYLE title body face=bold before=3 after=2 keep=1
STYLE prose body align=justify indent=5 minimum=2 after=2
STYLE data body face=mono align=right
```

Start r at 97. For i from 0 through N-1, emit these lines in order.
Substitute i and words as described below. Do not emit extra blank lines.

```text
H 1 item{i} title Weekly market note {i}
P prose {words} Details@item{i}
ITEM prose - {words}
TABLE data 3,2,2
ROW Stock | Units | Price
ROW Batch{i} | {1+i%95} | {3+i%79}
END
RULE 1
```

The paragraph has 24 generated words before Details. The item has 12.
Continue the generator across articles and blocks. For each generated
word update `r = r * 48271 % 2147483647` once. Use the zero-based
word at r modulo 16 in the list below. Prefix it with * when r modulo
11 is zero, otherwise with = when r modulo 13 is zero.

```text
market daily pears apples crates offer local ripe green store fresh sales stock price north supply
```

Parse the complete generated source in memory using the file parser.
Compile styles, resolve variables, lay out every block and produce the
same ordered display list as render. Check reference and geometry
consistency before emitting output. The ordinary implementations use a
dictionary for styles, ordered block and display lists, dynamic
programming over all fitting line breaks per paragraph or cell, then
sequential pagination and placement. Use integer arithmetic. The expert
implementation may use different data structures and algorithms.

## Editing And Print Tools

These file commands run outside the benchmark. They use the same checked
display list. Coordinates, ordinals and errors follow Reader Tools.

`navigate FILE W MOVE ...` starts at word W and prints the destination
after **each** move as `W page L text`. A move without a destination
keeps the current word. Unknown moves give `error syntax`.

| Move | Destination |
| --- | --- |
| left, right | Previous or next word in reading order |
| home, end | First or last word of the current line |
| up, down | Closest word center in X on the previous or next line in reading order |
| next, prev | First word of the next or previous block that has words |
| pageup, pagedown | First word of the previous or next page that has words |
| link | First word of the heading targeted by the current word |
| parent | First word of the enclosing heading |

Compare centers without rounding and prefer the earlier word on ties.
Every move starts from the current word's center. For parent use the
latest preceding heading for non-headings. On a heading use its latest
preceding heading of lower numerical level.

`expand FILE W UNIT` prints `FIRST LAST` for the smallest range
containing W of the requested kind. Unknown units give `error syntax`.
Use `line`, `block`, `column` on the current page, `page` or
`document`. For `cell` give all words in W's table cell or W alone
outside tables. For `sentence` stay within the block. End a sentence
after a word ending in ., ! or ?, or at block end. For `section`
start at the latest heading at or before W and continue until just
before the next heading of equal or smaller numerical level or document
end. Before the first heading, use all words preceding that heading.

`caret FILE PAGE X Y` finds the nearest word edge on that page, even
outside the content region. Each word offers two vertical edges at x and
x+width from y through y+height inclusive. Use squared Euclidean distance
to the nearest point of the segment. Prefer earlier word, then left
edge. Print `W before X Y height` for the left edge or use after for
the right. X and Y are the top of the edge. Print none for a blank page.
Queries use coordinates up to 1000000.

`preflight FILE` prints warnings in page order. For each page, emit
the applicable lines below in this order, within a kind by increasing
ordinal. No warnings means no output.

- `blank P` if the page has no boxes and no lines.
- `level P anchor` when a heading skips a level relative to the previous
  heading in the entire document. Compare the first against level 0.
  Use the page where that heading starts.
- `stranded P anchor` when the heading's last line is the last painted
  content of its column and there is a later block. Use the page of
  that last line. A later box counts as content.
- `single P L` when L is the only line of its block in the column
  and the same block also has a line in a different column or page.
  Ignore cells. Report each such fragment.
- `repeat P W` when word W repeats its immediately preceding word
  in the same block ignoring ASCII case, even across line or page breaks.

`impose FILE SIZE` arranges pages for folded booklets. SIZE is 4..64
and divisible by 4, otherwise `error range`. Split into consecutive
signatures of SIZE pages. Pad the last to SIZE with blanks rendered as
a single hyphen. For each signature number G starting at 1, pair its
first and last remaining pages on each sheet, printing
`G sheet front last first` then `G sheet back second penultimate`.
Remove those four pages and repeat inward. Sheet numbers restart at 1
in each signature. Page numbers remain global.

`contents FILE WIDTH` prints one entry per heading in outline order.
WIDTH is 8..256 characters. Indent by two spaces per level beyond the
first. Place the full title on one line, then a space, at least one dot,
a space and the decimal starting page. Fill the width with dots.
If necessary truncate the title to fit, replacing the final visible
character with ~. Fewer than one available title character gives
`error overflow` for the whole command.

`svg FILE PAGE` exports a vector preview of that page. Print the
following records in paint order, omitting LINE and adding no indentation.
Use exact attribute order. Use the WORD height for S and Y+height for
the baseline T. The font family is monospace for mono and sans-serif
otherwise. Weight is bold for bold and normal otherwise. The fill
for rule, figure and cell respectively is black, silver and whitesmoke.
Escape &, < and > in text as &amp;, &lt; and &gt;. No other escapes.

```text
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 width height">
<rect x="X" y="Y" width="width" height="height" fill="fill"/>
<text x="X" y="T" font-family="family" font-weight="weight" font-size="S" textLength="width" lengthAdjust="spacingAndGlyphs">text</text>
</svg>
```

## Exchange Formats

`html FILE` prints a semantic HTML fragment from the resolved document,
before wrapping. The outer lines are `<article>` and `</article>`.
All lines start at column zero. Use exactly these forms in source order.

```text
<p>words</p>
<h2 id="anchor">words</h2>
<dl><dt>marker</dt><dd>words</dd></dl>
<hr data-height="H">
<figure data-width="W" data-height="H" data-align="center"></figure>
<br data-break="page">
<br data-break="column">
<table>
<tr><td>words</td><td>words</td></tr>
</table>
```

Use the actual level for both heading tags. Substitute dimensions and
alignment as declared. Put one row per line, one td per cell. Join words
with one space. Escape &, < and > like SVG. Preserve quotes. Surround
bold text with `<b>...</b>` and mono with `<code>...</code>`, one word
at a time. A linked word has an additional outer
`<a href="#anchor">...</a>`. Use the item's face for its marker.

`ps FILE` prints a PostScript program. Emit these lines in order,
substituting the page count, width and height.

```text
%!PS-Adobe-3.0
%%Pages: P
%%BoundingBox: 0 0 width height
%%EndComments
/F { findfont exch scalefont setfont } bind def
/S { dup stringwidth pop 3 -1 roll exch div 1 scale show } bind def
```

For each page print `%%Page: P P` with its ordinal twice, the following
records in paint order and then `showpage`. Skip lines. For each box
print `gray setgray x y width height rectfill`, with gray 0 for rules,
0.75 for figures and 0.95 for cells. For each word print these two lines.

```text
gsave 0 setgray height /font F x y translate 0 0 moveto
width (text) S grestore
```

Use Helvetica, Helvetica-Bold or Courier for regular, bold or mono.
Escape each literal backslash or parenthesis by prefixing a backslash.
Use the original width and height for both words and boxes. X is unchanged.
Y equals page height minus the bottom of the rectangle. After all pages
print `%%EOF`.
