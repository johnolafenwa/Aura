# ADR-0361: A key-value cache in pages, read by one attention operation

Status: Accepted.

## Context

A language model that serves many texts keeps the keys and values of every
token it has read. Texts start, grow and end at different times, and each
step mixes long prompts with texts that grow by one token. A dense
`[batch, heads, length, width]` cache wastes the space after short texts and
needs a new shape for each mix. Aura compiles kernels per shape, so shapes
that change would compile while requests wait.

## Decision

- A cache is a `[pages, heads, page_tokens, width]` tensor. A text holds a
  list of pages in any order, and texts may share a page they only read.
- A step is a flat list of tokens. `page_table` turns their rows, positions
  and pages into one `int32` table, which is the only thing that changes from
  step to step. Its layout is four entries for each token (row, position,
  first span, span count), three for each span (token, first page, page
  count), then the pages.
- `write_pages(cache, values, table)` is a function: it gives a new cache.
  The CUDA device writes into the old memory when nothing else holds it, and
  copies otherwise, so the meaning does not depend on who holds what.
- `paged_attention(query, keys, values, table)` attends each token to its own
  text up to and including itself. A cache with fewer heads than the queries
  serves several query heads with each of its own.
- On CUDA the pages of a token are cut into spans, and a warp reads each
  span. A step has 64 spans more than it has tokens, so one long text keeps
  the GPU as busy as many short ones. A second kernel joins the spans of a
  token. The number of spans is fixed by the number of tokens, so the kernel
  is too.
- `page_table` checks every row, position and page once in Aura, with
  proofs, and the kernels read without checks.

## Consequences

- One kernel for each number of tokens runs any mix of texts. An engine
  compiles them all before its first request.
- Both kernels are part of the runtime. This is not the user-written kernel
  layer.
- Metal computes both operations in host memory until it has kernels.

Completion: `tensor_paged_tests.rs` (kernels against the CPU device and
against plain attention), `a_paged_cache_gives_the_attention_of_whole_texts`,
and `examples/packages/inference/tests/tiny_model.au`.
