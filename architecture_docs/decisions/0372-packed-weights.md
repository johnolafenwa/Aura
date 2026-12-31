# ADR-0372: A packed matrix is a tensor of words and one operation

Status: Accepted.

## Context

To write one token a model reads every weight once, so the memory the
weights take sets the speed. Weights in 4 or 8 bits are two to four times
smaller than `bfloat16` ones. The formats people publish are those of
llama.cpp: blocks of 32 or 256 elements with a scale for each group.

## Decision

- The formats are `q4_0`, `q8_0`, `q4_k`, `q5_k` and `q6_k`, bit for bit
  those of GGUF files. In each, an element is `scale * code - offset`.
- The elements keep their exact values, but not their order. A file puts a
  block's scales beside its codes. Aura puts all codes of a matrix first,
  then the high bits of the codes, then the scales, so that a GPU reads
  whole aligned runs. Reordering is done once, when the file is loaded.
- The reordered matrix is an ordinary `int32` tensor. It needs no new dtype,
  buffer or transfer. `Operation::Packed` multiplies by it, gives some of its
  rows, or gives the matrix as floats.
- The CPU device decodes a row at a time, and is the reference for the
  kernels. Metal runs the operation in host memory for now.

## Consequences

- Each new format is a case of `Format` and of one kernel template.
- A matrix has no gradient. Training through it means `to_float32()` first.
