# Proved Tokenizer

## Goal

The tokenizer of the 0.20 inference engine: Qwen3 and Llama 3, every token
proved to be inside the vocabulary, and faster than the tokenizer that vLLM
uses.

## Work Completed

- `examples/packages/inference/src/text`: loading, encoding, decoding,
  streamed decoding and the chat formats.
- The verifier keeps an object through a loop whose calls only read it.
  ADR-0365.
- `scripts/compare.py` compares with Hugging Face's `tokenizers`, and
  `scripts/unicode_tables.py` makes the character tables from it.
- [Checkpoint 111](../architecture_docs/111-tokenizer-design-checkpoint.md),
  ADR-0366 and the manual page.

## Verification

- `aura verify --strict`: 2,390 of 2,390 checks, none trusted. A build leaves
  out 961 checks of the running program.
- For Qwen3-0.6B and for Llama 3.2 1B Instruct, 4,027 texts, 8,027 token lists
  and 400 conversations agree with the reference (seed 21).
- 400 KB of text: 11 ms to encode and 3 ms to decode. The reference takes 250
  and 31 ms.

## Findings Not Fixed Here

- An object in a field of another object is copied out for each call that
  borrows it, which made encoding 50 times slower.
- `from text.bpe import build as build_merges` in an imported module kept
  every proved check of the program. The functions have names of their own now.
- `return parts[-1].clone() if len(parts) > 0 else ""` passes `aura check` and
  fails to build.
- `wrapping_mul` on `uint64` is a call into the runtime.
- Checking a source file with 12,000 list items takes seconds.
- A loop that calls a `mut self` method forgets the class invariant of the
  object, and another module cannot restate it.

## Follow-Up

- Tool calls in conversations, once the server needs them.
- Encoding one long text on several threads.
