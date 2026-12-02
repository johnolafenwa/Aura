# Sparse Dot Product

Compute the dot product of two sparse integer vectors. Within each vector,
a position and its entry share the same index in the two lists. All
unlisted positions hold zero. Each positions list is strictly increasing
and contains at most 32 nonnegative signed 64-bit integers. Each values
list has the same length as its positions list. Values lie between
-1000 and 1000 inclusive. Empty vectors have dot product zero.

Aura: `def sparse_dot_product(left_positions: list[int64], left_values: list[int64], right_positions: list[int64], right_values: list[int64]) -> int64`

Python: `def sparse_dot_product(left_positions: list[int], left_values: list[int], right_positions: list[int], right_values: list[int]) -> int`
