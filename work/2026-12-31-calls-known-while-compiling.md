# Calls Known While Compiling

Four groups of the Rust comparison suite's feature tests were 20 to 250 times
slower than Rust: function values and decorators, methods that return a view,
`Deque`, and lists in dictionaries changed in a loop. See
[ADR-0444](../architecture_docs/decisions/0444-calls-known-while-compiling-run-by-name.md)
for the design.

## Numbers

Seconds on one processor of a shared machine. "Before" is 8c65728a9.

| Feature test | Before | After | Rust |
| --- | ---: | ---: | ---: |
| `decorated_function_calls` | 2.0 to 2.9 | 0.028 | 0.015 |
| `array_from_function` | 1.7 | 0.060 | 0.041 |
| `list_filter_map` | 0.65 | 0.062 | 0.052 |
| `view_from_method` | 2.4 | 0.025 to 0.036 | 0.015 |
| `deque_in_object` | 0.76 to 1.2 | 0.57 | 0.043 |
| `deque_of_objects` | 0.34 to 0.41 | 0.32 | 0.055 |

Nanoseconds a step:

| Pattern | Before | After |
| --- | ---: | ---: |
| `for value in mut table["a"]`, an element | about 500 | 1.7 |
| A call of a function whose decorator keeps a text | 460 | 13 |
| The same with a list | 534 | 10 |
| A decorated function passed as a value | 493 | 13 |

## What Is Left

- `Deque` in an object is still 13 times Rust. `pop_front` can fail, so it stays a
  call, and it takes the queue in a box that is lent to it. The box is now reused,
  but lending and returning it is still about a third of the instructions.
- `Array.map` to or from an `Array[bool]` still runs in the runtime.
- A view of a dictionary entry that a method returns still walks to the entry on
  each use. So does a view whose function returns elements of different lists.
- A loop over `table[key]` looks the key up each time when `key` is a text local that
  the loop also reads. A parameter, a number or a literal is fine.

## Changelog Line

- Calls of decorated functions, `Array.map`, `list.map`, `list.filter`, methods that
  return a view, and `for value in mut table[key]` loops are 10 to 300 times faster.
