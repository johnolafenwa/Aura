# Decode a Small Roman Numeral

Implement `roman_value` with this signature.

```text
def roman_value(text: str) -> int64
```

Decode a canonical uppercase Roman numeral from I through XXXIX, inclusive.
Return its value, or zero for any other input. Standard subtractive notation
uses IV for four and IX for nine. Begin with zero through three X characters
for the tens digit, then append the canonical ones digit. Ten, twenty, and
thirty have an empty ones digit. The empty string, lowercase letters,
whitespace, and noncanonical spellings are invalid.
