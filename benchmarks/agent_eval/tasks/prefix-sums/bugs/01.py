def prefix_sums(values):
    return [sum(values[:i]) for i in range(len(values))]
