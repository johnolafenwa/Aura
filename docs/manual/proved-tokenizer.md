# A Proved Tokenizer

A language model reads and writes numbers, not letters. A tokenizer turns text
into those numbers, called tokens, and back.
[`examples/packages/inference/src/text`](https://github.com/johnolafenwa/Aura/tree/main/examples/packages/inference/src/text)
does this for Qwen3 and Llama 3 models. It is written in Aura, and
`aura verify --strict` proves that every token it gives is one the model has.

A token outside the vocabulary makes a model read past the end of its table of
embeddings. On a GPU that is silent wrong output or a crash of the whole
server.

## Use It

Download the `tokenizer.json` of a model and load it once. Many requests can
share the result, because nothing changes it.

```aura fragment
from text.load import load

match own load("qwen3/tokenizer.json"):
    case Result.Ok(tokenizer):
        ids = tokenizer.encode("Hello, world!")
        print(ids)
        print(tokenizer.decode(ids))
    case Result.Err(error):
        print(error)
```

| Call | What it does |
| --- | --- |
| `load(path)`, `from_bytes(data)` | Reads a `tokenizer.json` |
| `tokenizer.encode(text)` | The tokens of a text; names such as `<\|im_end\|>` become their tokens |
| `tokenizer.encode_plain(text)` | The same, but such names stay plain text |
| `tokenizer.encode_prompt(text)` | As `encode`, after the tokens that the file puts before every text |
| `tokenizer.decode(ids)` | The text of some tokens |
| `tokenizer.id_of(name)`, `is_special(id)`, `size()` | Facts about the vocabulary |

### Streaming

A token can end in the middle of a character. A `Decoder` from `text.stream`
holds back the bytes of an unfinished character until the rest arrives:

```aura fragment
from text.stream import Decoder

mut decoder = Decoder()
for id in answer:
    print(decoder.push(tokenizer, id))
print(decoder.finish())
```

### Conversations

`text.chat` writes a conversation in the format its model was trained on, and
picks the format from the names the tokenizer knows:

```aura fragment
from text.chat import Message, Options, prompt, stop_ids

messages = [Message(role="user", content="What is a prime number?")]
match own prompt(tokenizer, messages, Options(think=false)):
    case Result.Ok(ids):
        print(ids)
    case Result.Err(error):
        print(error)
```

The text of a message is always read as plain text. A user who types
`<|im_end|>` sends those ten characters, and cannot end the message or start
one in the name of the system. `stop_ids(tokenizer)` gives the tokens that end
an answer.

## What Is Proved

For any text, any list of tokens and any file:

- Every token that `encode`, `encode_plain`, `encode_prompt`, `prompt` and
  `stop_ids` give is at least 0 and below `tokenizer.size()`.
- Nothing reads or writes outside a list, and no integer overflows.
- Every loop ends.

The package has no `@trusted` mark. Prove it yourself:

```bash
cd examples/packages/inference
aura verify --strict
```

## What Is Not Proved

**The proof does not say that the tokens are the right ones.** It says that the
model has them. That they are the ones the model was trained on is tested,
against Hugging Face's `tokenizers` 0.23.3 and the chat templates that the
models are published with:

| Compared | Cases for each model | Result |
| --- | ---: | --- |
| Texts into tokens | 4,027 | all agree |
| Tokens into text, whole and streamed | 8,027 | all agree |
| Conversations | 400 | all agree |

The models are Qwen3-0.6B and Llama 3.2 1B Instruct. The texts mix many
scripts, emoji, accents in every order, digits, code and very long words.
`scripts/compare.py` in the package runs the comparison.

A file that asks for anything the package does not know is an error, not a
guess. It takes byte-pair encoding with the word rules of Qwen or Llama 3. It
does not take SentencePiece models, such as Llama 2 or Gemma, and it does not
write tool calls.

## Speed

| Work on 400 KB of text | Aura | Hugging Face |
| --- | ---: | ---: |
| Encode, Qwen3 | 11 ms | 260 ms |
| Encode, Llama 3 | 10 ms | 245 ms |
| Decode, Qwen3 | 2.7 ms | 35 ms |
| Decode, Llama 3 | 2.8 ms | 31 ms |
| Load the file, Qwen3 | 313 ms | 344 ms |
| Load the file, Llama 3 | 324 ms | 616 ms |

Each uses one thread. The text is Aura's own documentation, about 100,000
tokens. The Aura times are the best of ten, except loading, and the Hugging
Face times are the second of two calls from Python. They were taken on
31 December 2026, in a Linux x86-64 container with 4 vCPUs.

Three things make it fast:

- **A word that is a token is looked up, not merged.** Most words of a text
  are. Loading finds the few tokens for which that would give another answer.
- **No memory is taken for a word.** Merging works in two short lists that
  are used again for the next word.
- **The proofs cost nothing.** `aura build` leaves out the 961 checks it
  proves, among them the ones that look at every token.

A word of more than 48 bytes is merged with a heap, so a text without spaces
does not take quadratic time.
