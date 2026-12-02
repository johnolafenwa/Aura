def sparse_dot_product(left_positions, left_values, right_positions, right_values):
    left = dict(zip(left_positions, left_values))
    right = dict(zip(right_positions, right_values))
    return sum(abs(left[i] * right[i]) for i in left.keys() & right.keys())
