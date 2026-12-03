def matrix_product(left, right):
    return [sum(right[i * 2 + k] * left[k * 2 + j] for k in range(2))
            for i in range(2) for j in range(2)]
