from itertools import groupby


def encode_runs(values: list[int]) -> list[list[int]]:
    return [[value, sum(1 for _ in run)] for value, run in groupby(values)]
