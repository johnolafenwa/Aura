def sparse_dot_product(
    left_positions: list[int], left_values: list[int],
    right_positions: list[int], right_values: list[int],
) -> int:
    indices = dict(zip(right_positions, right_values))
    return sum(value * indices.get(index, 0)
               for index, value in zip(left_positions, left_values))
