from bisect import bisect_left


def binary_search(values: list[int], needle: int) -> int:
    index = bisect_left(values, needle)
    if index < len(values) and values[index] == needle:
        return index
    return -1
