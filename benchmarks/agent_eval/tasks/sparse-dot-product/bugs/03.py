def sparse_dot_product(left_positions, left_values, right_positions, right_values):
    result = 0
    i = j = 0
    while i + 1 < len(left_positions) and j + 1 < len(right_positions):
        if left_positions[i] == right_positions[j]:
            result += left_values[i] * right_values[j]
            i += 1
            j += 1
        elif left_positions[i] < right_positions[j]:
            i += 1
        else:
            j += 1
    return result
