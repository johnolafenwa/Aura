# ADR-0366: The tokenizer takes known files and compares its output

Status: Accepted.

## Context

A `tokenizer.json` can describe many tokenizers: several models, normalizers,
and word rules given as regular expressions with lookahead. The inference
engine needs Qwen3 and Llama 3. A tokenizer that is almost right gives a model
that is almost right, and nobody notices.

## Decision

- **Known files only.** The loader accepts byte-pair encoding over UTF-8 bytes,
  no normalizer or NFC, and the two word rules of Qwen and Llama 3, compared
  as text. Anything else in the file is an error that names it.
- **The word rule is written by hand.** `split.after_word` replaces the regular
  expression. Aura's `regex` module has no lookahead, and a function over a
  table of character classes is faster and can be proved.
- **The character tables come from the reference.** Hugging Face's library
  follows its own versions of Unicode for word rules and for NFC. The script
  `unicode_tables.py` reads the classes out of the library, so both cut words
  at the same places.
- **Proof for safety, comparison for the ids.** The contracts say that every id
  is inside the vocabulary. That the ids are right is compared with the
  reference on random texts, since a proof would need the reference as a
  specification.
- **A message is plain text.** The chat formats put control tokens in by id and
  encode the text of a message without special names. The published templates
  build one string, where a user can write `<|im_end|>` and end the message.

## Consequences

- A new model family needs its word rule and chat format added, and a run of
  `compare.py`.
- Conversations whose messages contain the name of a control token differ from
  the published templates on purpose.
