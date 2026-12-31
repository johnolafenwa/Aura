# The Tokenizer of the Inference Engine

`examples/packages/inference/src/text` turns text into the tokens of Qwen3 and
Llama 3 models and back. The [manual page](../docs/manual/proved-tokenizer.md)
says what is proved and what is not.
[ADR-0365](decisions/0365-loops-keep-objects-calls-only-read.md) records the
verifier change it needed, and
[ADR-0366](decisions/0366-tokenizer-known-files.md) what it accepts.

## Modules

| Module | Job |
| --- | --- |
| `load` | Reads `tokenizer.json` and builds the tokenizer |
| `tokenizer` | `encode`, `decode` and what is known of the vocabulary |
| `stream` | Decodes an answer as it is written |
| `chat` | The conversation formats |
| `split` | Where a word ends |
| `bpe` | Merges the bytes of a word into tokens |
| `vocabulary` | The bytes of each token, and a hash table of them |
| `names` | A tree of the names of control tokens |
| `unicode`, `unicode_data`, `utf8` | Character classes, NFC, lossy decoding |
| `scan` | Walks a large JSON file in place |
| `sample` | A tiny tokenizer for tests |
| `tool` | A command line for the comparison |

The server calls `load`, `tokenizer`, `stream` and `chat` only.

## Shape of the Fast Path

`append_words` cuts a word, looks its bytes up, and appends the token. Only a
word that is no token is merged. A token that its own merges do not give is
marked when the file loads, and is merged like any other word.

Text is a list of bytes and characters are numbers, so no step makes a `str`.
A text in normal form C, which is nearly all text, is found to be so in one
pass and not copied.

The file is walked once. `json.parse` would build a value for each of its
400,000 strings and stops at 262,144.

## Around the Compiler

- `Tokenizer` keeps its parts in lists of one item. An object in a field of
  another object is copied out for each call that borrows it.
- `hash_bytes` multiplies 32-bit halves, because `wrapping_mul` is a call into
  the runtime.
- Tables are texts of numbers. The compiler takes seconds to check a source
  file with 12,000 list items.

## Where It Is Checked

- `tests/text_tokenizer.au` runs a small vocabulary whose tokens came from the
  reference.
- `crates/aura/tests/packages.rs` proves the package, builds it, and compares
  the native program with the same tokens.
- `scripts/compare.py` compares with the reference on the files of real
  models. It needs a download, so CI does not run it.

## Gaps Left

- The ids are tested, not proved, to be the right ones.
- No tool calls, no SentencePiece models.
- One text is encoded on one thread.
