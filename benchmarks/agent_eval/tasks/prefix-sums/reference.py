from itertools import accumulate


def prefix_sums(values: list[int]) -> list[int]:
    return list(accumulate(values))
