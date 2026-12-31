# Training Run Specification

A trainer for small transformer language models on one CPU. It turns a text
corpus into tokenised shards, trains a model with an automatic-differentiation
tape and AdamW, evaluates it, writes checkpoints from which a run continues to
the same bits, keeps a log, and samples text. This file is the only source for
each version. Two versions that follow it print the same bytes and read each
other's files. The weights themselves differ in their last bits between
versions, because each may add numbers in its own order.

All integers in files are little-endian. All code here is written for the
suite. It copies no other project.

## 1. Command Line

```text
training_run <steps> <width> <dir>    the benchmark of section 14, then its result line
training_run script <file> <dir>      run a script (section 13)
training_run train <dir>              train <dir>/config.toml in <dir>/run until it is finished
```

`<dir>` exists, and every path in a script or a configuration is relative to it.
`<steps>` is an even number from 2 to 100,000. `<width>` is a multiple of 4 from
4 to 1,024. `train` opens the run as the command `open` of section 13 does, so
it continues a run that has checkpoints, and prints each new line of the log.
A wrong command line and any error of the benchmark or of `train` print one
line that starts with `error: ` and exit with status 1. An unreadable script
file is such an error, but an error inside a script is not.

## 2. Common Rules

**Random numbers.** A generator holds a state from 1 to 2147483646. `next` sets
it to `state * 48271 % 2147483647` and returns it. "`next % n`" always means a
new call, and calls happen in the order of the text. `unit` is
`next / 2147483647` as a float64. `stream(seed, kind, index)` is a new generator
with the state `(seed + kind * 1000003 + index * 7919) % 2147483646 + 1`, on
which `next` has been called three times.

**Shuffle.** For `i` from `n - 1` down to 1: `j = next % (i + 1)`, and the items
at `i` and `j` change places.

**Hash.** The 64-bit FNV-1a hash: start with 14695981039346656037, and for each
byte XOR it in, then multiply by 1099511628211 modulo 2^64. It is printed as 16
lowercase hexadecimal digits.

**Decimals.** "With 3 decimals" means the exact value of the float64, rounded
to the nearest, ties to the even digit, with exactly 3 digits after the point.

**JSON output** has no spaces between tokens and has object keys sorted by
their bytes. In strings, `"` and `\` get a backslash, and backspace, tab, line
feed, form feed and carriage return are `\b \t \n \f \r`. Other characters
below U+0020 are `\u00xx` in lowercase. Everything else stands as it is.

**JSON input** follows RFC 8259 strictly. Of two equal keys in an object the
last one counts. A number is an integer when its exact value is one that fits in
a signed 64-bit integer, so `2.0` is one. A number that is too large for a finite
float64, such as `1e400`, is a fault. `-0` is 0.

**Errors.** An error is printed as `error: CODE` or `error: CODE: DETAIL`. The
codes stand in this file as `code` or `code: DETAIL`. A file that cannot be
read or written gives `io: NAME`, where NAME is the last part of its path.
Where several errors apply, the first in the order of this text is given.

## 3. Configuration

A text file in a small part of TOML. Bytes that are not UTF-8 give `syntax: line 0`.
Lines end with `\n`, and one `\r` before it is dropped. Blanks are spaces and
tabs. Blanks at both ends of a line and around `=`, `,`, `[` and `]` have no
meaning. A `#` outside a string starts a comment that goes to the end of the line.
A line is one of:

- nothing
- `[NAME]`, which starts a section
- `NAME = VALUE`, a key of the current section

A NAME is one or more of `a-z`, `0-9` and `_`. A VALUE is one of:

- `true` or `false`
- a string between `"`, in which `\"`, `\\`, `\n` and `\t` are the only escapes. A tab
  may stand in it, other characters below U+0020 may not.
- a number: an optional sign, digits, optionally `.` and digits, optionally
  `e` or `E`, an optional sign and digits. A `_` may stand between two digits. A
  number without `.` and exponent is an integer and must fit in a signed
  64-bit integer. Others must be finite float64 numbers.
- `[`, strings with `,` between them, and `]`, on one line. It may be empty, and
  a `,` after the last string is allowed.

The first line with a fault gives its error, with lines counted from 1:

1. `syntax: line N` for anything else, and for a key before the first section
2. `duplicate: line N` for a section or a key of a section that was there before

Then, in this order over the whole file:

3. `unknown: SECTION` or `unknown: SECTION.KEY` for the first one, in the order of the
   file, that is not in the table. A section comes before its keys.
4. For each key in the order of the table: `missing: SECTION.KEY` if it is needed and
   not there, `type: SECTION.KEY` for another type, `range: SECTION.KEY` for a value
   out of its range.
5. `conflict: model.heads` if `width` is no multiple of `heads`,
   `conflict: schedule.warmup` if `warmup > steps`, and
   `conflict: evaluation.patience` if `patience > 0` and `evaluation.every = 0`.

An integer may stand where a float is wanted. "Needed" keys have no default.

| Section | Key | Type | Default | Range |
| --- | --- | --- | --- | --- |
| `model` | `width` | integer | needed | 1 to 4096 |
| | `heads` | integer | needed | 1 to 64 |
| | `layers` | integer | needed | 1 to 64 |
| | `context` | integer | needed | 1 to 4096 |
| | `hidden` | integer | 4 times `width` | 1 to 16384 |
| | `activation` | string | `"gelu"` | `gelu`, `relu`, `silu` |
| | `tied` | boolean | `true` | |
| | `dropout` | float | `0.0` | 0 to 1, without 1 |
| | `scale` | float | `0.02` | 0 to 1, without 0 |
| | `seed` | integer | `1` | 0 to 2147483646 |
| `data` | `path` | string | needed | not empty |
| | `batch` | integer | needed | 1 to 4096 |
| | `accumulate` | integer | `1` | 1 to 1024 |
| | `seed` | integer | `1` | 0 to 2147483646 |
| `optimizer` | `rate` | float | needed | 0 to 1000, without 0 |
| | `beta1` | float | `0.9` | 0 to 1, without 1 |
| | `beta2` | float | `0.999` | 0 to 1, without 1 |
| | `epsilon` | float | `0.00000001` | 0 to 1, without 0 |
| | `decay` | float | `0.01` | 0 to 1 |
| | `clip` | float | `1.0` | 0 to 1000000 |
| | `undecayed` | strings | `["bias", "norm", "positions"]` | |
| `schedule` | `shape` | string | `"cosine"` | `constant`, `linear`, `cosine` |
| | `steps` | integer | needed | 1 to 1000000 |
| | `warmup` | integer | `0` | 0 to 1000000 |
| | `floor` | float | `0.1` | 0 to 1 |
| `evaluation` | `every` | integer | `0` | 0 to 1000000 |
| | `batches` | integer | `0` | 0 to 1000000 |
| | `patience` | integer | `0` | 0 to 1000000 |
| | `margin` | float | `0.0` | 0 to 1000 |
| `checkpoints` | `every` | integer | `0` | 0 to 1000000 |
| | `keep` | integer | `2` | 1 to 1000 |
| `log` | `every` | integer | `10` | 1 to 1000000 |

The **canonical text** of a configuration has every section and key of the table
in its order: `[SECTION]`, then `KEY = VALUE` lines, and an empty line between two
sections. Each line ends with `\n`. A number is written as it stood in the file,
without `_` and without a leading `+`, and a default as in the table. Strings
use the four escapes. A list is written with `, ` between its items.

## 4. Corpus and Vocabulary

A **corpus** is a file with one JSON object on each line. Its field `text`, a string,
is a document, which may be empty. Other fields are ignored. Empty lines are
skipped, but count. Errors: `corpus: line 0` if the file is not UTF-8,
`corpus: line N` for the first line that is not such an object, and
`corpus: empty` without any document.

The **vocabulary** of a corpus is every different character (Unicode code point) of its
documents, sorted by code point. The token of a character is its place, from 0. The
token `end` follows the last character. A vocabulary has at most 65,535
tokens, with `end`, or the error is `corpus: vocabulary`. It is stored as
`{"characters":["\n"," ","a"]}`. Text with a character that is not in the
vocabulary gives `character: U+XXXX`, with at least 4 uppercase hexadecimal digits.

### Making a corpus

`corpus(documents, seed)` uses the generator `stream(seed, 1, 0)`.

```text
STARTS  b c d f g h k l m n p r s t v w
MIDDLES a e i o u é
ENDS    (empty) n r s l th
```

1. It makes 120 words: `next % 2 + 1` syllables, each from one number
   `r = next` as `STARTS[r % 16]` and `MIDDLES[r / 16 % 6]`, then `ENDS[next % 6]`.
   Equal words are kept.
2. Each word in turn gets four followers, `next % 120` each.
3. Each document has `next % 5 + 2` sentences. A sentence has `next % 6 + 3` words.
   The first is word `next % 120`. For each further one `r = next`: it is follower
   `r / 5 % 4` of the word before it if `r % 5 < 4`, else word `r / 5 % 120`. After the
   words, `next % 8` gives the end: 0 is `?`, 1 is `!`, others `.`.
   The words have one space between them, and the first letter is made upper case.
4. The sentences have one space between them. The document is the line
   `{"text":"..."}`.

## 5. Shards

A shard file holds the tokens of documents:

| Bytes | Content |
| --- | --- |
| 0 to 3 | `TKSH` |
| 4 to 5 | the version, 1 |
| 6 to 7 | the bytes of a token, 2 |
| 8 to 11 | the size of the vocabulary |
| 12 to 15 | the number of documents, D |
| 16 to 23 | the number of tokens, T |
| 24 to 31 | the hash of all bytes from 32 on |
| then 4 D | the number of tokens of each document |
| then 2 T | the tokens |

A dataset is a directory with `vocabulary.json`, its shards, and `index.json`:
`{"shards":[{"documents":D,"file":NAME,"split":SPLIT,"tokens":T},...],"vocabulary":V}`,
where SPLIT is `train` or `validation`.

**Preparing** a dataset from a corpus: document `i`, from 0, goes to `validation` when `K > 0`
and `i % K = K - 1`, else to `train`. A document gives its tokens and `end`. For
each split, documents are added in order to a shard, and the shard is closed when it
has at least `shard_tokens` tokens or no document is left. The files are
`train-00000.tok`, `train-00001.tok`, ... and `validation-00000.tok`, .... A split without
documents has no shard. The index lists the `train` shards first. The directory is made
with its parents if it is not there. The files are written in the order vocabulary,
shards, index.

**Opening** a dataset:

1. `index.json` must have exactly these fields and types, integers of at least 0,
   and `vocabulary` from 1 to 65,535. Otherwise: `index`.
2. `vocabulary.json` must have exactly the field `characters`, an array of strings of
   one character, strictly ascending, one fewer than `vocabulary`. Otherwise: `vocabulary`.
3. Each shard, in the order of the index, is read whole and must pass these tests, or
   the error is `shard: FILE: REASON`, where FILE is the last part of its path:

| Reason | Test |
| --- | --- |
| `short` | the file has at least 32 bytes |
| `magic` | the first four bytes |
| `version` | the version is 1 and the size of a token 2 |
| `length` | the file has exactly `32 + 4 D + 2 T` bytes |
| `hash` | the hash |
| `documents` | no document has 0 tokens, and together they have T |
| `vocabulary` | the size is that of the index |
| `token` | every token is below the size of the vocabulary |
| `counts` | D and T are those of the index |

## 6. Loader

With the context `C`, a shard of `T` tokens has `(T - 1) / C` windows, rounded down (0
for an empty shard). Window `w` starts at token `w * C`. Its inputs are the `C` tokens from there,
and its targets the `C` tokens from one later.

The order of epoch `e` comes from `stream(data.seed, 2, e)`: the places of the `train`
shards among each other (0, 1, ...) are shuffled, and then, for each shard in the new
order, its windows `0, 1, ...` are shuffled. The epoch is the windows of the first
shard, then of the second and so on.

A **batch** is the next `batch` windows. When an epoch has none left, the next one
begins, also inside a batch. The loader's state is the epoch and the
position, which is the number of windows of that epoch that were used. After the
last window of an epoch the position is its length, and the epoch only changes when
another window is needed.

A configuration whose `train` split has no window gives `data: train`. If
`evaluation.every > 0` and `validation` has none, it is `data: validation`.

Validation batches take the `validation` windows in the order of the shards and of
their places, `batch` at a time. The last one may be smaller. `evaluation.batches`
is the greatest number of batches, and 0 means all.

## 7. Model

With `V` tokens, width `D`, `H` hidden, `C` context, `L` layers. Vectors are rows, so a layer
computes `x W + b`. All numbers of the model are float32. The parameters, in order:

```text
embed.tokens.weight              [V, D]
embed.positions.weight           [C, D]
blocks.I.norm1.weight            [D]        for each block I from 0
blocks.I.norm1.bias              [D]
blocks.I.attention.input.weight  [D, 3 D]
blocks.I.attention.input.bias    [3 D]
blocks.I.attention.output.weight [D, D]
blocks.I.attention.output.bias   [D]
blocks.I.norm2.weight            [D]
blocks.I.norm2.bias              [D]
blocks.I.feed.input.weight       [D, H]
blocks.I.feed.input.bias         [H]
blocks.I.feed.output.weight      [H, D]
blocks.I.feed.output.bias        [D]
norm.weight                      [D]
norm.bias                        [D]
head.weight                      [V, D]     only if not tied
```

**First values.** One generator, `stream(model.seed, 3, 0)`, for all parameters in this
order, each in row-major order. A `norm` weight is 1 and a bias 0, without
numbers. Every other number is `sqrt(-2 ln(a)) * cos(2 pi b) * s` with `a = unit` and
then `b = unit`, computed in float64 and rounded. `s` is `model.scale`, and for the two
`output.weight` of a block `model.scale / sqrt(2 L)`.

**Forward.** For windows of `C` tokens, or shorter ones when sampling:

1. `x = tokens[t] + positions[p]` for token `t` at place `p` of its window, then dropout.
2. For each block: `x = x + dropout(attention(norm1(x)))`, then
   `x = x + dropout(feed(norm2(x)))`.
3. `scores = norm(x) Wᵀ`, where `W` is `embed.tokens.weight` if tied, else `head.weight`.

`norm(x) = (x - mean) / sqrt(variance + 0.00001) * weight + bias` over the numbers of a
row, with the variance as the mean of the squares. `attention`: `x W + b` with `input`
gives `3 D` columns, which are the queries, keys and values. Each is cut into `heads` parts
of size `S = D / heads`. For each head and window, the shares of the tokens are
`softmax(q kᵀ / sqrt(S))` over the places up to its own, and the result is the shares times
the values. The heads are joined again and go through `output`. `feed`: `input`, the activation, and
`output`. The activations are `max(x, 0)`, `gelu(x) = x/2 (1 + tanh(sqrt(2/pi) (x + 0.044715 x³)))`
and `silu(x) = x / (1 + e^-x)`.

**Dropout** with the chance `p`: for each number of `x`, in the order of windows,
places and columns, one `unit` of the run's dropout generator. If it is below `p` the
number becomes 0, else it is divided by `1 - p`. With `p = 0`, in evaluations and in sampling
nothing changes and no number is taken. The generator starts as `stream(model.seed, 4, 0)` and
goes on through the whole run.

**Loss.** The mean over all tokens of a batch of `ln(sum(e^scores)) - scores[target]`.

**Gradients** are the exact slopes of the loss, worked out backwards over a tape of the
operations. The slope of `max(x, 0)` at 0 is 0.

## 8. Update

Step `s`, from 1, does this:

1. For each of `accumulate` batches: the loss, and its gradients divided by
   `accumulate`, which are added up. The loss of the step is the mean of the losses.
2. `norm` is the root of the sum of the squares of all gradients, in float64. If the
   loss or the norm is not finite, the step ends with `diverged: step S`.
3. If `clip > 0` and `norm > clip`, all gradients are multiplied by `clip / norm`,
   and the step counts as clipped.
4. AdamW with the rate `r(s)`. For each parameter `w` with gradient `g`, from `m = v = 0`:

```text
m = beta1 m + (1 - beta1) g
v = beta2 v + (1 - beta2) g²
w = w (1 - r decay)                     only for a decayed parameter
w = w - r (m / (1 - beta1^s)) / (sqrt(v / (1 - beta2^s)) + epsilon)
```

If a number of any `w` or `v` is not finite after that, the step ends with `diverged: step S` too.

A parameter is decayed unless its name contains one of the strings of `undecayed`.

**Rate.** With `low = rate * floor`: for `s <= warmup` it is `rate * s / warmup`. After
that, with `t = (s - warmup) / (steps - warmup)`, it is `rate` for `constant`,
`rate + (low - rate) t` for `linear`, and `low + (rate - low) (1 + cos(pi t)) / 2` for `cosine`.

## 9. Evaluation and Early Stopping

An evaluation runs the validation batches without dropout. Its loss is the mean over all
their tokens, and its accuracy the share of tokens whose target has the highest
score, the first of equal ones.

The first evaluation **improves**, and later ones do if `loss < best - margin`. Then
`best` is this loss, `best_step` this step and `bad` is 0. Otherwise `bad` grows by 1.
If `patience > 0` and `bad >= patience`, the run stops early.

## 10. The Run

A run is a directory with `config.toml` (the canonical text), `log.jsonl` and
`checkpoints/`. After the update of step `s`, in this order:

1. If `s = 1`, `s = steps` or `s % log.every = 0`: a `step` line in the log.
2. If `evaluation.every > 0` and (`s % evaluation.every = 0` or `s = steps`): an evaluation and its line. If its
   loss is not finite, there is no such line, and the step ends with `diverged: step S`.
3. The run is finished if it stops early or `s = steps`. Then a `stop` line.
4. If it is finished, or `checkpoints.every > 0` and `s % checkpoints.every = 0`: a
   `checkpoint` line, and the checkpoint.

The lines of the log are JSON output, with these fields:

| Event | Fields |
| --- | --- |
| `start` | `event`, `parameters` (how many numbers), `steps`, `train_windows`, `validation_windows` |
| `step` | `epoch` (after the step), `event`, `loss` (3 decimals), `norm` (before clipping, 2 decimals), `rate` (8 decimals), `step`, `tokens` (inputs so far) |
| `evaluation` | `accuracy` (2 decimals), `event`, `improved`, `loss` (3 decimals), `perplexity` (`e^min(loss, 20)`, 1 decimal), `step` |
| `stop` | `event`, `reason` (`steps`, or `patience` if it stops early before the last step), `step` |
| `checkpoint` | `event`, `kept` (the steps of the checkpoints that are there after this one, ascending), `step` |
| `diverged` | `event`, `step` |

A `start` line is written when a run is made. A step that diverges writes a
`diverged` line and closes the run without a checkpoint. A step on a finished run gives `finished`,
and so does one after the last step if that ended in an error.

## 11. Checkpoints

The checkpoint of step 20 is the directory `checkpoints/step-00000020` with three files.

`model.safetensors` and `optimizer.safetensors` are in the safetensors format: 8 bytes with
the length of the header, the header, and the data. The header is JSON output, filled up with spaces so
that its length is a multiple of 8. It has
`"__metadata__":{"format":"pt","step":"20"}` and for each tensor
`"NAME":{"data_offsets":[START,END],"dtype":"F32","shape":[...]}`. The tensors lie in the order of
their names without gaps. The optimizer's tensors are `m.NAME` and `v.NAME` for each parameter NAME.

`state.json` is

```text
{"bad":0,"best_checkpoint":20,"best_loss":2.5,"best_step":20,"clipped":3,"dropout":123,"epoch":0,
 "evaluations":2,"finished":false,"hashes":{"model.safetensors":HASH,"optimizer.safetensors":HASH},
 "log_bytes":1234,"position":320,"step":20,"tokens":20480,"version":1}
```

on one line and with `\n` at the end. `best_loss` is a number that reads back as the same float64, or `null`
before the first evaluation. `dropout` is the state of its generator. `log_bytes` is the
size of the log with the `checkpoint` line. `best_step` is 0 without an evaluation. `best_checkpoint` is the step of
the last checkpoint that was made in the same step as an evaluation that improved, or 0.

**Writing.** The files go to `checkpoints/tmp-step-00000020`, are synced, and the
directory is renamed. A directory that already has the name is removed first. Then old
checkpoints are removed: the `keep` newest and that of `best_checkpoint` stay.

**Reading** a checkpoint finds the first of these faults, as `checkpoint: REASON`:

| Reason | Test, in this order |
| --- | --- |
| `missing` | `state.json` can be read |
| `state` | it is JSON with exactly these fields and types, `version` 1, the step of its directory, integers of at least 0, `dropout` from 1 to 2147483646, `bad` at most `evaluations`, `best_step` at most `step`, and `best_loss` `null` exactly when `evaluations` is 0 |
| `missing`, `hash` | `model.safetensors` can be read and has its hash, then `optimizer.safetensors` |
| `tensors` | `model.safetensors`, then `optimizer.safetensors`, is a safetensors file with exactly the names and shapes of the configuration, dtype F32, the layout above, `__metadata__`, and finite numbers |

**Opening** a run directory:

1. If it has no `config.toml`, it is made, with its parents, `config.toml`, an empty `checkpoints` and a
   log with the `start` line. A log and checkpoints that were there are replaced. The run is new.
2. Otherwise the text of `config.toml` must be the canonical text of the given
   configuration, or the error is `changed`.
3. What is named `tmp-...` in `checkpoints` is removed, a file or a directory.
4. The newest checkpoint that can be read is loaded, if its `position` is at most the length of its
   epoch. The newer ones, which failed one of these tests, are counted and removed, also where one is a file. Without a good checkpoint the run begins again: the log
   is replaced by its `start` line.
5. The log is cut to `log_bytes`. If it is shorter or not there, the error is `log: short`.

The configuration's errors, then those of the dataset and the loader, come before all of this. Names
in `checkpoints` that are not `step-` and 8 digits or `tmp-...` are left alone.

A run that is closed at any moment and opened again must reach the same files, bit for
bit, as a run that was never closed, as long as one version of the program does both.

## 12. Sampling

The tokens start as `end` and the tokens of the prompt. Until `tokens` new ones are made, the model
reads the last `C` tokens, or all if there are fewer, with places from 0. The next token comes from the
last token's scores:

- With temperature 0 it is the one with the highest score, the first of equal ones. No random
  number is taken.
- Otherwise the tokens are ordered by falling score, equal ones by token. If `top_k > 0`,
  the first `top_k` stay. Their chances are the softmax of `score / temperature`. The shortest beginning whose
  chances add up to at least `top_p` stays, or all. With `u = unit * (the sum of the chances that stay)`, the
  first token at which the running sum is above `u` is taken, or the last.

`end` stops the text and is not part of it. The generator is `stream(seed, 5, 0)`. If one of the scores is not
finite, the error is `diverged` without a step.

## 13. Scripts

A script has one command on each line. Empty lines and lines that start with `#` are
skipped. If a line contains a space followed by `"`, the first such `"` starts the command's **text**, a JSON
string that goes to the end of the line. What stands before that space is split at each space into
words. After the command's name come its fixed words, then `key=value` words in any order.

`usage` is the error for an unknown command, a wrong number of words, a key that is unknown, twice or missing,
a value of the wrong form or range, a text that is not a valid JSON string, and a text that is
missing or not expected. Whole numbers are 1 to 10 digits. Reals are 1 to 10 digits, optionally with `.` and 1 to 10
digits. An error ends its command, and the script goes on.

`usage` comes first. Then a command on a run gives `closed` if no run is open.

| Command | What it does and prints |
| --- | --- |
| `corpus FILE documents=N seed=S` | writes a corpus (N from 0 to 1000000, S to 2147483646): `documents=N bytes=B hash=H` |
| `write FILE TEXT` | writes the text to a file: `bytes=B` |
| `show FILE` | prints the lines of a text file; if it is not UTF-8, `io: NAME` |
| `list DIR` | the names in a directory, sorted by bytes, with a space between them, or `-` |
| `patch FILE AT HEX` | replaces bytes from the place AT, `patched`. HEX is 1 or more pairs of digits. If they do not fit in the file, `usage` |
| `truncate FILE SIZE` | keeps the first SIZE bytes, fewer than there are, else `usage`: `truncated` |
| `remove PATH` | removes a file, or a directory with all in it: `removed` |
| `copy FROM TO` | copies a directory to a new one: `copied`. If TO exists, `io` with the name of TO, else for a failure that of FROM. A copy into the directory itself is a failure |
| `prepare CORPUS DIR shard_tokens=N validation=K` | section 5 (N from 1, K from 0): prints the dataset as below |
| `dataset DIR` | opens a dataset and prints it |
| `encode DIR TEXT` | the tokens of a text, with `,` between them, or `-` |
| `config FILE` | the canonical text |
| `parameters FILE` | for each parameter of a configuration `NAME SHAPE decayed` or `NAME SHAPE undecayed`, with a shape like `4x8`, then `parameters=N` |
| `rates FILE STEP,STEP,...` | the rates of these steps (1 to `steps`, else `usage`), 8 decimals, a space between them |
| `batches FILE count=N epoch=E position=P` | the windows of the next N (1 to 1000) batches from this state |
| `tokens FILE` | the first batch: for each window its inputs and last target, with `,` between them |
| `weights FILE OUT` | writes the first values of the parameters as a safetensors file with the step 0: `tensors=N parameters=N` |
| `gradients FILE OUT` | writes the gradients of the first batch for these values, without dropout, in the same form: `loss=L norm=N` (3 decimals) |
| `check FILE` | compares gradients with differences: `checked=N good=N` |
| `open FILE RUN` | opens a run, after closing any other: `new`, or `opened step=S skipped=N` with the count of section 11 |
| `steps N` | does up to N (1 to 1000000) steps, fewer if the run finishes, and prints the new lines of the log |
| `run` | the same, until the run is finished |
| `save` | makes a checkpoint now, with its `checkpoint` line, and prints that line |
| `state` | prints the state |
| `evaluate` | an evaluation that changes nothing: `loss=L accuracy=A tokens=N` (3 and 2 decimals), or `data: validation` without a window, or `diverged` if the loss is not finite |
| `sample tokens=N temperature=T top_k=K top_p=P seed=S TEXT` | samples after the prompt TEXT (N from 1 to 10000; T from 0 to 10; P from 0 to 1): the text as a JSON string, then ` tokens=N stop=end` or `stop=length`, where N counts the tokens of the text |
| `close` | closes the run without a checkpoint: `closed` as plain output |
| `checkpoints RUN` | for each checkpoint, ascending, `step=S good` or `step=S REASON`, or `none` |
| `compare RUN RUN` | whether two runs are the same, below |
| `summary RUN` | reads the log, below |

`encode`, `tokens`, `weights`, `gradients`, `batches` and `check` open the dataset, and all but `encode` the loader.
A configuration is read and its errors given before the dataset is opened. In `parameters` the
dataset is opened too, for the size of the vocabulary. When `steps`, `run` or `save` ends in an error, the
new lines of the log are printed first, and then the error. The errors `diverged` close the run.

**Dataset lines.** `vocabulary=V train=D/T validation=D/T` with the sums of the documents and tokens of each
split, then for each shard `FILE documents=D tokens=T hash=H` with the hash from its header.

**Batches.** For each batch `E:P` with the state before it, then for each window ` S:W`, the shard
(its place among the `train` shards) and the window. P may be from 0 to the epoch's length, else `usage`. The
state is that of the loader, so a batch can start as `0:12` and take its first window from epoch 1.

**`check`.** With the values and batch of `gradients`: for each parameter, take the number with the
largest gradient by size, the first of equal ones. Work out the loss with this number 0.01
higher and 0.01 lower, and divide the difference by that of the two float32 numbers. It is good if it
differs from the gradient by at most `0.002 + 0.02 |gradient|`.

**State.** `step=S epoch=E position=P dropout=N tokens=T clipped=N evaluations=N best=L best_step=S best_checkpoint=S bad=N finished=false`,
where L has 3 decimals or is `-`.

**`checkpoints` and `compare`** use the `config.toml` of the run, so they open the dataset for the size of the
vocabulary. `compare` finds the first difference: `different: config`,
`different: log line N` (counted from 1, and also where only one log has a line N), `different: step` for the newest
checkpoints, good or not, which may both be missing, and `different: FILE` for its files in the order `model.safetensors`,
`optimizer.safetensors`, `state.json`, compared by bytes. Otherwise `same step=S`, with 0 if
there is no checkpoint. A file that cannot be read gives `io: NAME`. Only the first run's configuration
is read, and it must be right.

**`summary`** reads a log line by line. A last line without `\n` is left out and counted as `partial=1`. A
line that is not a JSON object with a string `event` and, except for `start`, an integer `step` gives
`log: line N`, and so does a `step` or `evaluation` line without a number `loss`. An unknown event is
right. It prints:

```text
events=5 partial=0 checkpoint=1 evaluation=1 start=1 step=2
step first=1:3.401 last=20:2.950 lowest=20:2.950
evaluation first=20:3.000 last=20:3.000 lowest=20:3.000
```

First come the counts of each event that is there, sorted by name. `first`, `last` and `lowest` are
a step and its loss with 3 decimals. The lowest is the first of equal ones. A line without any
such event is left out.

## 14. Benchmark

With the arguments `S` and `W`:

0. The directories `whole` and `parts` of an earlier benchmark are removed.
1. The corpus `corpus.jsonl` with `100 + 4 S` documents and seed 4021.
2. The dataset `data` with `shard_tokens=8192` and `validation=10`.
3. The configuration `config.toml`, which is this text with `S` and `W` put in and whole divisions:

```text
[model]
width = W
heads = 4
layers = 2
context = 64
dropout = 0.1
seed = 11
[data]
path = "data"
batch = 8
accumulate = 2
seed = 12
[optimizer]
rate = 0.003
decay = 0.05
[schedule]
steps = S
warmup = S / 10
[evaluation]
every = max(1, S / 4)
batches = 4
[checkpoints]
every = S / 2
keep = 3
[log]
every = max(1, S / 10)
```

4. The run `whole` is trained until it is finished.
5. A second run is made in `parts` from the first: the directory with its `config.toml`, a
   copy of `log.jsonl`, and in `checkpoints` a copy of the checkpoint of step `S / 2`. It is
   opened and trained until it is finished. Then the two are compared as the command
   `compare` does, and any answer but `same` is the error `compare: ANSWER`.
6. The trained model of `parts` samples four texts of up to 48 tokens. Text `i` from 0 has the seed `100 + i`,
   the prompt that is the first word of validation document `i` (its characters before the
   first space), and in turn these settings: temperature 0; 0.8; 1 with `top_k` 10; 1 with `top_p` 0.9.
   The settings that are not named are `top_k` 0 and `top_p` 1. With fewer than four validation documents
   there are fewer texts.

It prints

```text
training_run steps=S width=W parameters=N tokens=N epoch=E clipped=N first=L last=L best=L best_step=N written=N checksum=H
```

`parameters` is how many numbers the model has. `tokens`, `epoch`, `clipped`, `best` and `best_step` are those of
the state at the end of `parts`. `first` and `last` are the losses of the steps 1 and `S` of `whole`, and these and `best` have 2 decimals.
`written` is the sum of the tokens of the four texts. The checksum is the hash of these bytes, one after the other:
the file `corpus.jsonl`, the dataset lines of section 13 with a `\n` after each, `epoch=E position=P dropout=N`
from the state at the end and `\n`, and each text as a JSON string and `\n`.
