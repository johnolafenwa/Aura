# Tokenizer Trainer Specification

A tool that prepares text for a language model. It cleans a corpus of
documents, learns a byte-level byte-pair vocabulary from it, saves the result
as a Hugging Face `tokenizer.json`, loads such a file again, encodes and
decodes documents on several tasks at once, and reports how well the
vocabulary fits a text. This file is the only source for each version. Two
versions that follow it print the same bytes and write the same files.

All integers in binary files are little-endian. All code here is written for
the suite. It copies no other project.

## 1. Command Line

```text
tokenizer_trainer <documents> <vocab> <dir>     the benchmark of section 12, then its result line
tokenizer_trainer script <file> <dir>           run a script (section 11)
```

`<dir>` exists. File names in scripts are relative to it: a name `n` is the
path `<dir>/n`. `<documents>` is 1 to 10,000,000 and `<vocab>` is 258 to
32,768. Anything else on the command line prints `error: usage` and exits
with status 2. A script whose file cannot be read prints `error: io` and
exits with status 1. Otherwise the status is 0.

## 2. Text, Bytes And Numbers

Text is UTF-8. A **code point** is a Unicode scalar value. Lengths of text
counted in **chars** count code points; lengths in **bytes** count UTF-8
bytes.

**FNV** is the 64-bit FNV-1a hash: start from `0xcbf29ce484222325`, and for
each byte XOR it in and multiply by `0x100000001b3`, wrapping at 2^64. It is
printed as 16 lowercase hex digits.

**CRC-32** is the common one: reflected polynomial `EDB88320`, initial value
and final XOR all ones.

**Fixed decimals.** `ratio(a, b, d)` is `a / b` written with `d` digits after
the point, rounded half up, computed exactly in integers: `r = (2 * a * 10^d +
b) // (2 * b)`, then the digits of `r // 10^d`, a point, and `r % 10^d` with
`d` digits. When `b` is 0 it is `0` with `d` zeros after the point (`0.000`).
`a` and `b` are never negative.

**Display of bytes**, used for tokens: `"`, then each byte: `\"` for `"`,
`\\` for `\`, the byte itself from 0x20 to 0x7E, and `\xHH` with two
lowercase hex digits for any other byte; then `"`.

**Display of text**, used for decoded text: `"`, then each code point: `\"`,
`\\`, `\n`, `\t` and `\r` for those five, `\xHH` for other code points below
0x20 and for 0x7F, and the code point's own UTF-8 bytes for the rest; then
`"`.

**Lossy UTF-8.** Turning bytes into text replaces each ill-formed part by
U+FFFD, following the Unicode practice of maximal subparts (as Rust's
`String::from_utf8_lossy` does). From the current byte: if a well-formed
sequence (Unicode Table 3-7) starts there, it becomes its code point.
Otherwise the longest prefix of some well-formed sequence that starts there,
or else the single byte, becomes one U+FFFD. So `E2 82` before the end is one
U+FFFD, `C0 AF` is two, and `ED A0 80` is three.

## 3. JSON

Files of documents and tokenizer files are JSON (RFC 8259), read strictly:

- no comments, trailing commas, leading zeros, `+` signs, `NaN` or
  infinities, and nothing but white space (space, tab, LF, CR) around the
  value
- inside strings, no code point below U+0020; escapes are only `\"` `\\`
  `\/` `\b` `\f` `\n` `\r` `\t` and `\uXXXX` (hex in any case); a high
  surrogate escape must be followed at once by a low surrogate escape, and
  the pair is one code point; a lone surrogate is an error
- arrays and objects nest at most 64 deep (a value at the top that is an
  array or object is at depth 1)
- when an object has a key twice, the last value counts
- an **integer** is a number without fraction or exponent

Text that is not UTF-8 is an error before anything else.

**Writing.** A string is written as `"`, its code points, and `"`, where
`"` and `\` become `\"` and `\\`; U+0008, U+0009, U+000A, U+000C and U+000D
become `\b`, `\t`, `\n`, `\f` and `\r`; other code points below U+0020 become
`\u00` and two lowercase hex digits; all others, U+007F and non-ASCII
included, are written as their UTF-8 bytes. `/` is not escaped.

## 4. Corpus Files

A corpus file is JSON Lines. It is cut at each LF byte; one CR byte at the end
of a piece is dropped; a piece that is then empty is skipped and not counted,
and so is the empty piece after a final LF. Each other piece is a **line**.
A line is a **document** when it is UTF-8 and JSON, its value is an object,
and that object's member `text` is a string. Other members are ignored. A
line that is not a document is **bad**: it is counted and skipped.

A corpus is written as one line per document: `{"text":` and the text as a
JSON string, then `}` and LF.

## 5. Cleaning

`clean` turns a corpus into a smaller and cleaner one. Each document is first
normalised, then filtered. The steps go in this order.

### Normalisation

1. CR LF becomes LF; every CR left becomes LF.
2. U+0085, U+2028 and U+2029 become LF. U+0009, U+000B, U+000C, U+00A0,
   U+1680, U+2000 to U+200A, U+202F, U+205F and U+3000 become a space.
3. These are removed: the other code points below U+0020 (all but LF),
   U+007F, U+0080 to U+009F, U+00AD, U+200B, U+2060 and U+FEFF.
4. With `lowercase=yes`, `A` to `Z` become `a` to `z`. No other letter
   changes.
5. In each line (the text between LFs), runs of spaces become one space, and
   spaces at the start and the end of the line are removed.
6. Runs of three or more LFs become two LFs.
7. LFs at the start and at the end of the text are removed.

### Filters

Of the normalised text: `chars` is its length in chars; a **letter** is a code
point from `A` to `Z`, from `a` to `z`, or at or above U+0080; `letters` is
the number of letters and `visible` the number of code points that are not a
space or LF. A document is dropped by the first of these that holds, and is
counted under that name:

| Name | Holds when |
| --- | --- |
| `short` | `chars < min_chars` |
| `long` | `chars > max_chars` |
| `letters` | `letters * 1000 < min_letters * visible` |
| `duplicate` | `dedup` is `exact` or `near` and an earlier kept document has the same normalised text |
| `near` | `dedup` is `near` and the document is a near duplicate of an earlier kept document |

A document that no filter drops is **kept**. Only kept documents count as
"earlier kept documents".

### Near Duplicates

The **words** of a normalised text are its parts between spaces and LFs that
are not empty. Its **shingles** are, for each run of 5 words in a row, those
words joined by one space; when there are 1 to 4 words, all of them joined by
one space is the one shingle; with no words there is none, and the document
is never a near duplicate and never matched by one.

The **signature** of a text with shingles is 32 unsigned 64-bit numbers.
With all arithmetic wrapping at 2^64, `G = 0x9e3779b97f4a7c15`, and

```text
mix(z): z = z ^ (z >> 30); z = z * 0xbf58476d1ce4e5b9; z = z ^ (z >> 27);
        z = z * 0x94d049bb133111eb; z = z ^ (z >> 31); return z
```

slot `j` (0 to 31) is the least, over the shingles `s`, of
`mix(FNV(s) + (j + 1) * G)`.

The slots form 8 bands of 4: band `b` is slots `4b` to `4b + 3`. A document
is a near duplicate of an earlier kept document `E` when some band of their
signatures is equal in all 4 slots, and the number `e` of slots that are
equal satisfies `100 * e >= threshold * 32`.

### Output

The kept documents, in order, are written as a corpus (section 4).

## 6. Pre-tokenisation

Encoding and training cut text into **pre-tokens** first. A code point is in
class `L` when it is `A` to `Z`, `a` to `z`, or at or above U+0080; in class
`N` when it is `0` to `9`; in class `W` when it is a space or LF; otherwise it
is in class `P`. From the start of the text, the first of these rules that
matches at the current place takes the next pre-token, and the place moves
past it:

1. `'` followed by one of `s`, `t`, `m`, `d`, `re`, `ve`, `ll` (case
   matters): those two or three code points.
2. An optional space, then one or more `L`: as many as there are.
3. An optional space, then one or more `N`: as many as there are.
4. An optional space, then one or more `P`: as many as there are.
5. A run of `W` of length `r` from here, when it reaches the end of the text:
   all of it. When it does not, and `r >= 2`: its first `r - 1` code points.
6. One `W`.

Rules 2 to 4 take the space only when the code point after it is of their
class. So `"a  b"` gives `"a"`, `" "`, `" b"`, and `"x \n\n y"` gives `"x"`,
`" \n"`, `"\n"`, `" y"`.

The same cut, as the regular expression that section 9 stores, is:

```text
'(?:s|t|re|ve|m|ll|d)| ?[A-Za-z\x{80}-\x{10FFFF}]+| ?[0-9]+| ?[^ \nA-Za-z0-9\x{80}-\x{10FFFF}]+|[ \n]+(?![^ \n])|[ \n]+
```

## 7. Special Tokens And Bytes

A **special token** is a name of 3 to 32 bytes from 0x21 to 0x7E, none of
them a comma, that starts with `<` and ends with `>`. A tokenizer has 0 to 16
of them, all different.

**Splitting.** Before pre-tokenisation, a text is cut at the special tokens
that occur in it: from the start, at the first place where some special token
starts, the longest special token that starts there is taken out, and the
search goes on after it. The parts between them, which may be empty, are
pre-tokenised one by one; an empty part gives nothing.

**Byte characters.** A byte-level vocabulary writes a byte string as text
with one character a byte, as GPT-2 does. The bytes 0x21 to 0x7E, 0xA1 to
0xAC and 0xAE to 0xFF stand for the code point of the same number. The other
68 bytes, in increasing order (0x00 to 0x20, 0x7F to 0xA0, 0xAD), stand for
U+0100, U+0101 and so on to U+0143. So a space is `Ġ` (U+0120) and LF is
`Ċ` (U+010A).

**Ids.** A trained vocabulary numbers its tokens in this order: the special
tokens in the order given, from 0; then the 256 single bytes, byte `b` at
`k + b` for `k` special tokens; then one token for each merge, in the order
learned, unless its bytes are already a token (section 8).

## 8. Training

Training reads a corpus. Each document's text is split at the special tokens
(which are dropped) and pre-tokenised. The **words** are the pre-tokens as
byte strings, each with its count. Every word starts as the list of its
single-byte token ids.

The **count** of a pair of ids `(a, b)` is, over all distinct words, the
word's count times the number of places `i` where symbol `i` is `a` and
symbol `i + 1` is `b`. Places may overlap: `aaa` has the pair `(a, a)` twice.

Then, while the number of tokens is below `vocab`:

1. The **candidates** are the pairs with a count of at least
   `min_frequency` that have not been chosen before. If there are none,
   training stops.
2. The chosen pair is the candidate with the highest count; on a tie, the one
   with the smallest first id; then the smallest second id.
3. Its bytes are those of `a` followed by those of `b`. If a token has those
   bytes already, the merge gives that token; otherwise a new token with the
   next id. Either way `(a, b)` is appended to the list of merges.
4. In every word, from the left, each place where `a` is followed by `b`
   becomes the merged token, and the scan goes on after it, so `a a a` with
   the pair `(a, a)` becomes `aa a`. The counts follow the words.

## 9. Tokenizer Files

`train` writes, and `load` reads, a `tokenizer.json` that Hugging Face
`tokenizers` loads, and which encodes to the same ids there.

### Writing

The file is exactly the following, with LF line ends and a final LF. `<P>`
is the expression of section 6 written as a JSON string (each `\` doubled).

```text
{
  "version": "1.0",
  "truncation": null,
  "padding": null,
  "added_tokens": [
    {"id": 0, "content": "<|endoftext|>", "single_word": false, "lstrip": false, "rstrip": false, "normalized": false, "special": true},
    {"id": 1, "content": "<|pad|>", "single_word": false, "lstrip": false, "rstrip": false, "normalized": false, "special": true}
  ],
  "normalizer": null,
  "pre_tokenizer": {"type": "Sequence", "pretokenizers": [{"type": "Split", "pattern": {"Regex": <P>}, "behavior": "Isolated", "invert": false}, {"type": "ByteLevel", "add_prefix_space": false, "trim_offsets": false, "use_regex": false}]},
  "post_processor": null,
  "decoder": {"type": "ByteLevel", "add_prefix_space": false, "trim_offsets": false, "use_regex": false},
  "model": {
    "type": "BPE",
    "dropout": null,
    "unk_token": null,
    "continuing_subword_prefix": null,
    "end_of_word_suffix": null,
    "fuse_unk": false,
    "byte_fallback": false,
    "ignore_merges": false,
    "vocab": {
      "<|endoftext|>": 0,
      "<|pad|>": 1,
      "Ā": 2,
      ...
    },
    "merges": [
      ["Ġ", "t"],
      ...
    ]
  }
}
```

`added_tokens` has one line for each special token in id order, with a comma
after each but the last; with none it is the one line `"added_tokens": [],`.
`vocab` has one line for each token in id order: the special tokens by name,
the others in byte characters (section 7), each a JSON string (section 3),
then `: ` and the id, with a comma after each but the last. `merges` has one
line for each merge, in order, `[` and the two tokens as JSON strings
separated by `, `, then `]`; with no merges it is `"merges": []`.

### Reading

`load` reads a file in this form, and also the form that `tokenizers` writes
when it saves such a tokenizer. Errors are `format` for a file that is not a
well-formed tokenizer file and `unsupported` for one that is, but needs what
this program does not do. The checks go in this order, and the first that
fails is the error:

1. The bytes are UTF-8 and JSON (section 3), and the value is an object;
   else `format`.
2. `model` is an object, and its `type` a string; else `format`. The type is
   `"BPE"`; else `unsupported`.
3. In `model`: `dropout` and `unk_token` are missing or null;
   `continuing_subword_prefix` and `end_of_word_suffix` are missing, null or
   `""`; `byte_fallback` and `ignore_merges` are missing or false. Else
   `unsupported`.
4. `normalizer` and `post_processor` are missing or null; else `unsupported`.
5. `pre_tokenizer` is an object of type `"Sequence"` whose `pretokenizers`
   is an array of a **split** and, optionally after it, a **byte level**.
   A split is an object of type `"Split"` with `behavior` `"Isolated"`,
   `invert` missing or false, and `pattern` an object whose `Regex` is the
   expression of section 6, as a string or as an object whose `pattern` is
   that string. A byte level is an object of type `"ByteLevel"` with
   `add_prefix_space` missing or false and `use_regex` false. Without the
   byte level, `model.byte_level` must be true. Else `unsupported`.
6. `decoder` is an object of type `"ByteLevel"`; else `unsupported`.
7. `model.vocab` is an object whose values are integers; the values are the
   numbers 0 to `n - 1`, each once, for `n` members. Else `format`.
8. `added_tokens` is missing or an array; else `format`. The elements are
   checked one at a time, each through these checks in order. It is an object
   with an integer `id` and a string `content`; else `format`. `special` is true,
   `content` is a special token (section 7), and `single_word`, `lstrip`,
   `rstrip` and `normalized` are missing or false; else `unsupported`. The
   vocabulary maps `content` to `id`, and no content comes twice; else
   `format`. After all elements: there are at most 16; else `unsupported`.
9. Every other key of the vocabulary is one or more byte characters, and
   each of the 256 byte characters alone is a key; else `format`.
10. `model.merges` is an array. Each merge is a string with exactly one space,
    which separates its two tokens, or an array of exactly two strings. Both
    tokens are keys of the vocabulary that are not special, their
    concatenation is a key too, and no pair comes twice. Else `format`.

A key's id may differ from the order of section 7: all that counts is the
file. The merge list sets each pair's **rank**, its place in the list from 0.

## 10. Encoding And Decoding

**Encoding** a text: split it at the special tokens (section 7); a special
token gives its own id. Each pre-token of the parts between becomes the ids of
its single bytes, then is merged: while some two neighbours form a pair with a
rank, the pair with the lowest rank is joined into the token of its two
tokens' bytes; when that pair stands in several places, the leftmost goes
first. The pre-tokens' ids, and the special tokens', are the result in text
order.

**Decoding** ids: the bytes of each token, one after the other, made text by
lossy UTF-8 (section 2). A special token's bytes are its name. With
`skip_special=yes` special tokens give nothing.

**Tasks.** Commands that take `tasks=n` cut their documents into `n` groups
in order: group `i`, from 0, holds the documents from `i * D // n` up to but
not including `(i + 1) * D // n`, for `D` documents. Each group is encoded or
decoded by a task of its own, and the results are joined in order. Nothing
that is printed or written depends on `n`. `n` is 1 to 64, and 4 when it is
not given.

### Id Files

`encode_file` writes, and `decode_file` reads:

| Size | Field |
| --- | --- |
| 4 | `ATID` |
| 4 | version, 1 |
| 4 | vocabulary size |
| 4 | number of documents |
| | for each document: number of ids (4), then each id (4) |
| 4 | CRC-32 of all bytes before it |

## 11. Scripts

A script is lines cut at LF. A line that is empty, holds only spaces, or whose
first character that is not a space is `#`, is skipped. Other lines are
**commands**: words separated by one or more spaces.

A **quoted word** starts with `"` and ends at the next `"` that is not
escaped, which must be followed by a space or the end of the line. Inside it,
`\\`, `\"`, `\n`, `\t` and `\r` stand for those characters, `\xHH` (two hex
digits, any case) for one byte, and `\u{H...}` (1 to 6 hex digits) for the
UTF-8 bytes of a code point, which may not be a surrogate or above U+10FFFF.
Any other `\` is a syntax error. A **bare word** is any other run of
characters that are not spaces; it may not hold `"`. A bare word that holds
`=` after its first character is an **option**, `key=value`, cut at the first
`=`. All other words are **arguments**. The first word
is the command's name, and it must be a bare word.

Each command prints its output or one line `error <code>`, and the script
goes on. The codes are checked in this order: `syntax`, `option`, `state`,
then reading the input files (`io`), then their contents (`format`,
`unsupported`, `corrupt`, `mismatch`, `id`), and last writing the output
(`io`). A command that fails writes no file and changes no state. `task`
means that a task of section 10 stopped before it finished; a correct version
never prints it.

- `syntax`: a word cannot be read, the name is not a command, the number of
  arguments is wrong, a word is not UTF-8 (only the text of `write` and
  `encode` may be), or an argument that must be an id is not 1 to 10
  decimal digits.
- `option`: an option the command does not take, one given twice, or a bad
  value. Numbers are 1 to 10 decimal digits; `yes` and `no` are the only
  answers.
- `state`: the command needs a loaded tokenizer and none is loaded.

| Command | Arguments | Options |
| --- | --- | --- |
| `write` | file, text | |
| `show` | file | |
| `hash` | file | |
| `clean` | input, output | `lowercase`, `min_chars`, `max_chars`, `min_letters`, `dedup`, `threshold` |
| `train` | input, output | `vocab`, `min_frequency`, `special` |
| `load` | file | |
| `encode` | text | |
| `decode` | id ... (any number) | `skip_special` |
| `encode_file` | input, output | `tasks` |
| `decode_file` | input, output | `tasks` |
| `quality` | input | `tasks` |

**write** writes the bytes of the text to the file and prints
`wrote <file> bytes=<n>`.

**show** prints each line of the file as `| ` and the line. Lines are cut at
LF, and a final LF adds no line. A file that is not UTF-8 is `format`.

**hash** prints `hash <file> bytes=<n> fnv=<FNV of the file>`.

**clean** options: `lowercase` (`yes`/`no`, default `no`), `min_chars`
(1 or more, default 1), `max_chars` (1 or more, default 1000000), `min_letters` (0 to 1000, default
0), `dedup` (`none`, `exact` or `near`, default `near`), `threshold` (1 to
100, default 80). It prints

```text
clean read=<lines> bad=<n> kept=<n> short=<n> long=<n> letters=<n> duplicate=<n> near=<n> chars=<chars of the kept texts>
```

**train** options: `vocab` (default 1000), `min_frequency` (1 or more,
default 2), `special` (special tokens separated by commas, default
`<|endoftext|>`; an empty value means none). `vocab` must be at least the
number of special tokens plus 256 and at most 32,768. It writes the
tokenizer file and prints

```text
train documents=<n> bad=<n> words=<pre-tokens> distinct=<distinct words> merges=<n> vocab=<tokens> longest=<bytes of the longest token that is not special>
```

**load** reads a tokenizer file, which replaces the loaded one, and prints
`load vocab=<n> merges=<n> special=<n>`.

**encode** needs a tokenizer; text that is not UTF-8 is `format`. It prints
two lines: `ids` and each id, and `pieces` and each token's bytes in display
(section 2), all separated by single spaces.

**decode** needs a tokenizer; an id that is not below the vocabulary size is
`id`. `skip_special` is `yes` or `no`, default `no`. It prints `text` and the
decoded text in display.

**encode_file** needs a tokenizer. It encodes each document of the input
corpus and writes an id file, then prints

```text
encode_file documents=<n> bad=<n> tokens=<n> bytes=<bytes of the texts> fnv=<FNV of the id file>
```

**decode_file** needs a tokenizer. It reads an id file and checks, in order:
at least 20 bytes, `ATID` and version 1, else `format`; the CRC, else
`corrupt`; the counts fill the file exactly up to the CRC, else `format`; the
vocabulary size equals the loaded one's, else `mismatch`; every id is below
it, else `id`. It writes each document's decoded text (special tokens kept)
as a corpus and prints

```text
decode_file documents=<n> tokens=<n> bytes=<bytes of the output file> fnv=<FNV of the output file>
```

**quality** needs a tokenizer. It encodes each document of the corpus and
prints

```text
quality documents=<n> bad=<n> bytes=<n> tokens=<n> compression=<ratio(bytes, tokens, 3)> words=<n> whole=<ratio(100 * single, words, 1)> coverage=<ratio(100 * used, plain, 1)> singles=<n> longest=<n> roundtrip=<n> entropy=<H>
```

where `words` counts the pre-tokens, `single` those that became one token,
`plain` is the number of tokens that are not special, `used` how many of those
occur in the output, `singles` the output tokens of one byte, `longest` the
most bytes of an output token that is not special (0 with none), and
`roundtrip` the documents whose decoding equals their text. With `c_t` the
times token `t` occurs and `T` all tokens, `H = log2(T) - S / T` where `S`
is the sum of `c_t * log2(c_t)` over the tokens that occur, in increasing id
order, all in binary64. It prints as the integer nearest to `1000 * H`
(`floor(1000 * H + 0.5)`) with a point before its last three digits, and as
`0.000` when `T` is 0.

## 12. Benchmark

`next()` is `state = state * 48271 % 2147483647`, starting from 20261231,
and gives the new state; `below(n)` is `next() % n`. Calls happen in the
order written, left to right. `D` is `<documents>`, `V` is `<vocab>`.

```text
ONSETS = ["", "b", "br", "c", "ch", "d", "f", "g", "gr", "h", "j", "k", "l", "m",
          "n", "p", "pl", "r", "s", "sh", "st", "t", "th", "tr", "v", "w", "z"]
VOWELS = ["a", "e", "i", "o", "u", "ai", "ea", "ou", "y", "é", "ö", "ü"]
CODAS  = ["", "", "n", "r", "s", "t", "l", "nd", "ng", "st", "ck", "x"]
FOREIGN = ["東京", "日本語", "москва", "привет", "Ελλάδα", "naïve", "😀"]
SEPARATORS = [" ", "  ", "\t", "\u00a0", "\r\n", " \n\n\n "]
JUNK = ["#", "$", "%", "--", "==", "|", "+", "@"]

word():     n = 1 + below(3); w = ""
            repeat n times: w += ONSETS[below(27)] + VOWELS[below(12)]
            return w + CODAS[below(12)]
pool:       4000 words; word i (from 0) is FOREIGN[i // 97 % 7] when i % 97 == 0,
            else word()
pick():     pool[below(1 + below(4000))]
sentence(): n = 3 + below(12); s = ""
            for j from 0 to n - 1:
                if j > 0: s += ", " if below(12) == 0 else " "
                w = decimal(below(100000)) if below(30) == 0 else pick()
                if j == 0: w = w with its first byte made upper case if it is a to z
                s += w
            e = below(10); return s + ("?" if e == 0 else "!" if e == 1 else ".")
prose():    n = 1 + below(6); p = ""
            for i from 0 to n - 1:
                if i > 0: p += "\n\n" if below(4) == 0 else " "
                p += sentence()
            return p
messy():    n = 8 + below(20); m = "  "
            for j from 0 to n - 1:
                if j > 0: m += SEPARATORS[below(6)]
                w = pick(); if below(5) == 0: w = w with a to z made upper case
                m += w
            return m + ". \n"
junk():     n = 10 + below(30); s = ""
            for j from 0 to n - 1:
                if j > 0: s += " "
                s += JUNK[below(8)] + decimal(below(1000))
            return s
```

`decimal(x)` is `x` in decimal. The pool is made first, before any document.
Then for each of the `D` lines, with `texts` the texts made so far:

| `k = below(100)` | The line's text |
| --- | --- |
| 0 to 69 | `prose()` |
| 70 to 77 | `messy()` |
| 78 to 83 | `texts[below(len(texts))]` (an exact copy), or `prose()` while `texts` is empty |
| 84 to 88 | `texts[below(len(texts))] + " " + pick()`, or `prose()` while `texts` is empty |
| 89 to 92 | `1 + below(3)` words, each from its own `pick()` (the count is drawn first), joined by spaces |
| 93 to 95 | `junk()` |
| 96, 97 | `sentence() + "<|endoftext|>" + sentence()` |
| 98 | `"\u0007\ufeff" + sentence() + "\u200b" + sentence()` |
| 99 | a bad line: if `below(2) == 0`, `{"text": "` + `sentence()`, else `{"title": "` + `sentence()` + `"}` |

Every text is appended to `texts` and written as a corpus line (section 4);
a bad line is written as it is, with LF, and is not a text. Then:

1. Write `corpus.jsonl`.
2. `clean corpus.jsonl clean.jsonl min_chars=20 min_letters=500 dedup=near threshold=80`.
3. Of the kept documents, those whose place (from 0) `% 10 == 9` go to
   `heldout.jsonl` and the others to `train.jsonl`, both as corpora.
4. `train train.jsonl tokenizer.json vocab=V min_frequency=2 special=<|endoftext|>,<|pad|>`.
5. `load tokenizer.json`.
6. `encode_file train.jsonl train.ids tasks=4`.
7. `decode_file train.ids decoded.jsonl tasks=4`.
8. `quality heldout.jsonl tasks=4`.

Nothing is printed for the steps; if one fails, the program prints
`error: <code>` and exits with status 1. The result line is

```text
tokenizer_trainer documents=<D> kept=<n> vocab=<n> merges=<n> tokens=<n> heldout=<n> compression=<r> coverage=<r> entropy=<H> roundtrips=<n> files=<FNV> checksum=<FNV>
```

with `kept` from step 2, `vocab` and `merges` from step 4, `tokens` from step
6, and `heldout`, `compression`, `coverage` and `entropy` (the documents and
the values of step 8). `roundtrips` is the number of documents of
`decoded.jsonl` whose text equals that of the same document of
`train.jsonl`. `files` is the FNV of the bytes of `corpus.jsonl`,
`clean.jsonl`, `train.jsonl`, `heldout.jsonl`, `tokenizer.json`,
`train.ids` and `decoded.jsonl`, one after the other. `checksum` is the FNV of
the held-out encodings: for each document in order, its number of ids and
then its ids, each as 4 bytes.

## 13. Rules For Each Version

- **Ordinary Rust** is what a competent Rust programmer writes from this file
  with the standard library and common crates. It uses the same methods as the
  Aura version: a JSON reader of its own, pair counts in a hash map with the
  words that hold each pair and a heap of candidates checked lazily, encoding
  that joins the lowest-ranked pair again and again with a cache of words for
  each task, and one thread for each task (`threads` is `all`).
- **Expert Rust** may change every data structure and algorithm and use any
  crate but a tokenizer library. It keeps the formats and the output.
- **Aura** follows the same file in ordinary Aura with contracts, with a task
  for each group.
- No version may link a tokenizer library such as `tokenizers` or `tiktoken`.

## 14. Settled Cases

These follow from the text above or settle what it leaves open. Every version
does the same.

- **Corpus.** A line with a UTF-8 byte order mark is bad (it is not JSON). A
  `text` that is `""` is a document. A document whose text has no pre-tokens
  encodes to no ids.
- **Cleaning.** `min_chars` and `max_chars` are 1 or more, so a document that
  normalises to nothing is always `short`. `max_chars` may be below
  `min_chars`, so that every document is `short` or `long`. With
  `min_letters=0` the
  `letters` filter never holds. Exact duplicates are found before near ones,
  and a near duplicate of a duplicate is checked against kept documents only.
- **Pre-tokens.** A pre-token never holds a special token. The empty text and
  a text that is only special tokens have no pre-tokens. `"'S"` is two
  pre-tokens, `"'"` and `"S"`, and `"''s"` is `"''"` and `"s"`.
- **Training.** Special tokens in the text are never trained on. A pair is
  chosen at most once, even if it forms again later. When the corpus has no
  documents, or no pair reaches `min_frequency`, the vocabulary is the special
  tokens and the bytes, with no merges. `vocab` equal to that size learns no
  merges.
- **Decoding.** `decode` with no ids prints `text ""`. Ids of special tokens
  decode to their names unless skipped. Decoded text that is not valid UTF-8
  is made valid by lossy UTF-8 before it is printed or written.
- **Files.** An id file with no documents is 20 bytes. `encode_file` and
  `quality` read the corpus once, and a bad line costs nothing but its count.
  `decode_file` with a different tokenizer of the same size decodes without
  error.
- **Scripts.** `write` with a quoted text that has `\xHH` bytes writes them
  as they are, so files that are not UTF-8 can be made. A command's output
  file may be its input file: the input is read in full first.
