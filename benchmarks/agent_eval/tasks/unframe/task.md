# Remove a Matched Outer Pair

Implement `unframe` with this signature.

```text
def unframe(text: str) -> str
```

If text begins with an opening parenthesis, square bracket, or brace and
ends with its matching closing character, return the text inside that pair.
Remove only one pair. Keep any other input unchanged. Interior characters
can be arbitrary, including unmatched brackets. Angled brackets have no
special meaning. Apply the rule to the entire string without trimming.
