# Slice by Unicode Scalars

Implement `unicode_slice` with this signature.

```text
def unicode_slice(text: str, start: int64, end: int64) -> str
```

Return the part of text from the inclusive start position to the exclusive
end position. Count Unicode scalar values beginning at zero. Combining
marks count separately. Return the empty string if start is negative, end
is before start, or either position lies after the end of text. An empty
interval at any valid position also returns the empty string.
