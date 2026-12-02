def matrix_product(left, right):
    return [sum(left[i * 2 + k] * right[j * 2 + k] for k in range(2))
            for i in range(2) for j in range(2)]
