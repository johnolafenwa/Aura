# An Inference Server

[`examples/packages/inference`](https://github.com/johnolafenwa/Aura/tree/main/examples/packages/inference)
serves Qwen3 and Llama 3 models over HTTP, in the format of the OpenAI API.
Tokenizer, scheduler, cache, model code and server are all written in Aura.

## Start It

```bash
aura build -o inference examples/packages/inference/src/main.au
./inference serve --model Qwen3-8B --port 8000 --max-requests 64
```

The first build proves the whole server, which takes about 8 minutes on four
cores. Later builds read the proof cache. Look for this line at the end:

```text
aura: 2027 checks proved and removed (446 bounds, 817 arithmetic, 764 assertion)
```

The server is meant to run without those checks. They read the whole page table
at every step, so with them a step can take a second or more. They stay in when
you build with `--no-verify` or when the build finds no [Z3](/manual/verification).

The folder holds a model as Hugging Face publishes it: `config.json`,
`tokenizer.json` and the `safetensors` files. Without a GPU or a model, try
the server with a model that answers random letters:

```bash
./inference serve --stand-in
```

| Option | Meaning | Default |
| --- | --- | --- |
| `--model <folder>` | The model to serve | none |
| `--name <text>` | The model's name in answers | the folder |
| `--device <name>` | `gpu` or `cpu` | `gpu` |
| `--host <address>` | Where to listen | `127.0.0.1` |
| `--port <number>` | The port. 0 takes a free one | 8000 |
| `--max-requests <n>` | Requests that run at once, at most 256 | 64 |
| `--pages <n>` | Cache pages of 16 tokens each | 4096 |
| `--context <n>` | The most tokens of a prompt and its answer, at most 65,536 | 4096 |
| `--guess <n>` | Guess this many tokens ahead while one or two requests run | 0 |
| `--no-share` | Do not share the pages of equal prompt openings | shared |
| `--stand-in` | Use a model of random letters | off |
| `--step-ms <n>` | How long a step of the stand-in takes | 5 |

Give the cache enough pages: a request needs one for each 16 tokens of its
prompt and answer. 128 requests of 768 tokens need `--pages 6144`. With fewer,
requests wait for each other.

The server has no TLS and no access control. Keep it on the local address, or
put a proxy in front of it.

## Ask It

| Address | Answer |
| --- | --- |
| `POST /v1/chat/completions` | The next message of a conversation |
| `POST /v1/completions` | The continuation of a text, or of a list of token ids |
| `GET /v1/models` | The name of the model |
| `GET /health` | 200 when the model is loaded, 503 before that and after it failed |
| `GET /metrics` | Counters in the format of Prometheus |

```bash
curl http://127.0.0.1:8000/v1/chat/completions -d '{
  "messages": [{"role": "user", "content": "Name three rivers."}],
  "max_tokens": 100, "stream": true}'
```

| Field | Meaning |
| --- | --- |
| `max_tokens`, `max_completion_tokens` | The most tokens of the answer. 16 for a completion, as many as fit for a chat |
| `temperature` | 0 to 2, 1 by default. 0 always takes the best token |
| `top_p`, `top_k` | Pick only from the best tokens |
| `seed` | The same seed and prompt give the same picks |
| `stop` | A text, or up to 16, that ends the answer. It is not part of the answer |
| `stream` | Send each token as a server-sent event |
| `stream_options.include_usage` | Send the token counts at the end of a stream |
| `ignore_eos` | Go on after the token that ends an answer |
| `chat_template_kwargs.enable_thinking` | `false` asks a Qwen3 model not to reason first |

The server ignores the field `model`. It refuses a field that would change
the answer and is not supported: `tools`, `logprobs`, `n` above 1,
`response_format` other than text, penalties and `logit_bias`.

## How It Works

All requests share each step of the model. A step holds the next token of
every running request and pieces of the prompts that are still being read.
The server plans the next step while the model runs this one, so the GPU does
not wait between them.

Requests that open with the same text share the cache pages of that text. A
second question about the same document does not read the document again.

When the cache is full, the request that started last gives its pages back
and starts again later. Its client sees a pause and no change in the answer.

## What Is Proved

`aura verify --strict examples/packages/inference` proves for every request:

- A cache page is free, held by one request, or shared and only read.
- Two tokens of a step never write to the same place in the cache.
- A step fits the sizes the model was made for.
- Every token id a prompt gives is inside the vocabulary.
- No list is read or written out of bounds, and no integer overflows.

It does not prove that the answers are right. Tests compare the answers of
random mixed requests with the answer each gives alone. The kernels on the
GPU are trusted. So are the functions that build the model from its layers,
because the verifier does not follow every tensor shape. Each one carries
`@trusted` with the reason.

## Limits

- One prompt for each request.
- A client that goes away is noticed at the next write. An answer that is not
  streamed runs to its end.
- `accept` reads one whole request before the next. A client that sends
  slowly holds up the others for at most 30 seconds.
- One model, on one GPU.

Design records: [ADR-0367](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0367-proved-paged-cache.md),
[ADR-0368](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0368-http-exchanges-move-to-tasks.md),
[ADR-0369](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0369-inference-engine-loop.md).
