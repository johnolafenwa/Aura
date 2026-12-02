# Read the First Token

Implement `first_token` with this signature.

```text
def first_token(text: str) -> str
```

Skip leading ASCII spaces and tabs. Return the longest run of other
characters up to the next ASCII space or tab. Return the empty string
when no such run exists. A newline or non-ASCII whitespace is an ordinary
token character. Keep the token's case and Unicode scalars unchanged.
