def prefix_sums(values):
    total = 0
    result = []
    for value in values:
        total += value
        result.append(max(0, total))
    return result
