# Split a Two-Field CSV Record

Implement `csv_split_two` with this signature.

```text
def csv_split_two(line: str) -> list[str]
```

Read one record containing exactly two fields separated by a comma. Return
the two decoded fields in order, or an empty list if the record is invalid.
The record has no line terminator. Reject a carriage return or line feed
anywhere in the record.

An unquoted field can be empty. It accepts any character except a double
quote, comma, carriage return, or line feed. A quoted field begins and ends
with a double quote. Within it a comma is ordinary text, and two adjacent
double quotes decode to one double quote. The opening quote must be the
first character of its field. After the closing quote, expect a separator
or the end of the record. Keep spaces and Unicode characters unchanged.
