# Data Loader Service Specification

A service that feeds training jobs. It reads sharded datasets, shuffles them,
mixes them by weight, turns text into tokens, packs the tokens into rows of a
fixed length and sends batches of rows to the ranks of a job over TCP. A rank
can stop at any batch and go on later with exactly the next one. This file is
the only source for each version. Two versions that follow it print the same
bytes and write the same files.

All integers in files and frames are little-endian and unsigned. All code here
is written for the suite. It copies no other project.

## 1. Command Line

```text
data_loader_service <batches> <dir>                  the benchmark of section 14, then its result line
data_loader_service script <file> <dir>              run a script (section 13)
data_loader_service serve <dir> <config> <address>   serve a configuration until stopped
```

`<dir>` exists. All file names in scripts and configurations are relative to
it. `<batches>` is from 1 to 1,000,000. `serve` loads the configuration, listens
on an address such as `127.0.0.1:0`, prints `listening on <host>:<port>` with
the real port, and flushes. A wrong command line, a script or configuration
that can't be read, and an address that can't be used print one line that starts
with `error: ` and exit with status 1. A script exits with status 0 whatever
its commands do.

## 2. Common Rules

**Random numbers.** A generator holds a state, at first its seed, from 1 to
2147483646. `next` sets the state to `state * 48271 % 2147483647` and returns
it. "`next % n`" always means a new call. Calls happen in the order of the text.

**Hash.** The 64-bit FNV-1a hash: start with 14695981039346656037, and for
each byte XOR it in, then multiply by 1099511628211 modulo 2^64. It is printed
as 16 lowercase hexadecimal digits.

**Seeds.** `seed(a, b, ...)` is `h % 2147483646 + 1`, where `h` is the hash of
the numbers, each as 8 bytes.

**Checksum.** The CRC-32 of zlib and PNG, printed as 8 lowercase hexadecimal
digits.

**JSON output** has no spaces between tokens and has object keys sorted by
their bytes. In strings, `"` and `\` get a backslash, and backspace, tab, line
feed, form feed and carriage return are `\b \t \n \f \r`. Other characters
below U+0020 are `\u00xx` in lowercase. Everything else stands as it is.

**JSON input** follows RFC 8259 strictly, with JSON whitespace allowed around
the value. Of two equal keys in an object, the last one counts. Invalid UTF-8
and a lone surrogate make the text invalid. So does a text in which the bytes
`,`, `[` and `{` occur more than 200,000 times in all, also inside strings.
Containers nested more than 100 deep and numbers that no 64-bit float can hold
are not specified. A number is whole when its exact value fits in a signed
64-bit integer, so `2.0` and `2e1` are whole.

**Paths.** A file name in a manifest or configuration must not be empty, start
with `/` or have a part `..`. Parts are what stands between `/`.

**Faults** have a code and a detail and are written `<code> <detail>`. When
several apply, the first in the order of this file is the one to report.

## 3. Vocabulary

A file with one line for each token, in order from id 0: the standard padded
base64 of its bytes and `\n`. The first 256 lines are the single bytes 0 to 255
in order. There are at most 65,000 tokens, none is empty, longer than 64 bytes
or there twice, and the last line has its `\n`. A file that can't be read is
fault `io <file>`, and any other fault in it `vocab <file>`.

With `n` tokens, `n` is the padding token and `n + 1` the end token. Text never
gives them.

**Encoding.** At each position of the text's UTF-8 bytes, the longest token
that fits is next. **Decoding** joins the bytes of the tokens. Bytes that are not
UTF-8 are replaced by U+FFFD, one for each byte that isn't part of a valid
character. Ids from `n` give nothing.

## 4. Shards

A shard is a file with samples. A sample has a **key**, and either a **prompt**
and a **text**, or tokens and the number of tokens that belong to its prompt.
Tokens of a text sample are the encoded prompt followed by the encoded text,
each encoded alone. Without a prompt, the prompt is empty.

### JSON lines (`jsonl`)

One JSON object for each line, separated by `\n`. The last line may lack its `\n`.
`text` is a string. `prompt` and `id` may be left out and are strings
otherwise. Other fields are ignored. The key is the `id`, or the number of the
line from 0. An empty file has no samples. Fault: `format`, for the first line
that is something else, an empty line included.

### Tar (`tar`)

A POSIX tar file. It is a series of entries, each a header of 512 bytes and
its data, filled with zeros up to a multiple of 512. A block of 512
zero bytes where a header should be ends the archive, and what follows is ignored.
In a header:

| Offset | Size | Field |
| --- | --- | --- |
| 0 | 100 | name, up to its first zero byte |
| 124 | 12 | size, octal digits |
| 148 | 8 | sum of all header bytes, with these 8 as spaces, octal digits |
| 156 | 1 | type |
| 257 | 5 | `ustar` in archives that have a prefix |
| 345 | 155 | prefix, up to its first zero byte |

An octal field may start with spaces, needs at least one digit, and ends at its
end or at a space or zero byte. When bytes 257 to 261 are `ustar` and byte 262 is zero
and the prefix is not empty, the name is `<prefix>/<name>`. Types `0` and zero
are files. Type `L` holds the name of the next entry as its data, up to the first
zero byte. Type `x` holds records `<length> <key>=<value>\n`, where the length in
decimal, which may have leading zeros, counts the whole record, and the value of the last record with key `path` is the
name of the next entry. `x` goes before `L`, and both before the
header. Entries of other types are skipped and use up such a name.

First the whole archive is walked. Faults, for each header in the order of the
table here: `truncated` if fewer than 512 bytes are left, `header` for a wrong
size field, `header` for a wrong sum field or another sum, `truncated` if the filled data goes
past the end, `header` for an `L` or `x` entry with bad records, and `header` for a
name that is not UTF-8. The file must reach its zero block: without one, it is `truncated`.

Then files are grouped. A file's **key** is its name up to the first `.` after
the last `/`, and its **extension** is what follows this `.`. Files without a `.`
there or with an empty extension are ignored. Neighbouring files with the same key
are one sample. A sample has one of these, in the order of the files:

- `txt`: the text, UTF-8. With it there may be a `json` file, an object whose field
  `prompt`, if there, is a string.
- `tok`: tokens, in the format below.

Other extensions are ignored, but none may occur twice in a sample. A
sample with `json` and `tok` is good, and its `json` file only has to be an
object. A sample with neither `txt` nor `tok`, or with both, and any bad file is
fault `format`.

### Token files (`tok`)

The bytes `TOK1`, the number of tokens (4 bytes), the number of them that are the
prompt (4 bytes, not more), then each token as a varint: 7 bits a byte, the low
ones first, with the top bit set on all bytes but the last. A varint has at most 3
bytes. Tokens are below `n` of the vocabulary, and the file ends with
the last one.

### Opening a shard

A manifest says what a shard is. The faults of a shard, in this order:
`missing` if the file can't be read, `size` for another number of bytes,
`checksum`, then the faults of the format above, then `samples` for another
number of samples. In messages they are `shard <file>: <fault>` with the name
from the manifest.

## 5. Manifests

A JSON file that describes a dataset:

```json
{"format":"shards-1","kind":"jsonl","name":"books","samples":900,"shards":[{"bytes":81234,"crc32":"0a1b2c3d","file":"books-00000.jsonl","samples":300}, ...]}
```

`format` is `shards-1`, `name` a string that is not empty, `kind` `jsonl` or
`tar`, `shards` a list of at least one object, and `samples` the sum of
theirs. In a shard, `file` is a path relative to the directory of the manifest,
and no two are equal. `bytes` and `samples` are whole numbers from 0 to 2^40, and
`crc32` is 8 lowercase hexadecimal digits. Other fields are ignored.

Faults: `io <file>`, `json <file>` for a text that isn't a JSON object, then
`manifest <file>: <place>` for the first field that is missing or wrong, in the order
`format`, `name`, `kind`, `shards`, then for each shard `shards[i]` if it is not an
object, `shards[i].file`, `shards[i].bytes`, `shards[i].crc32`,
`shards[i].samples`, and last `samples`.

## 6. Configuration

A JSON object. Fields without a default must be there.

| Field | Values | Default |
| --- | --- | --- |
| `seed` | whole, 1 to 2147483646 | |
| `vocab` | path | |
| `datasets` | list of 1 to 16 objects | |
| `mixing` | `random` or `even` | `random` |
| `shuffle_shards` | true or false | true |
| `buffer` | whole, 1 to 65536 | 256 |
| `packing` | `split` or `fit` | `split` |
| `open_rows` | whole, 1 to 64 | 1 |
| `sequence` | whole, 2 to 32768 | |
| `batch` | whole, 1 to 4096, `batch * sequence` at most 4194304 | |
| `partial` | true or false | true |
| `ranks` | whole, 1 to 64 | 1 |
| `workers` | whole, 1 to 16 | 1 |
| `prefetch` | whole, 1 to 1024 | 4 |
| `damaged` | `fail` or `skip` | `fail` |

In `datasets`:

| Field | Values | Default |
| --- | --- | --- |
| `manifest` | path | |
| `weight` | whole, 1 to 1000000 | 1 |
| `epochs` | whole, 0 to 1000000, 0 is without end | 0 |
| `min_tokens` | whole, 1 to 1000000 | 1 |
| `max_tokens` | whole, 0 to 1000000, 0 is without limit | 0 |

Faults: `io <file>`, `json <file>`, then `config <place>` for the first field
that has no meaning, by the order of its bytes, then for the first one that is missing or
wrong in the order of the tables. A dataset's place is `datasets[i]` if it is not
an object, otherwise `datasets[i].<field>`, and its unknown fields come before its
known ones. `null` is a wrong value. All datasets are checked before `mixing`.
Then the vocabulary is loaded, and then the manifests in order. Each manifest gives
its own faults first. Then `config datasets[i].name` is the fault of a dataset with
the name of an earlier one, and `config datasets[i].shards` of one with fewer
shards than there are lanes (section 7).

The **fingerprint** of a configuration is the hash of these lines, each with
`\n`: the configuration as JSON output with all fields of the tables but `prefetch`,
with defaults filled in; the hash of the vocabulary file; and for each
dataset the hash of its manifest file.

## 7. The Order Of Samples

Each rank has `workers` workers. A rank and a worker make a **lane**, with the
number `rank * workers + worker`, and there are `lanes = ranks * workers` of them.
A lane works alone, so what it gives never depends on another one or on time.

**Shards.** For dataset `d` (from 0) and epoch `e` (from 0), the shards are
listed in the order of the manifest. With `shuffle_shards`, a generator
starts at `seed(S, 1, d, e)`, where `S` is the configuration's `seed`, and for `i`
from the last place down to 1 the places `i` and `next % (i + 1)` are swapped. A
lane has the shards at the places `p` with `p % lanes` equal to its number, in
order of `p`.

**Samples.** A lane reads the samples of its shards one after the other. `t` is
the number of tokens of a sample. A sample with `t < min_tokens` is dropped as
**short**, and one with `max_tokens > 0` and `t > max_tokens` as **long**. A
damaged shard is dropped as a whole if `damaged` is `skip`. With `fail`, the lane stops with
the shard's fault. Shards are opened when their first sample is needed, or the next
shard's after the last sample of one was read and more are needed.

**Buffer.** To draw a sample of a dataset in a lane:

1. While the buffer has fewer than `buffer` samples and the lane has more of
   this epoch, the next one goes to the end of the buffer.
2. If the buffer is empty, the epoch is over. The dataset **ends** in this lane if this
   epoch gave no sample, or if it was the last of `epochs`. Otherwise the next epoch
   starts, and it goes on with step 1.
3. `i = next % size` of the buffer. Sample `i` is drawn, and the last one of the
   buffer takes its place.

The generator of step 3 starts each epoch at `seed(S, 2, d, e, lane)`.

**Mixing.** Datasets that have not ended are live. For each sample, a lane
chooses a live dataset:

- `random`: with a generator that starts at `seed(S, 3, lane)`, `x = next %
  total` of the live weights, and the first live dataset whose weight
  together with those of the live ones before it is above `x`.
- `even`: each dataset has a credit, at first 0. Each live one gets its weight
  added. The live one with the highest credit, the first on a tie, is chosen, and the total
  of the live weights is taken from its credit.

If the chosen dataset ends when a sample is drawn, the lane chooses again. An ended
dataset's credit becomes 0.

## 8. Rows And Batches

A sample gives `t + 1` tokens: its own and the end token. Rows have `sequence`
tokens. A **piece** is a range of the tokens of one sample in a row. A lane has
**open** rows, in the order they were opened, and **done** rows.

- `split`: there is one open row. A sample fills what is left of it, and goes on in new rows
  as long as tokens are left. A full row is done at once.
- `fit`: a sample with more than `sequence` tokens is cut to its first `sequence`
  tokens and counts as **truncated**. It goes whole into the first open row
  with room for it. If there is none and there are `open_rows` of them, the fullest open row, the
  first on a tie, is done as it is. Then the sample opens a new row. A full
  row is done at once.

To make a batch, a lane draws and packs samples until it has `batch` done rows.
When all datasets have ended, all open rows are done, in their order. The batch is
the first `batch` done rows. When fewer are left, they make a last batch if
`partial` is true and there is at least one. Then the lane has ended.

In a batch, a row has for each place a token, a **segment**, which is the number of its piece in
the row from 1, and a **mask** bit, which is 1 if the token is to be learned:
that is for all tokens but those of the prompt. Places after the last piece have the padding token,
segment 0 and mask 0.

**A rank's batches** are numbered from 0. Its lanes take turns, worker 0
first, and one that has ended is left out. If the lane whose turn it is has stopped
with a fault, the rank gives this fault in place of a batch, and again each time a batch
is asked for. When all lanes have ended, the rank's batches end.

A service makes up to `prefetch` batches ahead in each lane. Nobody can see how
many there are.

## 9. Positions

The position of a rank before batch `b` is what is needed to go on with it. It is JSON
output:

```json
{"batch":7,"fingerprint":"...","lanes":[...],"rank":0,"turn":1}
```

`turn` is the worker after the one that gave batch `b - 1`, or 0 at the start. Each
lane is as it was after its last batch before `b`, or new. Its object:

| Field | Meaning |
| --- | --- |
| `credits` | list with each dataset's credit, 0 with `random` |
| `done`, `open` | lists of rows |
| `finished` | true once all datasets have ended and the open rows are done |
| `mixer` | the state of the generator for `random`, 1 with `even` |
| `padding`, `rows`, `truncated` | counts of the lane's batches so far: padding tokens, rows, and samples cut |
| `sources` | list with an object for each dataset |

A row is a string of pieces with a space between them, each
`<dataset>.<shard>.<sample>.<start>.<length>`. Here and below, a shard is its place in the manifest and
a sample its place in the shard, both from 0. In `sources`:

| Field | Meaning |
| --- | --- |
| `bad` | list of `<shard>.<fault>` of the shards dropped, each shard once with its first fault, in the order they were met |
| `buffer` | string of samples in the buffer, `<shard>.<sample>` with a space between them |
| `ended` | whether the dataset has ended |
| `epoch` | the epoch, or the last one once the dataset has ended |
| `given` | samples drawn in this epoch |
| `generator` | the state of the buffer's generator |
| `long`, `short` | samples dropped, in all epochs |
| `opened` | shards of this epoch that the lane has opened, damaged ones included |
| `sample` | the place in the last opened shard of the next sample to read, -1 if none is left there or no shard was opened |
| `samples`, `tokens` | samples drawn, and their tokens with the end tokens, before cutting, in all epochs |
| `shards` | shards opened, in all epochs, damaged ones included |

A new lane has the first epoch's generator state, `sample` -1, and zeros and
empty lists. When a new epoch starts, `given` and `opened` become 0.

A reader checks a position in this order. `position form`: it is a JSON object with all
fields, of the right type, and strings of the right form with numbers of at most 12
digits. `position fingerprint`: it is of this configuration. `position rank`.
`position state`: `batch`, all counts, `epoch`, `given`, `opened` are not negative,
`turn` is a worker, there are as many lanes, credits and sources as needed, generator states
are from 1 to 2147483646, datasets, and the shards in `bad`, `buffer` and rows exist,
`sample` is at least -1 and is -1 if `opened` is 0, `opened` is at most the number of shards of the lane, the
buffer holds at most `buffer` samples, there is at most 1 open row (`split`) or `open_rows`, and
every row has pieces of length 1 or more with at most `sequence` tokens. An empty string is no row, so it is
`position form`. Other wrong positions are not specified.

A lane that goes on from a position reads the shards that its buffer and rows need
again, dataset by dataset the opened shard with samples left and then the buffer's, then those of the done rows
and of the open ones. If one is damaged now, the lane stops with the shard's fault, whatever `damaged` is, and
with `position state` if a sample or a piece is not there.

## 10. Frames

Client and server exchange frames over TCP. A frame has a header of 12 bytes and
a payload:

| Offset | Size | Field |
| --- | --- | --- |
| 0 | 2 | the bytes `DL` |
| 2 | 1 | version, 1 |
| 3 | 1 | type |
| 4 | 4 | length of the payload, at most 16777216 |
| 8 | 4 | checksum of the payload |

| Type | From | Name | Payload |
| --- | --- | --- | --- |
| 1 | client | `hello` | JSON |
| 2 | client | `next` | count (4 bytes), received (8 bytes) |
| 3 | client | `position` | batch (8 bytes) |
| 4 | client | `stats` | empty |
| 5 | client | `bye` | received (8 bytes) |
| 6 | client | `route` | rank (4 bytes) |
| 129 | server | `welcome` | JSON |
| 130 | server | `batch` | below |
| 131 | server | `end` | JSON |
| 132 | server | `position` | the position |
| 133 | server | `stats` | JSON |
| 134 | server | `bye` | JSON |
| 135 | server | `address` | `<host>:<port>` |
| 136 | server | `error` | JSON |

A `batch` frame's payload: its number (8 bytes), rows (4), sequence (4), worker (2), zero
(2), then the tokens of all rows (2 bytes each), then the segments of all rows (2 bytes each), then the mask
bits of all rows without gaps, 8 to a byte from the lowest bit, the last byte filled with zeros.

An `error` is `{"code":"flow","detail":"window","fatal":false}`. After a fatal
one the server sends nothing more, ends its half of the connection, and closes it once the client has or
after a second.

Faults of frames, all fatal, in this order: `frame magic`, `frame version`,
`frame length`, as soon as the header is there, and `frame checksum`.

## 11. The Service

The service has one address that everyone knows, the **front**, and one for each
rank on the same host with a port of its own.

**The front** answers `route` with the `address` of a rank, or with
`rank <rank>`, not fatal, if there is no such rank. It answers `bye` like a rank's
address does, without a check of the number, and any other type with `state type`,
fatal. A payload of the wrong length is `request length`, fatal. It serves one
client after the other too.

**A rank's address** serves one client at a time. Others wait until it leaves.
The server handles frames one at a time in the order they came, so a
client can send several at once, and answers come in the same order.

The first frame must be a `hello`, otherwise the fault is `state hello`. Its payload is an
object `{"client":<string>,"rank":<whole number>,"start":<start>}`. Other fields are
ignored. A payload that isn't such an object is `request hello`, and another rank `rank <rank>`.
`start` is one of

- `"begin"`: from batch 0,
- `"committed"`: from the rank's committed position,
- a position object, with the faults of section 9.

All these faults are fatal. The answer is `welcome`:
`{"batch":<first batch>,"end":<token>,"fingerprint":"...","padding":<token>,"rank":0,"ranks":2,"rows":<batch>,"sequence":...,"vocabulary":<n + 2>,"workers":...}`.

The rank keeps three numbers: `sent`, the number of the next batch to send;
`committed`, the number of batches that the client has said it is done with; and with it the **committed position**.
A `hello` with `begin` or a position sets both numbers and the position to
where it starts. The committed position stays when a client leaves, and is the start at
first.

- `next`: a count of batches to send, and how many the client has received
  and is done with, counted from batch 0. Faults, not fatal, after which nothing is sent:
  `flow received` if `received` is below `committed` or above `sent`,
  `flow window` if the count is 0 or if `sent + count - received` is above 64. Otherwise `committed`
  becomes `received`, and the batches follow, each in a `batch` frame. If the rank's
  batches end, an `end` frame `{"batches":<sent>}` takes the place of the
  rest, and if a lane has stopped, an `error` with its fault, not fatal.
- `position`: the position before a batch, from `committed` to `sent`. Any other
  is `flow batch`, not fatal.
- `stats`: the counts of section 12 for the rank before batch `sent`.
- `bye`: `received` as in `next`, with `flow received`, not fatal. `committed` becomes
  `received`, the answer is `{"received":<received>}`, and the server closes the connection.

A payload of the wrong length is `request length`, a second `hello` `state hello`, and any other
type `state type`, all fatal. A client that leaves without `bye`, in the middle of a frame or while
it is being written to, ends its session, and the server goes on with the next client. So does a
client that sends nothing for 60 seconds while the server waits for it, or
that does not take what is written for 30 seconds.

## 12. Statistics

A JSON object with sums over the lanes of a rank, as they are in its position:

`{"batches":...,"datasets":[...],"fill":"0.9834","padding":...,"rows":...,"truncated":...}`

`batches` is the number of batches so far. `fill` is the share of places that are not padding,
`(10000 * used + places // 2) // places` in units of 1/10000 with four decimals, and
`0.0000` without rows. Each dataset is
`{"damaged":[...],"epoch":...,"long":...,"name":"...","samples":...,"shards":...,"short":...,"tokens":...}`,
where `epoch` is the highest of a lane, and `damaged` has `<file> <fault>` for each shard
in `bad`, by lane and then in its order.

## 13. Scripts

A script has a command on each line. Empty lines and lines that start with `#`
are skipped. For every other line the program prints `> ` and the line, then
what the command prints. Words are separated by single spaces. A command that fails prints
`error: ` and the fault. A command with an unknown name, a wrong number of words or a number that isn't one
gives `usage <command>`. A number has 1 to 15 decimal digits and is at most 2^40. A `<rest>` is all that follows the space, possibly nothing, with
the escapes `\n`, `\t`, `\\`, `\xHH` for a byte, and `\z<count>;` for this many zero bytes, with 1 to 6 digits. Another escape is `usage`. Files that commands can't
read or write are `io <file>`.

### Files

| Command | What it does and prints |
| --- | --- |
| `write <file> <rest>` | writes the bytes; prints like `crc` |
| `crc <file>` | `<bytes> <checksum>` |
| `flip <file> <offset> <mask>` | XORs a byte with a mask from 0 to 255; prints like `crc`. An offset outside is `usage flip` |
| `cut <file> <size>` | keeps the first bytes, at most all; prints like `crc` |
| `remove <file>` | prints nothing |
| `vocab <file> <seed> <count>` | makes a vocabulary (section 14) with 256 to 65000 tokens; `<tokens> <checksum>` |
| `make <name> <layout> <style> <seed> <shards> <samples> [<vocab>]` | makes a dataset (section 14) |
| `shard <name> <layout> <samples> <source> [<vocab>]` | makes a dataset from a `jsonl` file with this many samples in each shard |

`<layout>` is `jsonl`, `tar` or `tok`. `make` and `shard` print
`<shards> <samples> <checksum of the manifest file>`. The vocabulary is needed for `tok` and
not allowed otherwise. The numbers of shards and samples in `make` are from 1 to 100,000 and
from 1 to 1,000,000, and the samples in `shard` are at least 1. A `name` is not empty and has only letters, digits,
`-` and `_`.

### Looking At Files

| Command | What it prints |
| --- | --- |
| `encode <vocab> <rest>` | the tokens with spaces between them, for a text in UTF-8, otherwise `usage encode` |
| `decode <vocab> <token>...` | the text as a JSON string, `""` without tokens |
| `entries <file>` | for each file in a tar file `<size> <checksum> <name>`, or `shard <file>: <fault>` as an error |
| `samples <kind> <file> <vocab>` | for each sample `<key> <prompt tokens> <tokens>`, or the same error |
| `manifest <file>` | `<name> <kind> <shards> <samples>`, then `<file> <bytes> <crc32> <samples>` for each shard |
| `verify <file> <vocab>` | for each shard `<file> ok` or `<file> <fault>`, then `<good> good, <bad> bad` |
| `config <file>` | loads a configuration for the commands below; prints `<fingerprint> <datasets> <lanes> <vocabulary>`, with the number of tokens with the two special ones. After a fault the one loaded before stays |
| `order <dataset> <epoch>` | for each lane `<lane>:` and its shards, each after a space |
| `show <rank> <first> <count>` | makes the batches of a rank from the start and prints those from `first`, up to `count` or the end |

`order` and `show` without a configuration are `usage`, and so are a dataset or rank that isn't there.
`show` prints for each batch its line, `batch <number> worker <worker> rows <rows> <checksum>`, where the
checksum is that of the payload of its frame, and for each row

```text
<tokens> | <segments> | <mask>
```

with spaces between tokens and between segments and none between mask bits. After the
last batch it prints `end <batches>`, and for a fault its error, if the count goes that far.

### Clients

| Command | What it does |
| --- | --- |
| `serve` | starts a service with the configuration on a free port of 127.0.0.1 |
| `stop` | closes all clients and stops it. The end of the script does the same |
| `route <rank>` | connects to the front, sends `route` and then `bye`, and prints both answers |
| `join <client> <rank> <start>` | connects to a rank's address and sends `hello` with the name; `<start>` is `begin`, `committed` or a file whose text is sent as it is, `io <file>` if it is not UTF-8. Prints the answer |
| `next <client> <count> <received>` | sends `next`, with a count below 2^32, and prints `count` answers but at least one, or up to an `end` or an `error` |
| `position <client> <batch> <file>` | asks for a position, writes the payload to the file, and prints its checksum as `position <checksum>` |
| `stats <client>` | prints the answer |
| `bye <client> <received>` | prints the answer. After a `bye` answer the client is gone |
| `leave <client>` | closes the connection without a word |
| `open <client> <rank>` | connects to a rank's address and sends nothing |
| `raw <client> <rest>` | sends bytes |
| `frame <client> <type> <rest>` | sends a good frame with these bytes as payload |
| `read <client>` | prints the next frame, or `closed` if the server has ended the connection |

While a service runs, `config` and `serve` are `usage`, and without one so are the commands
of this table but `serve`. So are a client that isn't there, an empty name, a second client with a
name, and a rank that isn't there in `join` and `open`. An answer is printed by its type: `batch` as the batch line of `show`,
`error` as `error: <code> <detail>` with ` (fatal)` after a fatal one, `position` as above, and others as
`<name> <payload>`, where the port of an `address` is printed as `<port>`. After a fatal error a client stays until `leave`. If a connection
ends where an answer is expected, the command prints `closed`.

## 14. The Benchmark

### Making text

```text
ONSETS b c d f g l m n p r s t v w st tr
VOWELS a e i o u ai é ou
CODAS  (empty) n r s l ng t m
MARKS  . ? ! ...
```

- A **syllable** takes `r = next` and is `ONSETS[r % 16]` with `VOWELS[r / 16 % 8]`, with whole division.
- A **new word** has `next % 3 + 1` syllables, then `CODAS[next % 8]`.
- The **lexicon** is 600 new words from a generator with seed 4242. Some are equal.
- A **word** takes `next % 600` twice and is the lexicon's word at the lower one.
- A **sentence** has `next % 8 + 3` words with spaces between them, the first letter of all in upper case, then
  `MARKS[next % 4]`.
- A **paragraph** has `next % 5 + 1` sentences with spaces between them.

**A vocabulary** `make(seed, count)` has the 256 single bytes, then, as long as there are fewer than `count` and
leaving out those already there: all 128 syllables, `ONSETS[i]` with `VOWELS[j]` for `i` and in it `j` in order, then for each word
of a lexicon made like the one above, but with the generator's seed `seed`, a space with the word, and the word.

**A dataset** `make(name, layout, style, seed, shards, samples)` has `shards * samples` samples, made one after the other by
a generator with the seed. The one with the number `i` has the id `<name>-<i>` with `i` in at least 6 digits, and by style:

- `prose`: a text of `next % 3 + 1` paragraphs with `\n` between them,
- `chat`: a sentence as the prompt and a paragraph as the text,
- `code`: a text of `next % 6 + 2` lines, each of `next % 3` times four spaces, a word,
  `(`, a word, `, "`, a word, `")` and `\n`.

Each sample becomes a line of JSON output with `id`, `prompt` if there is one, and `text`, and the lines are the
source of `shard` with `samples` in each shard.

**Shards** have the name `<name>-<i>.jsonl` or `.tar`, with `i` in at least 5 digits, and the manifest `<name>.json` is JSON output
and `\n`. The source must be a good `jsonl` shard, otherwise the fault is
`shard <source>: format`, and with no sample `shard <source>: samples`. With layout `jsonl`, lines are copied as they are, each with `\n`. With `tar`, a
sample gives a file `<key>.txt` with its text and, if its line has a `prompt`, a file
`<key>.json` after it, JSON output with `prompt`. With `tok` it gives a file `<key>.tok`. In the key, each byte
that is not a letter, digit, `-` or `_` becomes `_`. Both layouts have kind `tar`.

**A tar file** is written like this. A name with more than 100 bytes gets an entry of type `L`
before its file, with the name `././@LongLink` and the full name and a zero byte as data. The file's header then has the first 100
bytes. In all headers the mode is `0000644`, user and group `0000000`, each with a zero byte, the size 11 octal digits and a zero
byte, the time `00000000000` and a zero byte, the sum 6 octal digits, a zero byte and a space, the type `0` or
`L`, then `ustar`, a zero byte and `00`. All else is zero. Two zero blocks end the archive.

### The run

`data_loader_service <batches> <dir>` makes these files in `<dir>`, with `N` the number of batches and `s = 10 + N / 2`:

1. `vocab.txt` with seed 4242 and 1200 tokens.
2. `books`, `jsonl`, `prose`, seed 11, 12 shards of `s` samples.
3. `chat`, `jsonl`, `chat`, seed 12, 8 shards of `2 * s` samples.
4. `code`, `tok`, `code`, seed 13, 8 shards of `s` samples.
5. `wiki`, `tar`, `prose`, seed 14, 6 shards of `s` samples.
6. In `code-00003.tar`, the byte at offset 600 is XORed with 16.
7. `packed.json`: the JSON output of
   `{"batch":8,"buffer":128,"damaged":"skip","datasets":[books, chat, code, wiki],"open_rows":4,"packing":"fit","ranks":2,"seed":2024,"sequence":256,"vocab":"vocab.txt","workers":2}`,
   where the datasets are `{"manifest":"books.json","weight":4}`,
   `{"epochs":2,"manifest":"chat.json","weight":3}`, `{"manifest":"code.json","max_tokens":200,"weight":2}` and
   `{"manifest":"wiki.json","min_tokens":20,"weight":1}`.
8. `split.json`: the same with `mixing` `even`, `packing` `split`, `batch` 4, `sequence` 512 and `seed` 2025, and
   without `open_rows`.

`files` is the hash of the bytes of the vocabulary, the four manifests and the two configurations, in this order.

Then it serves `packed.json`, and after that `split.json`, each with one client for each rank, at the same time. `split.json` has
`(N + 3) / 4` batches for each rank instead of `N`. With `M` batches to take, a client:

1. asks the front for its address, joins with `begin`, and takes batches `0` to `M / 2`,
2. asks for the position before batch `M / 2` before it is done with that batch, and keeps it,
3. closes the connection without a word, joins again with `committed`, and goes on up to batch `M - 1`. The server may
   send some batches again. They must be equal,
4. asks for the statistics and says `bye`,
5. joins once more with the position it kept, takes `M / 8 + 1` batches again, but no more than there are, which must be equal
   to those it had, and says `bye`.

It keeps 4 batches on their way in each of the steps 1, 3 and 5: a `next` for up to 4 first, then after each batch a `next` for one
that says it is done with it, as long as this step needs more than it has asked for. The datasets have no end, so there is no `end`.

`checksum` is the hash of all payloads of `batch` frames, each once, in order of configuration, rank and batch, where the position and
then the statistics of a rank follow after its last batch. The result line:

```text
data_loader_service batches=<b> rows=<r> samples=<s> tokens=<t> padding=<p> fill=<f> files=<hash> checksum=<hash>
```

`batches` counts all batches of all ranks and both configurations once, and `rows`, `samples`, `tokens` and `padding` are
sums over the statistics of the ranks. `fill` is as in section 12, for these sums, with the rows of each configuration at its own
length.

Standard error gets `latency_us p50=<n> p99=<n> max=<n>`, for the time from when a client starts to wait for a batch until it
has it, in microseconds, over all batches received in steps 1 and 3, where with `k` sorted times the numbers are those at the places
`k * 50 / 100` and `k * 99 / 100` and the last, and `work_s <seconds>`, the time of both services and their clients
without the making of files.
