def prefix_sums(values):
    return [sum(values[:i]) for i in range(1, len(values) + 1) if values[i - 1] != 0]
