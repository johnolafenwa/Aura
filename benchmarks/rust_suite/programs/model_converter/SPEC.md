# Model Converter Specification

A command-line tool for model files. It reads and writes safetensors and GGUF,
converts tensors between types, renames and reshapes them with rules, maps
config and tokenizer files of Hugging Face to GGUF keys, and checks and
compares models. This file is the only source for each version. Two versions
that follow it print the same bytes and write the same files.

The files work with the Python packages safetensors 0.8.0 and gguf 0.19.0. All
integers in files are little-endian. All code here is written for the suite.
It copies no other project.

## 1. Command Line

```text
model_converter <layers> <width> <dir>    the benchmark of section 14, then its result line
model_converter script <file> <dir>       run a script (section 11)
```

`<dir>` exists. All file names in commands, rules and messages are relative to
it, are used as written, and may hold `/`. The path of the script itself is not
relative to `<dir>`.

The exit status of `script` is 0 whatever its commands report. If the script
cannot be read as UTF-8, print `error: io: <file>` and exit with 1. For a wrong
size (section 13) or wrong usage, print a line that starts with `error: ` and
exit with 1.

## 2. Types

| Name | Bytes | safetensors `dtype` | GGUF type | `general.file_type` |
| --- | --- | --- | --- | --- |
| `f32` | 4 | `F32` | 0 | 0 |
| `f16` | 2 | `F16` | 1 | 1 |
| `bf16` | 2 | `BF16` | 30 | 32 |
| `i8` | 1 | `I8` | 24 | none |
| `q8_0` | 34 for 32 numbers | none | 8 | 7 |
| `q4_0` | 18 for 32 numbers | none | 2 | 2 |

The last two are block types. A block holds 32 neighbours of the last axis, so
the last dimension of the shape must be a multiple of 32, and a scalar does not
fit. Any other type is not supported.

A shape is a list of sizes with the slowest axis first. It may be empty (a
scalar with one number) and sizes may be 0. Numbers are stored with the last
axis fastest. No size, and not the product of the sizes other than 0, may be above
10^12. In text a shape is its sizes
joined by `x`, and `scalar` when it is empty.

## 3. Numbers

Every conversion goes through float32. A tensor whose type stays the same and
whose numbers are not rearranged is copied byte by byte instead.

### To float32

- `f32`: as it is.
- `f16`: exact. A NaN keeps its sign, and its fraction moves up by 13 bits.
- `bf16`: the 16 bits followed by 16 zero bits.
- `i8`: exact, and 0 is positive.
- `q8_0`: a block is a scale `s` (`f16`) and 32 signed bytes. A number is its
  byte times `s`.
- `q4_0`: a block is a scale `s` (`f16`) and 16 bytes. The low halves of the
  bytes are the codes of numbers 0 to 15, and the high halves those of 16 to 31.
  A number is `code - 8` times `s`.

These products are exact in float32. A zero has the sign that the product has:
negative for a negative factor with a zero of positive sign, and for a positive
or zero code with a negative zero scale.

### From float32

- `f16`: the nearest, ties to even, with subnormal numbers. From 65520 on it is
  infinity. A NaN is `sign | 0x7C00 | (fraction >> 13)`, where a shifted fraction
  of 0 becomes 1.
- `bf16`: the nearest, ties to even, over the bits: add 1 to the upper 16 bits
  if the lower 16 are above 0x8000, or are 0x8000 and the upper value is odd. A
  NaN is `(bits >> 16) | 0x40`. Subnormal numbers are kept.
- `i8`: the nearest integer, ties to even, then limited to -128 to 127. A NaN
  gives 0. Infinities give the limits.
- Blocks, with float32 arithmetic in every step:
  - `q8_0`: `d` is the largest absolute value divided by 127. The inverse is
    `1 / d`. A code is `x * inverse` rounded to the nearest integer, ties away
    from zero.
  - `q4_0`: `d` is the first number that is furthest from zero, divided by -8.
    The inverse is `1 / d`. A code is `x * inverse + 8.5` without its fraction,
    and at most 15.
  - When the absolute value of `d` is at most 2^-128, the inverse is 0.
  - The stored scale is `d` as `f16`. A zero keeps the sign of the division, so
    a `q4_0` block of positive zeros has a negative zero as its scale.

A block with an infinity or a NaN is an error, and so is a scale that becomes
infinite as `f16`: see `range` in section 10.

A number is *clipped* when it is finite and becomes infinite as `f16` or `bf16`.
For `i8` every number that is not at least -128.5 and below 127.5 is clipped,
which includes infinities and NaN.

A block type's scale that is infinite or a NaN makes a file damaged. `list`,
`keys`, `plan` and `seal` do not look at scales. `check` looks at every tensor
in order. `stats`, `diff` and `convert` look at all scales of a tensor just
before they read its numbers. The error is `corrupt: <file>: bad scale in
<tensor>`.

## 4. Safetensors

A file is an 8-byte length, a JSON header of that many bytes, and the data. The
header is an object with an entry for each tensor:

```json
{"__metadata__":{"format":"pt"},"a.weight":{"dtype":"F32","shape":[2,2],"data_offsets":[0,16]}}
```

Offsets count from the end of the header.

### Reading

Checks go in this order, and each failure is an error `corrupt: <file>: ...`
unless another code is given:

1. Fewer than 8 bytes: `ends too early`. A length above 100000000: `header is
   too large`. The header passes the end of the file: `ends too early`.
2. The header is not UTF-8: `text is not utf-8`. It does not start with `{`, or
   is not JSON (section 9): `bad header`. Spaces may follow the object.
3. The members in their order. `__metadata__` must be an object whose values
   are all texts, or `bad metadata`. For any other name:
   - `dtype`, `shape` or `data_offsets` is missing, `dtype` is not a text, one of
     the others is not a list of 64-bit integers, or there are not two offsets:
     `bad entry <name>`. Other members are ignored.
   - A `dtype` that section 2 does not have: `unsupported: <file>: type <dtype>
     of <name>`.
   - A negative size, or too many numbers: `bad shape of <name>`.
   - A negative first offset, or offsets whose distance is not the size of the
     tensor: `bad offset of <name>`. A first offset above the size of the file:
     `ends too early`.
4. The tensors are sorted by their first offset and then by their size, both
   ascending, and otherwise keep their order. Each must start where the one
   before ends, and the first at 0, or `bad offset of <name>`. The data ends past
   the file: `ends too early`. It ends before: `has bytes after the data`.

The order of the tensors in the model is the sorted one. The metadata are `str`
values (section 5), sorted by the bytes of their names.

### Writing

The header is JSON without spaces: `__metadata__` first if there is any, with
its members sorted by the bytes of their names, then the tensors, each with
`dtype`, `shape` and `data_offsets` in this order. Tensors, in the header and in
the data, are sorted by type (`f32`, `bf16`, `f16`, `i8`) and then by the bytes of
their names. Texts are written as section 9 says. Spaces are added until the
header's length is a multiple of 8, and the length counts them. The data has no
gaps.

### Several files

A model in several files has an index, `<stem>.safetensors.index.json`, next to
its files. A command that is given the name of the index opens all of them.

- The index is JSON with an object `weight_map` that gives the name of a file
  for each tensor. If it is not, or a value is not a text or holds a `/`, the
  error is `corrupt: <index>: bad index`. If the file is not UTF-8 it is `io`.
- The files are opened and checked in the order of the bytes of their names. The
  metadata are those of the first. After each file, every tensor of it must be
  listed with that file, or `corrupt: <index>: tensor <name> is not listed in
  <file>`, where `<file>` is as in the index.
- At the end, a listed tensor that no file has is `corrupt: <index>: no tensor
  <name>`, for the first one in the order of the index.

In messages about one of the files, its name has the folder of the index in
front.

The tensors of a model follow the order of its files. When a model is written in
several files, the index is:

```json
{
  "metadata": {
    "total_size": 1292
  },
  "weight_map": {
    "a": "m-00001-of-00002.safetensors",
    "b": "m-00002-of-00002.safetensors"
  }
}
```

It has two spaces for each level, tensors by the bytes of their names, and `\n`
after the last brace. `total_size` is the sum of the sizes of the tensors.

## 5. GGUF

Version 3. A file is, in this order:

- `GGUF`, the version as a 32-bit number, the number of tensors and the number of
  keys as 64-bit numbers;
- each key: a text, the 32-bit number of its type, and its value;
- each tensor: its name as a text, the number of dimensions (32-bit), the
  sizes with the *fastest* axis first (64-bit each), the type (32-bit) and the
  offset of its data (64-bit);
- zeros up to a multiple of the alignment;
- the data of the tensors in the order of the table, each followed by zeros up to
  a multiple of the alignment. Offsets count from the start of the data.

A text is its length in bytes (64-bit) and its UTF-8 bytes. The alignment is the
`u32` key `general.alignment`, or 32.

| Number | Type | Number | Type | Number | Type |
| --- | --- | --- | --- | --- | --- |
| 0 | `u8` | 4 | `u32` | 8 | `str` |
| 1 | `i8` | 5 | `i32` | 10 | `u64` |
| 2 | `u16` | 6 | `f32` | 11 | `i64` |
| 3 | `i16` | 7 | `bool`, one byte 0 or 1 | 12 | `f64` |

Type 9 is an array: the 32-bit number of the type of its items, their number
(64-bit), and the items. An array cannot hold arrays.

### Reading

Checks follow the order of the file. A read past the end is `corrupt: <file>:
ends too early`. So is a length or a count (of tensors, keys, items or bytes)
that is larger than the number of bytes left after it. The other errors are
`corrupt: <file>: ...` too, but for those that say `unsupported`:

- `bad magic`, then `unsupported: <file>: version <n>` for a version other than 3.
- For a key: `text is not utf-8` for its name; `repeated key <key>`, as soon as
  its name was read; `unsupported: <file>: nested array in <key>`; `bad type <n>
  of <key>`; `bad bool in <key>`; `text is not utf-8` for a value.
- `bad alignment`, after all keys: it is not a single `u32`, not a power of two,
  or above 65536.
- For a tensor: `text is not utf-8`; more than 4 dimensions: `bad shape of
  <name>`; a size above 10^12: `bad shape of <name>`; `unsupported: <file>: type
  <n> of <name>`; too many numbers, or a shape that does not fit a block type:
  `bad shape of <name>`; an offset above the size of the file: `ends too early`;
  `repeated tensor <name>`.
- After the table, for each tensor: its offset must be that of the padded end of
  the one before, and 0 for the first, or `bad offset of <name>`; its data ends
  past the file: `ends too early`. The zeros after the last tensor may be
  missing, wholly or in part. Bytes after them: `has bytes after the data`.

The value of padding bytes is not checked. The order of keys and tensors is kept.

### Several files

The files are `<stem>-00001-of-00003.gguf` and so on. A command names the first.
Each has the keys `split.no` (from 0), `split.count` and `split.tensors.count` (of all
files). A key is read as a number if it is a single integer that is not negative,
of any integer type.

If the first file has no `split.count` that can be read so, or it is 1, the model is that file alone.
Otherwise `split.count` must be at least 1, `split.no` 0, and the file's name must
end with `-00001-of-<count>.gguf`, or `corrupt: <file>: bad split`. The other files
are opened in order. In each, `split.no` and `split.count` must be right, or
`corrupt: <that file>: bad split`. A tensor name that an earlier file has is
`corrupt: <that file>: repeated tensor <name>`. At the end `split.tensors.count` of
the first file must be the number of tensors, or `corrupt: <first file>: bad
split`. The keys of the model are those of the first file.

## 6. Opening and Dividing Models

The end of a name says the format: `.safetensors.index.json`, `.safetensors` or
`.gguf`. Otherwise the error is `unsupported: <name>: unknown format`. For the
name of a file to write, only the last two count. A file that cannot be opened,
read or written is `io: <name>`.

With `shard <n>` tensors are divided over files in their order in the new model.
A file ends before the tensor whose size would bring the sum of the tensors'
sizes (without padding) above `n`. So a larger tensor has its own file. If that
makes one file, it has the plain name. Otherwise the files are
`<stem>-<number>-of-<count>.<format>`, where the stem is the name without its
ending, and numbers start at 1 and have five digits or more. Safetensors files
all have the same metadata, and an index is written after them. In GGUF, only the
first file has the keys of the model, and every file then has `split.no` (`u16`),
`split.count` (`u16`) and `split.tensors.count` (`i32`), in this order. All GGUF files
are laid out with the chosen alignment, also those without the key. More than
65535 files are `plan: <target>: has too many files`.

## 7. Rules

A rule file is UTF-8, or the error is `io`. It has one rule on a line. `#` starts a
comment outside quotes, and empty lines are skipped. The rules work one after the
other on the list of tensors, so a rule sees the names and shapes that the rules
before it made.

### Tokens

Tokens are separated by nothing, spaces, tabs or carriage returns:

- a word: a letter or `_`, then letters, digits and `_`;
- a text: from `"` to the next `"`, with the escapes `\"`, `\\`, `\n` and `\t`;
- a number: an optional `-`, digits, an optional point with one or more digits,
  and an optional `e` with an optional sign and digits;
- a comma.

Anything else is wrong. Commands of scripts have the same tokens.

### Grammar

`P` is a text with a pattern, `T` a text with a template, `n` an integer of one
or more digits that fits 64 bits, `[...]` may be left out, and `...` repeats.

```text
[maybe] rename P to T
[maybe] drop P
[maybe] keep P[, P]...
[maybe] transpose P [order n[, n]...]
[maybe] slice P axis n from A to A
[maybe] split P axis n into T [size A][, T [size A]]...
[maybe] join P, T[, T]... axis n into T
[maybe] stack P by name into T
[maybe] unstack P into T
[maybe] rotary P heads A [undo]
[maybe] type P kind
[maybe] set "key" valuetype value
[maybe] unset "key"
```

`A` is `n` or `config "key"`. An axis is 0 to 7. An `order` holds each number from
0 to its length minus 1 once. In `split` all parts have a `size` or none has.
`kind` is a name of section 2. A line that breaks the grammar is `syntax: <rule
file> line <n>`, with lines counted from 1. The whole file is read before a rule
is applied, so a wrong line wins over the errors below.

`valuetype` is a type of section 5 but `f64`. The value is a text for `str`,
`true` or `false` for `bool`, a number for `f32`, and an integer in the range of the
type, written without point or exponent, for the others. Integers above
9223372036854775807 are refused for `u64` too. An `f32` is the nearest float64 and
then the nearest float32. Too large for a float64 is wrong, and too large for a
float32 is an infinity. A result of zero is stored as a positive zero.

### Patterns and templates

A pattern matches a whole name:

- `*` matches any characters, or none; `?` matches one character;
- `{name}` matches one or more characters that are not a point, and `{name:d}` one
  or more digits. The same name again must match the same text again;
- a backslash makes the next character an ordinary one. In a rule file it is
  written twice;
- all other characters match themselves.

A lone brace and a backslash at the end break the grammar. A name in braces is a
letter or `_`, then letters, digits and `_`. Each part takes
as few characters as it can, from the left, so that the rest still matches.

A template is text with `{name}`, `{name+n}` and `{name-n}`, where `n` has 1 to 9
digits. `{name}` stands for the text that the pattern's part matched. With a number
other than 0, the text must be 1 to 9 digits, and the sum must not be negative.
The sum has no leading zeros. A backslash works as in patterns. Names that the
pattern does not have break the grammar, and so do a lone brace, an empty name,
and a backslash at the end.

### What the rules do

Each rule goes through the tensors in their order. A tensor that the pattern does
not match stays.

- `rename` gives a new name.
- `drop` removes the tensors, and `keep` removes all others.
- `transpose` puts the axes in another order: axis `i` of the result is axis
  `order[i]`. Without an order all axes are turned around.
- `slice` keeps the positions from the first number up to the second, which is not
  included, of an axis.
- `split` cuts a tensor along an axis into parts, which take its place in order.
  Without sizes the parts are equal. The parts must cover the tensor.
- `join` puts tensors one after the other along an axis. For each tensor that `P`
  matches, in order, the templates name the others of its group. A tensor belongs
  to one group: once it is in a group, `P` skips it, and naming it again is an
  error. All shapes are equal but for the axis. The result has the place of the
  first one, and the others leave.
- `stack` puts tensors on a new first axis. All that give the same name with `T`
  are a group. In a group they are sorted by the number that `name` matched. The
  numbers must be 0, 1, 2 and so on, each of 1 to 9 digits. All shapes are equal.
  The result has the place of the group's first tensor in the list. `P` must
  have the part `name` and `T` cannot use it, or the grammar is broken.
- `unstack` makes a tensor for each position of the first axis, without that
  axis. `T` can use `index`, the position. A `P` with a part of that name breaks
  the grammar.
- `rotary` reorders the first axis, of size `r`, as llama.cpp needs it for query
  and key weights. With `h` heads and `q = r / (2 h)`, row `2 h' q + 2 j + s` of the
  result is row `2 h' q + s q + j` of the source, for each head `h'`, `j` below `q`
  and `s` 0 or 1. `undo` is the way back: row `2 h' q + s q + j` of the result is
  row `2 h' q + 2 j + s` of the source.
- `type` asks for a type (section 10).
- `set` and `unset` change the metadata (section 10). They match no tensors.

A tensor that any of `transpose`, `slice`, `split`, `join`, `stack`, `unstack` or
`rotary` touched counts as `f32` if it had a block type. A joined or stacked tensor
has the type of its parts if, after that change, it is the same for all, and
otherwise `f32`. It keeps the asked type of its first part, first in the group.

### Errors

An error is `rule: <rule file> line <n>: <reason>`, and the first one stops. For
each tensor the checks go in the order of this table.

| Rule | Reasons |
| --- | --- |
| `slice` | the numbers `A` (first the start, see below); `no axis <n> in <tensor>`; `bad range for <tensor>` if the start is above the end or the end above the size |
| `transpose` | `bad order for <tensor>` if the order has another length than the shape |
| `split` | `no axis <n> in <tensor>`; then for each part its `A`, `<tensor> cannot be split` if it passes the end, and `bad name for <tensor>`; at the end `<tensor> cannot be split` if something is left |
| `join` | `bad name for <tensor>` for the others and then the target; for each of the others in order `no tensor <name>` if it does not exist or is in a group already; `no axis <n> in <tensor>`; `<other> does not fit <tensor>` |
| `stack` | for all tensors `bad name for <tensor>`; then for each group and tensor in order `bad numbers for <target>`, `<tensor> does not fit <first>`, where first is the one with the lowest number |
| `unstack` | `no axis 0 in <tensor>`; `bad name for <tensor>` |
| `rotary` | its `A`; `no axis 0 in <tensor>`; `<tensor> cannot be rotated` if `h` is below 1 or above 1000000, or the size is not a multiple of `2 h` |
| `rename` | `bad name for <tensor>` |

`bad name` means that a template with a number cannot be filled. A part of an equal
split has the size divided by the number of parts, rounded down. In `stack`, a text
that is not 1 to 9 digits counts as the number -1, and equal numbers keep the order
of the list.

After the tensors: `matches nothing`, unless the rule starts with `maybe`; then
`repeated tensor <name>` for the first tensor whose name an earlier one has.

`config "key"` reads the config of the command. A key that is missing, `null` or
not an integer from 0 to 9223372036854775807 is `config: <key>`. Without a config
all keys are missing. It is read only when a tensor needs it.

## 8. Config and Tokenizer

### Config

A config is a JSON object, or the error is `corrupt: <file>: bad json`. A member
that is `null` counts as missing. An integer is a number without point and exponent
that is not negative and fits 64 bits. A real is any number that a float64 can
hold. A wrong type, and a missing key that is needed, are `config: <key>`.

`model_type` is a text, or `config: model_type`. `llama`, `mistral` and `mixtral` have
the architecture `llama`, `qwen2` and `gpt2` their own. Any other is `unsupported:
model type <text>`. The option `arch` then replaces the architecture, but not the
choice of the table below.

The keys start with `general.architecture` (`str`), `general.type` (`str`, `model`) and
`general.name` (`str`), which is the option `name` or the text `_name_or_path`, and is left
out if neither is there or the text is empty. `_name_or_path` must be a text even when the
option replaces it. Then the keys below follow, with the
architecture and a point in front. Integers are `u32` and a larger one is `config:
<GGUF key without the architecture>`. Reals are `f32`, as in section 7.

| Llama and qwen2 | From | |
| --- | --- | --- |
| `block_count` | `num_hidden_layers` | needed |
| `context_length` | `max_position_embeddings` | needed |
| `embedding_length` | `hidden_size` | needed |
| `feed_forward_length` | `intermediate_size` | needed |
| `attention.head_count` | `num_attention_heads` | needed |
| `attention.head_count_kv` | `num_key_value_heads` | or `num_attention_heads` |
| `rope.freq_base` | `rope_theta` | real, may be missing |
| `attention.layer_norm_rms_epsilon` | `rms_norm_eps` | real, needed |
| `expert_count` | `num_local_experts` | may be missing |
| `expert_used_count` | `num_experts_per_tok` | may be missing |
| `vocab_size` | `vocab_size` | needed |
| `rope.dimension_count` | `head_dim` | llama only; or `hidden_size` divided by `num_attention_heads`, rounded down, where 0 heads are `config: num_attention_heads` |
| `rope.scaling.type` (`str`) | `rope_scaling` | only if there |
| `rope.scaling.factor` | `rope_scaling` | real, only if there |

`rope_scaling` must have a text `rope_type`, or `type` if it has no `rope_type`, not even `null`, and a real `factor`, or the
error is `config: rope_scaling`. A type other than `linear` is `unsupported: rope scaling
<text>`.

| gpt2 | From | |
| --- | --- | --- |
| `block_count` | `n_layer` | needed |
| `context_length` | `n_positions` | needed |
| `embedding_length` | `n_embd` | needed |
| `feed_forward_length` | `n_inner` | or 4 times `n_embd` |
| `attention.head_count` | `n_head` | needed |
| `attention.layer_norm_epsilon` | `layer_norm_epsilon` | real, needed |

Keys are made and checked in the order of the tables, so the first problem in that
order is the error.

### Tokenizer

A tokenizer is a `tokenizer.json` of a byte-pair tokenizer. The errors are
`corrupt: <file>: <reason>`, in this order:

1. `bad json`: it is not JSON.
2. `bad model`: there is no `model` with a text `type`. If the type is not `BPE`:
   `unsupported: <file>: tokenizer <type>`.
3. `bad vocab`: `model.vocab` is not an object of integers from 0 to 10000000, each
   used once.
4. `bad added tokens`: `added_tokens`, if there, even as `null`, is not a list of members with an
   integer `id` from 0 to 10000000 and a text `content`. An added token replaces the
   vocabulary's token with its number.
5. `bad merges`: `model.merges` is not a list whose items are texts or lists of two
   texts. A list becomes its two texts with a space between, and spaces inside them
   become `Ġ`.
6. The file `tokenizer_config.json` in the same folder, if it exists, must be a JSON
   object, or `corrupt: <that file>: bad json`. These are the settings.
7. `bad vocab`: two numbers have the same text.

The tokens are those from 0 to the largest number. A number without a token has the
text `[PAD<number>]`. If the config has `vocab_size`, tokens with such texts are added
up to that size. If it is above 10000000 or less than the number of tokens, or if
there are no tokens, the error is `config: vocab_size`.

The keys, in this order:

- `tokenizer.ggml.model`: `str` `gpt2`.
- `tokenizer.ggml.pre`: `str`, the option `pre` or `default`.
- `tokenizer.ggml.tokens`: an array of `str`.
- `tokenizer.ggml.token_type`: an array of `i32`: 1 for a token of the vocabulary, 3 for an
  added token whose `special` is `true`, 4 for another added token, 5 for a `[PAD]` text.
- `tokenizer.ggml.merges`: an array of `str`, left out if there are none.
- `tokenizer.ggml.bos_token_id`, `eos_token_id`, `unknown_token_id`, `padding_token_id`
  (`u32`), from the words `bos`, `eos`, `unk` and `pad`. The setting `<word>_token` is a text, or
  an object with a text `content`. If a token has this text, its number is the value.
  Fillers do not count. Otherwise the member `<word>_token_id` of the *config* gives it: an
  integer from 0 to 4294967295, or a list whose first item is one, or `config: <key>`. If
  that is missing or `null`, the key is left out.
- `tokenizer.ggml.add_bos_token`, `add_eos_token` (`bool`): the settings `add_bos_token` and
  `add_eos_token`, if they are `true` or `false`.
- `tokenizer.chat_template` (`str`): the setting `chat_template` if it is a text that is not
  empty.

The config here is that of the option `config`. Without that option all its members are
missing.

## 9. JSON

A JSON text is read strictly: RFC 8259, one value with space around it, no other
bytes. An object with the same name twice, a lone surrogate escape, and more than 100
levels of objects and arrays are errors too.

When a text is written as JSON, `"` and `\` get a backslash, bytes 8, 9, 10, 12 and 13
are `\b`, `\t`, `\n`, `\f` and `\r`, other bytes below 32 are `\u00` and two small hex
digits, and all other characters are written as they are in UTF-8.

## 10. Plans and Conversions

A conversion is planned in full before a file is written. The steps, each with its
errors:

1. The format of the target, from its name.
2. An option that needs GGUF when the target is safetensors: `plan: <target>: <word>
   needs gguf`, for the first of `tokenizer`, `pre`, `arch`, `name`, `align` that is there.
3. The input is opened (sections 4 to 6).
4. The config is read, if there is one.
5. The rules are read and applied, if there are some.
6. Every tensor in order gets its type:
   - Its name in safetensors cannot be `__metadata__`: `plan: <name>: name is reserved`. In
     GGUF a name has at most 63 bytes, or `plan: <name>: name is too long`, and at most 4
     dimensions, or `plan: <name>: has too many dimensions`.
   - The type is that of the last `type` rule that matched it. Otherwise, with the option
     `type`: that type for two or more dimensions, and `f32` for fewer. If that is a block
     type and the shape does not fit, `f16` is used and the tensor is counted as a
     *fallback*. Otherwise it keeps its type, but in safetensors a block type becomes `f32`.
   - A block type for safetensors: `plan: <name>: safetensors cannot hold <type>`. A shape that
     does not fit: `plan: <name>: shape <shape> does not fit <type>`. Too many numbers: `plan:
     <name>: has too many numbers`.
7. The metadata are made (below).
8. The tensors are divided over files (section 6).

### Metadata of a safetensors file

The metadata of the input if it is safetensors, and nothing if it is GGUF. If there is no
`format`, it is added with the value `pt`. Then `set` and `unset`. First, all `set` rules
must be of type `str`, or `plan: <key>: safetensors holds only text`. The reserved keys of
step 6 below are refused here too.

### Metadata of a GGUF file

1. One of:
   - with the option `config`, the keys of section 8;
   - from a GGUF input, its keys in order without `general.alignment`, `general.file_type`,
     `general.quantization_version`, `split.no`, `split.count` and `split.tensors.count`. The options
     `arch` and `name` then set `general.architecture` and `general.name`;
   - otherwise `general.architecture`, which is the option `arch` or `custom`, `general.type`,
     which is `model`, and `general.name` with the option `name` if that is not empty.
2. With the option `tokenizer`, its keys are set.
3. `general.file_type` (`u32`) of section 2, for the type that most numbers have. Of two types
   with the same number, the one that is first in the table counts. It is left out for `i8`
   and when there are no numbers.
4. `general.quantization_version` (`u32`, 2) if a tensor has a block type.
5. `general.alignment` (`u32`) if the option `align` was given.
6. The rules `set` and `unset`. For `general.alignment` and keys that start with `split.` the
   error is `plan: <key>: key is reserved`.

To set a key is to replace its value in its place, or to add it at the end if it is not
there. To unset a key that is not there does nothing. The rules go in order, and the first
wrong one is the error.

### The report

`plan` prints, for each file in order, `file <name> <bytes>` and a line for each of its
tensors in the order of the new model, which for safetensors is not that of the file:

```text
file m.gguf 1234
  blk.0.attn_q.weight f16 32x32 <- rotary(model.layers.0.self_attn.q_proj.weight, 4)
tensors=1 files=1 bytes=1234 fallback=0
```

`bytes` in the last line is the sum of the files, without the index. The text after `<-` is the
origin. It is at first the name in the input. `rename` and `type` keep it. For an origin `o`
the rules make:

| Rule | Origin |
| --- | --- |
| `transpose` | `transpose(o)` |
| `slice`, and each part of `split` | `slice(o, axis, start:end)` |
| `join` | `join(axis, o1, o2, ...)` |
| `stack` | `stack(o1, o2, ...)` |
| `unstack` | `pick(o, position)` |
| `rotary` | `rotary(o, heads)`, or `unrotary(o, heads)` with `undo` |

### Writing

Files are written one after the other with `.part` after their names, tensor by tensor in the
order of the file. When all are complete they are renamed, and the index is written. If
something fails, all `.part` files are removed and no file with a target's name was
touched. The memory in use does not grow with the size of the files: numbers are converted
in pieces, and inputs are not read whole.

For each tensor, the scales of its sources are checked first, in the order of the parts, also
when it is copied. Errors of numbers are `range: <tensor>: has a number that is not finite`
and `range: <tensor>: is too large for a float16 scale`, for the new name. The first block in
order that is wrong gives the error, and in a block the first reason counts first.

`convert` prints

```text
tensors=<n> files=<n> bytes=<sum of the files> clipped=<numbers, section 3> fallback=<tensors>
```

## 11. Scripts

A script has one command on a line. Lines are split at `\n`, and spaces, tabs and carriage
returns at both ends are removed. Empty lines and lines that start with `#` are skipped. For any other
line print `> ` and the trimmed line, then the output of the command. A command that fails
prints one line, `error: <code>: <detail>`, and nothing else. The next commands still run.

```text
list "file" [like P[, P]...]
keys "file"
stats "file" [like P[, P]...] [against "file"]
diff "file" "file" [within x]
check "file"
seal "file"
plan "file" to "file" [option]...
convert "file" to "file" [option]...
make "file" layers n width n seed n [type kind] [shard n]
```

Tokens, `P` and `n` are those of section 7. `x` is a number without a `-`. The options go in any
order, each at most once:

| Option | Meaning |
| --- | --- |
| `rules "file"` | the rule file |
| `config "file"` | the config |
| `tokenizer "file"` | the tokenizer |
| `pre "text"` | the kind of splitting before the byte pairs |
| `arch "text"` | the architecture |
| `name "text"` | the name of the model |
| `type kind` | the type for tensors with two or more dimensions |
| `shard n` | the largest sum of tensor sizes in a file, at least 1 |
| `align n` | the alignment, a power of two up to 65536 |

A line that breaks the grammar, also in a pattern, is `syntax: line <n>`, with the lines of the
script counted from 1, before a file is opened.

| Code | Meaning |
| --- | --- |
| `syntax` | a line of a script or a rule file breaks the grammar |
| `io` | a file cannot be opened, read or written, or a text file is not UTF-8 |
| `corrupt` | a file breaks the rules of its format |
| `unsupported` | a file is right but holds something this tool cannot use |
| `rule` | a rule does not suit the tensors |
| `plan` | the new model cannot be made as asked |
| `range` | a number does not fit a block type |
| `config` | a key of a config is missing or wrong |
| `checksum` | a file differs from its recorded checksum |

## 12. Commands That Read

### list

```text
format=<safetensors or gguf> files=<n> tensors=<n> elements=<n> bytes=<n>
<name> <type> <shape> <bytes>
```

The first line counts the listed tensors, and `bytes` is the sum of their sizes. `files` is the
number of files of the model. Then there is a line for each tensor, in the order of the model.
With `like` only tensors that match one of the patterns are listed.

### keys

`keys=<n>`, then a line for each key in the order of the model: `<key> <type> <value>`. An array is
`<type>[<count>] <values>`, with its first four values, `, ` between them, and `, ...` at the end if
there are more. An empty one is `<type>[0]`. Integers are in decimal, `bool` is `true` or `false`,
`f32` and `f64` have six digits after the point and an exponent with a sign and at least two
digits, such as `1.000000e-05`, or are `inf`, `-inf` and `nan`. A `str` is written as JSON
(section 9). If it has more than 60 characters (Unicode scalar values), its first 60 are written
and `...` follows the closing quote.

### stats

A line for each chosen tensor, and a last line:

```text
<name> <type> <shape> min=<x> max=<x> mean=<x> zeros=<share> nonfinite=<n>
total tensors=<n> elements=<n> zeros=<n>
```

Numbers are taken as float32 (section 3) and then as float64. `min`, `max` and `mean` are over the
finite numbers, and `-` when there are none. The mean is the sum, added in float64 in the order of
the numbers, divided by their count. `zeros` in a tensor's line is the share of zeros, of either sign,
among all numbers, with four digits after the point, and `0.0000` without numbers. In the last line
it is their count.

`<x>` has five digits after the point and an exponent, such as `-1.91925e-01`, rounded to nearest
with ties to even on the exact value. Zero is `0.00000e+00` without a sign.

With `against`, each line ends with ` rmse=<x> worst=<x> snr=<r>`. The other model must have a tensor
with the same name and shape, or `plan: <other file>: no tensor <name> of this shape`. Only pairs of
finite numbers count. With the reference `w` and the difference `d` of a pair, `rmse` is the square
root of the sum of `d d` divided by the number of pairs, `worst` the largest `|d|`, and `snr` is `10
log10(sum of w w / sum of d d)` with two digits after the point. If the sum of `d d` is 0, `snr` is
`exact`. If only the sum of `w w` is 0, it is `-`. Without pairs all three are `-`. The last line has
the same over all pairs: its two sums are those of the tensors, added in order.

Both models are opened first, the first one first. The scales of the first tensor of a pair are
checked before the pair is looked up. The scales of the reference are not checked.

### diff

For each tensor of the first model, in order: `only in first: <name>` if the second has none of that
name. Otherwise a line `<name>` with the differences, if there are some:

- `type=<first>/<second>` if the types differ and there is no `within`;
- `shape=<first>/<second>` if the shapes differ. Then the numbers are not compared;
- `differ=<n> worst=<x>` if `n` pairs of numbers differ. Numbers are taken as float32. Two that have
  the same bits are equal, and so are two NaN. Two finite numbers differ if their distance, in
  float64, is above `x` of `within`, or above 0 without it. Any other pair differs. `worst` is the largest
  distance of two finite numbers.

Then `only in second: <name>` for each such tensor of the second model. Then, for each key of the first
model, `key only in first: <key>` or `key differs: <key>` if the type, or any item, is not the same bits;
and `key only in second: <key>`. The last line is

```text
same=<n> different=<n> only_first=<n> only_second=<n> keys=<number of key lines>
```

The scales of the first and then the second tensor are checked before their numbers are compared, and
not if the shapes differ.

### check and seal

`seal` writes `<file>.sums`, where `<file>` is the name it was given. It has a line for each file of the
model in order, `<checksum> <bytes> <name>\n`, and `seal` prints `sealed files=<n>`. The checksum is the
CRC-32 of zlib and gzip as eight small hex digits, over the whole file.

`check` opens the model, checks all scales, computes all checksums, and, if `<file>.sums` exists, compares
them. A line of that file without two spaces, or whose `<bytes>` is not an integer, is `corrupt: <file>.sums: bad
line`. The checksums are compared as text.
Empty lines are skipped. The first file whose line differs or is missing is `checksum: <file>`. If there are
more lines than files, it is `checksum:` with the name in the first line too many. Otherwise it prints

```text
<name> bytes=<n> crc32=<checksum>
ok tensors=<n> files=<n> sealed=<yes if there was a .sums file, else no>
```

with one line of the first kind for each file.

## 13. Made Models

`make "file" layers L width W seed S` makes a small Llama in the layout of Hugging Face. `L` is 1 to 1000,
`W` a multiple of 32 from 32 to 16384, `S` up to 2147483647, and `type` is `f32` (as without the option),
`f16` or `bf16`. The name must end with `.safetensors`, or `unsupported: <file>: unknown format`. The folder
of the file is made if it is not there. If that fails, the error is `io` with its name and a `/`. The
tensors, in this order, for each layer `i`:

| Name | Shape |
| --- | --- |
| `model.embed_tokens.weight` | `4W x W` |
| `model.layers.<i>.self_attn.q_proj.weight` | `W x W` |
| `model.layers.<i>.self_attn.k_proj.weight` | `W/2 x W` |
| `model.layers.<i>.self_attn.v_proj.weight` | `W/2 x W` |
| `model.layers.<i>.self_attn.o_proj.weight` | `W x W` |
| `model.layers.<i>.mlp.gate_proj.weight` | `3W x W` |
| `model.layers.<i>.mlp.up_proj.weight` | `3W x W` |
| `model.layers.<i>.mlp.down_proj.weight` | `W x 3W` |
| `model.layers.<i>.input_layernorm.weight` | `W` |
| `model.layers.<i>.post_attention_layernorm.weight` | `W` |
| `model.norm.weight` | `W` |
| `lm_head.weight` | `4W x W` |

The numbers of the tensor at place `t` of this list, from 0, come from the generator MINSTD, `state = state *
48271 % 2147483647`, where the new state is the draw. It starts at `(S * 7919 + t * 104729) % 2147483646 +
1`. Before every 32 numbers, one draw `r` gives the spread `1 + r % 40`. Then each number takes one draw `r`:

```text
(r % 1024 + r / 1024 % 1024 + r / 1048576 % 1024 - 1534) * spread / 262144
```

with integer division but for the last. It is exact in float32 and then stored in the type.

The file has the metadata `{"format": "pt"}` and is divided with `shard` as in section 6. Then these files are
written in the same folder. `config.json`, with the numbers filled in:

```json
{
  "architectures": [
    "LlamaForCausalLM"
  ],
  "model_type": "llama",
  "hidden_size": W,
  "intermediate_size": 3W,
  "kv_size": W/2,
  "max_position_embeddings": 2048,
  "num_attention_heads": 4,
  "num_hidden_layers": L,
  "num_key_value_heads": 2,
  "vocab_size": 4W,
  "bos_token_id": 1,
  "eos_token_id": 2,
  "rms_norm_eps": 1e-05,
  "rope_theta": 10000.0
}
```

`tokenizer.json` has the `4W - 8` tokens `<unk>`, `<s>`, `</s>`, and then one for each number `k` from 0: the digits of
`k` in base 26, the lowest first, as the letters `a` to `z`, with `Ġ` in front if `k` is a multiple of 3. For every
fourth token, those with a number `i` where `i % 4` is 3, there is a merge with the next token, if there is one. For
`W` 32:

```json
{
  "added_tokens": [
    {"id": 0, "content": "<unk>", "special": true},
    {"id": 1, "content": "<s>", "special": true},
    {"id": 2, "content": "</s>", "special": true}
  ],
  "model": {
    "type": "BPE",
    "vocab": {
      "<unk>": 0,
      "<s>": 1,
      ...
      "me": 119
    },
    "merges": [
      "Ġa b",
      ...
      "ie je"
    ]
  }
}
```

`tokenizer_config.json`:

```json
{
  "add_bos_token": true,
  "add_eos_token": false,
  "bos_token": "<s>",
  "eos_token": {"content": "</s>", "special": true},
  "unk_token": "<unk>",
  "chat_template": "{% for message in messages %}{{ message['content'] }}{% endfor %}"
}
```

All three end with `}\n`. `make` prints `tensors=<n> files=<n> bytes=<sum of the weight files>`.

## 14. Benchmark

`<layers>` and `<width>` are those of section 13. The benchmark first writes four rule files. Each ends with `\n`.

`to_gguf.rules`:

```text
# Hugging Face to GGUF.
rename "model.embed_tokens.weight" to "token_embd.weight"
rename "model.norm.weight" to "output_norm.weight"
rename "lm_head.weight" to "output.weight"
rotary "model.layers.{n:d}.self_attn.q_proj.weight" heads config "num_attention_heads"
rotary "model.layers.{n:d}.self_attn.k_proj.weight" heads config "num_key_value_heads"
rename "model.layers.{n:d}.self_attn.{part}_proj.weight" to "blk.{n}.attn_{part}.weight"
rename "blk.{n:d}.attn_o.weight" to "blk.{n}.attn_output.weight"
rename "model.layers.{n:d}.mlp.{part}_proj.weight" to "blk.{n}.ffn_{part}.weight"
rename "model.layers.{n:d}.input_layernorm.weight" to "blk.{n}.attn_norm.weight"
rename "model.layers.{n:d}.post_attention_layernorm.weight" to "blk.{n}.ffn_norm.weight"
maybe drop "*.rotary_emb.inv_freq"
set "general.author" str "model_converter"
```

`to_hf.rules`:

```text
# GGUF to Hugging Face.
rotary "blk.{n:d}.attn_q.weight" heads config "num_attention_heads" undo
rotary "blk.{n:d}.attn_k.weight" heads config "num_key_value_heads" undo
rename "blk.{n:d}.attn_norm.weight" to "model.layers.{n}.input_layernorm.weight"
rename "blk.{n:d}.ffn_norm.weight" to "model.layers.{n}.post_attention_layernorm.weight"
rename "blk.{n:d}.attn_output.weight" to "blk.{n}.attn_o.weight"
rename "blk.{n:d}.attn_{part}.weight" to "model.layers.{n}.self_attn.{part}_proj.weight"
rename "blk.{n:d}.ffn_{part}.weight" to "model.layers.{n}.mlp.{part}_proj.weight"
rename "token_embd.weight" to "model.embed_tokens.weight"
rename "output_norm.weight" to "model.norm.weight"
rename "output.weight" to "lm_head.weight"
type "*" f32
```

`fuse.rules`:

```text
# Fused weights.
join "model.layers.{n:d}.self_attn.q_proj.weight", "model.layers.{n}.self_attn.k_proj.weight", "model.layers.{n}.self_attn.v_proj.weight" axis 0 into "h.{n}.attn.weight"
transpose "h.{n:d}.attn.weight"
stack "model.layers.{n:d}.input_layernorm.weight" by n into "norms.input"
transpose "model.layers.{n:d}.mlp.down_proj.weight" order 1, 0
split "model.embed_tokens.weight" axis 1 into "embed.left", "embed.right"
```

`separate.rules`:

```text
# Separate weights.
transpose "h.{n:d}.attn.weight"
split "h.{n:d}.attn.weight" axis 0 into "model.layers.{n}.self_attn.q_proj.weight" size config "hidden_size", "model.layers.{n}.self_attn.k_proj.weight" size config "kv_size", "model.layers.{n}.self_attn.v_proj.weight" size config "kv_size"
unstack "norms.input" into "model.layers.{index}.input_layernorm.weight"
transpose "model.layers.{n:d}.mlp.down_proj.weight"
join "embed.left", "embed.right" axis 1 into "model.embed_tokens.weight"
```

Then it runs this script, with `L` and `W` filled in, where `S` is `(12 L + 8) W W 4 / 3`, rounded down, and `S/2` is
rounded down too. The text of the script counts, since each line is printed.

```text
make "hf/model.safetensors" layers L width W seed 77 shard S
plan "hf/model.safetensors.index.json" to "half.gguf" rules "to_gguf.rules" config "hf/config.json" tokenizer "hf/tokenizer.json" pre "llama-bpe" type f16
convert "hf/model.safetensors.index.json" to "half.gguf" rules "to_gguf.rules" config "hf/config.json" tokenizer "hf/tokenizer.json" pre "llama-bpe" type f16
keys "half.gguf"
convert "half.gguf" to "q8.gguf" type q8_0
convert "hf/model.safetensors.index.json" to "q4.gguf" rules "to_gguf.rules" config "hf/config.json" tokenizer "hf/tokenizer.json" pre "llama-bpe" type q4_0 align 64
convert "half.gguf" to "brain.safetensors" type bf16 shard S/2
convert "q8.gguf" to "back.safetensors" rules "to_hf.rules" config "hf/config.json"
convert "hf/model.safetensors.index.json" to "fused.safetensors" rules "fuse.rules"
convert "fused.safetensors" to "separate.safetensors" rules "separate.rules" config "hf/config.json"
seal "hf/model.safetensors.index.json"
seal "half.gguf"
seal "q8.gguf"
seal "q4.gguf"
seal "brain.safetensors.index.json"
seal "back.safetensors"
seal "fused.safetensors"
seal "separate.safetensors"
list "q4.gguf"
stats "hf/model.safetensors.index.json"
stats "q8.gguf" against "half.gguf"
stats "q4.gguf" like "blk.*" against "half.gguf"
diff "brain.safetensors.index.json" "half.gguf" within 0.0005
diff "back.safetensors" "hf/model.safetensors.index.json" within 0.004
diff "separate.safetensors" "hf/model.safetensors.index.json"
check "q8.gguf"
```

The result is one line, without the output of the script:

```text
model_converter layers=<L> width=<W> tensors=<9 L + 3> bytes=<n> files=<crc> checksum=<hash>
```

- `bytes` is the sum of what `make` and `convert` printed as `bytes`.
- `files` is the CRC-32, as eight hex digits, of the eight `.sums` files one after the other, in the order of the
  `seal` commands.
- `checksum` is the 64-bit FNV-1a hash of the script's whole output, as sixteen small hex digits. The hash starts at
  14695981039346656037, and for each byte it is combined with the byte by exclusive or and then multiplied by
  1099511628211, modulo 2^64.

| Arguments | Line |
| --- | --- |
| `1 32` | `model_converter layers=1 width=32 tensors=12 bytes=464384 files=67dc452a checksum=434a8c2691a28a20` |
| `2 128` | `model_converter layers=2 width=128 tensors=21 bytes=11403688 files=0b2e64be checksum=64f4718dc1e26c44` |
| `3 64` | `model_converter layers=3 width=64 tensors=30 bytes=3948640 files=e382af9b checksum=64df3548245c62d5` |

## 15. Rules for Each Version

- The Aura version is natural Aura in the modules of this folder.
- The ordinary Rust version uses the methods of the Aura version: inputs are mapped files, a tensor that is
  rearranged is described by a layout and read in runs, and numbers go through float32 in pieces of 65536 (about
  one MiB for copied bytes) into a buffer that is written and used again.
- The expert Rust version may use any method that writes and prints the same bytes with bounded memory.
- All run on one thread. No version may skip a check, a file or a command of the benchmark, or use what an earlier
  command knew: each command opens its files again.

`python3 run_tests.py <binary>...` runs `tests/*.script` in a copy of `tests/files` and compares the output with the `.out`
files. `tests/make_tests.py` makes these files with the packages gguf, safetensors, torch and numpy, and
`tests/cross_check.py` compares a program with the packages on more numbers.
