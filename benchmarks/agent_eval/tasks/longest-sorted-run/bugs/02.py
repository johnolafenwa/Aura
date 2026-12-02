def longest_sorted_run(values):
    best = [0, 0]
    start = 0
    for i, value in enumerate(values):
        if i and values[i - 1] > value:
            start = i
        if i - start + 1 >= best[1]:
            best = [start, i - start + 1]
    return best
