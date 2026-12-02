# Longest Nondecreasing Run

Return `[start, length]` for the longest contiguous nondecreasing run in
`values`. Adjacent equal entries belong to the same run. Use zero-based
indices. If runs tie for longest, choose the earliest starting index.
For an empty list, return `[0, 0]`. The input contains at most 64 signed
64-bit integers.

Aura: `def longest_sorted_run(values: list[int64]) -> list[int64]`

Python: `def longest_sorted_run(values: list[int]) -> list[int]`
