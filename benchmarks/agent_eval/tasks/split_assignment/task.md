# Split an Assignment at the First Equals Sign

Implement `split_assignment` with this signature.

```text
def split_assignment(text: str) -> list[str]
```

Split text at the first ASCII equals sign. Return the two parts in order.
Keep every character except the separator, including spaces and any later
equals signs. The left part must contain at least one character. The right
part can be empty. Return an empty list if the separator is absent or first.
