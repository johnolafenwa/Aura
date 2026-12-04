# Counts a stop reached exactly as one more emitted value.
def count_stride(start, stop, stride):
    if start > stop:
        return 0
    return 1 + (stop - start) // stride
