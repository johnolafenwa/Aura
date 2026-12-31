# ADR-0367: The inference cache is one proved pool of pages

Status: Accepted.

## Context

The inference package runs many requests in each step of a model. Every
request keeps the keys and values of its tokens in a cache on the GPU. A page
that two requests write, or that is free while a request reads it, gives wrong
answers without an error. Such a bug shows up only under load.

## Decision

- **Pages of 16 tokens.** The cache is one pool of pages. A request, called a
  row, holds a list of them.
- **One flat table.** The pages of all rows are one list of integers with
  4,096 places for each row. The proof needs only one `forall` over that list.
  The same facts about a list of lists stay undecided.
- **Shared openings.** A full page whose text is known can be shared. Requests
  that open with the same text read it, and nobody writes it. An index finds a
  page by a hash of its text and of the page before, and then compares the
  tokens. A shared page that no row reads stays until its place is needed, and
  the one unread for longest goes first.
- **What is proved.** Every page is free, held by one row, or shared. A free
  page is in no row. A page that one row writes is in no other row. Two tokens
  of a step never write to the same place. Every number in a step is inside
  the sizes the model was loaded with.
- **What is tested.** That the answers are right. A stand-in model keeps one
  real cell for each token of each page, and its next token depends on every
  cell a request can read. Random requests must give the answer they give
  alone, with shared openings, wrong guesses, and too few pages.

## Consequences

- A model compares five sizes with its own once, and needs no check for each
  token of a step.
- A request holds at most 65,536 tokens.
- A shared page is always full. The last tokens of an opening are read again
  by each request.
