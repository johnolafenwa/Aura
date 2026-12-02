# Treats the exclusive end of the interval as the last index.
from bisect import bisect_left

def binary_search(values, needle):
    index = bisect_left(values, needle, 0, max(0, len(values) - 1))
    if index < len(values) - 1 and values[index] == needle:
        return index
    return -1
