# Trait object calls and delegation

Date: 2026-12-31. Design:
[ADR-0415](../architecture_docs/decisions/0415-trait-objects-are-used-where-they-lie.md).

## Measured

Instructions of the feature tests at a tenth of the small size, in millions.
The outputs are the same.

| Program | Before | After |
| --- | --- | --- |
| trait_object_nested | 559 | 33 |
| trait_object_field | 248 | 29 |
| trait_object_dict | 188 | 70 |
| trait_object_downcast | 172 | 10 |
| trait_delegated_field | 186 | 23 |

## Causes and changes

- A call copied an object that a field, a list in a field or a dictionary
  kept. It now borrows the box or block its owner holds.
- `match` by class copied the element and compared its class by name. It now
  compares the code of its layout and reads the element in place.
- A delegated method copied the field that implements it. It now follows the
  rules of an ordinary method.

## Remaining

- `trait_object_dict` spends the rest on the lookup of its text keys and on
  the box each lookup makes.
- When a `mut` method fails after it changed an object in a field, and a drop
  hook then reads the holder, the interpreter shows the change and native code
  shows the old value. Classes and trait objects both do this. The change here
  does not affect it.
