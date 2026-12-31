# LLM Server Specification

A language-model server for one CPU machine. It loads a weight file and a
tokenizer, runs a small Llama-style transformer with a paged key/value cache,
answers many requests at once in changing batches, and speaks an OpenAI-style
HTTP API with streamed and plain answers. This file is the only source for
each version. Two versions that follow it print the same bytes and write the
same files.

All integers in files are little-endian. All code here is written for the
suite. It copies no other project.

## 1. Command Line

```text
llm_server <requests> <dir>          the benchmark of section 13, then its result line
llm_server script <file> <dir>       run a script (section 12)
llm_server serve <dir> <address>     serve the files that the benchmark makes, until stopped
```

`<dir>` exists. File names in scripts are relative to it. `<requests>` is
from 1 to 1,000,000. `serve` makes `model.safetensors` and `tokenizer.tiktoken`
in `<dir>` as section 13 says if either is missing, listens on an address such
as `127.0.0.1:0`, prints `listening on <host>:<port>` with the real port, and
uses the settings of section 13. A wrong command line prints one line that
starts with `error: ` and exits with status 1.

## 2. Common Rules

**Random numbers.** A generator holds a state, at first its seed, from 1 to
2147483646. `next` sets the state to
`state * 48271 % 2147483647` and returns it. "`next % n`" in this file always
means a new call. Calls happen in the order of the text.

**Hash.** The 64-bit FNV-1a hash: start with 14695981039346656037, and for
each byte XOR it in, then multiply by 1099511628211 modulo 2^64. It is printed
as 16 lowercase hexadecimal digits.

**JSON output** has no spaces between tokens and has object keys sorted by
their bytes. In strings, `"` and `\` get a backslash, and backspace, tab, line
feed, form feed and carriage return are `\b \t \n \f \r`. Other characters
below U+0020 are `\u00xx` in lowercase. Everything else stands as it is.

**JSON input** follows RFC 8259 strictly. Of two equal keys in an object, the
last one counts. A number that no finite 64-bit float can hold, invalid UTF-8
and a lone surrogate make the text invalid. Containers nested more than 100
deep are not specified. A number is an integer when its exact value is one
that fits in a signed 64-bit integer, so `2.0` and `2e1` are integers.

## 3. Tokenizer

### File

One line for each token, in order of rank from 0: the standard padded base64
of its bytes, a space, the rank in decimal, and `\n`. All 256 single bytes
must be there, no token may be empty or occur twice, and the last line needs
its `\n`. Any other file is error `tokenizer`.

With `n` ranks, five special tokens follow, `n` to `n + 4`: `<|begin|>`,
`<|end|>`, `<|system|>`, `<|user|>` and `<|assistant|>`. They are never made
from text: these characters in a prompt are ordinary text. A special token
has no bytes. The vocabulary has `n + 5` tokens.

### Splitting

Text is cut into pieces, and each piece is encoded alone. Bytes fall into
classes: `letter` is A to Z, a to z and every byte from 0x80; `digit` is 0 to 9;
`space` is 0x20; `newline` is 0x0A; `other` is the rest. At a position:

1. At a newline, the piece is the whole run of newlines.
2. Otherwise let `p` be the position, or the next one if there is a space here.
   If the byte at `p` exists and is a letter, digit or other, the piece is the
   space, if there was one, and the run of bytes of that class from `p`. A run
   of digits is at most 3 long.
3. Otherwise the piece is the one space.

### Encoding

A piece starts as one token for each byte. While two neighbours have joined
bytes that are a token, the pair whose joined token has the lowest rank is
replaced by it, the leftmost on a tie.

### Decoding

Tokens give bytes, and bytes give text. Bytes that are not UTF-8 are replaced
by U+FFFD: one for each longest run of bytes that could have started a valid
character, and one for each other bad byte. This is what Python's
`errors='replace'` and Rust's `from_utf8_lossy` do.

### Making a tokenizer

`make(ranks, seed)` learns a vocabulary, with `ranks >= 256`. The generator
starts at `seed`. A **word** is made like this:

1. `next % 3 + 1` syllables. Each takes one number `r = next` and is
   `STARTS[r % 20]` followed by `MIDDLES[r / 20 % 10]`, with whole division.
2. Then `ENDS[next % 10]`.

```text
STARTS  b br c d f gr h k l m n p qu r s st t tr v w
MIDDLES a e i o u ai ea é ou ü
ENDS    (empty) n r s ng ck ly tion 日 ment
```

It makes 300 words. Each word is followed by one more number: its count is
`next % 50 + 1`. A word can occur more than once in the list, and each has its
own count. Each gives a piece: a space and the word's bytes.

The first 256 ranks are the single bytes in order. Then, until there are
`ranks` tokens: count every pair of neighbours in every piece, each time with
the piece's count, leaving out pairs whose joined bytes are already a token.
Take the pair with the highest count, on a tie the one with the lowest left
token, then the lowest right token. Its joined bytes are the next rank. In
every piece, replace the pair by the new token from left to right. When no
pair is left, the file has fewer ranks.

## 4. Weight File

### Format

The safetensors format: the length of the header (8 bytes), the header, which
is JSON, then the data. The header has one entry for each tensor,
`{"data_offsets":[start,end],"dtype":"F32","shape":[...]}`, with offsets from
the start of the data, and `__metadata__`, an object of strings.

A reader accepts a header in any JSON spelling, with spaces after it. The
tensors must fill the data without gaps or overlaps, and the data ends with
the file. Faults give these error codes: `io` for a file that cannot be read;
`header` for a wrong length, for text that is not JSON or not an object, and
for an entry of the wrong form, such as a missing field, a shape with a number
below 1 or offsets that go backwards; `dtype` for a type other than `F32`;
`layout` for offsets that do not fit the shape, for gaps, overlaps and a wrong
end; `config` for bad metadata; `tensor` for a tensor that is missing, that
the model does not have, that has the wrong shape, or that holds an infinite
number or one that is not a number. A file with several faults gives one of their codes.

The metadata is the configuration, all as text:

| Key | Meaning |
| --- | --- |
| `name` | the model's name, not empty |
| `vocab`, `dim`, `layers`, `heads`, `kv_heads`, `hidden`, `context` | positive integers of at most 1,000,000 |
| `rope_base`, `norm_eps` | positive numbers as JSON writes them |
| `format` | `pt`; a reader does not look at it |

`heads` divides `dim`, `kv_heads` divides `heads`, and the head size
`dim / heads` is even. Other keys are ignored.

### Tensors

In this order, with `kv = kv_heads * dim / heads`:

| Name | Shape | Shift |
| --- | --- | ---: |
| `model.embed_tokens.weight` | vocab, dim | 0 |
| for each layer `i`, `model.layers.<i>.` and | | |
| `input_layernorm.weight` | dim | norm |
| `self_attn.q_proj.weight` | dim, dim | S(dim) |
| `self_attn.k_proj.weight` | kv, dim | S(dim) |
| `self_attn.v_proj.weight` | kv, dim | S(dim) |
| `self_attn.o_proj.weight` | dim, dim | S(dim) |
| `post_attention_layernorm.weight` | dim | norm |
| `mlp.gate_proj.weight` | hidden, dim | S(dim) |
| `mlp.up_proj.weight` | hidden, dim | S(dim) |
| `mlp.down_proj.weight` | dim, hidden | S(hidden) |
| `model.norm.weight` | dim | norm |
| `lm_head.weight` | vocab, dim | see below |

### Making weights

`S(n)` is the smallest whole number `s >= 0` with `4^s * 4 >= n`. The generator starts
at the seed. In the order of the table and row by row, each number is made from `m =
next % 16385 - 8192`. With shift `s` it is `m * 2^(-13 - s)`, and in a `norm` tensor it
is `1 + m * 2^-16`. In `lm_head.weight` it depends on the row: the rows below 256 have
the shift `S(dim)`. Of the others, row `vocab - 4` has `S(dim) - 1` and `3 * m` in place
of `m`, and the rest have `S(dim) - 2`. This makes a model that prefers longer tokens
and now and then ends its answer. Each value is exact in float32. Zero is positive zero.

The file's header is JSON output as in section 2, followed by spaces until
its length is a multiple of 8. The data has the tensors in the order of their
names' bytes. The metadata has `rope_base` `10000.0`, `norm_eps` `0.00001`, and
the integers in decimal.

## 5. The Model

All numbers are float32 unless a version uses wider ones. Sums may be added
in any order. Section 6 says how scores are rounded, and the seeds of the tests
and of the benchmark were checked: moving
every score at random by up to 0.000015 changes no answer. A sum in float32 was off
by at most 0.000012.

`norm(x, w)_i = x_i / sqrt(mean(x^2) + norm_eps) * w_i`.

For a token at position `t`, counted from 0 in its request, `x` is its row of
`embed_tokens`. Each layer does:

1. `h = norm(x, input_layernorm)`, `q = Q h`, `k = K h`, `v = V h`.
2. `q` is cut into `heads` parts and `k` and `v` into `kv_heads` parts, each of
   the head size `d`. Each part of `q` and `k` is turned: for `i` below `d / 2`
   and the angle `a = t * rope_base^(-2i / d)`, the pair
   `(x_2i, x_2i+1)` becomes
   `(x_2i cos a - x_2i+1 sin a, x_2i sin a + x_2i+1 cos a)`.
3. Head `j` uses part `j / (heads / kv_heads)`, rounded down, of the keys and
   values of positions 0 to `t`. Its weights are the softmax of
   `q . k / sqrt(d)`, and its result is the weighted sum of the values.
4. `x = x + O r`, with `r` the results of all heads in order.
5. `h = norm(x, post_attention_layernorm)`,
   `x = x + Down(silu(Gate h) * Up h)`, `silu(z) = z / (1 + exp(-z))`.

The scores of the next token are `lm_head norm(x, model.norm)`.

## 6. Choosing A Token

Everything here is in 64-bit floats, in the order written, so that the
rounding is the only step where versions could differ.

1. The score of each token is rounded: `s = floor(x * 1024 + 0.5) / 1024`.
2. With a repetition penalty `r` other than 1, the score of each token that is
   in the prompt or in the answer so far becomes `s / r` if `s > 0` and `s * r`
   otherwise, once.
3. With temperature 0, the token with the highest score is chosen, the lowest
   number on a tie. No random number is used.
4. Otherwise the tokens are ordered by score from high to low, equal scores by
   number from low to high. With `top_k > 0` only the first `top_k` stay.
5. The weight of each is `exp((s - first) / temperature)`, where `first` is the
   highest score.
6. With `top_p < 1`, tokens stay up to and including the first one where the
   running sum of the weights reaches `top_p` times the sum of all weights that
   step 4 kept.
7. `u = next / 2147483647`. The choice is the first token where the running sum
   of the weights is greater than `u` times the sum of the kept weights, or the
   last kept one if there is none.

The generator of a request starts at `seed % 2147483646 + 1`, and three
numbers are thrown away. It belongs to the request alone, so answers don't
depend on what else runs.

## 7. Text Of An Answer

The bytes of each new token are added to those that are waiting. Everything
is decoded except an end that could still become a valid character. When the
answer ends, bytes that still wait become one U+FFFD.

After each token, and before that last step, the whole text is searched for the
stop strings. If any is there, the text is cut at the lowest position where
one starts, and the answer ends. Text is only sent when it cannot be part of
a stop string: the longest end of the text that is the start of a stop string,
but not all of it, is held back until it is clear. When an answer ends for
another reason, the held text is sent.

An answer ends, checked in this order after each token:

1. the token is `<|end|>`: reason `stop`. It counts as a token.
2. a stop string is found: reason `stop`
3. `max_tokens` tokens were made: reason `length`

## 8. Requests

### Routes

| Method and path | Answer |
| --- | --- |
| `GET /health` | `{"status":"ok"}` |
| `GET /v1/models` | `{"data":[{"created":T,"id":NAME,"object":"model","owned_by":"local"}],"object":"list"}` |
| `GET /metrics` | section 11, type `text/plain; version=0.0.4` |
| `POST /v1/chat/completions` | a chat answer |
| `POST /v1/completions` | a text answer |

A path is compared without `?` and what follows. `T` is the time the server
started, in seconds since 1970, and 0 in scripts. JSON answers have the type
`application/json`.

### Fields

| Field | Type | Range | Default |
| --- | --- | --- | --- |
| `model` | a string | | required |
| `messages` (chat) | an array | see below | required |
| `prompt` (text) | a string | | required |
| `max_tokens` | an integer | between 1 and 1000000 | 64 |
| `temperature` | a number | between 0 and 2 | 1 |
| `top_k` | an integer | between 0 and 1000000 | 0 |
| `top_p` | a number | above 0 and at most 1 | 1 |
| `repetition_penalty` | a number | between 0.01 and 2 | 1 |
| `seed` | an integer | at least 0 | 0 |
| `stop` | a string or an array of strings | at most 4 non-empty strings | none |
| `stream` | a boolean | | false |
| `stream_options` | an object | | none |
| `user` | a string | | empty |

`null` means that the field is absent. `stream_options` has one field,
`include_usage`, a boolean that is false by default.

A message is an object with `role`, a string that is `system`, `user` or
`assistant`, and `content`, a string or an array of parts. A part is an object
with `type`, a string that must be `text`, and `text`, a string. The texts of
the parts are joined with nothing between them. `messages` has at least one.

The tokens of a chat are `<|begin|>`, then for each message the token of its
role, the encoded content and `<|end|>`, and last `<|assistant|>`. The tokens
of a text prompt are `<|begin|>` and the encoded prompt.

### Errors

An error answer is
`{"error":{"code":CODE,"message":TEXT,"param":PARAM,"type":TYPE}}`. `TYPE` is
`invalid_request_error`, or `rate_limit_error` for status 429. `PARAM` is
`null` where the table has none. The first that applies is given:

| Status | Code | Text | Param |
| ---: | --- | --- | --- |
| 404 | `not_found` | ``there is no `PATH` `` | |
| 405 | `method_not_allowed` | `` `PATH` does not take METHOD`` | |
| 400 | `invalid_json` | `the body is not valid JSON` | |
| 400 | `wrong_type` | `the body must be an object` | |
| 400 | field errors, below | | the field |
| 404 | `model_not_found` | ``there is no model `NAME` `` | `model` |
| 400 | `context_length_exceeded` | `the prompt has N tokens and max_tokens is M, but the context holds C` | `messages` or `prompt` |
| 429 | `queue_full` | `the server has too many waiting requests` | |
| 429 | `user_queue_full` | `this user has too many waiting requests` | |

No text ends with a space.
`PATH` is without `?` and the rest. The context error is given when
`N + M > C`.

**Field errors.** First, a name that is not in the table is `unknown_field`,
the one with the lowest bytes if there are several. Then the fields are
checked in the order of the table, each for being there, its type and its
range. In an object of `messages` and in `stream_options` it goes the same way:
unknown names first, then the fields in the order given above, and messages
and parts from first to last. An array's own type and range come before those
of its items. `F` below is the path of the field, such as `top_k`,
`messages[2].content`, `messages[0].content[1].text`, `stop[0]` or
`stream_options.include_usage`.

| Code | Text |
| --- | --- |
| `unknown_field` | `` `F` is not a known field`` |
| `missing_field` | `` `F` is required`` |
| `wrong_type` | `` `F` must be TYPE``, with the type as in the table |
| `out_of_range` | `` `F` must be RANGE``, with the range as in the table |

`messages` that is empty is `out_of_range` with the range
`at least one message`. An item of `messages` and a part have the type
`an object`, `content` has the type `a string or an array of parts`, and an item
of `stop` that is not a string has the path `stop[i]` and the type `a string`. A
wrong role is `out_of_range` with `one of system, user, assistant`, and a wrong
part type is `out_of_range` with `text`. An empty stop string or a fifth one is
`out_of_range` for `stop`. The items' types come before that. A `null` inside
an array is not absent but of the wrong type.

### Plain answers

`N` is the request's number: requests are numbered from 1 in the order in
which they reach the program, also those that get an error or are not for the
model. A chat answer is

```text
{"choices":[{"finish_reason":R,"index":0,"message":{"content":TEXT,"role":"assistant"}}],"created":T,"id":"chatcmpl-N","model":NAME,"object":"chat.completion","usage":U}
```

and a text answer

```text
{"choices":[{"finish_reason":R,"index":0,"text":TEXT}],"created":T,"id":"cmpl-N","model":NAME,"object":"text_completion","usage":U}
```

`U` is
`{"completion_tokens":A,"prompt_tokens":P,"prompt_tokens_details":{"cached_tokens":H},"total_tokens":A+P}`.
`H` is the number of prompt tokens that were found in the cache when the request was
first taken into the batch.

### Streamed answers

The answer is server-sent events, each `data: `, a JSON object and two `\n`.
A chat gives, all with `created`, `id`, `model` as above and the object
`chat.completion.chunk`:

1. when the first token was made,
   `"choices":[{"delta":{"content":"","role":"assistant"},"finish_reason":null,"index":0}]`
2. for each token that lets text go out,
   `"choices":[{"delta":{"content":TEXT},"finish_reason":null,"index":0}]`
3. at the end, `"choices":[{"delta":{},"finish_reason":R,"index":0}]`

A text answer has the object `text_completion`, no first event,
`"choices":[{"finish_reason":null,"index":0,"text":TEXT}]` for text, and
`"choices":[{"finish_reason":R,"index":0,"text":""}]` at the end.

The text that the last token lets out goes in one event of kind 2 before the
end. With `include_usage`, an event with `"choices":[]` and `"usage":U` follows
the end. The last event is `data: [DONE]`.

## 9. The Cache

The cache has a fixed number of pages. A page holds the keys and values of all
layers for 16 positions of a request. A request holds a page for each started
16 tokens. Each page is in one of three states:

- **used**: one or more running requests hold it
- **cached**: no request holds it, but its content can be found
- **free**

A page can be **found** when it was entered: after a step in which its 16th
position was filled, unless there already is a page that can be found for the
same tokens from the start of the request to the page's end. A page that was
not entered becomes free when its last holder lets go of it, and one that was
entered becomes cached.

Letting go of a request's pages goes from its last page to its first. A new
page is taken from the free ones, or else the cached page that became cached
the longest ago is forgotten and taken. A page is **available** when it is free
or cached.

Results don't depend on where the keys and values came from, apart from the
order of sums.

## 10. The Scheduler

Its settings are `pages`, `batch` (the most running requests), `tokens` (the
most tokens in a step), `waiting` (the most waiting requests) and
`user_waiting` (the most waiting requests of one user). All are at least 1,
`tokens >= batch`, and `16 * pages` is at least the model's context, so that one
request always fits. Anything else is error `settings`.

A new request that passes section 8 waits. It gets `queue_full` or
`user_queue_full` if there already are `waiting` or `user_waiting` such requests.
Requests that were stopped to make room wait too, and count.

**Fairness.** Each user has a count of work, 0 at first. When a request
arrives and its user has no waiting or running request, the count is raised to
the lowest count among the users who have one, if it is lower. When a request is
first taken into the batch, its user's count grows by the prompt tokens that were
not found in the cache. Each new token adds 2.

A **step** does this when any request waits or runs:

1. **Grow.** The running requests are visited in order. One that needs one more
   page for its newest token takes it. While no page is available, the last
   running request is stopped: it lets go of its pages and waits again, with
   the tokens it has made. That may be the visited request itself.
2. **Admit.** Skipped if step 1 stopped a request. While fewer than `batch` run
   and some wait: take the user with the lowest count among those with a
   waiting request, on a tie the one whose oldest waiting request has the lowest
   number, and that oldest request. Look for its tokens in the cache: the longest
   run of pages from the start that can be found, but never the page with the
   request's last token. If the other pages that its tokens need are more than
   the available ones, not counting those just found, stop admitting. Otherwise
   it takes them all and is added after the last running request. The tokens in
   the found pages are done.
3. **Plan.** `tokens` is the budget. Each running request with exactly one token
   left to do gets that one. Then the others, in order, get as many of their
   tokens as the budget has left.
4. **Run** the model on those tokens.
5. **Finish.** In running order, for each request that took part: enter its
   newly filled pages. If all its tokens are done, choose a token, add it and
   send what section 7 lets out. If the answer ended, the request leaves the
   batch and lets go of its pages at once.

A cancelled request leaves at once and gets no more answers. In the server
that happens when writing to its connection fails.

## 11. Metrics

The page has these lines, each family with `# HELP <name> <text>` and
`# TYPE <name> <kind>` before it. A family without values has only those two
lines.

| Name | Kind | Text | Values |
| --- | --- | --- | --- |
| `llm_requests_total` | counter | `Answered requests by status code.` | `{code="C"}` for each status given so far, ascending |
| `llm_tokens_total` | counter | `Tokens by kind.` | `{kind="prompt"}`, `{kind="cached"}`, `{kind="generated"}` |
| `llm_user_tokens_total` | counter | `Prompt and generated tokens by user.` | `{user="U"}` for each user with an admitted request, by bytes |
| `llm_preemptions_total` | counter | `Requests stopped to make room.` | one |
| `llm_requests_running` | gauge | `Requests in the batch.` | one |
| `llm_requests_waiting` | gauge | `Requests that wait.` | one |
| `llm_cache_pages` | gauge | `Pages of the key/value cache by state.` | `{state="used"}`, `{state="cached"}`, `{state="free"}` |
| `llm_step_tokens` | histogram | `Tokens in a step.` | bounds 1 2 4 8 16 32 64 128 |
| `llm_first_token_seconds` | histogram | `Time to the first token.` | bounds 0.005 0.01 0.025 0.05 0.1 0.25 0.5 1 2.5 |

A histogram has `<name>_bucket{le="B"}` with the number of values up to `B` for
each bound as written here, then for `+Inf`, then `<name>_sum` and
`<name>_count`. The time sum has three digits after the point, and times are
whole milliseconds.

A request is counted under its status when its answer is complete, so
`/metrics` does not count itself. A cancelled one counts as 499. Prompt tokens and
cached tokens are counted when a request is first taken into the batch. In a label
`\`, `"` and a line feed are written `\\`, `\"` and `\n`.

## 12. Scripts

A script has one command on each line. Empty lines and lines that start with `#` are
skipped. Words are separated by single spaces. An argument `key=value` may
stand in any order, and all shown are required unless a default is given. `JSON`
is the rest of the line or, where two follow each other, the first is an
array without spaces. A fault prints `error: <code>`, and the script goes on.
An unknown command, a wrong argument or anything malformed is `usage`. A command
that needs a model or an engine that is not there is `state`, and a file that
cannot be read or written is `io`. A command with several faults gives one of
their codes. Words after the last argument shown are not specified.

Whole numbers are written with digits only. `ranks` is from 256 to 100,000, `seed` from
1 to 2147483646 or, in `sample`, 0 to 1,000,000,000, and the other numbers of
`make-model` are checked as those of a weight file. `N` of `top`, `step` and
`sample`, which is `count` there, is from 1 to 1,000,000, and any other
number at least 0 and at most 1,000,000,000. The other arguments of `sample` are JSON
numbers with the ranges of section 8. Its scores are an array of at least one
number, and `seen` has places in that array. Tokens are in the vocabulary. A prompt
of `top` is not longer than the context. `STOPS` and `TOKENS` are arrays without spaces.

| Command | Prints |
| --- | --- |
| `make-tokenizer FILE ranks=N seed=S` | `ranks=<n> bytes=<size> hash=<hash of the file>` |
| `make-model FILE name=X vocab=N dim=N layers=N heads=N kv_heads=N hidden=N context=N seed=S` | `tensors=<n> parameters=<n> bytes=<size> hash=<hash of the file>`, or error `config` |
| `inspect FILE` | `<name> vocab=<n> dim=<n> layers=<n> heads=<n> kv_heads=<n> hidden=<n> context=<n>`, then for each tensor in the order of names `<name> <shape joined by x> <start> <end>`. The checks for `tensor` are left out. |
| `patch FILE OFFSET HEX` | `patched`. Writes the bytes, two hexadecimal digits each, into the file at an offset where they fit. |
| `truncate FILE SIZE` | `truncated`. The file must be longer. |
| `load MODEL TOKENIZER` | `loaded <name>`. The error is `vocab` if the vocabularies differ in size. Ends the engine. After an error nothing changes. |
| `pieces JSON` | the pieces of a string as JSON strings, separated by spaces |
| `encode JSON` | the tokens of a string separated by commas |
| `decode JSON` | the text of an array of tokens as a JSON string |
| `top N JSON` | for the text prompt JSON, the `N` best tokens in the order of section 6, step 4: a line `<token> <score> <text as JSON>` for each, `floor(s * 10 + 0.5)` of the score `s` after step 1 |
| `sample SCORES temperature=T top_k=K top_p=P penalty=R seed=S count=N seen=JSON` | `N` tokens separated by commas, chosen one after the other from the same scores with one generator. `seen` is an array of the tokens for the penalty and does not change. |
| `stream STOPS TOKENS` | what section 7 sends for each token, as JSON strings separated by spaces with nothing for a token that sends nothing, then `stop` if a stop string was found, else the rest that the end lets out, if there is any, and `length`. `<\|end\|>` is not special here. |
| `http JSON` | reads the string as the bytes of a connection: `<method> <path> <body as JSON>`, `incomplete`, or `error <status> <code>` (section 14) |
| `engine pages=N batch=N tokens=N waiting=N user_waiting=N` | `engine`. Starts a new engine with an empty cache, counts of 0, request numbers from 1 and the clock at 0. |
| `request METHOD PATH [BODY]` | `#<number> queued` or `#<number> <status> <body>` |
| `step [N]` | runs a step `N` times, or once, or until nothing is left to do, and prints what goes out |
| `run` | steps until nothing is left to do, prints what goes out and then `steps=<n>` |
| `cancel N` | `cancelled`, or error `request` if no such request waits or runs |
| `state` | `running=<numbers> waiting=<numbers> used=<n> cached=<n> free=<n>`, the numbers joined by commas, waiting ones ascending, `-` for none. Then for each user with a count, by bytes: `user <name as JSON> <count>` |

What goes out is printed in the order it comes: `#<number> <event>` for each
event without its two `\n`, and `#<number> 200 <body>` for a plain answer. A body gets
a line end after it unless it ends with one. The clock moves 10 milliseconds
at the start of each step.

A new `engine` or `load` drops the requests of the old one.

## 13. Benchmark

`llm_server <requests> <dir>` does this:

1. It writes `tokenizer.tiktoken` with 763 ranks and seed 101, and
   `model.safetensors` with the name `tiny-chat`, vocab 768, dim 64, 3 layers, 4
   heads, 2 kv_heads, hidden 160, context 512 and seed 103, and loads both from the
   files.
2. It makes the requests below with a generator that starts at 137.
3. It starts the server on a free port of 127.0.0.1 with the settings `pages=48
   batch=8 tokens=96 waiting=64 user_waiting=64`.
4. Eight clients run at the same time. Client `c` sends the requests `i` with
   `i % 8 == c` one after the other, each on a new connection, and reads the
   answer as it comes. For a request to the model it takes the text, the finish
   reason and the two token counts from the answer, from streams as well.
5. When all are done it reads `/metrics` over HTTP and checks that the numbers of
   answers for each status are those the clients got. Then the server stops.
6. It checks that every repeated request got the same answer as the first one.

A failed check prints a line that starts with `error: ` and exits with status 1.

### Requests

The words are those of `make(763, 101)`, without their counts. `text(n)` is `n`
words joined by single spaces, each `WORDS[next % (next % 300 + 1)]`: the number
for the inner limit is taken first. First four system prompts are made, `text(40)`
each.

Request `i` with `i >= 400` is request `i % 400` again, unchanged. For the others, from 0,
if `i % 10 == 9` it is request `i - 5` again, with `stream`
turned round and `stream_options` to match if that is a request to the model, and
otherwise unchanged. Otherwise
let `k = next % 16`:

- `k = 0`: `GET /health`
- `k = 1`: an error, by `next % 5`: a chat body that is cut to its first half, in
  bytes, rounded down (0), `temperature` 3 (1), the model `big-chat` (2), a field
  `colour` with the value `true` (3), `GET /v1/chat/completions` without a body (4). For
  0 to 3 the chat body is made as below, after the number for the kind.
- `k = 2` or `3`: a text request
- otherwise a chat

A chat body has its fields made in this order, and is JSON output:

1. `model`: `tiny-chat`
2. `messages`: the system prompt `next % 4`, then `next % 2` earlier turns, each a
   user message `text(next % 12 + 4)` and an assistant message
   `text(next % 12 + 4)`, then the last user message `text(next % 20 + 5)`. The content is
   a string.
3. `max_tokens`: `next % 32 + 8`
4. By `next % 4`: `temperature` 0 (0); `temperature` 0.7 and `top_p` 0.9 (1);
   `temperature` 1 and `top_k` 40 (2); `temperature` 0 and `repetition_penalty` 1.3 (3)
5. `seed`: `next % 1000`
6. If `next % 4 == 0`, `stop`: `[" " + WORDS[next % 300], "ment", "日"]`
7. `stream`: `true` if `next % 3 > 0`, else `false`, and with `true` also
   `stream_options`: `{"include_usage":true}`
8. `user`: `user-` and `next % 5`

Fields that an item leaves out are absent. A text request has instead of `messages`
the `prompt` `text(next % 30 + 5)` in the same place. For the error 1, 2 and 3 the
finished body gets the changed field.

### Result

Each request gives a line that ends with `\n`: for an answer of the model
`<i> 200 <finish reason> <prompt tokens> <completion tokens> <text>`, for
every other `<i> <status> <body>`. The program prints

```text
llm_server requests=<n> answered=<n> errors=<n> streamed=<n> prompt_tokens=<n> completion_tokens=<n> files=<hash> checksum=<hash>
```

`answered` counts the answers of the model, `errors` the statuses that are not 200, and
`streamed` the streamed answers. The token counts are sums. `files` is the hash of the
tokenizer file and the weight file, one after the other, and `checksum` that of all
lines in the order of `i`. To standard error it writes `latency_us p50=<n> p99=<n>
max=<n>`, in whole microseconds, from sending a request to the end of its answer, over
all requests of the clients, where `pN` is the value at the index `count * N / 100`,
rounded down, of the sorted list, and `work_s <seconds>`, the time from the start of the
server to the end of the clients.

## 14. HTTP

The server speaks HTTP/1.1 and answers one request on each connection, then closes it.

A request is a line `METHOD TARGET VERSION`, header lines and an empty line, each ended
by `\r\n`, then `content-length` bytes of body, none without that header. The three
parts of the first line are separated by single spaces and not empty, and the version is
`HTTP/1.1` or `HTTP/1.0`. A header line is a name, a colon and a value with spaces and
tabs around it that don't count. A name has at least one character and no spaces or
tabs. Names are compared without case, and the last of two equal ones counts. Everything
up to the empty line must be ASCII. These faults are found as soon as the head is
complete:

| Status | Code | Text | When |
| ---: | --- | --- | --- |
| 431 | `head_too_large` | `the head of the request is too large` | more than 16,384 bytes came without an empty line, or the head with its empty line is longer |
| 400 | `bad_request` | `the request is not valid HTTP` | anything malformed, or a `content-length` that is not only digits |
| 501 | `not_implemented` | `the server does not read this transfer coding` | there is a `transfer-encoding` header |
| 413 | `body_too_large` | `the body is too large` | `content-length` is above 524,288 |

The first that applies in this order is given, as an error answer like those of
section 8 without a `PARAM`. These requests have a number too.

A plain answer is

```text
HTTP/1.1 <status> <reason>\r\n
content-type: <type>\r\n
content-length: <bytes>\r\n
connection: close\r\n
\r\n
<body>
```

A streamed one has the head below and is sent in chunks: the size in lowercase
hexadecimal, `\r\n`, the data, `\r\n`. The events that one step lets out for a request are
one chunk. The last chunk is `0\r\n\r\n`.

```text
HTTP/1.1 200 OK\r\n
content-type: text/event-stream\r\n
cache-control: no-cache\r\n
connection: close\r\n
transfer-encoding: chunked\r\n
\r\n
```

The reasons are `OK`, `Bad Request`, `Not Found`, `Method Not Allowed`,
`Content Too Large`, `Too Many Requests`, `Request Header Fields Too Large` and
`Not Implemented`.

New connections and requests are read between steps, and events are written after the
step that made them. A connection that sends nothing for ten seconds before its
request is complete is closed without an answer.
