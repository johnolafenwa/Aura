# Returns an arbitrary matching duplicate.
def binary_search(values, needle):
    lo, hi = 0, len(values)
    while lo < hi:
        mid = (lo + hi) // 2
        if values[mid] == needle:
            return mid
        if values[mid] < needle:
            lo = mid + 1
        else:
            hi = mid
    return -1
