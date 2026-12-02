# Run-Length Encoding

`encode_runs(values: list[int64]) -> list[list[int64]]`

Encode the input list as a list of `[value, count]` pairs. Each pair
represents one maximal run of equal consecutive values, in input order.
An empty input produces an empty list. The input has at most 1024 items.
