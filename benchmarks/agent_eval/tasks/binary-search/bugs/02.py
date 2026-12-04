# Returns the insertion position for a missing value.
from bisect import bisect_left

def binary_search(values, needle):
    return bisect_left(values, needle)
