def longest_sorted_run(values: list[int]) -> list[int]:
    starts = [0] + [i for i in range(1, len(values)) if values[i - 1] > values[i]]
    best_start, best_stop = max(zip(starts, starts[1:] + [len(values)]),
                                key=lambda bounds: bounds[1] - bounds[0])
    return [best_start, best_stop - best_start]
