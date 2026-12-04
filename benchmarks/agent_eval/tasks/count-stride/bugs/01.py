# Rounds the partial final stride down.
def count_stride(start, stop, stride):
    return max(0, (stop - start) // stride)
