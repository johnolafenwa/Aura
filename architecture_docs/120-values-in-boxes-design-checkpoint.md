# Values in Boxes

How generated code uses a list, an object or a text that an enum, a union or a
class holds. The decisions are
[ADR-0400](decisions/0400-payloads-are-used-in-their-boxes.md) and
[ADR-0401](decisions/0401-every-class-has-a-layout.md).

## Where a Value Lies

| Held by | Kept as | Read | Changed |
| --- | --- | --- | --- |
| an enum variant | a box in the variant | that box, lent | that box, shared for the arm |
| a union in a field or list | a box in the boxed union | that box, lent | written back whole |
| a field of `None` or one boxed member | that member's box, or null | that box, lent | that box, taken out and put back |
| a union in a local | the box as a word | that box | that box |
| a field that leads back to its class | a box in the block | that box, lent | that box |
| any other field | bytes or a box in the block | in place | in place |

A lent box carries no reference. It is valid until the statement ends, or
until the owner may change, whichever is first. A read that must live longer
takes a copy, which shares the storage of its collections.

## What Must Hold

- The owner of a lent box is confined to the thread. A shared owner lends
  nothing.
- A call that gets a lent box can reach the owner through no other argument.
- A box changed in place has one owner and one arm that uses it, and nothing
  reads the owner until the arm ends.
- A walk that copies or releases a value never recurses more than 32 boxes
  deep.

## Tuples on Their Way Out

A tuple that a function returns and its caller takes apart is words in both.
The function has a second body that returns them, as for a `Result`. A box
among the words belongs to the running task until the caller stores it. See
[ADR-0403](decisions/0403-optional-fields-and-returned-tuples-need-no-boxes.md).

## The Proof Search

The verifier asks whether a type can hold an object with an invariant. It
looks at each type once, at its least depth. An enum with many recursive
payloads no longer doubles the work with each one, and the answer is the same.
