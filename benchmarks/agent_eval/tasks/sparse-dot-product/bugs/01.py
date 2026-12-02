def sparse_dot_product(left_positions, left_values, right_positions, right_values):
    return sum(a * b for a, b in zip(left_values, right_values))
