# ADR-0363: The device picks tokens, the same way on every device

Status: Accepted.

## Context

The scores of one token are a row as long as the vocabulary, about 150,000
numbers. Copying them to the CPU to pick a token takes longer than some whole
steps, and makes the next step wait.

## Decision

- `sample(scores, limits, choices)` gives one token for each row. A row has
  its own temperature, top-p, top-k, seed and place. A temperature of zero
  takes the best token, and the first of equals.
- Top-k comes first, then top-p over what is left.
- The chances are rounded to integers before they are added. Integer addition
  gives one sum in any order, so a GPU that adds in parallel finds the same
  token as the CPU device.
- The random draw depends on the seed and the place alone, so a request gives
  the same tokens whatever runs beside it.

Completion: the sampling tests in `tensor_paged_tests.rs`.
