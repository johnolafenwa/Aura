# ADR-0400: Enum and union payloads are used in their boxes

Status: Accepted.

## Context

A match read a payload by copying it. The copy of a list shares its storage,
so the first `append` in a `match mut` arm copied every element, and an arm
that ran once per element took quadratic time. A payload passed on to a
function was copied again for each call.

A union in a field was worse. `node.left` of type `Node | None` was turned
into words for each call, and the words held a copy of the whole subtree. One
lookup in a tree of 1,600 nodes copied about 1,600 nodes.

## Decision

- A payload read by `match mut` takes a reference to the box the variant holds
  it in, and the arm changes that box. `shared_payload_reads` allows this only
  when nothing can see the change early: no instruction between the read and
  the write back names the scrutinee, and no cleanup in the function reaches
  it. The runtime also refuses when anything else holds the variant.
- A call that only borrows its arguments gets the box of a list element or
  payload, for each argument and not only the receiver. Another argument may
  be `mut` when its type can hold no class instance and no callable, since the
  call then has no way to reach the owner.
- `try` does not count as a use of a borrowed element that it only releases on
  the error path.
- A boxed union keeps its payload in a box (`UnionPayload`). Generated code
  borrows that box for a call, a match or a method that only reads. A payload
  changed in place leaves its box, and the next read gives it a new one.
- A union that another thread may reach lends nothing. Its reader copies.
- A copy of a variant without payloads is the frozen box its layout already
  keeps for `Kind.A`. Two such variants of one layout compare by index.

## Alternatives

- **Keep the tag and the payload's box in the class's block.** This saves one
  load for each read. It needs a new kind of field in every layout walk, and
  can follow later.
- **Always share the payload and copy on the next write.** The arm would then
  copy the list at its first write, which is the cost this removes.

## Consequences

If a `match mut` arm fails half way, a cleanup in a caller can see the changes
the arm made in compiled code. The interpreter shows the old value. Places
that a cleanup in the same function reaches are always copied, so both agree
there.
