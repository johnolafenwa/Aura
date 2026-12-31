# ADR-0373: The tensor module reads GGUF files itself

Status: Accepted.

## Context

Most models in 4 to 8 bits are published as GGUF files. A comparison with
llama.cpp is fair only when both read the same file.

## Decision

- The runtime parses GGUF versions 2 and 3. Every count, length and offset
  is checked against the file before it is used, and a damaged file is an
  `Err` that names it.
- `load_float32`, `weight_names` and the other loaders look at the file's
  first bytes, so they take a safetensors or a GGUF file. A packed matrix
  loads through them as floats.
- `load_packed` keeps a matrix packed. `gguf_ints`, `gguf_floats` and
  `gguf_strings` read the file's other values, such as the number of layers
  and the tokenizer's words.
- The parsed headers of a few files are kept, by path, length and time of
  change, because a program asks for hundreds of tensors by name.
- Aura does not write GGUF files.

## Consequences

- Names and the order of rows are the file's. The converter of llama.cpp
  permutes the query and key rows of Llama models. A program that loads such
  a file undoes that.
